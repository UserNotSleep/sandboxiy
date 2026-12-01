//! Chemical, thermal, electrical, and explosive reactions between cellular materials.

use super::grid::{Cell, WorldGrid, FLAG_ACTIVE, FLAG_BURNING, FLAG_FREE_FALL, FLAG_WET};
use super::material::{MaterialId, Phase};

/// Maximum explosions processed in a single simulation tick so massive chain reactions
/// stay smooth and spread dramatically over multiple frames.
const MAX_EXPLOSIONS_PER_TICK: usize = 24;

/// Safety cap on queued secondary explosions to prevent unbounded memory growth.
const MAX_QUEUED_EXPLOSIONS: usize = 512;

const DIRS4: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];
const DIRS8: [(i32, i32); 8] = [
    (0, -1),
    (0, 1),
    (-1, 0),
    (1, 0),
    (-1, -1),
    (1, -1),
    (-1, 1),
    (1, 1),
];

/// Set a cell at `(x, y)` to `mat` with an explicit temperature `temp` (in °C).
#[inline]
fn set_mat_with_temp(grid: &mut WorldGrid, x: i32, y: i32, mat: MaterialId, temp: i16) {
    let var = grid.rand_u8();
    let mut cell = Cell::new(mat, var);
    cell.temp = temp;
    cell.updated_tick = grid.tick_stamp();
    grid.set(x, y, cell);
}

/// Returns `true` if any 8-neighbor of `(x, y)` is an oxidizer (`Oxygen` or `Fire`).
#[inline]
fn has_oxidizer_neighbor(grid: &WorldGrid, x: i32, y: i32) -> bool {
    DIRS8.iter().any(|&(dx, dy)| {
        grid.get(x + dx, y + dy)
            .is_some_and(|n| matches!(n.mat, MaterialId::Oxygen | MaterialId::Fire))
    })
}

/// Spawn a fast ballistic `Neutron` at `(x, y)` with non-zero velocity in `-2..=2` and `life` in `45..=80`.
#[inline]
fn spawn_neutron(grid: &mut WorldGrid, x: i32, y: i32) {
    let var = grid.rand_u8();
    let mut n = Cell::new(MaterialId::Neutron, var);
    n.life = 45 + (grid.rand_u8() as u16 % 36);
    let mut vx = (grid.rand_u8() % 5) as i8 - 2;
    let mut vy = (grid.rand_u8() % 5) as i8 - 2;
    if vx == 0 && vy == 0 {
        vx = if grid.rand_bool() { 2 } else { -2 };
        vy = if grid.rand_bool() { 1 } else { -1 };
    }
    n.vx = vx;
    n.vy = vy;
    n.updated_tick = grid.tick_stamp();
    grid.set(x, y, n);
}

/// Returns `true` if `cell` currently acts as a solid electrical conductor.
///
/// `Silicon` is a real NTC semiconductor thermal switch: it conducts ONLY when `cell.temp >= 60°C`!
/// `Rubber` and `Ceramic` are insulators (`false`).
#[inline]
pub fn is_solid_conductor(cell: Cell) -> bool {
    match cell.mat {
        MaterialId::Metal
        | MaterialId::Gold
        | MaterialId::Steel
        | MaterialId::Copper
        | MaterialId::Battery
        | MaterialId::Heater
        | MaterialId::Coil
        | MaterialId::Bearing
        | MaterialId::Uranium
        | MaterialId::Plutonium
        | MaterialId::Lead
        | MaterialId::Graphite
        | MaterialId::ControlRod
        | MaterialId::LiquidLead => true,
        MaterialId::Silicon => cell.temp >= 60,
        _ => false,
    }
}

/// Queue an explosion safely within the global cap.
#[inline]
pub fn queue_explosion(grid: &mut WorldGrid, x: i32, y: i32, radius: i32, power: u8) {
    if grid.pending_explosions.len() < MAX_QUEUED_EXPLOSIONS {
        grid.pending_explosions.push((x, y, radius, power));
    }
}

/// Process queued explosions (capped per tick for frame-rate stability).
pub fn process_explosions(grid: &mut WorldGrid) {
    if grid.pending_explosions.is_empty() {
        return;
    }

    let count = grid.pending_explosions.len().min(MAX_EXPLOSIONS_PER_TICK);
    let batch: Vec<(i32, i32, i32, u8)> = grid.pending_explosions.drain(..count).collect();
    let tick_bit = grid.tick_stamp();

    for (cx, cy, radius, power) in batch {
        if radius <= 0 {
            continue;
        }

        // Accumulate camera shake impulse for the renderer.
        grid.explosion_shake =
            (grid.explosion_shake + (radius as f32 * 0.25).min(8.0)).min(14.0);

        let outer_r = radius + 4;
        let radius_f = radius as f32;
        let outer_f = outer_r as f32;

        for dy in -outer_r..=outer_r {
            let y = cy + dy;
            for dx in -outer_r..=outer_r {
                let x = cx + dx;

                let dist_sq = (dx * dx + dy * dy) as f32;
                if dist_sq > outer_f * outer_f {
                    continue;
                }

                let Some(cell) = grid.get(x, y) else {
                    continue;
                };
                let mat = cell.mat;
                let dist = dist_sq.sqrt();

                // Organic crater jitter so blasts don't look like robotic circles.
                let jitter = 0.82 + (grid.rand_u8() as f32 / 255.0) * 0.36;
                let effective_r = radius_f * jitter;

                if dist <= effective_r {
                    let props = mat.props();
                    // Bedrock (hardness 255) & Void (hardness 255) are completely immune.
                    if props.hardness == 255 {
                        continue;
                    }

                    // Distance falloff: center hits at full power, outer rim at ~35% power.
                    let falloff = (1.0 - (dist / (effective_r + 1.0)) * 0.65).max(0.2);
                    let local_power = ((power as f32) * falloff) as u8;

                    // Chain reactions with explosives!
                    match mat {
                        MaterialId::C4 => {
                            grid.set_mat(x, y, MaterialId::Fire);
                            queue_explosion(grid, x, y, 26, 205);
                            continue;
                        }
                        MaterialId::Tnt => {
                            grid.set_mat(x, y, MaterialId::Fire);
                            queue_explosion(grid, x, y, 18, 145);
                            continue;
                        }
                        MaterialId::Nitro => {
                            grid.set_mat(x, y, MaterialId::Fire);
                            if grid.rand_chance(2, 3) {
                                queue_explosion(grid, x, y, 14, 130);
                            }
                            continue;
                        }
                        MaterialId::Gunpowder => {
                            grid.set_mat(x, y, MaterialId::Fire);
                            if grid.rand_chance(1, 2) {
                                queue_explosion(grid, x, y, 7, 75);
                            }
                            continue;
                        }
                        MaterialId::Methane => {
                            grid.set_mat(x, y, MaterialId::Fire);
                            if grid.rand_chance(1, 3) {
                                queue_explosion(grid, x, y, 9, 60);
                            }
                            continue;
                        }
                        MaterialId::Hydrogen => {
                            grid.set_mat(x, y, MaterialId::Fire);
                            if grid.rand_chance(2, 3) {
                                queue_explosion(grid, x, y, 13, 95);
                            }
                            continue;
                        }
                        _ => {}
                    }

                    if mat == MaterialId::Air || local_power >= props.hardness {
                        // Carve interior and spawn fire, smoke, embers, and sparks.
                        let norm_dist = dist / (effective_r + 0.001);
                        let roll = grid.rand_u8();
                        let spawn = if norm_dist < 0.45 {
                            if roll < 95 {
                                MaterialId::Fire
                            } else if roll < 155 {
                                MaterialId::Smoke
                            } else if roll < 175 {
                                MaterialId::Spark
                            } else if power >= 215 && roll < 200 {
                                MaterialId::NuclearWaste
                            } else {
                                MaterialId::Air
                            }
                        } else if roll < 75 {
                            MaterialId::Fire
                        } else if roll < 130 {
                            MaterialId::Smoke
                        } else if roll < 165 {
                            MaterialId::Ember
                        } else if roll < 185 {
                            MaterialId::Spark
                        } else if power >= 215 && roll < 210 {
                            MaterialId::NuclearWaste
                        } else {
                            MaterialId::Air
                        };

                        let var = grid.rand_u8();
                        let mut new_cell = Cell::new(spawn, var);
                        new_cell.updated_tick = tick_bit;

                        if matches!(spawn, MaterialId::Ember | MaterialId::Spark) {
                            let inv = if dist > 0.5 { 1.0 / dist } else { 1.0 };
                            new_cell.vx = ((dx as f32 * inv) * 4.0).clamp(-5.0, 5.0) as i8;
                            new_cell.vy = (((dy as f32 * inv) * 4.0) - 2.0).clamp(-6.0, 4.0) as i8;
                            new_cell.flags |= FLAG_FREE_FALL;
                        }

                        grid.set(x, y, new_cell);
                    } else {
                        // Material resisted the blast (e.g. Steel, Diamond, Obsidian): scorch/heat it.
                        if let Some(c) = grid.get_mut(x, y) {
                            c.temp = c.temp.saturating_add(120).min(1200);
                        }
                        grid.wake_pixel(x, y);
                    }
                } else {
                    // Shockwave rim: knock loose powders into free-fall, detonate Nitro, ignite flammables.
                    let props = mat.props();
                    if mat == MaterialId::Nitro && grid.rand_chance(1, 2) {
                        grid.set_mat(x, y, MaterialId::Fire);
                        queue_explosion(grid, x, y, 14, 130);
                    } else if mat.is_powder() {
                        let inv = if dist > 0.5 { 1.0 / dist } else { 1.0 };
                        let vx = ((dx as f32 * inv) * 4.0).clamp(-5.0, 5.0) as i8;
                        let vy = (((dy as f32 * inv) * 3.0) - 3.0).clamp(-6.0, 2.0) as i8;
                        if let Some(c) = grid.get_mut(x, y) {
                            c.flags |= FLAG_FREE_FALL;
                            c.vx = vx;
                            c.vy = vy;
                        }
                        grid.wake_pixel(x, y);
                    } else if mat != MaterialId::C4
                        && props.flammability >= 45
                        && grid.rand_chance(1, 3)
                    {
                        ignite_cell(grid, x, y);
                    }
                }
            }
        }
    }
}

/// Ignite a flammable or explosive cell at `(x, y)`.
/// Returns `true` if the cell was ignited or detonated.
pub fn ignite_cell(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    let Some(cell) = grid.get(x, y) else {
        return false;
    };

    match cell.mat {
        MaterialId::C4 => {
            grid.set_mat(x, y, MaterialId::Fire);
            queue_explosion(grid, x, y, 26, 205);
            true
        }
        MaterialId::Tnt => {
            grid.set_mat(x, y, MaterialId::Fire);
            queue_explosion(grid, x, y, 18, 145);
            true
        }
        MaterialId::Nitro => {
            grid.set_mat(x, y, MaterialId::Fire);
            queue_explosion(grid, x, y, 14, 130);
            true
        }
        MaterialId::Gunpowder => {
            grid.set_mat(x, y, MaterialId::Fire);
            queue_explosion(grid, x, y, 7, 75);
            true
        }
        MaterialId::Methane => {
            grid.set_mat(x, y, MaterialId::Fire);
            queue_explosion(grid, x, y, 9, 60);
            true
        }
        MaterialId::Hydrogen => {
            grid.set_mat(x, y, MaterialId::Fire);
            queue_explosion(grid, x, y, 13, 95);
            true
        }
        MaterialId::Thermite => {
            if (cell.flags & FLAG_ACTIVE) != 0 {
                return false;
            }
            if let Some(c) = grid.get_mut(x, y) {
                c.flags |= FLAG_ACTIVE | FLAG_BURNING;
                c.temp = 2400;
                c.life = 140;
            }
            grid.wake_pixel(x, y);
            true
        }
        MaterialId::Firework => {
            if (cell.flags & FLAG_ACTIVE) != 0 {
                return false;
            }
            let life = 28 + (grid.rand_u8() as u16 % 22);
            let vx = (grid.rand_u8() % 3) as i8 - 1;
            if let Some(c) = grid.get_mut(x, y) {
                c.flags |= FLAG_ACTIVE;
                c.life = life;
                c.vx = vx;
                c.vy = -2;
            }
            grid.wake_pixel(x, y);
            true
        }
        MaterialId::Fuse => {
            if (cell.flags & FLAG_BURNING) != 0 {
                return false;
            }
            if let Some(c) = grid.get_mut(x, y) {
                c.flags |= FLAG_BURNING;
                c.temp = 450;
                c.life = 6;
            }
            grid.wake_pixel(x, y);
            true
        }
        MaterialId::Napalm => {
            if (cell.flags & FLAG_BURNING) != 0 {
                return false;
            }
            let burn_life = 260 + (grid.rand_u8() as u16 % 120);
            if let Some(c) = grid.get_mut(x, y) {
                c.flags |= FLAG_BURNING;
                c.temp = c.temp.max(480);
                c.life = burn_life;
            }
            grid.wake_pixel(x, y);
            true
        }
        mat => {
            let props = mat.props();
            if props.flammability == 0 || (cell.flags & FLAG_BURNING) != 0 {
                return false;
            }
            // Wet sponge must dry out before igniting.
            if mat == MaterialId::Sponge && cell.life > 0 {
                return false;
            }
            let r = grid.rand_u8() as u16;
            let burn_life = match mat {
                MaterialId::Coal => 280 + (r % 140),
                MaterialId::Wood => 120 + (r % 60),
                MaterialId::Sponge => 45 + (r % 30),
                MaterialId::Grass | MaterialId::Plant => 40 + (r % 25),
                MaterialId::Oil => 28 + (r % 20),
                MaterialId::Leaves => 24 + (r % 18),
                MaterialId::Fungus => 18 + (r % 14),
                _ => 50 + (r % 30),
            };
            if let Some(c) = grid.get_mut(x, y) {
                c.flags |= FLAG_BURNING;
                c.temp = c.temp.max(380);
                c.life = burn_life;
            }
            grid.wake_pixel(x, y);
            true
        }
    }
}

