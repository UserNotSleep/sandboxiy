//! Rotating mechanical systems (bearings, turbines, waterwheels, electric motors & dynamos)
//! and ready-to-run working contraption blueprints.

use std::f32::consts::TAU;

use bevy::prelude::{Resource, Vec2};

use super::grid::{
    world_to_chunk, WorldGrid, CHUNK_SIZE, CHUNK_SIZE_I32, FLAG_FREE_FALL,
};
use super::material::MaterialId;
use crate::state::BlueprintKind;

/// Maximum number of simultaneously simulated rotating hubs.
const MAX_ROTORS: usize = 48;
/// Fixed simulation timestep (60 Hz).
const DT: f32 = 1.0 / 60.0;

#[derive(Debug, Clone)]
pub struct Rotor {
    /// Center of the Bearing hub in world grid pixel coordinates.
    pub center: Vec2,
    /// Visual & physics blade radius in pixels (default 11.0, scales 9..16 with bearing cluster size).
    pub radius: f32,
    /// Number of mechanical blades (4 or 6).
    pub blades: u8,
    /// Current rotation angle in radians.
    pub angle: f32,
    /// Angular velocity in radians/second (positive = CW, negative = CCW).
    pub angular_vel: f32,
    /// Accumulated generator charge for emitting electrical pulses.
    pub gen_charge: f32,
    /// True if currently driven by an electrified Coil (Electric Motor).
    pub motorized: bool,
    /// True if currently generating electricity into an adjacent Coil (Dynamo/Generator).
    pub generating: bool,
}

#[derive(Resource, Default)]
pub struct RotorSystem {
    pub rotors: Vec<Rotor>,
}

/// Synchronizes active `Rotor` instances with `MaterialId::Bearing` clusters in the loaded grid.
pub fn sync_rotors_from_grid(
    grid: &WorldGrid,
    system: &mut RotorSystem,
    center_x: i32,
    center_y: i32,
) {
    // 1. Remove any rotor whose hub no longer has any Bearing pixel within ±2px (when loaded).
    system.rotors.retain(|rotor| {
        let cx = rotor.center.x.round() as i32;
        let cy = rotor.center.y.round() as i32;
        if !grid.is_loaded(cx, cy) {
            return true;
        }
        for dy in -2..=2 {
            for dx in -2..=2 {
                if let Some(cell) = grid.get(cx + dx, cy + dy) {
                    if cell.mat == MaterialId::Bearing {
                        return true;
                    }
                }
            }
        }
        false
    });

    if system.rotors.len() >= MAX_ROTORS {
        return;
    }

    // 2. Scan loaded chunks within ±4, ±3 of (center_x, center_y) for new Bearing clusters.
    let ((base_cx, base_cy), _, _) = world_to_chunk(center_x, center_y);
    const MIN_SPACING_SQ: f32 = 12.0 * 12.0;

    for ch_y in (base_cy - 3)..=(base_cy + 3) {
        for ch_x in (base_cx - 4)..=(base_cx + 4) {
            let Some(chunk) = grid.chunks.get(&(ch_x, ch_y)) else {
                continue;
            };
            let world_x0 = ch_x * CHUNK_SIZE_I32;
            let world_y0 = ch_y * CHUNK_SIZE_I32;

            for ly in 0..CHUNK_SIZE {
                let row = ly * CHUNK_SIZE;
                for lx in 0..CHUNK_SIZE {
                    if chunk.cells[row + lx].mat != MaterialId::Bearing {
                        continue;
                    }

                    let wx = world_x0 + lx as i32;
                    let wy = world_y0 + ly as i32;
                    let pos = Vec2::new(wx as f32, wy as f32);

                    if system
                        .rotors
                        .iter()
                        .any(|r| r.center.distance_squared(pos) <= MIN_SPACING_SQ)
                    {
                        continue;
                    }

                    // Average nearby Bearing pixels within ±4px to locate the cluster centroid.
                    let mut sum_x = 0.0_f32;
                    let mut sum_y = 0.0_f32;
                    let mut count = 0u32;
                    for oy in -4..=4 {
                        for ox in -4..=4 {
                            if let Some(c) = grid.get(wx + ox, wy + oy) {
                                if c.mat == MaterialId::Bearing {
                                    sum_x += (wx + ox) as f32;
                                    sum_y += (wy + oy) as f32;
                                    count += 1;
                                }
                            }
                        }
                    }

                    if count == 0 {
                        continue;
                    }

                    let center = Vec2::new(sum_x / count as f32, sum_y / count as f32);
                    if system
                        .rotors
                        .iter()
                        .any(|r| r.center.distance_squared(center) <= MIN_SPACING_SQ)
                    {
                        continue;
                    }

                    let radius = (9.0 + count.min(12) as f32 * 0.45).clamp(10.0, 15.0);
                    let blades = if count >= 6 { 6 } else { 4 };

                    system.rotors.push(Rotor {
                        center,
                        radius,
                        blades,
                        angle: 0.0,
                        angular_vel: 0.0,
                        gen_charge: 0.0,
                        motorized: false,
                        generating: false,
                    });

                    if system.rotors.len() >= MAX_ROTORS {
                        return;
                    }
                }
            }
        }
    }
}

