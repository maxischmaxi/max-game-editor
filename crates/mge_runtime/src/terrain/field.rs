//! Terrain data in memory, addressed across tile borders.

use bevy::math::{IVec2, Vec2, Vec3};
use bevy::platform::collections::{HashMap, HashSet};
use mge_format::{MAX_TERRAIN_LAYERS, TerrainDef, TerrainTile};

/// State of the tiles a group of edits touched, before and after.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerrainPatch {
    pub tiles: Vec<TilePatch>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TilePatch {
    pub coord: IVec2,
    pub before: Option<TerrainTile>,
    pub after: Option<TerrainTile>,
}

impl TerrainPatch {
    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// Rough memory use, for limiting the undo history.
    pub fn bytes(&self) -> usize {
        let size = |tile: &Option<TerrainTile>| {
            tile.as_ref().map_or(0, |tile| {
                tile.heights.len() * 4 + tile.weights.len() + tile.holes.len()
            })
        };
        self.tiles
            .iter()
            .map(|tile| size(&tile.before) + size(&tile.after))
            .sum()
    }
}

/// All tiles of a terrain.
///
/// Samples are addressed globally, sample `(x, z)` sits at `(x, z) * cell_size`
/// in the terrain's space. Samples on a tile border exist in every tile that
/// touches them, writes go through this type to keep them equal.
#[derive(Debug, Clone, Default)]
pub struct TerrainField {
    pub tile_size: f32,
    pub cells: u32,
    tiles: HashMap<IVec2, TerrainTile>,
    /// Tiles changed since [`TerrainField::take_changed`].
    changed: HashSet<IVec2>,
    /// First state of every tile touched since [`TerrainField::begin`].
    journal: Option<HashMap<IVec2, Option<TerrainTile>>>,
}

/// A rectangle of samples copied out of the field, for edits that read neighbours.
#[derive(Debug, Clone)]
pub struct Window {
    pub min: IVec2,
    pub size: IVec2,
    pub heights: Vec<f32>,
    /// False where no tile holds the sample.
    pub present: Vec<bool>,
}

impl Window {
    pub fn index(&self, x: i32, z: i32) -> usize {
        (x + z * self.size.x) as usize
    }

    /// Height at a window position, `None` outside the window or the terrain.
    pub fn get(&self, x: i32, z: i32) -> Option<f32> {
        if x < 0 || z < 0 || x >= self.size.x || z >= self.size.y {
            return None;
        }
        let index = self.index(x, z);
        self.present[index].then(|| self.heights[index])
    }
}

impl TerrainField {
    pub fn new(def: &TerrainDef) -> Self {
        Self {
            tile_size: def.tile_size,
            cells: def.cells.max(1),
            ..Self::default()
        }
    }

    pub fn cell_size(&self) -> f32 {
        self.tile_size / self.cells as f32
    }