/// Apply chemical, thermal, electrical, and biological reactions for the cell at `(x, y)`.
///
/// Returns `true` if the cell at `(x, y)` was transformed, destroyed, or handled its own
/// special motion and should not perform further movement physics during this tick.
pub fn apply_reactions_for_cell(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    let Some(cell) = grid.get(x, y) else {
        return false;
    };
    let mat = cell.mat;

    if mat == MaterialId::Air {
        return false;
    }

    // 1. Handle active burning state on standard flammable solids & liquids
    //    (Wood, Coal, Leaves, Grass, Plant, Oil, Sponge, Fungus, etc.).
    if (cell.flags & FLAG_BURNING) != 0
        && !matches!(
            mat,
            MaterialId::Fire
                | MaterialId::Ember
                | MaterialId::Plasma
                | MaterialId::Thermite
                | MaterialId::Fuse
                | MaterialId::Napalm
        )
    {
        return step_burning_cell(grid, x, y, cell);
    }

    // 2. Temperature-driven phase transitions & auto-ignition.
    match mat {
        MaterialId::Water => {
            if cell.temp >= 100 {
                set_mat_with_temp(grid, x, y, MaterialId::Steam, 135);
                return true;
            }
            if cell.temp <= -4 {
                set_mat_with_temp(grid, x, y, MaterialId::Ice, -10);
                return true;
            }
        }
        MaterialId::Ice | MaterialId::Snow => {
            if cell.temp >= 4 {
                set_mat_with_temp(grid, x, y, MaterialId::Water, 12);
                return true;
            }
        }
        MaterialId::Steam => {
            if cell.temp <= 60 || (cell.life == 0 && cell.temp < 85) {
                set_mat_with_temp(grid, x, y, MaterialId::Water, 65);
                return true;
            }
        }
        MaterialId::Sand => {
            if cell.temp >= 850 {
                set_mat_with_temp(grid, x, y, MaterialId::Glass, 820);
                return true;
            }
        }
        MaterialId::Metal | MaterialId::Copper => {
            if cell.temp >= 980 && grid.rand_chance(1, 8) {
                let var = grid.rand_u8();
                let mut molten = Cell::new(MaterialId::MoltenMetal, var);
                molten.temp = 1020;
                molten.life = mat as u16; // Remember original metal for solidification.
                molten.updated_tick = grid.tick_stamp();
                grid.set(x, y, molten);
                return true;
            }
        }
        MaterialId::MoltenMetal => {
            if cell.temp <= 740 {
                let solid_mat = if cell.life == MaterialId::Copper as u16 {
                    MaterialId::Copper
                } else {
                    MaterialId::Metal
                };
                set_mat_with_temp(grid, x, y, solid_mat, 700);
                return true;
            }
        }
        MaterialId::Stone => {
            if cell.temp >= 1350 && grid.rand_chance(1, 8) {
                set_mat_with_temp(grid, x, y, MaterialId::Lava, 1200);
                return true;
            }
        }
        MaterialId::Lava => {
            if cell.temp <= 580 {
                set_mat_with_temp(grid, x, y, MaterialId::Stone, 520);
                return true;
            }
        }
        MaterialId::Ceramic => {
            // Refractory insulator: never melts up to 3000°C!
        }
        MaterialId::Lead => {
            if cell.temp >= 327 {
                set_mat_with_temp(grid, x, y, MaterialId::LiquidLead, cell.temp.max(340));
                return true;
            }
        }
        MaterialId::LiquidLead => {
            if cell.temp <= 300 {
                set_mat_with_temp(grid, x, y, MaterialId::Lead, cell.temp.min(290));
                return true;
            }
        }
        MaterialId::Limestone => {
            // Thermal calcination: Limestone >= 800°C -> Lime + CO2.
            if cell.temp >= 800 {
                grid.wake_pixel(x, y);
                if grid.rand_chance(1, 5) {
                    set_mat_with_temp(grid, x, y, MaterialId::Lime, cell.temp);
                    let start = (grid.rand_u8() as usize) % DIRS8.len();
                    for i in 0..DIRS8.len() {
                        let (dx, dy) = DIRS8[(start + i) % DIRS8.len()];
                        if let Some(n) = grid.get(x + dx, y + dy) {
                            if n.mat == MaterialId::Air {
                                set_mat_with_temp(
                                    grid,
                                    x + dx,
                                    y + dy,
                                    MaterialId::Co2,
                                    cell.temp.min(350),
                                );
                                break;
                            }
                        }
                    }
                    return true;
                }
            }
        }
        MaterialId::Wood => {
            if has_oxidizer_neighbor(grid, x, y) {
                if cell.temp >= 280 {
                    ignite_cell(grid, x, y);
                }
            } else if cell.temp >= 300 {
                // Oxygen-free pyrolysis: Wood >= 300°C -> Coal + Methane/Hydrogen.
                grid.wake_pixel(x, y);
                if grid.rand_chance(1, 5) {
                    set_mat_with_temp(grid, x, y, MaterialId::Coal, cell.temp);
                    let gas = if grid.rand_chance(3, 4) {
                        MaterialId::Methane
                    } else {
                        MaterialId::Hydrogen
                    };
                    let mut vented = false;
                    let start = (grid.rand_u8() as usize) % DIRS8.len();
                    for i in 0..DIRS8.len() {
                        let (dx, dy) = DIRS8[(start + i) % DIRS8.len()];
                        if let Some(n) = grid.get(x + dx, y + dy) {
                            if n.mat == MaterialId::Air {
                                set_mat_with_temp(grid, x + dx, y + dy, gas, 120);
                                vented = true;
                                break;
                            }
                        }
                    }
                    if !vented {
                        // Bubble pyrolysis gas upward through a stack of Wood/Coal into headspace.
                        for up in 1..=4 {
                            if let Some(n) = grid.get(x, y - up) {
                                if n.mat == MaterialId::Air {
                                    set_mat_with_temp(grid, x, y - up, gas, 120);
                                    break;
                                }
                            }
                        }
                    }
                    return true;
                }
            }
        }
        MaterialId::Oil | MaterialId::Rubber => {
            if has_oxidizer_neighbor(grid, x, y) {
                let ign_temp = if mat == MaterialId::Rubber { 420 } else { 280 };
                if cell.temp >= ign_temp {
                    ignite_cell(grid, x, y);
                }
            } else if cell.temp >= 360 {
                // Oxygen-free thermal cracking: Oil/Rubber >= 360°C -> Coal + Methane/Hydrogen.
                grid.wake_pixel(x, y);
                if grid.rand_chance(1, 6) {
                    set_mat_with_temp(grid, x, y, MaterialId::Coal, cell.temp);
                    let gas = if grid.rand_chance(3, 4) {
                        MaterialId::Methane
                    } else {
                        MaterialId::Hydrogen
                    };
                    let mut vented = false;
                    let start = (grid.rand_u8() as usize) % DIRS8.len();
                    for i in 0..DIRS8.len() {
                        let (dx, dy) = DIRS8[(start + i) % DIRS8.len()];
                        if let Some(n) = grid.get(x + dx, y + dy) {
                            if n.mat == MaterialId::Air {
                                set_mat_with_temp(grid, x + dx, y + dy, gas, 120);
                                vented = true;
                                break;
                            }
                        }
                    }
                    if !vented {
                        // Bubble pyrolysis gas upward through a stack of Wood/Coal into headspace.
                        for up in 1..=4 {
                            if let Some(n) = grid.get(x, y - up) {
                                if n.mat == MaterialId::Air {
                                    set_mat_with_temp(grid, x, y - up, gas, 120);
                                    break;
                                }
                            }
                        }
                    }
                    return true;
                }
            }
        }
        MaterialId::Coal => {
            // Charcoal only auto-ignites when an oxidizer (Oxygen/Fire) is present!
            if cell.temp >= 380 && has_oxidizer_neighbor(grid, x, y) {
                ignite_cell(grid, x, y);
            }
        }
        MaterialId::Graphite => {
            if cell.temp >= 900 && has_oxidizer_neighbor(grid, x, y) {
                ignite_cell(grid, x, y);
            }
        }
        MaterialId::Tnt | MaterialId::Gunpowder => {
            if cell.temp >= 240 {
                return ignite_cell(grid, x, y);
            }
        }
        MaterialId::Hydrogen | MaterialId::Methane => {
            // Syngas needs an oxidizer (Oxygen/Fire) to auto-ignite at 240°C, or extreme >750°C!
            if (cell.temp >= 240 && has_oxidizer_neighbor(grid, x, y)) || cell.temp >= 750 {
                return ignite_cell(grid, x, y);
            }
        }
        MaterialId::Nitro => {
            if cell.temp >= 180 {
                return ignite_cell(grid, x, y);
            }
        }
        _ => {
            if cell.temp >= 280
                && !matches!(mat, MaterialId::C4 | MaterialId::Napalm | MaterialId::Thermite)
                && mat.props().flammability > 0
            {
                ignite_cell(grid, x, y);
            }
        }
    }

    // 3. Dispatch material-specific reactions.
    match mat {
        MaterialId::Lava => react_lava(grid, x, y),
        MaterialId::MoltenMetal => react_molten_metal(grid, x, y, cell),
        MaterialId::Fire => react_fire(grid, x, y),
        MaterialId::Ember => react_ember(grid, x, y, cell),
        MaterialId::Plasma => react_plasma(grid, x, y, cell),
        MaterialId::Cryo => react_cryo(grid, x, y),
        MaterialId::Permafrost => react_permafrost(grid, x, y),
        MaterialId::Water => react_water(grid, x, y),
        MaterialId::Acid => react_acid(grid, x, y, cell),
        MaterialId::Alkali => react_alkali(grid, x, y, cell),
        MaterialId::Sodium => react_sodium(grid, x, y, cell),
        MaterialId::Oxygen => react_oxygen(grid, x, y, cell),
        MaterialId::Co2 => react_co2(grid, x, y),
        MaterialId::Nitrogen => react_nitrogen(grid, x, y),
        MaterialId::Chlorine => react_chlorine(grid, x, y, cell),
        MaterialId::Carbide => react_carbide(grid, x, y, cell),
        MaterialId::Lime => react_lime(grid, x, y, cell),
        MaterialId::Catalyst => react_catalyst(grid, x, y),
        MaterialId::Algae => react_algae(grid, x, y, cell),
        MaterialId::Bacteria => react_bacteria(grid, x, y, cell),
        MaterialId::Yeast => react_yeast(grid, x, y, cell),
        MaterialId::Slime => react_slime(grid, x, y),
        MaterialId::Honey => react_honey(grid, x, y),
        MaterialId::Napalm => react_napalm(grid, x, y, cell),
        MaterialId::Sponge => react_sponge(grid, x, y, cell),
        MaterialId::Plant => react_plant(grid, x, y),
        MaterialId::Fungus => react_fungus(grid, x, y),
        MaterialId::Seed => react_seed(grid, x, y),
        MaterialId::Torch => react_torch(grid, x, y),
        MaterialId::Cloner => react_cloner(grid, x, y, cell),
        MaterialId::Void => react_void(grid, x, y),
        MaterialId::Thermite => react_thermite(grid, x, y, cell),
        MaterialId::Firework => react_firework(grid, x, y, cell),
        MaterialId::Fuse => react_fuse(grid, x, y, cell),
        MaterialId::Spark => react_spark(grid, x, y, cell),
        MaterialId::Battery => react_battery(grid, x, y, cell),
        MaterialId::Heater => react_heater(grid, x, y, cell),
        MaterialId::Metal => react_metal(grid, x, y, cell),
        MaterialId::Gold
        | MaterialId::Steel
        | MaterialId::Copper
        | MaterialId::Coil
        | MaterialId::Bearing
        | MaterialId::Lead
        | MaterialId::Graphite
        | MaterialId::ControlRod
        | MaterialId::LiquidLead => react_conductor(grid, x, y, cell),
        MaterialId::Uranium => react_radioactive(grid, x, y, cell, 95, true),
        MaterialId::Plutonium => react_radioactive(grid, x, y, cell, 35, true),
        MaterialId::Radium => react_radioactive(grid, x, y, cell, 260, false),
        MaterialId::Neutron => react_neutron(grid, x, y, cell),
        MaterialId::NuclearWaste => react_nuclear_waste(grid, x, y, cell),
        MaterialId::Mutant => react_mutant(grid, x, y, cell),
        MaterialId::Silicon => {
            if is_solid_conductor(cell) || cell.life > 0 {
                react_conductor(grid, x, y, cell)
            } else {
                false
            }
        }
        MaterialId::C4 => react_c4(grid, x, y, cell),
        MaterialId::Hydrogen => react_hydrogen(grid, x, y, cell),
        MaterialId::Tnt | MaterialId::Gunpowder | MaterialId::Methane | MaterialId::Nitro => {
            react_explosive(grid, x, y, cell)
        }
        _ => false,
    }
}

/// Process a cell with `FLAG_BURNING` set (Wood, Coal, Leaves, Grass, Plant, Oil, Sponge, Fungus).
fn step_burning_cell(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell) -> bool {
    grid.wake_pixel(x, y);

    // Check 4-neighbors for extinguishing agents (Water / Cryo / Slime / CO2 / Nitrogen).
    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if matches!(
                n.mat,
                MaterialId::Water
                    | MaterialId::Cryo
                    | MaterialId::Slime
                    | MaterialId::Co2
                    | MaterialId::Nitrogen
            ) {
                cell.flags &= !FLAG_BURNING;
                cell.temp = 60;
                cell.life = 0;
                grid.set(x, y, cell);
                if n.mat == MaterialId::Water && grid.rand_chance(1, 2) {
                    grid.set_mat(nx, ny, MaterialId::Steam);
                } else if n.mat == MaterialId::Cryo && grid.rand_chance(1, 3) {
                    grid.set_mat(nx, ny, MaterialId::Air);
                }
                return false;
            }
        }
    }

    // Emit Fire or Smoke upward into adjacent Air.
    let emit_offsets = [(0, -1), (-1, -1), (1, -1)];
    if grid.rand_chance(1, 4) {
        let idx = (grid.rand_u8() as usize) % emit_offsets.len();
        let (dx, dy) = emit_offsets[idx];
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if n.mat == MaterialId::Air {
                let emit_mat = if grid.rand_chance(2, 3) {
                    MaterialId::Fire
                } else {
                    MaterialId::Smoke
                };
                grid.set_mat(nx, ny, emit_mat);
            }
        }
    }

    // Spread ignition to flammable 8-neighbors (never accidentally detonates C4).
    if grid.rand_chance(1, 4) {
        let idx = (grid.rand_u8() as usize) % DIRS8.len();
        let (dx, dy) = DIRS8[idx];
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if n.mat != MaterialId::C4 {
                let flam = n.mat.props().flammability;
                if flam > 0 && grid.rand_chance(flam as u32, 160) {
                    ignite_cell(grid, nx, ny);
                }
            }
        }
    }

    // Burn down fuel lifetime.
    if cell.life <= 1 {
        let replacement = match cell.mat {
            MaterialId::Coal | MaterialId::Wood => {
                if grid.rand_chance(2, 3) {
                    MaterialId::Ember
                } else {
                    MaterialId::Ash
                }
            }
            MaterialId::Oil => {
                if grid.rand_chance(3, 5) {
                    MaterialId::Fire
                } else {
                    MaterialId::Smoke
                }
            }
            _ => {
                let r = grid.rand_u8();
                if r < 80 {
                    MaterialId::Ash
                } else if r < 160 {
                    MaterialId::Fire
                } else {
                    MaterialId::Smoke
                }
            }
        };
        grid.set_mat(x, y, replacement);
        return true;
    }

    cell.life -= 1;
    if let Some(c) = grid.get_mut(x, y) {
        c.life = cell.life;
    }
    false
}