/// Steps rotor physics: fluid/steam impulse torque, electromagnetic motor/dynamo coupling,
/// blade-to-fluid pumping, and bearing integration with low-friction coasting.
pub fn step_rotors(grid: &mut WorldGrid, system: &mut RotorSystem) {
    let mut coil_positions: Vec<(i32, i32)> = Vec::with_capacity(32);

    for rotor in &mut system.rotors {
        let prev_generating = rotor.generating;
        rotor.motorized = false;
        rotor.generating = false;

        let cx = rotor.center.x.round() as i32;
        let cy = rotor.center.y.round() as i32;
        if !grid.is_loaded(cx, cy) {
            continue;
        }

        let r_max = rotor.radius.round() as i32;
        let r_max_sq = r_max * r_max;
        let arm_scale = (rotor.radius * 0.5).max(1.0);

        // --- A. Fluid / Steam / Gas Impulse Torque ---
        let mut torque = 0.0_f32;
        for dy in -r_max..=r_max {
            for dx in -r_max..=r_max {
                let dist_sq = dx * dx + dy * dy;
                if dist_sq < 16 || dist_sq > r_max_sq {
                    continue;
                }
                let px = cx + dx;
                let py = cy + dy;
                let Some(cell) = grid.get(px, py) else {
                    continue;
                };

                let fy = match cell.mat {
                    // Rising gases & hot plumes push upward (negative y in screen coords).
                    MaterialId::Steam => {
                        if cell.temp > 100 {
                            -1.75
                        } else {
                            -1.0
                        }
                    }
                    MaterialId::Fire => -1.6,
                    MaterialId::Plasma => -2.0,
                    MaterialId::Hydrogen => -1.1,
                    MaterialId::Oxygen => -0.9,
                    // Falling liquids & powders push downward (positive y), scaled by density.
                    MaterialId::Water
                    | MaterialId::Lava
                    | MaterialId::Oil
                    | MaterialId::Mercury
                    | MaterialId::Sand
                    | MaterialId::MoltenMetal => {
                        (cell.mat.props().density as f32 / 100.0).clamp(0.6, 2.5)
                    }
                    _ => continue,
                };

                let rx = (px as f32 - rotor.center.x) / arm_scale;
                // Screen coords (x right, y down): tau = rx * fy - ry * fx.
                torque += rx * fy;
            }
        }
        rotor.angular_vel += torque * 0.045;

        // --- B. Electromagnetic Coupling with Adjacent Coil ---
        coil_positions.clear();
        let coil_r = r_max + 2;
        let coil_r_sq = coil_r * coil_r;
        let mut any_electrified = false;
        // If this rotor was just generating (setting coil.life = 14), avoid self-motorizing
        // on its own generated pulse unless externally driven at higher charge.
        let motor_threshold: u16 = if prev_generating { 14 } else { 10 };

        for dy in -coil_r..=coil_r {
            for dx in -coil_r..=coil_r {
                let dist_sq = dx * dx + dy * dy;
                if dist_sq < 1 || dist_sq > coil_r_sq {
                    continue;
                }
                let px = cx + dx;
                let py = cy + dy;
                if let Some(cell) = grid.get(px, py) {
                    if cell.mat == MaterialId::Coil {
                        coil_positions.push((px, py));
                        if cell.life > motor_threshold {
                            any_electrified = true;
                        }
                    }
                }
            }
        }

        if any_electrified {
            // Electric Motor mode
            rotor.angular_vel = (rotor.angular_vel + 28.0 * DT).min(18.0);
            rotor.motorized = true;
        } else if rotor.angular_vel.abs() > 1.2 && !coil_positions.is_empty() {
            // Dynamo / Generator mode
            rotor.generating = true;
            rotor.gen_charge += rotor.angular_vel.abs() * DT * 1.6;

            if rotor.gen_charge >= 1.0 {
                rotor.gen_charge -= 1.0;
                let mut sparked = false;

                for &(px, py) in &coil_positions {
                    if let Some(c) = grid.get_mut(px, py) {
                        c.life = 14;
                    }
                    grid.wake_pixel(px, py);

                    // Spawn an occasional Spark into adjacent Air near the coil.
                    if !sparked && grid.rand_chance(1, 3) {
                        const DIRS: [(i32, i32); 4] = [(0, -1), (1, 0), (-1, 0), (0, 1)];
                        for &(ox, oy) in &DIRS {
                            let sx = px + ox;
                            let sy = py + oy;
                            if grid.get(sx, sy).is_some_and(|c| c.is_empty()) {
                                grid.set_mat(sx, sy, MaterialId::Spark);
                                sparked = true;
                                break;
                            }
                        }
                    }
                }
            }
        }

        // --- C. Spinning Blades Push Fluids & Powders (Fan / Pump / Mixer) ---
        if rotor.angular_vel.abs() > 2.0 && (grid.tick & 1) == 0 {
            let sign = rotor.angular_vel.signum();
            let blade_r = rotor.radius * 0.75;
            let blade_count = rotor.blades.max(1);

            for k in 0..blade_count {
                let a = rotor.angle + (k as f32) * TAU / (blade_count as f32);
                let bx = (rotor.center.x + a.cos() * blade_r).round() as i32;
                let by = (rotor.center.y + a.sin() * blade_r).round() as i32;

                let Some(cell) = grid.get(bx, by) else {
                    continue;
                };
                if !(cell.mat.is_liquid() || cell.mat.is_gas() || cell.mat.is_powder()) {
                    continue;
                }

                let tx = (-a.sin() * sign).round() as i32;
                let ty = (a.cos() * sign).round() as i32;
                if tx == 0 && ty == 0 {
                    continue;
                }

                let nx = bx + tx;
                let ny = by + ty;
                let can_push = grid.get(nx, ny).is_some_and(|dst| {
                    dst.is_empty()
                        || dst.mat.is_gas()
                        || (dst.mat.is_liquid() && cell.mat.is_powder())
                });

                if can_push {
                    grid.swap(bx, by, nx, ny);
                    if let Some(moved) = grid.get_mut(nx, ny) {
                        moved.flags |= FLAG_FREE_FALL;
                        moved.vx = (tx as i8).saturating_mul(2);
                        moved.vy = (ty as i8).saturating_mul(2);
                    }
                }
            }
        }

        // --- D. Integrate & Bearing Friction ---
        rotor.angular_vel = rotor.angular_vel.clamp(-24.0, 24.0);
        rotor.angle = (rotor.angle + rotor.angular_vel * DT).rem_euclid(TAU);
        rotor.angular_vel *= 0.992;
        if rotor.angular_vel.abs() < 0.02 {
            rotor.angular_vel = 0.0;
        }
    }
}

