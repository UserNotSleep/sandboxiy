//! Infinite deterministic chunked procedural world generators for Overworld, Caverns, and Flat presets.

use bevy::prelude::IVec2;
use rayon::prelude::*;

use crate::sim::grid::{
    world_to_chunk, BgWall, Cell, Chunk, WorldGrid, CHUNK_SIZE, CHUNK_SIZE_I32,
};
use crate::sim::material::MaterialId;
use crate::state::WorldPreset;

use super::noise::{fbm_1d, fbm_2d, hash_1d, hash_2d, ridged_fbm_2d, value_noise_1d, value_noise_2d};

/// Sea level reference in world Y coordinates (`y` increases downward).
pub const SEA_LEVEL: i32 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceBiome {
    LushForest,
    GoldenDesert,
    FrozenTundra,
    VolcanicBadlands,
    ToxicMire,
}

impl SurfaceBiome {
    #[inline]
    fn name(self) -> &'static str {
        match self {
            SurfaceBiome::LushForest => "Пышный лес",
            SurfaceBiome::GoldenDesert => "Золотая пустыня",
            SurfaceBiome::FrozenTundra => "Ледяная тундра",
            SurfaceBiome::VolcanicBadlands => "Вулканические пустоши",
            SurfaceBiome::ToxicMire => "Токсичные топи",
        }
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Signed-coordinate deterministic visual variation byte (`0..=255`).
#[inline]
fn color_var_i32(wx: i32, wy: i32, seed: u64) -> u8 {
    let fine = (hash_2d(wx, wy, seed ^ 0xA5A5_5A5A) >> 56) as u8;
    let coarse =
        (value_noise_2d(wx as f32 * 0.08, wy as f32 * 0.14, seed ^ 0x3C3C_C3C3) * 255.0) as u8;
    ((fine as u16 * 3 + coarse as u16) / 4) as u8
}

/// Smooth 1D biome scalar in `[0.0, 1.0]`, gently biased toward Lush Forest (`0.50`) near `x = 0`.
#[inline]
fn biome_scalar(x: i32, seed: u64) -> f32 {
    let xf = x as f32;
    let raw = fbm_1d(xf * 0.0015, seed ^ 0xB10E_1001, 3, 2.0, 0.5);
    let expanded = ((raw - 0.5) * 1.95 + 0.5).clamp(0.0, 1.0);
    let spawn_mask = 1.0 - smoothstep(110.0, 260.0, xf.abs());
    lerp(expanded, 0.50, spawn_mask)
}

#[inline]
fn surface_biome_at(x: i32, seed: u64) -> SurfaceBiome {
    let b = biome_scalar(x, seed);
    if b < 0.21 {
        SurfaceBiome::FrozenTundra
    } else if b < 0.40 {
        SurfaceBiome::ToxicMire
    } else if b < 0.61 {
        SurfaceBiome::LushForest
    } else if b < 0.80 {
        SurfaceBiome::GoldenDesert
    } else {
        SurfaceBiome::VolcanicBadlands
    }
}

/// Returns the human-readable biome name at `(x, y)` for the HUD.
pub fn biome_at(x: i32, y: i32, preset: WorldPreset, seed: u64) -> &'static str {
    match preset {
        WorldPreset::Flat => "Плоский мир",
        WorldPreset::Caverns => {
            if y > 620 {
                "Бездна"
            } else if y > 360 {
                "Магмовые глубины"
            } else if y > 160 {
                "Кристальный грот"
            } else {
                "Верхние пещеры"
            }
        }
        WorldPreset::Overworld => {
            if y < -60 {
                "Небесные острова"
            } else if y > 620 {
                "Бездна"
            } else if y > 360 {
                "Магмовые глубины"
            } else if y > 160 {
                "Глубокие пещеры"
            } else {
                surface_biome_at(x, seed).name()
            }
        }
    }
}

/// Continuous deterministic surface height `y` (undulating around `20..90`) for Overworld.
#[inline]
fn surface_height_at(x: i32, seed: u64) -> i32 {
    let xf = x as f32;
    let b = biome_scalar(x, seed);

    let hills = fbm_1d(xf * 0.0068, seed ^ 0x101, 4, 2.05, 0.5);
    let micro = fbm_1d(xf * 0.036, seed ^ 0x202, 2, 2.0, 0.45);
    let mut sy = 28.0 + hills * 52.0 + (micro - 0.5) * 6.0;

    // Smooth biome-specific terrain shaping (no cliff discontinuities across borders)
    let tundra_w = 1.0 - smoothstep(0.17, 0.25, b);
    let mire_w = smoothstep(0.19, 0.27, b) * (1.0 - smoothstep(0.36, 0.44, b));
    let desert_w = smoothstep(0.58, 0.65, b) * (1.0 - smoothstep(0.76, 0.83, b));
    let volcanic_w = smoothstep(0.77, 0.85, b);

    // Glacial peaks in tundra (higher elevation -> smaller y)
    let glacier_ridge = fbm_1d(xf * 0.018, seed ^ 0x303, 3, 2.0, 0.5);
    sy -= tundra_w * (8.0 + glacier_ridge * 14.0);

    // Sunken marsh basins in toxic mire (lower elevation -> larger y)
    sy += mire_w * 11.0;

    // Smooth rolling dunes in golden desert
    let dune = (xf * 0.032 + value_noise_1d(xf * 0.009, seed ^ 0x404) * 3.0).sin() * 6.0;
    sy += desert_w * dune;

    // Jagged volcanic ridges & calderas
    let ridge = 1.0 - (fbm_1d(xf * 0.022, seed ^ 0x505, 3, 2.1, 0.5) * 2.0 - 1.0).abs();
    sy -= volcanic_w * (ridge * 22.0 - 6.0);

    // Gentle scenic plateau near x = 0 so initial spawn is always clean and inviting
    let spawn_flat = 1.0 - smoothstep(18.0, 68.0, xf.abs());
    sy = lerp(sy, 44.0, spawn_flat * 0.65);

    (sy.round() as i32).clamp(18, 90)
}

/// Pure deterministic chunk builder (thread-safe for parallel Rayon generation).
pub fn build_chunk(cx: i32, cy: i32, preset: WorldPreset, seed: u64) -> Chunk {
    let mut chunk = Chunk::new_empty();
    match preset {
        WorldPreset::Overworld => fill_overworld_chunk(&mut chunk, cx, cy, seed),
        WorldPreset::Caverns => fill_caverns_chunk(&mut chunk, cx, cy, seed),
        WorldPreset::Flat => fill_flat_chunk(&mut chunk, cx, cy, seed),
    }

    chunk.active = true;
    chunk.active_next = true;
    chunk
}

/// Generates chunk `(cx, cy)` deterministically if it is not already present in `grid.chunks`.
/// Never overwrites an already-loaded chunk (preserving player edits).
#[allow(dead_code)]
pub fn generate_chunk(grid: &mut WorldGrid, cx: i32, cy: i32, preset: WorldPreset, seed: u64) {
    if grid.chunks.contains_key(&(cx, cy)) {
        return;
    }

    let chunk = build_chunk(cx, cy, preset, seed);
    grid.chunks.insert((cx, cy), chunk);
    grid.loaded_chunks_count = grid.chunks.len();
}

