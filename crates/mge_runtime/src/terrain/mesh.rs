use bevy::asset::RenderAssetUsages;
use bevy::math::{IVec2, Vec3};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use mge_format::{TerrainDef, TerrainTile};

/// Size and resolution shared by every tile of a terrain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileLayout {
    pub tile_size: f32,
    pub cells: u32,
}

impl TileLayout {
    pub fn of(def: &TerrainDef) -> Self {
        Self {
            tile_size: def.tile_size,
            cells: def.cells.max(1),
        }
    }

    pub fn cell_size(&self) -> f32 {
        self.tile_size / self.cells as f32
    }

    pub fn samples(&self) -> u32 {
        self.cells + 1
    }

    /// Center of a tile in the terrain's space, tile entities sit there.
    pub fn center(&self, coord: IVec2) -> Vec3 {
        let center = (coord.as_vec2() + 0.5) * self.tile_size;
        Vec3::new(center.x, 0.0, center.y)
    }

    /// Coarser meshes need a cell count the stride divides.
    pub fn stride(&self, lod: u32) -> u32 {
        let stride = 1 << lod;
        if self.cells.is_multiple_of(stride) && self.cells >= stride * 4 {
            stride
        } else {
            1
        }
    }
}

/// Mesh of one tile, centered on the tile.
///
/// Layer weights travel in existing attributes so no custom vertex shader is
/// needed: color holds layers 0-3, the two uv sets layers 4-5 and 6-7.
/// `neighbour` hands out the tiles around this one, their first row of samples
/// keeps the normals continuous across the border.
pub fn build_tile_mesh<'a>(
    layout: TileLayout,
    tile: &'a TerrainTile,
    neighbour: impl Fn(IVec2) -> Option<&'a TerrainTile>,
    stride: u32,
) -> Mesh {
    let cells = layout.cells as i32;
    let samples = cells + 1;
    let stride = stride.max(1) as i32;
    let side = cells / stride + 1;
    let cell = layout.cell_size();
    let half = layout.tile_size * 0.5;

    // height of any sample one step outside of the tile
    let height = |x: i32, z: i32| -> Option<f32> {
        // samples on the border belong to this tile
        let side = |value: i32| (value > cells) as i32 - (value < 0) as i32;
        let offset = IVec2::new(side(x), side(z));
        let (source, x, z) = if offset == IVec2::ZERO {
            (tile, x, z)
        } else {
            let other = neighbour(offset)?;
            (other, x - offset.x * cells, z - offset.y * cells)
        };
        source.heights.get((x + z * samples) as usize).copied()
    };
    let slope = |here: f32, before: Option<f32>, after: Option<f32>| match (before, after) {
        (Some(before), Some(after)) => (after - before) / (2.0 * cell),
        (Some(before), None) => (here - before) / cell,
        (None, Some(after)) => (after - here) / cell,
        (None, None) => 0.0,
    };

    let count = (side * side) as usize;
    let mut positions = Vec::with_capacity(count);
    let mut normals = Vec::with_capacity(count);
    let mut colors = Vec::with_capacity(count);
    let mut uv_a = Vec::with_capacity(count);
    let mut uv_b = Vec::with_capacity(count);
    for j in 0..side {
        for i in 0..side {
            let (x, z) = (i * stride, j * stride);
            let sample = (x + z * samples) as usize;
            let here = tile.heights.get(sample).copied().unwrap_or(0.0);
            positions.push([x as f32 * cell - half, here, z as f32 * cell - half]);
            let dx = slope(here, height(x - 1, z), height(x + 1, z));
            let dz = slope(here, height(x, z - 1), height(x, z + 1));
            normals.push(Vec3::new(-dx, 1.0, -dz).normalize().to_array());
            let weight = |layer: u8| tile.weight(layer, sample) as f32 / 255.0;
            colors.push([weight(0), weight(1), weight(2), weight(3)]);
            uv_a.push([weight(4), weight(5)]);
            uv_b.push([weight(6), weight(7)]);
        }
    }

    // a coarse cell is only cut out if everything below it is
    let is_hole = |i: i32, j: i32| {
        !tile.holes.is_empty()
            && (0..stride).all(|dz| {
                (0..stride).all(|dx| {
                    tile.is_hole(((i * stride + dx) + (j * stride + dz) * cells) as usize)
                })
            })
    };
    let mut indices: Vec<u32> = Vec::with_capacity(((side - 1) * (side - 1) * 6) as usize);
    let vertex = |i: i32, j: i32| (i + j * side) as u32;
    for j in 0..side - 1 {
        for i in 0..side - 1 {
            if is_hole(i, j) {
                continue;
            }
            let (p00, p10) = (vertex(i, j), vertex(i + 1, j));
            let (p01, p11) = (vertex(i, j + 1), vertex(i + 1, j + 1));
            // same diagonal as the collider and `TerrainField::height_at`
            indices.extend([p00, p01, p10, p10, p01, p11]);
        }
    }

    if stride > 1 {
        // skirts hide the cracks between tiles of different detail
        let depth = stride as f32 * cell * 1.5;
        let mut border = Vec::with_capacity((side * 4) as usize);
        border.extend((0..side).map(|i| vertex(i, 0)));
        border.extend((1..side).map(|j| vertex(side - 1, j)));
        border.extend((0..side - 1).rev().map(|i| vertex(i, side - 1)));
        border.extend((0..side - 1).rev().map(|j| vertex(0, j)));
        let first = positions.len() as u32;
        for &top in &border {
            let top = top as usize;
            let [x, y, z] = positions[top];
            positions.push([x, y - depth, z]);
            normals.push(normals[top]);
            colors.push(colors[top]);
            uv_a.push(uv_a[top]);
            uv_b.push(uv_b[top]);
        }
        for step in 0..border.len() - 1 {
            let (a, b) = (border[step], border[step + 1]);
            let (low_a, low_b) = (first + step as u32, first + step as u32 + 1);
            // both windings, a skirt is seen from either side
            indices.extend([a, b, low_b, a, low_b, low_a]);
            indices.extend([a, low_b, b, a, low_a, low_b]);
        }
    }

    let positions_len = positions.len();
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv_a);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, uv_b);
    // a tile rarely has more vertices than 16 bits can address
    mesh.insert_indices(if positions_len <= usize::from(u16::MAX) + 1 {
        Indices::U16(indices.into_iter().map(|index| index as u16).collect())
    } else {
        Indices::U32(indices)
    });
    mesh
}

