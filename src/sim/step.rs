//! Falling-sand cellular automata simulation stepper (powders, liquids, gases, solids)
//! operating on the infinite streaming chunked `WorldGrid`.

use super::grid::{
    world_to_chunk, Cell, WorldGrid, CHUNK_SIZE, CHUNK_SIZE_I32, FLAG_FREE_FALL, SIM_RADIUS_X,
    SIM_RADIUS_Y,
};
use super::material::{MaterialId, Phase};
use super::reactions;

/// Advance the active simulation window centered around `(center_x, center_y)` by one tick.
pub fn step_simulation(grid: &mut WorldGrid, center_x: i32, center_y: i32) {
    let ((ccx, ccy), _, _) = world_to_chunk(center_x, center_y);
    let min_cx = ccx - SIM_RADIUS_X;
    let max_cx = ccx + SIM_RADIUS_X;
    let min_cy = ccy - SIM_RADIUS_Y;
    let max_cy = ccy + SIM_RADIUS_Y;

    grid.prepare_chunks_in_window(min_cx, max_cx, min_cy, max_cy);
    grid.tick = grid.tick.wrapping_add(1);
    reactions::process_explosions(grid);

    // Real per-pixel thermal conduction pass on active chunks only.
    step_thermal_diffusion(grid, min_cx, max_cx, min_cy, max_cy);

    let tick_bit = grid.tick_stamp();
    let reverse_chunks_x = (grid.tick & 1) == 1;
    let num_cx = (max_cx - min_cx + 1) as usize;

    // Iterate chunks bottom-to-top (max_cy down to min_cy) for natural falling physics.
    for cy in (min_cy..=max_cy).rev() {
        for cx_i in 0..num_cx {
            let cx = if reverse_chunks_x {
                max_cx - cx_i as i32
            } else {
                min_cx + cx_i as i32
            };

            if !grid.is_chunk_active(cx, cy) {
                continue;
            }

            let x_start = cx * CHUNK_SIZE_I32;
            let y_start = cy * CHUNK_SIZE_I32;

            for ly in (0..CHUNK_SIZE).rev() {
                let wy = y_start + ly as i32;
                // Alternate row scan direction per row & tick to eliminate horizontal bias.
                let reverse_row = ((wy as u64).wrapping_add(grid.tick) & 1) == 1;

                for lx_i in 0..CHUNK_SIZE {
                    let lx = if reverse_row {
                        CHUNK_SIZE - 1 - lx_i
                    } else {
                        lx_i
                    };
                    let wx = x_start + lx as i32;

                    let Some(cell) = grid.get(wx, wy) else {
                        continue;
                    };
                    if cell.mat == MaterialId::Air || cell.updated_tick == tick_bit {
                        continue;
                    }

                    // Run chemical / thermal / electrical reactions first.
                    if reactions::apply_reactions_for_cell(grid, wx, wy) {
                        continue;
                    }

                    // Re-read cell in case reactions mutated flags/life/temp.
                    let Some(cell) = grid.get(wx, wy) else {
                        continue;
                    };
                    if cell.mat == MaterialId::Air || cell.updated_tick == tick_bit {
                        continue;
                    }

                    match cell.mat.props().phase {
                        Phase::Empty | Phase::Solid => {}
                        Phase::Powder => step_powder(grid, wx, wy, cell, tick_bit),
                        Phase::Liquid => step_liquid(grid, wx, wy, cell, tick_bit),
                        Phase::Gas => step_gas(grid, wx, wy, cell, tick_bit),
                    }
                }
            }
        }
    }
}

#[inline]
fn exchange_heat_cells(c1: &mut Cell, c2: &mut Cell) -> bool {
    let t1 = c1.temp as i32;
    let t2 = c2.temp as i32;
    let diff = t2 - t1;
    if diff.abs() < 4 {
        return false;
    }
    let p1 = c1.mat.props();
    let p2 = c2.mat.props();
    let k = p1.thermal_conductivity.min(p2.thermal_conductivity) as i32;
    if k <= 0 {
        return false;
    }
    let flow = (diff * k) / 130;
    if flow == 0 {
        return false;
    }
    let half = (diff.abs() / 2).max(1);
    let d1 = (flow * 32 / (p1.heat_capacity as i32).max(1)).clamp(-half, half);
    let d2 = (flow * 32 / (p2.heat_capacity as i32).max(1)).clamp(-half, half);
    if d1 != 0 {
        c1.temp = (t1 + d1).clamp(-200, 3000) as i16;
    }
    if d2 != 0 {
        c2.temp = (t2 - d2).clamp(-200, 3000) as i16;
    }
    d1.abs() >= 2 || d2.abs() >= 2
}

#[inline]
fn maintain_thermal_source(c: &mut Cell) {
    match c.mat {
        MaterialId::Lava => {
            if c.temp > 600 && c.temp < 1100 {
                let delta = ((1150 - c.temp as i32) / 10).max(1);
                c.temp = (c.temp as i32 + delta).min(1150) as i16;
            }
        }
        MaterialId::Fire => {
            if c.temp < 680 {
                c.temp = 680;
            }
        }
        MaterialId::Torch => {
            if c.temp < 520 {
                c.temp = 520;
            }
        }
        MaterialId::Permafrost => {
            if c.temp > -120 {
                c.temp = -120;
            }
        }
        MaterialId::Cryo => {
            if c.temp > -170 {
                c.temp = -170;
            }
        }
        MaterialId::Air => {
            let d = 20 - c.temp as i32;
            if d.abs() >= 2 {
                let step = d / 16;
                let delta = if step != 0 { step } else { d.signum() };
                c.temp = (c.temp as i32 + delta) as i16;
            }
        }
        _ => {}
    }
}

#[inline]
fn exchange_heat_world(grid: &mut WorldGrid, x1: i32, y1: i32, x2: i32, y2: i32) {
    let (Some(mut c1), Some(mut c2)) = (grid.get(x1, y1), grid.get(x2, y2)) else {
        return;
    };
    let old_t1 = c1.temp;
    let old_t2 = c2.temp;
    let woke = exchange_heat_cells(&mut c1, &mut c2);
    if c1.temp != old_t1 {
        if let Some(m) = grid.get_mut(x1, y1) {
            m.temp = c1.temp;
        }
    }
    if c2.temp != old_t2 {
        if let Some(m) = grid.get_mut(x2, y2) {
            m.temp = c2.temp;
        }
    }
    if woke {
        grid.wake_pixel(x1, y1);
        grid.wake_pixel(x2, y2);
    }
}