#[inline]
fn fill_rect(grid: &mut WorldGrid, x0: i32, y0: i32, x1: i32, y1: i32, mat: MaterialId) {
    for y in y0..=y1 {
        for x in x0..=x1 {
            grid.set_mat(x, y, mat);
        }
    }
}

/// Stamps a ready-to-run working engineering contraption centered at `(cx, cy)`.
pub fn stamp_blueprint(grid: &mut WorldGrid, cx: i32, cy: i32, kind: BlueprintKind) {
    match kind {
        BlueprintKind::None => {}
        BlueprintKind::SteamTurbine => stamp_steam_turbine(grid, cx, cy),
        BlueprintKind::BlastFurnace => stamp_blast_furnace(grid, cx, cy),
        BlueprintKind::ElectricMotor => stamp_electric_motor(grid, cx, cy),
        BlueprintKind::BioLab => stamp_bio_lab(grid, cx, cy),
        BlueprintKind::NuclearReactor => stamp_nuclear_reactor(grid, cx, cy),
    }
}

/// 1. Working Steam Engine + Turbine + Dynamo + Glowing Heater.
fn stamp_steam_turbine(grid: &mut WorldGrid, cx: i32, cy: i32) {
    // Clear working volume to Air.
    fill_rect(grid, cx - 18, cy - 18, cx + 22, cy + 16, MaterialId::Air);

    // Bottom Ceramic insulated firebox U-chamber.
    fill_rect(grid, cx - 14, cy + 14, cx + 2, cy + 15, MaterialId::Ceramic);
    fill_rect(grid, cx - 14, cy + 8, cx - 13, cy + 15, MaterialId::Ceramic);
    fill_rect(grid, cx + 1, cy + 8, cx + 2, cy + 15, MaterialId::Ceramic);

    // Lava heat source inside firebox.
    fill_rect(grid, cx - 12, cy + 10, cx, cy + 13, MaterialId::Lava);

    // Copper boiler plate conducting heat from Lava into Water.
    fill_rect(grid, cx - 12, cy + 8, cx, cy + 9, MaterialId::Copper);

    // Boiler tank walls: Ceramic + Glass observation window on the left.
    fill_rect(grid, cx - 14, cy - 2, cx - 13, cy + 7, MaterialId::Ceramic);
    fill_rect(grid, cx - 14, cy + 1, cx - 13, cy + 5, MaterialId::Glass);
    fill_rect(grid, cx + 1, cy - 5, cx + 2, cy + 7, MaterialId::Ceramic);

    // Boiler ceiling with narrow Steam Nozzle / Chimney on the right (x = cx - 3..=cx).
    fill_rect(grid, cx - 14, cy - 2, cx - 4, cy - 1, MaterialId::Ceramic);
    fill_rect(grid, cx - 5, cy - 5, cx - 4, cy - 2, MaterialId::Ceramic);

    // Boiler water + Cloner pixel (pre-tuned to Water) so boiler never runs dry.
    fill_rect(grid, cx - 12, cy + 2, cx, cy + 7, MaterialId::Water);
    grid.set_mat(cx - 11, cy + 5, MaterialId::Cloner);
    if let Some(cloner) = grid.get_mut(cx - 11, cy + 5) {
        cloner.life = MaterialId::Water as u16;
    }

    // 2×2 Bearing hub offset right of the steam nozzle so rising Steam hits its left blades!
    fill_rect(grid, cx + 3, cy - 11, cx + 4, cy - 10, MaterialId::Bearing);

    // Adjacent Dynamo Coil.
    fill_rect(grid, cx + 8, cy - 12, cx + 9, cy - 10, MaterialId::Coil);

    // Copper wire wrapped in Rubber insulation leading to the Heater load.
    fill_rect(grid, cx + 10, cy - 12, cx + 15, cy - 12, MaterialId::Rubber);
    fill_rect(grid, cx + 10, cy - 11, cx + 15, cy - 11, MaterialId::Copper);
    fill_rect(grid, cx + 10, cy - 10, cx + 15, cy - 10, MaterialId::Rubber);

    // Glowing electric Heater (ТЭН) load.
    fill_rect(grid, cx + 16, cy - 12, cx + 18, cy - 10, MaterialId::Heater);
}