#[cfg(test)]
mod tests {
    use bevy::mesh::VertexAttributeValues;

    use super::*;

    const LAYOUT: TileLayout = TileLayout {
        tile_size: 16.0,
        cells: 8,
    };

    /// A tile of a slope rising along x that continues across tiles.
    fn slope(coord: IVec2) -> TerrainTile {
        let mut tile = TerrainTile::flat(LAYOUT.cells, 0.0);
        let samples = LAYOUT.samples() as i32;
        for z in 0..samples {
            for x in 0..samples {
                let global = x + coord.x * LAYOUT.cells as i32;
                tile.heights[(x + z * samples) as usize] = (global * global) as f32 * 0.1;
            }
        }
        tile
    }

    fn floats3(mesh: &Mesh, attribute: bevy::mesh::MeshVertexAttribute) -> Vec<[f32; 3]> {
        match mesh.attribute(attribute) {
            Some(VertexAttributeValues::Float32x3(values)) => values.clone(),
            _ => panic!("missing attribute"),
        }
    }

    #[test]
    fn normals_match_across_a_border() {
        let (left, right) = (slope(IVec2::ZERO), slope(IVec2::X));
        let left_mesh = build_tile_mesh(
            LAYOUT,
            &left,
            |offset| (offset == IVec2::X).then_some(&right),
            1,
        );
        let right_mesh = build_tile_mesh(
            LAYOUT,
            &right,
            |offset| (offset == IVec2::NEG_X).then_some(&left),
            1,
        );
        let side = LAYOUT.samples() as usize;
        let left_normals = floats3(&left_mesh, Mesh::ATTRIBUTE_NORMAL);
        let right_normals = floats3(&right_mesh, Mesh::ATTRIBUTE_NORMAL);
        for z in 0..side {
            let a = Vec3::from(left_normals[side - 1 + z * side]);
            let b = Vec3::from(right_normals[z * side]);
            assert!(a.distance(b) < 1e-5, "{a} != {b}");
            assert!(a.x < -0.1);
        }
    }

    #[test]
    fn the_mesh_is_centered_and_faces_up() {
        let tile = TerrainTile::flat(LAYOUT.cells, 3.0);
        let mesh = build_tile_mesh(LAYOUT, &tile, |_| None, 1);
        let positions = floats3(&mesh, Mesh::ATTRIBUTE_POSITION);
        assert_eq!(positions[0], [-8.0, 3.0, -8.0]);
        assert_eq!(*positions.last().unwrap(), [8.0, 3.0, 8.0]);
        let indices: Vec<usize> = mesh.indices().expect("missing indices").iter().collect();
        let corner = |index: usize| Vec3::from(positions[index]);
        let (a, b, c) = (corner(indices[0]), corner(indices[1]), corner(indices[2]));
        assert!((b - a).cross(c - a).y > 0.0);
    }

    #[test]
    fn holes_are_left_out() {
        let mut tile = TerrainTile::flat(LAYOUT.cells, 0.0);
        let full = build_tile_mesh(LAYOUT, &tile, |_| None, 1);
        tile.set_hole(LAYOUT.cells, 3, true);
        tile.set_hole(LAYOUT.cells, 12, true);
        let cut = build_tile_mesh(LAYOUT, &tile, |_| None, 1);
        assert_eq!(full.indices().unwrap().len(), 8 * 8 * 6);
        assert_eq!(cut.indices().unwrap().len(), (8 * 8 - 2) * 6);
        // one fine hole does not open a coarse cell
        let coarse = build_tile_mesh(LAYOUT, &tile, |_| None, 2);
        let skirt = 4 * 4 * 12;
        assert_eq!(coarse.indices().unwrap().len(), 4 * 4 * 6 + skirt);
    }

    #[test]
    fn coarse_meshes_get_a_skirt() {
        let tile = TerrainTile::flat(LAYOUT.cells, 0.0);
        let coarse = build_tile_mesh(LAYOUT, &tile, |_| None, LAYOUT.stride(1));
        let positions = floats3(&coarse, Mesh::ATTRIBUTE_POSITION);
        assert_eq!(positions.len(), 5 * 5 + 4 * 4 + 1);
        assert!(positions.iter().any(|position| position[1] < 0.0));
        // too few cells for the coarsest level
        assert_eq!(LAYOUT.stride(2), 1);
    }
}
