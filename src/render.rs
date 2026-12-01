//! High-performance multi-threaded camera-centered streaming pixel renderer with organic
//! material shaders for all 90 materials, blackbody incandescence, infrared thermal vision,
//! Geiger radiation vision with Cherenkov blue glow, rotating mechanical rotors, dynamic
//! day/night sky, 6 cavern wall biomes, real-time 2D emissive + sky lighting, and in-world
//! Explorer, Grappling Hook, and Thrown Bomb rendering.

use bevy::prelude::*;
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use rayon::prelude::*;

use crate::player::{Player, ThrownBombs, VisualParticles, PLAYER_HEIGHT, PLAYER_WIDTH};
use crate::sim::grid::{
    BgWall, Cell, Chunk, WorldGrid, CHUNK_SIZE, CHUNK_SIZE_I32, FLAG_ACTIVE, FLAG_BURNING,
    FLAG_WET,
};
use crate::sim::machines::RotorSystem;
use crate::sim::material::MaterialId;
use crate::state::{CameraMode, SandboxState};
use crate::tools::CameraRig;

pub const VIEW_WIDTH: usize = 896;
pub const VIEW_HEIGHT: usize = 512;

const LIGHT_SCALE: usize = 4;
const LIGHT_W: usize = VIEW_WIDTH / LIGHT_SCALE;
const LIGHT_H: usize = VIEW_HEIGHT / LIGHT_SCALE;
const INV_LIGHT_SCALE: f32 = 1.0 / LIGHT_SCALE as f32;
const INV_LIGHT_CELL_AREA: f32 = 1.0 / (LIGHT_SCALE * LIGHT_SCALE) as f32;
const INV_EMISSION_SCALE: f32 = 1.25 / 255.0;
const INV_BLUR_WEIGHT: f32 = 1.0 / 6.0;
const INV_SKY_GRADIENT_H: f32 = 1.0 / (VIEW_HEIGHT as f32 * 0.72);

/// Marker component for the camera-centered streaming world sprite.
#[derive(Component)]
pub struct WorldCanvasSprite;

/// Precomputed viewport-space sun & moon positions for the current frame.
#[derive(Clone, Copy)]
struct CelestialBodies {
    sun_x: i32,
    sun_y: i32,
    sun_visible: bool,
    moon_x: i32,
    moon_y: i32,
    moon_visible: bool,
}

impl CelestialBodies {
    #[inline]
    fn from_time_of_day(time_of_day: f32) -> Self {
        // 0.0 = sunrise (left), 0.25 = noon (top center), 0.5 = sunset (right), 0.75 = midnight
        let angle = time_of_day * std::f32::consts::TAU;
        let cos_a = angle.cos();
        let sin_a = angle.sin();
        let w = VIEW_WIDTH as f32;

        let sun_x = (w * (0.5 - 0.42 * cos_a)) as i32;
        let sun_y = (210.0 - 165.0 * sin_a) as i32;
        let moon_x = (w * (0.5 + 0.42 * cos_a)) as i32;
        let moon_y = (210.0 + 165.0 * sin_a) as i32;

        Self {
            sun_x,
            sun_y,
            sun_visible: sun_y < 260,
            moon_x,
            moon_y,
            moon_visible: moon_y < 260,
        }
    }
}

/// Row-constant bilinear lightmap interpolation parameters.
#[derive(Clone, Copy)]
struct LightRowParams {
    row0: usize,
    row1: usize,
    ty: f32,
}

impl LightRowParams {
    #[inline]
    fn for_y(y: usize) -> Self {
        let fy = (y as f32 + 0.5) * INV_LIGHT_SCALE - 0.5;
        let y0 = (fy.floor() as isize).clamp(0, (LIGHT_H - 1) as isize) as usize;
        let y1 = (y0 + 1).min(LIGHT_H - 1);
        let ty = (fy - y0 as f32).clamp(0.0, 1.0);
        Self {
            row0: y0 * LIGHT_W,
            row1: y1 * LIGHT_W,
            ty,
        }
    }
}

#[derive(Resource)]
pub struct WorldRenderTarget {
    pub image_handle: Handle<Image>,
    /// Coarse RGB lightmap (values in 0.0..=1.6).
    pub light_a: Vec<[f32; 3]>,
    pub light_b: Vec<[f32; 3]>,
    /// Coarse RGB emissive-only bloom buffers for atmospheric glow bleed.
    pub bloom_a: Vec<[f32; 3]>,
    pub bloom_b: Vec<[f32; 3]>,
    /// Precomputed solidity density per coarse cell (0.0 = open, 1.0 = fully solid).
    pub solid_map: Vec<f32>,
    /// Coarse ionizing radiation field buffers (for Radiation Vision mode).
    pub rad_a: Vec<f32>,
    pub rad_b: Vec<f32>,
    /// Precomputed radiation shielding density per coarse cell (0.0..=1.0).
    pub shield_map: Vec<f32>,
}

pub fn setup_renderer(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let size = Extent3d {
        width: VIEW_WIDTH as u32,
        height: VIEW_HEIGHT as u32,
        depth_or_array_layers: 1,
    };
    let mut image = Image::new_fill(
        size,
        TextureDimension::D2,
        &[16, 20, 28, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = bevy::image::ImageSampler::nearest();
    let handle = images.add(image);

    commands.spawn((
        WorldCanvasSprite,
        Sprite::from_image(handle.clone()),
        Transform::from_xyz(0.0, 0.0, 0.0),
    ));

    let light_len = LIGHT_W * LIGHT_H;
    commands.insert_resource(WorldRenderTarget {
        image_handle: handle,
        light_a: vec![[1.0, 1.0, 1.0]; light_len],
        light_b: vec![[1.0, 1.0, 1.0]; light_len],
        bloom_a: vec![[0.0, 0.0, 0.0]; light_len],
        bloom_b: vec![[0.0, 0.0, 0.0]; light_len],
        solid_map: vec![0.0; light_len],
        rad_a: vec![0.0; light_len],
        rad_b: vec![0.0; light_len],
        shield_map: vec![0.0; light_len],
    });
}

/// Precomputed atmospheric palette for multi-stop sky, clouds, and parallax mountains.
#[derive(Clone, Copy)]
struct SkyAtmosphere {
    zenith: [f32; 3],
    mid: [f32; 3],
    horizon: [f32; 3],
    horizon_glow: [f32; 3],
    sun_light: [f32; 3],
    cloud_top: [f32; 3],
    cloud_bot: [f32; 3],
    mtn_far: [f32; 3],
    mtn_far_rim: [f32; 3],
    mtn_near: [f32; 3],
    mtn_near_rim: [f32; 3],
    star_alpha: f32,
    dusk_t: f32,
}

#[inline]
fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Computes multi-stop sky, cloud, mountain, and sunlight palette for `time_of_day` in [0, 1).
fn sky_atmosphere(time_of_day: f32) -> SkyAtmosphere {
    // 0.25 = noon, 0.75 = midnight
    let angle = time_of_day * std::f32::consts::TAU;
    let sun_height = angle.sin(); // +1 at noon, -1 at midnight
    let day_t = ((sun_height + 0.22) / 1.22).clamp(0.0, 1.0);
    let dusk_t = (1.0 - (sun_height.abs() * 3.4).min(1.0)).max(0.0);

    // Multi-stop sky gradient: Zenith -> Mid-sky -> Horizon
    let night_zenith = [8.0, 11.0, 26.0];
    let night_mid = [15.0, 20.0, 42.0];
    let night_hor = [24.0, 32.0, 58.0];

    let day_zenith = [38.0, 96.0, 198.0];
    let day_mid = [86.0, 158.0, 232.0];
    let day_hor = [168.0, 218.0, 248.0];

    let dusk_zenith = [42.0, 34.0, 88.0];
    let dusk_mid = [142.0, 74.0, 118.0];
    let dusk_hor = [244.0, 134.0, 78.0];

    let zenith = lerp_rgb(lerp_rgb(night_zenith, day_zenith, day_t), dusk_zenith, dusk_t * 0.65);
    let mid = lerp_rgb(lerp_rgb(night_mid, day_mid, day_t), dusk_mid, dusk_t * 0.72);
    let horizon = lerp_rgb(lerp_rgb(night_hor, day_hor, day_t), dusk_hor, dusk_t * 0.85);

    // Warm atmospheric glow band near world horizon (gy = 10..60)
    let day_glow = [252.0, 236.0, 205.0];
    let dusk_glow = [255.0, 166.0, 92.0];
    let night_glow = [40.0, 56.0, 92.0];
    let horizon_glow = lerp_rgb(lerp_rgb(night_glow, day_glow, day_t), dusk_glow, dusk_t * 0.9);

    // Clouds: warm cream/gold on top, soft lavender-blue underneath, dimmed at night
    let cloud_top_base = lerp_rgb([64.0, 74.0, 106.0], [252.0, 248.0, 238.0], day_t);
    let cloud_top = lerp_rgb(cloud_top_base, [255.0, 198.0, 138.0], dusk_t * 0.85);
    let cloud_bot_base = lerp_rgb([30.0, 36.0, 62.0], [166.0, 186.0, 218.0], day_t);
    let cloud_bot = lerp_rgb(cloud_bot_base, [142.0, 96.0, 134.0], dusk_t * 0.82);

    // Parallax mountain layers: atmospheric perspective blue-violet (far) & deeper ridges (near)
    let mtn_far_base = lerp_rgb([22.0, 28.0, 50.0], [98.0, 128.0, 174.0], day_t);
    let mtn_far = lerp_rgb(mtn_far_base, [126.0, 84.0, 118.0], dusk_t * 0.72);
    let mtn_far_rim = lerp_rgb(mtn_far, horizon_glow, 0.28 + dusk_t * 0.22);

    let mtn_near_base = lerp_rgb([15.0, 20.0, 38.0], [64.0, 86.0, 126.0], day_t);
    let mtn_near = lerp_rgb(mtn_near_base, [86.0, 56.0, 86.0], dusk_t * 0.68);
    let mtn_near_rim = lerp_rgb(mtn_near, horizon_glow, 0.22 + dusk_t * 0.20);

    // Sunlight color & ambient strength
    let sun_light = [
        0.22 + 0.78 * day_t + 0.16 * dusk_t,
        0.25 + 0.75 * day_t + 0.04 * dusk_t,
        0.38 + 0.62 * day_t - 0.08 * dusk_t,
    ];

    let star_alpha = (1.0 - day_t * 2.15).clamp(0.0, 1.0);

    SkyAtmosphere {
        zenith,
        mid,
        horizon,
        horizon_glow,
        sun_light,
        cloud_top,
        cloud_bot,
        mtn_far,
        mtn_far_rim,
        mtn_near,
        mtn_near_rim,
        star_alpha,
        dusk_t,
    }
}

fn compute_lightmap(
    grid: &WorldGrid,
    player: &Player,
    state: &SandboxState,
    sun_light: [f32; 3],
    origin_x: i32,
    origin_y: i32,
    target: &mut WorldRenderTarget,
) {
    let w = LIGHT_W;
    let h = LIGHT_H;

    // 1. Parallel coarse sampling of solidity, emissive sources, and Cherenkov blue glow
    target
        .light_a
        .par_chunks_mut(w)
        .zip(target.bloom_a.par_chunks_mut(w))
        .zip(target.solid_map.par_chunks_mut(w))
        .enumerate()
        .for_each(|(ly, ((light_row, bloom_row), solid_row))| {
            let mut cached_key: (i32, i32) = (i32::MIN, i32::MIN);
            let mut cached_chunk: Option<&Chunk> = None;
            let gy0 = origin_y + (ly * LIGHT_SCALE) as i32;

            for lx in 0..w {
                let gx0 = origin_x + (lx * LIGHT_SCALE) as i32;
                let mut solid_hits = 0u32;
                let mut sky_hits = 0u32;
                let mut has_nuclear = false;
                let mut has_water = false;
                let mut emit = [0.0f32; 3];
                let mut bloom = [0.0f32; 3];

                for dy in 0..LIGHT_SCALE as i32 {
                    let gy = gy0 + dy;
                    let cy = gy.div_euclid(CHUNK_SIZE_I32);
                    let cly = gy.rem_euclid(CHUNK_SIZE_I32) as usize;
                    let row_off = cly * CHUNK_SIZE;

                    for dx in 0..LIGHT_SCALE as i32 {
                        let gx = gx0 + dx;
                        let cx = gx.div_euclid(CHUNK_SIZE_I32);
                        let clx = gx.rem_euclid(CHUNK_SIZE_I32) as usize;

                        let key = (cx, cy);
                        if key != cached_key {
                            cached_key = key;
                            cached_chunk = grid.chunks.get(&key);
                        }

                        let (cell, wall) = match cached_chunk {
                            Some(ch) => {
                                let ci = row_off + clx;
                                (ch.cells[ci], ch.bg_walls[ci])
                            }
                            None => (Cell::air(), BgWall::Sky),
                        };

                        if cell.is_empty() {
                            if wall == BgWall::Sky {
                                sky_hits += 1;
                            }
                            continue;
                        }

                        if matches!(
                            cell.mat,
                            MaterialId::Uranium
                                | MaterialId::Plutonium
                                | MaterialId::Radium
                                | MaterialId::Neutron
                                | MaterialId::NuclearWaste
                        ) {
                            has_nuclear = true;
                        } else if matches!(cell.mat, MaterialId::Water | MaterialId::HeavyWater) {
                            has_water = true;
                        }

                        let props = cell.mat.props();
                        if cell.mat.is_solid()
                            && cell.mat != MaterialId::Glass
                            && cell.mat != MaterialId::Ice
                        {
                            solid_hits += 1;
                        }

                        let em = props.emission;
                        if em[0] > 0 || em[1] > 0 || em[2] > 0 {
                            let er = em[0] as f32 * INV_EMISSION_SCALE;
                            let eg = em[1] as f32 * INV_EMISSION_SCALE;
                            let eb = em[2] as f32 * INV_EMISSION_SCALE;
                            emit[0] = emit[0].max(er);
                            emit[1] = emit[1].max(eg);
                            emit[2] = emit[2].max(eb);
                            // Bright emitters feed soft atmospheric bloom bleed
                            if er > 0.45 || eg > 0.45 || eb > 0.45 {
                                bloom[0] = bloom[0].max(er);
                                bloom[1] = bloom[1].max(eg);
                                bloom[2] = bloom[2].max(eb);
                            }
                        }

                        if (cell.flags & FLAG_ACTIVE) != 0 {
                            match cell.mat {
                                MaterialId::Thermite => {
                                    emit[0] = emit[0].max(1.55);
                                    emit[1] = emit[1].max(1.48);
                                    emit[2] = emit[2].max(1.30);
                                    bloom[0] = bloom[0].max(1.45);
                                    bloom[1] = bloom[1].max(1.35);
                                    bloom[2] = bloom[2].max(1.15);
                                }
                                MaterialId::Firework => {
                                    emit[0] = emit[0].max(1.42);
                                    emit[1] = emit[1].max(1.08);
                                    emit[2] = emit[2].max(1.32);
                                    bloom[0] = bloom[0].max(1.30);
                                    bloom[1] = bloom[1].max(0.95);
                                    bloom[2] = bloom[2].max(1.20);
                                }
                                _ => {}
                            }
                        } else if (cell.flags & FLAG_BURNING) != 0 {
                            emit[0] = emit[0].max(1.12);
                            emit[1] = emit[1].max(0.56);
                            emit[2] = emit[2].max(0.18);
                            bloom[0] = bloom[0].max(0.95);
                            bloom[1] = bloom[1].max(0.45);
                            bloom[2] = bloom[2].max(0.14);
                        }

                        // Dynamic electronic glow for conducting Silicon & energized Coil
                        if cell.mat == MaterialId::Silicon && cell.temp >= 60 {
                            emit[0] = emit[0].max(0.20);
                            emit[1] = emit[1].max(0.82);
                            emit[2] = emit[2].max(1.05);
                            bloom[0] = bloom[0].max(0.14);
                            bloom[1] = bloom[1].max(0.58);
                            bloom[2] = bloom[2].max(0.78);
                        } else if cell.mat == MaterialId::Coil && cell.life > 10 {
                            emit[0] = emit[0].max(0.32);
                            emit[1] = emit[1].max(0.84);
                            emit[2] = emit[2].max(1.25);
                            bloom[0] = bloom[0].max(0.24);
                            bloom[1] = bloom[1].max(0.66);
                            bloom[2] = bloom[2].max(1.05);
                        }

                        // Blackbody thermal incandescence light emission (red-hot -> orange -> white-hot)
                        if cell.temp >= 420 {
                            let ht = ((cell.temp - 420) as f32 * (1.0 / 620.0)).clamp(0.0, 1.0);
                            let er = 0.58 + ht * 0.88;
                            let eg = 0.14 + ht * 0.84;
                            let eb = 0.04 + (ht - 0.45).max(0.0) * 1.15;
                            emit[0] = emit[0].max(er);
                            emit[1] = emit[1].max(eg);
                            emit[2] = emit[2].max(eb);
                            bloom[0] = bloom[0].max(er * 0.85);
                            bloom[1] = bloom[1].max(eg * 0.78);
                            bloom[2] = bloom[2].max(eb * 0.72);
                        }
                    }
                }

                // Electric Cherenkov blue glow [40, 165, 255] when nuclear sources share a block with Water/HeavyWater
                if has_nuclear && has_water {
                    let cr = 40.0 * INV_EMISSION_SCALE * 1.18;
                    let cg = 165.0 * INV_EMISSION_SCALE * 1.18;
                    let cb = 255.0 * INV_EMISSION_SCALE * 1.18;
                    emit[0] = emit[0].max(cr);
                    emit[1] = emit[1].max(cg);
                    emit[2] = emit[2].max(cb);
                    bloom[0] = bloom[0].max(cr * 0.95);
                    bloom[1] = bloom[1].max(cg * 0.95);
                    bloom[2] = bloom[2].max(cb * 0.95);
                }

                solid_row[lx] = solid_hits as f32 * INV_LIGHT_CELL_AREA;
                bloom_row[lx] = bloom;

                if sky_hits >= 6 {
                    emit[0] = emit[0].max(sun_light[0]);
                    emit[1] = emit[1].max(sun_light[1]);
                    emit[2] = emit[2].max(sun_light[2]);
                }

                light_row[lx] = emit;
            }
        });

    // Explorer's cozy warm lantern aura with gentle organic flicker
    if state.camera_mode == CameraMode::Explorer {
        let c = player.center();
        let rel_x = c.x - origin_x as f32;
        let rel_y = c.y - origin_y as f32;
        if rel_x >= 0.0 && rel_y >= 0.0 {
            let px = (rel_x as usize) / LIGHT_SCALE;
            let py = (rel_y as usize) / LIGHT_SCALE;
            if px < w && py < h {
                let t = grid.tick as f32;
                let flicker = 1.0 + 0.045 * (t * 0.13).sin() + 0.025 * (t * 0.31).cos();
                let pi = py * w + px;
                target.light_a[pi][0] = target.light_a[pi][0].max(1.06 * flicker);
                target.light_a[pi][1] = target.light_a[pi][1].max(0.88 * flicker);
                target.light_a[pi][2] = target.light_a[pi][2].max(0.60 * flicker);
                // Soft warm lantern bloom
                target.bloom_a[pi][0] = target.bloom_a[pi][0].max(0.55 * flicker);
                target.bloom_a[pi][1] = target.bloom_a[pi][1].max(0.42 * flicker);
                target.bloom_a[pi][2] = target.bloom_a[pi][2].max(0.22 * flicker);
            }
        }
    }

    // 2. Fast directional sweep + diffusion (4 passes: TL->BR, BR->TL, twice)
    for _pass in 0..2 {
        // Forward sweep (top-left to bottom-right)
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let atten = 0.90 - target.solid_map[i] * 0.24;
                let mut l = target.light_a[i];
                if x > 0 {
                    let n = target.light_a[i - 1];
                    l[0] = l[0].max(n[0] * atten);
                    l[1] = l[1].max(n[1] * atten);
                    l[2] = l[2].max(n[2] * atten);
                }
                if y > 0 {
                    let n = target.light_a[i - w];
                    let v_atten = if target.solid_map[i] < 0.25 {
                        0.96
                    } else {
                        atten
                    };
                    l[0] = l[0].max(n[0] * v_atten);
                    l[1] = l[1].max(n[1] * v_atten);
                    l[2] = l[2].max(n[2] * v_atten);
                }
                target.light_a[i] = l;
            }
        }
        // Backward sweep (bottom-right to top-left)
        for y in (0..h).rev() {
            for x in (0..w).rev() {
                let i = y * w + x;
                let atten = 0.90 - target.solid_map[i] * 0.24;
                let mut l = target.light_a[i];
                if x + 1 < w {
                    let n = target.light_a[i + 1];
                    l[0] = l[0].max(n[0] * atten);
                    l[1] = l[1].max(n[1] * atten);
                    l[2] = l[2].max(n[2] * atten);
                }
                if y + 1 < h {
                    let n = target.light_a[i + w];
                    l[0] = l[0].max(n[0] * atten);
                    l[1] = l[1].max(n[1] * atten);
                    l[2] = l[2].max(n[2] * atten);
                }
                target.light_a[i] = l;
            }
        }
    }

    // 3. Parallel soft box blur pass on lightmap + 2-tap atmospheric bloom spread
    {
        let light_src = &target.light_a;
        let bloom_src = &target.bloom_a;
        target
            .light_b
            .par_chunks_mut(w)
            .zip(target.bloom_b.par_chunks_mut(w))
            .enumerate()
            .for_each(|(y, (light_out, bloom_out))| {
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(h - 1);
                for x in 0..w {
                    let xm = x.saturating_sub(1);
                    let xp = (x + 1).min(w - 1);
                    let idx = y * w + x;
                    let c = light_src[idx];
                    let l = light_src[y * w + xm];
                    let r = light_src[y * w + xp];
                    let u = light_src[ym * w + x];
                    let d = light_src[yp * w + x];
                    light_out[x] = [
                        (c[0] * 2.0 + l[0] + r[0] + u[0] + d[0]) * INV_BLUR_WEIGHT,
                        (c[1] * 2.0 + l[1] + r[1] + u[1] + d[1]) * INV_BLUR_WEIGHT,
                        (c[2] * 2.0 + l[2] + r[2] + u[2] + d[2]) * INV_BLUR_WEIGHT,
                    ];

                    let bc = bloom_src[idx];
                    let bl = bloom_src[y * w + xm];
                    let br = bloom_src[y * w + xp];
                    let bu = bloom_src[ym * w + x];
                    let bd = bloom_src[yp * w + x];
                    bloom_out[x] = [
                        (bc[0] * 2.0 + bl[0] + br[0] + bu[0] + bd[0]) * INV_BLUR_WEIGHT,
                        (bc[1] * 2.0 + bl[1] + br[1] + bu[1] + bd[1]) * INV_BLUR_WEIGHT,
                        (bc[2] * 2.0 + bl[2] + br[2] + bu[2] + bd[2]) * INV_BLUR_WEIGHT,
                    ];
                }
            });
    }
    // Second parallel soft blur pass on bloom (bloom_b -> bloom_a, then swap)
    {
        let bloom_src = &target.bloom_b;
        target
            .bloom_a
            .par_chunks_mut(w)
            .enumerate()
            .for_each(|(y, bloom_out)| {
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(h - 1);
                for x in 0..w {
                    let xm = x.saturating_sub(1);
                    let xp = (x + 1).min(w - 1);
                    let idx = y * w + x;
                    let bc = bloom_src[idx];
                    let bl = bloom_src[y * w + xm];
                    let br = bloom_src[y * w + xp];
                    let bu = bloom_src[ym * w + x];
                    let bd = bloom_src[yp * w + x];
                    bloom_out[x] = [
                        (bc[0] * 2.0 + bl[0] + br[0] + bu[0] + bd[0]) * INV_BLUR_WEIGHT,
                        (bc[1] * 2.0 + bl[1] + br[1] + bu[1] + bd[1]) * INV_BLUR_WEIGHT,
                        (bc[2] * 2.0 + bl[2] + br[2] + bu[2] + bd[2]) * INV_BLUR_WEIGHT,
                    ];
                }
            });
    }
    std::mem::swap(&mut target.bloom_a, &mut target.bloom_b);
}