fn react_lava(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Water => {
                // Lava + Water -> Obsidian (or Stone) + Steam!
                let cooled = if grid.rand_chance(4, 5) {
                    MaterialId::Obsidian
                } else {
                    MaterialId::Stone
                };
                grid.set_mat(x, y, cooled);
                grid.set_mat(nx, ny, MaterialId::Steam);
                return true;
            }
            MaterialId::Cryo => {
                // Cryo + Lava -> Obsidian + Steam/Air!
                grid.set_mat(x, y, MaterialId::Obsidian);
                let vapor = if grid.rand_bool() {
                    MaterialId::Steam
                } else {
                    MaterialId::Air
                };
                grid.set_mat(nx, ny, vapor);
                return true;
            }
            MaterialId::Permafrost => {
                grid.set_mat(x, y, MaterialId::Obsidian);
                return true;
            }
            MaterialId::Ice | MaterialId::Snow => {
                let melted = if grid.rand_bool() {
                    MaterialId::Water
                } else {
                    MaterialId::Steam
                };
                grid.set_mat(nx, ny, melted);
                grid.wake_pixel(x, y);
            }
            MaterialId::Sand => {
                // High heat melts Sand into acid-proof Glass!
                if grid.rand_chance(1, 14) {
                    grid.set_mat(nx, ny, MaterialId::Glass);
                } else {
                    if let Some(s) = grid.get_mut(nx, ny) {
                        s.temp = s.temp.saturating_add(140).min(1100);
                    }
                    grid.wake_pixel(nx, ny);
                }
                grid.wake_pixel(x, y);
            }
            MaterialId::C4 => {
                // Extreme heat slowly builds up C4 temperature toward detonation (> 700).
                if let Some(c) = grid.get_mut(nx, ny) {
                    c.temp = c.temp.saturating_add(120).min(1100);
                }
                grid.wake_pixel(nx, ny);
            }
            other => {
                let flam = other.props().flammability;
                if flam > 0 && grid.rand_chance(flam as u32, 100) {
                    ignite_cell(grid, nx, ny);
                }
            }
        }
    }

    // Occasionally emit a rising Fire spark from exposed top surface of Lava.
    if grid.rand_chance(1, 90) {
        if let Some(above) = grid.get(x, y - 1) {
            if above.mat == MaterialId::Air {
                grid.set_mat(x, y - 1, MaterialId::Fire);
            }
        }
    }

    false
}

fn react_fire(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Water => {
                grid.set_mat(x, y, MaterialId::Steam);
                return true;
            }
            MaterialId::Cryo => {
                grid.set_mat(x, y, MaterialId::Air);
                return true;
            }
            MaterialId::Permafrost => {
                grid.set_mat(x, y, MaterialId::Smoke);
                return true;
            }
            MaterialId::Slime | MaterialId::Co2 | MaterialId::Nitrogen => {
                grid.set_mat(x, y, MaterialId::Smoke);
                return true;
            }
            MaterialId::Ice | MaterialId::Snow => {
                if grid.rand_chance(1, 3) {
                    grid.set_mat(nx, ny, MaterialId::Water);
                }
                if grid.rand_chance(1, 3) {
                    grid.set_mat(x, y, MaterialId::Steam);
                    return true;
                }
            }
            MaterialId::Sand => {
                if grid.rand_chance(1, 64) {
                    grid.set_mat(nx, ny, MaterialId::Glass);
                }
            }
            MaterialId::C4 => {}
            other => {
                let flam = other.props().flammability;
                if flam > 0 && grid.rand_chance(flam as u32, 130) {
                    ignite_cell(grid, nx, ny);
                }
            }
        }
    }
    false
}

fn react_ember(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell) -> bool {
    grid.wake_pixel(x, y);

    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Water => {
                grid.set_mat(x, y, MaterialId::Ash);
                if grid.rand_bool() {
                    grid.set_mat(nx, ny, MaterialId::Steam);
                }
                return true;
            }
            MaterialId::Cryo | MaterialId::Permafrost => {
                grid.set_mat(x, y, MaterialId::Ash);
                return true;
            }
            MaterialId::Ice | MaterialId::Snow => {
                if grid.rand_chance(1, 5) {
                    grid.set_mat(nx, ny, MaterialId::Water);
                }
            }
            MaterialId::C4 => {}
            other => {
                let flam = other.props().flammability;
                if flam > 0 && grid.rand_chance(flam as u32, 220) {
                    ignite_cell(grid, nx, ny);
                }
            }
        }
    }

    // Occasionally emit Smoke or Fire upward.
    if grid.rand_chance(1, 18) {
        if let Some(above) = grid.get(x, y - 1) {
            if above.mat == MaterialId::Air {
                let emit = if grid.rand_chance(1, 3) {
                    MaterialId::Fire
                } else {
                    MaterialId::Smoke
                };
                grid.set_mat(x, y - 1, emit);
            }
        }
    }

    if cell.life <= 1 {
        grid.set_mat(x, y, MaterialId::Ash);
        return true;
    }

    cell.life -= 1;
    if let Some(c) = grid.get_mut(x, y) {
        c.life = cell.life;
    }
    false
}

/// Superheated ionized purple-white energy that vaporizes nearby solids (except Bedrock/Void/Diamond),
/// conducts Spark, and dissipates after `life == 0`.
fn react_plasma(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell) -> bool {
    grid.wake_pixel(x, y);
    let tick_bit = grid.tick_stamp();

    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };

        match n.mat {
            MaterialId::Air
            | MaterialId::Plasma
            | MaterialId::Bedrock
            | MaterialId::Void
            | MaterialId::Diamond
            | MaterialId::Ceramic
            | MaterialId::Cloner => continue,
            MaterialId::Water | MaterialId::Ice | MaterialId::Snow | MaterialId::Cryo => {
                grid.set_mat(nx, ny, MaterialId::Steam);
            }
            MaterialId::C4
            | MaterialId::Tnt
            | MaterialId::Nitro
            | MaterialId::Gunpowder
            | MaterialId::Methane
            | MaterialId::Hydrogen
            | MaterialId::Thermite
            | MaterialId::Firework
            | MaterialId::Fuse => {
                ignite_cell(grid, nx, ny);
            }
            _ => {
                if is_solid_conductor(n) && n.life == 0 {
                    if let Some(c) = grid.get_mut(nx, ny) {
                        c.life = 14;
                        c.updated_tick = tick_bit;
                    }
                    grid.wake_pixel(nx, ny);
                } else if grid.rand_chance(1, 2) {
                    let vapor = if grid.rand_chance(1, 2) {
                        MaterialId::Fire
                    } else {
                        MaterialId::Air
                    };
                    grid.set_mat(nx, ny, vapor);
                }
            }
        }
    }

    if cell.life <= 1 {
        grid.set_mat(x, y, MaterialId::Air);
        return true;
    }

    cell.life -= 1;
    if let Some(c) = grid.get_mut(x, y) {
        c.life = cell.life;
    }
    false
}

fn react_cryo(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Water | MaterialId::Honey => {
                // Cryo freezes Water & Honey into Ice!
                grid.set_mat(nx, ny, MaterialId::Ice);
                if grid.rand_bool() {
                    grid.set_mat(x, y, MaterialId::Air);
                    return true;
                }
                grid.wake_pixel(x, y);
            }
            MaterialId::Lava => {
                grid.set_mat(nx, ny, MaterialId::Obsidian);
                let vapor = if grid.rand_bool() {
                    MaterialId::Steam
                } else {
                    MaterialId::Air
                };
                grid.set_mat(x, y, vapor);
                return true;
            }
            MaterialId::Fire => {
                grid.set_mat(nx, ny, MaterialId::Air);
                if grid.rand_bool() {
                    grid.set_mat(x, y, MaterialId::Air);
                    return true;
                }
            }
            MaterialId::Ember => {
                grid.set_mat(nx, ny, MaterialId::Ash);
                if grid.rand_bool() {
                    grid.set_mat(x, y, MaterialId::Air);
                    return true;
                }
            }
            _ => {
                if (n.flags & FLAG_BURNING) != 0 {
                    if let Some(c) = grid.get_mut(nx, ny) {
                        c.flags &= !FLAG_BURNING;
                        c.temp = 0;
                        c.life = 0;
                    }
                    grid.wake_pixel(nx, ny);
                }
            }
        }
    }
    false
}

/// Solid eternal freezer (-120°C): continuously cools adjacent Water->Ice, Lava->Obsidian,
/// Fire->Smoke, Steam->Snow, Honey->Ice!
fn react_permafrost(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    let mut acted = false;
    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Water | MaterialId::Honey => {
                grid.set_mat(nx, ny, MaterialId::Ice);
                acted = true;
            }
            MaterialId::Lava => {
                grid.set_mat(nx, ny, MaterialId::Obsidian);
                acted = true;
            }
            MaterialId::Fire => {
                grid.set_mat(nx, ny, MaterialId::Smoke);
                acted = true;
            }
            MaterialId::Steam => {
                grid.set_mat(nx, ny, MaterialId::Snow);
                acted = true;
            }
            _ => {
                if (n.flags & FLAG_BURNING) != 0 {
                    if let Some(c) = grid.get_mut(nx, ny) {
                        c.flags &= !FLAG_BURNING;
                        c.temp = -20;
                        c.life = 0;
                    }
                    grid.wake_pixel(nx, ny);
                    acted = true;
                }
            }
        }
    }
    if acted {
        grid.wake_pixel(x, y);
    }
    false
}

fn react_water(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Lava => {
                let cooled = if grid.rand_chance(4, 5) {
                    MaterialId::Obsidian
                } else {
                    MaterialId::Stone
                };
                grid.set_mat(nx, ny, cooled);
                grid.set_mat(x, y, MaterialId::Steam);
                return true;
            }
            MaterialId::Cryo => {
                grid.set_mat(x, y, MaterialId::Ice);
                if grid.rand_bool() {
                    grid.set_mat(nx, ny, MaterialId::Air);
                }
                return true;
            }
            MaterialId::Permafrost => {
                grid.set_mat(x, y, MaterialId::Ice);
                return true;
            }
            MaterialId::Fire => {
                grid.set_mat(nx, ny, MaterialId::Steam);
                grid.wake_pixel(x, y);
            }
            MaterialId::Ember => {
                grid.set_mat(nx, ny, MaterialId::Ash);
                if grid.rand_bool() {
                    grid.set_mat(x, y, MaterialId::Steam);
                    return true;
                }
            }
            MaterialId::Dirt => {
                // Gradually turn adjacent Dirt into Mud (low chance so ponds stay intact).
                if grid.rand_chance(1, 160) {
                    grid.set_mat(nx, ny, MaterialId::Mud);
                    if grid.rand_chance(1, 3) {
                        grid.set_mat(x, y, MaterialId::Air);
                        return true;
                    }
                }
            }
            MaterialId::Salt => {
                // Salt slowly dissolves in Water.
                if grid.rand_chance(1, 90) {
                    grid.set_mat(nx, ny, MaterialId::Water);
                }
            }
            _ => {
                if (n.flags & FLAG_BURNING) != 0 && n.mat != MaterialId::Napalm {
                    if let Some(c) = grid.get_mut(nx, ny) {
                        c.flags &= !FLAG_BURNING;
                        c.temp = 40;
                        c.life = 0;
                    }
                    grid.wake_pixel(nx, ny);
                    if grid.rand_chance(1, 3) {
                        grid.set_mat(x, y, MaterialId::Steam);
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn react_acid(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        if n.mat == MaterialId::Air {
            continue;
        }
        // Exothermic Acid + Alkali neutralization -> Salt + Water + Steam puff (+140°C)!
        if n.mat == MaterialId::Alkali {
            neutralize_acid_alkali(grid, x, y, cell.temp, nx, ny, n.temp);
            return true;
        }
        // Acid + Limestone -> fizzes into CO2 + Water!
        if n.mat == MaterialId::Limestone {
            grid.wake_pixel(x, y);
            if grid.rand_chance(1, 3) {
                grid.set_mat(nx, ny, MaterialId::Co2);
                grid.set_mat(x, y, MaterialId::Water);
                return true;
            }
            continue;
        }
        let resist = n.mat.props().acid_resistance;
        // 100% immune materials (Glass, Bedrock, Diamond, Cloner, Void, Acid, Water, Lava, Cryo, gases).
        if resist >= 100 {
            continue;
        }

        // Keep acid active while touching something it can corrode.
        grid.wake_pixel(x, y);

        let dissolve_chance = (100 - resist) as u32;
        if grid.rand_chance(dissolve_chance, 150) {
            let fume_roll = grid.rand_u8();
            let byproduct = if fume_roll < 50 {
                MaterialId::Co2
            } else if fume_roll < 85 {
                MaterialId::Smoke
            } else if fume_roll < 110 {
                MaterialId::Steam
            } else {
                MaterialId::Air
            };
            grid.set_mat(nx, ny, byproduct);

            // Acid is usually consumed when dissolving a pixel.
            if grid.rand_chance(2, 3) {
                let acid_remnant = if grid.rand_chance(1, 4) {
                    MaterialId::Smoke
                } else {
                    MaterialId::Air
                };
                grid.set_mat(x, y, acid_remnant);
                return true;
            }
        }
    }
    false
}

/// Viscous slime gently extinguishes adjacent Fire and burning cells.
fn react_slime(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        if n.mat == MaterialId::Fire {
            grid.set_mat(nx, ny, MaterialId::Smoke);
            grid.wake_pixel(x, y);
        } else if (n.flags & FLAG_BURNING) != 0 && n.mat != MaterialId::Napalm {
            if let Some(c) = grid.get_mut(nx, ny) {
                c.flags &= !FLAG_BURNING;
                c.temp = 40;
                c.life = 0;
            }
            grid.wake_pixel(nx, ny);
        }
    }
    false
}

/// Slow golden honey freezes into Ice when touching Cryo or Permafrost.
fn react_honey(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if matches!(n.mat, MaterialId::Cryo | MaterialId::Permafrost) {
                grid.set_mat(x, y, MaterialId::Ice);
                return true;
            }
        }
    }
    false
}

