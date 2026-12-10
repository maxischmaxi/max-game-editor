//! Brush edits of a [`TerrainField`].

use bevy::math::{IVec2, Vec2, Vec3};
use mge_format::{MAX_TERRAIN_LAYERS, ScatterInstance, TerrainTile};

use super::field::{TerrainField, ensure_plane};
use super::noise::{Rng, fbm};

/// Most scattered objects a single tile keeps.
pub const MAX_INSTANCES_PER_TILE: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Brush {
    /// Radius in world units.
    pub radius: f32,
    /// How fast the brush works, the unit depends on the edit.
    pub strength: f32,
    /// Part of the radius with full strength, the rest fades out.
    pub hardness: f32,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            radius: 8.0,
            strength: 0.5,
            hardness: 0.3,
        }
    }
}

impl Brush {
    /// Strength at a distance from the center, 0 to 1.
    pub fn falloff(&self, distance: f32) -> f32 {
        let inner = self.radius * self.hardness.clamp(0.0, 0.99);
        if distance <= inner {
            return 1.0;
        }
        let t = ((self.radius - distance) / (self.radius - inner)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

/// What a brush does where it touches the terrain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BrushEdit {
    /// Moves the surface up, or down with a negative direction.
    Raise {
        direction: f32,
    },
    Smooth,
    /// Pulls the surface towards a height.
    Flatten {
        height: f32,
    },
    /// Adds noise with features of about `scale` world units.
    Noise {
        scale: f32,
        seed: u32,
    },
    /// Lets material slide down slopes steeper than `talus` radians.
    Erode {
        talus: f32,
    },
    /// Paints a material layer, or removes it with `erase`.
    Paint {
        layer: u8,
        erase: bool,
    },
    /// Cuts cells out, or closes them again.
    Hole {
        open: bool,
    },
    /// Places objects of a kind until `density` per 100 square units is reached.
    Scatter {
        kind: u16,
        density: f32,
        scale: (f32, f32),
        random_yaw: bool,
    },
    /// Removes scattered objects, of one kind or of all.
    Unscatter {
        kind: Option<u16>,
    },
}

/// Fastest a sculpting brush moves the surface, in world units per second.
const RAISE_SPEED: f32 = 30.0;

/// Applies one step of a stroke at `center`, `dt` is the time since the last step.
pub fn apply(
    field: &mut TerrainField,
    edit: BrushEdit,
    brush: Brush,
    center: Vec2,
    dt: f32,
    rng: &mut Rng,
) {
    let rate = (brush.strength * dt).max(0.0);
    match edit {
        BrushEdit::Raise { direction } => {
            let amount = direction * rate * RAISE_SPEED;
            field.for_samples(center, brush.radius, |tile, index, _, distance| {
                tile.heights[index] += amount * brush.falloff(distance);
            });
        }
        BrushEdit::Flatten { height } => {
            let blend = (rate * 8.0).min(1.0);
            field.for_samples(center, brush.radius, |tile, index, _, distance| {
                let current = tile.heights[index];
                tile.heights[index] =
                    current + (height - current) * blend * brush.falloff(distance);
            });
        }
        BrushEdit::Noise { scale, seed } => {
            let amount = rate * RAISE_SPEED;
            let frequency = 1.0 / scale.max(0.01);
            field.for_samples(center, brush.radius, |tile, index, position, distance| {
                let noise = fbm(position * frequency, seed, 4) * 2.0 - 1.0;
                tile.heights[index] += noise * amount * brush.falloff(distance);
            });
        }
        BrushEdit::Smooth => smooth(field, brush, center, (rate * 10.0).min(1.0)),
        BrushEdit::Erode { talus } => erode(field, brush, center, (rate * 6.0).min(1.0), talus),
        BrushEdit::Paint { layer, erase } => paint(field, brush, center, rate * 8.0, layer, erase),
        BrushEdit::Hole { open } => hole(field, brush, center, open),
        BrushEdit::Scatter {
            kind,
            density,
            scale,
            random_yaw,
        } => scatter(field, brush, center, kind, density, scale, random_yaw, rng),
        BrushEdit::Unscatter { kind } => unscatter(field, brush, center, kind),
    }
}

/// Window of samples around a brush with a border for reading neighbours.
fn brush_window(field: &TerrainField, brush: Brush, center: Vec2) -> super::field::Window {
    let cell = field.cell_size();
    let min = ((center - brush.radius) / cell).floor().as_ivec2() - 1;
    let max = ((center + brush.radius) / cell).ceil().as_ivec2() + 1;
    field.window(min, max)
}

fn smooth(field: &mut TerrainField, brush: Brush, center: Vec2, blend: f32) {
    let cell = field.cell_size();
    let source = brush_window(field, brush, center);
    let mut window = source.clone();
    for z in 0..source.size.y {
        for x in 0..source.size.x {
            let Some(height) = source.get(x, z) else {
                continue;
            };
            let position = (source.min + IVec2::new(x, z)).as_vec2() * cell;
            let weight = brush.falloff(position.distance(center));
            if position.distance(center) > brush.radius {
                continue;
            }
            let mut sum = 0.0;
            let mut count = 0.0;
            for dz in -1..=1 {
                for dx in -1..=1 {
                    if let Some(neighbour) = source.get(x + dx, z + dz) {
                        sum += neighbour;
                        count += 1.0;
                    }
                }
            }
            let index = window.index(x, z);
            window.heights[index] = height + (sum / count - height) * blend * weight;
        }
    }
    field.write(&window);
}

/// Thermal erosion, material slides to the lowest neighbour of too steep slopes.
fn erode(field: &mut TerrainField, brush: Brush, center: Vec2, blend: f32, talus: f32) {
    let cell = field.cell_size();
    let mut window = brush_window(field, brush, center);
    const NEIGHBOURS: [(i32, i32); 8] = [
        (-1, 0),
        (1, 0),
        (0, -1),
        (0, 1),
        (-1, -1),
        (1, -1),
        (-1, 1),
        (1, 1),
    ];
    for _ in 0..3 {
        let source = window.clone();
        for z in 0..source.size.y {
            for x in 0..source.size.x {
                let Some(height) = source.get(x, z) else {
                    continue;
                };
                let position = (source.min + IVec2::new(x, z)).as_vec2() * cell;
                let distance = position.distance(center);
                if distance > brush.radius {
                    continue;
                }
                // steepest way down
                let mut best: Option<(i32, i32, f32)> = None;
                for (dx, dz) in NEIGHBOURS {
                    let Some(neighbour) = source.get(x + dx, z + dz) else {
                        continue;
                    };
                    let run = cell * ((dx * dx + dz * dz) as f32).sqrt();
                    let excess = height - neighbour - talus.tan() * run;
                    if excess > best.map_or(0.0, |(_, _, excess)| excess) {
                        best = Some((dx, dz, excess));
                    }
                }
                if let Some((dx, dz, excess)) = best {
                    let moved = excess * 0.5 * blend * brush.falloff(distance);
                    let from = window.index(x, z);
                    let to = window.index(x + dx, z + dz);
                    window.heights[from] -= moved;
                    window.heights[to] += moved;
                }
            }
        }
    }
    field.write(&window);
}

fn paint(field: &mut TerrainField, brush: Brush, center: Vec2, rate: f32, layer: u8, erase: bool) {
    if layer as usize >= MAX_TERRAIN_LAYERS {
        return;
    }
    field.for_samples(center, brush.radius, |tile, index, _, distance| {
        let falloff = brush.falloff(distance);
        if falloff < 0.02 {
            return;
        }
        // at least one step, small amounts would round away forever otherwise
        let amount = (rate * falloff * 255.0).round().clamp(1.0, 255.0) as i32;
        paint_sample(tile, index, layer, if erase { -amount } else { amount });
    });
}

/// Changes the weight of a layer at a sample and rescales the others to sum 255.
fn paint_sample(tile: &mut TerrainTile, index: usize, layer: u8, amount: i32) {
    let samples = tile.heights.len();
    let plane = ensure_plane(tile, layer);
    let current = tile.weights[plane * samples + index] as i32;
    let target = (current + amount).clamp(0, 255);
    let others: i32 = (0..tile.layer_ids.len())
        .filter(|other| *other != plane)
        .map(|other| tile.weights[other * samples + index] as i32)
        .sum();
    if others == 0 {
        // nothing to give the weight to or take it from
        if amount > 0 {
            tile.weights[plane * samples + index] = 255;
        }
        return;
    }
    let rest = 255 - target;
    let mut given = 0;
    let mut largest = (0, usize::MAX);
    for other in 0..tile.layer_ids.len() {
        if other == plane {
            continue;
        }
        let slot = other * samples + index;
        let scaled = tile.weights[slot] as i32 * rest / others;
        tile.weights[slot] = scaled as u8;
        given += scaled;
        if scaled >= largest.0 {
            largest = (scaled, slot);
        }
    }
    // rounding leftovers go to the strongest other layer
    if largest.1 != usize::MAX {
        tile.weights[largest.1] = (largest.0 + rest - given) as u8;
    }
    tile.weights[plane * samples + index] = target as u8;
}

fn hole(field: &mut TerrainField, brush: Brush, center: Vec2, open: bool) {
    let cell = field.cell_size();
    let cells = field.cells;
    let min = field.coord_at(center - brush.radius);
    let max = field.coord_at(center + brush.radius);
    for tz in min.y..=max.y {
        for tx in min.x..=max.x {
            let coord = IVec2::new(tx, tz);
            let Some(tile) = field.tile(coord) else {
                continue;
            };
            let origin = field.origin(coord);
            let mut edits = Vec::new();
            for z in 0..cells {
                for x in 0..cells {
                    let middle = origin + (Vec2::new(x as f32, z as f32) + 0.5) * cell;
                    let index = (x + z * cells) as usize;
                    if middle.distance(center) <= brush.radius && tile.is_hole(index) != open {
                        edits.push(index);
                    }
                }
            }
            if edits.is_empty() {
                continue;
            }
            let tile = field.tile_mut(coord).unwrap();
            for index in edits {
                tile.set_hole(cells, index, open);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn scatter(
    field: &mut TerrainField,
    brush: Brush,
    center: Vec2,
    kind: u16,
    density: f32,
    scale: (f32, f32),
    random_yaw: bool,
    rng: &mut Rng,
) {
    let area = std::f32::consts::PI * brush.radius * brush.radius;
    let wanted = (density * area / 100.0).round() as usize;
    let existing = count_instances(field, center, brush.radius, kind);
    // a few per step so holding the brush fills the circle gradually
    let batch = wanted
        .saturating_sub(existing)
        .min(wanted.div_ceil(8).max(1));
    for _ in 0..batch {
        let angle = rng.next_f32() * std::f32::consts::TAU;
        let distance = rng.next_f32().sqrt() * brush.radius;
        let position = center + Vec2::from_angle(angle) * distance;
        if field.is_hole_at(position) {
            continue;
        }
        let coord = field.coord_at(position);
        let origin = field.origin(coord);
        let instance = ScatterInstance {
            kind,
            x: position.x - origin.x,
            z: position.y - origin.y,
            yaw: if random_yaw {
                rng.next_f32() * std::f32::consts::TAU
            } else {
                0.0
            },
            scale: scale.0 + (scale.1 - scale.0) * rng.next_f32(),
        };
        let full = field
            .tile(coord)
            .is_none_or(|tile| tile.instances.len() >= MAX_INSTANCES_PER_TILE);
        if full {
            continue;
        }
        field.tile_mut(coord).unwrap().instances.push(instance);
    }
}

fn count_instances(field: &TerrainField, center: Vec2, radius: f32, kind: u16) -> usize {
    let min = field.coord_at(center - radius);
    let max = field.coord_at(center + radius);
    let mut count = 0;
    for tz in min.y..=max.y {
        for tx in min.x..=max.x {
            let coord = IVec2::new(tx, tz);
            let Some(tile) = field.tile(coord) else {
                continue;
            };
            let origin = field.origin(coord);
            count += tile
                .instances
                .iter()
                .filter(|instance| {
                    instance.kind == kind
                        && (origin + Vec2::new(instance.x, instance.z)).distance(center) <= radius
                })
                .count();
        }
    }
    count
}

fn unscatter(field: &mut TerrainField, brush: Brush, center: Vec2, kind: Option<u16>) {
    let min = field.coord_at(center - brush.radius);
    let max = field.coord_at(center + brush.radius);
    for tz in min.y..=max.y {
        for tx in min.x..=max.x {
            let coord = IVec2::new(tx, tz);
            let origin = field.origin(coord);
            let hit = |instance: &ScatterInstance| {
                kind.is_none_or(|kind| kind == instance.kind)
                    && (origin + Vec2::new(instance.x, instance.z)).distance(center) <= brush.radius
            };
            if !field
                .tile(coord)
                .is_some_and(|tile| tile.instances.iter().any(hit))
            {
                continue;
            }
            let tile = field.tile_mut(coord).unwrap();
            tile.instances.retain(|instance| !hit(instance));
        }
    }
}

/// Blends a straight slope between two points into the terrain.
pub fn ramp(field: &mut TerrainField, brush: Brush, from: Vec3, to: Vec3) {
    let a = Vec2::new(from.x, from.z);
    let b = Vec2::new(to.x, to.z);
    let along = b - a;
    let length = along.length_squared();
    if length < 1e-6 {
        return;
    }
    let middle = (a + b) * 0.5;
    let reach = along.length() * 0.5 + brush.radius;
    field.for_samples(middle, reach, |tile, index, position, _| {
        let t = ((position - a).dot(along) / length).clamp(0.0, 1.0);
        let distance = position.distance(a + along * t);
        if distance > brush.radius {
            return;
        }
        let target = from.y + (to.y - from.y) * t;
        let current = tile.heights[index];
        tile.heights[index] = current + (target - current) * brush.falloff(distance);
    });
}

/// Removes references to a scatter kind and shifts the ones after it.
pub fn remove_scatter_kind(field: &mut TerrainField, kind: u16) {
    for coord in field.coords() {
        if !field
            .tile(coord)
            .is_some_and(|tile| tile.instances.iter().any(|i| i.kind >= kind))
        {
            continue;
        }
        let tile = field.tile_mut(coord).unwrap();
        tile.instances.retain(|instance| instance.kind != kind);
        for instance in &mut tile.instances {
            if instance.kind > kind {
                instance.kind -= 1;
            }
        }
    }
}

/// Removes a layer, its weight goes to the remaining layers of each sample.
pub fn remove_layer(field: &mut TerrainField, layer: u8) {
    for coord in field.coords() {
        // a tile without the layer or a higher one stays as it is, not
        // marked changed
        let touched = (field.tile(coord))
            .is_some_and(|tile| tile.layer_ids.iter().any(|id| *id >= layer));
        if !touched {
            continue;
        }
        let Some(tile) = field.tile_mut(coord) else {
            continue;
        };
        let samples = tile.heights.len();
        if tile.layer_ids.is_empty() {
            // implicit layer 0 stays layer 0 unless that is the removed one
            continue;
        }
        if let Some(plane) = tile.layer_ids.iter().position(|id| *id == layer) {
            for index in 0..samples {
                let weight = tile.weights[plane * samples + index] as i32;
                if weight > 0 {
                    paint_sample(tile, index, layer, -weight);
                }
            }
            tile.weights.drain(plane * samples..(plane + 1) * samples);
            tile.layer_ids.remove(plane);
        }
        for id in &mut tile.layer_ids {
            if *id > layer {
                *id -= 1;
            }
        }
        // samples that only had the removed layer fall back to the first plane
        if !tile.layer_ids.is_empty() {
            for index in 0..samples {
                let sum: u32 = (0..tile.layer_ids.len())
                    .map(|plane| tile.weights[plane * samples + index] as u32)
                    .sum();
                if sum == 0 {
                    tile.weights[index] = 255;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::TerrainDef;

    fn field() -> TerrainField {
        let mut field = TerrainField::new(&TerrainDef {
            tile_size: 16.0,
            cells: 16,
            ..Default::default()
        });
        field.ensure(IVec2::new(0, 0));
        field.ensure(IVec2::new(-1, 0));
        field.take_changed();
        field
    }

    fn seam_matches(field: &TerrainField) -> bool {
        let samples = field.samples() as usize;
        let left = field.tile(IVec2::new(-1, 0)).unwrap();
        let right = field.tile(IVec2::new(0, 0)).unwrap();
        (0..samples).all(|z| left.heights[samples - 1 + z * samples] == right.heights[z * samples])
    }

    #[test]
    fn sculpting_across_a_border_keeps_both_tiles_joined() {
        let mut field = field();
        let mut rng = Rng(1);
        let brush = Brush::default();
        let center = Vec2::new(0.5, 8.0);
        for edit in [
            BrushEdit::Raise { direction: 1.0 },
            BrushEdit::Noise {
                scale: 4.0,
                seed: 3,
            },
            BrushEdit::Smooth,
            BrushEdit::Erode { talus: 0.3 },
            BrushEdit::Flatten { height: 2.0 },
        ] {
            apply(&mut field, edit, brush, center, 0.1, &mut rng);
            assert!(seam_matches(&field), "{edit:?}");
        }
        assert!(field.height_at(center).unwrap() > 0.5);
        assert_eq!(field.take_changed().len(), 2);
    }

    #[test]
    fn a_stroke_can_be_undone_and_redone() {
        let mut field = field();
        let before = field.clone();
        field.begin();
        apply(
            &mut field,
            BrushEdit::Raise { direction: 1.0 },
            Brush::default(),
            Vec2::new(8.0, 8.0),
            0.1,
            &mut Rng(1),
        );
        let patch = field.finish();
        assert_eq!(patch.tiles.len(), 1);
        let after = field.tile(IVec2::ZERO).cloned();
        field.revert(&patch);
        assert_eq!(field.tile(IVec2::ZERO), before.tile(IVec2::ZERO));
        field.apply(&patch);
        assert_eq!(field.tile(IVec2::ZERO).cloned(), after);
    }

    #[test]
    fn painted_weights_always_add_up() {
        let mut field = field();
        let brush = Brush::default();
        let center = Vec2::new(8.0, 8.0);
        for (layer, erase) in [(1, false), (2, false), (1, true), (3, false)] {
            for _ in 0..5 {
                apply(
                    &mut field,
                    BrushEdit::Paint { layer, erase },
                    brush,
                    center,
                    0.03,
                    &mut Rng(1),
                );
            }
        }
        let tile = field.tile(IVec2::ZERO).unwrap();
        let samples = tile.heights.len();
        for index in 0..samples {
            let sum: u32 = (0..tile.layer_ids.len())
                .map(|plane| tile.weights[plane * samples + index] as u32)
                .sum();
            assert_eq!(sum, 255);
        }
        let middle = 8 + 8 * 17;
        assert!(tile.weight(3, middle) > 0);
    }

    #[test]
    fn holes_let_rays_through() {
        let mut field = field();
        let down = Vec3::NEG_Y;
        let origin = Vec3::new(8.3, 10.0, 8.3);
        let hit = field.raycast(origin, down, 100.0).unwrap();
        assert!(hit.y.abs() < 1e-3);
        apply(
            &mut field,
            BrushEdit::Hole { open: true },
            Brush {
                radius: 3.0,
                ..Default::default()
            },
            Vec2::new(8.0, 8.0),
            0.1,
            &mut Rng(1),
        );
        assert!(field.is_hole_at(Vec2::new(8.3, 8.3)));
        assert!(field.raycast(origin, down, 100.0).is_none());
    }

    #[test]
    fn scattering_fills_up_to_the_density_and_can_be_erased() {
        let mut field = field();
        let brush = Brush {
            radius: 4.0,
            ..Default::default()
        };
        let center = Vec2::new(8.0, 8.0);
        let edit = BrushEdit::Scatter {
            kind: 0,
            density: 20.0,
            scale: (0.5, 1.5),
            random_yaw: true,
        };
        let mut rng = Rng(7);
        for _ in 0..50 {
            apply(&mut field, edit, brush, center, 0.1, &mut rng);
        }
        let count = field.tile(IVec2::ZERO).unwrap().instances.len();
        assert_eq!(count, 10);
        apply(
            &mut field,
            BrushEdit::Unscatter { kind: None },
            brush,
            center,
            0.1,
            &mut rng,
        );
        assert!(field.tile(IVec2::ZERO).unwrap().instances.is_empty());
    }

    #[test]
    fn a_ramp_connects_two_heights() {
        let mut field = field();
        ramp(
            &mut field,
            Brush {
                radius: 2.0,
                hardness: 0.9,
                ..Default::default()
            },
            Vec3::new(2.0, 0.0, 8.0),
            Vec3::new(12.0, 5.0, 8.0),
        );
        let middle = field.height_at(Vec2::new(7.0, 8.0)).unwrap();
        assert!((middle - 2.5).abs() < 0.05, "{middle}");
    }

    #[test]
    fn removing_a_layer_leaves_tiles_without_it_alone() {
        let mut field = field();
        remove_layer(&mut field, 1);
        assert!(field.take_changed().is_empty());
    }
}