/// Computes the coarse 2D ionizing radiation field with shielding shadows behind Lead,
/// Concrete, and ControlRod, active when `state.radiation_vision` is enabled.
fn compute_radiation_map(
    grid: &WorldGrid,
    origin_x: i32,
    origin_y: i32,
    target: &mut WorldRenderTarget,
) {
    let w = LIGHT_W;
    let h = LIGHT_H;

    // 1. Parallel coarse sampling of radiation emission & shielding density
    target
        .rad_a
        .par_chunks_mut(w)
        .zip(target.shield_map.par_chunks_mut(w))
        .enumerate()
        .for_each(|(ly, (rad_row, shield_row))| {
            let mut cached_key: (i32, i32) = (i32::MIN, i32::MIN);
            let mut cached_chunk: Option<&Chunk> = None;
            let gy0 = origin_y + (ly * LIGHT_SCALE) as i32;

            for lx in 0..w {
                let gx0 = origin_x + (lx * LIGHT_SCALE) as i32;
                let mut max_rad = 0.0f32;
                let mut rad_sum = 0.0f32;
                let mut shield_sum = 0.0f32;

                for dy in 0..LIGHT_SCALE as i32 {
                    let gy = gy0 + dy;
                    let cy = gy.div_euclid(CHUNK_SIZE_I32);
                    let cly = gy.rem_euclid(CHUNK_SIZE_I32) as usize;
                    let row_off = cly * CHUNK_SIZE;

                    for dx in 0..LIGHT_SCALE as i32 {
                        let gx = gx0 + dx;
                        let cx = gx.div_euclid(CHUNK_SIZE_I32);
                        let clx = gx.rem_euclid(CHUNK_SIZE_I32) as usize;

                        let key = (cx, cy);
                        if key != cached_key {
                            cached_key = key;
                            cached_chunk = grid.chunks.get(&key);
                        }

                        let cell = match cached_chunk {
                            Some(ch) => ch.cells[row_off + clx],
                            None => Cell::air(),
                        };

                        if cell.is_empty() {
                            continue;
                        }

                        let props = cell.mat.props();
                        if props.radiation_emission > 0 {
                            let r = props.radiation_emission as f32 * (1.0 / 255.0);
                            max_rad = max_rad.max(r);
                            rad_sum += r;
                        }
                        if props.radiation_shielding > 0 {
                            shield_sum += props.radiation_shielding as f32 * 0.01;
                        }
                    }
                }

                // Dense radioactive cores intensify slightly above 1.0 for white-hot Geiger peaks
                let boosted = (max_rad + (rad_sum - max_rad).max(0.0) * 0.06).min(1.45);
                rad_row[lx] = boosted;
                shield_row[lx] = (shield_sum * INV_LIGHT_CELL_AREA).clamp(0.0, 1.0);
            }
        });

    // 2. 2-pass directional attenuation sweep casting sharp shadows behind Lead/Concrete/ControlRod
    for _pass in 0..2 {
        // Forward sweep (top-left -> bottom-right)
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let atten = (0.93 - target.shield_map[i] * 0.55).clamp(0.12, 0.95);
                let mut r = target.rad_a[i];
                if x > 0 {
                    r = r.max(target.rad_a[i - 1] * atten);
                }
                if y > 0 {
                    r = r.max(target.rad_a[i - w] * atten);
                }
                target.rad_a[i] = r;
            }
        }
        // Backward sweep (bottom-right -> top-left)
        for y in (0..h).rev() {
            for x in (0..w).rev() {
                let i = y * w + x;
                let atten = (0.93 - target.shield_map[i] * 0.55).clamp(0.12, 0.95);
                let mut r = target.rad_a[i];
                if x + 1 < w {
                    r = r.max(target.rad_a[i + 1] * atten);
                }
                if y + 1 < h {
                    r = r.max(target.rad_a[i + w] * atten);
                }
                target.rad_a[i] = r;
            }
        }
    }

    // 3. Parallel box blur into rad_b
    let rad_src = &target.rad_a;
    target
        .rad_b
        .par_chunks_mut(w)
        .enumerate()
        .for_each(|(y, rad_out)| {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            for x in 0..w {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);
                let c = rad_src[y * w + x];
                let l = rad_src[y * w + xm];
                let r = rad_src[y * w + xp];
                let u = rad_src[ym * w + x];
                let d = rad_src[yp * w + x];
                rad_out[x] = (c * 2.0 + l + r + u + d) * INV_BLUR_WEIGHT;
            }
        });
}

#[inline]
fn sample_radiation(rad: &[f32], vx: usize, row: LightRowParams) -> f32 {
    let fx = (vx as f32 + 0.5) * INV_LIGHT_SCALE - 0.5;
    let x0 = (fx.floor() as isize).clamp(0, (LIGHT_W - 1) as isize) as usize;
    let x1 = (x0 + 1).min(LIGHT_W - 1);
    let tx = (fx - x0 as f32).clamp(0.0, 1.0);
    let ty = row.ty;

    let r00 = rad[row.row0 + x0];
    let r10 = rad[row.row0 + x1];
    let r01 = rad[row.row1 + x0];
    let r11 = rad[row.row1 + x1];

    let top = r00 + (r10 - r00) * tx;
    let bot = r01 + (r11 - r01) * tx;
    top + (bot - top) * ty
}

/// Maps ionizing radiation field intensity (0.0..=1.35) to a Geiger/Cherenkov false-color ramp:
/// `[14,20,30]` -> `[24,175,68]` -> `[190,250,48]` -> `[255,95,225]` -> `[255,250,255]`.
#[inline]
fn radiation_palette_rgb(rad: f32) -> [f32; 3] {
    if rad <= 0.02 {
        [14.0, 20.0, 30.0]
    } else if rad < 0.28 {
        let t = (rad - 0.02) * (1.0 / 0.26);
        lerp_rgb([14.0, 20.0, 30.0], [24.0, 175.0, 68.0], t)
    } else if rad < 0.58 {
        let t = (rad - 0.28) * (1.0 / 0.30);
        lerp_rgb([24.0, 175.0, 68.0], [190.0, 250.0, 48.0], t)
    } else if rad < 0.92 {
        let t = (rad - 0.58) * (1.0 / 0.34);
        lerp_rgb([190.0, 250.0, 48.0], [255.0, 95.0, 225.0], t)
    } else {
        let t = ((rad - 0.92) * (1.0 / 0.42)).clamp(0.0, 1.0);
        lerp_rgb([255.0, 95.0, 225.0], [255.0, 250.0, 255.0], t)
    }
}