/// Sticky flaming liquid that burns intensely for a long time, emitting Fire and Smoke.
fn react_napalm(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell) -> bool {
    grid.wake_pixel(x, y);

    // Cryo or Permafrost can extinguish Napalm; Water vaporizes into Steam on contact!
    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            match n.mat {
                MaterialId::Cryo | MaterialId::Permafrost => {
                    grid.set_mat(x, y, MaterialId::Smoke);
                    return true;
                }
                MaterialId::Water => {
                    if grid.rand_chance(1, 2) {
                        grid.set_mat(nx, ny, MaterialId::Steam);
                    }
                }
                _ => {}
            }
        }
    }

    // Emit intense Fire and Smoke upward into adjacent Air.
    if grid.rand_chance(1, 2) {
        let emit_offsets = [(0, -1), (-1, -1), (1, -1)];
        let (dx, dy) = emit_offsets[(grid.rand_u8() as usize) % emit_offsets.len()];
        if let Some(n) = grid.get(x + dx, y + dy) {
            if n.mat == MaterialId::Air {
                let emit_mat = if grid.rand_chance(3, 4) {
                    MaterialId::Fire
                } else {
                    MaterialId::Smoke
                };
                grid.set_mat(x + dx, y + dy, emit_mat);
            }
        }
    }

    // Aggressively ignite adjacent flammables.
    if grid.rand_chance(1, 2) {
        let (dx, dy) = DIRS8[(grid.rand_u8() as usize) % DIRS8.len()];
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if n.mat != MaterialId::C4 && n.mat.props().flammability > 0 {
                ignite_cell(grid, nx, ny);
            }
        }
    }

    if cell.life <= 1 {
        let remnant = if grid.rand_chance(2, 3) {
            MaterialId::Fire
        } else {
            MaterialId::Smoke
        };
        grid.set_mat(x, y, remnant);
        return true;
    }

    cell.life -= 1;
    if let Some(c) = grid.get_mut(x, y) {
        c.life = cell.life;
    }
    false
}

fn react_sponge(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell) -> bool {
    let mut heated = cell.temp > 120;

    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        if n.mat.is_hot_igniter() || (n.flags & FLAG_BURNING) != 0 {
            heated = true;
        }
    }

    if heated {
        if cell.life > 0 {
            // Release absorbed moisture as Steam and dry out!
            grid.wake_pixel(x, y);
            for (dx, dy) in [(0, -1), (-1, 0), (1, 0), (0, 1)] {
                let nx = x + dx;
                let ny = y + dy;
                if let Some(n) = grid.get(nx, ny) {
                    if n.mat == MaterialId::Air {
                        grid.set_mat(nx, ny, MaterialId::Steam);
                        cell.life -= 1;
                        if cell.life == 0 {
                            cell.flags &= !FLAG_WET;
                        }
                        if let Some(c) = grid.get_mut(x, y) {
                            c.life = cell.life;
                            c.flags = cell.flags;
                        }
                        break;
                    }
                }
            }
            return false;
        } else if grid.rand_chance(1, 10) {
            ignite_cell(grid, x, y);
            return false;
        }
    }

    // Absorb adjacent Water up to capacity (life < 12).
    if cell.life < 12 {
        let start = (grid.rand_u8() as usize) & 3;
        for i in 0..4 {
            let (dx, dy) = DIRS4[(start + i) & 3];
            let nx = x + dx;
            let ny = y + dy;
            if let Some(n) = grid.get(nx, ny) {
                if n.mat == MaterialId::Water {
                    grid.set_mat(nx, ny, MaterialId::Air);
                    cell.life += 1;
                    cell.flags |= FLAG_WET;
                    if let Some(c) = grid.get_mut(x, y) {
                        c.life = cell.life;
                        c.flags = cell.flags;
                    }
                    grid.wake_pixel(x, y);
                    break;
                }
            }
        }
    }

    false
}

fn react_plant(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    // Check if adjacent to Water.
    let mut water_pos: Option<(i32, i32)> = None;
    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if n.mat == MaterialId::Water {
                water_pos = Some((nx, ny));
                break;
            }
        }
    }

    let Some((wx, wy)) = water_pos else {
        return false;
    };

    if !grid.rand_chance(1, 22) {
        grid.wake_pixel(x, y);
        return false;
    }

    // Enforce local plant density cap in 5x5 neighborhood so vines/bushes stay organic.
    let mut plant_neighbors = 0u32;
    for oy in -2..=2 {
        for ox in -2..=2 {
            if let Some(c) = grid.get(x + ox, y + oy) {
                if c.mat == MaterialId::Plant {
                    plant_neighbors += 1;
                }
            }
        }
    }
    if plant_neighbors >= 10 {
        return false;
    }

    // Prefer growing upward or outward into Air or Water.
    let grow_dirs = [(0, -1), (-1, -1), (1, -1), (-1, 0), (1, 0)];
    let gstart = (grid.rand_u8() as usize) % grow_dirs.len();
    for i in 0..grow_dirs.len() {
        let (dx, dy) = grow_dirs[(gstart + i) % grow_dirs.len()];
        let gx = x + dx;
        let gy = y + dy;
        if let Some(target) = grid.get(gx, gy) {
            if matches!(target.mat, MaterialId::Air | MaterialId::Water) {
                grid.set_mat(wx, wy, MaterialId::Air);
                grid.set_mat(gx, gy, MaterialId::Plant);
                break;
            }
        }
    }

    false
}

/// Bioluminescent purple mold that slowly spreads to adjacent organic materials with a density cap.
fn react_fungus(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    if !grid.rand_chance(1, 45) {
        // Only stay awake if touching something edible.
        for (dx, dy) in DIRS4 {
            if let Some(n) = grid.get(x + dx, y + dy) {
                if matches!(
                    n.mat,
                    MaterialId::Wood
                        | MaterialId::Dirt
                        | MaterialId::Grass
                        | MaterialId::Plant
                        | MaterialId::Leaves
                ) {
                    grid.wake_pixel(x, y);
                    break;
                }
            }
        }
        return false;
    }

    // Local density cap in 5x5 neighborhood so colonies stay decorative.
    let mut fungus_neighbors = 0u32;
    for oy in -2..=2 {
        for ox in -2..=2 {
            if let Some(c) = grid.get(x + ox, y + oy) {
                if c.mat == MaterialId::Fungus {
                    fungus_neighbors += 1;
                }
            }
        }
    }
    if fungus_neighbors >= 12 {
        return false;
    }

    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if matches!(
                n.mat,
                MaterialId::Wood
                    | MaterialId::Dirt
                    | MaterialId::Grass
                    | MaterialId::Plant
                    | MaterialId::Leaves
            ) {
                grid.set_mat(nx, ny, MaterialId::Fungus);
                grid.wake_pixel(x, y);
                break;
            }
        }
    }

    false
}

/// Seed sprouts into a procedural mini-tree (`Wood` trunk + `Leaves` canopy) when resting on
/// `Dirt`, `Grass`, or `Mud` with `Air` above.
fn react_seed(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    let Some(below) = grid.get(x, y + 1) else {
        return false;
    };
    if !matches!(below.mat, MaterialId::Dirt | MaterialId::Grass | MaterialId::Mud) {
        return false;
    }
    let Some(above) = grid.get(x, y - 1) else {
        return false;
    };
    if above.mat != MaterialId::Air {
        return false;
    }

    // Sprout a cute procedural tree!
    let trunk_h = 7 + (grid.rand_u8() % 7) as i32;
    let mut tx = x;
    let mut top_y = y;

    grid.set_mat(x, y, MaterialId::Wood);

    for step in 1..=trunk_h {
        let ny = y - step;
        if step > 2 && grid.rand_chance(1, 4) {
            let lean = if grid.rand_bool() { -1 } else { 1 };
            if grid.get(tx + lean, ny).is_some_and(|c| c.mat == MaterialId::Air) {
                tx += lean;
            }
        }
        if grid.get(tx, ny).is_some_and(|c| c.mat == MaterialId::Air) {
            grid.set_mat(tx, ny, MaterialId::Wood);
            top_y = ny;
        } else {
            break;
        }
    }

    // Add rounded Leaves canopy around `(tx, top_y - 1)`.
    let canopy_r = 3 + (grid.rand_u8() % 2) as i32;
    let cy = top_y - 1;
    for dy in -canopy_r..=canopy_r {
        for dx in -canopy_r..=canopy_r {
            let d2 = dx * dx + dy * dy;
            if d2 <= canopy_r * canopy_r + 1 {
                // Organic frayed edges on outer ring.
                if d2 >= canopy_r * canopy_r && grid.rand_chance(1, 3) {
                    continue;
                }
                let lx = tx + dx;
                let ly = cy + dy;
                if grid.get(lx, ly).is_some_and(|c| c.mat == MaterialId::Air) {
                    grid.set_mat(lx, ly, MaterialId::Leaves);
                }
            }
        }
    }

    // Sprinkle a couple Plant sprouts at the base if empty.
    for dx in [-1, 1] {
        if grid.rand_bool() && grid.get(x + dx, y).is_some_and(|c| c.mat == MaterialId::Air) {
            grid.set_mat(x + dx, y, MaterialId::Plant);
        }
    }

    true
}

/// Solid eternal flame: emits occasional decorative Fire wisps upward and ignites adjacent flammables.
fn react_torch(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    grid.wake_pixel(x, y);

    if grid.rand_chance(1, 5) {
        if let Some(above) = grid.get(x, y - 1) {
            if above.mat == MaterialId::Air {
                grid.set_mat(x, y - 1, MaterialId::Fire);
            }
        }
    }

    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if n.mat != MaterialId::C4 && n.mat.props().flammability > 0 && grid.rand_chance(1, 3) {
                ignite_cell(grid, nx, ny);
            }
        }
    }

    false
}

/// Remembers the first adjacent non-Air, non-Cloner, non-Void, non-Bedrock material in `cell.life`
/// and periodically spawns it into adjacent Air cells!
fn react_cloner(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell) -> bool {
    if cell.life == 0 {
        for (dx, dy) in DIRS4 {
            if let Some(n) = grid.get(x + dx, y + dy) {
                if !matches!(
                    n.mat,
                    MaterialId::Air | MaterialId::Cloner | MaterialId::Void | MaterialId::Bedrock
                ) {
                    cell.life = n.mat as u16;
                    if let Some(c) = grid.get_mut(x, y) {
                        c.life = cell.life;
                    }
                    grid.wake_pixel(x, y);
                    break;
                }
            }
        }
    }

    if cell.life > 0 {
        grid.wake_pixel(x, y);
        if grid.rand_chance(1, 2) {
            let target_mat = MaterialId::from_u8(cell.life as u8);
            if target_mat != MaterialId::Air {
                let start = (grid.rand_u8() as usize) & 3;
                for i in 0..4 {
                    let (dx, dy) = DIRS4[(start + i) & 3];
                    let nx = x + dx;
                    let ny = y + dy;
                    if let Some(n) = grid.get(nx, ny) {
                        if n.mat == MaterialId::Air {
                            grid.set_mat(nx, ny, target_mat);
                            break;
                        }
                    }
                }
            }
        }
    }

    false
}

/// Eats any adjacent non-Air, non-Void, non-Bedrock pixel, turning it into Air.
fn react_void(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    let mut ate = false;
    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if !matches!(n.mat, MaterialId::Air | MaterialId::Void | MaterialId::Bedrock) {
                grid.set_mat(nx, ny, MaterialId::Air);
                ate = true;
            }
        }
    }
    if ate {
        grid.wake_pixel(x, y);
    }
    false
}

/// Thermite powder: ignites on Fire/Lava/Spark/Plasma/Ember/Torch, then violently melts straight
/// through Stone, Metal, Steel, Obsidian, Brick, Glass, Dirt, Wood below/diagonally!
fn react_thermite(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell) -> bool {
    if (cell.flags & FLAG_ACTIVE) == 0 {
        if cell.temp > 500 {
            ignite_cell(grid, x, y);
            return false;
        }
        for (dx, dy) in DIRS4 {
            if let Some(n) = grid.get(x + dx, y + dy) {
                if n.mat.is_hot_igniter() || (n.flags & FLAG_BURNING) != 0 {
                    ignite_cell(grid, x, y);
                    break;
                }
            }
        }
        return false;
    }

    // Active burning thermite!
    grid.wake_pixel(x, y);

    // Melt through tough solids below & diagonally below.
    let melt_targets = [(0, 1), (-1, 1), (1, 1), (-1, 0), (1, 0)];
    for (idx, (dx, dy)) in melt_targets.iter().enumerate() {
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            let meltable = matches!(
                n.mat,
                MaterialId::Stone
                    | MaterialId::Metal
                    | MaterialId::Steel
                    | MaterialId::Obsidian
                    | MaterialId::Brick
                    | MaterialId::Glass
                    | MaterialId::Dirt
                    | MaterialId::Wood
            );
            let chance_denom = if idx == 0 {
                2
            } else if idx <= 2 {
                3
            } else {
                6
            };
            if meltable && grid.rand_chance(1, chance_denom) {
                let roll = grid.rand_u8();
                let molten = if roll < 90 {
                    MaterialId::Lava
                } else if roll < 150 {
                    MaterialId::Ember
                } else if roll < 195 {
                    MaterialId::Spark
                } else {
                    MaterialId::Air
                };
                grid.set_mat(nx, ny, molten);
            } else if n.mat == MaterialId::Thermite && (n.flags & FLAG_ACTIVE) == 0 {
                ignite_cell(grid, nx, ny);
            } else if n.mat != MaterialId::C4 && n.mat.props().flammability > 0 {
                ignite_cell(grid, nx, ny);
            }
        }
    }

    // Emit blinding sparks and fire upward!
    let emit_offsets = [(0, -1), (-1, -1), (1, -1)];
    if grid.rand_chance(2, 3) {
        let (dx, dy) = emit_offsets[(grid.rand_u8() as usize) % emit_offsets.len()];
        if let Some(above) = grid.get(x + dx, y + dy) {
            if above.mat == MaterialId::Air {
                let emit = if grid.rand_chance(1, 2) {
                    MaterialId::Spark
                } else {
                    MaterialId::Fire
                };
                grid.set_mat(x + dx, y + dy, emit);
            }
        }
    }

    if cell.life <= 1 {
        let remnant = if grid.rand_bool() {
            MaterialId::Ember
        } else {
            MaterialId::Lava
        };
        grid.set_mat(x, y, remnant);
        return true;
    }

    cell.life -= 1;
    if let Some(c) = grid.get_mut(x, y) {
        c.life = cell.life;
        c.temp = 2400;
    }
    false
}

