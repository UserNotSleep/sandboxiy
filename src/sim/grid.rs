//! Infinite streaming chunked 2D pixel grid, compact `Cell`, and per-chunk dirty tracking.
//!
//! Coordinate system:
//! - `x: i32` increases to the right (unbounded, negative and positive).
//! - `y: i32` increases DOWNWARD (negative = high sky, ~0..80 = surface, positive = underground depths).

use bevy::prelude::Resource;
use bevy::utils::HashMap;

use super::material::MaterialId;

pub const CHUNK_SIZE: usize = 64;
pub const CHUNK_SIZE_I32: i32 = CHUNK_SIZE as i32;
pub const CHUNK_AREA: usize = CHUNK_SIZE * CHUNK_SIZE;

/// Active simulation half-extents in chunks around the camera/player.
pub const SIM_RADIUS_X: i32 = 6;
pub const SIM_RADIUS_Y: i32 = 4;

pub const FLAG_FREE_FALL: u8 = 1 << 0;
pub const FLAG_BURNING: u8 = 1 << 1;
pub const FLAG_WET: u8 = 1 << 2;
/// Used by Firework (launched rocket state) and Thermite (ignited melting state).
pub const FLAG_ACTIVE: u8 = 1 << 3;

/// Compact per-pixel physical state (10 bytes).
#[derive(Debug, Clone, Copy)]
pub struct Cell {
    pub mat: MaterialId,
    /// Per-pixel visual noise seed (0..=255) so static textures don't flicker.
    pub color_var: u8,
    /// Temperature in Celsius.
    pub temp: i16,
    /// Lifetime / charge / moisture / cloned-material ID (for `Cloner`, stores target `MaterialId as u16`).
    pub life: u16,
    /// Sub-step velocity / momentum.
    pub vx: i8,
    pub vy: i8,
    /// Bitflags (`FLAG_FREE_FALL`, `FLAG_BURNING`, `FLAG_WET`, `FLAG_ACTIVE`).
    pub flags: u8,
    /// Parity tick bit to prevent double-updating a moving cell in the same frame.
    pub updated_tick: u8,
}

impl Cell {
    #[inline]
    pub fn new(mat: MaterialId, color_var: u8) -> Self {
        let props = mat.props();
        let life = match mat {
            MaterialId::Fire => 22 + (color_var as u16 % 28),
            MaterialId::Spark => 10 + (color_var as u16 % 10),
            MaterialId::Plasma => 26 + (color_var as u16 % 24),
            MaterialId::Smoke => 110 + (color_var as u16 % 90),
            MaterialId::Steam => 180 + (color_var as u16 % 120),
            MaterialId::Bubble => 80 + (color_var as u16 % 90),
            MaterialId::Ember => 90 + (color_var as u16 % 90),
            MaterialId::Napalm => 260 + (color_var as u16 % 120),
            MaterialId::Sponge | MaterialId::Cloner => 0,
            _ => 0,
        };
        Self {
            mat,
            color_var,
            temp: props.default_temp,
            life,
            vx: 0,
            vy: 0,
            flags: if matches!(
                mat,
                MaterialId::Fire | MaterialId::Ember | MaterialId::Plasma | MaterialId::Napalm
            ) {
                FLAG_BURNING
            } else {
                0
            },
            updated_tick: 0,
        }
    }

    #[inline]
    pub fn air() -> Self {
        Self::new(MaterialId::Air, 0)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.mat.is_empty()
    }
}

/// Background wall layer behind empty/translucent pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum BgWall {
    Sky = 0,
    Dirt = 1,
    Stone = 2,
    DeepStone = 3,
    MagmaStone = 4,
    AbyssStone = 5,
}

impl BgWall {
    #[inline]
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => BgWall::Dirt,
            2 => BgWall::Stone,
            3 => BgWall::DeepStone,
            4 => BgWall::MagmaStone,
            5 => BgWall::AbyssStone,
            _ => BgWall::Sky,
        }
    }
}

/// A single 64×64 chunk in the infinite world.
pub struct Chunk {
    pub cells: Box<[Cell; CHUNK_AREA]>,
    pub bg_walls: Box<[BgWall; CHUNK_AREA]>,
    pub active: bool,
    pub active_next: bool,
}

impl Chunk {
    pub fn new_empty() -> Self {
        Self {
            cells: vec![Cell::air(); CHUNK_AREA]
                .into_boxed_slice()
                .try_into()
                .unwrap_or_else(|_| unreachable!()),
            bg_walls: vec![BgWall::Sky; CHUNK_AREA]
                .into_boxed_slice()
                .try_into()
                .unwrap_or_else(|_| unreachable!()),
            active: true,
            active_next: true,
        }
    }
}