/// Fast integer-only 4-connected thermal diffusion pass on active chunks in the simulation window.
/// Exchanges heat between each cell and its RIGHT `(wx + 1, wy)` and BOTTOM `(wx, wy + 1)`
/// neighbors so every pair is processed once with zero duplication.
fn step_thermal_diffusion(
    grid: &mut WorldGrid,
    min_cx: i32,
    max_cx: i32,
    min_cy: i32,
    max_cy: i32,
) {
    for cy in min_cy..=max_cy {
        for cx in min_cx..=max_cx {
            if !grid.is_chunk_active(cx, cy) {
                continue;
            }

            let mut wake_l = false;
            let mut wake_r = false;
            let mut wake_t = false;
            let mut wake_b = false;

            if let Some(ch) = grid.chunks.get_mut(&(cx, cy)) {
                let mut woke_self = false;
                for ly in 0..CHUNK_SIZE {
                    let row = ly * CHUNK_SIZE;
                    let near_t = ly <= 2;
                    let near_b = ly >= CHUNK_SIZE - 3;

                    for lx in 0..CHUNK_SIZE {
                        let idx = row + lx;
                        maintain_thermal_source(&mut ch.cells[idx]);

                        let mut pixel_woke = false;
                        if lx + 1 < CHUNK_SIZE {
                            let (left, right) = ch.cells.split_at_mut(idx + 1);
                            if exchange_heat_cells(&mut left[idx], &mut right[0]) {
                                pixel_woke = true;
                            }
                        }
                        if ly + 1 < CHUNK_SIZE {
                            let (top, bottom) = ch.cells.split_at_mut(idx + CHUNK_SIZE);
                            if exchange_heat_cells(&mut top[idx], &mut bottom[0]) {
                                pixel_woke = true;
                            }
                        }

                        if pixel_woke {
                            woke_self = true;
                            if lx <= 2 {
                                wake_l = true;
                            } else if lx >= CHUNK_SIZE - 3 {
                                wake_r = true;
                            }
                            if near_t {
                                wake_t = true;
                            } else if near_b {
                                wake_b = true;
                            }
                        }
                    }
                }
                if woke_self {
                    ch.active_next = true;
                }
            }

            if wake_l {
                grid.wake_chunk(cx - 1, cy);
            }
            if wake_r {
                grid.wake_chunk(cx + 1, cy);
            }
            if wake_t {
                grid.wake_chunk(cx, cy - 1);
            }
            if wake_b {
                grid.wake_chunk(cx, cy + 1);
            }

            // Cross-chunk right boundary (lx == CHUNK_SIZE - 1) and bottom boundary (ly == CHUNK_SIZE - 1).
            let x_start = cx * CHUNK_SIZE_I32;
            let y_start = cy * CHUNK_SIZE_I32;
            let right_x = x_start + CHUNK_SIZE_I32 - 1;
            for ly in 0..CHUNK_SIZE_I32 {
                let wy = y_start + ly;
                exchange_heat_world(grid, right_x, wy, right_x + 1, wy);
            }
            let bottom_y = y_start + CHUNK_SIZE_I32 - 1;
            for lx in 0..CHUNK_SIZE_I32 {
                let wx = x_start + lx;
                exchange_heat_world(grid, wx, bottom_y, wx, bottom_y + 1);
            }
        }
    }
}

#[inline]
fn can_powder_displace(self_density: i16, target: Cell) -> bool {
    match target.mat.props().phase {
        Phase::Empty | Phase::Gas => true,
        // Powders only sink into liquids if strictly denser (e.g. Sand floats on Mercury!).
        Phase::Liquid => target.mat.props().density < self_density,
        Phase::Solid | Phase::Powder => false,
    }
}

#[inline]
fn can_liquid_displace(self_density: i16, target: Cell) -> bool {
    match target.mat.props().phase {
        Phase::Empty | Phase::Gas => true,
        Phase::Liquid => target.mat.props().density < self_density,
        Phase::Solid | Phase::Powder => false,
    }
}

#[inline]
fn can_gas_displace(self_density: i16, target: Cell) -> bool {
    match target.mat.props().phase {
        Phase::Empty => true,
        Phase::Gas => target.mat.props().density > self_density,
        Phase::Solid | Phase::Powder | Phase::Liquid => false,
    }
}

/// Wake adjacent powder pixels into free-fall for realistic avalanches and settling piles.
#[inline]
fn wake_adjacent_powders(grid: &mut WorldGrid, x: i32, y: i32) {
    for dx in [-1, 1] {
        let nx = x + dx;
        if let Some(c) = grid.get(nx, y) {
            if c.mat.is_powder() && (c.flags & FLAG_FREE_FALL) == 0 && grid.rand_chance(1, 2) {
                if let Some(m) = grid.get_mut(nx, y) {
                    m.flags |= FLAG_FREE_FALL;
                }
                grid.wake_pixel(nx, y);
            }
        }
    }
}

fn step_powder(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell, tick_bit: u8) {
    let self_density = cell.mat.props().density;

    // Snow falls gently with slight horizontal flutter.
    if cell.mat == MaterialId::Snow {
        if grid.rand_chance(1, 3) {
            let dir = if grid.rand_bool() { -1 } else { 1 };
            if let Some(side) = grid.get(x + dir, y) {
                if side.mat == MaterialId::Air {
                    grid.swap(x, y, x + dir, y);
                    return;
                }
            }
            grid.wake_pixel(x, y);
            return;
        }
    }

    // Ballistic / launched powder velocity (e.g. from explosions or Bouncy trampolines).
    if cell.vx != 0 || cell.vy < 0 {
        let steps = cell.vx.unsigned_abs().max(cell.vy.unsigned_abs()).clamp(1, 4) as i32;
        let mut cx = x;
        let mut cy = y;
        let mut hit_x = false;
        let mut hit_y = false;

        for _ in 0..steps {
            let step_x = cell.vx.signum() as i32;
            let step_y = cell.vy.signum() as i32;
            let nx = cx + step_x;
            let ny = cy + step_y;

            if let Some(target) = grid.get(nx, ny) {
                if can_powder_displace(self_density, target) {
                    grid.swap(cx, cy, nx, ny);
                    cx = nx;
                    cy = ny;
                    continue;
                }
            }

            if step_x != 0 {
                if let Some(target) = grid.get(cx + step_x, cy) {
                    if can_powder_displace(self_density, target) {
                        grid.swap(cx, cy, cx + step_x, cy);
                        cx += step_x;
                        hit_y = true;
                        continue;
                    }
                }
                hit_x = true;
            }
            if step_y != 0 {
                if let Some(target) = grid.get(cx, cy + step_y) {
                    if can_powder_displace(self_density, target) {
                        grid.swap(cx, cy, cx, cy + step_y);
                        cy += step_y;
                        hit_x = true;
                        continue;
                    }
                }
                hit_y = true;
            }
            break;
        }

        if hit_x {
            cell.vx = 0;
        } else if grid.rand_bool() {
            cell.vx -= cell.vx.signum();
        }

        if hit_y {
            cell.vy = 0;
        } else {
            cell.vy = (cell.vy as i16 + 1).min(5) as i8;
        }

        if let Some(c) = grid.get_mut(cx, cy) {
            c.vx = cell.vx;
            c.vy = cell.vy;
            c.flags |= FLAG_FREE_FALL;
            c.updated_tick = tick_bit;
        }
        grid.wake_pixel(cx, cy);
        return;
    }

    // 1. Try falling straight down (with gravity acceleration through Air).
    if let Some(below) = grid.get(x, y + 1) {
        // Bouncy trampoline block: launch falling powders back upward!
        if below.mat == MaterialId::Bouncy
            && (cell.vy >= 1 || (cell.flags & FLAG_FREE_FALL) != 0)
        {
            let bounce_vx = (grid.rand_u8() % 3) as i8 - 1;
            if let Some(c) = grid.get_mut(x, y) {
                c.vx = bounce_vx;
                c.vy = -4;
                c.flags |= FLAG_FREE_FALL;
                c.updated_tick = tick_bit;
            }
            grid.wake_pixel(x, y);
            return;
        }

        if can_powder_displace(self_density, below) {
            if below.mat == MaterialId::Air {
                let max_fall = if cell.mat == MaterialId::Snow {
                    1
                } else {
                    cell.vy = (cell.vy + 1).min(4);
                    cell.vy.max(1) as i32
                };

                let mut dest_y = y + 1;
                for step in 2..=max_fall {
                    if let Some(next) = grid.get(x, y + step) {
                        if next.mat == MaterialId::Air {
                            dest_y = y + step;
                        } else {
                            break;
                        }
                    } else {
                        break;
                    }
                }

                cell.flags |= FLAG_FREE_FALL;
                if let Some(c) = grid.get_mut(x, y) {
                    c.vy = cell.vy;
                    c.flags = cell.flags;
                }
                grid.swap(x, y, x, dest_y);
                wake_adjacent_powders(grid, x, y);
                return;
            } else {
                // Sinking through a gas or lighter liquid (slower descent).
                cell.vy = 1;
                cell.flags |= FLAG_FREE_FALL;
                if let Some(c) = grid.get_mut(x, y) {
                    c.vy = 1;
                    c.flags = cell.flags;
                }
                grid.swap(x, y, x, y + 1);
                wake_adjacent_powders(grid, x, y);
                return;
            }
        }
    }

    // 2. Blocked directly below: try inertial down-left / down-right sliding.
    let first_dir = if grid.rand_bool() { -1 } else { 1 };
    for dir in [first_dir, -first_dir] {
        let nx = x + dir;
        let ny = y + 1;
        if let Some(diag) = grid.get(nx, ny) {
            if can_powder_displace(self_density, diag) {
                cell.vy = 1;
                cell.flags |= FLAG_FREE_FALL;
                if let Some(c) = grid.get_mut(x, y) {
                    c.vy = 1;
                    c.flags = cell.flags;
                }
                grid.swap(x, y, nx, ny);
                wake_adjacent_powders(grid, x, y);
                return;
            }
        }
    }

    // 3. Settled on a surface: clear free-fall momentum.
    if (cell.flags & FLAG_FREE_FALL) != 0 || cell.vy != 0 || cell.vx != 0 {
        if let Some(c) = grid.get_mut(x, y) {
            c.flags &= !FLAG_FREE_FALL;
            c.vx = 0;
            c.vy = 0;
        }
    }
}