/// Firework rocket: rests as powder until ignited, then rockets upward 2px/tick leaving Spark &
/// Ember trails until `life == 0` or hitting a ceiling, bursting into a 6-8px bloom!
fn react_firework(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell) -> bool {
    if (cell.flags & FLAG_ACTIVE) == 0 {
        if cell.temp > 260 {
            ignite_cell(grid, x, y);
            return true;
        }
        for (dx, dy) in DIRS4 {
            if let Some(n) = grid.get(x + dx, y + dy) {
                if n.mat.is_hot_igniter() || (n.flags & FLAG_BURNING) != 0 {
                    ignite_cell(grid, x, y);
                    return true;
                }
            }
        }
        return false;
    }

    let tick_bit = grid.tick_stamp();
    let mut cx = x;
    let mut cy = y;
    let mut hit_ceiling = false;

    // Rocket upward 2 pixels per tick.
    for step in 0..2 {
        let drift = if step == 0 && grid.rand_chance(1, 3) {
            cell.vx as i32
        } else {
            0
        };
        let candidates = if drift != 0 {
            [(cx + drift, cy - 1), (cx, cy - 1)]
        } else {
            [(cx, cy - 1), (cx, cy - 1)]
        };

        let mut moved = false;
        for (nx, ny) in candidates {
            if let Some(target) = grid.get(nx, ny) {
                if matches!(target.mat.props().phase, Phase::Empty | Phase::Gas) {
                    let old_x = cx;
                    let old_y = cy;
                    grid.swap(cx, cy, nx, ny);
                    // Leave a Spark / Ember trail behind!
                    let trail = if grid.rand_chance(1, 2) {
                        MaterialId::Spark
                    } else {
                        MaterialId::Ember
                    };
                    grid.set_mat(old_x, old_y, trail);
                    cx = nx;
                    cy = ny;
                    moved = true;
                    break;
                }
            }
        }
        if !moved {
            hit_ceiling = true;
            break;
        }
    }

    cell.life = cell.life.saturating_sub(1);

    if cell.life == 0 || hit_ceiling {
        // Burst into a colorful firework bloom of Spark, Fire, Ember, and Plasma!
        let burst_r = 6 + (grid.rand_u8() % 3) as i32;
        for dy in -burst_r..=burst_r {
            for dx in -burst_r..=burst_r {
                let d2 = dx * dx + dy * dy;
                if d2 > burst_r * burst_r {
                    continue;
                }
                let bx = cx + dx;
                let by = cy + dy;
                let Some(existing) = grid.get(bx, by) else {
                    continue;
                };
                if (dx == 0 && dy == 0)
                    || matches!(existing.mat.props().phase, Phase::Empty | Phase::Gas)
                {
                    if dx != 0 || dy != 0 {
                        if !grid.rand_chance(3, 5) {
                            continue;
                        }
                    }
                    let roll = grid.rand_u8();
                    let bloom_mat = if roll < 90 {
                        MaterialId::Spark
                    } else if roll < 155 {
                        MaterialId::Fire
                    } else if roll < 210 {
                        MaterialId::Ember
                    } else {
                        MaterialId::Plasma
                    };
                    let var = grid.rand_u8();
                    let mut p = Cell::new(bloom_mat, var);
                    p.updated_tick = tick_bit;
                    if bloom_mat == MaterialId::Ember {
                        let dist = (d2 as f32).sqrt().max(1.0);
                        p.vx = ((dx as f32 / dist) * 3.0).clamp(-4.0, 4.0) as i8;
                        p.vy = ((dy as f32 / dist) * 3.0 - 1.0).clamp(-4.0, 3.0) as i8;
                        p.flags |= FLAG_FREE_FALL;
                    }
                    grid.set(bx, by, p);
                }
            }
        }
        return true;
    }

    if let Some(c) = grid.get_mut(cx, cy) {
        c.life = cell.life;
        c.updated_tick = tick_bit;
    }
    grid.wake_pixel(cx, cy);
    true
}

/// Solid fuse cord: burns steadily pixel-by-pixel (`life = 6` countdown) before turning to
/// Smoke/Spark and igniting adjacent Fuse, TNT, C4, Gunpowder, Firework, Nitro!
fn react_fuse(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell) -> bool {
    if (cell.flags & FLAG_BURNING) == 0 {
        if cell.temp > 260 {
            ignite_cell(grid, x, y);
            return false;
        }
        for (dx, dy) in DIRS4 {
            if let Some(n) = grid.get(x + dx, y + dy) {
                // Only ignite from hot igniters or non-Fuse burning cells so the fuse burns
                // steadily pixel-by-pixel instead of all at once.
                if n.mat.is_hot_igniter()
                    || ((n.flags & FLAG_BURNING) != 0 && n.mat != MaterialId::Fuse)
                {
                    ignite_cell(grid, x, y);
                    break;
                }
            }
        }
        return false;
    }

    grid.wake_pixel(x, y);

    // Emit occasional spark into adjacent Air.
    if grid.rand_chance(1, 3) {
        let (dx, dy) = DIRS4[(grid.rand_u8() as usize) & 3];
        if let Some(n) = grid.get(x + dx, y + dy) {
            if n.mat == MaterialId::Air {
                grid.set_mat(x + dx, y + dy, MaterialId::Spark);
            }
        }
    }

    if cell.life <= 1 {
        // Propagate burn to adjacent Fuse and detonate/ignite connected explosives!
        for (dx, dy) in DIRS8 {
            let nx = x + dx;
            let ny = y + dy;
            if let Some(n) = grid.get(nx, ny) {
                if matches!(
                    n.mat,
                    MaterialId::Fuse
                        | MaterialId::Tnt
                        | MaterialId::C4
                        | MaterialId::Gunpowder
                        | MaterialId::Firework
                        | MaterialId::Nitro
                        | MaterialId::Methane
                        | MaterialId::Hydrogen
                        | MaterialId::Thermite
                ) {
                    ignite_cell(grid, nx, ny);
                }
            }
        }
        let remnant = if grid.rand_bool() {
            MaterialId::Spark
        } else {
            MaterialId::Smoke
        };
        grid.set_mat(x, y, remnant);
        return true;
    }

    cell.life -= 1;
    if let Some(c) = grid.get_mut(x, y) {
        c.life = cell.life;
    }
    false
}

/// C4 only detonates on Spark, Plasma, Explosion, or extreme heat (`temp > 700`).
fn react_c4(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    if cell.temp > 700 {
        return ignite_cell(grid, x, y);
    }

    for (dx, dy) in DIRS4 {
        if let Some(n) = grid.get(x + dx, y + dy) {
            if matches!(n.mat, MaterialId::Spark | MaterialId::Plasma) {
                return ignite_cell(grid, x, y);
            }
        }
    }
    false
}

/// Ultra-light rising Hydrogen gas: explodes violently (`radius 13, power 95`, or rocket-grade
/// `radius 16, power 125` if touching Oxygen!) on ANY Fire, Spark, Lava, Torch, Plasma, Ember, or burning cell!
fn react_hydrogen(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    let mut ignited = cell.temp >= 750;
    let mut has_oxygen = false;

    for (dx, dy) in DIRS8 {
        if let Some(n) = grid.get(x + dx, y + dy) {
            if n.mat == MaterialId::Oxygen {
                has_oxygen = true;
            }
            if n.mat.is_hot_igniter() || (n.flags & FLAG_BURNING) != 0 {
                ignited = true;
            }
        }
    }
    if has_oxygen && cell.temp >= 240 {
        ignited = true;
    }

    if ignited {
        if has_oxygen {
            set_mat_with_temp(grid, x, y, MaterialId::Fire, 1100);
            queue_explosion(grid, x, y, 16, 125);
            return true;
        }
        return ignite_cell(grid, x, y);
    }
    false
}

fn react_spark(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    let tick_bit = grid.tick_stamp();

    for (dx, dy) in DIRS8 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };

        // Ignite explosives & highly flammable materials on contact!
        if matches!(
            n.mat,
            MaterialId::Tnt
                | MaterialId::C4
                | MaterialId::Nitro
                | MaterialId::Gunpowder
                | MaterialId::Methane
                | MaterialId::Hydrogen
                | MaterialId::Firework
                | MaterialId::Thermite
                | MaterialId::Fuse
                | MaterialId::Oil
        ) || (n.mat.props().flammability >= 60 && grid.rand_chance(1, 2))
        {
            ignite_cell(grid, nx, ny);
            continue;
        }

        // Water electrolysis: Spark spends its energy splitting Water into cool rising Hydrogen + Oxygen
        // (consuming the Spark so it does NOT immediately detonate the freshly split gases!).
        if n.mat == MaterialId::Water && grid.rand_chance(1, 3) {
            let (first, second) = if grid.rand_bool() {
                (MaterialId::Hydrogen, MaterialId::Oxygen)
            } else {
                (MaterialId::Oxygen, MaterialId::Hydrogen)
            };
            set_mat_with_temp(grid, nx, ny, first, 24);
            // Consume the Spark into Air (or the second gas if no other Air/Water neighbor).
            let mut placed_second = false;
            for (odx, ody) in [(0, -1), (-1, 0), (1, 0), (0, 1)] {
                let ax = nx + odx;
                let ay = ny + ody;
                if (ax != x || ay != y)
                    && grid
                        .get(ax, ay)
                        .is_some_and(|adj| matches!(adj.mat, MaterialId::Air | MaterialId::Water))
                {
                    set_mat_with_temp(grid, ax, ay, second, 24);
                    placed_second = true;
                    break;
                }
            }
            if placed_second {
                grid.set_mat(x, y, MaterialId::Air);
            } else {
                set_mat_with_temp(grid, x, y, second, 24);
            }
            return true;
        }

        // Conduct into solid conductors (including heated Silicon >= 60°C) if not in cooldown.
        let n_props = n.mat.props();
        if is_solid_conductor(n) && n.life == 0 {
            if let Some(c) = grid.get_mut(nx, ny) {
                c.life = 14; // Active charge for ticks 14..11, refractory cooldown for 10..1.
                c.updated_tick = tick_bit;
            }
            grid.wake_pixel(nx, ny);
        } else if n_props.conductive
            && n.mat.is_liquid()
            && cell.life > 3
            && grid.rand_chance(1, if n.mat == MaterialId::Mercury { 2 } else { 4 })
        {
            // Arc across conductive liquid (Water / Acid / Alkali / Mercury) by spawning a Spark in adjacent Air.
            if let Some(above) = grid.get(nx, ny - 1) {
                if above.mat == MaterialId::Air {
                    let var = grid.rand_u8();
                    let mut child = Cell::new(MaterialId::Spark, var);
                    child.life = cell.life.saturating_sub(3);
                    child.updated_tick = tick_bit;
                    grid.set(nx, ny - 1, child);
                }
            }
        }
    }

    false
}

/// Electrical pulse propagation through solid conductors (`Metal`, `Gold`, `Steel`, `Copper`,
/// `Heater`, `Coil`, `Bearing`, and heated `Silicon >= 60°C`).
///
/// Uses `cell.life` as a state machine:
/// - `0`: resting, ready to receive a pulse
/// - `11..=14` (`life > 10`): active pulse (propagates to resting `life == 0` conductive neighbors,
///   ignites explosives, and emits occasional visual `Spark`s into adjacent `Air`)
/// - `1..=10`: refractory cooldown so pulses travel one-way without infinite oscillation
fn react_conductor(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell) -> bool {
    if cell.life == 0 {
        return false;
    }

    let tick_bit = grid.tick_stamp();
    grid.wake_pixel(x, y);

    if cell.life > 10 && is_solid_conductor(cell) {
        for (dx, dy) in DIRS8 {
            let nx = x + dx;
            let ny = y + dy;
            let Some(n) = grid.get(nx, ny) else {
                continue;
            };

            let n_props = n.mat.props();
            if is_solid_conductor(n) && n.mat != MaterialId::Battery && n.life == 0 {
                if let Some(c) = grid.get_mut(nx, ny) {
                    c.life = 14;
                    c.updated_tick = tick_bit;
                }
                grid.wake_pixel(nx, ny);
            } else if n.mat == MaterialId::Water && grid.rand_chance(1, 14) {
                // Clean low-voltage electrolysis: splits Water gently into Hydrogen / Oxygen
                // without arcing sparks that would immediately detonate the gases!
                let gas = if (x + y) & 1 == 0 {
                    MaterialId::Hydrogen
                } else {
                    MaterialId::Oxygen
                };
                set_mat_with_temp(grid, nx, ny, gas, 22);
            } else if n_props.conductive
                && n.mat.is_liquid()
                && n.mat != MaterialId::Water
                && n.mat != MaterialId::HeavyWater
                && grid.rand_chance(1, 5)
            {
                if let Some(above) = grid.get(nx, ny - 1) {
                    if above.mat == MaterialId::Air {
                        let var = grid.rand_u8();
                        let mut spark = Cell::new(MaterialId::Spark, var);
                        spark.life = 4 + (grid.rand_u8() as u16 % 3);
                        spark.updated_tick = tick_bit;
                        grid.set(nx, ny - 1, spark);
                    }
                }
            } else if matches!(
                n.mat,
                MaterialId::Tnt
                    | MaterialId::C4
                    | MaterialId::Nitro
                    | MaterialId::Gunpowder
                    | MaterialId::Firework
                    | MaterialId::Fuse
                    | MaterialId::Oil
            ) {
                ignite_cell(grid, nx, ny);
            }
        }
    }

    cell.life -= 1;
    if let Some(c) = grid.get_mut(x, y) {
        c.life = cell.life;
    }
    false
}

