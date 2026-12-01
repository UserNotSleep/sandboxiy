//! Playable pixel-scale Explorer character with infinite-world terrain collision,
//! slope stepping, swimming, jetpack, surface physics, hazards, oxygen, grappling hook,
//! and throwable bouncing bombs.

use bevy::prelude::*;

use crate::sim::grid::{WorldGrid, FLAG_FREE_FALL};
use crate::sim::material::MaterialId;
use crate::state::{CameraMode, GameMode, HoveredPixelInfo, SandboxState, StatusToast, UiPointerState};
use crate::tools::{bevy_to_grid, CameraRig};

pub const PLAYER_WIDTH: i32 = 6;
pub const PLAYER_HEIGHT: i32 = 11;

#[derive(Debug, Clone, Copy, Default)]
pub struct GrappleHook {
    pub active: bool,
    pub anchor: Vec2, // in world grid pixel coords
    pub rope_len: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct ThrownBomb {
    pub pos: Vec2, // in world grid pixel coords
    pub vel: Vec2,
    pub fuse: f32,
    pub radius: i32,
}

#[derive(Resource, Default)]
pub struct ThrownBombs {
    pub list: Vec<ThrownBomb>,
}

pub const MAX_VISUAL_PARTICLES: usize = 600;

#[derive(Debug, Clone, Copy)]
pub struct VisualParticle {
    pub pos: Vec2,      // world grid pixel coords
    pub vel: Vec2,      // pixels/sec
    pub color: [u8; 3],
    pub end_color: [u8; 3],
    pub life: f32,
    pub max_life: f32,
    pub gravity: f32,
    pub size: u8,       // 1 or 2 pixels
    pub emissive: bool, // glows brightly even in dark caves
}

#[derive(Resource, Default)]
pub struct VisualParticles {
    pub list: Vec<VisualParticle>,
}

impl VisualParticles {
    pub fn spawn(&mut self, p: VisualParticle) {
        if self.list.len() >= MAX_VISUAL_PARTICLES {
            self.list.swap_remove(0);
        }
        self.list.push(p);
    }
}

pub fn update_visual_particles(time: Res<Time>, mut particles: ResMut<VisualParticles>) {
    let dt = time.delta_secs().min(0.05);
    if dt <= 0.0 || particles.list.is_empty() {
        return;
    }
    let drag = (-1.8 * dt).exp();
    particles.list.retain_mut(|p| {
        p.life -= dt;
        if p.life <= 0.0 {
            return false;
        }
        p.vel.y += p.gravity * dt;
        p.vel *= drag;
        p.pos += p.vel * dt;
        true
    });
}

#[inline]
fn rand_f32(grid: &mut WorldGrid) -> f32 {
    grid.rand_u8() as f32 / 255.0
}

#[inline]
fn rand_range(grid: &mut WorldGrid, min: f32, max: f32) -> f32 {
    min + (max - min) * rand_f32(grid)
}

#[inline]
fn scale_rgb(c: [u8; 3], factor: f32) -> [u8; 3] {
    [
        (c[0] as f32 * factor).clamp(0.0, 255.0) as u8,
        (c[1] as f32 * factor).clamp(0.0, 255.0) as u8,
        (c[2] as f32 * factor).clamp(0.0, 255.0) as u8,
    ]
}

#[inline]
fn mat_is_emissive(mat: MaterialId) -> bool {
    let e = mat.props().emission;
    (e[0] | e[1] | e[2]) > 0
}

#[derive(Resource)]
pub struct Player {
    /// Bottom-center position in infinite world grid pixel coordinates (y increases downward).
    pub pos: Vec2,
    pub vel: Vec2,
    pub on_ground: bool,
    pub in_liquid: bool,
    pub facing_right: bool,
    pub hp: f32,
    pub max_hp: f32,
    pub oxygen: f32,
    pub max_oxygen: f32,
    pub burn_timer: f32,
    pub radiation_dose: f32,
    pub current_rad_rate: f32,
    pub jetpack_fuel: f32,
    pub max_jetpack_fuel: f32,
    pub using_jetpack: bool,
    pub walk_phase: f32,
    pub spawn_pos: IVec2,
    pub grapple: GrappleHook,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            pos: Vec2::new(0.5, 20.0),
            vel: Vec2::ZERO,
            on_ground: false,
            in_liquid: false,
            facing_right: true,
            hp: 100.0,
            max_hp: 100.0,
            oxygen: 100.0,
            max_oxygen: 100.0,
            burn_timer: 0.0,
            radiation_dose: 0.0,
            current_rad_rate: 0.0,
            jetpack_fuel: 1.0,
            max_jetpack_fuel: 1.0,
            using_jetpack: false,
            walk_phase: 0.0,
            spawn_pos: IVec2::new(0, 20),
            grapple: GrappleHook::default(),
        }
    }
}

impl Player {
    pub fn respawn_at(&mut self, spawn: IVec2) {
        self.spawn_pos = spawn;
        self.pos = Vec2::new(spawn.x as f32 + 0.5, spawn.y as f32);
        self.vel = Vec2::ZERO;
        self.on_ground = false;
        self.in_liquid = false;
        self.hp = self.max_hp;
        self.oxygen = self.max_oxygen;
        self.burn_timer = 0.0;
        self.radiation_dose = 0.0;
        self.current_rad_rate = 0.0;
        self.jetpack_fuel = self.max_jetpack_fuel;
        self.using_jetpack = false;
        self.grapple = GrappleHook::default();
    }

