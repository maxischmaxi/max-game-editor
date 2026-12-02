//! Small deterministic noise and random numbers, the same on every platform.

use bevy::math::{IVec2, Vec2};

/// SplitMix64, enough for placing objects and seeding noise.
#[derive(Debug, Clone)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in `0..1`.
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn hash(cell: IVec2, seed: u32) -> f32 {
    let mut h = (cell.x as u32).wrapping_mul(0x85eb_ca6b)
        ^ (cell.y as u32).wrapping_mul(0xc2b2_ae35)
        ^ seed.wrapping_mul(0x27d4_eb2f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Value noise in `0..1`.
pub fn value(position: Vec2, seed: u32) -> f32 {
    let cell = position.floor();
    let f = position - cell;
    let f = f * f * (3.0 - 2.0 * f);
    let cell = cell.as_ivec2();
    let at = |x: i32, y: i32| hash(cell + IVec2::new(x, y), seed);
    let bottom = at(0, 0) + (at(1, 0) - at(0, 0)) * f.x;
    let top = at(0, 1) + (at(1, 1) - at(0, 1)) * f.x;
    bottom + (top - bottom) * f.y
}

/// Layered value noise in `0..1`.
pub fn fbm(position: Vec2, seed: u32, octaves: u32) -> f32 {
    let mut sum = 0.0;
    let mut total = 0.0;
    let mut amplitude = 1.0;
    let mut frequency = 1.0;
    for octave in 0..octaves {
        sum += value(position * frequency, seed.wrapping_add(octave)) * amplitude;
        total += amplitude;
        amplitude *= 0.5;
        frequency *= 2.0;
    }
    sum / total
}

/// Layered noise with sharp crests, in `0..1`.
pub fn ridged(position: Vec2, seed: u32, octaves: u32) -> f32 {
    let mut sum = 0.0;
    let mut total = 0.0;
    let mut amplitude = 1.0;
    let mut frequency = 1.0;
    for octave in 0..octaves {
        let noise = value(position * frequency, seed.wrapping_add(octave));
        let crest = 1.0 - (noise * 2.0 - 1.0).abs();
        sum += crest * crest * amplitude;
        total += amplitude;
        amplitude *= 0.5;
        frequency *= 2.0;
    }
    sum / total
}
