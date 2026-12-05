use std::collections::{HashMap, HashSet};
use std::f32::consts::{PI, TAU};

use bevy_math::{IVec3, Vec3};
use mge_format::{BakedGeometry, BakedShape};

type Edge = [Vec3; 2];

const SEGMENTS: usize = 32;

/// Outline of a shape as lines, in the space the shape is posed in.
pub fn shape_edges(shape: &BakedShape) -> Vec<Edge> {
    let pose = shape.pose;
    wire_edges(&shape.geometry)
        .into_iter()
        .map(|edge| edge.map(|point| pose.rotation * point + pose.translation))
        .collect()
}

/// Outline of a shape as lines, without its pose.
pub fn wire_edges(geometry: &BakedGeometry) -> Vec<Edge> {
    match geometry {
        BakedGeometry::Box { size } => {
            let half = *size * 0.5;
            let corner = |index: usize| {
                Vec3::new(
                    if index & 1 == 0 { -half.x } else { half.x },
                    if index & 2 == 0 { -half.y } else { half.y },
                    if index & 4 == 0 { -half.z } else { half.z },
                )
            };
            let mut edges = Vec::with_capacity(12);
            for index in 0..8 {
                for bit in [1, 2, 4] {
                    if index & bit == 0 {
                        edges.push([corner(index), corner(index | bit)]);
                    }
                }
            }
            edges
        }
        BakedGeometry::Sphere { radius } => {
            let mut edges = Vec::new();
            for (a, b) in [(Vec3::X, Vec3::Y), (Vec3::Y, Vec3::Z), (Vec3::Z, Vec3::X)] {
                arc(&mut edges, Vec3::ZERO, a * *radius, b * *radius, TAU);
            }
            edges
        }
        BakedGeometry::Capsule { radius, height } => {
            let radius = *radius;
            let top = Vec3::Y * (height * 0.5 - radius).max(0.0);
            let mut edges = Vec::new();
            for (center, up) in [(top, Vec3::Y * radius), (-top, Vec3::NEG_Y * radius)] {
                arc(&mut edges, center, Vec3::X * radius, Vec3::Z * radius, TAU);
                arc(&mut edges, center, Vec3::X * radius, up, PI);
                arc(&mut edges, center, Vec3::Z * radius, up, PI);
            }
            for side in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
                edges.push([top + side * radius, -top + side * radius]);
            }
            edges
        }
        BakedGeometry::Cylinder { radius, height } => {
            let top = Vec3::Y * height * 0.5;
            let mut edges = Vec::new();
            for center in [top, -top] {
                arc(
                    &mut edges,
                    center,
                    Vec3::X * *radius,
                    Vec3::Z * *radius,
                    TAU,
                );
            }
            for side in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
                edges.push([top + side * *radius, -top + side * *radius]);
            }
            edges
        }
        BakedGeometry::Hull { points, indices } => mesh_edges(points, indices, true),
        BakedGeometry::Trimesh { vertices, indices } => mesh_edges(vertices, indices, false),
        BakedGeometry::Voxels {
            size,
            origin,
            cells,
        } => voxel_edges(*size, *origin, cells),
    }
}

/// Arc from `center + a` towards `center + b`.
fn arc(edges: &mut Vec<Edge>, center: Vec3, a: Vec3, b: Vec3, angle: f32) {
    let steps = ((SEGMENTS as f32 * angle / TAU).ceil() as usize).max(1);
    let point = |step: usize| {
        let (sin, cos) = (angle * step as f32 / steps as f32).sin_cos();
        center + a * cos + b * sin
    };
    edges.extend((0..steps).map(|step| [point(step), point(step + 1)]));
}

/// Every edge once. For hulls the edges inside flat faces are left out.
fn mesh_edges(vertices: &[Vec3], indices: &[[u32; 3]], skip_flat: bool) -> Vec<Edge> {
    let mut faces: HashMap<(u32, u32), Vec<Vec3>> = HashMap::new();
    for triangle in indices {
        let get = |index: u32| vertices.get(index as usize).copied();
        let [Some(a), Some(b), Some(c)] = triangle.map(get) else {
            continue;
        };
        let normal = (b - a).cross(c - a).normalize_or_zero();
        for (from, to) in [(0, 1), (1, 2), (2, 0)] {
            let key = (
                triangle[from].min(triangle[to]),
                triangle[from].max(triangle[to]),
            );
            faces.entry(key).or_default().push(normal);
        }
    }
    let mut edges: Vec<((u32, u32), Edge)> = faces
        .into_iter()
        .filter(|(_, normals)| {
            !(skip_flat && normals.len() == 2 && normals[0].dot(normals[1]) > 0.9999)
        })
        .map(|(key, _)| (key, [vertices[key.0 as usize], vertices[key.1 as usize]]))
        .collect();
    edges.sort_unstable_by_key(|(key, _)| *key);
    edges.into_iter().map(|(_, edge)| edge).collect()
}

