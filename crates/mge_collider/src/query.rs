use bevy_math::Vec3;
use mge_format::{BakedGeometry, BakedShape};
use parry3d::query::{Ray, RayCast};
use parry3d::shape::{Ball, Capsule, ConvexPolyhedron, Cuboid, Cylinder, TriMesh};

use crate::bounds;
use crate::wire::wire_edges;

/// Distance along a ray to a shape, 0 when the ray starts inside.
///
/// The ray is in the space the shape is posed in, `dir` has to be normalized.
pub fn ray_shape(origin: Vec3, dir: Vec3, shape: &BakedShape) -> Option<f32> {
    let inverse = shape.pose.rotation.inverse();
    let origin = inverse * (origin - shape.pose.translation);
    let dir = inverse * dir;
    let ray = Ray::new(origin, dir);
    let cast = |shape: &dyn RayCast| shape.cast_local_ray(&ray, f32::MAX, true);
    match &shape.geometry {
        geometry if !geometry.indices_fit() => None,
        BakedGeometry::Box { size } => cast(&Cuboid::new(*size * 0.5)),
        BakedGeometry::Sphere { radius } => cast(&Ball::new(*radius)),
        BakedGeometry::Capsule { radius, height } => {
            let half = (height * 0.5 - radius).max(0.0);
            cast(&Capsule::new_y(half, *radius))
        }
        BakedGeometry::Cylinder { radius, height } => cast(&Cylinder::new(height * 0.5, *radius)),
        BakedGeometry::Hull { points, indices } => cast(&ConvexPolyhedron::from_convex_mesh(
            points.clone(),
            indices,
        )?),
        BakedGeometry::Trimesh { vertices, indices } => {
            cast(&TriMesh::new(vertices.clone(), indices.clone()).ok()?)
        }
        BakedGeometry::Voxels {
            size,
            origin: grid,
            cells,
        } => cells
            .iter()
            .filter_map(|cell| {
                let min = *grid + cell.as_vec3() * *size;
                ray_box(origin, dir, min, min + Vec3::splat(*size))
            })
            .min_by(f32::total_cmp),
    }
}

fn ray_box(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let mut near = 0.0_f32;
    let mut far = f32::MAX;
    for axis in 0..3 {
        if dir[axis].abs() < f32::EPSILON {
            if origin[axis] < min[axis] || origin[axis] > max[axis] {
                return None;
            }
            continue;
        }
        let a = (min[axis] - origin[axis]) / dir[axis];
        let b = (max[axis] - origin[axis]) / dir[axis];
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    (near <= far).then_some(near)
}

/// Box around a posed shape, in the space it is posed in.
pub fn shape_bounds(shape: &BakedShape) -> (Vec3, Vec3) {
    let corners: Vec<Vec3> = match &shape.geometry {
        BakedGeometry::Hull { points, .. } => points.clone(),
        BakedGeometry::Trimesh { vertices, .. } => vertices.clone(),
        geometry => wire_edges(geometry).into_iter().flatten().collect(),
    };
    let posed: Vec<Vec3> = corners
        .iter()
        .map(|point| shape.pose.rotation * *point + shape.pose.translation)
        .collect();
    bounds(&posed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_math::Quat;
    use mge_format::{ShapeOrigin, TransformDef};

    fn shape(pose: TransformDef, geometry: BakedGeometry) -> BakedShape {
        BakedShape {
            origin: ShapeOrigin::Manual(0),
            pose,
            geometry,
            bone: None,
        }
    }

    #[test]
    fn rays_respect_the_pose() {
        let pose = TransformDef {
            translation: Vec3::new(5.0, 0.0, 0.0),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            scale: Vec3::ONE,
        };
        // lies along x after the turn
        let capsule = shape(
            pose,
            BakedGeometry::Capsule {
                radius: 0.5,
                height: 4.0,
            },
        );
        let hit = ray_shape(Vec3::new(6.5, 3.0, 0.0), Vec3::NEG_Y, &capsule).unwrap();
        assert!((hit - 2.5).abs() < 1e-3, "hit after {hit}");
        assert!(ray_shape(Vec3::new(5.0, 3.0, 1.0), Vec3::NEG_Y, &capsule).is_none());
        assert!(ray_shape(Vec3::new(7.5, 3.0, 0.0), Vec3::NEG_Y, &capsule).is_none());

        let (min, max) = shape_bounds(&capsule);
        assert!(min.distance(Vec3::new(3.0, -0.5, -0.5)) < 0.05, "{min}");
        assert!(max.distance(Vec3::new(7.0, 0.5, 0.5)) < 0.05, "{max}");
    }

    #[test]
    fn rays_hit_meshes_and_hulls() {
        let (points, indices) = crate::tests::cuboid(Vec3::ZERO, Vec3::ONE);
        let (points, indices) = crate::hull(&points).map_or((points, indices), |hull| hull);
        for geometry in [
            BakedGeometry::Hull {
                points: points.clone(),
                indices: indices.clone(),
            },
            BakedGeometry::Trimesh {
                vertices: points,
                indices,
            },
        ] {
            let shape = shape(TransformDef::IDENTITY, geometry);
            let hit = ray_shape(Vec3::new(0.5, 4.0, 0.5), Vec3::NEG_Y, &shape).unwrap();
            assert!((hit - 3.0).abs() < 1e-3, "hit after {hit}");
        }
    }
}