#[inline]
pub fn world_to_chunk(x: i32, y: i32) -> ((i32, i32), usize, usize) {
    let cx = x.div_euclid(CHUNK_SIZE_I32);
    let cy = y.div_euclid(CHUNK_SIZE_I32);
    let lx = x.rem_euclid(CHUNK_SIZE_I32) as usize;
    let ly = y.rem_euclid(CHUNK_SIZE_I32) as usize;
    ((cx, cy), lx, ly)
}

/// Infinite streaming pixel world resource.
#[derive(Resource)]
pub struct WorldGrid {
    pub chunks: HashMap<(i32, i32), Chunk>,
    pub tick: u64,
    pub seed: u64,
    pub rng_state: u64,
    /// Telemetry from last simulation step.
    pub active_chunks_count: usize,
    pub loaded_chunks_count: usize,
    /// Pending explosions: `(x, y, radius, power)`.
    pub pending_explosions: Vec<(i32, i32, i32, u8)>,
    /// Accumulated explosion shake impulse for the camera this frame.
    pub explosion_shake: f32,
}

impl WorldGrid {
    pub fn new(seed: u64) -> Self {
        Self {
            chunks: HashMap::with_capacity(256),
            tick: 0,
            seed,
            rng_state: seed ^ 0x9E37_79B9_7F4A_7C15,
            active_chunks_count: 0,
            loaded_chunks_count: 0,
            pending_explosions: Vec::new(),
            explosion_shake: 0.0,
        }
    }