#[inline]
fn sample_light_and_bloom(
    light: &[[f32; 3]],
    bloom: &[[f32; 3]],
    vx: usize,
    row: LightRowParams,
) -> ([f32; 3], [f32; 3]) {
    let fx = (vx as f32 + 0.5) * INV_LIGHT_SCALE - 0.5;
    let x0 = (fx.floor() as isize).clamp(0, (LIGHT_W - 1) as isize) as usize;
    let x1 = (x0 + 1).min(LIGHT_W - 1);
    let tx = (fx - x0 as f32).clamp(0.0, 1.0);
    let ty = row.ty;

    let i00 = row.row0 + x0;
    let i10 = row.row0 + x1;
    let i01 = row.row1 + x0;
    let i11 = row.row1 + x1;

    let c00 = light[i00];
    let c10 = light[i10];
    let c01 = light[i01];
    let c11 = light[i11];

    let t0 = c00[0] + (c10[0] - c00[0]) * tx;
    let b0 = c01[0] + (c11[0] - c01[0]) * tx;
    let t1 = c00[1] + (c10[1] - c00[1]) * tx;
    let b1 = c01[1] + (c11[1] - c01[1]) * tx;
    let t2 = c00[2] + (c10[2] - c00[2]) * tx;
    let b2 = c01[2] + (c11[2] - c01[2]) * tx;

    // Cool deep-indigo ambient shadow floor in dark caves for Noita-style warm-vs-cool contrast
    let l = [
        (t0 + (b0 - t0) * ty).max(0.10),
        (t1 + (b1 - t1) * ty).max(0.12),
        (t2 + (b2 - t2) * ty).max(0.19),
    ];

    let e00 = bloom[i00];
    let e10 = bloom[i10];
    let e01 = bloom[i01];
    let e11 = bloom[i11];

    let bt0 = e00[0] + (e10[0] - e00[0]) * tx;
    let bb0 = e01[0] + (e11[0] - e01[0]) * tx;
    let bt1 = e00[1] + (e10[1] - e00[1]) * tx;
    let bb1 = e01[1] + (e11[1] - e01[1]) * tx;
    let bt2 = e00[2] + (e10[2] - e00[2]) * tx;
    let bb2 = e01[2] + (e11[2] - e01[2]) * tx;

    let b = [
        bt0 + (bb0 - bt0) * ty,
        bt1 + (bb1 - bt1) * ty,
        bt2 + (bb2 - bt2) * ty,
    ];

    (l, b)
}