    /// Bounding box in integer world pixel coordinates: (min_x, max_x, min_y, max_y) inclusive.
    #[inline]
    pub fn bounds(&self) -> (i32, i32, i32, i32) {
        let cx = self.pos.x.floor() as i32;
        let by = self.pos.y.floor() as i32;
        let half_w = PLAYER_WIDTH / 2;
        (cx - half_w, cx + half_w - 1, by - PLAYER_HEIGHT + 1, by)
    }

    /// Center of the player in pixel coordinates.
    #[inline]
    pub fn center(&self) -> Vec2 {
        Vec2::new(self.pos.x, self.pos.y - (PLAYER_HEIGHT as f32 * 0.5))
    }
}

fn box_collides(grid: &WorldGrid, pos: Vec2) -> bool {
    let cx = pos.x.floor() as i32;
    let by = pos.y.floor() as i32;
    let half_w = PLAYER_WIDTH / 2;
    let min_x = cx - half_w;
    let max_x = cx + half_w - 1;
    let min_y = by - PLAYER_HEIGHT + 1;
    let max_y = by;

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            if grid.is_solid_at(x, y) {
                return true;
            }
        }
    }
    false
}

fn check_in_liquid(grid: &WorldGrid, pos: Vec2) -> bool {
    let cx = pos.x.floor() as i32;
    let by = pos.y.floor() as i32;
    let mut liquid_count = 0;
    for dy in 1..=PLAYER_HEIGHT - 2 {
        if grid.is_liquid_at(cx, by - dy) {
            liquid_count += 1;
        }
    }
    liquid_count >= 2
}

fn sample_liquid_material(grid: &WorldGrid, pos: Vec2) -> Option<MaterialId> {
    let cx = pos.x.floor() as i32;
    let by = pos.y.floor() as i32;
    for dy in 0..=PLAYER_HEIGHT - 2 {
        if let Some(cell) = grid.get(cx, by - dy) {
            if matches!(
                cell.mat,
                MaterialId::Water
                    | MaterialId::Lava
                    | MaterialId::Slime
                    | MaterialId::Acid
                    | MaterialId::Honey
            ) {
                return Some(cell.mat);
            }
        }
    }
    None
}

/// Inspect materials directly beneath the player's feet.
fn sample_ground_surface(grid: &WorldGrid, player: &Player) -> (bool, bool, Option<MaterialId>) {
    let (min_x, max_x, _, max_y) = player.bounds();
    let foot_y = max_y + 1;
    let mut on_bouncy = false;
    let mut on_icy = false;
    let mut ground_mat = None;
    for x in min_x..=max_x {
        if let Some(cell) = grid.get(x, foot_y) {
            if ground_mat.is_none() && (cell.mat.is_solid() || cell.mat.is_powder()) {
                ground_mat = Some(cell.mat);
            }
            match cell.mat {
                MaterialId::Bouncy => on_bouncy = true,
                MaterialId::Ice | MaterialId::Permafrost => on_icy = true,
                _ => {}
            }
        }
    }
    (on_bouncy, on_icy, ground_mat)
}

/// Samples ambient ionizing radiation at `(cx, cy)` using a 12-ray attenuated star up to 22px
/// (step 2px, plus center cell), attenuated by material `radiation_shielding`.
pub fn sample_radiation_at(grid: &WorldGrid, cx: i32, cy: i32) -> f32 {
    const RAY_DIRS: [(f32, f32); 12] = [
        (1.0, 0.0),
        (0.8660254, 0.5),
        (0.5, 0.8660254),
        (0.0, 1.0),
        (-0.5, 0.8660254),
        (-0.8660254, 0.5),
        (-1.0, 0.0),
        (-0.8660254, -0.5),
        (-0.5, -0.8660254),
        (0.0, -1.0),
        (0.5, -0.8660254),
        (0.8660254, -0.5),
    ];

    let mut total = 0.0f32;

    if let Some(center) = grid.get(cx, cy) {
        let em = center.mat.props().radiation_emission as f32;
        if em > 0.0 {
            total += em * 0.45;
        }
    }

    for (dx, dy) in RAY_DIRS {
        let mut transmittance = 1.0f32;
        let mut dist = 2;
        while dist <= 22 {
            let sx = cx + (dx * dist as f32).round() as i32;
            let sy = cy + (dy * dist as f32).round() as i32;
            let Some(cell) = grid.get(sx, sy) else {
                break;
            };
            let props = cell.mat.props();
            if props.radiation_emission > 0 {
                let falloff = 1.0 / (1.0 + dist as f32 * 0.18);
                total += (props.radiation_emission as f32) * 0.12 * transmittance * falloff;
            }
            if props.radiation_shielding > 0 {
                transmittance *=
                    (1.0 - (props.radiation_shielding as f32 / 100.0) * 0.55).max(0.0);
                if transmittance < 0.01 {
                    break;
                }
            }
            dist += 2;
        }
    }

    total.clamp(0.0, 100.0)
}

#[derive(Default)]
struct EnvContacts {
    in_viscous: bool,
    touching_extinguish: bool,
    touching_fire: bool,
    touching_lava: bool,
    touching_acid: bool,
    touching_plasma: bool,
    touching_chlorine: bool,
    head_submerged: bool,
}

