use bevy_math::{Quat, Vec3, Vec3Swizzles};
use mge_format::{Axis, BakedGeometry, FitKind, TransformDef};

use crate::bounds;

/// Wraps a single primitive around the points.
pub fn fit(points: &[Vec3], kind: FitKind) -> (TransformDef, BakedGeometry) {
    match kind {
        FitKind::Aabb => {
            let (min, max) = bounds(points);
            (
                TransformDef::from_translation((min + max) * 0.5),
                BakedGeometry::Box {
                    size: (max - min).max(Vec3::splat(MIN_SIZE)),
                },
            )
        }
        FitKind::Obb => {
            let (rotation, min, max) = oriented_bounds(points);
            (
                posed(rotation, (min + max) * 0.5),
                BakedGeometry::Box {
                    size: (max - min).max(Vec3::splat(MIN_SIZE)),
                },
            )
        }
        FitKind::Sphere => {
            let (min, max) = bounds(points);
            let center = (min + max) * 0.5;
            let radius = points
                .iter()
                .map(|point| point.distance(center))
                .fold(MIN_SIZE * 0.5, f32::max);
            (
                TransformDef::from_translation(center),
                BakedGeometry::Sphere { radius },
            )
        }
        FitKind::Capsule { axis } => {
            let round = Round::around(points, axis);
            // how far the straight part has to reach so the caps cover every point
            let reach = round
                .local
                .iter()
                .map(|point| {
                    let side = point.xz().distance(round.center.xz());
                    let cap = (round.radius * round.radius - side * side).max(0.0).sqrt();
                    (point.y - round.center.y).abs() - cap
                })
                .fold(0.0, f32::max);
            (
                posed(round.rotation, round.center),
                BakedGeometry::Capsule {
                    radius: round.radius,
                    height: 2.0 * (reach + round.radius),
                },
            )
        }
        FitKind::Cylinder { axis } => {
            let round = Round::around(points, axis);
            (
                posed(round.rotation, round.center),
                BakedGeometry::Cylinder {
                    radius: round.radius,
                    height: round.height,
                },
            )
        }
    }
}

const MIN_SIZE: f32 = 1e-3;

fn posed(rotation: Quat, local_center: Vec3) -> TransformDef {
    TransformDef {
        translation: rotation * local_center,
        rotation,
        scale: Vec3::ONE,
    }
}

/// Rotation of a tight box and its bounds in that rotated frame.
fn oriented_bounds(points: &[Vec3]) -> (Quat, Vec3, Vec3) {
    if points.len() < 3 {
        let (min, max) = bounds(points);
        return (Quat::IDENTITY, min, max);
    }
    let (pose, _) = parry3d::utils::obb(points);
    let rotation = pose.rotation.normalize();
    if !rotation.is_finite() {
        let (min, max) = bounds(points);
        return (Quat::IDENTITY, min, max);
    }
    let local: Vec<Vec3> = points
        .iter()
        .map(|point| rotation.inverse() * *point)
        .collect();
    let (min, max) = bounds(&local);
    (rotation, min, max)
}

/// Points seen from a frame whose y axis is the axis of a round shape.
struct Round {
    rotation: Quat,
    local: Vec<Vec3>,
    center: Vec3,
    radius: f32,
    height: f32,
}

impl Round {
    fn around(points: &[Vec3], axis: Option<Axis>) -> Self {
        let rotation = match axis {
            Some(Axis::X) => Quat::from_rotation_arc(Vec3::Y, Vec3::X),
            Some(Axis::Y) => Quat::IDENTITY,
            Some(Axis::Z) => Quat::from_rotation_arc(Vec3::Y, Vec3::Z),
            None => {
                let (frame, min, max) = oriented_bounds(points);
                let size = max - min;
                let longest = if size.x >= size.y && size.x >= size.z {
                    Vec3::X
                } else if size.y >= size.z {
                    Vec3::Y
                } else {
                    Vec3::Z
                };
                (frame * Quat::from_rotation_arc(Vec3::Y, longest)).normalize()
            }
        };
        let local: Vec<Vec3> = points
            .iter()
            .map(|point| rotation.inverse() * *point)
            .collect();
        let (min, max) = bounds(&local);
        let center = (min + max) * 0.5;
        let radius = local
            .iter()
            .map(|point| point.xz().distance(center.xz()))
            .fold(MIN_SIZE * 0.5, f32::max);
        Self {
            rotation,
            local,
            center,
            radius,
            height: (max.y - min.y).max(MIN_SIZE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ray_shape;
    use crate::tests::cuboid;
    use mge_format::{BakedShape, ShapeOrigin};

    /// Every point has to be inside the fitted shape.
    fn encloses(points: &[Vec3], kind: FitKind) -> BakedShape {
        let (pose, geometry) = fit(points, kind);
        let shape = BakedShape {
            origin: ShapeOrigin::Part(0),
            pose,
            geometry,
            bone: None,
        };
        for point in points {
            // a ray from slightly inside hits at once when the point is covered
            let inside = *point + (pose.translation - *point) * 0.01;
            let hit = ray_shape(inside, Vec3::Y, &shape);
            assert_eq!(hit, Some(0.0), "{kind:?} misses {point}");
        }
        shape
    }

    fn slab() -> Vec<Vec3> {
        cuboid(Vec3::new(-0.5, -0.25, -3.0), Vec3::new(0.5, 0.25, 3.0)).0
    }

    #[test]
    fn every_fit_encloses_the_points() {
        let turned: Vec<Vec3> = slab()
            .iter()
            .map(|point| Quat::from_rotation_y(0.6) * *point + Vec3::new(2.0, 1.0, 0.0))
            .collect();
        for points in [slab(), turned] {
            encloses(&points, FitKind::Aabb);
            encloses(&points, FitKind::Obb);
            encloses(&points, FitKind::Sphere);
            for axis in [None, Some(Axis::X), Some(Axis::Y), Some(Axis::Z)] {
                encloses(&points, FitKind::Capsule { axis });
                encloses(&points, FitKind::Cylinder { axis });
            }
        }
    }

    #[test]
    fn round_shapes_follow_the_longest_side() {
        let shape = encloses(&slab(), FitKind::Cylinder { axis: None });
        let BakedGeometry::Cylinder { height, .. } = shape.geometry else {
            panic!("{shape:?}");
        };
        assert!((height - 6.0).abs() < 1e-3, "height {height}");
        let along = (shape.pose.rotation * Vec3::Y).abs();
        assert!(along.distance(Vec3::Z) < 1e-3, "axis {along}");
    }

    #[test]
    fn a_turned_box_is_wrapped_tightly() {
        let turned: Vec<Vec3> = slab()
            .iter()
            .map(|point| Quat::from_rotation_y(0.6) * *point)
            .collect();
        let shape = encloses(&turned, FitKind::Obb);
        let BakedGeometry::Box { size } = shape.geometry else {
            panic!("{shape:?}");
        };
        let volume = size.x * size.y * size.z;
        assert!((volume - 3.0).abs() < 0.05, "volume {volume}");
    }
}