    #[inline]
    pub fn next_rand(&mut self) -> u64 {
        let mut x = self.rng_state;
        if x == 0 {
            x = 0x9E37_79B9_7F4A_7C15;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    #[inline]
    pub fn rand_u8(&mut self) -> u8 {
        (self.next_rand() >> 56) as u8
    }

    #[inline]
    pub fn rand_bool(&mut self) -> bool {
        (self.next_rand() & 1) == 0
    }

    #[inline]
    pub fn rand_chance(&mut self, numerator: u32, denominator: u32) -> bool {
        (self.next_rand() as u32) % denominator < numerator
    }

    /// True if the chunk containing `(x, y)` is currently loaded.
    #[inline]
    pub fn is_loaded(&self, x: i32, y: i32) -> bool {
        let (key, _, _) = world_to_chunk(x, y);
        self.chunks.contains_key(&key)
    }

    #[inline]
    pub fn get(&self, x: i32, y: i32) -> Option<Cell> {
        let (key, lx, ly) = world_to_chunk(x, y);
        self.chunks.get(&key).map(|ch| ch.cells[ly * CHUNK_SIZE + lx])
    }

    #[allow(dead_code)]
    #[inline]
    pub fn get_bg(&self, x: i32, y: i32) -> BgWall {
        let (key, lx, ly) = world_to_chunk(x, y);
        self.chunks
            .get(&key)
            .map(|ch| ch.bg_walls[ly * CHUNK_SIZE + lx])
            .unwrap_or(BgWall::Sky)
    }

    #[inline]
    pub fn get_mut(&mut self, x: i32, y: i32) -> Option<&mut Cell> {
        let (key, lx, ly) = world_to_chunk(x, y);
        self.chunks
            .get_mut(&key)
            .map(|ch| &mut ch.cells[ly * CHUNK_SIZE + lx])
    }

    #[inline]
    pub fn set(&mut self, x: i32, y: i32, cell: Cell) {
        let (key, lx, ly) = world_to_chunk(x, y);
        if let Some(ch) = self.chunks.get_mut(&key) {
            ch.cells[ly * CHUNK_SIZE + lx] = cell;
            self.wake_pixel(x, y);
        }
    }

    /// Set cell even if chunk wasn't loaded yet (allocates an empty chunk if needed; handy for tests).
    #[allow(dead_code)]
    #[inline]
    pub fn set_or_create(&mut self, x: i32, y: i32, cell: Cell) {
        let (key, lx, ly) = world_to_chunk(x, y);
        let ch = self.chunks.entry(key).or_insert_with(Chunk::new_empty);
        ch.cells[ly * CHUNK_SIZE + lx] = cell;
        self.wake_pixel(x, y);
    }

    /// Returns a 1..=254 stamp for the current tick so static cells with `updated_tick == 0`
    /// are never accidentally skipped on even ticks.
    #[inline]
    pub fn tick_stamp(&self) -> u8 {
        ((self.tick % 254) + 1) as u8
    }

    #[inline]
    pub fn set_mat(&mut self, x: i32, y: i32, mat: MaterialId) {
        let (key, lx, ly) = world_to_chunk(x, y);
        if self.chunks.contains_key(&key) {
            let var = self.rand_u8();
            let mut cell = Cell::new(mat, var);
            cell.updated_tick = self.tick_stamp();
            if let Some(ch) = self.chunks.get_mut(&key) {
                ch.cells[ly * CHUNK_SIZE + lx] = cell;
            }
            self.wake_pixel(x, y);
        }
    }

    #[allow(dead_code)]
    #[inline]
    pub fn set_bg(&mut self, x: i32, y: i32, wall: BgWall) {
        let (key, lx, ly) = world_to_chunk(x, y);
        if let Some(ch) = self.chunks.get_mut(&key) {
            ch.bg_walls[ly * CHUNK_SIZE + lx] = wall;
        }
    }

    #[inline]
    pub fn swap(&mut self, x1: i32, y1: i32, x2: i32, y2: i32) {
        let (k1, lx1, ly1) = world_to_chunk(x1, y1);
        let (k2, lx2, ly2) = world_to_chunk(x2, y2);
        let tick_bit = self.tick_stamp();
        let i1 = ly1 * CHUNK_SIZE + lx1;
        let i2 = ly2 * CHUNK_SIZE + lx2;

        if k1 == k2 {
            if let Some(ch) = self.chunks.get_mut(&k1) {
                ch.cells.swap(i1, i2);
                ch.cells[i1].updated_tick = tick_bit;
                ch.cells[i2].updated_tick = tick_bit;
            } else {
                return;
            }
        } else {
            let Some(mut c1) = self.chunks.get(&k1).map(|ch| ch.cells[i1]) else {
                return;
            };
            let Some(mut c2) = self.chunks.get(&k2).map(|ch| ch.cells[i2]) else {
                return;
            };
            c1.updated_tick = tick_bit;
            c2.updated_tick = tick_bit;
            if let Some(ch1) = self.chunks.get_mut(&k1) {
                ch1.cells[i1] = c2;
            }
            if let Some(ch2) = self.chunks.get_mut(&k2) {
                ch2.cells[i2] = c1;
            }
        }

        self.wake_pixel(x1, y1);
        self.wake_pixel(x2, y2);
    }

    /// Wake the chunk containing `(x, y)` and adjacent chunks if near a chunk boundary.
    #[inline]
    pub fn wake_pixel(&mut self, x: i32, y: i32) {
        let ((cx, cy), lx, ly) = world_to_chunk(x, y);
        self.wake_chunk(cx, cy);

        let near_l = lx <= 2;
        let near_r = lx >= CHUNK_SIZE - 3;
        let near_t = ly <= 2;
        let near_b = ly >= CHUNK_SIZE - 3;

        if near_l {
            self.wake_chunk(cx - 1, cy);
        } else if near_r {
            self.wake_chunk(cx + 1, cy);
        }

        if near_t {
            self.wake_chunk(cx, cy - 1);
            if near_l {
                self.wake_chunk(cx - 1, cy - 1);
            } else if near_r {
                self.wake_chunk(cx + 1, cy - 1);
            }
        } else if near_b {
            self.wake_chunk(cx, cy + 1);
            if near_l {
                self.wake_chunk(cx - 1, cy + 1);
            } else if near_r {
                self.wake_chunk(cx + 1, cy + 1);
            }
        }
    }

    #[inline]
    pub fn wake_chunk(&mut self, cx: i32, cy: i32) {
        if let Some(ch) = self.chunks.get_mut(&(cx, cy)) {
            ch.active_next = true;
        }
    }

    pub fn wake_all(&mut self) {
        for ch in self.chunks.values_mut() {
            ch.active = true;
            ch.active_next = true;
        }
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
        self.pending_explosions.clear();
        self.active_chunks_count = 0;
        self.loaded_chunks_count = 0;
    }

    /// Rotate active flags for chunks inside the active simulation window `[min_cx..=max_cx, min_cy..=max_cy]`.
    pub fn prepare_chunks_in_window(
        &mut self,
        min_cx: i32,
        max_cx: i32,
        min_cy: i32,
        max_cy: i32,
    ) -> usize {
        let mut count = 0;
        for cy in min_cy..=max_cy {
            for cx in min_cx..=max_cx {
                if let Some(ch) = self.chunks.get_mut(&(cx, cy)) {
                    ch.active = ch.active_next;
                    ch.active_next = false;
                    if ch.active {
                        count += 1;
                    }
                }
            }
        }
        self.active_chunks_count = count;
        self.loaded_chunks_count = self.chunks.len();
        count
    }

    #[inline]
    pub fn is_chunk_active(&self, cx: i32, cy: i32) -> bool {
        self.chunks.get(&(cx, cy)).is_some_and(|ch| ch.active)
    }

    #[inline]
    pub fn is_solid_at(&self, x: i32, y: i32) -> bool {
        match self.get(x, y) {
            Some(c) => c.mat.is_solid() || c.mat.is_powder(),
            None => false, // Unloaded chunks stream in immediately around player
        }
    }

    #[inline]
    pub fn is_liquid_at(&self, x: i32, y: i32) -> bool {
        self.get(x, y).is_some_and(|c| c.mat.is_liquid())
    }
}