/// Streams in any missing chunks within `[ccx - radius_x..=ccx + radius_x, ccy - radius_y..=ccy + radius_y]`
/// using multi-threaded parallel chunk generation.
pub fn ensure_chunks_around(
    grid: &mut WorldGrid,
    center_x: i32,
    center_y: i32,
    radius_x: i32,
    radius_y: i32,
    preset: WorldPreset,
) {
    let ((ccx, ccy), _, _) = world_to_chunk(center_x, center_y);
    let seed = grid.seed;

    let mut missing = Vec::new();
    for cy in (ccy - radius_y)..=(ccy + radius_y) {
        for cx in (ccx - radius_x)..=(ccx + radius_x) {
            if !grid.chunks.contains_key(&(cx, cy)) {
                missing.push((cx, cy));
            }
        }
    }

    if missing.is_empty() {
        return;
    }

    let built: Vec<((i32, i32), Chunk)> = missing
        .into_par_iter()
        .map(|(cx, cy)| ((cx, cy), build_chunk(cx, cy, preset, seed)))
        .collect();

    for (coord, chunk) in built {
        grid.chunks.insert(coord, chunk);
    }
    grid.loaded_chunks_count = grid.chunks.len();
}

/// Clears `grid`, initializes seed & RNG, generates the initial chunk neighborhood around `(0, 40)`,
/// and returns a guaranteed safe player spawn point near `x = 0` with at least 16px clear headroom.
pub fn init_world(grid: &mut WorldGrid, preset: WorldPreset, seed: u64) -> IVec2 {
    grid.clear();
    grid.seed = seed;
    grid.tick = 0;
    let rng_init = seed ^ 0x9E37_79B9_7F4A_7C15;
    grid.rng_state = if rng_init == 0 {
        0x9E37_79B9_7F4A_7C15
    } else {
        rng_init
    };

    ensure_chunks_around(grid, 0, SEA_LEVEL, 8, 6, preset);

    let spawn = match preset {
        WorldPreset::Flat => IVec2::new(0, 79),
        WorldPreset::Caverns => {
            if !is_safe_spawn(grid, 0, 0) {
                ensure_safe_spawn_at(grid, 0, 0, seed, MaterialId::Wood, MaterialId::Stone);
            }
            IVec2::new(0, 0)
        }
        WorldPreset::Overworld => find_or_prepare_overworld_spawn(grid, seed),
    };

    grid.wake_all();
    spawn
}

// ============================================================================
// Preset 1: Overworld (Infinite Surface Biomes + Sky Islands + Deep Strata)
// ============================================================================

fn fill_overworld_chunk(chunk: &mut Chunk, cx: i32, cy: i32, seed: u64) {
    let base_x = cx * CHUNK_SIZE_I32;
    let base_y = cy * CHUNK_SIZE_I32;

    let mut surf_ys = [0i32; CHUNK_SIZE];
    let mut biomes = [SurfaceBiome::LushForest; CHUNK_SIZE];
    let mut dirt_depths = [0i32; CHUNK_SIZE];
    let mut strata_waves = [0i32; CHUNK_SIZE];

    for lx in 0..CHUNK_SIZE {
        let wx = base_x + lx as i32;
        let xf = wx as f32;
        surf_ys[lx] = surface_height_at(wx, seed);
        biomes[lx] = surface_biome_at(wx, seed);
        dirt_depths[lx] = 13 + (fbm_1d(xf * 0.025, seed ^ 0x4040, 3, 2.0, 0.5) * 14.0) as i32;
        strata_waves[lx] =
            ((fbm_1d(xf * 0.012, seed ^ 0x6060, 2, 2.0, 0.5) - 0.5) * 24.0).round() as i32;
    }

    for ly in 0..CHUNK_SIZE {
        let wy = base_y + ly as i32;
        let yf = wy as f32;

        for lx in 0..CHUNK_SIZE {
            let wx = base_x + lx as i32;
            let xf = wx as f32;
            let idx = ly * CHUNK_SIZE + lx;
            let sy = surf_ys[lx];
            let biome = biomes[lx];
            let dd = dirt_depths[lx];
            let wave = strata_waves[lx];

            // --- 1. Sky region (wy < sy) ---
            if wy < sy {
                chunk.bg_walls[idx] = BgWall::Sky;

                // Floating Sky Islands around y = -180..-70
                if (-195..=-62).contains(&wy) {
                    if let Some(mat) = sample_sky_island(wx, wy, seed) {
                        chunk.cells[idx] = Cell::new(mat, color_var_i32(wx, wy, seed));
                        continue;
                    }
                }

                // Surface valley fluid pools
                if let Some(fluid) = sample_surface_pool(wx, wy, sy, biome, seed) {
                    chunk.cells[idx] = Cell::new(fluid, color_var_i32(wx, wy, seed));
                    continue;
                }

                // Surface structures (trees, cacti, desert ruins, bushes, fungus)
                if wy >= sy - 46 {
                    if let Some(mat) = sample_surface_structure(wx, wy, sy, biome, seed) {
                        chunk.cells[idx] = Cell::new(mat, color_var_i32(wx, wy, seed));
                        continue;
                    }
                }

                continue;
            }

            // --- 2. Underground background wall ---
            let depth = wy - sy;
            let bg = if depth < dd && biome != SurfaceBiome::VolcanicBadlands {
                BgWall::Dirt
            } else if wy + wave < 260 {
                BgWall::Stone
            } else if wy + wave < 480 {
                BgWall::DeepStone
            } else if wy + wave < 720 {
                BgWall::MagmaStone
            } else {
                BgWall::AbyssStone
            };
            chunk.bg_walls[idx] = bg;

            // --- 3. Buried Desert Brick Ruins (surface + shallow underground) ---
            if biome == SurfaceBiome::GoldenDesert && depth < 28 {
                if let Some(mat) = sample_desert_ruin(wx, wy, seed) {
                    if !mat.is_empty() {
                        chunk.cells[idx] = Cell::new(mat, color_var_i32(wx, wy, seed));
                    }
                    continue;
                }
            }

            // --- 4. Abyssal Gold Vaults (y > 720) ---
            if wy > 720 {
                if let Some(mat) = sample_abyss_vault(wx, wy, seed) {
                    if !mat.is_empty() {
                        chunk.cells[idx] = Cell::new(mat, color_var_i32(wx, wy, seed));
                    }
                    continue;
                }
            }

            // --- 5. Cave carving check ---
            let can_carve = depth >= 14 && !(wx.abs() < 34 && depth < 32);
            let mut is_cave = false;
            let mut cavern_val = 0.0_f32;
            let mut cavern_thresh = 0.64_f32;

            if can_carve {
                let d_norm = ((wy - 90) as f32 / 650.0).clamp(0.0, 1.0);
                cavern_val = fbm_2d(xf * 0.016, yf * 0.020, seed ^ 0xC0DE_1, 3, 2.0, 0.5);
                let tunnel = ridged_fbm_2d(xf * 0.014, yf * 0.017, seed ^ 0xC0DE_2, 2, 2.0, 0.5);
                cavern_thresh = 0.64 - d_norm * 0.14;
                let tunnel_thresh = 0.85 - d_norm * 0.07;

                // Don't carve directly beneath surface ponds/pools
                let under_pool = sy > 57 && depth < 26;
                if !under_pool && (cavern_val > cavern_thresh || tunnel > tunnel_thresh) {
                    is_cave = true;
                }
            }

            if is_cave {
                if let Some(mat) =
                    sample_overworld_cave_fill(wx, wy, biome, cavern_val, cavern_thresh, seed)
                {
                    chunk.cells[idx] = Cell::new(mat, color_var_i32(wx, wy, seed));
                }
                continue;
            }

            // --- 6. Solid terrain strata & ores ---
            let mat = sample_overworld_solid(wx, wy, sy, dd, biome, seed);
            chunk.cells[idx] = Cell::new(mat, color_var_i32(wx, wy, seed));
        }
    }
}