/// 2. Working Smelting Crucible / Blast Furnace.
fn stamp_blast_furnace(grid: &mut WorldGrid, cx: i32, cy: i32) {
    fill_rect(grid, cx - 14, cy - 16, cx + 14, cy + 14, MaterialId::Air);

    // Thick Ceramic refractory walls & floor trapping heat.
    fill_rect(grid, cx - 12, cy + 11, cx + 12, cy + 13, MaterialId::Ceramic);
    fill_rect(grid, cx - 12, cy - 13, cx - 10, cy + 13, MaterialId::Ceramic);
    fill_rect(grid, cx + 10, cy - 13, cx + 12, cy + 13, MaterialId::Ceramic);
    // Top cap with central exhaust flue.
    fill_rect(grid, cx - 12, cy - 14, cx - 3, cy - 12, MaterialId::Ceramic);
    fill_rect(grid, cx + 3, cy - 14, cx + 12, cy - 12, MaterialId::Ceramic);

    // Bottom firebox: Lava + Coal fuel bed.
    fill_rect(grid, cx - 9, cy + 7, cx + 9, cy + 10, MaterialId::Lava);
    fill_rect(grid, cx - 8, cy + 5, cx + 8, cy + 6, MaterialId::Coal);

    // Copper crucible floor conducting heat into the smelting chamber.
    fill_rect(grid, cx - 9, cy + 3, cx + 9, cy + 4, MaterialId::Copper);

    // Smelting charge: Metal (melts to MoltenMetal) & Sand (melts to Glass).
    fill_rect(grid, cx - 8, cy - 3, cx - 1, cy + 2, MaterialId::Metal);
    fill_rect(grid, cx + 1, cy - 3, cx + 8, cy + 2, MaterialId::Sand);
}