/// Edges where the voxel surface bends, flat areas stay empty.
fn voxel_edges(size: f32, origin: Vec3, cells: &[IVec3]) -> Vec<Edge> {
    let filled: HashSet<IVec3> = cells.iter().copied().collect();
    let axes = [IVec3::X, IVec3::Y, IVec3::Z];
    // a grid edge is named by its lower corner and its direction
    let mut candidates: HashSet<(IVec3, usize)> = HashSet::new();
    for cell in cells {
        for axis in 0..3 {
            let (b, c) = (axes[(axis + 1) % 3], axes[(axis + 2) % 3]);
            for corner in [*cell, *cell + b, *cell + c, *cell + b + c] {
                candidates.insert((corner, axis));
            }
        }
    }
    let mut edges: Vec<(IVec3, usize)> = candidates
        .into_iter()
        .filter(|(corner, axis)| {
            let (b, c) = (axes[(axis + 1) % 3], axes[(axis + 2) % 3]);
            let around =
                [-b - c, -c, IVec3::ZERO, -b].map(|step| filled.contains(&(*corner + step)));
            match around.iter().filter(|full| **full).count() {
                1 | 3 => true,
                // two cells that only touch at the edge
                2 => around[0] == around[2],
                _ => false,
            }
        })
        .collect();
    edges.sort_unstable_by_key(|(corner, axis)| (corner.to_array(), *axis));
    edges
        .into_iter()
        .map(|(corner, axis)| {
            let from = origin + corner.as_vec3() * size;
            [from, from + axes[axis].as_vec3() * size]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::TransformDef;

    #[test]
    fn a_box_has_twelve_edges() {
        let edges = wire_edges(&BakedGeometry::Box {
            size: Vec3::new(2.0, 4.0, 6.0),
        });
        assert_eq!(edges.len(), 12);
        let length: f32 = edges.iter().map(|[a, b]| a.distance(*b)).sum();
        assert_eq!(length, 4.0 * (2.0 + 4.0 + 6.0));
    }

    #[test]
    fn a_hull_hides_the_diagonals_of_its_faces() {
        let (points, indices) = crate::tests::cuboid(Vec3::ZERO, Vec3::ONE);
        let hull = BakedGeometry::Hull {
            points: points.clone(),
            indices: indices.clone(),
        };
        assert_eq!(wire_edges(&hull).len(), 12);
        let mesh = BakedGeometry::Trimesh {
            vertices: points,
            indices,
        };
        assert_eq!(wire_edges(&mesh).len(), 18);
    }

    #[test]
    fn voxels_only_show_where_the_surface_bends() {
        let block: Vec<IVec3> = (0..8)
            .map(|index| IVec3::new(index & 1, (index >> 1) & 1, (index >> 2) & 1))
            .collect();
        let edges = voxel_edges(0.5, Vec3::ZERO, &block);
        // twelve edges of the block, each two cells long
        assert_eq!(edges.len(), 24);
        assert!(
            edges
                .iter()
                .all(|[a, b]| (a.distance(*b) - 0.5).abs() < 1e-6)
        );
    }

    #[test]
    fn round_shapes_stay_inside_their_size() {
        for geometry in [
            BakedGeometry::Sphere { radius: 1.0 },
            BakedGeometry::Capsule {
                radius: 0.5,
                height: 2.0,
            },
            BakedGeometry::Cylinder {
                radius: 1.0,
                height: 2.0,
            },
        ] {
            let edges = wire_edges(&geometry);
            assert!(!edges.is_empty());
            let reach = edges
                .iter()
                .flatten()
                .map(|point| point.y.abs())
                .fold(0.0, f32::max);
            assert!((reach - 1.0).abs() < 1e-4, "{geometry:?} reaches {reach}");
        }
    }

    #[test]
    fn posed_edges_move_with_the_shape() {
        let shape = BakedShape {
            origin: mge_format::ShapeOrigin::Manual(0),
            pose: TransformDef::from_translation(Vec3::X * 10.0),
            geometry: BakedGeometry::Sphere { radius: 1.0 },
            bone: None,
        };
        assert!(
            shape_edges(&shape)
                .iter()
                .flatten()
                .all(|point| point.x >= 9.0)
        );
    }
}