#[inline]
fn shade_cell(cell: Cell, above_mat: MaterialId, gx: i32, gy: i32, tick: u64) -> ([u8; 3], u8) {
    let props = cell.mat.props();
    let mut r = props.base_color[0] as i32;
    let mut g = props.base_color[1] as i32;
    let mut b = props.base_color[2] as i32;
    let var = cell.color_var as i32 - 128; // -128..127
    let ux = gx as u64;
    let uy = gy as u64;
    let exposed_top = above_mat == MaterialId::Air || above_mat.is_gas();

    match cell.mat {
        MaterialId::Stone => {
            let strata = (((gy + gx.div_euclid(9)).div_euclid(5)) & 3) * 6 - 9;
            let grain = var / 8;
            r += strata + grain;
            g += strata + grain;
            b += strata + grain + 2;
        }
        MaterialId::Dirt | MaterialId::Mud => {
            let grain = var / 6;
            r += grain;
            g += grain * 3 / 4;
            b += grain / 2;
        }
        MaterialId::Grass | MaterialId::Leaves | MaterialId::Plant => {
            let grain = var / 5;
            r += grain / 2;
            g += grain;
            b += grain / 3;
        }
        MaterialId::Wood => {
            let ring = (((gx.wrapping_mul(3) + gy.div_euclid(7)) & 7) - 4) * 4;
            r += ring + var / 12;
            g += ring * 3 / 4 + var / 14;
            b += ring / 2;
        }
        MaterialId::Brick => {
            let row = gy.div_euclid(4);
            let mortar =
                (gy.rem_euclid(4) == 0) || ((gx + (row & 1) * 4).rem_euclid(8) == 0);
            if mortar {
                r = 148;
                g = 142;
                b = 136;
            } else {
                let grain = var / 9;
                r += grain;
                g += grain / 2;
                b += grain / 2;
            }
        }
        MaterialId::Steel => {
            // Dark brushed metallic sheen with subtle rivet/plate lines
            let brush = (((gx.wrapping_mul(2) + gy.wrapping_mul(7)) & 7) - 4) * 3;
            let sheen = if ((gx + gy) & 15) == 0 { 22 } else { 0 };
            let seam = if gx.rem_euclid(12) == 0 || gy.rem_euclid(12) == 0 {
                -18
            } else {
                0
            };
            r += brush + sheen + seam + var / 16;
            g += brush + sheen + seam + var / 15 + 2;
            b += brush + sheen + seam + var / 14 + 5;
        }
        MaterialId::Diamond => {
            // Sparkling cyan-white crystalline glints
            let facet = (((gx ^ gy) & 3) - 1) * 14;
            let glint_hash =
                (ux.wrapping_mul(29) ^ uy.wrapping_mul(43)).wrapping_add(tick / 4);
            let glint = if (glint_hash & 15) == 0 {
                125
            } else if (glint_hash & 31) == 7 {
                65
            } else {
                0
            };
            r += facet + glint + var / 10;
            g += facet / 2 + glint + var / 12;
            b += glint / 2 + 12;
        }
        MaterialId::Permafrost => {
            // Frosty crystalline blue with icy diagonal striations
            let crystal = ((((gx - gy) >> 1) & 3) - 1) * 10;
            let frost = if ((ux.wrapping_mul(17) ^ uy.wrapping_mul(23)) & 15) == 0 {
                42
            } else {
                var / 9
            };
            r += crystal + frost;
            g += crystal + frost + 6;
            b += crystal / 2 + frost + 12;
        }
        MaterialId::Sand | MaterialId::Snow | MaterialId::Salt | MaterialId::Gravel => {
            let grain = var / 6;
            r += grain;
            g += grain;
            b += grain;
        }
        MaterialId::Thermite => {
            if (cell.flags & FLAG_ACTIVE) != 0 {
                // Blinding white-hot flash when burning!
                let flick = (((tick + cell.color_var as u64) & 3) as i32) * 8;
                r = 255;
                g = (242 + flick).min(255);
                b = (210 + flick * 2).min(255);
            } else {
                // Rusty iron-oxide grain with silvery aluminum flecks
                let fleck = if ((ux.wrapping_mul(13) ^ uy.wrapping_mul(31)) & 15) == 0 {
                    44
                } else {
                    0
                };
                let grain = var / 6;
                r += grain + fleck;
                g += grain / 2 + fleck;
                b += grain / 2 + fleck;
            }
        }
        MaterialId::Water => {
            let wave = (((ux.wrapping_add(uy.wrapping_mul(2)).wrapping_add(tick / 3)) & 15)
                as i32
                - 8)
                * 2;
            if exposed_top {
                // Crisp shimmering cyan-white surface meniscus / foam highlight!
                let foam = ((ux.wrapping_mul(3).wrapping_add(tick / 4)) & 15) as i32;
                let glint = if foam <= 2 { 52 } else if foam <= 5 { 24 } else { 0 };
                r = 128 + wave / 2 + glint;
                g = 212 + wave + glint;
                b = 250 + glint / 2;
            } else if above_mat == MaterialId::Water {
                // Gently deepened blue-teal tone for submerged depth
                r += wave / 2 - 9;
                g += wave - 5;
                b += wave + var / 12 + 4;
            } else {
                r += wave / 2;
                g += wave;
                b += wave + var / 12;
            }
        }
        MaterialId::Oil => {
            let sheen = (((ux.wrapping_add(uy.wrapping_mul(2)).wrapping_add(tick / 5)) & 15)
                as i32
                - 8)
                .abs();
            r += sheen + var / 14;
            g += sheen / 2 + var / 14;
            b += sheen * 2 + var / 12;
        }
        MaterialId::Lava => {
            let pulse = (((ux.wrapping_mul(3)
                .wrapping_add(uy.wrapping_mul(5))
                .wrapping_add(tick / 2))
                & 31) as i32
                - 16)
                .abs();
            let hot = if pulse >= 14 { 28 } else { 0 };
            if exposed_top {
                // Incandescent yellow-white molten surface crust!
                r = 255;
                g = (206 + pulse * 3 + hot).min(255);
                b = (108 + pulse * 6 + hot).min(242);
            } else {
                // Deeper rich crimson-orange molten core
                r = 248;
                g = 56 + pulse * 7 + hot + var / 10;
                b = 10 + pulse * 2 + hot / 2;
            }
        }
        MaterialId::Acid => {
            let bubble = (((ux.wrapping_mul(5)
                .wrapping_add(uy.wrapping_mul(3))
                .wrapping_add(tick / 2))
                & 15) as i32
                - 8)
                .abs();
            let fizz = if ((ux.wrapping_mul(13) ^ uy.wrapping_mul(7))
                .wrapping_add(tick / 3)
                & 31)
                == 0
            {
                52
            } else {
                0
            };
            let rim = if exposed_top { 30 } else { 0 };
            r += bubble * 3 + fizz + rim;
            g += bubble * 4 + fizz / 2 + var / 10 + rim;
            b += var / 16 + rim / 2;
        }
        MaterialId::Cryo => {
            let ripple = (((ux.wrapping_mul(2)
                .wrapping_add(uy.wrapping_mul(3))
                .wrapping_add(tick / 4))
                & 15) as i32
                - 8)
                * 2;
            let sparkle = if ((ux.wrapping_mul(19) ^ uy.wrapping_mul(11))
                .wrapping_add(tick / 4)
                & 63)
                == 0
            {
                78
            } else {
                0
            };
            let rim = if exposed_top { 28 } else { 0 };
            r += ripple / 2 + sparkle + rim;
            g += ripple + sparkle + var / 10 + rim;
            b += ripple + sparkle / 2 + 12 + rim / 2;
        }
        MaterialId::Mercury => {
            // Bright liquid chrome silver shimmer
            let wave = (((ux.wrapping_mul(2)
                .wrapping_add(uy.wrapping_mul(3))
                .wrapping_add(tick / 2))
                & 15) as i32
                - 8)
                * 4;
            let spec = if ((ux.wrapping_add(uy.wrapping_mul(2)).wrapping_add(tick / 3)) & 15) == 0 {
                48
            } else {
                0
            };
            r += wave + spec + var / 16;
            g += wave + spec + var / 16 + 3;
            b += wave + spec + var / 14 + 8;
        }
        MaterialId::Slime => {
            // Bubbly translucent toxic-emerald wobble
            let wobble = (((ux.wrapping_add(uy.wrapping_mul(2)).wrapping_add(tick / 6)) & 15)
                as i32
                - 8)
                .abs()
                * 3;
            let bubble = if ((ux.wrapping_mul(11) ^ uy.wrapping_mul(17))
                .wrapping_add(tick / 8)
                & 31)
                == 0
            {
                58
            } else {
                0
            };
            r += wobble + bubble + var / 10;
            g += wobble * 2 + bubble + var / 9;
            b += bubble / 2 + var / 14;
        }
        MaterialId::Honey => {
            // Rich amber golden sheen
            let gleam = (((ux.wrapping_add(uy).wrapping_add(tick / 8)) & 15) as i32 - 8).abs() * 3;
            r += gleam + var / 12;
            g += gleam * 2 / 3 + var / 12;
            b += gleam / 4;
        }
        MaterialId::Nitro => {
            // Pulsing mint-green volatile glow
            let pulse = (((tick / 3 + (cell.color_var as u64 >> 2)) & 15) as i32 - 8).abs() * 5;
            r += pulse / 2 + var / 12;
            g += pulse + var / 10;
            b += pulse + var / 12;
        }
        MaterialId::Napalm => {
            // Roaring sticky orange-red flames
            let churn = (((ux.wrapping_mul(3)
                .wrapping_add(uy.wrapping_mul(4))
                .wrapping_add(tick))
                & 15) as i32
                - 8)
                .abs();
            r = 255;
            g = 68 + churn * 16 + var / 10;
            b = 14 + churn * 4;
        }
        MaterialId::Hydrogen => {
            // Delicate translucent pink-violet shimmer
            let shimmer = (((ux.wrapping_add(uy).wrapping_add(tick / 3)) & 15) as i32 - 8) * 3;
            r += shimmer + var / 12;
            g += shimmer + var / 10;
            b += shimmer + 8;
        }
        MaterialId::Bubble => {
            // Iridescent soap-bubble rim shimmer
            let irid = ((ux.wrapping_add(uy.wrapping_mul(2)).wrapping_add(tick / 4)) & 7) as i32;
            let (ir, ig, ib) = match irid {
                0 | 1 => (42, 18, 36),
                2 | 3 => (12, 36, 48),
                4 | 5 => (34, 42, 18),
                _ => (24, 24, 28),
            };
            r += ir + var / 16;
            g += ig + var / 16;
            b += ib + var / 16;
        }
        MaterialId::Fire => {
            let t = (cell.life as i32).min(45);
            r = 255;
            g = (90 + t * 4 + var / 10).clamp(60, 255);
            b = (15 + (t - 22).max(0) * 6).clamp(0, 180);
        }
        MaterialId::Plasma => {
            // Electric violet-white crackling arcs
            let arc = ((ux.wrapping_mul(19) ^ uy.wrapping_mul(37)).wrapping_add(tick * 3)) & 7;
            if arc == 0 {
                r = 255;
                g = 248;
                b = 255;
            } else if arc <= 2 {
                r = 238;
                g = 158;
                b = 255;
            } else {
                r = 188 + var / 8;
                g = 76 + var / 10;
                b = 255;
            }
        }
        MaterialId::C4 => {
            // Beige plastic explosive block with tiny blinking red LED pixel
            let led = gx.rem_euclid(5) == 2 && gy.rem_euclid(5) == 2;
            if led {
                if ((tick / 16) & 1) == 0 {
                    r = 255;
                    g = 28;
                    b = 28;
                } else {
                    r = 95;
                    g = 24;
                    b = 24;
                }
            } else {
                let grain = var / 10;
                r += grain;
                g += grain;
                b += grain;
            }
        }
        MaterialId::Fuse => {
            if (cell.flags & FLAG_BURNING) != 0 {
                // Bright sizzling spark tip when burning!
                let flick = ((tick + cell.color_var as u64) & 3) as i32;
                r = 255;
                g = 215 + flick * 12;
                b = 110 + flick * 35;
            } else {
                // Braided rope pattern
                let braid = if ((gx + gy) & 1) == 0 { 16 } else { -16 };
                r += braid + var / 14;
                g += braid * 3 / 4 + var / 14;
                b += braid / 2 + var / 16;
            }
        }
        MaterialId::Firework => {
            if (cell.flags & FLAG_ACTIVE) != 0 {
                // Blinding festive streak when launched!
                let phase = ((tick + cell.color_var as u64) & 3) as i32;
                r = 255;
                g = 200 + phase * 18;
                b = 140 + (3 - phase) * 35;
            } else {
                // Festive magenta-gold diagonal stripe
                let stripe = (gx + gy).rem_euclid(4) == 0;
                if stripe {
                    r = 255;
                    g = 216;
                    b = 78;
                } else {
                    r += var / 10;
                    g += var / 12;
                    b += var / 10;
                }
            }
        }
        MaterialId::Fungus => {
            // Glowing bioluminescent purple caps
            let pulse = (((tick / 5 + (cell.color_var as u64 >> 1)) & 15) as i32 - 8).abs() * 4;
            let spot = if ((ux.wrapping_mul(7) ^ uy.wrapping_mul(13)) & 7) == 0 {
                38
            } else {
                0
            };
            r += pulse + spot + var / 9;
            g += pulse / 2 + spot + var / 10;
            b += pulse + spot / 2 + 12;
        }
        MaterialId::Glowstone => {
            let pulse = (((tick / 4 + (cell.color_var as u64)) & 15) as i32 - 8).abs() * 3;
            r = 255;
            g = 212 + pulse;
            b = 110 + pulse * 2;
        }
        MaterialId::Gold => {
            let glint = if ((ux.wrapping_add(uy).wrapping_add(tick / 5)) & 31) == 0 {
                40
            } else {
                var / 7
            };
            r += glint;
            g += glint;
            b += glint / 2;
        }
        MaterialId::Sponge => {
            let pore = if ((gx ^ gy) & 3) == 0 { -22 } else { var / 10 };
            let wet = if (cell.flags & FLAG_WET) != 0 { -35 } else { 0 };
            r += pore + wet;
            g += pore + wet;
            b += pore + wet / 2;
        }
        MaterialId::Torch => {
            // Wooden handle + flickering golden flame top
            if gy.rem_euclid(3) == 2 {
                r = 128 + var / 12;
                g = 82 + var / 14;
                b = 44;
            } else {
                let flick = (((tick / 2 + cell.color_var as u64) & 7) as i32 - 4) * 10;
                r = 255;
                g = (195 + flick).clamp(130, 255);
                b = (78 + flick * 2).clamp(25, 220);
            }
        }
        MaterialId::Bouncy => {
            // Vibrant neon-magenta bouncy gel with glossy highlight
            let hi = if ((gx + gy) & 7) == 0 { 44 } else { 0 };
            let pulse = (((tick / 6 + (cell.color_var as u64 >> 3)) & 7) as i32) * 3;
            r = (r + hi + pulse + var / 14).min(255);
            g = (g + hi + var / 14).min(255);
            b = (b + hi + pulse + var / 12).min(255);
        }
        MaterialId::Cloner => {
            // Golden-trimmed mechanical emitter
            let border = gx.rem_euclid(4) == 0 || gy.rem_euclid(4) == 0;
            if border {
                let sheen = (((tick / 6 + ux.wrapping_add(uy)) & 7) as i32) * 4;
                r = 238 + sheen / 2;
                g = 196 + sheen / 2;
                b = 72 + sheen;
            } else if cell.life > 0 {
                // Core pulses with a hint of the cloned material's color!
                let cloned = MaterialId::from_u8(cell.life as u8).props().base_color;
                let pulse = (((tick / 4) & 7) as i32 - 4).abs() * 8;
                r = (cloned[0] as i32 + 230) / 2 + pulse;
                g = (cloned[1] as i32 + 190) / 2 + pulse;
                b = (cloned[2] as i32 + 80) / 2 + pulse;
            } else {
                let pulse = (((tick / 5) & 7) as i32 - 4).abs() * 6;
                r = 120 + pulse;
                g = 96 + pulse;
                b = 48 + pulse;
            }
        }
        MaterialId::Void => {
            // Deep swirling purple-black singularity
            let swirl = ((ux.wrapping_mul(5)
                .wrapping_add(uy.wrapping_mul(7))
                .wrapping_sub(tick / 2))
                & 15) as i32;
            if swirl == 0 || swirl == 1 {
                r = 112;
                g = 34;
                b = 175;
            } else if swirl == 2 {
                r = 56;
                g = 18;
                b = 92;
            } else {
                r = 14 + var / 28;
                g = 6 + var / 32;
                b = 24 + var / 24;
            }
        }
        MaterialId::Tnt => {
            // Subtle band pattern like classic TNT!
            let band = gy.rem_euclid(6);
            if band == 2 || band == 3 {
                r = 235;
                g = 225;
                b = 210;
            } else {
                r += var / 12;
            }
        }
        MaterialId::Copper => {
            // Warm metallic sheen with diagonal copper luster
            let brush = (((gx.wrapping_mul(2) + gy.wrapping_mul(5)) & 7) - 4) * 4;
            let sheen = if ((gx + gy * 2) & 15) <= 1 { 34 } else { 0 };
            r += brush + sheen + var / 14;
            g += brush * 3 / 4 + sheen * 3 / 4 + var / 16;
            b += brush / 2 + sheen / 2 + var / 18;
        }
        MaterialId::Rubber => {
            // Matte dark charcoal with subtle raised grip dots
            let dot = if gx.rem_euclid(3) == 1 && gy.rem_euclid(3) == 1 {
                11
            } else {
                -3
            };
            r += dot + var / 20;
            g += dot + var / 20;
            b += dot + var / 18 + 2;
        }
        MaterialId::Ceramic => {
            // Cream refractory brick pattern
            let row = gy.div_euclid(4);
            let mortar =
                (gy.rem_euclid(4) == 0) || ((gx + (row & 1) * 4).rem_euclid(8) == 0);
            if mortar {
                r = 166;
                g = 152;
                b = 132;
            } else {
                let grain = var / 12;
                r += grain;
                g += grain;
                b += grain * 3 / 4;
            }
        }
        MaterialId::Silicon => {
            // Bluish-silver wafer grid that glows cyan when temp >= 60°C (conducting!)
            let grid_line = gx.rem_euclid(4) == 0 || gy.rem_euclid(4) == 0;
            if cell.temp >= 60 {
                let pulse = (((tick / 3 + (ux ^ uy)) & 7) as i32 - 4).abs() * 6;
                if grid_line {
                    r = 110 + pulse;
                    g = 242 + pulse / 2;
                    b = 255;
                } else {
                    r = 58 + pulse / 2 + var / 16;
                    g = 186 + pulse + var / 14;
                    b = 235 + pulse / 2;
                }
            } else if grid_line {
                r = 118 + var / 16;
                g = 148 + var / 16;
                b = 178 + var / 14;
            } else {
                let grain = var / 14;
                r += grain;
                g += grain;
                b += grain + 4;
            }
        }
        MaterialId::Battery => {
            // Emerald-green power cell with animated '+' pulse
            let lx = gx.rem_euclid(5);
            let ly = gy.rem_euclid(5);
            let is_plus = (lx == 2 && (1..=3).contains(&ly)) || (ly == 2 && (1..=3).contains(&lx));
            let is_frame = lx == 0 || ly == 0;
            let pulse = (((tick / 4 + (cell.color_var as u64 >> 3)) & 15) as i32 - 8).abs() * 5;
            if is_plus {
                r = 148 + pulse;
                g = 255;
                b = 196 + pulse;
            } else if is_frame {
                r = 34;
                g = 82;
                b = 64;
            } else {
                r += pulse / 2 + var / 14;
                g += pulse + var / 12;
                b += pulse / 2 + var / 14;
            }
        }
        MaterialId::Heater => {
            // Dark coil stripes that glow bright orange when energized/hot
            let is_coil = gy.rem_euclid(3) != 0;
            let energized = (cell.flags & FLAG_ACTIVE) != 0 || cell.life > 0 || cell.temp >= 120;
            if energized && is_coil {
                let heat_t = ((cell.temp - 80).clamp(0, 600) as f32) * (1.0 / 600.0);
                let flick = (((tick / 2 + ux) & 3) as i32) * 8;
                r = (210.0 + heat_t * 45.0) as i32 + flick;
                g = (96.0 + heat_t * 115.0) as i32 + flick;
                b = (24.0 + heat_t * 58.0) as i32;
            } else if is_coil {
                let stripe = if (gx & 1) == 0 { 8 } else { -8 };
                r += stripe + var / 14;
                g += stripe / 2 + var / 16;
                b += var / 18;
            } else {
                r = 56 + var / 18;
                g = 52 + var / 18;
                b = 58 + var / 18;
            }
        }
        MaterialId::Coil => {
            // Wound copper ridges with electric blue spark when life > 10
            let ridge = match gy.rem_euclid(3) {
                0 => 24,
                1 => 4,
                _ => -26,
            };
            let sheen = if ((gx + gy) & 7) == 0 { 22 } else { 0 };
            if cell.life > 10 {
                let spark = ((ux.wrapping_mul(17) ^ uy.wrapping_mul(31)).wrapping_add(tick * 2)) & 7;
                if spark == 0 {
                    r = 168;
                    g = 242;
                    b = 255;
                } else if spark <= 2 {
                    r = 96;
                    g = 196;
                    b = 255;
                } else {
                    r += ridge + sheen + 10;
                    g += ridge + sheen + 28;
                    b += ridge / 2 + 65;
                }
            } else {
                r += ridge + sheen + var / 16;
                g += ridge * 3 / 4 + sheen / 2 + var / 16;
                b += ridge / 2 + var / 18;
            }
        }
        MaterialId::Bearing => {
            // Machined steel hub with radial sheen and raceway rings
            let ring = (gx.rem_euclid(4) == 0) ^ (gy.rem_euclid(4) == 0);
            let spec = if ((gx - gy) & 7) == 0 { 32 } else { 0 };
            let delta = if ring { 18 } else { -12 };
            r += delta + spec + var / 16;
            g += delta + spec + var / 16 + 4;
            b += delta + spec + var / 14 + 10;
        }
        MaterialId::MoltenMetal => {
            // Dazzling white-gold molten flow
            let flow = (((ux.wrapping_mul(3)
                .wrapping_add(uy.wrapping_mul(4))
                .wrapping_add(tick / 2))
                & 15) as i32
                - 8)
                .abs();
            if exposed_top {
                r = 255;
                g = (232 + flow * 3).min(255);
                b = (164 + flow * 8).min(255);
            } else {
                r = 255;
                g = (158 + flow * 9 + var / 12).min(255);
                b = (52 + flow * 10).min(230);
            }
        }
        MaterialId::Alkali => {
            // Glowing cobalt-blue liquid with electric shimmer
            let wave = (((ux.wrapping_mul(3)
                .wrapping_add(uy.wrapping_mul(2))
                .wrapping_add(tick / 3))
                & 15) as i32
                - 8)
                .abs();
            let sparkle = if ((ux.wrapping_mul(11) ^ uy.wrapping_mul(19))
                .wrapping_add(tick / 3)
                & 31)
                == 0
            {
                56
            } else {
                0
            };
            let rim = if exposed_top { 36 } else { 0 };
            r += wave * 2 + sparkle + rim;
            g += wave * 3 + sparkle + rim + var / 12;
            b += wave * 2 + sparkle / 2 + rim + 14;
        }
        MaterialId::Sodium => {
            // Bright silvery-white reactive metallic powder
            let glint = if ((ux.wrapping_mul(13) ^ uy.wrapping_mul(29)).wrapping_add(tick / 6) & 15)
                == 0
            {
                36
            } else {
                0
            };
            let grain = var / 7;
            r += grain + glint;
            g += grain + glint + 2;
            b += grain + glint + 6;
        }
        MaterialId::Oxygen => {
            // Delicate sky-blue gas wisps
            let wisp = (((ux.wrapping_add(uy.wrapping_mul(2)).wrapping_add(tick / 3)) & 15) as i32
                - 8)
                * 3;
            r += wisp / 2 + var / 14;
            g += wisp + var / 12;
            b += wisp + 14;
        }
        MaterialId::Catalyst => {
            // Shimmering gold dust
            let sparkle =
                ((ux.wrapping_mul(23) ^ uy.wrapping_mul(41)).wrapping_add(tick / 2)) & 15;
            let glint = if sparkle == 0 {
                72
            } else if sparkle <= 2 {
                32
            } else {
                0
            };
            r += glint + var / 9;
            g += glint + var / 10;
            b += glint * 2 / 3 + var / 12;
        }
        MaterialId::Algae => {
            // Lush emerald aquatic flecks
            let sway = (((ux.wrapping_mul(3)
                .wrapping_add(uy.wrapping_mul(5))
                .wrapping_add(tick / 8))
                & 15) as i32
                - 8)
                * 2;
            let fleck = if ((ux.wrapping_mul(7) ^ uy.wrapping_mul(11)) & 7) == 0 {
                26
            } else {
                0
            };
            r += sway / 2 + fleck / 2 + var / 10;
            g += sway + fleck + var / 6;
            b += sway / 2 + fleck + var / 10;
        }
        MaterialId::Bacteria => {
            // Vibrant lime-chartreuse living specks
            let wriggle =
                ((ux.wrapping_mul(19) ^ uy.wrapping_mul(13)).wrapping_add(tick / 3)) & 15;
            let speck = if wriggle <= 2 { 44 } else { 0 };
            r += speck + var / 8;
            g += speck + var / 7;
            b += speck / 2 + var / 14;
        }
        MaterialId::Yeast => {
            // Warm cream grains
            let grain = var / 6;
            r += grain;
            g += grain * 5 / 6;
            b += grain * 2 / 3;
        }
        // --- Nuclear & New Chemistry Materials (17 shaders) ---
        MaterialId::Uranium => {
            // Dense olive-green metallic ore with pulsing radioactive crystal veins
            let vein = ((gx.wrapping_mul(3) + gy.wrapping_mul(2)) & 7) == 0;
            let pulse = (((tick / 4 + (ux ^ uy)) & 15) as i32 - 8).abs() * 4;
            if vein {
                r = 128 + pulse;
                g = (224 + pulse * 2).min(255);
                b = 82 + pulse / 2;
            } else {
                let grain = var / 10;
                r += grain + pulse / 3;
                g += grain + pulse + 6;
                b += grain / 2;
            }
        }
        MaterialId::Plutonium => {
            // Intense toxic neon-green fissile core with unstable scintillation flecks
            let pulse = (((tick / 3 + (cell.color_var as u64 >> 2)) & 15) as i32 - 8).abs() * 6;
            let scint = ((ux.wrapping_mul(29) ^ uy.wrapping_mul(43)).wrapping_add(tick * 2)) & 15;
            if scint == 0 {
                r = 225;
                g = 255;
                b = 185;
            } else {
                r += pulse + var / 12;
                g = (g + pulse * 2 + var / 10).min(255);
                b += pulse / 2 + var / 14;
            }
        }
        MaterialId::Radium => {
            // Luminous radioluminescent cyan-mint powder with shimmering glints
            let sparkle = ((ux.wrapping_mul(17) ^ uy.wrapping_mul(31)).wrapping_add(tick / 3)) & 15;
            let glint = if sparkle == 0 {
                72
            } else if sparkle <= 2 {
                34
            } else {
                0
            };
            let pulse = (((tick / 5 + (cell.color_var as u64 >> 3)) & 7) as i32 - 4).abs() * 5;
            r += glint + pulse / 2 + var / 10;
            g = (g + glint + pulse + var / 10).min(255);
            b = (b + glint + pulse + var / 10).min(255);
        }
        MaterialId::Lead => {
            // Heavy dull blue-grey radiation shielding plates with bolted seams
            let seam = gx.rem_euclid(10) == 0 || gy.rem_euclid(10) == 0;
            let rivet = gx.rem_euclid(10) == 2 && gy.rem_euclid(10) == 2;
            let brush = (((gx + gy.wrapping_mul(3)) & 7) - 4) * 2;
            if seam {
                r -= 24;
                g -= 24;
                b -= 20;
            } else if rivet {
                r += 24;
                g += 26;
                b += 30;
            } else {
                r += brush + var / 16;
                g += brush + var / 16;
                b += brush + var / 14 + 4;
            }
        }
        MaterialId::Graphite => {
            // Matte dark hexagonal carbon moderator blocks with soft silvery sheen
            let hex = ((gx.div_euclid(3) + gy.div_euclid(3)) & 1) * 7 - 3;
            let sheen = if ((gx.wrapping_mul(2) - gy) & 15) == 0 {
                18
            } else {
                0
            };
            r += hex + sheen + var / 14;
            g += hex + sheen + var / 14;
            b += hex + sheen + var / 12 + 3;
        }
        MaterialId::ControlRod => {
            // Machined boron-steel vertical absorber rod with segmented warning collars
            let collar = gy.rem_euclid(8) == 0;
            let groove = gx.rem_euclid(4) == 0;
            if collar {
                // Muted hazard steel-gold band
                r = 128 + var / 16;
                g = 114 + var / 16;
                b = 76 + var / 16;
            } else if groove {
                r -= 18;
                g -= 18;
                b -= 14;
            } else {
                let sheen = if ((gx + gy) & 7) == 0 { 16 } else { 0 };
                r += sheen + var / 16;
                g += sheen + var / 16 + 2;
                b += sheen + var / 14 + 8;
            }
        }
        MaterialId::Neutron => {
            // Blinding electric cyan-white zipping particle mote
            let flick = ((tick * 3 + ux.wrapping_mul(11) + uy.wrapping_mul(17)) & 3) as i32;
            r = (210 + flick * 15).min(255);
            g = 255;
            b = 255;
        }
        MaterialId::NuclearWaste => {
            // Bubbling toxic lime-yellow radioactive sludge with dark oily swirls
            let swirl = (((ux.wrapping_mul(3)
                .wrapping_add(uy.wrapping_mul(5))
                .wrapping_sub(tick / 4))
                & 15) as i32
                - 8)
                .abs();
            let bubble = ((ux.wrapping_mul(17) ^ uy.wrapping_mul(29))
                .wrapping_add(tick / 3)
                & 31)
                == 0;
            let oil_streak =
                ((gx.wrapping_mul(2) + gy.wrapping_mul(3) + (tick / 6) as i32) & 7) == 0;
            if bubble {
                // Bright radioactive lime-white gas bubble pop
                r = 228;
                g = 255;
                b = 112;
            } else if oil_streak {
                // Dark toxic oily swirl
                r = (r - 58 + swirl * 2 + var / 14).max(18);
                g = (g - 64 + swirl * 3 + var / 12).max(28);
                b = (b - 22 + swirl + var / 16).max(10);
            } else {
                let rim = if exposed_top { 34 } else { 0 };
                r += swirl * 3 + rim + var / 10;
                g = (g + swirl * 4 + rim + var / 9).min(255);
                b += swirl + rim / 3 + var / 16;
            }
        }
        MaterialId::Mutant => {
            // Pulsing bioluminescent neon-green / alien-violet organic veins
            let phase = (tick / 3) as i32;
            let wave = (((ux.wrapping_mul(5)
                .wrapping_add(uy.wrapping_mul(7))
                .wrapping_add(tick / 4))
                & 15) as i32
                - 8)
                .abs();
            let pulse = (((tick / 4 + (cell.color_var as u64 >> 2)) & 15) as i32 - 8).abs() * 5;
            let vein_hash =
                (gx.wrapping_mul(3) + gy.wrapping_mul(5) + (phase / 2)).rem_euclid(11);
            let vein = vein_hash == 0 || ((gx ^ gy.wrapping_mul(2)) & 7) == 0;
            if vein {
                // Bright pulsing neon-green bioluminescent vein
                r = 92 + pulse + wave * 2;
                g = (220 + pulse * 2 + wave * 2).min(255);
                b = 118 + pulse / 2;
            } else if (vein_hash == 1 || vein_hash == 10) && ((ux ^ uy) & 1) == 0 {
                // Alien violet-magenta organic membrane rim
                r = 168 + pulse + var / 12;
                g = 58 + wave * 3 + var / 14;
                b = (212 + pulse + var / 10).min(255);
            } else {
                // Deep pulsing organic violet-green flesh
                r += pulse / 2 + wave + var / 9;
                g += pulse + wave * 2 + var / 8;
                b += pulse + wave + var / 9 + 18;
            }
        }
        MaterialId::HeavyWater => {
            // Deep cobalt-azure D2O moderator liquid with crisp meniscus & Cherenkov glints
            let wave = (((ux.wrapping_add(uy.wrapping_mul(2)).wrapping_add(tick / 3)) & 15)
                as i32
                - 8)
                * 2;
            let cherenkov = ((ux.wrapping_mul(13) ^ uy.wrapping_mul(23)).wrapping_add(tick / 3)) & 31;
            let glint = if cherenkov == 0 { 58 } else { 0 };
            if exposed_top {
                r = 92 + wave / 2 + glint;
                g = 192 + wave + glint;
                b = 255;
            } else {
                r += wave / 2 + glint / 2 + var / 16;
                g += wave + glint + var / 14;
                b = (b + wave + glint + 10).min(255);
            }
        }
        MaterialId::LiquidLead => {
            // Heavy molten silver-grey metal with slow sluggish ripples & subtle heat sheen
            let wave = (((ux.wrapping_mul(2)
                .wrapping_add(uy.wrapping_mul(3))
                .wrapping_add(tick / 4))
                & 15) as i32
                - 8)
                * 3;
            let heat = ((cell.temp - 330).clamp(0, 400) as i32) / 10;
            let rim = if exposed_top { 26 } else { 0 };
            r += wave + rim + heat + var / 16;
            g += wave + rim + heat / 3 + var / 16;
            b += wave + rim + 4 + var / 14;
        }
        MaterialId::Concrete => {
            // Industrial poured concrete with horizontal formwork seams & fine aggregate speckle
            let seam = gy.rem_euclid(10) == 0;
            let aggregate = if ((ux.wrapping_mul(19) ^ uy.wrapping_mul(37)) & 15) == 0 {
                -14
            } else if ((ux.wrapping_mul(23) ^ uy.wrapping_mul(13)) & 15) == 1 {
                12
            } else {
                0
            };
            let delta = if seam { -16 } else { aggregate };
            r += delta + var / 10;
            g += delta + var / 10;
            b += delta + var / 10;
        }
        MaterialId::Limestone => {
            // Warm pale sedimentary cream-grey strata with tiny mineral flecks
            let strata = (((gy + gx.div_euclid(11)).div_euclid(4)) & 3) * 5 - 7;
            let fleck = if ((ux.wrapping_mul(17) ^ uy.wrapping_mul(29)) & 31) == 0 {
                16
            } else {
                0
            };
            let grain = var / 9;
            r += strata + grain + fleck;
            g += strata + grain + fleck - 1;
            b += strata + grain * 3 / 4 + fleck / 2 - 3;
        }
        MaterialId::Carbide => {
            // Dark speckled crystalline calcium carbide powder with sharp metallic glints
            let glint = if ((ux.wrapping_mul(23) ^ uy.wrapping_mul(31)) & 15) == 0 {
                42
            } else {
                0
            };
            let grain = var / 7;
            r += grain + glint;
            g += grain + glint;
            b += grain + glint + 4;
        }
        MaterialId::Lime => {
            // Bright chalky white-ivory caustic quicklime powder
            let grain = var / 8;
            r += grain;
            g += grain;
            b += grain - 2;
        }
        MaterialId::Rust => {
            // Flaky burnt-orange / reddish-brown iron oxide powder with pitted dark specks
            let pit = if ((ux.wrapping_mul(11) ^ uy.wrapping_mul(19)) & 7) == 0 {
                -22
            } else {
                0
            };
            let grain = var / 6;
            r += grain + pit;
            g += grain * 2 / 3 + pit / 2;
            b += grain / 3 + pit / 3;
        }
        MaterialId::Nitrogen => {
            // Subtle cool pale-blue cryogenic gas wisps
            let wisp = (((ux.wrapping_add(uy.wrapping_mul(2)).wrapping_add(tick / 4)) & 15) as i32
                - 8)
                * 2;
            r += wisp / 2 + var / 16;
            g += wisp + var / 14;
            b += wisp + 10;
        }
        MaterialId::Co2 => {
            // Faint heavy slate-grey gas wisps
            let wisp = (((ux.wrapping_mul(2).wrapping_add(uy).wrapping_add(tick / 5)) & 15) as i32
                - 8)
                * 2;
            r += wisp + var / 14;
            g += wisp + var / 14;
            b += wisp + var / 12 + 3;
        }
        MaterialId::Chlorine => {
            // Toxic swirling yellow-green gas clouds
            let swirl = (((ux.wrapping_mul(3)
                .wrapping_add(uy.wrapping_mul(2))
                .wrapping_add(tick / 3))
                & 15) as i32
                - 8)
                * 3;
            r += swirl + var / 10;
            g += swirl + var / 9 + 6;
            b += swirl / 3 + var / 16;
        }
        _ => {
            let grain = var / 9;
            r += grain;
            g += grain;
            b += grain;
        }
    }

    // Top-rim sunlit highlight on exposed solid/powder terrain edges for crisp silhouette pop!
    if exposed_top && (cell.mat.is_solid() || cell.mat.is_powder()) {
        match cell.mat {
            MaterialId::Grass | MaterialId::Leaves | MaterialId::Plant => {
                r += 20;
                g += 28;
                b += 14;
            }
            MaterialId::Snow
            | MaterialId::Ice
            | MaterialId::Permafrost
            | MaterialId::Diamond
            | MaterialId::Glass => {
                r += 22;
                g += 25;
                b += 28;
            }
            MaterialId::Gold | MaterialId::Sand | MaterialId::Glowstone => {
                r += 26;
                g += 22;
                b += 14;
            }
            _ => {
                r += 20;
                g += 21;
                b += 18;
            }
        }
    }

    // Blackbody Incandescence (Red-Hot Glow!) for ANY solid or powder >= 380°C
    if cell.temp >= 380
        && (cell.mat.is_solid() || cell.mat.is_powder())
        && !matches!(cell.mat, MaterialId::Torch | MaterialId::Ember)
    {
        let (gr, gg, gb, blend) = if cell.temp < 650 {
            let t = (cell.temp - 380) as f32 * (1.0 / 270.0);
            (
                148.0 + t * 98.0,
                14.0 + t * 46.0,
                6.0 + t * 8.0,
                (0.18 + t * 0.56).clamp(0.0, 0.74),
            )
        } else if cell.temp < 950 {
            let t = (cell.temp - 650) as f32 * (1.0 / 300.0);
            (
                246.0 + t * 9.0,
                60.0 + t * 116.0,
                14.0 + t * 32.0,
                0.74 + t * 0.18,
            )
        } else {
            let t = ((cell.temp - 950) as f32 * (1.0 / 450.0)).clamp(0.0, 1.0);
            (
                255.0,
                176.0 + t * 76.0,
                46.0 + t * 174.0,
                0.92 + t * 0.08,
            )
        };
        let rf = r.clamp(0, 255) as f32;
        let gf = g.clamp(0, 255) as f32;
        let bf = b.clamp(0, 255) as f32;
        r = (rf + (gr - rf) * blend) as i32;
        g = (gf + (gg - gf) * blend) as i32;
        b = (bf + (gb - bf) * blend) as i32;
    }

    if (cell.flags & FLAG_BURNING) != 0
        && !matches!(
            cell.mat,
            MaterialId::Fire
                | MaterialId::Ember
                | MaterialId::Plasma
                | MaterialId::Napalm
                | MaterialId::Torch
                | MaterialId::Fuse
        )
    {
        let flick = (((tick + cell.color_var as u64) & 7) as i32) * 14;
        r = (r + 120 + flick).min(255);
        g = (g + 45 + flick / 2).min(255);
        b = (b - 20).max(0);
    }

    (
        [
            r.clamp(0, 255) as u8,
            g.clamp(0, 255) as u8,
            b.clamp(0, 255) as u8,
        ],
        props.alpha,
    )
}