/// 3. Working Electric Motor + Water Pump Fan.
fn stamp_electric_motor(grid: &mut WorldGrid, cx: i32, cy: i32) {
    fill_rect(grid, cx - 16, cy - 14, cx + 16, cy + 14, MaterialId::Air);

    // Battery power source on the left.
    fill_rect(grid, cx - 14, cy - 4, cx - 11, cy - 1, MaterialId::Battery);

    // Insulated Copper power bus (Rubber jacket top & bottom) + Silicon thermal switch branch.
    fill_rect(grid, cx - 10, cy - 5, cx - 5, cy - 5, MaterialId::Silicon);
    fill_rect(grid, cx - 10, cy - 4, cx - 4, cy - 4, MaterialId::Rubber);
    fill_rect(grid, cx - 10, cy - 3, cx - 4, cy - 2, MaterialId::Copper);
    fill_rect(grid, cx - 10, cy - 1, cx - 4, cy - 1, MaterialId::Rubber);

    // Motor stator Coil.
    fill_rect(grid, cx - 3, cy - 4, cx - 2, cy - 1, MaterialId::Coil);

    // 2×2 Bearing rotor hub right next to the Coil.
    fill_rect(grid, cx + 2, cy - 3, cx + 3, cy - 2, MaterialId::Bearing);

    // Glass water trough positioned so the spinning blades splash & pump water!
    fill_rect(grid, cx - 9, cy + 11, cx + 13, cy + 12, MaterialId::Glass);
    fill_rect(grid, cx - 9, cy + 4, cx - 8, cy + 12, MaterialId::Glass);
    fill_rect(grid, cx + 12, cy + 4, cx + 13, cy + 12, MaterialId::Glass);
    fill_rect(grid, cx - 7, cy + 6, cx + 11, cy + 10, MaterialId::Water);
}