/// Battery (`Батарея`): periodically injects electrical pulses (`life = 14`, refractory-safe)
/// into adjacent solid conductors and emits tiny `Spark`s into adjacent conductive liquids.
fn react_battery(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    // Keep chunk awake so the battery continues pulsing.
    grid.wake_pixel(x, y);

    if (grid.tick + cell.color_var as u64) % 15 == 0 {
        let tick_bit = grid.tick_stamp();
        for (dx, dy) in DIRS8 {
            let nx = x + dx;
            let ny = y + dy;
            let Some(n) = grid.get(nx, ny) else {
                continue;
            };
            if is_solid_conductor(n) && n.mat != MaterialId::Battery && n.life == 0 {
                if let Some(c) = grid.get_mut(nx, ny) {
                    c.life = 14;
                    c.updated_tick = tick_bit;
                }
                grid.wake_pixel(nx, ny);
            } else if n.mat == MaterialId::Water && grid.rand_chance(1, 3) {
                // Clean direct electrolysis from Battery terminals in Water!
                let gas = if dx <= 0 {
                    MaterialId::Hydrogen
                } else {
                    MaterialId::Oxygen
                };
                set_mat_with_temp(grid, nx, ny, gas, 22);
            } else if matches!(n.mat, MaterialId::Acid | MaterialId::Mercury) {
                if let Some(above) = grid.get(nx, ny - 1) {
                    if above.mat == MaterialId::Air && grid.rand_chance(1, 2) {
                        let var = grid.rand_u8();
                        let mut spark = Cell::new(MaterialId::Spark, var);
                        spark.life = 4;
                        spark.updated_tick = tick_bit;
                        grid.set(nx, ny - 1, spark);
                    }
                }
            }
        }
    }

    false
}

/// Electric Heater (`ТЭН`): conducts electricity like a wire and Joule-heats itself whenever
/// energized (`life > 10`): `temp = (temp + 95).min(1150)`.
fn react_heater(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    if cell.life > 10 {
        let new_temp = cell.temp.saturating_add(95).min(1150);
        if let Some(c) = grid.get_mut(x, y) {
            c.temp = new_temp;
        }
        grid.wake_pixel(x, y);
    }
    react_conductor(grid, x, y, cell)
}

/// Molten metal (`Распл. мет.`): boils Water on contact and rapidly cools into solid Metal/Copper.
fn react_molten_metal(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Water => {
                set_mat_with_temp(grid, nx, ny, MaterialId::Steam, 135);
                let solid_mat = if cell.life == MaterialId::Copper as u16 {
                    MaterialId::Copper
                } else {
                    MaterialId::Metal
                };
                set_mat_with_temp(grid, x, y, solid_mat, 650);
                return true;
            }
            MaterialId::Cryo | MaterialId::Permafrost => {
                let solid_mat = if cell.life == MaterialId::Copper as u16 {
                    MaterialId::Copper
                } else {
                    MaterialId::Metal
                };
                set_mat_with_temp(grid, x, y, solid_mat, 500);
                if n.mat == MaterialId::Cryo && grid.rand_bool() {
                    grid.set_mat(nx, ny, MaterialId::Air);
                }
                return true;
            }
            other => {
                if other != MaterialId::C4 && other.props().flammability > 0 && grid.rand_chance(1, 4) {
                    ignite_cell(grid, nx, ny);
                }
            }
        }
    }
    false
}

/// Exothermic neutralization of Acid + Alkali into Salt + Water + Steam puff (+140°C).
fn neutralize_acid_alkali(
    grid: &mut WorldGrid,
    ax: i32,
    ay: i32,
    atemp: i16,
    bx: i32,
    by: i32,
    btemp: i16,
) {
    let hot_salt_temp = atemp.max(btemp).saturating_add(140).min(1200);
    // Warm water stays just under boiling so both Salt and Water remain observable while a hot Steam puff rises!
    let warm_water_temp = atemp.min(btemp).saturating_add(65).min(92);

    if grid.rand_bool() {
        set_mat_with_temp(grid, ax, ay, MaterialId::Salt, hot_salt_temp);
        set_mat_with_temp(grid, bx, by, MaterialId::Water, warm_water_temp);
    } else {
        set_mat_with_temp(grid, ax, ay, MaterialId::Water, warm_water_temp);
        set_mat_with_temp(grid, bx, by, MaterialId::Salt, hot_salt_temp);
    }

    // Emit a rising Steam puff into adjacent Air above the reaction site.
    for (sx, sy) in [(ax, ay - 1), (bx, by - 1), (ax - 1, ay), (bx + 1, by)] {
        if let Some(c) = grid.get(sx, sy) {
            if c.mat == MaterialId::Air {
                set_mat_with_temp(grid, sx, sy, MaterialId::Steam, 140);
                break;
            }
        }
    }
}

/// Alkali (`Щёлочь`): neutralizes Acid exothermically into Salt + Water + Steam, saponifies Oil
/// into Bubble foam, and slowly corrodes organic matter.
fn react_alkali(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Acid => {
                neutralize_acid_alkali(grid, x, y, cell.temp, nx, ny, n.temp);
                return true;
            }
            MaterialId::Oil => {
                // Saponification: Oil + Alkali -> Bubble (soap foam)!
                grid.wake_pixel(x, y);
                if grid.rand_chance(1, 6) {
                    grid.set_mat(nx, ny, MaterialId::Bubble);
                    if grid.rand_chance(1, 2) {
                        grid.set_mat(x, y, MaterialId::Bubble);
                        return true;
                    }
                }
            }
            MaterialId::Wood
            | MaterialId::Leaves
            | MaterialId::Plant
            | MaterialId::Bacteria
            | MaterialId::Algae
            | MaterialId::Yeast
            | MaterialId::Fungus
            | MaterialId::Grass => {
                grid.wake_pixel(x, y);
                if grid.rand_chance(1, 12) {
                    let byproduct = if grid.rand_chance(1, 3) {
                        MaterialId::Smoke
                    } else {
                        MaterialId::Air
                    };
                    grid.set_mat(nx, ny, byproduct);
                    if grid.rand_chance(1, 3) {
                        grid.set_mat(x, y, MaterialId::Air);
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// Sodium (`Натрий`): reacts violently and exothermically with Water (and Acid), fizzing wildly,
/// spawning Hydrogen + Fire + +250°C heat + occasional mini-explosion (`radius 5, power 40`)!
fn react_sodium(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        if matches!(n.mat, MaterialId::Water | MaterialId::Acid) {
            let hot_temp = cell.temp.saturating_add(250).min(1200);
            // Replace water pixel with Hydrogen or Fire.
            let gas = if grid.rand_bool() {
                MaterialId::Hydrogen
            } else {
                MaterialId::Fire
            };
            set_mat_with_temp(grid, nx, ny, gas, hot_temp.max(400));

            // Fizz sparks/hydrogen/fire upward into adjacent Air!
            for (adx, ady) in [(0, -1), (-1, -1), (1, -1)] {
                if let Some(a) = grid.get(x + adx, y + ady) {
                    if a.mat == MaterialId::Air {
                        let fizz = if grid.rand_bool() {
                            MaterialId::Hydrogen
                        } else {
                            MaterialId::Fire
                        };
                        set_mat_with_temp(grid, x + adx, y + ady, fizz, hot_temp.max(600));
                        break;
                    }
                }
            }

            // Occasional mini-explosion!
            if grid.rand_chance(1, 4) {
                queue_explosion(grid, x, y, 5, 40);
            }

            // Consume Sodium rapidly as it reacts.
            if grid.rand_chance(2, 3) {
                let remnant = if grid.rand_bool() {
                    MaterialId::Fire
                } else {
                    MaterialId::Hydrogen
                };
                set_mat_with_temp(grid, x, y, remnant, hot_temp.max(700));
                return true;
            } else {
                let vx = (grid.rand_u8() % 3) as i8 - 1;
                if let Some(c) = grid.get_mut(x, y) {
                    c.temp = hot_temp;
                    c.vy = -2;
                    c.vx = vx;
                    c.flags |= FLAG_FREE_FALL;
                }
                grid.wake_pixel(x, y);
            }
        }
    }
    false
}

/// Oxygen (`Кислород`): boosts combustion when touching Fire/Ember/Spark/Lava/Torch into
/// super-hot Fire (`1100°C`, `life = 45`), and creates a rocket-grade blast (`radius 16, power 125`)
/// when mixed with Hydrogen + any igniter!
fn react_oxygen(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    let mut has_hydrogen = false;
    let mut igniter_pos: Option<(i32, i32)> = None;

    for (dx, dy) in DIRS8 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        if n.mat == MaterialId::Hydrogen {
            has_hydrogen = true;
        }
        if matches!(
            n.mat,
            MaterialId::Fire
                | MaterialId::Ember
                | MaterialId::Spark
                | MaterialId::Lava
                | MaterialId::Plasma
                | MaterialId::Torch
        ) || (n.flags & FLAG_BURNING) != 0
        {
            igniter_pos = Some((nx, ny));
        }
    }

    if has_hydrogen && (igniter_pos.is_some() || cell.temp >= 240) {
        set_mat_with_temp(grid, x, y, MaterialId::Fire, 1100);
        queue_explosion(grid, x, y, 16, 125);
        return true;
    }

    if let Some((ix, iy)) = igniter_pos {
        // Boost neighbor temperature by +180°C!
        if let Some(c) = grid.get_mut(ix, iy) {
            c.temp = c.temp.saturating_add(180).min(3000);
        }
        grid.wake_pixel(ix, iy);

        // Turn Oxygen into super-hot long-lived Fire!
        let var = grid.rand_u8();
        let mut fire = Cell::new(MaterialId::Fire, var);
        fire.temp = 1100;
        fire.life = 45;
        fire.updated_tick = grid.tick_stamp();
        grid.set(x, y, fire);
        return true;
    }

    false
}

/// Catalyst (`Катализатор`): never consumed; accelerates nearby Algae photosynthesis,
/// Yeast fermentation, and Fire / Thermite / Nitro reactivity.
fn react_catalyst(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    for (dx, dy) in DIRS8 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Fire => {
                if let Some(c) = grid.get_mut(nx, ny) {
                    c.temp = c.temp.saturating_add(120).min(1300);
                    c.life = c.life.saturating_add(3).min(55);
                }
                grid.wake_pixel(nx, ny);
            }
            MaterialId::Thermite => {
                if (n.flags & FLAG_ACTIVE) == 0 && n.temp >= 180 {
                    ignite_cell(grid, nx, ny);
                } else if (n.flags & FLAG_ACTIVE) != 0 {
                    if let Some(c) = grid.get_mut(nx, ny) {
                        c.temp = 2600;
                    }
                    grid.wake_pixel(nx, ny);
                }
            }
            MaterialId::Nitro => {
                if n.temp >= 100 {
                    ignite_cell(grid, nx, ny);
                }
            }
            MaterialId::Algae => {
                grid.wake_pixel(nx, ny);
                if grid.rand_chance(1, 16) {
                    if let Some(above) = grid.get(nx, ny - 1) {
                        if matches!(above.mat, MaterialId::Air | MaterialId::Water) {
                            grid.set_mat(nx, ny - 1, MaterialId::Oxygen);
                        }
                    }
                }
            }
            MaterialId::Yeast => {
                grid.wake_pixel(nx, ny);
                if grid.rand_chance(1, 14) {
                    if let Some(above) = grid.get(nx, ny - 1) {
                        if matches!(above.mat, MaterialId::Air | MaterialId::Water) {
                            let emit = if grid.rand_chance(2, 3) {
                                MaterialId::Bubble
                            } else {
                                MaterialId::Methane
                            };
                            grid.set_mat(nx, ny - 1, emit);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// Algae (`Водоросли`): photosynthesizes in Water (`5..=45°C`), emitting rising Oxygen bubbles
/// and slowly reproducing with a 5×5 density cap. Dies into Dirt/Mud if `temp > 65°C` or touched by Acid.
fn react_algae(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    if cell.temp > 65 {
        let dead = if grid.rand_bool() {
            MaterialId::Dirt
        } else {
            MaterialId::Mud
        };
        grid.set_mat(x, y, dead);
        return true;
    }

    let mut water_pos: Option<(i32, i32)> = None;
    let mut has_catalyst = false;

    for (dx, dy) in DIRS8 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        if dx.abs() + dy.abs() == 1 {
            if matches!(n.mat, MaterialId::Acid | MaterialId::Chlorine) {
                grid.set_mat(x, y, MaterialId::Mud);
                return true;
            }
            if n.mat == MaterialId::Water && water_pos.is_none() {
                water_pos = Some((nx, ny));
            }
        }
        if n.mat == MaterialId::Catalyst {
            has_catalyst = true;
        }
    }

    if cell.temp >= 5 && cell.temp <= 45 {
        if let Some((wx, wy)) = water_pos {
            grid.wake_pixel(x, y);

            // Photosynthesis: emit rising Oxygen bubbles!
            let o2_denom = if has_catalyst { 24 } else { 75 };
            if grid.rand_chance(1, o2_denom) {
                for (odx, ody) in [(0, -1), (-1, -1), (1, -1)] {
                    if let Some(above) = grid.get(x + odx, y + ody) {
                        if matches!(above.mat, MaterialId::Air | MaterialId::Water) {
                            grid.set_mat(x + odx, y + ody, MaterialId::Oxygen);
                            break;
                        }
                    }
                }
            }

            // Slow reproduction into adjacent Water with 5×5 local density cap.
            if grid.rand_chance(1, 70) {
                let mut algae_count = 0u32;
                for oy in -2..=2 {
                    for ox in -2..=2 {
                        if grid.get(x + ox, y + oy).is_some_and(|c| c.mat == MaterialId::Algae) {
                            algae_count += 1;
                        }
                    }
                }
                if algae_count < 8 {
                    grid.set_mat(wx, wy, MaterialId::Algae);
                }
            }
        }
    }

    false
}

/// Bacteria (`Бактерии`): thrives at `15..=50°C` by consuming adjacent organic matter with a 5×5
/// density cap; goes dormant below `2°C`; sterilized (dies into Air/Smoke) at `temp >= 75°C` or on
/// contact with Acid / Alkali / Fire!
fn react_bacteria(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    // Thermal sterilization!
    if cell.temp >= 75 {
        let remnant = if grid.rand_chance(1, 3) {
            MaterialId::Smoke
        } else {
            MaterialId::Air
        };
        grid.set_mat(x, y, remnant);
        return true;
    }

    // Contact sterilization with Acid / Alkali / Fire / hot igniters.
    let mut food_pos: Option<(i32, i32)> = None;
    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        if matches!(
            n.mat,
            MaterialId::Acid
                | MaterialId::Alkali
                | MaterialId::Chlorine
                | MaterialId::Fire
                | MaterialId::Lava
                | MaterialId::Plasma
        ) {
            let remnant = if grid.rand_chance(1, 3) {
                MaterialId::Smoke
            } else {
                MaterialId::Air
            };
            grid.set_mat(x, y, remnant);
            return true;
        }
        if food_pos.is_none()
            && matches!(
                n.mat,
                MaterialId::Dirt
                    | MaterialId::Mud
                    | MaterialId::Honey
                    | MaterialId::Wood
                    | MaterialId::Plant
                    | MaterialId::Leaves
                    | MaterialId::Algae
                    | MaterialId::Yeast
            )
        {
            food_pos = Some((nx, ny));
        }
    }

    // Dormant in freezing temperatures.
    if cell.temp < 2 {
        return false;
    }

    // Thrive at 15..=50°C when adjacent to organic food.
    if cell.temp >= 15 && cell.temp <= 50 {
        if let Some((fx, fy)) = food_pos {
            grid.wake_pixel(x, y);
            if grid.rand_chance(1, 35) {
                let mut colony = 0u32;
                for oy in -2..=2 {
                    for ox in -2..=2 {
                        if grid.get(x + ox, y + oy).is_some_and(|c| c.mat == MaterialId::Bacteria) {
                            colony += 1;
                        }
                    }
                }
                if colony < 10 {
                    grid.set_mat(fx, fy, MaterialId::Bacteria);
                }
            }
        }
    }

    false
}

/// Yeast (`Дрожжи`): ferments in warm Water (`20..=48°C`) near Honey or Plant, emitting rising
/// Bubble + Methane! Dies if `temp >= 65°C`.
fn react_yeast(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    if cell.temp >= 65 {
        let dead = if grid.rand_bool() {
            MaterialId::Ash
        } else {
            MaterialId::Air
        };
        grid.set_mat(x, y, dead);
        return true;
    }

    let mut has_water = false;
    let mut sugar_pos: Option<(i32, i32)> = None;
    let mut has_catalyst = false;

    for (dx, dy) in DIRS8 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        if dx.abs() + dy.abs() == 1
            && matches!(
                n.mat,
                MaterialId::Acid | MaterialId::Chlorine | MaterialId::Fire
            )
        {
            grid.set_mat(x, y, MaterialId::Air);
            return true;
        }
        match n.mat {
            MaterialId::Water => has_water = true,
            MaterialId::Honey | MaterialId::Plant => {
                if sugar_pos.is_none() {
                    sugar_pos = Some((nx, ny));
                }
            }
            MaterialId::Catalyst => has_catalyst = true,
            _ => {}
        }
    }

    if cell.temp >= 20 && cell.temp <= 48 && has_water {
        if let Some((sx, sy)) = sugar_pos {
            grid.wake_pixel(x, y);
            let denom = if has_catalyst { 10 } else { 24 };
            if grid.rand_chance(1, denom) {
                for (odx, ody) in [(0, -1), (-1, -1), (1, -1)] {
                    if let Some(above) = grid.get(x + odx, y + ody) {
                        if matches!(above.mat, MaterialId::Air | MaterialId::Water) {
                            let gas = if grid.rand_chance(2, 3) {
                                MaterialId::Bubble
                            } else {
                                MaterialId::Methane
                            };
                            grid.set_mat(x + odx, y + ody, gas);
                            break;
                        }
                    }
                }
                if grid.rand_chance(1, 5) {
                    grid.set_mat(sx, sy, MaterialId::Bubble);
                }
            }
        }
    }

    false
}

fn react_explosive(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    let temp_thresh = match cell.mat {
        MaterialId::Nitro => 180,
        MaterialId::Methane => 750,
        _ => 260,
    };
    if cell.temp > temp_thresh {
        return ignite_cell(grid, x, y);
    }

    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if n.mat.is_hot_igniter() || (n.flags & FLAG_BURNING) != 0 {
                return ignite_cell(grid, x, y);
            }
        }
    }
    false
}

/// Metal (`Металл`): conducts electricity and slowly rusts (`1 in 220`) into `Rust` when touching
/// both `Water` and `Air`/`Oxygen`.
fn react_metal(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    let mut has_water = false;
    let mut has_air_or_o2 = false;
    for (dx, dy) in DIRS8 {
        if let Some(n) = grid.get(x + dx, y + dy) {
            if n.mat == MaterialId::Water {
                has_water = true;
            } else if matches!(n.mat, MaterialId::Air | MaterialId::Oxygen) {
                has_air_or_o2 = true;
            }
        }
    }
    if has_water && has_air_or_o2 {
        grid.wake_pixel(x, y);
        if grid.rand_chance(1, 220) {
            set_mat_with_temp(grid, x, y, MaterialId::Rust, cell.temp);
            return true;
        }
    }
    react_conductor(grid, x, y, cell)
}

/// Smother adjacent `Fire`, `Ember`, and `FLAG_BURNING` cells (shared by `Co2` and `Nitrogen`).
fn smother_adjacent_flames(grid: &mut WorldGrid, x: i32, y: i32) {
    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        if n.mat == MaterialId::Fire {
            let remnant = if grid.rand_bool() {
                MaterialId::Smoke
            } else {
                MaterialId::Air
            };
            grid.set_mat(nx, ny, remnant);
            grid.wake_pixel(x, y);
        } else if n.mat == MaterialId::Ember {
            grid.set_mat(nx, ny, MaterialId::Ash);
            grid.wake_pixel(x, y);
        } else if (n.flags & FLAG_BURNING) != 0 && n.mat != MaterialId::Napalm {
            if let Some(c) = grid.get_mut(nx, ny) {
                c.flags &= !FLAG_BURNING;
                c.life = 0;
                c.temp = c.temp.min(120);
            }
            grid.wake_pixel(nx, ny);
            grid.wake_pixel(x, y);
        }
    }
}

/// Carbon dioxide (`CO2`): smothers flames/embers/burning cells and is consumed by `Algae`/`Plant`
/// (with `Water` nearby) during photosynthesis to produce `Oxygen`.
fn react_co2(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    smother_adjacent_flames(grid, x, y);

    let mut photo_pos: Option<(i32, i32)> = None;
    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if matches!(n.mat, MaterialId::Algae | MaterialId::Plant) {
                photo_pos = Some((nx, ny));
                break;
            }
        }
    }

    if let Some((px, py)) = photo_pos {
        let has_water = DIRS8.iter().any(|&(dx, dy)| {
            grid.get(px + dx, py + dy)
                .is_some_and(|n| n.mat == MaterialId::Water)
                || grid
                    .get(x + dx, y + dy)
                    .is_some_and(|n| n.mat == MaterialId::Water)
        });
        if has_water {
            grid.wake_pixel(x, y);
            if grid.rand_chance(1, 16) {
                grid.set_mat(x, y, MaterialId::Oxygen);
                return true;
            }
        }
    }

    false
}

