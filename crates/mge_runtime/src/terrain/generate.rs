//! Fills a whole terrain with a generated landscape.

use bevy::math::{IVec2, Vec2};

use super::field::TerrainField;
use super::noise::{Rng, fbm, ridged};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Landscape {
    #[default]
    Hills,
    Mountains,
    Island,
    Flat,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GenerateSettings {
    pub landscape: Landscape,
    pub seed: u32,
    /// Height of the highest peaks in world units.
    pub height: f32,
    /// Size of the largest features in world units.
    pub feature_size: f32,
    /// Tiles along each edge, centered on the origin.
    pub tiles: IVec2,
    /// Number of water droplets per tile that carve the result, 0 for none.
    pub erosion: u32,
}

impl Default for GenerateSettings {
    fn default() -> Self {
        Self {
            landscape: Landscape::Hills,
            seed: 1,
            height: 24.0,
            feature_size: 96.0,
            tiles: IVec2::splat(4),
            erosion: 0,
        }
    }
}

impl GenerateSettings {
    /// First and last tile coordinate of the generated area.
    pub fn bounds(&self) -> (IVec2, IVec2) {
        let tiles = self.tiles.max(IVec2::ONE);
        let min = -(tiles / 2);
        (min, min + tiles - 1)
    }

    fn height_at(&self, position: Vec2, center: Vec2, half: Vec2) -> f32 {
        let p = position / self.feature_size.max(0.01);
        let shape = match self.landscape {
            Landscape::Flat => 0.0,
            Landscape::Hills => fbm(p, self.seed, 5),
            Landscape::Mountains => {
                let base = fbm(p * 0.5, self.seed, 3);
                ridged(p, self.seed.wrapping_add(17), 6) * (0.35 + 0.65 * base)
            }
            Landscape::Island => {
                let d = ((position - center) / half).length();
                let mask = (1.0 - d * d).clamp(0.0, 1.0);
                // below zero outside so the coast ends under a water plane
                fbm(p, self.seed, 5) * mask * mask.sqrt() - (1.0 - mask) * 0.15
            }
        };
        shape * self.height
    }
}

/// Replaces heights of the area with a landscape, creating missing tiles.
/// Painted layers, holes and scattered objects of existing tiles stay.
pub fn generate(field: &mut TerrainField, settings: &GenerateSettings) {
    let (min, max) = settings.bounds();
    for z in min.y..=max.y {
        for x in min.x..=max.x {
            field.ensure(IVec2::new(x, z));
        }
    }
    let cells = field.cells as i32;
    let cell = field.cell_size();
    let sample_min = min * cells;
    let sample_max = (max + 1) * cells;
    let low = sample_min.as_vec2() * cell;
    let high = sample_max.as_vec2() * cell;
    let center = (low + high) * 0.5;
    let half = (high - low) * 0.5;

    let mut window = field.window(sample_min, sample_max);
    for z in 0..window.size.y {
        for x in 0..window.size.x {
            let position = (window.min + IVec2::new(x, z)).as_vec2() * cell;
            let index = window.index(x, z);
            window.heights[index] = settings.height_at(position, center, half);
        }
    }
    if settings.erosion > 0 {
        let tiles = ((max.x - min.x + 1) * (max.y - min.y + 1)) as u32;
        let mut rng = Rng(settings.seed as u64 ^ 0x5eed_0000_0000);
        droplets(
            &mut window.heights,
            window.size,
            settings.erosion.saturating_mul(tiles),
            &mut rng,
        );
    }
    field.write(&window);
}

/// Hydraulic erosion with single droplets on a grid in cell units.
fn droplets(heights: &mut [f32], size: IVec2, count: u32, rng: &mut Rng) {
    const INERTIA: f32 = 0.05;
    const CAPACITY: f32 = 4.0;
    const MIN_SLOPE: f32 = 0.01;
    const ERODE: f32 = 0.3;
    const DEPOSIT: f32 = 0.3;
    const EVAPORATE: f32 = 0.02;
    const GRAVITY: f32 = 4.0;
    const LIFETIME: u32 = 48;
    if size.x < 3 || size.y < 3 {
        return;
    }
    let width = size.x as usize;
    let limit = Vec2::new(size.x as f32 - 1.001, size.y as f32 - 1.001);

    // height and gradient at a position inside a cell
    let sample = |heights: &[f32], p: Vec2| {
        let cell = p.floor();
        let f = p - cell;
        let i = cell.x as usize + cell.y as usize * width;
        let (h00, h10, h01, h11) = (
            heights[i],
            heights[i + 1],
            heights[i + width],
            heights[i + width + 1],
        );
        let gradient = Vec2::new(
            (h10 - h00) * (1.0 - f.y) + (h11 - h01) * f.y,
            (h01 - h00) * (1.0 - f.x) + (h11 - h10) * f.x,
        );
        let height = h00 * (1.0 - f.x) * (1.0 - f.y)
            + h10 * f.x * (1.0 - f.y)
            + h01 * (1.0 - f.x) * f.y
            + h11 * f.x * f.y;
        (height, gradient, i, f)
    };

    for _ in 0..count {
        let mut p = Vec2::new(rng.next_f32(), rng.next_f32()) * limit;
        let mut direction = Vec2::ZERO;
        let mut speed = 1.0f32;
        let mut water = 1.0f32;
        let mut sediment = 0.0f32;
        for _ in 0..LIFETIME {
            let (height, gradient, i, f) = sample(heights, p);
            direction = direction * INERTIA - gradient * (1.0 - INERTIA);
            if direction.length_squared() < 1e-12 {
                break;
            }
            direction = direction.normalize();
            let next = p + direction;
            if next.x < 0.0 || next.y < 0.0 || next.x > limit.x || next.y > limit.y {
                break;
            }
            let delta = sample(heights, next).0 - height;
            let capacity = (-delta).max(MIN_SLOPE) * speed * water * CAPACITY;
            let corners = [
                (i, (1.0 - f.x) * (1.0 - f.y)),
                (i + 1, f.x * (1.0 - f.y)),
                (i + width, (1.0 - f.x) * f.y),
                (i + width + 1, f.x * f.y),
            ];
            if sediment > capacity || delta > 0.0 {
                // going uphill fills the pit, otherwise drop the surplus
                let amount = if delta > 0.0 {
                    delta.min(sediment)
                } else {
                    (sediment - capacity) * DEPOSIT
                };
                sediment -= amount;
                for (index, weight) in corners {
                    heights[index] += amount * weight;
                }
            } else {
                let amount = ((capacity - sediment) * ERODE).min(-delta);
                sediment += amount;
                for (index, weight) in corners {
                    heights[index] -= amount * weight;
                }
            }
            speed = (speed * speed - delta * GRAVITY).max(0.0).sqrt();
            water *= 1.0 - EVAPORATE;
            p = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::TerrainDef;

    fn field() -> TerrainField {
        TerrainField::new(&TerrainDef {
            tile_size: 16.0,
            cells: 16,
            ..Default::default()
        })
    }

    #[test]
    fn generating_creates_the_tiles_and_is_repeatable() {
        let settings = GenerateSettings {
            tiles: IVec2::new(2, 3),
            erosion: 200,
            ..Default::default()
        };
        let mut a = field();
        generate(&mut a, &settings);
        assert_eq!(a.coords().len(), 6);
        let mut b = field();
        generate(&mut b, &settings);
        for coord in a.coords() {
            assert_eq!(a.tile(coord), b.tile(coord));
        }
        let heights = &a.tile(IVec2::ZERO).unwrap().heights;
        assert!(heights.iter().all(|h| h.is_finite()));
        assert!(heights.iter().any(|h| *h > 1.0));
    }

    #[test]
    fn generated_tiles_meet_at_their_edges() {
        let mut field = field();
        generate(&mut field, &GenerateSettings::default());
        let samples = field.samples() as usize;
        let left = field.tile(IVec2::new(-1, 0)).unwrap();
        let right = field.tile(IVec2::new(0, 0)).unwrap();
        for z in 0..samples {
            assert_eq!(
                left.heights[samples - 1 + z * samples],
                right.heights[z * samples]
            );
        }
    }
}