/// 4. Sealed Glass Bio-Ecosystem with Glowstone UV lamp.
fn stamp_bio_lab(grid: &mut WorldGrid, cx: i32, cy: i32) {
    fill_rect(grid, cx - 15, cy - 14, cx + 15, cy + 14, MaterialId::Air);

    // Sealed Glass aquarium enclosure (2px thick).
    fill_rect(grid, cx - 13, cy - 11, cx + 13, cy - 10, MaterialId::Glass);
    fill_rect(grid, cx - 13, cy + 11, cx + 13, cy + 12, MaterialId::Glass);
    fill_rect(grid, cx - 13, cy - 11, cx - 12, cy + 12, MaterialId::Glass);
    fill_rect(grid, cx + 12, cy - 11, cx + 13, cy + 12, MaterialId::Glass);

    // Glowstone lamp embedded in the top lid.
    fill_rect(grid, cx - 5, cy - 11, cx + 5, cy - 10, MaterialId::Glowstone);

    // Dirt substrate bed at the bottom.
    fill_rect(grid, cx - 11, cy + 8, cx + 11, cy + 10, MaterialId::Dirt);

    // Water column filling lower 2/3 of the aquarium.
    fill_rect(grid, cx - 11, cy - 2, cx + 11, cy + 7, MaterialId::Water);

    // Aquatic Plants rooted in the Dirt bed.
    for &px in &[cx - 8, cx - 3, cx + 4, cx + 8] {
        fill_rect(grid, px, cy + 3, px, cy + 7, MaterialId::Plant);
    }

    // Floating Algae mats near the illuminated surface.
    fill_rect(grid, cx - 9, cy - 1, cx - 5, cy, MaterialId::Algae);
    fill_rect(grid, cx - 1, cy - 1, cx + 3, cy, MaterialId::Algae);
    fill_rect(grid, cx + 6, cy - 1, cx + 9, cy, MaterialId::Algae);

    // Microbial colonies: Bacteria, Yeast & Honey nutrient patch.
    fill_rect(grid, cx - 6, cy + 5, cx - 4, cy + 6, MaterialId::Bacteria);
    fill_rect(grid, cx + 1, cy + 5, cx + 3, cy + 6, MaterialId::Yeast);
    fill_rect(grid, cx + 4, cy + 5, cx + 6, cy + 6, MaterialId::Honey);
}