fn sample_environment(grid: &WorldGrid, player: &Player) -> EnvContacts {
    let (min_x, max_x, min_y, max_y) = player.bounds();
    let mut env = EnvContacts::default();

    // Body + 1px contact halo for hazards/liquids
    for y in (min_y - 1)..=(max_y + 1) {
        for x in (min_x - 1)..=(max_x + 1) {
            let Some(cell) = grid.get(x, y) else {
                continue;
            };
            let inside_body = x >= min_x && x <= max_x && y >= min_y && y <= max_y;
            match cell.mat {
                MaterialId::Honey | MaterialId::Slime => {
                    if inside_body {
                        env.in_viscous = true;
                    }
                    if cell.mat == MaterialId::Slime {
                        env.touching_extinguish = true;
                    }
                }
                MaterialId::Water | MaterialId::Cryo => {
                    env.touching_extinguish = true;
                }
                MaterialId::Fire | MaterialId::Napalm | MaterialId::Ember => {
                    env.touching_fire = true;
                }
                MaterialId::Lava => {
                    env.touching_fire = true;
                    env.touching_lava = true;
                }
                MaterialId::Plasma => {
                    env.touching_fire = true;
                    env.touching_plasma = true;
                }
                MaterialId::Acid => {
                    env.touching_acid = true;
                }
                MaterialId::Chlorine => {
                    if inside_body {
                        env.touching_chlorine = true;
                    }
                }
                _ => {}
            }
        }
    }

    // Check if head region is submerged in a breathable-blocking liquid
    let cx = player.pos.x.floor() as i32;
    let mut head_liquid = 0;
    for y in min_y..=(min_y + 2) {
        for x in (cx - 1)..=(cx + 1) {
            if let Some(cell) = grid.get(x, y) {
                if matches!(
                    cell.mat,
                    MaterialId::Water
                        | MaterialId::Oil
                        | MaterialId::Acid
                        | MaterialId::Honey
                        | MaterialId::Slime
                        | MaterialId::Cryo
                        | MaterialId::Mercury
                        | MaterialId::Nitro
                        | MaterialId::Napalm
                ) {
                    head_liquid += 1;
                }
            }
        }
    }
    env.head_submerged = head_liquid >= 4;
    env
}

/// Raycast from `origin` toward `target` up to `max_dist` pixels, returning the first solid hit.
fn raycast_grapple(grid: &WorldGrid, origin: Vec2, target: Vec2, max_dist: f32) -> Option<(Vec2, f32)> {
    let delta = target - origin;
    let dist = delta.length();
    if dist < 2.0 {
        return None;
    }
    let dir = delta / dist;
    let steps = max_dist.ceil() as i32;

    for i in 4..=steps {
        let d = i as f32;
        let p = origin + dir * d;
        let gx = p.x.floor() as i32;
        let gy = p.y.floor() as i32;
        if grid.is_solid_at(gx, gy) {
            return Some((Vec2::new(gx as f32 + 0.5, gy as f32 + 0.5), d.max(10.0)));
        }
    }
    None
}