/// Deterministic floating Sky Islands around `y = -180..-70`.
fn sample_sky_island(wx: i32, wy: i32, seed: u64) -> Option<MaterialId> {
    const SLOT_W: i32 = 180;
    let slot = wx.div_euclid(SLOT_W);
    let h = hash_1d(slot, seed ^ 0x5411_51AD);
    // ~40% of slots spawn a sky island
    if (h & 0xFF) > 104 {
        return None;
    }

    // Keep island strictly inside its slot so no neighbor slot checks are needed
    let ix = slot * SLOT_W + 52 + ((h >> 8) % 76) as i32;
    let iy = -152 + ((h >> 16) % 62) as i32; // center in -152..-91
    let rx = 22 + ((h >> 24) % 16) as i32; // half-width 22..37 (< 52)
    let ry = 10 + ((h >> 32) % 7) as i32; // half-height 10..16

    let dx = wx - ix;
    if dx.abs() > rx + 2 {
        return None;
    }

    // Slightly rolling grassy top surface of the island
    let top_hill = ((value_noise_1d(wx as f32 * 0.07, seed ^ 0x5412) - 0.5) * 4.0).round() as i32;
    let nx = dx as f32 / rx as f32;
    let top_y = iy - 3 + top_hill + (nx * nx * 4.0).round() as i32;

    // Optional small glowing shrub/tree on top of the sky island
    if wy < top_y && wy >= top_y - 16 {
        let tree_dx = dx;
        if tree_dx.abs() <= 6 {
            let tree_top = top_y - 10;
            if tree_dx == 0 && wy >= tree_top + 2 {
                return Some(MaterialId::Wood);
            }
            let cdist = tree_dx * tree_dx + (wy - (tree_top + 1)) * (wy - (tree_top + 1));
            if cdist <= 22 && (hash_2d(wx, wy, seed ^ 0x5413) & 7) != 0 {
                return Some(MaterialId::Leaves);
            }
        }
        return None;
    }

    // Tapered rocky underside
    let bottom_noise = (value_noise_1d(wx as f32 * 0.11, seed ^ 0x5414) - 0.5) * 5.0;
    let arch = (1.0 - nx * nx).max(0.0).powf(0.85);
    let bottom_y = iy + (arch * ry as f32 * 1.45 + bottom_noise).round() as i32;

    if wy < top_y || wy > bottom_y {
        return None;
    }

    let d_top = wy - top_y;
    if d_top < 2 {
        Some(MaterialId::Grass)
    } else if d_top < 6 {
        Some(MaterialId::Dirt)
    } else {
        // Glowstone core + Gold treasure cache inside island
        let core_d2 = dx * dx + (wy - (iy + 3)) * (wy - (iy + 3));
        if core_d2 <= 10 {
            Some(MaterialId::Glowstone)
        } else if (dx - 5) * (dx - 5) + (wy - (iy + 4)) * (wy - (iy + 4)) <= 12
            || (dx + 6) * (dx + 6) + (wy - (iy + 3)) * (wy - (iy + 3)) <= 9
        {
            Some(MaterialId::Gold)
        } else {
            Some(MaterialId::Stone)
        }
    }
}

/// Deterministic valley pools (Water, Lava, Acid, Slime, frozen Ice caps).
#[inline]
fn sample_surface_pool(
    wx: i32,
    wy: i32,
    sy: i32,
    biome: SurfaceBiome,
    seed: u64,
) -> Option<MaterialId> {
    match biome {
        SurfaceBiome::LushForest => {
            if sy > 62 && wy >= 62 {
                Some(MaterialId::Water)
            } else {
                None
            }
        }
        SurfaceBiome::GoldenDesert => {
            if sy > 66 && wy >= 66 {
                Some(MaterialId::Water)
            } else {
                None
            }
        }
        SurfaceBiome::FrozenTundra => {
            if sy > 60 && wy >= 60 {
                if wy < 63 {
                    Some(MaterialId::Ice)
                } else {
                    Some(MaterialId::Water)
                }
            } else {
                None
            }
        }
        SurfaceBiome::VolcanicBadlands => {
            if sy > 63 && wy >= 63 {
                Some(MaterialId::Lava)
            } else {
                None
            }
        }
        SurfaceBiome::ToxicMire => {
            if sy > 57 && wy >= 57 {
                let kind = value_noise_1d(wx as f32 * 0.02, seed ^ 0x70C1);
                if kind > 0.52 {
                    Some(MaterialId::HeavyWater)
                } else {
                    Some(MaterialId::Slime)
                }
            } else {
                None
            }
        }
    }
}