/// Nitrogen (`Азот`): inert atmospheric gas that smothers adjacent `Fire`, `Ember`, and burning cells.
fn react_nitrogen(grid: &mut WorldGrid, x: i32, y: i32) -> bool {
    smother_adjacent_flames(grid, x, y);
    false
}

/// Chlorine (`Хлор`): reacts exothermically with `Sodium` -> `Salt` (`+120°C`), reacts with
/// `Hydrogen` (under `Spark`/`Fire`/`Glowstone`/`temp > 120`) -> `Acid`, and kills microbes.
fn react_chlorine(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    let mut has_light_or_heat = cell.temp > 120;
    for (dx, dy) in DIRS8 {
        if let Some(n) = grid.get(x + dx, y + dy) {
            if matches!(
                n.mat,
                MaterialId::Spark
                    | MaterialId::Fire
                    | MaterialId::Glowstone
                    | MaterialId::Plasma
                    | MaterialId::Torch
                    | MaterialId::Lava
            ) {
                has_light_or_heat = true;
                break;
            }
        }
    }

    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Sodium => {
                let hot = cell.temp.max(n.temp).saturating_add(120).min(1200);
                set_mat_with_temp(grid, nx, ny, MaterialId::Salt, hot);
                if grid.rand_bool() {
                    set_mat_with_temp(grid, x, y, MaterialId::Salt, hot);
                } else {
                    set_mat_with_temp(grid, x, y, MaterialId::Air, hot);
                }
                return true;
            }
            MaterialId::Hydrogen => {
                if has_light_or_heat || n.temp > 120 {
                    let hot = cell.temp.max(n.temp).saturating_add(110).min(1200);
                    set_mat_with_temp(grid, x, y, MaterialId::Acid, hot);
                    set_mat_with_temp(grid, nx, ny, MaterialId::Air, hot);
                    return true;
                }
            }
            MaterialId::Bacteria | MaterialId::Yeast => {
                grid.set_mat(nx, ny, MaterialId::Air);
                grid.wake_pixel(x, y);
            }
            MaterialId::Mutant => {
                grid.set_mat(nx, ny, MaterialId::Smoke);
                grid.wake_pixel(x, y);
            }
            MaterialId::Algae => {
                grid.set_mat(nx, ny, MaterialId::Mud);
                grid.wake_pixel(x, y);
            }
            _ => {}
        }
    }
    false
}

/// Calcium Carbide (`Карбид`): hydrolysis with `Water` -> `Lime` + rising `Methane` (`+90°C`).
fn react_carbide(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if n.mat == MaterialId::Water {
                let hot = cell.temp.max(n.temp).saturating_add(90).min(600);
                set_mat_with_temp(grid, x, y, MaterialId::Lime, hot);
                set_mat_with_temp(grid, nx, ny, MaterialId::Methane, hot.min(180));
                return true;
            }
        }
    }
    false
}

/// Quicklime (`Известь`): exothermic slaking with `Water` (`+220°C`). If also touching `Sand` or
/// `Gravel`, hardens into `Concrete`; otherwise turns into hot `Mud`/`Water` + `Steam`.
fn react_lime(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    let mut water_pos: Option<(i32, i32, i16)> = None;
    let mut agg_pos: Option<(i32, i32)> = None;

    let start = (grid.rand_u8() as usize) & 3;
    for i in 0..4 {
        let (dx, dy) = DIRS4[(start + i) & 3];
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if n.mat == MaterialId::Water && water_pos.is_none() {
                water_pos = Some((nx, ny, n.temp));
            }
        }
    }

    let Some((wx, wy, wtemp)) = water_pos else {
        return false;
    };

    for (dx, dy) in DIRS8 {
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if matches!(n.mat, MaterialId::Sand | MaterialId::Gravel) {
                agg_pos = Some((nx, ny));
                break;
            }
        }
    }

    let hot = cell.temp.max(wtemp).saturating_add(220).min(900);
    if let Some((ax, ay)) = agg_pos {
        set_mat_with_temp(grid, x, y, MaterialId::Concrete, hot);
        set_mat_with_temp(grid, ax, ay, MaterialId::Concrete, hot);
        set_mat_with_temp(grid, wx, wy, MaterialId::Steam, hot.max(140));
    } else {
        let slurry = if grid.rand_bool() {
            MaterialId::Mud
        } else {
            MaterialId::Water
        };
        let slurry_temp = if slurry == MaterialId::Water {
            95
        } else {
            hot
        };
        set_mat_with_temp(grid, x, y, slurry, slurry_temp);
        set_mat_with_temp(grid, wx, wy, MaterialId::Steam, hot.max(150));
    }
    true
}

/// Returns `true` if `mat` is a non-opaque/non-rock neighbor that exposes a radioactive cell
/// (cave, reactor, fluid, fissile core, or living biomass). Buried ore surrounded purely by
/// solid Stone/Lead/Concrete/Dirt sleeps at 0% CPU.
#[inline]
fn is_radioactive_exposure_neighbor(mat: MaterialId) -> bool {
    matches!(
        mat,
        MaterialId::Air
            | MaterialId::Water
            | MaterialId::HeavyWater
            | MaterialId::Graphite
            | MaterialId::Uranium
            | MaterialId::Plutonium
            | MaterialId::Neutron
            | MaterialId::Mutant
            | MaterialId::NuclearWaste
            | MaterialId::Algae
            | MaterialId::Plant
            | MaterialId::Bacteria
            | MaterialId::Slime
            | MaterialId::Fungus
            | MaterialId::Yeast
            | MaterialId::Leaves
    )
}

/// Returns `true` if `mat` is biological matter that mutates into `Mutant` under ionizing radiation.
#[inline]
fn is_mutable_bio(mat: MaterialId) -> bool {
    matches!(
        mat,
        MaterialId::Plant
            | MaterialId::Algae
            | MaterialId::Bacteria
            | MaterialId::Slime
            | MaterialId::Fungus
            | MaterialId::Yeast
            | MaterialId::Leaves
    )
}