/// 5. Working Pressurized Nuclear Reactor + Steam Turbine + Dynamo + Heater Load.
fn stamp_nuclear_reactor(grid: &mut WorldGrid, cx: i32, cy: i32) {
    // Clear working volume to Air.
    fill_rect(grid, cx - 20, cy - 20, cx + 24, cy + 18, MaterialId::Air);

    // 2px outer Concrete biological shield (with narrow top-right steam chimney opening).
    fill_rect(grid, cx - 18, cy + 15, cx + 4, cy + 16, MaterialId::Concrete);
    fill_rect(grid, cx - 18, cy - 4, cx - 17, cy + 16, MaterialId::Concrete);
    fill_rect(grid, cx + 3, cy - 7, cx + 4, cy + 16, MaterialId::Concrete);
    fill_rect(grid, cx - 18, cy - 4, cx - 6, cy - 3, MaterialId::Concrete);
    fill_rect(grid, cx - 7, cy - 7, cx - 6, cy - 4, MaterialId::Concrete);

    // 2px inner Lead radiation lining with narrow top-right steam chimney at x = cx - 3..=cx.
    fill_rect(grid, cx - 16, cy + 13, cx + 2, cy + 14, MaterialId::Lead);
    fill_rect(grid, cx - 16, cy - 2, cx - 15, cy + 14, MaterialId::Lead);
    fill_rect(grid, cx + 1, cy - 7, cx + 2, cy + 14, MaterialId::Lead);
    fill_rect(grid, cx - 16, cy - 2, cx - 4, cy - 1, MaterialId::Lead);
    fill_rect(grid, cx - 5, cy - 7, cx - 4, cy - 2, MaterialId::Lead);

    // Core coolant pool: HeavyWater moderator/coolant in lower core + boiling Water above,
    // leaving 2px steam headspace (y = cy..=cy + 1) routing directly into the chimney.
    fill_rect(grid, cx - 14, cy + 6, cx, cy + 12, MaterialId::HeavyWater);
    fill_rect(grid, cx - 14, cy + 2, cx, cy + 5, MaterialId::Water);

    // Water Cloner pixel so the reactor coolant loop never boils dry.
    grid.set_mat(cx - 13, cy + 4, MaterialId::Cloner);
    if let Some(cloner) = grid.get_mut(cx - 13, cy + 4) {
        cloner.life = MaterialId::Water as u16;
    }

    // Interleaved Uranium fuel rods + Graphite moderator columns + central ControlRod damper.
    fill_rect(grid, cx - 11, cy + 5, cx - 11, cy + 12, MaterialId::Uranium);
    fill_rect(grid, cx - 9, cy + 4, cx - 9, cy + 12, MaterialId::Graphite);
    fill_rect(grid, cx - 7, cy + 5, cx - 7, cy + 12, MaterialId::Uranium);
    fill_rect(grid, cx - 5, cy + 3, cx - 5, cy + 11, MaterialId::ControlRod);
    fill_rect(grid, cx - 3, cy + 5, cx - 3, cy + 12, MaterialId::Uranium);
    fill_rect(grid, cx - 1, cy + 4, cx - 1, cy + 12, MaterialId::Graphite);

    // 2×2 Bearing turbine hub offset right above the steam nozzle so rising Steam spins its left blades!
    fill_rect(grid, cx + 3, cy - 13, cx + 4, cy - 12, MaterialId::Bearing);

    // Adjacent Dynamo Coil generator.
    fill_rect(grid, cx + 8, cy - 14, cx + 9, cy - 12, MaterialId::Coil);

    // Rubber-insulated Copper power bus leading to the Heater load.
    fill_rect(grid, cx + 10, cy - 14, cx + 16, cy - 14, MaterialId::Rubber);
    fill_rect(grid, cx + 10, cy - 13, cx + 16, cy - 13, MaterialId::Copper);
    fill_rect(grid, cx + 10, cy - 12, cx + 16, cy - 12, MaterialId::Rubber);

    // Electric Heater (ТЭН) load.
    fill_rect(grid, cx + 17, cy - 14, cx + 19, cy - 12, MaterialId::Heater);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::grid::{Cell, Chunk};

    #[test]
    fn steam_jet_spins_bearing_and_generates_coil_electricity() {
        let mut grid = WorldGrid::new(42);
        let mut system = RotorSystem::default();

        // 2×2 Bearing hub at (0, 0)..=(1, 1)
        for y in 0..=1 {
            for x in 0..=1 {
                grid.set_or_create(x, y, Cell::new(MaterialId::Bearing, 0));
            }
        }
        // Adjacent Coil on the right side
        grid.set_or_create(5, 0, Cell::new(MaterialId::Coil, 0));
        grid.set_or_create(5, 1, Cell::new(MaterialId::Coil, 0));

        // Hot rising Steam jet on the left side of the rotor (rx < 0)
        for y in -2..=2 {
            for x in -6..=-4 {
                let mut steam = Cell::new(MaterialId::Steam, 10);
                steam.temp = 150;
                grid.set_or_create(x, y, steam);
            }
        }

        for _ in 0..40 {
            sync_rotors_from_grid(&grid, &mut system, 0, 0);
            step_rotors(&mut grid, &mut system);
            grid.tick += 1;
        }

        assert!(
            !system.rotors.is_empty(),
            "Expected Bearing cluster to register a Rotor"
        );
        assert!(
            system.rotors[0].angular_vel.abs() > 1.5,
            "Expected steam jet to spin rotor above 1.5 rad/s, got {}",
            system.rotors[0].angular_vel
        );
        let coil = grid.get(5, 0).expect("Coil cell should exist");
        assert!(
            coil.life > 0,
            "Expected dynamo rotor to energize adjacent Coil (life > 0), got {}",
            coil.life
        );
    }

    #[test]
    fn electrified_coil_drives_bearing_as_motor() {
        let mut grid = WorldGrid::new(7);
        let mut system = RotorSystem::default();

        // 2×2 Bearing hub
        for y in 0..=1 {
            for x in 0..=1 {
                grid.set_or_create(x, y, Cell::new(MaterialId::Bearing, 0));
            }
        }

        // Electrified Coil next to Bearing
        let mut coil = Cell::new(MaterialId::Coil, 0);
        coil.life = 16;
        grid.set_or_create(5, 0, coil);

        sync_rotors_from_grid(&grid, &mut system, 0, 0);
        for _ in 0..15 {
            step_rotors(&mut grid, &mut system);
            grid.tick += 1;
        }

        assert!(!system.rotors.is_empty());
        assert!(
            system.rotors[0].motorized,
            "Expected electrified Coil to drive Bearing in motorized mode"
        );
        assert!(
            system.rotors[0].angular_vel > 2.0,
            "Expected motor angular_vel > 2.0, got {}",
            system.rotors[0].angular_vel
        );
    }

    #[test]
    fn stamp_blueprint_builds_valid_steam_turbine() {
        let mut grid = WorldGrid::new(123);
        for cy in -1..=1 {
            for cx in -1..=1 {
                grid.chunks.insert((cx, cy), Chunk::new_empty());
            }
        }

        stamp_blueprint(&mut grid, 0, 0, BlueprintKind::SteamTurbine);

        let mut has_bearing = false;
        let mut has_coil = false;
        let mut has_copper = false;
        let mut has_ceramic = false;
        let mut has_water = false;
        let mut has_lava = false;

        for y in -25..=25 {
            for x in -25..=25 {
                if let Some(cell) = grid.get(x, y) {
                    match cell.mat {
                        MaterialId::Bearing => has_bearing = true,
                        MaterialId::Coil => has_coil = true,
                        MaterialId::Copper => has_copper = true,
                        MaterialId::Ceramic => has_ceramic = true,
                        MaterialId::Water => has_water = true,
                        MaterialId::Lava => has_lava = true,
                        _ => {}
                    }
                }
            }
        }

        assert!(has_bearing, "SteamTurbine blueprint missing Bearing");
        assert!(has_coil, "SteamTurbine blueprint missing Coil");
        assert!(has_copper, "SteamTurbine blueprint missing Copper");
        assert!(has_ceramic, "SteamTurbine blueprint missing Ceramic");
        assert!(has_water, "SteamTurbine blueprint missing Water");
        assert!(has_lava, "SteamTurbine blueprint missing Lava");
    }

    #[test]
    fn stamp_blueprint_builds_valid_nuclear_reactor() {
        let mut grid = WorldGrid::new(321);
        for cy in -1..=1 {
            for cx in -1..=1 {
                grid.chunks.insert((cx, cy), Chunk::new_empty());
            }
        }

        stamp_blueprint(&mut grid, 0, 0, BlueprintKind::NuclearReactor);

        let mut has_concrete = false;
        let mut has_lead = false;
        let mut has_uranium = false;
        let mut has_graphite = false;
        let mut has_control_rod = false;
        let mut has_heavy_water = false;
        let mut has_water = false;
        let mut has_water_cloner = false;
        let mut has_bearing = false;
        let mut has_coil = false;
        let mut has_copper = false;
        let mut has_rubber = false;
        let mut has_heater = false;

        for y in -25..=25 {
            for x in -25..=25 {
                if let Some(cell) = grid.get(x, y) {
                    match cell.mat {
                        MaterialId::Concrete => has_concrete = true,
                        MaterialId::Lead => has_lead = true,
                        MaterialId::Uranium => has_uranium = true,
                        MaterialId::Graphite => has_graphite = true,
                        MaterialId::ControlRod => has_control_rod = true,
                        MaterialId::HeavyWater => has_heavy_water = true,
                        MaterialId::Water => has_water = true,
                        MaterialId::Cloner if cell.life == MaterialId::Water as u16 => {
                            has_water_cloner = true;
                        }
                        MaterialId::Bearing => has_bearing = true,
                        MaterialId::Coil => has_coil = true,
                        MaterialId::Copper => has_copper = true,
                        MaterialId::Rubber => has_rubber = true,
                        MaterialId::Heater => has_heater = true,
                        _ => {}
                    }
                }
            }
        }

        assert!(has_concrete, "NuclearReactor blueprint missing Concrete shield");
        assert!(has_lead, "NuclearReactor blueprint missing Lead lining");
        assert!(has_uranium, "NuclearReactor blueprint missing Uranium fuel rods");
        assert!(has_graphite, "NuclearReactor blueprint missing Graphite moderators");
        assert!(has_control_rod, "NuclearReactor blueprint missing ControlRod damper");
        assert!(has_heavy_water, "NuclearReactor blueprint missing HeavyWater coolant");
        assert!(has_water, "NuclearReactor blueprint missing Water coolant");
        assert!(has_water_cloner, "NuclearReactor blueprint missing Water Cloner");
        assert!(has_bearing, "NuclearReactor blueprint missing Bearing turbine");
        assert!(has_coil, "NuclearReactor blueprint missing Coil generator");
        assert!(has_copper, "NuclearReactor blueprint missing Copper bus");
        assert!(has_rubber, "NuclearReactor blueprint missing Rubber insulation");
        assert!(has_heater, "NuclearReactor blueprint missing Heater load");
    }
}