/// Deterministic surface trees, cacti, desert ruins, bushes, and mire fungus — seamless across chunks!
fn sample_surface_structure(
    wx: i32,
    wy: i32,
    sy: i32,
    biome: SurfaceBiome,
    seed: u64,
) -> Option<MaterialId> {
    // 1. Lush Forest trees on periodic 28px slots (check adjacent slots for canopies crossing boundaries)
    const TREE_SLOT: i32 = 28;
    let tslot = wx.div_euclid(TREE_SLOT);
    for s in (tslot - 1)..=(tslot + 1) {
        let h = hash_1d(s, seed ^ 0x72EE_0001);
        if (h % 100) >= 62 {
            continue;
        }
        let anchor_x = s * TREE_SLOT + 6 + ((h >> 8) % 16) as i32;
        if anchor_x.abs() < 15 {
            continue; // Keep spawn area clear of trunks
        }
        if surface_biome_at(anchor_x, seed) != SurfaceBiome::LushForest {
            continue;
        }
        let anchor_sy = surface_height_at(anchor_x, seed);
        if anchor_sy > 61 {
            continue; // Don't grow underwater
        }

        let trunk_h = 16 + ((h >> 16) % 14) as i32; // 16..29
        let lean = (((h >> 24) % 3) as i32) - 1; // -1, 0, 1
        let canopy_r = 7 + ((h >> 32) % 5) as i32; // 7..11
        let top_y = anchor_sy - trunk_h;

        if wy > anchor_sy - 1 || wy < top_y - canopy_r - 3 {
            continue;
        }

        // Trunk & flared roots
        if wy >= top_y {
            let step = anchor_sy - wy;
            let tx = anchor_x + if step > 8 { lean * ((step - 8) / 9) } else { 0 };
            let half_w = if step <= 2 { 2 } else { 1 };
            if (wx - tx).abs() <= half_w {
                return Some(MaterialId::Wood);
            }
        }

        // Multi-blob leaf canopy
        let top_tx = anchor_x + if trunk_h > 8 { lean * ((trunk_h - 8) / 9) } else { 0 };
        let blobs = [
            (0, -1, canopy_r),
            (-canopy_r / 2, 2, (canopy_r * 3) / 4),
            (canopy_r / 2, 2, (canopy_r * 3) / 4),
            (lean * 2, -canopy_r / 2, (canopy_r * 2) / 3),
        ];
        for (ox, oy, r) in blobs {
            let dx = wx - (top_tx + ox);
            let dy = wy - (top_y + oy);
            let d2 = dx * dx + dy * dy;
            let jitter = (hash_2d(wx, wy, seed ^ 0x1EAF) & 7) as i32;
            if d2 <= r * r - jitter * (r / 2) {
                return Some(MaterialId::Leaves);
            }
        }
    }

    // 2. Golden Desert cacti & weathered Brick ruin pillars
    if biome == SurfaceBiome::GoldenDesert {
        if let Some(mat) = sample_desert_ruin(wx, wy, seed) {
            if !mat.is_empty() {
                return Some(mat);
            }
        }

        const CACTUS_SLOT: i32 = 34;
        let cslot = wx.div_euclid(CACTUS_SLOT);
        for s in (cslot - 1)..=(cslot + 1) {
            let h = hash_1d(s, seed ^ 0xCAC7_0002);
            if (h % 100) >= 48 {
                continue;
            }
            let cx = s * CACTUS_SLOT + 8 + ((h >> 8) % 18) as i32;
            if surface_biome_at(cx, seed) != SurfaceBiome::GoldenDesert {
                continue;
            }
            let csy = surface_height_at(cx, seed);
            if csy > 65 {
                continue;
            }
            let ch = 8 + ((h >> 16) % 9) as i32;
            let dx = wx - cx;
            let step = csy - wy;
            if step >= 1 && step <= ch {
                if dx.abs() <= 1 {
                    return Some(MaterialId::Plant);
                }
                // Side arms
                let arm_h = ch / 2;
                if step == arm_h && dx.abs() <= 4 {
                    return Some(MaterialId::Plant);
                }
                if (dx == -4 || dx == 4) && step >= arm_h && step <= arm_h + 3 {
                    return Some(MaterialId::Plant);
                }
            }
        }
    }

    // 3. Lush Forest bushes & grass tufts
    if biome == SurfaceBiome::LushForest && sy <= 61 && wx.abs() > 10 {
        let bslot = wx.div_euclid(12);
        let h = hash_1d(bslot, seed ^ 0xB054_0003);
        if (h % 100) < 35 {
            let bx = bslot * 12 + 3 + ((h >> 8) % 6) as i32;
            let bsy = surface_height_at(bx, seed);
            let dx = (wx - bx).abs();
            let dy = bsy - wy;
            if dy >= 1 && dy <= 4 && dx + dy <= 4 {
                return Some(MaterialId::Plant);
            }
        }
    }

    // 4. Toxic Mire glowing Fungus caps
    if biome == SurfaceBiome::ToxicMire && sy <= 56 {
        let fslot = wx.div_euclid(14);
        let h = hash_1d(fslot, seed ^ 0xF066_0004);
        if (h % 100) < 55 {
            let fx = fslot * 14 + 3 + ((h >> 8) % 8) as i32;
            let fsy = surface_height_at(fx, seed);
            let dx = (wx - fx).abs();
            let dy = fsy - wy;
            if (dy == 1 || dy == 2) && dx <= 1 {
                return Some(MaterialId::Fungus);
            }
            if dy == 3 && dx <= 2 {
                return Some(MaterialId::Fungus);
            }
        }
    }

    None
}

/// Deterministic buried/weathered Brick ruins & pillars in Golden Desert.
fn sample_desert_ruin(wx: i32, wy: i32, seed: u64) -> Option<MaterialId> {
    const RUIN_SLOT: i32 = 112;
    let slot = wx.div_euclid(RUIN_SLOT);
    let h = hash_1d(slot, seed ^ 0xDE5E_7711);
    if (h % 100) >= 42 {
        return None;
    }

    let rx = slot * RUIN_SLOT + 36 + ((h >> 8) % 40) as i32;
    if surface_biome_at(rx, seed) != SurfaceBiome::GoldenDesert {
        return None;
    }
    let rsy = surface_height_at(rx, seed);
    let dx = wx - rx;

    // Two weathered pillars rising above sand + buried chamber with Gold
    let pillar_h = 10 + ((h >> 16) % 7) as i32;
    if wy >= rsy - pillar_h && wy <= rsy + 18 {
        // Left & right pillars
        if (dx >= -11 && dx <= -8) || (dx >= 8 && dx <= 11) {
            // Weathered top break
            let weather = ((hash_2d(wx, wy, seed ^ 0x7011) & 7) == 0) && wy < rsy - pillar_h + 3;
            if !weather {
                return Some(MaterialId::Brick);
            }
        }
        // Buried floor & roof lintel
        if dx >= -11 && dx <= 11 && ((wy >= rsy + 15 && wy <= rsy + 18) || (wy >= rsy + 5 && wy <= rsy + 7)) {
            return Some(MaterialId::Brick);
        }
        // Buried treasure interior
        if dx > -8 && dx < 8 && wy > rsy + 7 && wy < rsy + 15 {
            if wy >= rsy + 12 && dx.abs() <= 4 {
                return Some(MaterialId::Gold);
            }
            return Some(MaterialId::Air);
        }
    }

    None
}

/// Deterministic Abyssal Gold Vaults deep underground (`y > 720`).
fn sample_abyss_vault(wx: i32, wy: i32, seed: u64) -> Option<MaterialId> {
    const CELL_W: i32 = 220;
    const CELL_H: i32 = 160;
    let gx = wx.div_euclid(CELL_W);
    let gy = wy.div_euclid(CELL_H);
    let h = hash_2d(gx, gy, seed ^ 0xAB15_5A01);
    if (h % 100) >= 24 {
        return None;
    }

    let vx = gx * CELL_W + 40 + ((h >> 8) % 140) as i32;
    let vy = gy * CELL_H + 35 + ((h >> 16) % 90) as i32;
    let dx = (wx - vx).abs();
    let dy = (wy - vy).abs();

    if dx <= 14 && dy <= 9 {
        // Outer Obsidian + Brick frame
        if dx >= 12 || dy >= 7 {
            return Some(if (wx + wy) & 1 == 0 {
                MaterialId::Obsidian
            } else {
                MaterialId::Brick
            });
        }
        // Glowing ceiling strip
        if dy == 6 && wy < vy && dx <= 6 {
            return Some(MaterialId::Glowstone);
        }
        // Treasure pile on floor
        if wy >= vy + 3 && dx <= 9 {
            return Some(if (hash_2d(wx, wy, seed ^ 0x901D) & 3) == 0 {
                MaterialId::Diamond
            } else {
                MaterialId::Gold
            });
        }
        return Some(MaterialId::Air);
    }

    None
}