    pub fn samples(&self) -> i32 {
        self.cells as i32 + 1
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    pub fn tile(&self, coord: IVec2) -> Option<&TerrainTile> {
        self.tiles.get(&coord)
    }

    pub fn tiles(&self) -> impl Iterator<Item = (IVec2, &TerrainTile)> {
        self.tiles.iter().map(|(coord, tile)| (*coord, tile))
    }

    pub fn coords(&self) -> Vec<IVec2> {
        let mut coords: Vec<_> = self.tiles.keys().copied().collect();
        coords.sort_by_key(|coord| (coord.y, coord.x));
        coords
    }

    /// Tile under a position in terrain space.
    pub fn coord_at(&self, position: Vec2) -> IVec2 {
        (position / self.tile_size).floor().as_ivec2()
    }

    /// Corner of a tile with the smallest coordinates.
    pub fn origin(&self, coord: IVec2) -> Vec2 {
        coord.as_vec2() * self.tile_size
    }

    // --- change tracking

    /// Starts collecting the tiles touched by the following edits.
    pub fn begin(&mut self) {
        if self.journal.is_none() {
            self.journal = Some(HashMap::default());
        }
    }

    /// Ends the group started by [`TerrainField::begin`].
    pub fn finish(&mut self) -> TerrainPatch {
        let Some(journal) = self.journal.take() else {
            return TerrainPatch::default();
        };
        let mut tiles = Vec::new();
        for (coord, before) in journal {
            if let Some(tile) = self.tiles.get_mut(&coord) {
                prune_planes(tile);
            }
            let after = self.tiles.get(&coord).cloned();
            if before != after {
                tiles.push(TilePatch {
                    coord,
                    before,
                    after,
                });
            }
        }
        tiles.sort_by_key(|tile| (tile.coord.y, tile.coord.x));
        TerrainPatch { tiles }
    }

    pub fn apply(&mut self, patch: &TerrainPatch) {
        for tile in &patch.tiles {
            self.put(tile.coord, tile.after.clone());
        }
    }

    pub fn revert(&mut self, patch: &TerrainPatch) {
        for tile in &patch.tiles {
            self.put(tile.coord, tile.before.clone());
        }
    }

    /// Tiles changed since the last call, including removed ones.
    pub fn take_changed(&mut self) -> Vec<IVec2> {
        self.changed.drain().collect()
    }

    fn touch(&mut self, coord: IVec2) {
        if let Some(journal) = &mut self.journal {
            journal
                .entry(coord)
                .or_insert_with(|| self.tiles.get(&coord).cloned());
        }
        self.changed.insert(coord);
    }

    fn put(&mut self, coord: IVec2, tile: Option<TerrainTile>) {
        self.touch(coord);
        match tile {
            Some(tile) => self.tiles.insert(coord, tile),
            None => self.tiles.remove(&coord),
        };
    }

    /// Inserts a tile as loaded from disk, without recording a change.
    pub fn load(&mut self, coord: IVec2, tile: TerrainTile) {
        self.tiles.insert(coord, tile);
    }

    /// Mutable access for edits that stay inside one tile.
    pub fn tile_mut(&mut self, coord: IVec2) -> Option<&mut TerrainTile> {
        if !self.tiles.contains_key(&coord) {
            return None;
        }
        self.touch(coord);
        self.tiles.get_mut(&coord)
    }

    pub fn remove(&mut self, coord: IVec2) {
        if self.tiles.contains_key(&coord) {
            self.put(coord, None);
        }
    }

    /// Creates a tile that continues the edges of its neighbours.
    pub fn ensure(&mut self, coord: IVec2) {
        if self.tiles.contains_key(&coord) {
            return;
        }
        let n = self.samples();
        let cells = self.cells as i32;
        let base = coord * cells;
        let mut tile = TerrainTile::flat(self.cells, 0.0);
        // height of the nearest sample on each neighbour's shared edge
        let edges = [
            (IVec2::NEG_X, 0),
            (IVec2::X, cells),
            (IVec2::NEG_Y, 0),
            (IVec2::Y, cells),
        ];
        for z in 0..n {
            for x in 0..n {
                let mut sum = 0.0;
                let mut total = 0.0;
                for (offset, edge) in edges {
                    if !self.tiles.contains_key(&(coord + offset)) {
                        continue;
                    }
                    let (on_edge, distance) = if offset.x != 0 {
                        (IVec2::new(edge, z), (x - edge).abs())
                    } else {
                        (IVec2::new(x, edge), (z - edge).abs())
                    };
                    let Some(height) = self.height(base + on_edge) else {
                        continue;
                    };
                    let weight = 1.0 / (distance as f32 + 0.5).powi(2);
                    sum += height * weight;
                    total += weight;
                }
                if total > 0.0 {
                    tile.heights[(x + z * n) as usize] = sum / total;
                }
            }
        }
        // samples shared with any neighbour, corners included, must match exactly
        for z in 0..n {
            for x in 0..n {
                if x != 0 && z != 0 && x != cells && z != cells {
                    continue;
                }
                if let Some(height) = self.height(base + IVec2::new(x, z)) {
                    tile.heights[(x + z * n) as usize] = height;
                }
            }
        }
        self.put(coord, Some(tile));
    }

    /// Creates every missing tile a circle reaches into.
    pub fn ensure_under(&mut self, center: Vec2, radius: f32) {
        let min = self.coord_at(center - radius);
        let max = self.coord_at(center + radius);
        for z in min.y..=max.y {
            for x in min.x..=max.x {
                let coord = IVec2::new(x, z);
                let origin = self.origin(coord);
                let nearest = center.clamp(origin, origin + self.tile_size);
                if nearest.distance(center) <= radius {
                    self.ensure(coord);
                }
            }
        }
    }

    // --- samples

    /// Tiles that could hold a global sample with its index inside them.
    fn holders(&self, sample: IVec2) -> impl Iterator<Item = (IVec2, usize)> + use<> {
        let cells = self.cells as i32;
        let n = cells + 1;
        let tile = sample.div_euclid(IVec2::splat(cells));
        let local = sample.rem_euclid(IVec2::splat(cells));
        let xs = [
            Some((tile.x, local.x)),
            (local.x == 0).then_some((tile.x - 1, cells)),
        ];
        let zs = [
            Some((tile.y, local.y)),
            (local.y == 0).then_some((tile.y - 1, cells)),
        ];
        zs.into_iter().flatten().flat_map(move |(tz, lz)| {
            xs.into_iter()
                .flatten()
                .map(move |(tx, lx)| (IVec2::new(tx, tz), (lx + lz * n) as usize))
        })
    }

    /// Height of a global sample, `None` where no tile exists.
    pub fn height(&self, sample: IVec2) -> Option<f32> {
        self.holders(sample)
            .find_map(|(coord, index)| self.tiles.get(&coord).map(|tile| tile.heights[index]))
    }

    /// Layer weights of a global sample.
    pub fn weights(&self, sample: IVec2) -> Option<[u8; MAX_TERRAIN_LAYERS]> {
        self.holders(sample).find_map(|(coord, index)| {
            let tile = self.tiles.get(&coord)?;
            Some(std::array::from_fn(|layer| tile.weight(layer as u8, index)))
        })
    }

    /// Global sample range of a tile, both ends included.
    fn span(&self, coord: IVec2) -> (IVec2, IVec2) {
        let min = coord * self.cells as i32;
        (min, min + self.cells as i32)
    }

    /// Tiles holding at least one sample of a range, both ends included.
    fn tiles_in(&self, min: IVec2, max: IVec2) -> Vec<IVec2> {
        let cells = IVec2::splat(self.cells as i32);
        // a sample on a border also belongs to the tile before it
        let first = (min - 1).div_euclid(cells);
        let last = max.div_euclid(cells);
        let mut coords = Vec::new();
        for z in first.y..=last.y {
            for x in first.x..=last.x {
                let coord = IVec2::new(x, z);
                if self.tiles.contains_key(&coord) {
                    coords.push(coord);
                }
            }
        }
        coords
    }

    /// Copies the heights of a sample range, both ends included.
    pub fn window(&self, min: IVec2, max: IVec2) -> Window {
        let size = (max - min + 1).max(IVec2::ZERO);
        let count = (size.x * size.y) as usize;
        let mut window = Window {
            min,
            size,
            heights: vec![0.0; count],
            present: vec![false; count],
        };
        let n = self.samples();
        for coord in self.tiles_in(min, max) {
            let tile = &self.tiles[&coord];
            let (tile_min, tile_max) = self.span(coord);
            let from = min.max(tile_min);
            let to = max.min(tile_max);
            for z in from.y..=to.y {
                for x in from.x..=to.x {
                    let local = IVec2::new(x, z) - tile_min;
                    let index = window.index(x - min.x, z - min.y);
                    window.heights[index] = tile.heights[(local.x + local.y * n) as usize];
                    window.present[index] = true;
                }
            }
        }
        window
    }

    /// Writes the heights of a window back, samples without a tile are dropped.
    pub fn write(&mut self, window: &Window) {
        let max = window.min + window.size - 1;
        let n = self.samples();
        for coord in self.tiles_in(window.min, max) {
            let (tile_min, tile_max) = self.span(coord);
            let from = window.min.max(tile_min);
            let to = max.min(tile_max);
            let differs = |tile: &TerrainTile| {
                (from.y..=to.y).any(|z| {
                    (from.x..=to.x).any(|x| {
                        let local = IVec2::new(x, z) - tile_min;
                        let index = window.index(x - window.min.x, z - window.min.y);
                        tile.heights[(local.x + local.y * n) as usize] != window.heights[index]
                    })
                })
            };
            if !differs(&self.tiles[&coord]) {
                continue;
            }
            self.touch(coord);
            let tile = self.tiles.get_mut(&coord).unwrap();
            for z in from.y..=to.y {
                for x in from.x..=to.x {
                    let local = IVec2::new(x, z) - tile_min;
                    let index = window.index(x - window.min.x, z - window.min.y);
                    tile.heights[(local.x + local.y * n) as usize] = window.heights[index];
                }
            }
        }
    }

    /// Runs `edit` for every sample of every tile inside a circle.
    ///
    /// `edit` gets the tile, the sample index inside it, the position of the
    /// sample and its distance to the center. Shared samples are visited once
    /// per tile and must be changed the same way each time.
    pub fn for_samples(
        &mut self,
        center: Vec2,
        radius: f32,
        mut edit: impl FnMut(&mut TerrainTile, usize, Vec2, f32),
    ) {
        let cell = self.cell_size();
        let min = ((center - radius) / cell).ceil().as_ivec2();
        let max = ((center + radius) / cell).floor().as_ivec2();
        let n = self.samples();
        for coord in self.tiles_in(min, max) {
            let (tile_min, tile_max) = self.span(coord);
            let from = min.max(tile_min);
            let to = max.min(tile_max);
            let mut tile = self.tiles.remove(&coord).unwrap();
            let mut original = None;
            for z in from.y..=to.y {
                for x in from.x..=to.x {
                    let position = IVec2::new(x, z).as_vec2() * cell;
                    let distance = position.distance(center);
                    if distance > radius {
                        continue;
                    }
                    if original.is_none() {
                        original = Some(tile.clone());
                    }
                    let local = IVec2::new(x, z) - tile_min;
                    edit(
                        &mut tile,
                        (local.x + local.y * n) as usize,
                        position,
                        distance,
                    );
                }
            }
            if let Some(original) = original.filter(|original| *original != tile) {
                // the journal wants the state before the edit
                self.tiles.insert(coord, original);
                self.touch(coord);
            }
            self.tiles.insert(coord, tile);
        }
    }

    // --- queries in terrain space

    fn cell_at(&self, position: Vec2) -> Option<(IVec2, &TerrainTile, IVec2, Vec2)> {
        let coord = self.coord_at(position);
        let tile = self.tiles.get(&coord)?;
        let local = (position - self.origin(coord)) / self.cell_size();
        let cell = local
            .floor()
            .as_ivec2()
            .clamp(IVec2::ZERO, IVec2::splat(self.cells as i32 - 1));
        Some((coord, tile, cell, local - cell.as_vec2()))
    }

    /// Whether the cell under a position is cut out or outside every tile.
    pub fn is_hole_at(&self, position: Vec2) -> bool {
        self.cell_at(position).is_none_or(|(_, tile, cell, _)| {
            tile.is_hole((cell.x + cell.y * self.cells as i32) as usize)
        })
    }

    /// Height of the surface, interpolated over the two triangles of a cell.
    pub fn height_at(&self, position: Vec2) -> Option<f32> {
        let (_, tile, cell, f) = self.cell_at(position)?;
        let n = self.samples();
        let at = |x: i32, z: i32| tile.heights[(cell.x + x + (cell.y + z) * n) as usize];
        let (h00, h10, h01, h11) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
        // the diagonal runs from (0, 1) to (1, 0), like in the mesh and the collider
        Some(if f.x + f.y <= 1.0 {
            h00 + f.x * (h10 - h00) + f.y * (h01 - h00)
        } else {
            h11 + (1.0 - f.x) * (h01 - h11) + (1.0 - f.y) * (h10 - h11)
        })
    }

    /// Smooth normal of the surface.
    pub fn normal_at(&self, position: Vec2) -> Option<Vec3> {
        let cell = self.cell_size();
        let here = self.height_at(position)?;
        let sample = |offset: Vec2| self.height_at(position + offset).unwrap_or(here);
        let dx = sample(Vec2::X * cell) - sample(Vec2::NEG_X * cell);
        let dz = sample(Vec2::Y * cell) - sample(Vec2::NEG_Y * cell);
        Some(Vec3::new(-dx, 2.0 * cell, -dz).normalize())
    }

    /// Normal at a global sample from its neighbours, one sided at the border.
    pub fn sample_normal(&self, sample: IVec2) -> Vec3 {
        let Some(here) = self.height(sample) else {
            return Vec3::Y;
        };
        let cell = self.cell_size();
        let slope = |axis: IVec2| {
            let before = self.height(sample - axis);
            let after = self.height(sample + axis);
            match (before, after) {
                (Some(before), Some(after)) => (after - before) / (2.0 * cell),
                (Some(before), None) => (here - before) / cell,
                (None, Some(after)) => (after - here) / cell,
                (None, None) => 0.0,
            }
        };
        Vec3::new(-slope(IVec2::X), 1.0, -slope(IVec2::Y)).normalize()
    }

    /// First point where a ray hits the surface, holes let it through.
    pub fn raycast(&self, origin: Vec3, direction: Vec3, max_distance: f32) -> Option<Vec3> {
        let direction = direction.try_normalize()?;
        let above = |point: Vec3| {
            let flat = Vec2::new(point.x, point.z);
            match self.height_at(flat) {
                Some(height) if !self.is_hole_at(flat) => Some(point.y - height),
                _ => None,
            }
        };
        // only the stretch over the tiles can hit anything
        let mut tiles = self.tiles.keys();
        let first = *tiles.next()?;
        let (low, high) = tiles.fold((first, first), |(low, high), coord| {
            (low.min(*coord), high.max(*coord))
        });
        let (low, high) = (self.origin(low), self.origin(high + IVec2::ONE));
        let (mut from, mut to) = (0.0f32, max_distance);
        for (start, pace, low, high) in [
            (origin.x, direction.x, low.x, high.x),
            (origin.z, direction.z, low.y, high.y),
        ] {
            if pace.abs() < 1e-6 {
                if start < low || start > high {
                    return None;
                }
                continue;
            }
            let (near, far) = ((low - start) / pace, (high - start) / pace);
            from = from.max(near.min(far));
            to = to.min(near.max(far));
        }
        if from > to {
            return None;
        }
        let step = self.cell_size() * 0.5;
        // one step earlier, a crossing needs a point above the ground first
        let from = (from - step).max(0.0);
        march(above, origin + direction * from, direction, step, to - from)
    }
}

/// Walks along a ray until it crosses a surface from above.
///
/// `above` tells how far a point is over the surface, `None` where there is none.
pub fn march(
    above: impl Fn(Vec3) -> Option<f32>,
    origin: Vec3,
    direction: Vec3,
    step: f32,
    max_distance: f32,
) -> Option<Vec3> {
    let mut previous: Option<f32> = None;
    let mut distance = 0.0;
    while distance <= max_distance {
        match above(origin + direction * distance) {
            None => previous = None,
            Some(gap) if gap > 0.0 => previous = Some(distance),
            Some(_) => {
                // started below the surface, only a crossing from above counts
                if let Some(from) = previous {
                    let (mut low, mut high) = (from, distance);
                    for _ in 0..16 {
                        let middle = (low + high) * 0.5;
                        match above(origin + direction * middle) {
                            Some(gap) if gap > 0.0 => low = middle,
                            _ => high = middle,
                        }
                    }
                    return Some(origin + direction * high);
                }
            }
        }
        distance += step.max(1e-3);
    }
    None
}

/// Makes sure a tile has a weight plane for a layer and returns its position.
pub(crate) fn ensure_plane(tile: &mut TerrainTile, layer: u8) -> usize {
    let samples = tile.heights.len();
    if tile.layer_ids.is_empty() && layer != 0 {
        // the implicit full coverage of layer 0 becomes a real plane
        tile.layer_ids.push(0);
        tile.weights = vec![255; samples];
    }
    match tile.layer_ids.iter().position(|id| *id == layer) {
        Some(index) => index,
        None => {
            let fill = if tile.layer_ids.is_empty() { 255 } else { 0 };
            tile.layer_ids.push(layer);
            tile.weights.extend(std::iter::repeat_n(fill, samples));
            tile.layer_ids.len() - 1
        }
    }
}

/// Drops weight planes nothing is painted on.
fn prune_planes(tile: &mut TerrainTile) {
    let samples = tile.heights.len();
    if samples == 0 {
        return;
    }
    let mut index = 0;
    while index < tile.layer_ids.len() {
        let range = index * samples..(index + 1) * samples;
        if tile.weights[range.clone()]
            .iter()
            .all(|weight| *weight == 0)
        {
            tile.weights.drain(range);
            tile.layer_ids.remove(index);
        } else {
            index += 1;
        }
    }
    if tile.layer_ids == [0] {
        tile.layer_ids.clear();
        tile.weights.clear();
    }
}
