#![allow(dead_code)]
//! Fast, deterministic seeded 1D & 2D noise, fBm, and hashing utilities.

/// SplitMix64 mixing function for high-quality deterministic hashing.
#[inline]
pub fn hash_u64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Deterministic hash for 1D integer coordinates.
#[inline]
pub fn hash_1d(x: i32, seed: u64) -> u64 {
    hash_u64((x as u64).wrapping_mul(0x517C_C1B7_2722_0A95) ^ seed)
}

/// Deterministic hash for 2D integer coordinates.
#[inline]
pub fn hash_2d(x: i32, y: i32, seed: u64) -> u64 {
    let h = (x as u64)
        .wrapping_mul(0x9E37_79B1_85EB_CA87)
        .wrapping_add((y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F))
        ^ seed;
    hash_u64(h)
}

/// Per-pixel deterministic visual variation byte (`0..=255`).
#[inline]
pub fn pixel_color_var(x: usize, y: usize, seed: u64) -> u8 {
    let fine = (hash_2d(x as i32, y as i32, seed ^ 0xA5A5_5A5A) >> 56) as u8;
    // Blend slightly with low-frequency strata noise for natural geological grain
    let coarse = (value_noise_2d(x as f32 * 0.08, y as f32 * 0.14, seed ^ 0x3C3C_C3C3) * 255.0) as u8;
    ((fine as u16 * 3 + coarse as u16) / 4) as u8
}

/// Quintic smoothstep fade curve `6t^5 - 15t^4 + 10t^3`.
#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn hash_to_unit_f32(h: u64) -> f32 {
    // 24 bits of mantissa precision in [0.0, 1.0)
    ((h >> 40) as f32) * (1.0 / 16_777_216.0)
}

/// 1D value noise in `[0.0, 1.0]`.
pub fn value_noise_1d(x: f32, seed: u64) -> f32 {
    let x0 = x.floor() as i32;
    let fx = fade(x - x0 as f32);
    let v0 = hash_to_unit_f32(hash_1d(x0, seed));
    let v1 = hash_to_unit_f32(hash_1d(x0.wrapping_add(1), seed));
    lerp(v0, v1, fx)
}

/// 2D value noise in `[0.0, 1.0]`.
pub fn value_noise_2d(x: f32, y: f32, seed: u64) -> f32 {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = fade(x - x0 as f32);
    let fy = fade(y - y0 as f32);

    let x1 = x0.wrapping_add(1);
    let y1 = y0.wrapping_add(1);

    let v00 = hash_to_unit_f32(hash_2d(x0, y0, seed));
    let v10 = hash_to_unit_f32(hash_2d(x1, y0, seed));
    let v01 = hash_to_unit_f32(hash_2d(x0, y1, seed));
    let v11 = hash_to_unit_f32(hash_2d(x1, y1, seed));

    let nx0 = lerp(v00, v10, fx);
    let nx1 = lerp(v01, v11, fx);
    lerp(nx0, nx1, fy)
}

/// 8-direction gradient table for fast 2D gradient noise.
const GRADIENTS_2D: [(f32, f32); 8] = [
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (0.707_106_77, 0.707_106_77),
    (-0.707_106_77, 0.707_106_77),
    (0.707_106_77, -0.707_106_77),
    (-0.707_106_77, -0.707_106_77),
];

#[inline]
fn grad_dot_2d(ix: i32, iy: i32, dx: f32, dy: f32, seed: u64) -> f32 {
    let idx = (hash_2d(ix, iy, seed) & 7) as usize;
    let (gx, gy) = GRADIENTS_2D[idx];
    gx * dx + gy * dy
}

/// 2D Perlin-style gradient noise normalized to `[0.0, 1.0]`.
pub fn grad_noise_2d(x: f32, y: f32, seed: u64) -> f32 {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let dx = x - x0 as f32;
    let dy = y - y0 as f32;
    let u = fade(dx);
    let v = fade(dy);

    let x1 = x0.wrapping_add(1);
    let y1 = y0.wrapping_add(1);

    let n00 = grad_dot_2d(x0, y0, dx, dy, seed);
    let n10 = grad_dot_2d(x1, y0, dx - 1.0, dy, seed);
    let n01 = grad_dot_2d(x0, y1, dx, dy - 1.0, seed);
    let n11 = grad_dot_2d(x1, y1, dx - 1.0, dy - 1.0, seed);

    let nx0 = lerp(n00, n10, u);
    let nx1 = lerp(n01, n11, u);
    let raw = lerp(nx0, nx1, v);
    (raw * 0.7 + 0.5).clamp(0.0, 1.0)
}

/// 1D fractal Brownian motion (fBm) in `[0.0, 1.0]`.
pub fn fbm_1d(x: f32, seed: u64, octaves: u32, lacunarity: f32, gain: f32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 1.0_f32;
    let mut freq = 1.0_f32;
    let mut norm = 0.0_f32;

    for o in 0..octaves {
        let oct_seed = seed.wrapping_add((o as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        sum += value_noise_1d(x * freq, oct_seed) * amp;
        norm += amp;
        freq *= lacunarity;
        amp *= gain;
    }

    if norm > 0.0 {
        sum / norm
    } else {
        0.5
    }
}

/// 2D fractal Brownian motion (fBm) using gradient noise, returning `[0.0, 1.0]`.
pub fn fbm_2d(x: f32, y: f32, seed: u64, octaves: u32, lacunarity: f32, gain: f32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 1.0_f32;
    let mut freq = 1.0_f32;
    let mut norm = 0.0_f32;

    for o in 0..octaves {
        let oct_seed = seed.wrapping_add((o as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        sum += grad_noise_2d(x * freq, y * freq, oct_seed) * amp;
        norm += amp;
        freq *= lacunarity;
        amp *= gain;
    }

    if norm > 0.0 {
        sum / norm
    } else {
        0.5
    }
}

/// 2D ridged multifractal noise in `[0.0, 1.0]` — produces winding tunnel-like ridges near `1.0`.
pub fn ridged_fbm_2d(x: f32, y: f32, seed: u64, octaves: u32, lacunarity: f32, gain: f32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 1.0_f32;
    let mut freq = 1.0_f32;
    let mut norm = 0.0_f32;

    for o in 0..octaves {
        let oct_seed = seed.wrapping_add((o as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9));
        let n = grad_noise_2d(x * freq, y * freq, oct_seed);
        let ridge = 1.0 - (n * 2.0 - 1.0).abs();
        sum += ridge * ridge * amp;
        norm += amp;
        freq *= lacunarity;
        amp *= gain;
    }

    if norm > 0.0 {
        (sum / norm).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Deterministic fast PRNG for world generation feature placement.
#[derive(Debug, Clone)]
pub struct DetRng {
    state: u64,
}

impl DetRng {
    pub fn new(seed: u64) -> Self {
        let s = hash_u64(seed);
        Self {
            state: if s == 0 { 0x9E37_79B9_7F4A_7C15 } else { s },
        }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    #[inline]
    pub fn range_i32(&mut self, min: i32, max_inclusive: i32) -> i32 {
        if max_inclusive <= min {
            return min;
        }
        let span = (max_inclusive - min + 1) as u64;
        min + (self.next_u64() % span) as i32
    }

    #[inline]
    pub fn chance(&mut self, numerator: u32, denominator: u32) -> bool {
        (self.next_u64() as u32) % denominator < numerator
    }
}