fn step_liquid(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell, _tick_bit: u8) {
    let props = cell.mat.props();
    let self_density = props.density;

    // Napalm clings slightly to adjacent solids while burning.
    if cell.mat == MaterialId::Napalm {
        let touching_solid = [(-1, 0), (1, 0), (0, -1)]
            .iter()
            .any(|&(dx, dy)| grid.get(x + dx, y + dy).is_some_and(|n| n.mat.is_solid()));
        if touching_solid && grid.rand_chance(1, 2) {
            return;
        }
    }

    // 1. Try falling straight down (through Air, Gas, or less-dense Liquid).
    if let Some(below) = grid.get(x, y + 1) {
        if can_liquid_displace(self_density, below) {
            if below.mat == MaterialId::Air {
                cell.vy = (cell.vy + 1).min(4);
                let mut dest_y = y + 1;
                for step in 2..=(cell.vy as i32) {
                    if let Some(next) = grid.get(x, y + step) {
                        if next.mat == MaterialId::Air {
                            dest_y = y + step;
                        } else {
                            break;
                        }
                    } else {
                        break;
                    }
                }
                if let Some(c) = grid.get_mut(x, y) {
                    c.vy = cell.vy;
                }
                grid.swap(x, y, x, dest_y);
                return;
            } else {
                // Density swap with lighter liquid or rising gas!
                if let Some(c) = grid.get_mut(x, y) {
                    c.vy = 1;
                }
                grid.swap(x, y, x, y + 1);
                return;
            }
        } else if cell.mat == MaterialId::Nitro
            && cell.vy >= 3
            && (below.mat.is_solid() || below.mat.is_powder())
        {
            // Nitroglycerin detonates on hard impact!
            reactions::ignite_cell(grid, x, y);
            return;
        }
    }

    // 2. Try down-left / down-right diagonal flow.
    let first_dir = if cell.vx != 0 {
        cell.vx.signum() as i32
    } else if grid.rand_bool() {
        -1
    } else {
        1
    };

    for dir in [first_dir, -first_dir] {
        let nx = x + dir;
        let ny = y + 1;
        if let Some(diag) = grid.get(nx, ny) {
            if can_liquid_displace(self_density, diag) {
                if let Some(c) = grid.get_mut(x, y) {
                    c.vx = dir as i8;
                    c.vy = 1;
                }
                grid.swap(x, y, nx, ny);
                return;
            }
        }
    }

    // Viscous liquids (Slime & Honey) only flow horizontally ~1 in 2 ticks.
    if matches!(cell.mat, MaterialId::Slime | MaterialId::Honey) && grid.rand_bool() {
        grid.wake_pixel(x, y);
        return;
    }

    // 3. Horizontal dispersion up to `props.dispersion` pixels.
    let dispersion = props.dispersion.max(1) as i32;
    for dir in [first_dir, -first_dir] {
        let mut best_x = x;
        for step in 1..=dispersion {
            let nx = x + dir * step;
            let Some(side) = grid.get(nx, y) else {
                break;
            };
            let phase = side.mat.props().phase;
            if matches!(phase, Phase::Empty | Phase::Gas) {
                best_x = nx;
                // Stop scanning further if we found a drop-off so liquid pours over ledges.
                if let Some(under) = grid.get(nx, y + 1) {
                    if can_liquid_displace(self_density, under) {
                        break;
                    }
                }
            } else {
                break;
            }
        }

        if best_x != x {
            if let Some(c) = grid.get_mut(x, y) {
                c.vx = dir as i8;
                c.vy = 0;
            }
            grid.swap(x, y, best_x, y);
            return;
        }
    }

    // Trapped on both sides: reset horizontal flow preference.
    if cell.vx != 0 || cell.vy != 0 {
        if let Some(c) = grid.get_mut(x, y) {
            c.vx = 0;
            c.vy = 0;
        }
    }
}