/// Gently push loose powders away or nudge player upward if buried by falling sand/gravel.
fn resolve_buried_player(player: &mut Player, grid: &mut WorldGrid) {
    if !box_collides(grid, player.pos) {
        return;
    }

    // First try stepping upward up to 6 pixels to escape shallow burial.
    for lift in 1..=6 {
        let candidate = Vec2::new(player.pos.x, player.pos.y - lift as f32);
        if !box_collides(grid, candidate) {
            player.pos = candidate;
            return;
        }
    }

    // Next try a small horizontal nudge in case a solid wall overlaps one side.
    for nudge_x in [-1.0, 1.0, -2.0, 2.0] {
        let candidate = Vec2::new(player.pos.x + nudge_x, player.pos.y);
        if !box_collides(grid, candidate) {
            player.pos = candidate;
            return;
        }
    }

    // If buried in loose powder, displace powders inside player's torso upward or sideways.
    let (min_x, max_x, min_y, max_y) = player.bounds();
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            if let Some(cell) = grid.get(x, y) {
                if cell.mat.is_powder() {
                    let candidates = [
                        (x, min_y - 2),
                        (x, min_y - 4),
                        (min_x - 2, y),
                        (max_x + 2, y),
                    ];
                    for (tx, ty) in candidates {
                        if let Some(target) = grid.get(tx, ty) {
                            if target.is_empty() || target.mat.is_gas() || target.mat.is_liquid() {
                                let mut moved = cell;
                                moved.flags |= FLAG_FREE_FALL;
                                grid.set(tx, ty, moved);
                                grid.set_mat(x, y, MaterialId::Air);
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn update_player(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<SandboxState>,
    hovered: Res<HoveredPixelInfo>,
    ui_ptr: Res<UiPointerState>,
    mut toast: ResMut<StatusToast>,
    mut player: ResMut<Player>,
    mut grid: ResMut<WorldGrid>,
    mut particles: ResMut<VisualParticles>,
) {
    if state.camera_mode != CameraMode::Explorer {
        player.using_jetpack = false;
        return;
    }

    let dt = time.delta_secs().min(0.05);
    resolve_buried_player(&mut player, &mut grid);

    let was_on_ground = player.on_ground;
    let was_in_liquid = player.in_liquid;
    player.in_liquid = check_in_liquid(&grid, player.pos);
    let env = sample_environment(&grid, &player);
    let (mut on_bouncy, on_icy, mut ground_mat) = if player.on_ground {
        sample_ground_surface(&grid, &player)
    } else {
        (false, false, None)
    };

    // --- Liquid Splash Particles ---
    if player.in_liquid {
        if let Some(liq_mat) = sample_liquid_material(&grid, player.pos) {
            let speed = player.vel.length();
            let base = liq_mat.props().base_color;
            let end_col = scale_rgb(base, 0.55);
            let emissive = mat_is_emissive(liq_mat);
            if !was_in_liquid && speed > 24.0 {
                let count = ((speed / 18.0) as usize).clamp(5, 10);
                for _ in 0..count {
                    let life = rand_range(&mut grid, 0.22, 0.44);
                    let size = if grid.rand_chance(1, 3) { 2 } else { 1 };
                    particles.spawn(VisualParticle {
                        pos: Vec2::new(
                            player.pos.x + rand_range(&mut grid, -3.0, 3.0),
                            player.pos.y - rand_range(&mut grid, 1.0, 6.0),
                        ),
                        vel: Vec2::new(
                            rand_range(&mut grid, -52.0, 52.0) + player.vel.x * 0.2,
                            rand_range(&mut grid, -68.0, -22.0),
                        ),
                        color: base,
                        end_color: end_col,
                        life,
                        max_life: life,
                        gravity: 175.0,
                        size,
                        emissive,
                    });
                }
            } else if speed > 32.0 && grid.rand_chance(1, 3) {
                let life = rand_range(&mut grid, 0.16, 0.30);
                particles.spawn(VisualParticle {
                    pos: Vec2::new(
                        player.pos.x + rand_range(&mut grid, -2.5, 2.5),
                        player.pos.y - rand_range(&mut grid, 2.0, 7.0),
                    ),
                    vel: Vec2::new(
                        -player.vel.x * 0.25 + rand_range(&mut grid, -18.0, 18.0),
                        rand_range(&mut grid, -34.0, -8.0),
                    ),
                    color: base,
                    end_color: end_col,
                    life,
                    max_life: life,
                    gravity: 135.0,
                    size: 1,
                    emissive,
                });
            }
        }
    }

    // --- Fire / Extinguishing / Hazards / Oxygen ---
    if env.touching_extinguish {
        player.burn_timer = 0.0;
    } else if env.touching_fire {
        player.burn_timer = 3.0;
    }

    if player.burn_timer > 0.0 {
        player.burn_timer = (player.burn_timer - dt).max(0.0);
        // Emit cosmetic floating ember particles (never MaterialId::Fire, which would re-ignite the player!)
        if grid.rand_chance(1, 2) {
            let (min_x, max_x, min_y, max_y) = player.bounds();
            let count = if grid.rand_chance(1, 3) { 2 } else { 1 };
            for _ in 0..count {
                let px = rand_range(&mut grid, min_x as f32, max_x as f32 + 1.0);
                let py = rand_range(&mut grid, min_y as f32, max_y as f32 + 1.0);
                let life = rand_range(&mut grid, 0.22, 0.46);
                let hot = grid.rand_bool();
                particles.spawn(VisualParticle {
                    pos: Vec2::new(px, py),
                    vel: Vec2::new(
                        rand_range(&mut grid, -18.0, 18.0) + player.vel.x * 0.15,
                        rand_range(&mut grid, -44.0, -16.0),
                    ),
                    color: if hot { [255, 220, 95] } else { [255, 135, 35] },
                    end_color: [175, 35, 15],
                    life,
                    max_life: life,
                    gravity: -26.0,
                    size: 1,
                    emissive: true,
                });
            }
        }
    }

    // Bubbles & Oxygen
    if env.head_submerged {
        // Cute rising bubbles from the player's head in BOTH Creative & Survival modes
        if grid.rand_chance(1, 16) {
            let cx = player.pos.x.floor() as i32 + if player.facing_right { 1 } else { -1 };
            let head_y = player.bounds().2 - 1;
            if let Some(c) = grid.get(cx, head_y) {
                if c.is_empty() || c.mat.is_liquid() {
                    grid.set_mat(cx, head_y, MaterialId::Bubble);
                }
            }
        }
        if state.game_mode == GameMode::Survival {
            player.oxygen = (player.oxygen - 11.0 * dt).max(0.0);
        } else {
            player.oxygen = player.max_oxygen;
        }
    } else {
        player.oxygen = (player.oxygen + 42.0 * dt).min(player.max_oxygen);
    }

    // --- Geiger Sensor & Radiation Dose ---
    {
        let center = player.center();
        let px = center.x.floor() as i32;
        let py = center.y.floor() as i32;
        let rate = sample_radiation_at(&grid, px, py);
        player.current_rad_rate = rate;
        if rate > 8.0 {
            player.radiation_dose = (player.radiation_dose + (rate - 8.0) * 0.35 * dt).min(100.0);
        } else {
            player.radiation_dose = (player.radiation_dose - 6.0 * dt).max(0.0);
        }
    }

    // Survival HP damage & death
    if state.game_mode == GameMode::Survival {
        let mut dps = 0.0f32;
        if env.touching_acid {
            dps += 22.0;
        }
        if env.touching_lava {
            dps += 42.0;
        }
        if env.touching_plasma {
            dps += 55.0;
        }
        if env.touching_chlorine {
            dps += 14.0;
        }
        if player.burn_timer > 0.0 {
            dps += 8.0;
        }
        if env.head_submerged && player.oxygen <= 0.0 {
            dps += 14.0;
        }
        if player.radiation_dose > 25.0 {
            dps += (player.radiation_dose - 25.0) * 0.18;
            if grid.rand_chance(1, 5) {
                let (min_x, max_x, min_y, max_y) = player.bounds();
                let life = rand_range(&mut grid, 0.18, 0.38);
                particles.spawn(VisualParticle {
                    pos: Vec2::new(
                        rand_range(&mut grid, min_x as f32 - 1.0, max_x as f32 + 2.0),
                        rand_range(&mut grid, min_y as f32 - 1.0, max_y as f32 + 1.0),
                    ),
                    vel: Vec2::new(
                        rand_range(&mut grid, -14.0, 14.0),
                        rand_range(&mut grid, -26.0, -6.0),
                    ),
                    color: [130, 255, 110],
                    end_color: [30, 160, 45],
                    life,
                    max_life: life,
                    gravity: -12.0,
                    size: 1,
                    emissive: true,
                });
            }
        }
        if dps > 0.0 {
            player.hp = (player.hp - dps * dt).max(0.0);
        }

        if player.hp <= 0.0 {
            let center = player.center();
            let cx = center.x.floor() as i32;
            let cy = center.y.floor() as i32;
            for dy in -4..=4 {
                for dx in -4..=4 {
                    if dx * dx + dy * dy <= 16 {
                        if let Some(c) = grid.get(cx + dx, cy + dy) {
                            if c.is_empty() || c.mat.is_gas() {
                                let mat = if grid.rand_bool() {
                                    MaterialId::Spark
                                } else {
                                    MaterialId::Smoke
                                };
                                grid.set_mat(cx + dx, cy + dy, mat);
                            }
                        }
                    }
                }
            }
            let sp = player.spawn_pos;
            player.respawn_at(sp);
            toast.show("Вы погибли! Возрождение в лагере");
            return;
        }
    } else {
        player.hp = player.max_hp;
        player.oxygen = player.max_oxygen;
    }

    // --- Input ---
    let move_left = keys.pressed(KeyCode::KeyA) || keys.pressed(KeyCode::ArrowLeft);
    let move_right = keys.pressed(KeyCode::KeyD) || keys.pressed(KeyCode::ArrowRight);
    let dive_held = keys.pressed(KeyCode::KeyS) || keys.pressed(KeyCode::ArrowDown);
    let jump_pressed = keys.just_pressed(KeyCode::KeyW)
        || keys.just_pressed(KeyCode::Space)
        || keys.just_pressed(KeyCode::ArrowUp);
    let jump_held = keys.pressed(KeyCode::KeyW)
        || keys.pressed(KeyCode::Space)
        || keys.pressed(KeyCode::ArrowUp);

    // --- Grappling Hook (`E` key) ---
    if keys.just_pressed(KeyCode::KeyE) && !ui_ptr.over_ui {
        if player.grapple.active {
            player.grapple.active = false;
        } else if let Some(target_px) = hovered.world_pos {
            let target = Vec2::new(target_px.x as f32 + 0.5, target_px.y as f32 + 0.5);
            if let Some((anchor, rope_len)) = raycast_grapple(&grid, player.center(), target, 160.0) {
                player.grapple = GrappleHook {
                    active: true,
                    anchor,
                    rope_len,
                };
                player.on_ground = false;
            }
        }
    }

    // Release grapple if anchor block was destroyed
    if player.grapple.active {
        let ax = player.grapple.anchor.x.floor() as i32;
        let ay = player.grapple.anchor.y.floor() as i32;
        if !grid.is_solid_at(ax, ay) {
            player.grapple.active = false;
        }
    }

    let mut input_x = 0.0f32;
    if move_left {
        input_x -= 1.0;
        player.facing_right = false;
    }
    if move_right {
        input_x += 1.0;
        player.facing_right = true;
    }

    // --- Horizontal Acceleration & Surface Friction ---
    let max_speed = if env.in_viscous {
        26.0
    } else if player.in_liquid {
        48.0
    } else if player.grapple.active {
        175.0
    } else if on_icy {
        108.0
    } else {
        88.0
    };

    let accel = if env.in_viscous {
        160.0
    } else if player.grapple.active {
        260.0
    } else if player.on_ground {
        if on_icy { 210.0 } else { 520.0 }
    } else {
        300.0
    };

    if input_x != 0.0 {
        player.vel.x = (player.vel.x + input_x * accel * dt).clamp(-max_speed, max_speed);
        player.walk_phase += dt * if env.in_viscous { 5.0 } else { 11.0 };
    } else {
        let friction = if env.in_viscous {
            16.0
        } else if player.grapple.active {
            1.2
        } else if player.on_ground {
            if on_icy { 1.4 } else { 14.0 }
        } else {
            4.5
        };
        player.vel.x *= (-friction * dt).exp();
        if player.vel.x.abs() < 0.8 {
            player.vel.x = 0.0;
        }
    }

    // --- Gravity, Buoyancy & Viscous Damping ---
    let gravity = if env.in_viscous {
        52.0
    } else if player.in_liquid {
        105.0
    } else {
        290.0
    };
    player.vel.y += gravity * dt;

    if env.in_viscous {
        player.vel.y *= (-6.5 * dt).exp();
        let max_sink = if dive_held { 42.0 } else { 22.0 };
        player.vel.y = player.vel.y.clamp(-45.0, max_sink);
    } else if player.in_liquid {
        let max_sink = if dive_held { 105.0 } else { 55.0 };
        player.vel.y = player.vel.y.clamp(-65.0, max_sink);
    } else {
        player.vel.y = player.vel.y.clamp(-245.0, 230.0);
    }

    // --- Grapple Swing & Reel / Jump / Swim / Jetpack ---
    player.using_jetpack = false;
    if player.grapple.active {
        if jump_pressed {
            // Detach with a juicy momentum jump boost!
            player.grapple.active = false;
            player.vel.y = player.vel.y.min(-95.0) - 35.0;
            player.vel.x *= 1.15;
            player.on_ground = false;
        } else {
            // Smoothly reel in rope (or let out slightly if holding S/Down)
            if dive_held {
                player.grapple.rope_len = (player.grapple.rope_len + 45.0 * dt).min(165.0);
            } else {
                player.grapple.rope_len = (player.grapple.rope_len - 56.0 * dt).max(12.0);
            }

            let to_anchor = player.grapple.anchor - player.center();
            let dist = to_anchor.length();
            if dist > 1.0 {
                let dir = to_anchor / dist;
                // Gentle continuous reel pull toward anchor
                player.vel += dir * 240.0 * dt;

                // Rope tension constraint
                if dist > player.grapple.rope_len {
                    let outward = player.vel.dot(-dir);
                    if outward > 0.0 {
                        player.vel += dir * outward;
                    }
                    let stretch = (dist - player.grapple.rope_len).min(40.0);
                    player.vel += dir * stretch * 16.0 * dt;
                }
            }
            player.vel = player.vel.clamp_length_max(230.0);
            player.jetpack_fuel = (player.jetpack_fuel + dt * 0.6).min(player.max_jetpack_fuel);
        }
    } else if env.in_viscous {
        player.jetpack_fuel = (player.jetpack_fuel + dt * 0.7).min(player.max_jetpack_fuel);
        if jump_held {
            player.vel.y = (player.vel.y - 160.0 * dt).max(-40.0);
        }
    } else if player.in_liquid {
        player.jetpack_fuel = (player.jetpack_fuel + dt * 0.9).min(player.max_jetpack_fuel);
        if jump_held {
            player.vel.y = (player.vel.y - 260.0 * dt).max(-68.0);
        } else if dive_held {
            player.vel.y = (player.vel.y + 240.0 * dt).min(105.0);
        }
    } else if player.on_ground {
        player.jetpack_fuel = (player.jetpack_fuel + dt * 1.4).min(player.max_jetpack_fuel);
        if jump_pressed {
            player.vel.y = -112.0;
            player.on_ground = false;
        }
    } else if jump_held && player.jetpack_fuel > 0.02 && player.vel.y > -95.0 {
        player.vel.y = (player.vel.y - 470.0 * dt).max(-115.0);
        player.jetpack_fuel = (player.jetpack_fuel - dt * 0.65).max(0.0);
        player.using_jetpack = true;

        // Emit crisp cosmetic jetpack exhaust sparks from the backpack nozzle (never spawns MaterialId::Fire!)
        let nozzle_x = player.pos.x + if player.facing_right { -2.2 } else { 2.2 };
        let nozzle_y = player.pos.y - 2.0;
        let spark_count = if grid.rand_bool() { 3 } else { 2 };
        for _ in 0..spark_count {
            let life = rand_range(&mut grid, 0.16, 0.32);
            let cyan_ion = grid.rand_chance(1, 3);
            let end_color = if cyan_ion {
                [110, 215, 255]
            } else {
                [255, 120, 40]
            };
            let size = if grid.rand_chance(1, 3) { 2 } else { 1 };
            particles.spawn(VisualParticle {
                pos: Vec2::new(
                    nozzle_x + rand_range(&mut grid, -0.8, 0.8),
                    nozzle_y + rand_range(&mut grid, -0.5, 0.8),
                ),
                vel: Vec2::new(
                    rand_range(&mut grid, -22.0, 22.0) + player.vel.x * 0.2,
                    rand_range(&mut grid, 48.0, 108.0) + player.vel.y * 0.15,
                ),
                color: [255, 245, 190],
                end_color,
                life,
                max_life: life,
                gravity: 22.0,
                size,
                emissive: true,
            });
        }
    }

    // --- Horizontal Movement with 1..=3px Noita-style Slope Stepping ---
    let dx = player.vel.x * dt;
    let steps_x = dx.abs().ceil() as i32;
    if steps_x > 0 {
        let step_len = dx / steps_x as f32;
        for _ in 0..steps_x {
            let next_pos = Vec2::new(player.pos.x + step_len, player.pos.y);
            if !box_collides(&grid, next_pos) {
                player.pos = next_pos;
            } else {
                // Attempt to step up 1..=3 pixels onto slopes/stairs
                let mut stepped = false;
                for lift in 1..=3 {
                    let up_pos = Vec2::new(player.pos.x + step_len, player.pos.y - lift as f32);
                    if !box_collides(&grid, up_pos) {
                        player.pos = up_pos;
                        stepped = true;
                        break;
                    }
                }
                if !stepped {
                    player.vel.x = 0.0;
                    break;
                }
            }
        }
    }

    // --- Vertical Movement ---
    let pre_fall_vy = player.vel.y;
    let dy = player.vel.y * dt;
    let steps_y = dy.abs().ceil() as i32;
    player.on_ground = false;
    if steps_y > 0 {
        let step_len = dy / steps_y as f32;
        for _ in 0..steps_y {
            let next_pos = Vec2::new(player.pos.x, player.pos.y + step_len);
            if !box_collides(&grid, next_pos) {
                player.pos = next_pos;
            } else {
                if dy > 0.0 {
                    player.on_ground = true;
                }
                player.vel.y = 0.0;
                break;
            }
        }
    } else {
        // Still check if standing on solid ground
        let probe = Vec2::new(player.pos.x, player.pos.y + 1.0);
        player.on_ground = box_collides(&grid, probe);
    }

    // --- Bouncy Trampoline Launch & Landing / Footstep Dust ---
    if player.on_ground {
        let (landed_bouncy, _, landed_mat) = sample_ground_surface(&grid, &player);
        on_bouncy = on_bouncy || landed_bouncy;
        if landed_mat.is_some() {
            ground_mat = landed_mat;
        }
    }
    if on_bouncy {
        player.vel.y = -210.0;
        player.on_ground = false;
        player.grapple.active = false;
        for i in 0..12 {
            let life = rand_range(&mut grid, 0.24, 0.45);
            let bright = (i & 1) == 0;
            let size = if grid.rand_chance(1, 2) { 2 } else { 1 };
            particles.spawn(VisualParticle {
                pos: Vec2::new(
                    player.pos.x + rand_range(&mut grid, -3.0, 3.0),
                    player.pos.y,
                ),
                vel: Vec2::new(
                    rand_range(&mut grid, -65.0, 65.0),
                    rand_range(&mut grid, -88.0, -24.0),
                ),
                color: if bright { [255, 240, 255] } else { [255, 70, 220] },
                end_color: [180, 30, 255],
                life,
                max_life: life,
                gravity: 90.0,
                size,
                emissive: true,
            });
        }
    } else if player.on_ground && !player.in_liquid {
        if let Some(gmat) = ground_mat {
            let base = gmat.props().base_color;
            let end_col = scale_rgb(base, 0.45);
            let emissive = mat_is_emissive(gmat);
            if !was_on_ground && pre_fall_vy > 55.0 {
                // Hard landing dust puff
                let count = ((pre_fall_vy / 30.0) as usize).clamp(4, 8);
                for _ in 0..count {
                    let life = rand_range(&mut grid, 0.22, 0.42);
                    particles.spawn(VisualParticle {
                        pos: Vec2::new(
                            player.pos.x + rand_range(&mut grid, -3.0, 3.0),
                            player.pos.y - 0.5,
                        ),
                        vel: Vec2::new(
                            rand_range(&mut grid, -44.0, 44.0),
                            rand_range(&mut grid, -36.0, -10.0),
                        ),
                        color: base,
                        end_color: end_col,
                        life,
                        max_life: life,
                        gravity: 120.0,
                        size: 1,
                        emissive,
                    });
                }
            } else if player.vel.x.abs() > 35.0 && grid.rand_chance(1, 5) {
                // Subtle running footstep dust
                let life = rand_range(&mut grid, 0.16, 0.30);
                particles.spawn(VisualParticle {
                    pos: Vec2::new(
                        player.pos.x + rand_range(&mut grid, -2.0, 2.0),
                        player.pos.y - 0.5,
                    ),
                    vel: Vec2::new(
                        -player.vel.x * 0.25 + rand_range(&mut grid, -10.0, 10.0),
                        rand_range(&mut grid, -24.0, -8.0),
                    ),
                    color: base,
                    end_color: end_col,
                    life,
                    max_life: life,
                    gravity: 110.0,
                    size: 1,
                    emissive,
                });
            }
        }
    }
}

/// Throwable bouncing bombs (`F` key) with gravity, bouncy restitution, spark trail,
/// and explosive detonation on fuse expiry or hazard contact.
pub fn update_thrown_bombs(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<SandboxState>,
    ui_ptr: Res<UiPointerState>,
    hovered: Res<HoveredPixelInfo>,
    player: Res<Player>,
    rig: Res<CameraRig>,
    mut bombs: ResMut<ThrownBombs>,
    mut grid: ResMut<WorldGrid>,
) {
    let dt = time.delta_secs().min(0.05);

    // Launch a new bomb on `F` key (when not over UI)
    if keys.just_pressed(KeyCode::KeyF) && !ui_ptr.over_ui {
        let origin = if state.camera_mode == CameraMode::Explorer {
            player.center()
        } else {
            let cg = bevy_to_grid(rig.pos);
            Vec2::new(cg.x as f32 + 0.5, cg.y as f32 + 0.5)
        };

        let dir = if let Some(target_px) = hovered.world_pos {
            let target = Vec2::new(target_px.x as f32 + 0.5, target_px.y as f32 + 0.5);
            let d = target - origin;
            if d.length_squared() > 4.0 {
                d.normalize()
            } else if player.facing_right {
                Vec2::new(0.86, -0.5)
            } else {
                Vec2::new(-0.86, -0.5)
            }
        } else if player.facing_right {
            Vec2::new(0.86, -0.5)
        } else {
            Vec2::new(-0.86, -0.5)
        };

        let inherit_vel = if state.camera_mode == CameraMode::Explorer {
            player.vel * 0.35
        } else {
            Vec2::ZERO
        };

        bombs.list.push(ThrownBomb {
            pos: origin + dir * 4.0,
            vel: dir * 185.0 + Vec2::new(0.0, -28.0) + inherit_vel,
            fuse: 2.2,
            radius: 18,
        });
    }

    if bombs.list.is_empty() {
        return;
    }

    let mut remaining = Vec::with_capacity(bombs.list.len());

    for mut bomb in bombs.list.drain(..) {
        bomb.fuse -= dt;
        bomb.vel.y += 285.0 * dt;

        let bx0 = bomb.pos.x.floor() as i32;
        let by0 = bomb.pos.y.floor() as i32;
        if grid.is_liquid_at(bx0, by0) {
            bomb.vel *= (-3.5 * dt).exp();
        }

        // Sub-step movement with pixel-accurate bouncing
        let delta = bomb.vel * dt;
        let steps = (delta.length().ceil() as i32).clamp(1, 24);
        let step = delta / steps as f32;

        for _ in 0..steps {
            // Try X step
            let next_x = bomb.pos.x + step.x;
            let gx = next_x.floor() as i32;
            let gy = bomb.pos.y.floor() as i32;
            if grid.is_solid_at(gx, gy) {
                let is_bouncy = grid.get(gx, gy).is_some_and(|c| c.mat == MaterialId::Bouncy);
                let restitution = if is_bouncy { 1.22 } else { 0.62 };
                bomb.vel.x = (-bomb.vel.x * restitution).clamp(-320.0, 320.0);
                break;
            } else {
                bomb.pos.x = next_x;
            }

            // Try Y step
            let next_y = bomb.pos.y + step.y;
            let gx = bomb.pos.x.floor() as i32;
            let gy = next_y.floor() as i32;
            if grid.is_solid_at(gx, gy) {
                let is_bouncy = grid.get(gx, gy).is_some_and(|c| c.mat == MaterialId::Bouncy);
                let restitution = if is_bouncy { 1.25 } else { 0.58 };
                bomb.vel.y = (-bomb.vel.y * restitution).clamp(-320.0, 320.0);
                if !is_bouncy {
                    bomb.vel.x *= 0.86;
                }
                break;
            } else {
                bomb.pos.y = next_y;
            }
        }

        let bx = bomb.pos.x.floor() as i32;
        let by = bomb.pos.y.floor() as i32;

        // Check immediate hazard detonation (Lava / Fire / Acid / Plasma)
        let mut hit_hazard = false;
        'hazard: for dy in -1..=1 {
            for dx in -1..=1 {
                if let Some(c) = grid.get(bx + dx, by + dy) {
                    if matches!(
                        c.mat,
                        MaterialId::Lava | MaterialId::Fire | MaterialId::Acid | MaterialId::Plasma
                    ) {
                        hit_hazard = true;
                        break 'hazard;
                    }
                }
            }
        }

        if bomb.fuse <= 0.0 || hit_hazard {
            grid.pending_explosions.push((bx, by, bomb.radius, 150));
            grid.wake_pixel(bx, by);
            continue;
        }

        // Emit spark trail while fuse burns
        if grid.rand_chance(2, 3) {
            let sx = bx + (grid.rand_u8() as i32 % 3) - 1;
            let sy = by - 1;
            if let Some(c) = grid.get(sx, sy) {
                if c.is_empty() {
                    grid.set_mat(sx, sy, MaterialId::Spark);
                    if let Some(sp) = grid.get_mut(sx, sy) {
                        sp.life = 7;
                    }
                }
            }
        }

        remaining.push(bomb);
    }

    bombs.list = remaining;
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::sim::grid::Chunk;

    #[test]
    fn jetpack_emits_visual_particles_without_spawning_fire_or_burning_player() {
        let mut world = World::new();

        let mut time = Time::<()>::default();
        time.advance_by(Duration::from_secs_f32(1.0 / 60.0));
        world.insert_resource(time);

        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::Space);
        world.insert_resource(keys);

        let mut state = SandboxState::default();
        state.camera_mode = CameraMode::Explorer;
        world.insert_resource(state);

        world.insert_resource(HoveredPixelInfo::default());
        world.insert_resource(UiPointerState::default());
        world.insert_resource(StatusToast::default());

        let mut player = Player::default();
        player.pos = Vec2::new(32.5, 30.0);
        player.on_ground = false;
        player.jetpack_fuel = 1.0;
        player.burn_timer = 0.0;
        world.insert_resource(player);

        let mut grid = WorldGrid::new(0x1234_5678);
        grid.chunks.insert((0, 0), Chunk::new_empty());
        // Place a wood floor beneath the player to ensure jetpack thrust does not ignite it.
        for x in 20..=44 {
            grid.set_mat(x, 45, MaterialId::Wood);
        }
        world.insert_resource(grid);
        world.insert_resource(VisualParticles::default());

        let mut schedule = Schedule::default();
        schedule.add_systems((update_player, update_visual_particles).chain());

        let mut jetpack_active_any_frame = false;
        for _ in 0..15 {
            world
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs_f32(1.0 / 60.0));
            schedule.run(&mut world);

            let p = world.resource::<Player>();
            if p.using_jetpack {
                jetpack_active_any_frame = true;
            }
            assert_eq!(
                p.burn_timer, 0.0,
                "jetpack must never set player.burn_timer > 0"
            );
        }

        assert!(
            jetpack_active_any_frame,
            "expected jetpack to activate while holding Space in midair"
        );

        let particles = world.resource::<VisualParticles>();
        assert!(
            !particles.list.is_empty(),
            "expected jetpack thrust to emit cosmetic VisualParticles"
        );
        assert!(
            particles.list.iter().all(|p| p.emissive),
            "jetpack exhaust particles should be emissive"
        );

        let grid = world.resource::<WorldGrid>();
        let chunk = grid.chunks.get(&(0, 0)).expect("chunk (0, 0) loaded");
        let fire_cells = chunk
            .cells
            .iter()
            .filter(|c| c.mat == MaterialId::Fire)
            .count();
        assert_eq!(
            fire_cells, 0,
            "jetpack must never spawn MaterialId::Fire in WorldGrid"
        );
    }
}
