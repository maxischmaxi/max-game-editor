use std::collections::{HashMap, HashSet};

use bevy_math::{IVec3, Vec3};

use crate::bounds;

/// Triangle mesh with fewer triangles.
///
/// Vertices closer than `max_error` are merged. With a `target` above zero the
/// merge distance grows until the triangle count fits.
pub fn simplify(
    vertices: &[Vec3],
    indices: &[[u32; 3]],
    target: u32,
    max_error: f32,
) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let max_error = max_error.max(0.0);
    let mut best = cluster(vertices, indices, max_error);
    let target = target as usize;
    if target == 0 || best.1.len() <= target {
        return best;
    }

    let (min, max) = bounds(vertices);
    let mut fine = max_error;
    let mut coarse = (max - min).max_element().max(f32::EPSILON) * 2.0;
    best = cluster(vertices, indices, coarse);
    for _ in 0..24 {
        let cell = (fine + coarse) * 0.5;
        let candidate = cluster(vertices, indices, cell);
        if candidate.1.len() <= target {
            coarse = cell;
            best = candidate;
        } else {
            fine = cell;
        }
    }
    best
}

/// Merges all vertices of a grid cell into their average.
fn cluster(vertices: &[Vec3], indices: &[[u32; 3]], cell: f32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    if cell <= 0.0 {
        return compact(vertices, indices);
    }
    let (min, _) = bounds(vertices);
    let mut cells: HashMap<IVec3, u32> = HashMap::new();
    let mut sums: Vec<(Vec3, f32)> = Vec::new();
    let remap: Vec<u32> = vertices
        .iter()
        .map(|vertex| {
            let key = ((*vertex - min) / cell).floor().as_ivec3();
            let index = *cells.entry(key).or_insert_with(|| {
                sums.push((Vec3::ZERO, 0.0));
                sums.len() as u32 - 1
            });
            let sum = &mut sums[index as usize];
            sum.0 += *vertex;
            sum.1 += 1.0;
            index
        })
        .collect();
    let merged: Vec<Vec3> = sums.iter().map(|(sum, count)| *sum / *count).collect();

    let mut seen = HashSet::new();
    let indices: Vec<[u32; 3]> = indices
        .iter()
        .map(|triangle| triangle.map(|index| remap[index as usize]))
        .filter(|[a, b, c]| a != b && b != c && a != c)
        .filter(|triangle| {
            let mut key = *triangle;
            key.sort_unstable();
            seen.insert(key)
        })
        .collect();
    compact(&merged, &indices)
}

/// Drops vertices no triangle uses.
pub(crate) fn compact(vertices: &[Vec3], indices: &[[u32; 3]]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut remap = vec![u32::MAX; vertices.len()];
    let mut kept = Vec::new();
    let indices = indices
        .iter()
        .map(|triangle| {
            triangle.map(|index| {
                let slot = &mut remap[index as usize];
                if *slot == u32::MAX {
                    *slot = kept.len() as u32;
                    kept.push(vertices[index as usize]);
                }
                *slot
            })
        })
        .collect();
    (kept, indices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::grid_box;

    #[test]
    fn the_triangle_count_fits_the_target() {
        let (vertices, indices) = grid_box(4.0, 16);
        assert_eq!(indices.len(), 6 * 16 * 16 * 2);
        let (simple, triangles) = simplify(&vertices, &indices, 200, 0.0);
        assert!(triangles.len() <= 200, "{} triangles", triangles.len());
        assert!(triangles.len() > 20, "{} triangles", triangles.len());
        assert!(simple.len() < vertices.len());
        // the shape keeps its size
        let (min, max) = bounds(&simple);
        assert!(min.distance(Vec3::ZERO) < 1.0 && max.distance(Vec3::splat(4.0)) < 1.0);
    }

    #[test]
    fn without_limits_only_unused_vertices_go() {
        let (mut vertices, indices) = grid_box(1.0, 2);
        vertices.push(Vec3::splat(9.0));
        let (simple, triangles) = simplify(&vertices, &indices, 0, 0.0);
        assert_eq!(triangles.len(), indices.len());
        assert_eq!(simple.len(), vertices.len() - 1);
    }

    #[test]
    fn a_merge_distance_welds_close_vertices() {
        let (vertices, indices) = grid_box(1.0, 8);
        let (_, triangles) = simplify(&vertices, &indices, 0, 0.3);
        assert!(triangles.len() < indices.len() / 2);
    }
}