/// Cave interior features for Overworld: fluids, bridges, ceiling crystals, methane gas.
fn sample_overworld_cave_fill(
    wx: i32,
    wy: i32,
    biome: SurfaceBiome,
    cavern_val: f32,
    cavern_thresh: f32,
    seed: u64,
) -> Option<MaterialId> {
    let xf = wx as f32;
    let yf = wy as f32;

    // 1. Wooden cave bridges strictly in cool upper/mid caves (y = 95..300, never in VolcanicBadlands!)
    if (95..300).contains(&wy) && biome != SurfaceBiome::VolcanicBadlands {
        let band = wy.rem_euclid(76);
        if band == 36 || band == 37 {
            let bridge_n = value_noise_2d(xf * 0.015, (wy / 76) as f32 * 0.7, seed ^ 0xB21D);
            if bridge_n > 0.60 {
                return Some(MaterialId::Wood);
            }
        }
    }

    // 2. Ceiling/wall Glowstone, Fungus, and glowing Radium crystals (purely from noise gradient!)
    let edge_dist = cavern_val - cavern_thresh;
    if edge_dist > 0.0 && edge_dist < 0.042 {
        let above_val = fbm_2d(xf * 0.016, (wy - 3) as f32 * 0.020, seed ^ 0xC0DE_1, 3, 2.0, 0.5);
        let is_ceiling = above_val <= cavern_thresh;
        if is_ceiling {
            let cluster = value_noise_2d(xf * 0.09, yf * 0.09, seed ^ 0x6100);
            if wy > 720 {
                // Bioluminescent & radioactive Abyss (no spontaneous Plasma!)
                if cluster > 0.76 {
                    return Some(MaterialId::Radium);
                } else if cluster > 0.64 {
                    return Some(MaterialId::Glowstone);
                } else if cluster > 0.56 {
                    return Some(MaterialId::Fungus);
                }
            } else if wy > 260 && cluster > 0.70 {
                return Some(MaterialId::Glowstone);
            } else if biome == SurfaceBiome::ToxicMire && wy < 180 && cluster > 0.64 {
                return Some(MaterialId::Methane);
            }
        }
    }

    // 3. Underground fluid pools in lower slices of caverns (zero wild Acid; Oil strictly in 220..340)
    let pool_band = wy.rem_euclid(88);
    if pool_band >= 68 {
        let pool_n = fbm_2d(xf * 0.008, yf * 0.010, seed ^ 0xF101, 2, 2.0, 0.5);
        if pool_n > 0.52 {
            if wy >= 480 {
                return Some(MaterialId::Lava);
            } else if wy >= 340 {
                // Deep buffer strata (340..480) above Magma Depths: NO Oil, NO Acid!
                let kind = value_noise_2d(xf * 0.007, yf * 0.007, seed ^ 0xD339);
                return Some(if kind < 0.30 {
                    MaterialId::Water
                } else if kind < 0.56 {
                    MaterialId::HeavyWater
                } else if kind < 0.80 {
                    MaterialId::Slime
                } else {
                    MaterialId::Mercury
                });
            } else if wy >= 220 {
                // Mid-depth cool caves (220..340): Oil, HeavyWater, Slime, Mercury (no wild Acid!)
                let kind = value_noise_2d(xf * 0.007, yf * 0.007, seed ^ 0xD339);
                return Some(if kind < 0.25 {
                    MaterialId::Oil
                } else if kind < 0.52 {
                    MaterialId::HeavyWater
                } else if kind < 0.78 {
                    MaterialId::Slime
                } else {
                    MaterialId::Mercury
                });
            } else if wy >= 90 {
                // Upper caves (90..220) influenced by surface biome (no Lava, no Acid, no Oil!)
                return Some(match biome {
                    SurfaceBiome::FrozenTundra => MaterialId::Cryo,
                    SurfaceBiome::GoldenDesert => MaterialId::Water,
                    SurfaceBiome::ToxicMire => {
                        if pool_n > 0.64 {
                            MaterialId::HeavyWater
                        } else {
                            MaterialId::Slime
                        }
                    }
                    SurfaceBiome::VolcanicBadlands => MaterialId::Mercury,
                    SurfaceBiome::LushForest => MaterialId::Water,
                });
            }
        }
    }

    None
}