fn step_gas(grid: &mut WorldGrid, x: i32, y: i32, mut cell: Cell, _tick_bit: u8) {
    let mat = cell.mat;
    let props = mat.props();

    // 1. Lifetime decay, condensation, and dissipation.
    match mat {
        MaterialId::Fire => {
            let decay = 1 + (grid.rand_u8() as u16 & 1);
            if cell.life <= decay {
                let remnant = if grid.rand_chance(1, 3) {
                    MaterialId::Smoke
                } else {
                    MaterialId::Air
                };
                grid.set_mat(x, y, remnant);
                return;
            }
            cell.life -= decay;
        }
        MaterialId::Smoke => {
            if cell.life <= 1 {
                grid.set_mat(x, y, MaterialId::Air);
                return;
            }
            cell.life -= 1;
        }
        MaterialId::Steam => {
            cell.life = cell.life.saturating_sub(1);
            if cell.life == 0 && cell.temp < 95 {
                let condensed = if grid.rand_chance(2, 3) {
                    MaterialId::Water
                } else {
                    MaterialId::Air
                };
                grid.set_mat(x, y, condensed);
                if condensed == MaterialId::Water {
                    if let Some(c) = grid.get_mut(x, y) {
                        c.temp = 70;
                    }
                }
                return;
            }

            // Condense back into Water if cooled against a ceiling after rising.
            let hit_ceiling = grid.is_solid_at(x, y - 1);
            if hit_ceiling && cell.life < 140 && cell.temp < 110 && grid.rand_chance(1, 18) {
                grid.set_mat(x, y, MaterialId::Water);
                if let Some(c) = grid.get_mut(x, y) {
                    c.temp = 70;
                }
                return;
            }
        }
        MaterialId::Spark => {
            if cell.life <= 1 {
                grid.set_mat(x, y, MaterialId::Air);
                return;
            }
            cell.life -= 1;
        }
        MaterialId::Bubble => {
            if cell.life <= 1 {
                grid.set_mat(x, y, MaterialId::Air);
                return;
            }
            cell.life -= 1;
            // Pop if touching any solid!
            for (dx, dy) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
                if grid.get(x + dx, y + dy).is_some_and(|n| n.mat.is_solid()) {
                    grid.set_mat(x, y, MaterialId::Air);
                    return;
                }
            }
        }
        MaterialId::Plasma | MaterialId::Methane | MaterialId::Hydrogen | MaterialId::Oxygen => {
            // Plasma lifetime is managed in react_plasma; Methane, Hydrogen & Oxygen are persistent.
        }
        _ => {}
    }

    if mat != MaterialId::Plasma {
        if let Some(c) = grid.get_mut(x, y) {
            c.life = cell.life;
        }
    }

    // Keep decaying gases awake until they dissipate/condense.
    if !matches!(
        mat,
        MaterialId::Methane | MaterialId::Hydrogen | MaterialId::Oxygen
    ) {
        grid.wake_pixel(x, y);
    }

    // 2. Spark & Plasma arc rapidly in erratic directions through Air.
    if matches!(mat, MaterialId::Spark | MaterialId::Plasma) {
        // Spark bounces upward off Bouncy blocks!
        if mat == MaterialId::Spark
            && grid.get(x, y + 1).is_some_and(|n| n.mat == MaterialId::Bouncy)
        {
            if grid.get(x, y - 2).is_some_and(|t| t.mat == MaterialId::Air) {
                grid.swap(x, y, x, y - 2);
                return;
            }
        }
        let dx = (grid.rand_u8() % 5) as i32 - 2;
        let dy = (grid.rand_u8() % 5) as i32 - 2;
        if dx != 0 || dy != 0 {
            if let Some(target) = grid.get(x + dx, y + dy) {
                if target.mat == MaterialId::Air {
                    grid.swap(x, y, x + dx, y + dy);
                    return;
                }
            }
        }
        return;
    }

    // 3. Bubble floats gently upward through Air and Water with slight wobble.
    if mat == MaterialId::Bubble {
        if grid.rand_bool() {
            return;
        }
        let wobble = (grid.rand_u8() % 3) as i32 - 1;
        for (dx, dy) in [(wobble, -1), (0, -1), (-wobble, -1)] {
            if let Some(target) = grid.get(x + dx, y + dy) {
                if matches!(target.mat, MaterialId::Air | MaterialId::Water) {
                    grid.swap(x, y, x + dx, y + dy);
                    return;
                }
            }
        }
        return;
    }

    // 4. Buoyant upward rise with organic turbulence.
    let self_density = props.density;
    let first_dir = if grid.rand_bool() { -1 } else { 1 };

    // Hydrogen is ultra-light and can rise 2px per tick when unobstructed.
    if mat == MaterialId::Hydrogen {
        if let (Some(t1), Some(t2)) = (grid.get(x, y - 1), grid.get(x, y - 2)) {
            if can_gas_displace(self_density, t1) && can_gas_displace(self_density, t2) {
                grid.swap(x, y, x, y - 2);
                return;
            }
        }
    }

    // Add slight turbulence so plumes billow instead of forming rigid needles.
    let rise_order: [(i32, i32); 3] = if grid.rand_chance(2, 3) {
        [(0, -1), (first_dir, -1), (-first_dir, -1)]
    } else {
        [(first_dir, -1), (0, -1), (-first_dir, -1)]
    };

    for (dx, dy) in rise_order {
        let nx = x + dx;
        let ny = y + dy;
        if let Some(target) = grid.get(nx, ny) {
            if can_gas_displace(self_density, target) {
                grid.swap(x, y, nx, ny);
                return;
            }
        }
    }

    // 5. Blocked above: drift horizontally along ceilings.
    let spread = props.dispersion.max(1) as i32;
    for dir in [first_dir, -first_dir] {
        let mut best_x = x;
        for step in 1..=spread {
            let nx = x + dir * step;
            if let Some(side) = grid.get(nx, y) {
                if can_gas_displace(self_density, side) {
                    best_x = nx;
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        if best_x != x {
            grid.swap(x, y, best_x, y);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::grid::{Chunk, FLAG_BURNING};

    /// Create a test `WorldGrid` with empty chunks pre-allocated in `[-2..=4, -2..=4]`
    /// so particles can fall, rise, and explode freely across chunk boundaries.
    fn test_grid(seed: u64) -> WorldGrid {
        let mut grid = WorldGrid::new(seed);
        for cy in -2..=4 {
            for cx in -2..=4 {
                grid.chunks.insert((cx, cy), Chunk::new_empty());
            }
        }
        grid
    }

    fn place(grid: &mut WorldGrid, x: i32, y: i32, mat: MaterialId) {
        let var = grid.rand_u8();
        grid.set_or_create(x, y, Cell::new(mat, var));
    }

    fn run_ticks(grid: &mut WorldGrid, ticks: usize) {
        for _ in 0..ticks {
            step_simulation(grid, 0, 0);
        }
    }

    fn count_material_in_rect(
        grid: &WorldGrid,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        mat: MaterialId,
    ) -> usize {
        let mut count = 0;
        for y in y0..=y1 {
            for x in x0..=x1 {
                if let Some(c) = grid.get(x, y) {
                    if c.mat == mat {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    #[test]
    fn sand_falls_under_gravity_and_piles_up() {
        let mut grid = test_grid(42);
        // Stone floor at y = 100.
        for x in 80..=120 {
            place(&mut grid, x, 100, MaterialId::Stone);
        }
        // Drop a column of Sand above the floor.
        for y in 70..80 {
            place(&mut grid, 100, y, MaterialId::Sand);
        }

        run_ticks(&mut grid, 80);

        // Original drop positions should now be empty.
        assert_eq!(
            count_material_in_rect(&grid, 100, 70, 100, 79, MaterialId::Sand),
            0,
            "sand should have fallen from its starting column"
        );
        // All 10 sand grains should have settled into a pile resting on y = 99..90.
        let settled = count_material_in_rect(&grid, 85, 90, 115, 99, MaterialId::Sand);
        assert_eq!(settled, 10, "all sand grains should settle on the floor");
        // Pile should have spread wider than 1 pixel (diagonal sliding).
        let base_width = count_material_in_rect(&grid, 90, 99, 110, 99, MaterialId::Sand);
        assert!(
            base_width > 1,
            "sand should slide diagonally to form a pile (base width = {base_width})"
        );
    }

    #[test]
    fn water_spreads_horizontally_and_oil_floats_above_water() {
        let mut grid = test_grid(1337);
        // Build a stone tank from x=100..=140, floor at y=120, walls at x=100 and x=140.
        for x in 100..=140 {
            place(&mut grid, x, 120, MaterialId::Stone);
        }
        for y in 90..=120 {
            place(&mut grid, 100, y, MaterialId::Stone);
            place(&mut grid, 140, y, MaterialId::Stone);
        }

        // Place Oil at the bottom and Water above it!
        for x in 115..=125 {
            for y in 115..=119 {
                place(&mut grid, x, y, MaterialId::Oil);
            }
            for y in 109..=114 {
                place(&mut grid, x, y, MaterialId::Water);
            }
        }

        run_ticks(&mut grid, 120);

        // Water should spread horizontally across the tank.
        let water_at_bottom = count_material_in_rect(&grid, 101, 118, 139, 119, MaterialId::Water);
        assert!(
            water_at_bottom > 20,
            "water should spread horizontally along the tank floor (got {water_at_bottom})"
        );

        // Compute average Y of Oil vs average Y of Water (smaller Y = higher up).
        let mut oil_y_sum = 0i64;
        let mut oil_count = 0i64;
        let mut water_y_sum = 0i64;
        let mut water_count = 0i64;
        for y in 90..120 {
            for x in 101..140 {
                match grid.get(x, y).map(|c| c.mat) {
                    Some(MaterialId::Oil) => {
                        oil_y_sum += y as i64;
                        oil_count += 1;
                    }
                    Some(MaterialId::Water) => {
                        water_y_sum += y as i64;
                        water_count += 1;
                    }
                    _ => {}
                }
            }
        }
        assert!(oil_count > 0 && water_count > 0);
        let avg_oil_y = oil_y_sum as f64 / oil_count as f64;
        let avg_water_y = water_y_sum as f64 / water_count as f64;
        assert!(
            avg_oil_y < avg_water_y,
            "oil (avg y={avg_oil_y:.2}) should float above water (avg y={avg_water_y:.2})"
        );
    }

    #[test]
    fn lava_and_water_produce_obsidian_or_stone_and_steam() {
        let mut grid = test_grid(99);
        // Basin with Lava on bottom and Water dropped directly onto it.
        for x in 95..=115 {
            place(&mut grid, x, 120, MaterialId::Bedrock);
        }
        for y in 105..=120 {
            place(&mut grid, 95, y, MaterialId::Bedrock);
            place(&mut grid, 115, y, MaterialId::Bedrock);
        }
        for x in 96..=114 {
            place(&mut grid, x, 119, MaterialId::Lava);
            place(&mut grid, x, 118, MaterialId::Water);
        }

        run_ticks(&mut grid, 15);

        let obsidian = count_material_in_rect(&grid, 96, 110, 114, 119, MaterialId::Obsidian);
        let stone = count_material_in_rect(&grid, 96, 110, 114, 119, MaterialId::Stone);
        let steam = count_material_in_rect(&grid, 96, 95, 114, 119, MaterialId::Steam);

        assert!(
            obsidian + stone > 0,
            "lava + water should solidify into obsidian or stone"
        );
        assert!(steam > 0, "lava + water should produce steam");
    }

    #[test]
    fn acid_dissolves_wood_and_stone_but_not_glass_or_bedrock() {
        let mut grid = test_grid(777);

        // Box 1: Glass cup holding Acid -> Glass must remain 100% intact.
        for x in 50..=60 {
            place(&mut grid, x, 100, MaterialId::Glass);
        }
        for y in 90..=100 {
            place(&mut grid, 50, y, MaterialId::Glass);
            place(&mut grid, 60, y, MaterialId::Glass);
        }
        let initial_glass = count_material_in_rect(&grid, 50, 90, 60, 100, MaterialId::Glass);
        for x in 51..=59 {
            for y in 95..=99 {
                place(&mut grid, x, y, MaterialId::Acid);
            }
        }

        // Box 2: Bedrock cup holding Acid -> Bedrock must remain 100% intact.
        for x in 70..=80 {
            place(&mut grid, x, 100, MaterialId::Bedrock);
        }
        for y in 90..=100 {
            place(&mut grid, 70, y, MaterialId::Bedrock);
            place(&mut grid, 80, y, MaterialId::Bedrock);
        }
        let initial_bedrock = count_material_in_rect(&grid, 70, 90, 80, 100, MaterialId::Bedrock);
        for x in 71..=79 {
            for y in 95..=99 {
                place(&mut grid, x, y, MaterialId::Acid);
            }
        }

        // Box 3: Acid poured onto Wood & Stone -> must dissolve some of them.
        for x in 100..=110 {
            place(&mut grid, x, 100, MaterialId::Wood);
            place(&mut grid, x, 101, MaterialId::Stone);
            place(&mut grid, x, 102, MaterialId::Bedrock);
        }
        for y in 90..=102 {
            place(&mut grid, 100, y, MaterialId::Bedrock);
            place(&mut grid, 110, y, MaterialId::Bedrock);
        }
        let initial_wood_stone = count_material_in_rect(&grid, 101, 100, 109, 100, MaterialId::Wood)
            + count_material_in_rect(&grid, 101, 101, 109, 101, MaterialId::Stone);
        for x in 101..=109 {
            for y in 94..=99 {
                place(&mut grid, x, y, MaterialId::Acid);
            }
        }

        run_ticks(&mut grid, 60);

        assert_eq!(
            count_material_in_rect(&grid, 50, 90, 60, 100, MaterialId::Glass),
            initial_glass,
            "glass must be 100% immune to acid"
        );
        assert_eq!(
            count_material_in_rect(&grid, 70, 90, 80, 100, MaterialId::Bedrock),
            initial_bedrock,
            "bedrock must be 100% immune to acid"
        );
        let remaining_wood_stone =
            count_material_in_rect(&grid, 101, 100, 109, 100, MaterialId::Wood)
                + count_material_in_rect(&grid, 101, 101, 109, 101, MaterialId::Stone);
        assert!(
            remaining_wood_stone < initial_wood_stone,
            "acid should corrode wood and stone (remaining {remaining_wood_stone} of {initial_wood_stone})"
        );
    }

    #[test]
    fn fire_ignites_wood_and_tnt_explodes_creating_crater() {
        let mut grid = test_grid(2026);

        // Part A: Fire next to a Wood block ignites it.
        for x in 40..=46 {
            for y in 100..=104 {
                place(&mut grid, x, y, MaterialId::Wood);
            }
        }
        for x in 40..=46 {
            place(&mut grid, x, 105, MaterialId::Fire);
        }

        run_ticks(&mut grid, 20);

        let mut burning_or_consumed = 0;
        for y in 100..=104 {
            for x in 40..=46 {
                let c = grid.get(x, y).unwrap();
                if (c.flags & FLAG_BURNING) != 0 || c.mat != MaterialId::Wood {
                    burning_or_consumed += 1;
                }
            }
        }
        assert!(
            burning_or_consumed > 0,
            "fire should ignite adjacent wood"
        );

        // Part B: TNT embedded in Stone detonated by Fire creates a crater.
        for x in 140..=200 {
            for y in 140..=200 {
                place(&mut grid, x, y, MaterialId::Stone);
            }
        }
        let initial_stone = count_material_in_rect(&grid, 140, 140, 200, 200, MaterialId::Stone);
        place(&mut grid, 170, 170, MaterialId::Tnt);
        place(&mut grid, 170, 169, MaterialId::Fire);

        run_ticks(&mut grid, 5);

        let remaining_stone = count_material_in_rect(&grid, 140, 140, 200, 200, MaterialId::Stone);
        assert!(
            remaining_stone + 50 < initial_stone,
            "TNT explosion should carve a large crater in stone (carved {} pixels)",
            initial_stone - remaining_stone
        );
        assert!(
            grid.explosion_shake > 0.0,
            "TNT explosion should accumulate camera shake"
        );
    }

    #[test]
    fn cryo_freezes_water_into_ice() {
        let mut grid = test_grid(555);
        for x in 95..=115 {
            place(&mut grid, x, 120, MaterialId::Bedrock);
        }
        for y in 105..=120 {
            place(&mut grid, 95, y, MaterialId::Bedrock);
            place(&mut grid, 115, y, MaterialId::Bedrock);
        }
        for x in 96..=114 {
            place(&mut grid, x, 119, MaterialId::Water);
            place(&mut grid, x, 118, MaterialId::Cryo);
        }

        run_ticks(&mut grid, 20);

        let ice = count_material_in_rect(&grid, 96, 110, 114, 119, MaterialId::Ice);
        assert!(ice > 0, "cryo should freeze water into ice");
    }

    #[test]
    fn spark_conducts_through_metal_wire_and_ignites_tnt() {
        let mut grid = test_grid(404);

        // Surround TNT at (125, 100) with Stone so we can observe the crater it carves.
        for y in 85..=115 {
            for x in 118..=140 {
                place(&mut grid, x, y, MaterialId::Stone);
            }
        }
        let initial_stone = count_material_in_rect(&grid, 118, 85, 140, 115, MaterialId::Stone);

        // Place a 1px-thick horizontal Metal wire from x=100..=124 at y=100.
        for x in 100..=124 {
            place(&mut grid, x, 100, MaterialId::Metal);
        }
        // Place TNT touching the right end of the Metal wire.
        place(&mut grid, 125, 100, MaterialId::Tnt);
        // Place a Spark touching the left end of the Metal wire.
        place(&mut grid, 99, 100, MaterialId::Spark);

        run_ticks(&mut grid, 40);

        assert_ne!(
            grid.get(125, 100).unwrap().mat,
            MaterialId::Tnt,
            "TNT at the far end of the metal wire should have detonated"
        );
        let remaining_stone = count_material_in_rect(&grid, 118, 85, 140, 115, MaterialId::Stone);
        assert!(
            remaining_stone + 40 < initial_stone,
            "detonated TNT should carve a crater in surrounding stone (carved {} pixels)",
            initial_stone - remaining_stone
        );
    }

    #[test]
    fn sponge_absorbs_adjacent_water() {
        let mut grid = test_grid(808);

        // Bedrock basin containing Water with a Sponge block inside.
        for x in 90..=110 {
            place(&mut grid, x, 110, MaterialId::Bedrock);
        }
        for y in 100..=110 {
            place(&mut grid, 90, y, MaterialId::Bedrock);
            place(&mut grid, 110, y, MaterialId::Bedrock);
        }
        for x in 91..=109 {
            for y in 106..=109 {
                place(&mut grid, x, y, MaterialId::Water);
            }
        }
        // Place a 3x2 Sponge block in the water.
        for x in 99..=101 {
            for y in 107..=108 {
                place(&mut grid, x, y, MaterialId::Sponge);
            }
        }
        let initial_water = count_material_in_rect(&grid, 91, 100, 109, 109, MaterialId::Water);

        run_ticks(&mut grid, 40);

        let remaining_water = count_material_in_rect(&grid, 91, 100, 109, 109, MaterialId::Water);
        assert!(
            remaining_water + 15 < initial_water,
            "sponge should absorb significant adjacent water (absorbed {} of {})",
            initial_water - remaining_water,
            initial_water
        );
    }

    #[test]
    fn sand_melts_into_glass_when_heated_by_lava() {
        let mut grid = test_grid(909);

        // Bedrock basin with Lava on bottom and Sand resting on top.
        for x in 90..=110 {
            place(&mut grid, x, 112, MaterialId::Bedrock);
        }
        for y in 100..=112 {
            place(&mut grid, 90, y, MaterialId::Bedrock);
            place(&mut grid, 110, y, MaterialId::Bedrock);
        }
        for x in 91..=109 {
            place(&mut grid, x, 111, MaterialId::Lava);
            place(&mut grid, x, 110, MaterialId::Lava);
            place(&mut grid, x, 109, MaterialId::Sand);
            place(&mut grid, x, 108, MaterialId::Sand);
        }

        run_ticks(&mut grid, 40);

        let glass = count_material_in_rect(&grid, 91, 105, 109, 111, MaterialId::Glass);
        assert!(
            glass > 0,
            "sand heated by adjacent lava should melt into glass (got {glass} glass pixels)"
        );
    }

    #[test]
    fn cloner_duplicates_water_into_adjacent_air() {
        let mut grid = test_grid(1001);

        // Stone basin below a Cloner block with a single Water pixel touching it.
        for x in 90..=110 {
            place(&mut grid, x, 120, MaterialId::Stone);
        }
        for y in 100..=120 {
            place(&mut grid, 90, y, MaterialId::Stone);
            place(&mut grid, 110, y, MaterialId::Stone);
        }
        place(&mut grid, 100, 105, MaterialId::Cloner);
        place(&mut grid, 100, 104, MaterialId::Water);

        run_ticks(&mut grid, 60);

        let water_count = count_material_in_rect(&grid, 91, 100, 109, 119, MaterialId::Water);
        assert!(
            water_count > 10,
            "cloner should duplicate water into adjacent air (got {water_count} water pixels)"
        );
    }

    #[test]
    fn void_eats_adjacent_sand() {
        let mut grid = test_grid(1002);

        // Stone walls funneling Sand onto a Void pixel.
        for y in 95..=110 {
            place(&mut grid, 98, y, MaterialId::Stone);
            place(&mut grid, 102, y, MaterialId::Stone);
        }
        for x in 99..=101 {
            place(&mut grid, x, 110, MaterialId::Void);
        }
        for x in 99..=101 {
            for y in 100..=109 {
                place(&mut grid, x, y, MaterialId::Sand);
            }
        }
        let initial_sand = count_material_in_rect(&grid, 99, 100, 101, 109, MaterialId::Sand);

        run_ticks(&mut grid, 50);

        let remaining_sand = count_material_in_rect(&grid, 99, 95, 101, 109, MaterialId::Sand);
        assert!(
            remaining_sand < initial_sand / 2,
            "void should eat adjacent sand (remaining {remaining_sand} of {initial_sand})"
        );
    }

    #[test]
    fn thermite_melts_through_stone() {
        let mut grid = test_grid(1003);

        // Thick Stone slab with Thermite and Fire on top.
        for x in 90..=110 {
            for y in 105..=112 {
                place(&mut grid, x, y, MaterialId::Stone);
            }
        }
        let initial_stone = count_material_in_rect(&grid, 90, 105, 110, 112, MaterialId::Stone);

        for x in 98..=102 {
            place(&mut grid, x, 104, MaterialId::Thermite);
            place(&mut grid, x, 103, MaterialId::Thermite);
            place(&mut grid, x, 102, MaterialId::Fire);
        }

        run_ticks(&mut grid, 60);

        let remaining_stone = count_material_in_rect(&grid, 90, 105, 110, 112, MaterialId::Stone);
        assert!(
            remaining_stone + 10 < initial_stone,
            "burning thermite should melt through stone (melted {} pixels)",
            initial_stone - remaining_stone
        );
    }

    #[test]
    fn mercury_floats_sand() {
        let mut grid = test_grid(1004);

        // Bedrock tank filled with Mercury, with Sand dropped on top.
        for x in 95..=115 {
            place(&mut grid, x, 120, MaterialId::Bedrock);
        }
        for y in 100..=120 {
            place(&mut grid, 95, y, MaterialId::Bedrock);
            place(&mut grid, 115, y, MaterialId::Bedrock);
        }
        for x in 96..=114 {
            for y in 114..=119 {
                place(&mut grid, x, y, MaterialId::Mercury);
            }
        }
        for x in 102..=108 {
            place(&mut grid, x, 110, MaterialId::Sand);
            place(&mut grid, x, 111, MaterialId::Sand);
        }

        run_ticks(&mut grid, 60);

        let mut sand_y_sum = 0i64;
        let mut sand_count = 0i64;
        let mut merc_y_sum = 0i64;
        let mut merc_count = 0i64;
        for y in 100..120 {
            for x in 96..=114 {
                match grid.get(x, y).map(|c| c.mat) {
                    Some(MaterialId::Sand) => {
                        sand_y_sum += y as i64;
                        sand_count += 1;
                    }
                    Some(MaterialId::Mercury) => {
                        merc_y_sum += y as i64;
                        merc_count += 1;
                    }
                    _ => {}
                }
            }
        }
        assert!(sand_count > 0 && merc_count > 0);
        let avg_sand_y = sand_y_sum as f64 / sand_count as f64;
        let avg_merc_y = merc_y_sum as f64 / merc_count as f64;
        assert!(
            avg_sand_y < avg_merc_y,
            "sand (avg y={avg_sand_y:.2}) should float above denser mercury (avg y={avg_merc_y:.2})"
        );
    }

    #[test]
    fn firework_launches_upward_when_ignited() {
        let mut grid = test_grid(1005);

        // Floor at y = 120, Firework resting at (100, 119), Fire next to it.
        for x in 95..=105 {
            place(&mut grid, x, 120, MaterialId::Stone);
        }
        place(&mut grid, 100, 119, MaterialId::Firework);
        place(&mut grid, 101, 119, MaterialId::Fire);

        run_ticks(&mut grid, 10);

        // Firework should have left its starting position and rocketed significantly upward.
        assert_ne!(
            grid.get(100, 119).unwrap().mat,
            MaterialId::Firework,
            "ignited firework should launch off the ground"
        );
        let launched_high =
            count_material_in_rect(&grid, 90, 90, 110, 112, MaterialId::Firework)
                + count_material_in_rect(&grid, 90, 90, 110, 112, MaterialId::Spark)
                + count_material_in_rect(&grid, 90, 90, 110, 112, MaterialId::Ember);
        assert!(
            launched_high > 0,
            "launched firework should rise upward leaving spark/ember trail"
        );
    }

    #[test]
    fn hydrogen_explodes_on_spark() {
        let mut grid = test_grid(1006);

        // Stone chamber filled with Hydrogen, triggered by a Spark!
        for x in 90..=130 {
            for y in 90..=130 {
                place(&mut grid, x, y, MaterialId::Stone);
            }
        }
        for x in 107..=113 {
            for y in 107..=113 {
                place(&mut grid, x, y, MaterialId::Hydrogen);
            }
        }
        let initial_stone = count_material_in_rect(&grid, 90, 90, 130, 130, MaterialId::Stone);
        place(&mut grid, 110, 110, MaterialId::Spark);

        run_ticks(&mut grid, 6);

        let remaining_stone = count_material_in_rect(&grid, 90, 90, 130, 130, MaterialId::Stone);
        assert!(
            remaining_stone + 30 < initial_stone,
            "hydrogen ignited by spark should explode violently (carved {} stone pixels)",
            initial_stone - remaining_stone
        );
    }

    #[test]
    fn copper_conducts_heat_from_lava_to_boil_water_into_steam() {
        let mut grid = test_grid(2001);

        // Refractory Ceramic furnace underneath holding Lava (y = 112..=114, x = 96..=104).
        for x in 95..=105 {
            place(&mut grid, x, 115, MaterialId::Ceramic);
        }
        for y in 112..=115 {
            place(&mut grid, 95, y, MaterialId::Ceramic);
            place(&mut grid, 105, y, MaterialId::Ceramic);
        }
        for x in 96..=104 {
            for y in 112..=114 {
                place(&mut grid, x, y, MaterialId::Lava);
            }
        }

        // Copper cauldron resting directly over the Lava: 1px Copper bottom at y = 111,
        // Copper walls at x = 95 and x = 105 up to y = 100.
        for x in 95..=105 {
            place(&mut grid, x, 111, MaterialId::Copper);
        }
        for y in 100..=110 {
            place(&mut grid, 95, y, MaterialId::Copper);
            place(&mut grid, 105, y, MaterialId::Copper);
        }

        // Water inside the Copper cauldron (never directly touching Lava!).
        for x in 96..=104 {
            for y in 108..=110 {
                place(&mut grid, x, y, MaterialId::Water);
            }
        }

        run_ticks(&mut grid, 80);

        let steam = count_material_in_rect(&grid, 90, 60, 110, 111, MaterialId::Steam);
        assert!(
            steam > 0,
            "copper cauldron over lava should conduct heat and boil water into steam (got {steam} steam)"
        );
        let intact_copper = count_material_in_rect(&grid, 96, 111, 104, 111, MaterialId::Copper);
        assert!(
            intact_copper > 0,
            "copper cauldron bottom should remain intact while boiling water"
        );
    }

    #[test]
    fn ceramic_insulates_heat_much_better_than_copper() {
        let mut grid = test_grid(2002);

        // Bar A: Enclosed Lava at (60, 100) -> 5px Copper bar (61..=65) -> Stone sensor at (66, 100).
        for y in 99..=101 {
            place(&mut grid, 59, y, MaterialId::Bedrock);
        }
        place(&mut grid, 60, 99, MaterialId::Bedrock);
        place(&mut grid, 60, 101, MaterialId::Bedrock);
        place(&mut grid, 60, 100, MaterialId::Lava);
        for x in 61..=65 {
            place(&mut grid, x, 100, MaterialId::Copper);
        }
        place(&mut grid, 66, 100, MaterialId::Stone);

        // Bar B: Enclosed Lava at (90, 100) -> 5px Ceramic bar (91..=95) -> Stone sensor at (96, 100).
        for y in 99..=101 {
            place(&mut grid, 89, y, MaterialId::Bedrock);
        }
        place(&mut grid, 90, 99, MaterialId::Bedrock);
        place(&mut grid, 90, 101, MaterialId::Bedrock);
        place(&mut grid, 90, 100, MaterialId::Lava);
        for x in 91..=95 {
            place(&mut grid, x, 100, MaterialId::Ceramic);
        }
        place(&mut grid, 96, 100, MaterialId::Stone);

        run_ticks(&mut grid, 60);

        let copper_end_temp = grid.get(66, 100).unwrap().temp;
        let ceramic_end_temp = grid.get(96, 100).unwrap().temp;
        assert!(
            copper_end_temp > ceramic_end_temp + 80,
            "copper should conduct much more heat than ceramic (copper sensor={copper_end_temp}°C, ceramic sensor={ceramic_end_temp}°C)"
        );
    }

    #[test]
    fn silicon_semiconductor_conducts_only_when_heated() {
        let mut grid = test_grid(2003);

        // Circuit A (y = 100): Battery -> Copper -> COLD Silicon (20°C) -> Copper -> Heater.
        place(&mut grid, 60, 100, MaterialId::Battery);
        for x in 61..=62 {
            place(&mut grid, x, 100, MaterialId::Copper);
        }
        for x in 63..=64 {
            place(&mut grid, x, 100, MaterialId::Silicon);
        }
        for x in 65..=70 {
            place(&mut grid, x, 100, MaterialId::Copper);
        }
        place(&mut grid, 71, 100, MaterialId::Heater);

        // Circuit B (y = 120): Battery -> Copper -> HEATED Silicon (via Torch below) -> Copper -> Heater.
        place(&mut grid, 60, 120, MaterialId::Battery);
        for x in 61..=62 {
            place(&mut grid, x, 120, MaterialId::Copper);
        }
        for x in 63..=64 {
            place(&mut grid, x, 120, MaterialId::Silicon);
            place(&mut grid, x, 121, MaterialId::Torch);
        }
        for x in 65..=70 {
            place(&mut grid, x, 120, MaterialId::Copper);
        }
        place(&mut grid, 71, 120, MaterialId::Heater);

        run_ticks(&mut grid, 60);

        let cold_heater_temp = grid.get(71, 100).unwrap().temp;
        let hot_heater_temp = grid.get(71, 120).unwrap().temp;
        assert!(
            cold_heater_temp < 40,
            "cold silicon (< 60°C) must block current so heater stays cool (got {cold_heater_temp}°C)"
        );
        assert!(
            hot_heater_temp > 150,
            "heated silicon (>= 60°C) must conduct current and power the heater (got {hot_heater_temp}°C)"
        );
    }

    #[test]
    fn battery_powers_heater_through_copper_wire() {
        let mut grid = test_grid(2004);

        place(&mut grid, 100, 100, MaterialId::Battery);
        for x in 101..=112 {
            place(&mut grid, x, 100, MaterialId::Copper);
        }
        place(&mut grid, 113, 100, MaterialId::Heater);

        run_ticks(&mut grid, 50);

        let heater_temp = grid.get(113, 100).unwrap().temp;
        assert!(
            heater_temp > 200,
            "battery should power heater through copper wire (heater temp = {heater_temp}°C)"
        );
    }

    #[test]
    fn acid_and_alkali_neutralize_into_salt_and_water() {
        let mut grid = test_grid(2005);

        // Glass basin (immune to Acid & Alkali).
        for x in 95..=115 {
            place(&mut grid, x, 120, MaterialId::Glass);
        }
        for y in 105..=120 {
            place(&mut grid, 95, y, MaterialId::Glass);
            place(&mut grid, 115, y, MaterialId::Glass);
        }
        for x in 96..=114 {
            place(&mut grid, x, 119, MaterialId::Acid);
            place(&mut grid, x, 118, MaterialId::Alkali);
        }

        run_ticks(&mut grid, 30);

        let salt = count_material_in_rect(&grid, 96, 105, 114, 119, MaterialId::Salt);
        let water = count_material_in_rect(&grid, 96, 105, 114, 119, MaterialId::Water);
        assert!(
            salt > 0,
            "acid + alkali neutralization should produce salt (got {salt})"
        );
        assert!(
            water > 0,
            "acid + alkali neutralization should produce water (got {water})"
        );
    }

    #[test]
    fn sodium_reacts_violently_with_water() {
        let mut grid = test_grid(2006);

        // Bedrock basin filled with Water, with Sodium dropped into it.
        for x in 95..=115 {
            place(&mut grid, x, 120, MaterialId::Bedrock);
        }
        for y in 100..=120 {
            place(&mut grid, 95, y, MaterialId::Bedrock);
            place(&mut grid, 115, y, MaterialId::Bedrock);
        }
        for x in 96..=114 {
            for y in 115..=119 {
                place(&mut grid, x, y, MaterialId::Water);
            }
        }
        for x in 102..=108 {
            place(&mut grid, x, 114, MaterialId::Sodium);
        }
        let initial_sodium = count_material_in_rect(&grid, 96, 100, 114, 119, MaterialId::Sodium);

        run_ticks(&mut grid, 25);

        let remaining_sodium = count_material_in_rect(&grid, 96, 100, 114, 119, MaterialId::Sodium);
        let reaction_products =
            count_material_in_rect(&grid, 90, 70, 120, 119, MaterialId::Hydrogen)
                + count_material_in_rect(&grid, 90, 70, 120, 119, MaterialId::Fire)
                + count_material_in_rect(&grid, 90, 70, 120, 119, MaterialId::Smoke);
        assert!(
            remaining_sodium < initial_sodium,
            "sodium should be consumed reacting with water (remaining {remaining_sodium} of {initial_sodium})"
        );
        assert!(
            reaction_products > 0 || grid.explosion_shake > 0.0,
            "sodium + water should produce hydrogen/fire/smoke or mini-explosions"
        );
    }

    #[test]
    fn bacteria_dies_from_heat_sterilization() {
        let mut grid = test_grid(2007);

        // Copper plate heated from below by Torches, with Bacteria resting on top of the Copper
        // (separated from flames so death is purely from thermal conduction sterilization >= 75°C!).
        for x in 95..=105 {
            place(&mut grid, x, 110, MaterialId::Copper);
            place(&mut grid, x, 111, MaterialId::Torch);
        }
        for x in 97..=103 {
            place(&mut grid, x, 109, MaterialId::Bacteria);
        }
        let initial_bacteria =
            count_material_in_rect(&grid, 95, 100, 105, 109, MaterialId::Bacteria);

        run_ticks(&mut grid, 50);

        let remaining_bacteria =
            count_material_in_rect(&grid, 95, 100, 105, 109, MaterialId::Bacteria);
        assert!(
            remaining_bacteria == 0,
            "all bacteria heated >= 75°C via copper plate should die from thermal sterilization (remaining {remaining_bacteria} of {initial_bacteria})"
        );
    }
}