/// Spontaneous neutron emission and nearby bio-mutation for `Uranium` (1 in 95),
/// `Plutonium` (1 in 35), and `Radium` (1 in 260).
///
/// Only wakes and emits when touching at least one exposed neighbor so buried ore in solid rock
/// sleeps cleanly at 0% CPU.
fn react_radioactive(
    grid: &mut WorldGrid,
    x: i32,
    y: i32,
    cell: Cell,
    emit_denom: u32,
    is_conductor: bool,
) -> bool {
    let mut exposed = false;
    let mut bio_target: Option<(i32, i32)> = None;

    let start = (grid.rand_u8() as usize) % DIRS8.len();
    for i in 0..DIRS8.len() {
        let (dx, dy) = DIRS8[(start + i) % DIRS8.len()];
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if is_radioactive_exposure_neighbor(n.mat) {
                exposed = true;
            }
            if bio_target.is_none() && is_mutable_bio(n.mat) {
                bio_target = Some((nx, ny));
            }
        }
    }

    if exposed {
        grid.wake_pixel(x, y);

        if let Some((bx, by)) = bio_target {
            if grid.rand_chance(1, 12) {
                set_mat_with_temp(grid, bx, by, MaterialId::Mutant, 28);
            }
        }

        if grid.rand_chance(1, emit_denom) {
            let n_start = (grid.rand_u8() as usize) % DIRS8.len();
            for i in 0..DIRS8.len() {
                let (dx, dy) = DIRS8[(n_start + i) % DIRS8.len()];
                let nx = x + dx;
                let ny = y + dy;
                if let Some(n) = grid.get(nx, ny) {
                    if matches!(
                        n.mat,
                        MaterialId::Air | MaterialId::Water | MaterialId::HeavyWater
                    ) {
                        spawn_neutron(grid, nx, ny);
                        break;
                    }
                }
            }
        }
    }

    if is_conductor {
        react_conductor(grid, x, y, cell)
    } else {
        false
    }
}

/// Helper: spawn a glowing droplet of `NuclearWaste` into an adjacent `Air`/`Water` cell.
#[inline]
fn spawn_nuclear_waste_near(grid: &mut WorldGrid, cx: i32, cy: i32, temp: i16) {
    let start = (grid.rand_u8() as usize) % DIRS8.len();
    for i in 0..DIRS8.len() {
        let (dx, dy) = DIRS8[(start + i) % DIRS8.len()];
        let nx = cx + dx;
        let ny = cy + dy;
        if let Some(adj) = grid.get(nx, ny) {
            if matches!(adj.mat, MaterialId::Air | MaterialId::Water) {
                set_mat_with_temp(grid, nx, ny, MaterialId::NuclearWaste, temp);
                break;
            }
        }
    }
}

/// Fast/thermal `Neutron` interactions:
/// - `ControlRod` / `Lead` / `LiquidLead`: absorbs cleanly into `Air` (`+15°C` to absorber).
/// - `Mutant`: absorbs the neutron and bursts 2-3 new `Mutant` shoots into nearby Air/Water!
/// - `Plant` / `Algae` / `Bacteria` / `Slime` / `Fungus` / `Yeast` / `Leaves`: mutates into `Mutant`!
/// - `Water`: radiolysis (`1 in 12`) into `HeavyWater` or `Hydrogen` + `Oxygen` bubbles!
/// - `Graphite` / `HeavyWater`: moderates (`flags |= FLAG_ACTIVE`, slows/scatters slightly).
/// - `Uranium`: if moderated or `1 in 3` -> fission (`+450°C`, spawns 1-2 new `Neutron`s;
///   at `temp >= 850°C` `1 in 10` spawns `NuclearWaste`).
/// - `Plutonium`: supercritical fission (`+900°C`, spawns 2-3 new `Neutron`s; at `temp >= 850°C`
///   `1 in 10` spawns `NuclearWaste`; at `temp >= 1400°C` triggers nuclear blast with fallout).
fn react_neutron(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell) -> bool {
    grid.wake_pixel(x, y);

    // 1. Check neutron absorbers first so control rods and lead shielding reliably stop flux.
    for (dx, dy) in DIRS8 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        if matches!(
            n.mat,
            MaterialId::ControlRod | MaterialId::Lead | MaterialId::LiquidLead
        ) {
            if let Some(c) = grid.get_mut(nx, ny) {
                c.temp = c.temp.saturating_add(15).min(3000);
            }
            grid.wake_pixel(nx, ny);
            grid.set_mat(x, y, MaterialId::Air);
            return true;
        }
    }

    // 2. Check fissile cores, biological mutation targets, water radiolysis, and moderators.
    let start = (grid.rand_u8() as usize) % DIRS8.len();
    for i in 0..DIRS8.len() {
        let (dx, dy) = DIRS8[(start + i) % DIRS8.len()];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Uranium => {
                let moderated = (cell.flags & FLAG_ACTIVE) != 0;
                if moderated || grid.rand_chance(1, 3) {
                    let new_temp = n.temp.saturating_add(450).min(3000);
                    if let Some(c) = grid.get_mut(nx, ny) {
                        c.temp = new_temp;
                    }
                    grid.wake_pixel(nx, ny);
                    grid.set_mat(x, y, MaterialId::Air);

                    if new_temp >= 850 && grid.rand_chance(1, 10) {
                        spawn_nuclear_waste_near(grid, nx, ny, 140);
                    }

                    let to_spawn = if grid.rand_bool() { 2 } else { 1 };
                    let mut spawned = 0;
                    let s_start = (grid.rand_u8() as usize) % DIRS8.len();
                    for j in 0..DIRS8.len() {
                        if spawned >= to_spawn {
                            break;
                        }
                        let (sdx, sdy) = DIRS8[(s_start + j) % DIRS8.len()];
                        let sx = nx + sdx;
                        let sy = ny + sdy;
                        if let Some(adj) = grid.get(sx, sy) {
                            if matches!(
                                adj.mat,
                                MaterialId::Air | MaterialId::Water | MaterialId::HeavyWater
                            ) {
                                spawn_neutron(grid, sx, sy);
                                spawned += 1;
                            }
                        }
                    }
                    return true;
                }
            }
            MaterialId::Plutonium => {
                let new_temp = n.temp.saturating_add(900).min(3000);
                if let Some(c) = grid.get_mut(nx, ny) {
                    c.temp = new_temp;
                }
                grid.wake_pixel(nx, ny);
                grid.set_mat(x, y, MaterialId::Air);

                if new_temp >= 850 && grid.rand_chance(1, 10) {
                    spawn_nuclear_waste_near(grid, nx, ny, 160);
                }

                if new_temp >= 1400 {
                    queue_explosion(grid, nx, ny, 26, 215);
                }

                let to_spawn = if grid.rand_bool() { 3 } else { 2 };
                let mut spawned = 0;
                let s_start = (grid.rand_u8() as usize) % DIRS8.len();
                for j in 0..DIRS8.len() {
                    if spawned >= to_spawn {
                        break;
                    }
                    let (sdx, sdy) = DIRS8[(s_start + j) % DIRS8.len()];
                    let sx = nx + sdx;
                    let sy = ny + sdy;
                    if let Some(adj) = grid.get(sx, sy) {
                        if matches!(
                            adj.mat,
                            MaterialId::Air | MaterialId::Water | MaterialId::HeavyWater
                        ) {
                            spawn_neutron(grid, sx, sy);
                            spawned += 1;
                        }
                    }
                }
                return true;
            }
            MaterialId::Mutant => {
                // Mutant feeds on radiation: absorbs the neutron and bursts 2-3 new Mutant shoots!
                grid.set_mat(x, y, MaterialId::Air);
                let to_burst = if grid.rand_bool() { 3 } else { 2 };
                let mut spawned = 0;
                let s_start = (grid.rand_u8() as usize) % DIRS8.len();
                for j in 0..DIRS8.len() {
                    if spawned >= to_burst {
                        break;
                    }
                    let (sdx, sdy) = DIRS8[(s_start + j) % DIRS8.len()];
                    let sx = nx + sdx;
                    let sy = ny + sdy;
                    if let Some(adj) = grid.get(sx, sy) {
                        if matches!(adj.mat, MaterialId::Air | MaterialId::Water) {
                            set_mat_with_temp(grid, sx, sy, MaterialId::Mutant, 30);
                            spawned += 1;
                        }
                    }
                }
                return true;
            }
            mat if is_mutable_bio(mat) => {
                set_mat_with_temp(grid, nx, ny, MaterialId::Mutant, 28);
                grid.set_mat(x, y, MaterialId::Air);
                return true;
            }
            MaterialId::Water => {
                // Water radiolysis & Cherenkov: enrich into HeavyWater, or in cool water (< 90°C)
                // gently release non-exploding Hydrogen / Oxygen bubbles (never detonating hot reactors!).
                if grid.rand_chance(1, 12) {
                    if n.temp >= 90 || grid.rand_chance(3, 4) {
                        set_mat_with_temp(grid, nx, ny, MaterialId::HeavyWater, n.temp.max(25));
                    } else {
                        let gas = if grid.rand_bool() {
                            MaterialId::Hydrogen
                        } else {
                            MaterialId::Oxygen
                        };
                        set_mat_with_temp(grid, nx, ny, gas, 28);
                    }
                    break;
                }
            }
            MaterialId::Graphite | MaterialId::HeavyWater => {
                if (cell.flags & FLAG_ACTIVE) == 0 {
                    cell.flags |= FLAG_ACTIVE;
                    let mut vx = cell.vx.clamp(-1, 1);
                    let mut vy = cell.vy.clamp(-1, 1);
                    if grid.rand_chance(1, 3) {
                        vx = (grid.rand_u8() % 3) as i8 - 1;
                        vy = (grid.rand_u8() % 3) as i8 - 1;
                    }
                    if vx == 0 && vy == 0 {
                        vx = if grid.rand_bool() { 1 } else { -1 };
                    }
                    cell.vx = vx;
                    cell.vy = vy;
                    if let Some(c) = grid.get_mut(x, y) {
                        c.flags = cell.flags;
                        c.vx = cell.vx;
                        c.vy = cell.vy;
                    }
                }
            }
            _ => {}
        }
    }

    false
}

/// Nuclear Waste (`Отходы`): glowing hot radioactive liquid (`>= 85°C`) that corrodes or mutates
/// adjacent organic matter into `Mutant` and emits occasional `Neutron`s (`1 in 180`) when exposed.
fn react_nuclear_waste(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    if cell.temp < 85 {
        if let Some(c) = grid.get_mut(x, y) {
            c.temp = 85;
        }
    }

    let mut exposed = false;
    let start = (grid.rand_u8() as usize) % DIRS8.len();
    for i in 0..DIRS8.len() {
        let (dx, dy) = DIRS8[(start + i) % DIRS8.len()];
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        if is_radioactive_exposure_neighbor(n.mat) {
            exposed = true;
        }
        if is_mutable_bio(n.mat) {
            grid.wake_pixel(x, y);
            if grid.rand_chance(1, 14) {
                if grid.rand_chance(3, 5) {
                    set_mat_with_temp(grid, nx, ny, MaterialId::Mutant, 30);
                } else {
                    grid.set_mat(nx, ny, MaterialId::Smoke);
                }
            }
        } else if matches!(n.mat, MaterialId::Wood | MaterialId::Grass) {
            grid.wake_pixel(x, y);
            if grid.rand_chance(1, 18) {
                if grid.rand_chance(2, 5) {
                    set_mat_with_temp(grid, nx, ny, MaterialId::Mutant, 30);
                } else {
                    let remnant = if grid.rand_bool() {
                        MaterialId::Smoke
                    } else {
                        MaterialId::Ash
                    };
                    grid.set_mat(nx, ny, remnant);
                }
            }
        }
    }

    if exposed {
        grid.wake_pixel(x, y);
        if grid.rand_chance(1, 180) {
            let n_start = (grid.rand_u8() as usize) % DIRS8.len();
            for i in 0..DIRS8.len() {
                let (dx, dy) = DIRS8[(n_start + i) % DIRS8.len()];
                let nx = x + dx;
                let ny = y + dy;
                if let Some(n) = grid.get(nx, ny) {
                    if matches!(
                        n.mat,
                        MaterialId::Air | MaterialId::Water | MaterialId::HeavyWater
                    ) {
                        spawn_neutron(grid, nx, ny);
                        break;
                    }
                }
            }
        }
    }

    false
}

/// Bioluminescent `Mutant` (`Мутант`):
/// - Easily killed/burned by `Fire`, `Lava`, `Acid`, or `Chlorine`.
/// - Slowly crawls/grows into adjacent organic matter (`Wood`, `Dirt`, `Grass`, `Plant`, `Leaves`,
///   `Algae`, `Bacteria`, `Slime`, `Fungus`, `Water`) with a local 5x5 density cap (`< 9`) so it
///   forms glowing alien hives without lagging the world.
fn react_mutant(grid: &mut WorldGrid, x: i32, y: i32, cell: Cell) -> bool {
    if cell.temp >= 220 {
        grid.set_mat(x, y, MaterialId::Ash);
        return true;
    }

    // 1. Vulnerable to Fire, Lava, Acid, and Chlorine!
    for (dx, dy) in DIRS4 {
        let nx = x + dx;
        let ny = y + dy;
        let Some(n) = grid.get(nx, ny) else {
            continue;
        };
        match n.mat {
            MaterialId::Fire | MaterialId::Lava => {
                if !ignite_cell(grid, x, y) {
                    grid.set_mat(x, y, MaterialId::Fire);
                }
                return true;
            }
            MaterialId::Acid | MaterialId::Chlorine => {
                grid.set_mat(x, y, MaterialId::Smoke);
                return true;
            }
            _ => {}
        }
    }

    // 2. Look for adjacent organic food to slowly grow into.
    let mut food_target: Option<(i32, i32)> = None;
    let start = (grid.rand_u8() as usize) % DIRS8.len();
    for i in 0..DIRS8.len() {
        let (dx, dy) = DIRS8[(start + i) % DIRS8.len()];
        let nx = x + dx;
        let ny = y + dy;
        if let Some(n) = grid.get(nx, ny) {
            if matches!(
                n.mat,
                MaterialId::Wood
                    | MaterialId::Dirt
                    | MaterialId::Grass
                    | MaterialId::Plant
                    | MaterialId::Leaves
                    | MaterialId::Algae
                    | MaterialId::Bacteria
                    | MaterialId::Slime
                    | MaterialId::Fungus
                    | MaterialId::Water
            ) {
                food_target = Some((nx, ny));
                break;
            }
        }
    }

    if let Some((fx, fy)) = food_target {
        // Local 5x5 density cap (< 9) so hives stay organic and fast.
        let mut local_mutants = 0u8;
        for dy in -2..=2 {
            for dx in -2..=2 {
                if grid
                    .get(x + dx, y + dy)
                    .is_some_and(|c| c.mat == MaterialId::Mutant)
                {
                    local_mutants += 1;
                }
            }
        }
        if local_mutants < 9 {
            grid.wake_pixel(x, y);
            if grid.rand_chance(1, 36) {
                set_mat_with_temp(grid, fx, fy, MaterialId::Mutant, 28);
            }
        }
    }

    false
}