/// Solid material selection for Overworld surface crust and infinite underground strata.
fn sample_overworld_solid(
    wx: i32,
    wy: i32,
    sy: i32,
    dd: i32,
    biome: SurfaceBiome,
    seed: u64,
) -> MaterialId {
    let depth = wy - sy;
    let xf = wx as f32;
    let yf = wy as f32;

    // --- Surface crust (depth < dd) ---
    if depth < dd {
        match biome {
            SurfaceBiome::LushForest => {
                let grass_t = 3 + (hash_1d(wx, seed ^ 0x909) % 2) as i32;
                return if depth < grass_t {
                    MaterialId::Grass
                } else {
                    MaterialId::Dirt
                };
            }
            SurfaceBiome::GoldenDesert => {
                let sand_t = dd - 2;
                return if depth < sand_t {
                    MaterialId::Sand
                } else {
                    MaterialId::Dirt
                };
            }
            SurfaceBiome::FrozenTundra => {
                let snow_t = 4 + (value_noise_1d(xf * 0.08, seed ^ 0x5000) * 5.0) as i32;
                if depth < snow_t {
                    return MaterialId::Snow;
                } else if depth < snow_t + 5 {
                    return MaterialId::Ice;
                } else {
                    let pf = fbm_2d(xf * 0.04, yf * 0.04, seed ^ 0x9E2F, 2, 2.0, 0.5);
                    return if pf > 0.54 {
                        MaterialId::Permafrost
                    } else {
                        MaterialId::Stone
                    };
                }
            }
            SurfaceBiome::VolcanicBadlands => {
                let ash_n = value_noise_1d(xf * 0.06, seed ^ 0xA540);
                if depth < 4 && ash_n > 0.48 {
                    return MaterialId::Ash;
                }
                let obs_n = fbm_2d(xf * 0.045, yf * 0.045, seed ^ 0x0B51, 2, 2.0, 0.5);
                return if obs_n > 0.56 {
                    MaterialId::Obsidian
                } else {
                    MaterialId::Stone
                };
            }
            SurfaceBiome::ToxicMire => {
                let mud_t = 6 + (value_noise_1d(xf * 0.09, seed ^ 0x70D0) * 5.0) as i32;
                if depth == 0 && (hash_1d(wx, seed ^ 0xF006) % 7) == 0 {
                    return MaterialId::Fungus;
                }
                return if depth < mud_t {
                    MaterialId::Mud
                } else {
                    MaterialId::Dirt
                };
            }
        }
    }

    // --- Biome-flavored shallow underground pockets (depth < 140) ---
    if wy < 230 {
        match biome {
            SurfaceBiome::FrozenTundra => {
                let cryo_n = fbm_2d(xf * 0.05, yf * 0.05, seed ^ 0xC210, 2, 2.0, 0.5);
                if cryo_n > 0.78 {
                    return MaterialId::Cryo;
                } else if cryo_n > 0.66 {
                    return MaterialId::Permafrost;
                }
            }
            SurfaceBiome::GoldenDesert => {
                if wy >= 220 {
                    let oil_n = fbm_2d(xf * 0.04, yf * 0.04, seed ^ 0x011E, 2, 2.0, 0.5);
                    if oil_n > 0.77 {
                        return MaterialId::Oil;
                    }
                }
            }
            SurfaceBiome::VolcanicBadlands => {
                let v_n = fbm_2d(xf * 0.055, yf * 0.055, seed ^ 0x6009, 2, 2.0, 0.5);
                if v_n > 0.77 {
                    return MaterialId::Copper;
                } else if v_n > 0.71 {
                    return MaterialId::Coal;
                } else if v_n < 0.28 {
                    return MaterialId::Obsidian;
                }
            }
            SurfaceBiome::ToxicMire => {
                if wy < 180 {
                    let meth_n = fbm_2d(xf * 0.05, yf * 0.05, seed ^ 0x7E74, 2, 2.0, 0.5);
                    if meth_n > 0.78 {
                        return MaterialId::Methane;
                    }
                }
            }
            SurfaceBiome::LushForest => {}
        }
    }

    // --- Depth-stratified ores, industrial/nuclear minerals, and bedrock/obsidian ---
    let ore1 = fbm_2d(xf * 0.065, yf * 0.065, seed ^ 0x0AE1, 2, 2.0, 0.5);
    let ore2 = fbm_2d(xf * 0.075, yf * 0.075, seed ^ 0x0AE2, 2, 2.0, 0.5);
    let vein = fbm_2d(xf * 0.052, yf * 0.052, seed ^ 0x0AE3, 2, 2.0, 0.5);

    if wy > 720 {
        // The Abyss: Diamond, Gold, Glowstone, Obsidian
        if ore1 > 0.75 {
            return MaterialId::Diamond;
        }
        if ore2 > 0.76 {
            return MaterialId::Gold;
        }
        if ore1 < 0.24 {
            return MaterialId::Glowstone;
        }
        let rock_n = fbm_2d(xf * 0.03, yf * 0.03, seed ^ 0xAB15, 2, 2.0, 0.5);
        return if rock_n > 0.44 {
            MaterialId::Obsidian
        } else {
            MaterialId::Stone
        };
    }

    if wy > 480 {
        // Magma Depths: Diamond, Uranium, Lead, Graphite, Copper, Obsidian walls (no spontaneous explosives!)
        if ore1 > 0.78 {
            return MaterialId::Diamond;
        }
        if ore2 > 0.76 {
            return match hash_2d(wx / 10, wy / 10, seed ^ 0x74E2) % 4 {
                0 => MaterialId::Uranium,
                1 => MaterialId::Lead,
                2 => MaterialId::Graphite,
                _ => MaterialId::Copper,
            };
        }
        if ore1 < 0.22 {
            return MaterialId::Copper;
        }
        let obs_n = fbm_2d(xf * 0.035, yf * 0.035, seed ^ 0x0B52, 2, 2.0, 0.5);
        return if obs_n > 0.56 {
            MaterialId::Obsidian
        } else {
            MaterialId::Stone
        };
    }

    if wy > 260 {
        // Deep Caverns: Gold, Metal, Lead, Graphite, Copper (in mid strata <= 360), Glowstone
        if ore1 > 0.77 {
            return MaterialId::Gold;
        }
        if ore2 > 0.76 {
            return MaterialId::Metal;
        }
        if wy <= 360 {
            if vein > 0.75 {
                return MaterialId::Lead;
            }
            if vein < 0.24 {
                return MaterialId::Graphite;
            }
            if ore2 < 0.23 {
                return MaterialId::Copper;
            }
        }
        if ore1 < 0.21 {
            return MaterialId::Glowstone;
        }
        return MaterialId::Stone;
    }

    // Upper underground (y = 90..260): Coal, Metal, Copper, Limestone, Gravel, Gold in desert
    if ore1 > 0.75 {
        return MaterialId::Coal;
    }
    if ore2 > 0.76 {
        return if biome == SurfaceBiome::GoldenDesert {
            MaterialId::Gold
        } else {
            MaterialId::Metal
        };
    }
    if wy >= 90 {
        if vein > 0.75 {
            return MaterialId::Copper;
        }
        if vein < 0.24 {
            return MaterialId::Limestone;
        }
    }
    let gravel_n = fbm_2d(xf * 0.04, yf * 0.04, seed ^ 0x67A0, 2, 2.0, 0.5);
    if gravel_n > 0.77 {
        return MaterialId::Gravel;
    }

    MaterialId::Stone
}

// ============================================================================
// Preset 2: Caverns (Pure Noita-style Infinite Subterranean World)
// ============================================================================