/// Evaluates a single drifting layer of puffy pixel-art clouds using fast integer ellipse math.
/// Returns `Some(shade_t)` where `shade_t` in `0.0..=1.0` controls top-lit vs bottom-shaded color,
/// and `alpha` in `0.0..=1.0` controls soft cloud opacity.
#[inline]
fn sample_cloud_layer(
    px: i32,
    gy: i32,
    band_center_y: i32,
    cell_w: i32,
    seed: u32,
) -> Option<(f32, f32)> {
    let cell_x = px.div_euclid(cell_w);
    let local_x = px.rem_euclid(cell_w);

    // Deterministic hash per cloud cell
    let h = ((cell_x as u32).wrapping_mul(374_761_393) ^ seed.wrapping_mul(668_265_263))
        .wrapping_mul(1_274_126_177);

    // ~62% of cells contain a cloud so sky stays airy and open
    if (h & 7) >= 5 {
        return None;
    }

    let cy = band_center_y + ((h >> 4) & 31) as i32 - 16;
    let dy_base = gy - cy;
    if dy_base < -16 || dy_base > 13 {
        return None;
    }

    let cx_main = cell_w / 2 + (((h >> 9) & 15) as i32 - 8);
    let rx_main = 16 + ((h >> 13) & 7) as i32; // 16..23
    let ry_main = 7 + ((h >> 16) & 3) as i32; // 7..10

    // Three overlapping elliptical puffs form a classic organic cumulus silhouette
    let puffs: [(i32, i32, i32, i32); 3] = [
        (cx_main, 0, rx_main, ry_main),
        (cx_main - rx_main * 5 / 7, 2, rx_main * 2 / 3, ry_main * 3 / 4),
        (cx_main + rx_main * 5 / 7, 1, rx_main * 3 / 4, ry_main * 4 / 5),
    ];

    let mut best_d2 = 2.0f32;
    let mut best_rel_y = 0.0f32;
    for (ox, oy, rx, ry) in puffs {
        let dx = local_x - ox;
        let dy = dy_base - oy;
        // Quick bounding reject
        if dx.abs() > rx || dy.abs() > ry {
            continue;
        }
        let fx = dx as f32 / rx as f32;
        let fy = dy as f32 / ry as f32;
        let d2 = fx * fx + fy * fy;
        if d2 < best_d2 {
            best_d2 = d2;
            best_rel_y = fy;
        }
    }

    if best_d2 <= 1.0 {
        // Soften outer rim for atmospheric blending
        let alpha = ((1.0 - best_d2) * 3.2).clamp(0.0, 0.88);
        // Top of puff -> 1.0 (sunlit cream/gold), bottom -> 0.0 (lavender-blue shade)
        let shade_t = (0.55 - best_rel_y * 0.65).clamp(0.0, 1.0);
        Some((shade_t, alpha))
    } else {
        None
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn bg_color(
    wall: BgWall,
    gx: i32,
    gy: i32,
    vx: usize,
    vy: usize,
    origin_x: i32,
    sky_row_rgb: [f32; 3],
    atmo: &SkyAtmosphere,
    row_has_clouds: bool,
    row_has_mountains: bool,
    mtn_far_y: i32,
    mtn_near_y: i32,
    celestial: CelestialBodies,
    tick: u64,
) -> [u8; 3] {
    let ux = gx as u32;
    let uy = gy as u32;

    match wall {
        BgWall::Sky => {
            let mut r = sky_row_rgb[0];
            let mut g = sky_row_rgb[1];
            let mut b = sky_row_rgb[2];

            // 1. Multi-tier twinkling stars at night (faded near horizon)
            if row_has_mountains
                && atmo.star_alpha > 0.04
                && vy < (VIEW_HEIGHT * 3) / 4
                && gy < mtn_far_y
            {
                let sx = (vx as i32).wrapping_add(origin_x >> 3) as u32;
                let sy = vy as u32;
                let h = (sx.wrapping_mul(374_761_393) ^ sy.wrapping_mul(668_265_263))
                    .wrapping_mul(1_274_126_177);
                let bucket = h & 0x3FF;
                if bucket == 0 {
                    // Hero bright star with warm/cyan tint & twinkle
                    let twinkle =
                        0.68 + 0.32 * (((tick / 5 + (h as u64 >> 10)) & 7) as f32 / 7.0);
                    let bright = 235.0 * atmo.star_alpha * twinkle;
                    let tint = (h >> 14) & 3;
                    let (tr, tg, tb) = match tint {
                        0 => (1.0, 0.94, 0.80), // warm gold star
                        1 => (0.82, 0.94, 1.0), // pale cyan star
                        _ => (0.96, 0.98, 1.0), // crisp white star
                    };
                    r = (r + bright * tr).min(255.0);
                    g = (g + bright * tg).min(255.0);
                    b = (b + bright * tb).min(255.0);
                } else if bucket == 1 || bucket == 2 {
                    // Subtle faint distant stars
                    let twinkle =
                        0.55 + 0.45 * (((tick / 9 + (h as u64 >> 12)) & 3) as f32 / 3.0);
                    let bright = 105.0 * atmo.star_alpha * twinkle;
                    r = (r + bright * 0.85).min(255.0);
                    g = (g + bright * 0.90).min(255.0);
                    b = (b + bright).min(255.0);
                }
            }

            // 2. Enhanced warm glowing Sun with rich golden atmospheric halo
            if celestial.sun_visible {
                let dx = vx as i32 - celestial.sun_x;
                let dy = vy as i32 - celestial.sun_y;
                let d2 = dx * dx + dy * dy;
                if d2 <= 196 {
                    if d2 <= 64 {
                        r = 255.0;
                        g = 252.0;
                        b = 230.0;
                    } else if d2 <= 144 {
                        r = 255.0;
                        g = 232.0;
                        b = 148.0;
                    } else {
                        r = 255.0;
                        g = 202.0;
                        b = 98.0;
                    }
                } else if d2 < 2900 {
                    let glow = 1.0 - (d2 as f32) * (1.0 / 2900.0);
                    let g2 = glow * glow;
                    let boost = 1.0 + atmo.dusk_t * 0.45;
                    r = (r + 142.0 * g2 * boost).min(255.0);
                    g = (g + 96.0 * g2 * boost).min(255.0);
                    b = (b + 42.0 * g2).min(255.0);
                }
            }

            // 3. Enhanced cratered Moon with crisp silver-blue aura
            if celestial.moon_visible {
                let dx = vx as i32 - celestial.moon_x;
                let dy = vy as i32 - celestial.moon_y;
                let d2 = dx * dx + dy * dy;
                if d2 <= 110 {
                    let crater = ((dx - 3) * (dx - 3) + (dy + 2) * (dy + 2) <= 9)
                        || ((dx + 3) * (dx + 3) + (dy - 3) * (dy - 3) <= 5)
                        || ((dx + 1) * (dx + 1) + (dy + 4) * (dy + 4) <= 3);
                    if crater {
                        r = 182.0;
                        g = 196.0;
                        b = 220.0;
                    } else if dx < -5 {
                        // Subtle limb shading
                        r = 204.0;
                        g = 216.0;
                        b = 238.0;
                    } else {
                        r = 236.0;
                        g = 242.0;
                        b = 255.0;
                    }
                } else if d2 < 1600 {
                    let glow = 1.0 - (d2 as f32) * (1.0 / 1600.0);
                    let g2 = glow * glow;
                    r = (r + 48.0 * g2).min(255.0);
                    g = (g + 64.0 * g2).min(255.0);
                    b = (b + 96.0 * g2).min(255.0);
                }
            }

            // 4. Soft drifting parallax clouds in the upper sky (skipped when gy >= -10 || gy < -240)
            if row_has_clouds {
                if gy <= -110 {
                    // Distant high cloud band
                    let px_far = ((gx as f32 * 0.16) as i32).wrapping_add((tick / 14) as i32);
                    if let Some((shade_t, alpha)) = sample_cloud_layer(px_far, gy, -148, 112, 11) {
                        let c = lerp_rgb(atmo.cloud_bot, atmo.cloud_top, shade_t);
                        let a = alpha * 0.72;
                        r = r + (c[0] - r) * a;
                        g = g + (c[1] - g) * a;
                        b = b + (c[2] - b) * a;
                    }
                } else {
                    // Closer lower cloud band
                    let px_near = ((gx as f32 * 0.28) as i32).wrapping_add((tick / 8) as i32);
                    if let Some((shade_t, alpha)) = sample_cloud_layer(px_near, gy, -68, 96, 37) {
                        let c = lerp_rgb(atmo.cloud_bot, atmo.cloud_top, shade_t);
                        let a = alpha * 0.88;
                        r = r + (c[0] - r) * a;
                        g = g + (c[1] - g) * a;
                        b = b + (c[2] - b) * a;
                    }
                }
            }

            // 5. Two-layer Parallax Distant Mountains (skipped when underground: gy > 85)
            if row_has_mountains {
                if gy >= mtn_near_y {
                    let depth = (gy - mtn_near_y).min(48) as f32 * (1.0 / 48.0);
                    let base = if gy - mtn_near_y <= 1 {
                        atmo.mtn_near_rim
                    } else {
                        // Subtle atmospheric mist softening toward the base
                        lerp_rgb(atmo.mtn_near, atmo.horizon, depth * 0.16)
                    };
                    r = base[0];
                    g = base[1];
                    b = base[2];
                } else if gy >= mtn_far_y {
                    let depth = (gy - mtn_far_y).min(56) as f32 * (1.0 / 56.0);
                    let base = if gy - mtn_far_y <= 1 {
                        atmo.mtn_far_rim
                    } else {
                        lerp_rgb(atmo.mtn_far, atmo.horizon, depth * 0.24)
                    };
                    r = base[0];
                    g = base[1];
                    b = base[2];
                }
            }

            [r as u8, g as u8, b as u8]
        }
        BgWall::Dirt => {
            // Layered earthy sedimentary strata with subtle pebble flecks
            let strata = (((gy + gx.div_euclid(11)).div_euclid(5)) & 3) * 3 - 4;
            let n = (((ux.wrapping_mul(17) ^ uy.wrapping_mul(31)) & 15) as i32) - 8;
            let fleck = if ((ux.wrapping_mul(43) ^ uy.wrapping_mul(19)) & 31) == 0 {
                -7
            } else {
                0
            };
            [
                (45 + strata + n / 2 + fleck).clamp(0, 255) as u8,
                (32 + strata * 2 / 3 + n / 3 + fleck).clamp(0, 255) as u8,
                (23 + strata / 2 + n / 4).clamp(0, 255) as u8,
            ]
        }
        BgWall::Stone => {
            // Tactile horizontal rock strata + staggered carved masonry seams
            let row = gy.div_euclid(8);
            let strata = ((row & 3) * 3) - 4;
            let seam = (gy.rem_euclid(8) == 0)
                || ((gx + (row & 1) * 7).rem_euclid(14) == 0 && (ux ^ uy) & 3 != 0);
            let seam_d = if seam { -7 } else { 0 };
            let n = (((ux.wrapping_mul(23) ^ uy.wrapping_mul(13)) & 15) as i32) - 8;
            [
                (36 + strata + seam_d + n / 2).clamp(0, 255) as u8,
                (38 + strata + seam_d + n / 2).clamp(0, 255) as u8,
                (46 + strata + seam_d + n / 2).clamp(0, 255) as u8,
            ]
        }
        BgWall::DeepStone => {
            // Deep slate-indigo banded strata with horizontal fractures
            let row = gy.div_euclid(7);
            let strata = (((gy + gx.div_euclid(10)).div_euclid(6)) & 3) * 2 - 3;
            let crack = if gy.rem_euclid(7) == 0 && ((gx + row * 5) & 7) < 5 {
                -5
            } else {
                0
            };
            let n = (((ux.wrapping_mul(29) ^ uy.wrapping_mul(19)) & 15) as i32) - 8;
            [
                (22 + strata + crack + n / 3).clamp(0, 255) as u8,
                (23 + strata + crack + n / 3).clamp(0, 255) as u8,
                (34 + strata + crack + n / 2).clamp(0, 255) as u8,
            ]
        }
        BgWall::MagmaStone => {
            // Basalt strata with glowing pulsing hairline ember veins
            let strata = (((gy + gx.div_euclid(8)).div_euclid(5)) & 3) * 3 - 4;
            let n = (((ux.wrapping_mul(37) ^ uy.wrapping_mul(23)) & 15) as i32) - 8;
            let vein = ((gx.wrapping_mul(2) + gy.wrapping_mul(3)) & 31) == 0
                && ((ux.wrapping_mul(11) ^ uy.wrapping_mul(17)) & 3) == 0;
            let ember_hash = (ux.wrapping_mul(41) ^ uy.wrapping_mul(59)) & 63;
            let ember = if ember_hash == 0 || vein {
                let pulse = (((tick / 6 + ux as u64) & 7) as i32) * 5;
                28 + pulse
            } else {
                0
            };
            [
                (37 + strata + n / 3 + ember).clamp(0, 255) as u8,
                (20 + strata / 2 + n / 4 + ember / 3).clamp(0, 255) as u8,
                (23 + strata / 2 + n / 4).clamp(0, 255) as u8,
            ]
        }
        BgWall::AbyssStone => {
            // Ancient striated void-violet stone with subtle pulsing crystal glints
            let row = gy.div_euclid(9);
            let seam = if gy.rem_euclid(9) == 0 || (gx + (row & 1) * 8).rem_euclid(16) == 0 {
                -4
            } else {
                0
            };
            let n = (((ux.wrapping_mul(31) ^ uy.wrapping_mul(47)) & 15) as i32) - 8;
            let glint = if ((ux.wrapping_mul(53) ^ uy.wrapping_mul(17)) & 95) == 0 {
                let pulse = (((tick / 8 + uy as u64) & 7) as i32) * 3;
                14 + pulse
            } else {
                0
            };
            [
                (17 + seam + n / 4 + glint / 2).clamp(0, 255) as u8,
                (15 + seam + n / 4 + glint / 2).clamp(0, 255) as u8,
                (38 + seam + n / 3 + glint).clamp(0, 255) as u8,
            ]
        }
    }
}

/// Maps a temperature in °C to a FLIR-style Ironbow infrared palette.
#[inline]
fn thermal_ironbow_rgb(temp: i16) -> [u8; 3] {
    let t = temp as f32;
    let rgb = if t <= -100.0 {
        [40.0, 230.0, 255.0]
    } else if t < 0.0 {
        lerp_rgb([40.0, 230.0, 255.0], [25.0, 85.0, 220.0], (t + 100.0) * 0.01)
    } else if t < 24.0 {
        lerp_rgb([25.0, 85.0, 220.0], [22.0, 18.0, 56.0], t * (1.0 / 24.0))
    } else if t < 40.0 {
        lerp_rgb([22.0, 18.0, 56.0], [54.0, 20.0, 96.0], (t - 24.0) * (1.0 / 16.0))
    } else if t < 120.0 {
        lerp_rgb([54.0, 20.0, 96.0], [145.0, 28.0, 165.0], (t - 40.0) * (1.0 / 80.0))
    } else if t < 350.0 {
        lerp_rgb([145.0, 28.0, 165.0], [235.0, 58.0, 34.0], (t - 120.0) * (1.0 / 230.0))
    } else if t < 750.0 {
        lerp_rgb([235.0, 58.0, 34.0], [255.0, 175.0, 28.0], (t - 350.0) * (1.0 / 400.0))
    } else {
        let u = ((t - 750.0) * (1.0 / 350.0)).clamp(0.0, 1.0);
        lerp_rgb([255.0, 175.0, 28.0], [255.0, 252.0, 220.0], u)
    };
    [
        rgb[0].clamp(0.0, 255.0) as u8,
        rgb[1].clamp(0.0, 255.0) as u8,
        rgb[2].clamp(0.0, 255.0) as u8,
    ]
}

#[allow(clippy::too_many_arguments)]
pub fn render_world_texture(
    grid: Res<WorldGrid>,
    state: Res<SandboxState>,
    player: Res<Player>,
    bombs: Res<ThrownBombs>,
    particles: Res<VisualParticles>,
    rotors: Res<RotorSystem>,
    rig: Res<CameraRig>,
    mut target: ResMut<WorldRenderTarget>,
    mut images: ResMut<Assets<Image>>,
    mut canvas_q: Query<&mut Transform, With<WorldCanvasSprite>>,
) {
    // 1. Compute integer camera-centered viewport origin & snap WorldCanvasSprite to pixel grid
    let cam_gx = rig.pos.x.round() as i32;
    let cam_gy = (-rig.pos.y).round() as i32;
    let origin_x = cam_gx - (VIEW_WIDTH as i32 / 2);
    let origin_y = cam_gy - (VIEW_HEIGHT as i32 / 2);

    if let Ok(mut tf) = canvas_q.get_single_mut() {
        tf.translation.x = (origin_x + VIEW_WIDTH as i32 / 2) as f32;
        tf.translation.y = -(origin_y + VIEW_HEIGHT as i32 / 2) as f32;
    }

    let rad_vision = state.radiation_vision;
    let thermal = state.thermal_vision && !rad_vision;
    let atmo = sky_atmosphere(state.time_of_day);
    let celestial = CelestialBodies::from_time_of_day(state.time_of_day);

    // Precompute 2-layer parallax mountain ridge heights once per column (skipped if underground, thermal, or rad_vision)
    let mut mtn_far_y = [0i32; VIEW_WIDTH];
    let mut mtn_near_y = [0i32; VIEW_WIDTH];
    if !thermal && !rad_vision && origin_y <= 85 {
        for vx in 0..VIEW_WIDTH {
            let gx = (origin_x + vx as i32) as f32;
            let px_far = gx * 0.18;
            let ridge_far = (px_far * 0.017).sin() * 24.0
                + (px_far * 0.043 + 1.2).sin() * 13.0
                - (px_far * 0.095).sin().abs() * 7.5;
            mtn_far_y[vx] = (18.0 - ridge_far) as i32;

            let px_near = gx * 0.35;
            let ridge_near = (px_near * 0.023 + 2.4).sin() * 17.0
                + (px_near * 0.058 + 0.7).sin() * 9.0
                - (px_near * 0.12).sin().abs() * 5.5;
            mtn_near_y[vx] = (38.0 - ridge_near) as i32;
        }
    }

    if rad_vision {
        compute_radiation_map(&grid, origin_x, origin_y, &mut target);
    } else if state.lighting_enabled && !thermal {
        compute_lightmap(
            &grid,
            &player,
            &state,
            atmo.sun_light,
            origin_x,
            origin_y,
            &mut target,
        );
    }

    let Some(image) = images.get_mut(&target.image_handle) else {
        return;
    };

    let data = &mut image.data;
    let tick = grid.tick;
    let lighting = state.lighting_enabled && !thermal && !rad_vision;
    let light_b = &target.light_b;
    let bloom_b = &target.bloom_b;
    let rad_b = &target.rad_b;
    let grid_ref = &*grid;

    let start_cx = origin_x.div_euclid(CHUNK_SIZE_I32);
    let start_lx = origin_x.rem_euclid(CHUNK_SIZE_I32) as usize;

    // 2. Multi-threaded row-parallel pixel streaming across all CPU cores with lock-free
    //    row-local chunk caches (896x512 high-res viewport).
    data[..VIEW_WIDTH * VIEW_HEIGHT * 4]
        .par_chunks_mut(VIEW_WIDTH * 4)
        .enumerate()
        .for_each(|(vy, row_bytes)| {
            let gy = origin_y + vy as i32;
            let cy = gy.div_euclid(CHUNK_SIZE_I32);
            let ly = gy.rem_euclid(CHUNK_SIZE_I32) as usize;
            let ly_off = ly * CHUNK_SIZE;
            let row_has_clouds = gy >= -240 && gy < -10;
            let row_has_mountains = gy <= 85;

            let above_gy = gy - 1;
            let above_cy = above_gy.div_euclid(CHUNK_SIZE_I32);
            let above_ly = above_gy.rem_euclid(CHUNK_SIZE_I32) as usize;
            let above_ly_off = above_ly * CHUNK_SIZE;
            let same_chunk_above = above_cy == cy;

            // Multi-stop sky gradient (zenith -> mid -> horizon) + warm horizon glow band near gy=10..60
            let sky_t = (vy as f32 * INV_SKY_GRADIENT_H).clamp(0.0, 1.0);
            let mut sky_row_rgb = if sky_t < 0.52 {
                lerp_rgb(atmo.zenith, atmo.mid, sky_t * (1.0 / 0.52))
            } else {
                lerp_rgb(atmo.mid, atmo.horizon, (sky_t - 0.52) * (1.0 / 0.48))
            };
            // Warm atmospheric horizon band around gy = 10..60
            let hor_dist = ((gy as f32 - 36.0) * (1.0 / 34.0)).abs();
            if hor_dist < 1.0 {
                let band = 1.0 - hor_dist;
                let band_strength = band * band * (0.22 + atmo.dusk_t * 0.42);
                sky_row_rgb = lerp_rgb(sky_row_rgb, atmo.horizon_glow, band_strength);
            }

            let light_row = LightRowParams::for_y(vy);

            let mut cx = start_cx;
            let mut lx = start_lx;
            let mut cached_chunk = grid_ref.chunks.get(&(cx, cy));
            let mut cached_chunk_above = if same_chunk_above {
                cached_chunk
            } else {
                grid_ref.chunks.get(&(cx, above_cy))
            };

            for (vx, px) in row_bytes.chunks_exact_mut(4).enumerate() {
                let gx = origin_x + vx as i32;

                let (cell, wall) = match cached_chunk {
                    Some(ch) => {
                        let ci = ly_off + lx;
                        (ch.cells[ci], ch.bg_walls[ci])
                    }
                    None => (Cell::air(), BgWall::Sky),
                };

                let mut rgb = if rad_vision {
                    // Radiation Vision Mode: dark cool slate-blue silhouettes + glowing Geiger/Cherenkov field + scintillation
                    let props = cell.mat.props();
                    let field_rad = sample_radiation(rad_b, vx, light_row);
                    let local_rad = props.radiation_emission as f32 * (1.0 / 255.0);
                    let rad = field_rad.max(local_rad * 1.15);

                    let base = if cell.is_empty() {
                        let grid_line = if (gx & 15) == 0 || (gy & 15) == 0 {
                            6.0
                        } else {
                            0.0
                        };
                        let wall_add = if wall == BgWall::Sky { 0.0 } else { 7.0 };
                        [
                            11.0 + grid_line + wall_add * 0.7,
                            16.0 + grid_line + wall_add * 0.9,
                            26.0 + grid_line + wall_add * 1.2,
                        ]
                    } else {
                        let var = (cell.color_var as f32 - 128.0) * 0.08;
                        let shield_boost = props.radiation_shielding as f32 * 0.28;
                        [
                            (22.0 + shield_boost * 0.65 + var).clamp(10.0, 95.0),
                            (34.0 + shield_boost * 0.90 + var).clamp(14.0, 120.0),
                            (52.0 + shield_boost * 1.25 + var).clamp(22.0, 155.0),
                        ]
                    };

                    let field_rgb = radiation_palette_rgb(rad);
                    let blend = (rad * 1.25).clamp(0.0, 1.0);
                    let mut rf = base[0] + (field_rgb[0] - base[0]) * blend;
                    let mut gf = base[1] + (field_rgb[1] - base[1]) * blend;
                    let mut bf = base[2] + (field_rgb[2] - base[2]) * blend;

                    // Crisp scientific Geiger iso-contour lines for reading dose levels & lead shadows
                    if rad > 0.12 && (rad * 12.0).fract() < 0.08 {
                        let contour = 38.0 + rad * 32.0;
                        rf += contour * 0.75;
                        gf += contour;
                        bf += contour * 0.85;
                    }

                    // Animated Geiger scintillation grain & bright sparks in irradiated zones
                    if rad > 0.08 {
                        let h = ((gx as u32).wrapping_mul(374_761_393)
                            ^ (gy as u32).wrapping_mul(668_265_263)
                            ^ (tick as u32).wrapping_mul(1_274_126_177))
                            .wrapping_mul(1_103_515_245);
                        let thresh = (rad * 48.0).clamp(2.0, 72.0) as u32;
                        if (h & 255) < thresh {
                            let spark = 54.0 + rad * 125.0;
                            rf += spark * 0.85;
                            gf += spark;
                            bf += spark * 0.92;
                        }
                    }

                    [
                        rf.clamp(0.0, 255.0) as u8,
                        gf.clamp(0.0, 255.0) as u8,
                        bf.clamp(0.0, 255.0) as u8,
                    ]
                } else if thermal {
                    let ir = thermal_ironbow_rgb(cell.temp);
                    if cell.is_empty() {
                        // Subtle dark grid + attenuated temperature tint so structures & heat plumes stand out!
                        let grid_boost = if (gx & 15) == 0 || (gy & 15) == 0 {
                            7i32
                        } else {
                            0
                        };
                        let wall_boost = if wall == BgWall::Sky { 0 } else { 5 };
                        let plume = if cell.temp >= 45 || cell.temp <= -10 {
                            0.62
                        } else {
                            0.32
                        };
                        [
                            ((ir[0] as f32 * plume) as i32 + grid_boost + wall_boost).clamp(0, 255)
                                as u8,
                            ((ir[1] as f32 * plume) as i32 + grid_boost + wall_boost).clamp(0, 255)
                                as u8,
                            ((ir[2] as f32 * plume) as i32 + grid_boost + wall_boost + 4)
                                .clamp(0, 255) as u8,
                        ]
                    } else {
                        // Subtle material texture modulation so solid/liquid silhouettes stay crisp
                        let var = (cell.color_var as i32 - 128) / 14;
                        [
                            (ir[0] as i32 + var).clamp(0, 255) as u8,
                            (ir[1] as i32 + var).clamp(0, 255) as u8,
                            (ir[2] as i32 + var).clamp(0, 255) as u8,
                        ]
                    }
                } else if cell.is_empty() {
                    bg_color(
                        wall,
                        gx,
                        gy,
                        vx,
                        vy,
                        origin_x,
                        sky_row_rgb,
                        &atmo,
                        row_has_clouds,
                        row_has_mountains,
                        mtn_far_y[vx],
                        mtn_near_y[vx],
                        celestial,
                        tick,
                    )
                } else {
                    let above_mat = match cached_chunk_above {
                        Some(ch) => ch.cells[above_ly_off + lx].mat,
                        None => MaterialId::Air,
                    };
                    let (fg, alpha) = shade_cell(cell, above_mat, gx, gy, tick);
                    if alpha == 255 {
                        fg
                    } else {
                        let bg = bg_color(
                            wall,
                            gx,
                            gy,
                            vx,
                            vy,
                            origin_x,
                            sky_row_rgb,
                            &atmo,
                            row_has_clouds,
                            row_has_mountains,
                            mtn_far_y[vx],
                            mtn_near_y[vx],
                            celestial,
                            tick,
                        );
                        let a = alpha as u32;
                        let ia = 255 - a;
                        [
                            ((fg[0] as u32 * a + bg[0] as u32 * ia) / 255) as u8,
                            ((fg[1] as u32 * a + bg[1] as u32 * ia) / 255) as u8,
                            ((fg[2] as u32 * a + bg[2] as u32 * ia) / 255) as u8,
                        ]
                    }
                };

                // Apply 2D dynamic lighting + soft additive emissive glow bleed
                if lighting {
                    let is_open_sky = cell.is_empty() && wall == BgWall::Sky;
                    let em = cell.mat.props().emission;
                    let active_flash = (cell.flags & FLAG_ACTIVE) != 0
                        && matches!(cell.mat, MaterialId::Thermite | MaterialId::Firework);
                    let hot_incandescent = cell.temp >= 450 && !cell.is_empty();
                    let self_lit = active_flash
                        || hot_incandescent
                        || em[0] > 120
                        || em[1] > 120
                        || em[2] > 120;

                    if !self_lit {
                        let (l, bloom) = sample_light_and_bloom(light_b, bloom_b, vx, light_row);
                        if !is_open_sky {
                            rgb[0] = (rgb[0] as f32 * l[0]).clamp(0.0, 255.0) as u8;
                            rgb[1] = (rgb[1] as f32 * l[1]).clamp(0.0, 255.0) as u8;
                            rgb[2] = (rgb[2] as f32 * l[2]).clamp(0.0, 255.0) as u8;
                        }
                        // Atmospheric bloom bleed onto adjacent air, sky, and cavern walls
                        if bloom[0] > 0.04 || bloom[1] > 0.04 || bloom[2] > 0.04 {
                            let gain = if cell.is_empty() { 44.0 } else { 22.0 };
                            rgb[0] = (rgb[0] as f32 + bloom[0] * gain).min(255.0) as u8;
                            rgb[1] = (rgb[1] as f32 + bloom[1] * gain).min(255.0) as u8;
                            rgb[2] = (rgb[2] as f32 + bloom[2] * gain).min(255.0) as u8;
                        }
                    }
                }

                px[0] = rgb[0];
                px[1] = rgb[1];
                px[2] = rgb[2];
                px[3] = 255;

                lx += 1;
                if lx == CHUNK_SIZE {
                    lx = 0;
                    cx += 1;
                    cached_chunk = grid_ref.chunks.get(&(cx, cy));
                    cached_chunk_above = if same_chunk_above {
                        cached_chunk
                    } else {
                        grid_ref.chunks.get(&(cx, above_cy))
                    };
                }
            }
        });

    // 3. Draw in-world gameplay entities & cosmetic particles directly onto the pixel viewport
    if state.camera_mode == CameraMode::Explorer && player.grapple.active {
        draw_grapple_rope(data, origin_x, origin_y, &player);
    }

    draw_thrown_bombs(data, origin_x, origin_y, &bombs, tick);

    if state.camera_mode == CameraMode::Explorer {
        draw_player_sprite(data, origin_x, origin_y, &player, tick);
    }

    draw_visual_particles(data, origin_x, origin_y, &particles);

    // 4. Draw rotating turbine / motor rotors on top of terrain & particles
    draw_rotors(data, origin_x, origin_y, &rotors, tick);
}

/// Draws every visible mechanical `Rotor` with crisp 2px-thick metallic blades,
/// machined 3x3 steel bearing hub, and a rotating indicator dot.
fn draw_rotors(
    data: &mut [u8],
    origin_x: i32,
    origin_y: i32,
    rotors: &RotorSystem,
    tick: u64,
) {
    let min_x = origin_x as f32;
    let max_x = (origin_x + VIEW_WIDTH as i32) as f32;
    let min_y = origin_y as f32;
    let max_y = (origin_y + VIEW_HEIGHT as i32) as f32;

    for rotor in &rotors.rotors {
        let r = rotor.radius.max(3.0);
        if rotor.center.x + r + 3.0 < min_x
            || rotor.center.x - r - 3.0 > max_x
            || rotor.center.y + r + 3.0 < min_y
            || rotor.center.y - r - 3.0 > max_y
        {
            continue;
        }

        let blades = rotor.blades.max(2);
        let blade_body = if rotor.generating {
            [188, 134, 88] // warm copper-steel generator blades
        } else if rotor.motorized {
            [142, 186, 164] // emerald-steel motor blades
        } else {
            [154, 170, 192] // machined steel blades
        };
        let blade_edge = if rotor.generating {
            [176, 244, 255] // electric cyan edge highlight
        } else if rotor.motorized {
            [248, 224, 128] // warm gold edge highlight
        } else {
            [226, 238, 252] // bright metallic edge
        };

        // 1. Draw rotated 2px-thick blades radiating from center to radius
        let step_count = (r * 2.0).ceil() as i32;
        for b in 0..blades {
            let theta = rotor.angle + (b as f32) * std::f32::consts::TAU / (blades as f32);
            let dir = Vec2::new(theta.cos(), theta.sin());
            let perp = Vec2::new(-dir.y, dir.x);

            for s in 3..=step_count {
                let d = s as f32 * 0.5;
                if d > r {
                    break;
                }
                let p_main = rotor.center + dir * d;
                let p_edge = p_main + perp * 0.95;

                put_pixel(
                    data,
                    origin_x,
                    origin_y,
                    p_main.x.round() as i32,
                    p_main.y.round() as i32,
                    blade_body,
                );
                put_pixel(
                    data,
                    origin_x,
                    origin_y,
                    p_edge.x.round() as i32,
                    p_edge.y.round() as i32,
                    blade_edge,
                );
            }
        }

        // 2. Draw central 3x3 machined steel bearing hub
        let cx = rotor.center.x.round() as i32;
        let cy = rotor.center.y.round() as i32;
        let (hub_rim, hub_core) = if rotor.generating {
            ([54, 182, 224], [164, 250, 255]) // bright electric cyan when generating
        } else if rotor.motorized {
            ([74, 184, 126], [255, 224, 118]) // warm emerald-gold when motorized
        } else {
            ([106, 120, 142], [186, 202, 224]) // machined steel hub
        };

        for dy in -1..=1 {
            for dx in -1..=1 {
                let rgb = if dx == 0 && dy == 0 { hub_core } else { hub_rim };
                put_pixel(data, origin_x, origin_y, cx + dx, cy + dy, rgb);
            }
        }

        // 3. Rotating bright indicator dot on the hub rim so even slow rotation is clearly visible
        let dot_x = (rotor.center.x + rotor.angle.cos() * 1.35).round() as i32;
        let dot_y = (rotor.center.y + rotor.angle.sin() * 1.35).round() as i32;
        put_pixel(data, origin_x, origin_y, dot_x, dot_y, [255, 252, 196]);

        // 4. Tiny electric cyan sparks around generating hub
        if rotor.generating && rotor.angular_vel.abs() > 0.4 {
            let sp_ang = rotor.angle * 2.0 + (tick as f32) * 0.7;
            let sx = (rotor.center.x + sp_ang.cos() * 2.6).round() as i32;
            let sy = (rotor.center.y + sp_ang.sin() * 2.6).round() as i32;
            let sp_rgb = if (tick & 1) == 0 {
                [140, 248, 255]
            } else {
                [235, 255, 255]
            };
            put_pixel(data, origin_x, origin_y, sx, sy, sp_rgb);
        }
    }
}

#[inline]
fn put_pixel(data: &mut [u8], origin_x: i32, origin_y: i32, gx: i32, gy: i32, rgb: [u8; 3]) {
    let vx = gx - origin_x;
    let vy = gy - origin_y;
    if vx < 0 || vy < 0 || vx >= VIEW_WIDTH as i32 || vy >= VIEW_HEIGHT as i32 {
        return;
    }
    let i = (vy as usize * VIEW_WIDTH + vx as usize) * 4;
    data[i] = rgb[0];
    data[i + 1] = rgb[1];
    data[i + 2] = rgb[2];
    data[i + 3] = 255;
}

fn draw_grapple_rope(data: &mut [u8], origin_x: i32, origin_y: i32, player: &Player) {
    let start = player.center();
    let end = player.grapple.anchor;
    let delta = end - start;
    let steps = delta.x.abs().max(delta.y.abs()).ceil() as i32;

    if steps > 0 {
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let gx = (start.x + delta.x * t).round() as i32;
            let gy = (start.y + delta.y * t).round() as i32;
            let rgb = if (i & 1) == 0 {
                [182, 166, 138]
            } else {
                [136, 122, 102]
            };
            put_pixel(data, origin_x, origin_y, gx, gy, rgb);
        }
    }

    // Bright silver grappling hook head at anchor
    let ax = end.x.round() as i32;
    let ay = end.y.round() as i32;
    let silver_hi = [235, 245, 255];
    let silver_edge = [152, 172, 198];
    put_pixel(data, origin_x, origin_y, ax, ay, silver_hi);
    put_pixel(data, origin_x, origin_y, ax - 1, ay, silver_edge);
    put_pixel(data, origin_x, origin_y, ax + 1, ay, silver_edge);
    put_pixel(data, origin_x, origin_y, ax, ay - 1, silver_edge);
    put_pixel(data, origin_x, origin_y, ax, ay + 1, silver_edge);
}

fn draw_thrown_bombs(
    data: &mut [u8],
    origin_x: i32,
    origin_y: i32,
    bombs: &ThrownBombs,
    tick: u64,
) {
    for bomb in &bombs.list {
        let bx = bomb.pos.x.round() as i32;
        let by = bomb.pos.y.round() as i32;
        let urgent_flash = bomb.fuse < 0.65 && ((tick / 3) & 1) == 0;

        // Cute 3x3 dark iron bomb body
        for dy in -1..=1 {
            for dx in -1..=1 {
                let rgb = if dx == -1 && dy == -1 {
                    [104, 114, 132] // metallic highlight
                } else if dx == 0 && dy == 0 && urgent_flash {
                    [255, 76, 52] // armed flash
                } else {
                    [34, 38, 46] // dark cast iron
                };
                put_pixel(data, origin_x, origin_y, bx + dx, by + dy, rgb);
            }
        }

        // Flickering orange-white spark pixel on top
        let spark_rgb = if (tick & 1) == 0 {
            [255, 246, 170]
        } else {
            [255, 134, 36]
        };
        put_pixel(data, origin_x, origin_y, bx, by - 2, spark_rgb);
        let jitter_x = if ((tick / 2) & 1) == 0 { 1 } else { -1 };
        put_pixel(
            data,
            origin_x,
            origin_y,
            bx + jitter_x,
            by - 3,
            [255, 176, 58],
        );
    }
}

fn draw_player_sprite(
    data: &mut [u8],
    origin_x: i32,
    origin_y: i32,
    player: &Player,
    tick: u64,
) {
    let (min_x, _max_x, min_y, _max_y) = player.bounds();
    let leg_offset = if player.vel.x.abs() > 4.0 && player.on_ground {
        if player.walk_phase.sin() > 0.0 {
            1
        } else {
            0
        }
    } else {
        0
    };

    // Dynamic flowing golden/violet scarf trailing behind the Explorer's collar
    let back_dir: i32 = if player.facing_right { -1 } else { 1 };
    let collar_x = if player.facing_right {
        min_x
    } else {
        min_x + PLAYER_WIDTH - 1
    };
    let collar_y = min_y + 4;
    let speed_x = player.vel.x.abs();
    let moving_fast = speed_x > 16.0 || player.vel.y.abs() > 28.0;
    let lift: i32 = if player.vel.y > 42.0 {
        -1
    } else if player.vel.y < -42.0 {
        1
    } else {
        0
    };
    let flutter_a = if ((tick / 6) & 1) == 0 { 0 } else { 1 };
    let flutter_b = if ((tick / 9) & 1) == 0 { 0 } else { -1 };

    let s1_x = collar_x + back_dir;
    let s1_y = collar_y + lift.clamp(-1, 0);
    put_pixel(data, origin_x, origin_y, s1_x, s1_y, [242, 192, 74]);

    let s2_x = collar_x + back_dir * 2;
    let s2_y = if moving_fast {
        collar_y + lift + flutter_a - 1
    } else {
        collar_y + 1 + flutter_a
    };
    put_pixel(data, origin_x, origin_y, s2_x, s2_y, [214, 146, 66]);

    let s3_x = if moving_fast {
        collar_x + back_dir * 3
    } else {
        collar_x + back_dir * 2
    };
    let s3_y = if moving_fast {
        s2_y + lift + flutter_b
    } else {
        s2_y + 1
    };
    put_pixel(data, origin_x, origin_y, s3_x, s3_y, [148, 92, 186]);

    // 6x11 pixel character template
    let lantern_pulse = if ((tick / 5) & 1) == 0 {
        [255, 226, 126]
    } else {
        [255, 198, 86]
    };
    for dy in 0..PLAYER_HEIGHT {
        for dx in 0..PLAYER_WIDTH {
            let px = min_x + dx;
            let py = min_y + dy;

            let lx = if player.facing_right {
                dx
            } else {
                PLAYER_WIDTH - 1 - dx
            };

            let color: Option<[u8; 3]> = match dy {
                0 => {
                    // Hood top with subtle rim highlight
                    if (1..=4).contains(&lx) {
                        if lx == 3 || lx == 4 {
                            Some([124, 86, 188])
                        } else {
                            Some([98, 66, 152])
                        }
                    } else {
                        None
                    }
                }
                1..=3 => {
                    // Hood & expressive glowing eyes
                    if dy == 2 && (lx == 3 || lx == 4) {
                        Some([255, 246, 182])
                    } else if (1..=4).contains(&lx) {
                        if dy == 2 && lx == 2 {
                            Some([28, 22, 44])
                        } else if lx == 1 {
                            Some([86, 58, 138])
                        } else {
                            Some([114, 78, 176])
                        }
                    } else {
                        None
                    }
                }
                4 => {
                    // Golden scarf / collar
                    if (1..=4).contains(&lx) {
                        if lx == 4 {
                            Some([255, 214, 96])
                        } else {
                            Some([238, 186, 68])
                        }
                    } else {
                        None
                    }
                }
                5..=8 => {
                    // Cloak body + warm lantern buckle + crisp jetpack nozzle on back
                    if lx == 0 && (5..=7).contains(&dy) {
                        match dy {
                            5 => Some([164, 176, 194]), // pack top cap
                            6 => Some([126, 138, 158]), // pack body
                            7 => {
                                // Crisp jetpack nozzle glowing cyan-gold when active
                                if player.using_jetpack {
                                    if (tick & 1) == 0 {
                                        Some([142, 246, 255])
                                    } else {
                                        Some([255, 218, 102])
                                    }
                                } else {
                                    Some([90, 100, 118])
                                }
                            }
                            _ => None,
                        }
                    } else if dy == 6 && lx == 4 {
                        // Tiny warm glowing lantern / clasp accent on cloak front
                        Some(lantern_pulse)
                    } else if (1..=4).contains(&lx) {
                        if lx == 1 {
                            Some([68, 46, 112])
                        } else if lx == 3 || lx == 4 {
                            Some([96, 68, 150])
                        } else {
                            Some([84, 58, 134])
                        }
                    } else {
                        None
                    }
                }
                9..=10 => {
                    // Boots (animated when walking)
                    let left_boot = lx == 1 + leg_offset;
                    let right_boot = lx == 4 - leg_offset;
                    if left_boot || right_boot {
                        Some([56, 42, 48])
                    } else {
                        None
                    }
                }
                _ => None,
            };

            if let Some(rgb) = color {
                put_pixel(data, origin_x, origin_y, px, py, rgb);
            }
        }
    }

    // Crisp jetpack thruster plume below nozzle when active
    if player.using_jetpack {
        let nozzle_x = if player.facing_right {
            min_x
        } else {
            min_x + PLAYER_WIDTH - 1
        };
        let core_rgb = if (tick & 1) == 0 {
            [180, 252, 255]
        } else {
            [255, 236, 140]
        };
        let tip_rgb = if (tick & 1) == 0 {
            [255, 168, 56]
        } else {
            [92, 214, 255]
        };
        put_pixel(data, origin_x, origin_y, nozzle_x, min_y + 8, core_rgb);
        put_pixel(data, origin_x, origin_y, nozzle_x, min_y + 9, tip_rgb);
    }

    // Animated burning flame pixels when Explorer is on fire
    if player.burn_timer > 0.0 {
        let phase = (tick / 2) as i32;
        let flames: [(i32, i32, [u8; 3]); 5] = [
            (1 + (phase & 1), -1, [255, 224, 92]),
            (3 + ((phase + 1) & 1), -2, [255, 128, 28]),
            (0, 3 + (phase & 3), [255, 102, 24]),
            (5, 2 + ((phase + 2) & 3), [255, 182, 46]),
            (2 + (phase & 1), 6, [255, 245, 155]),
        ];
        for (fx, fy, rgb) in flames {
            put_pixel(data, origin_x, origin_y, min_x + fx, min_y + fy, rgb);
        }
    }

    // Crisp 8x1 Noita-style in-world jetpack fuel bar above the Explorer's head when < 99%
    if player.jetpack_fuel < player.max_jetpack_fuel * 0.99 {
        let bar_y = min_y - 3;
        let frac = (player.jetpack_fuel / player.max_jetpack_fuel.max(0.001)).clamp(0.0, 1.0);
        let filled = if frac <= 0.01 {
            0
        } else {
            (frac * 8.0).ceil() as i32
        };
        let fill_rgb: [u8; 3] = if frac > 0.45 {
            [88, 224, 255] // crisp cyan
        } else if frac > 0.20 {
            [255, 186, 58] // warm amber
        } else {
            [255, 88, 64] // low-fuel orange-red
        };
        let back_rgb: [u8; 3] = [18, 22, 32];

        let start_x = min_x - 1;
        for dx in 0..8 {
            let rgb = if dx < filled { fill_rgb } else { back_rgb };
            put_pixel(data, origin_x, origin_y, start_x + dx, bar_y, rgb);
        }
    }
}

/// Renders cosmetic world-space `VisualParticles` with color interpolation, smooth alpha fade,
/// and additive blending for emissive sparks/flashes.
fn draw_visual_particles(
    data: &mut [u8],
    origin_x: i32,
    origin_y: i32,
    particles: &VisualParticles,
) {
    let vw = VIEW_WIDTH as i32;
    let vh = VIEW_HEIGHT as i32;

    for p in &particles.list {
        if p.life <= 0.0 || p.max_life <= 0.0 {
            continue;
        }
        let px = p.pos.x.round() as i32;
        let py = p.pos.y.round() as i32;
        let vx = px - origin_x;
        let vy = py - origin_y;
        let sz = (p.size as i32).clamp(1, 4);

        if vx + sz < 0 || vy + sz < 0 || vx - sz >= vw || vy - sz >= vh {
            continue;
        }

        let frac = (p.life / p.max_life).clamp(0.0, 1.0);
        let t = 1.0 - frac;
        let r = p.color[0] as f32 + (p.end_color[0] as f32 - p.color[0] as f32) * t;
        let g = p.color[1] as f32 + (p.end_color[1] as f32 - p.color[1] as f32) * t;
        let b = p.color[2] as f32 + (p.end_color[2] as f32 - p.color[2] as f32) * t;
        let alpha = (frac * 2.2).clamp(0.0, 1.0);
        let inv_a = 1.0 - alpha;

        let half = sz / 2;
        for dy in -half..(sz - half) {
            let sy = vy + dy;
            if sy < 0 || sy >= vh {
                continue;
            }
            let row_off = sy as usize * VIEW_WIDTH;
            for dx in -half..(sz - half) {
                let sx = vx + dx;
                if sx < 0 || sx >= vw {
                    continue;
                }
                let i = (row_off + sx as usize) * 4;
                if p.emissive {
                    data[i] = (data[i] as f32 + r * alpha).min(255.0) as u8;
                    data[i + 1] = (data[i + 1] as f32 + g * alpha).min(255.0) as u8;
                    data[i + 2] = (data[i + 2] as f32 + b * alpha).min(255.0) as u8;
                } else {
                    data[i] = (data[i] as f32 * inv_a + r * alpha).clamp(0.0, 255.0) as u8;
                    data[i + 1] = (data[i + 1] as f32 * inv_a + g * alpha).clamp(0.0, 255.0) as u8;
                    data[i + 2] = (data[i + 2] as f32 * inv_a + b * alpha).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}