fn fill_caverns_chunk(chunk: &mut Chunk, cx: i32, cy: i32, seed: u64) {
    let base_x = cx * CHUNK_SIZE_I32;
    let base_y = cy * CHUNK_SIZE_I32;

    for ly in 0..CHUNK_SIZE {
        let wy = base_y + ly as i32;
        let yf = wy as f32;

        let bg = if wy < 160 {
            BgWall::Stone
        } else if wy < 360 {
            BgWall::DeepStone
        } else if wy < 620 {
            BgWall::MagmaStone
        } else {
            BgWall::AbyssStone
        };

        for lx in 0..CHUNK_SIZE {
            let wx = base_x + lx as i32;
            let xf = wx as f32;
            let idx = ly * CHUNK_SIZE + lx;
            chunk.bg_walls[idx] = bg;

            // --- Safe lit spawn chamber around (0, 0) ---
            if wx.abs() <= 26 && (-26..=12).contains(&wy) {
                if let Some(spawn_mat) = sample_cavern_spawn_chamber(wx, wy) {
                    if !spawn_mat.is_empty() {
                        chunk.cells[idx] = Cell::new(spawn_mat, color_var_i32(wx, wy, seed));
                    }
                    continue;
                }
            }

            // Connected multi-tier horizontal caverns + vertical passages
            let tier_wave = ((yf * 0.046).sin() * 0.5 + 0.5) * 0.14;
            let cavern = fbm_2d(xf * 0.015, yf * 0.021, seed ^ 0xCA01, 3, 2.0, 0.5);
            let tunnels = ridged_fbm_2d(xf * 0.013, yf * 0.016, seed ^ 0xCA02, 2, 2.0, 0.5);

            let is_open = cavern + tier_wave > 0.56 || tunnels > 0.79;

            if is_open {
                // Hanging Stone stalactites
                if sample_cavern_stalactite(wx, wy, seed) {
                    chunk.cells[idx] = Cell::new(MaterialId::Stone, color_var_i32(wx, wy, seed));
                    continue;
                }

                // Wooden bridges spanning cavern chasms (strictly above wy = 300, far from deep Lava!)
                if wy < 300 {
                    let bridge_band = wy.rem_euclid(68);
                    if bridge_band == 30 || bridge_band == 31 {
                        let bn = value_noise_2d(
                            xf * 0.014,
                            (wy.div_euclid(68)) as f32 * 0.8,
                            seed ^ 0xCB21,
                        );
                        if bn > 0.54 {
                            chunk.cells[idx] =
                                Cell::new(MaterialId::Wood, color_var_i32(wx, wy, seed));
                            continue;
                        }
                    }
                }

                // Ceiling Glowstone clusters
                let above_open = fbm_2d(xf * 0.015, (wy - 3) as f32 * 0.021, seed ^ 0xCA01, 3, 2.0, 0.5)
                    + (((wy - 3) as f32 * 0.046).sin() * 0.5 + 0.5) * 0.14
                    > 0.56;
                if !above_open {
                    let gn = value_noise_2d(xf * 0.09, yf * 0.09, seed ^ 0xC610);
                    if gn > 0.68 {
                        chunk.cells[idx] =
                            Cell::new(MaterialId::Glowstone, color_var_i32(wx, wy, seed));
                        continue;
                    }
                }

                // Subterranean fluid vats & lakes:
                // - wy <= 360: ONLY Water, Slime, HeavyWater (NO wild Acid, NO Oil, NO Methane!)
                // - wy > 360: ONLY Lava
                let pool_band = wy.rem_euclid(84);
                if pool_band >= 66 {
                    let pn = fbm_2d(xf * 0.009, yf * 0.011, seed ^ 0xCF10, 2, 2.0, 0.5);
                    if pn > 0.50 {
                        let fluid = if wy > 360 {
                            MaterialId::Lava
                        } else {
                            let kind = value_noise_2d(xf * 0.008, yf * 0.008, seed ^ 0xCF11);
                            if kind < 0.42 {
                                MaterialId::Water
                            } else if kind < 0.72 {
                                MaterialId::Slime
                            } else {
                                MaterialId::HeavyWater
                            }
                        };
                        chunk.cells[idx] = Cell::new(fluid, color_var_i32(wx, wy, seed));
                        continue;
                    }
                }

                continue;
            }

            // Solid cavern rock with Diamond, Gold, Coal, Metal, Obsidian
            let ore1 = fbm_2d(xf * 0.068, yf * 0.068, seed ^ 0xCA91, 2, 2.0, 0.5);
            let ore2 = fbm_2d(xf * 0.074, yf * 0.074, seed ^ 0xCA92, 2, 2.0, 0.5);
            let mat = if wy > 160 && ore1 > 0.77 {
                MaterialId::Diamond
            } else if ore2 > 0.75 {
                MaterialId::Gold
            } else if ore1 < 0.22 {
                MaterialId::Glowstone
            } else if wy > 360
                && fbm_2d(xf * 0.035, yf * 0.035, seed ^ 0xCA93, 2, 2.0, 0.5) > 0.56
            {
                MaterialId::Obsidian
            } else if ore2 < 0.24 {
                MaterialId::Coal
            } else {
                MaterialId::Stone
            };
            chunk.cells[idx] = Cell::new(mat, color_var_i32(wx, wy, seed));
        }
    }
}

/// Safe, warmly lit spawn chamber around `(0, 0)` for `WorldPreset::Caverns`.
fn sample_cavern_spawn_chamber(wx: i32, wy: i32) -> Option<MaterialId> {
    // Solid Wood + Stone platform directly beneath (0, 0)
    if wx.abs() <= 14 && (1..=6).contains(&wy) {
        let thick = if wx.abs() <= 10 { 6 } else { 4 };
        if wy <= thick {
            return Some(if wy <= 2 && wx.abs() <= 9 {
                MaterialId::Wood
            } else {
                MaterialId::Stone
            });
        }
    }

    // Glowing crystal cluster on the spawn chamber ceiling
    if wx.abs() <= 4 && (-22..=-19).contains(&wy) && wx.abs() + (wy + 22) <= 4 {
        return Some(MaterialId::Glowstone);
    }

    // Oval air chamber above the platform
    let nx = wx as f32 / 22.0;
    let ny = (wy + 9) as f32 / 14.0;
    if nx * nx + ny * ny <= 1.0 && wy <= 0 {
        return Some(MaterialId::Air);
    }

    None
}

/// Deterministic stalactites hanging from cavern ceilings without cross-chunk scans.
fn sample_cavern_stalactite(wx: i32, wy: i32, seed: u64) -> bool {
    const STAL_SLOT: i32 = 16;
    let slot = wx.div_euclid(STAL_SLOT);
    let h = hash_1d(slot, seed ^ 0x57A1_AC71);
    if (h % 100) >= 40 {
        return false;
    }

    let sx = slot * STAL_SLOT + 4 + ((h >> 8) % 8) as i32;
    let dx = (wx - sx).abs();
    if dx > 2 {
        return false;
    }

    let len = 6 + ((h >> 16) % 10) as i32;
    // Check if there is a solid ceiling within `len` pixels above `wy`
    let sxf = sx as f32;
    for dy in 1..=len {
        let cy = wy - dy;
        let cyf = cy as f32;
        let tier = ((cyf * 0.046).sin() * 0.5 + 0.5) * 0.14;
        let cav = fbm_2d(sxf * 0.015, cyf * 0.021, seed ^ 0xCA01, 3, 2.0, 0.5);
        if cav + tier <= 0.56 {
            // `cy` is ceiling rock, so `dy` is distance below ceiling
            let max_hw = ((1.0 - dy as f32 / len as f32) * 2.5).round() as i32;
            return dx <= max_hw;
        }
    }

    false
}

// ============================================================================
// Preset 3: Flat (Clean Infinite Sandbox Canvas)
// ============================================================================

fn fill_flat_chunk(chunk: &mut Chunk, cx: i32, cy: i32, seed: u64) {
    let base_x = cx * CHUNK_SIZE_I32;
    let base_y = cy * CHUNK_SIZE_I32;

    for ly in 0..CHUNK_SIZE {
        let wy = base_y + ly as i32;
        let (bg, mat) = if wy < 80 {
            (BgWall::Sky, MaterialId::Air)
        } else if wy <= 83 {
            (BgWall::Dirt, MaterialId::Grass)
        } else if wy <= 100 {
            (BgWall::Dirt, MaterialId::Dirt)
        } else if wy <= 140 {
            (BgWall::Stone, MaterialId::Stone)
        } else {
            (BgWall::DeepStone, MaterialId::Bedrock)
        };

        for lx in 0..CHUNK_SIZE {
            let idx = ly * CHUNK_SIZE + lx;
            chunk.bg_walls[idx] = bg;
            if !mat.is_empty() {
                let wx = base_x + lx as i32;
                chunk.cells[idx] = Cell::new(mat, color_var_i32(wx, wy, seed));
            }
        }
    }
}

// ============================================================================
// Safe Spawn Helpers
// ============================================================================

fn is_safe_spawn(grid: &WorldGrid, x: i32, y: i32) -> bool {
    let Some(below) = grid.get(x, y + 1) else {
        return false;
    };
    if !below.mat.is_solid() && !below.mat.is_powder() {
        return false;
    }
    // Check 16px clear headroom and 3px body width
    for dy in 0..16 {
        for dx in -1..=1 {
            if !grid.get(x + dx, y - dy).is_some_and(|c| c.is_empty()) {
                return false;
            }
        }
    }
    true
}

fn find_or_prepare_overworld_spawn(grid: &mut WorldGrid, seed: u64) -> IVec2 {
    for offset in 0..=48 {
        let candidates = if offset == 0 {
            [0, 0]
        } else {
            [offset, -offset]
        };
        let count = if offset == 0 { 1 } else { 2 };
        for &x in &candidates[..count] {
            let sy = surface_height_at(x, seed);
            for y in (sy - 6)..=(sy + 6) {
                if is_safe_spawn(grid, x, y) {
                    return IVec2::new(x, y);
                }
            }
        }
    }

    // Fallback: guarantee a clean spawn platform right at x = 0
    let sy = surface_height_at(0, seed);
    let spawn_y = sy - 1;
    ensure_safe_spawn_at(grid, 0, spawn_y, seed, MaterialId::Grass, MaterialId::Dirt);
    IVec2::new(0, spawn_y)
}

fn ensure_safe_spawn_at(
    grid: &mut WorldGrid,
    x: i32,
    y: i32,
    seed: u64,
    top_mat: MaterialId,
    sub_mat: MaterialId,
) {
    // Carve 18px headroom
    for dy in 0..18 {
        for dx in -4..=4 {
            grid.set(x + dx, y - dy, Cell::air());
        }
    }
    // Guarantee solid platform underneath
    for dx in -4..=4 {
        for dy in 1..=4 {
            let mat = if dy == 1 { top_mat } else { sub_mat };
            grid.set(x + dx, y + dy, Cell::new(mat, color_var_i32(x + dx, y + dy, seed)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_presets_produce_valid_safe_spawns() {
        for preset in [
            WorldPreset::Overworld,
            WorldPreset::Caverns,
            WorldPreset::Flat,
        ] {
            let mut grid = WorldGrid::new(0);
            let spawn = init_world(&mut grid, preset, 42_069);

            assert!(
                !grid.chunks.is_empty(),
                "Preset {:?} should generate initial chunks",
                preset
            );
            assert!(
                grid.is_solid_at(spawn.x, spawn.y + 1),
                "Preset {:?} spawn {:?} must stand on solid ground",
                preset,
                spawn
            );
            for dy in 0..16 {
                assert!(
                    grid.get(spawn.x, spawn.y - dy)
                        .is_some_and(|c| c.is_empty()),
                    "Preset {:?} spawn {:?} must have >=16px clear headroom (blocked at dy={})",
                    preset,
                    spawn,
                    dy
                );
            }
        }
    }

    #[test]
    fn streaming_far_coordinates_is_deterministic_and_preserves_edits() {
        let seed = 987_654_321;
        let mut grid_a = WorldGrid::new(seed);
        let mut grid_b = WorldGrid::new(seed);

        let far_coords = [(5000, 45), (-4000, 30), (120, 800), (-300, -130)];

        for &(wx, wy) in &far_coords {
            ensure_chunks_around(&mut grid_a, wx, wy, 1, 1, WorldPreset::Overworld);
            ensure_chunks_around(&mut grid_b, wx, wy, 1, 1, WorldPreset::Overworld);
            assert_eq!(
                grid_a.get(wx, wy).map(|c| c.mat),
                grid_b.get(wx, wy).map(|c| c.mat),
                "Chunk generation must be deterministic at ({wx}, {wy})"
            );
        }

        // Edit a cell at a far coordinate, then re-call generate_chunk / ensure_chunks_around
        let (ex, ey) = (5000, 45);
        grid_a.set(ex, ey, Cell::new(MaterialId::Diamond, 123));
        let ((ecx, ecy), _, _) = world_to_chunk(ex, ey);
        generate_chunk(&mut grid_a, ecx, ecy, WorldPreset::Overworld, seed);
        ensure_chunks_around(&mut grid_a, ex, ey, 2, 2, WorldPreset::Overworld);

        let edited = grid_a.get(ex, ey).expect("edited chunk must remain loaded");
        assert_eq!(edited.mat, MaterialId::Diamond);
        assert_eq!(edited.color_var, 123);
    }

    #[test]
    fn biome_at_reports_expected_layers() {
        let seed = 1337;
        assert_eq!(biome_at(0, 40, WorldPreset::Flat, seed), "Плоский мир");
        assert_eq!(biome_at(0, -100, WorldPreset::Overworld, seed), "Небесные острова");
        assert_eq!(biome_at(0, 40, WorldPreset::Overworld, seed), "Пышный лес");
        assert_eq!(biome_at(0, 200, WorldPreset::Overworld, seed), "Глубокие пещеры");
        assert_eq!(biome_at(0, 400, WorldPreset::Overworld, seed), "Магмовые глубины");
        assert_eq!(biome_at(0, 700, WorldPreset::Overworld, seed), "Бездна");

        assert_eq!(biome_at(0, 0, WorldPreset::Caverns, seed), "Верхние пещеры");
        assert_eq!(biome_at(0, 200, WorldPreset::Caverns, seed), "Кристальный грот");
        assert_eq!(biome_at(0, 400, WorldPreset::Caverns, seed), "Магмовые глубины");
        assert_eq!(biome_at(0, 700, WorldPreset::Caverns, seed), "Бездна");
    }

    #[test]
    fn generated_world_has_no_spontaneous_explosions() {
        // Test Overworld: surface spawn, Deep Caverns (0, 320), and Magma Depths (0, 520).
        {
            let mut grid = WorldGrid::new(0);
            let spawn = init_world(&mut grid, WorldPreset::Overworld, 42_069);

            for &(label, cx, cy) in &[
                ("surface spawn", spawn.x, spawn.y),
                ("Deep Caverns (0, 320)", 0, 320),
                ("Magma Depths (0, 520)", 0, 520),
            ] {
                ensure_chunks_around(&mut grid, cx, cy, 8, 6, WorldPreset::Overworld);
                grid.wake_all();
                for _ in 0..80 {
                    crate::sim::step::step_simulation(&mut grid, cx, cy);
                }
                assert_eq!(
                    grid.explosion_shake, 0.0,
                    "Overworld produced spontaneous explosion shake at {label}"
                );
                assert!(
                    grid.pending_explosions.is_empty(),
                    "Overworld queued spontaneous explosions at {label}"
                );
            }
        }

        // Test Caverns: spawn (0, 0) and deep transition/magma layer (0, 420).
        {
            let mut grid = WorldGrid::new(0);
            let _spawn = init_world(&mut grid, WorldPreset::Caverns, 42_069);

            for &(label, cx, cy) in &[
                ("Caverns spawn (0, 0)", 0, 0),
                ("Caverns magma (0, 420)", 0, 420),
            ] {
                ensure_chunks_around(&mut grid, cx, cy, 8, 6, WorldPreset::Caverns);
                grid.wake_all();
                for _ in 0..80 {
                    crate::sim::step::step_simulation(&mut grid, cx, cy);
                }
                assert_eq!(
                    grid.explosion_shake, 0.0,
                    "Caverns produced spontaneous explosion shake at {label}"
                );
                assert!(
                    grid.pending_explosions.is_empty(),
                    "Caverns queued spontaneous explosions at {label}"
                );
            }
        }
    }
}
