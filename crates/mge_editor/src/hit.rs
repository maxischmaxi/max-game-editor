//! Ray tests for things in the viewport that have no mesh to click.

use bevy::prelude::*;

/// Distance along the ray to a sphere. `None` when the ray misses it or
/// starts inside it.
pub fn ray_sphere(ray: Ray3d, centre: Vec3, radius: f32) -> Option<f32> {
    let to_centre = centre - ray.origin;
    if to_centre.length_squared() <= radius * radius {
        return None;
    }
    let along = to_centre.dot(*ray.direction);
    let off = to_centre.length_squared() - along * along;
    let inside = radius * radius - off;
    if along < 0.0 || inside < 0.0 {
        return None;
    }
    Some(along - inside.sqrt())
}

/// Distance along the ray to a box around the origin of `transform`, which
/// turns and scales it. `None` when the ray misses it or starts inside it.
pub fn ray_box(ray: Ray3d, transform: &GlobalTransform, half: Vec3) -> Option<f32> {
    let inverse = transform.affine().inverse();
    let origin = inverse.transform_point3(ray.origin);
    // not normalised, so the distance stays the one of the world
    let direction = inverse.transform_vector3(*ray.direction);
    let half = half.abs();
    let (mut near, mut far) = (f32::NEG_INFINITY, f32::INFINITY);
    for axis in 0..3 {
        let (origin, direction, half) = (origin[axis], direction[axis], half[axis]);
        if direction.abs() < f32::EPSILON {
            if origin.abs() > half {
                return None;
            }
            continue;
        }
        let a = (-half - origin) / direction;
        let b = (half - origin) / direction;
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    // a start inside has its near side behind it
    (near <= far && near > 0.0).then_some(near)
}

/// Where a ray passes a line through `points`. `reach` is how far off the
/// line still counts, for a distance along the ray. Gives that distance,
/// the segment that is passed closest and how far along it.
pub fn ray_polyline(
    ray: Ray3d,
    points: &[Vec3],
    reach: impl Fn(f32) -> f32,
) -> Option<(f32, usize, f32)> {
    let direction = *ray.direction;
    let mut best: Option<(f32, (f32, usize, f32))> = None;
    for (segment, pair) in points.windows(2).enumerate() {
        let along = pair[1] - pair[0];
        let from = ray.origin - pair[0];
        let (b, c) = (direction.dot(along), along.length_squared());
        let (d, e) = (direction.dot(from), along.dot(from));
        let across = c - b * b;
        // first as two endless lines, then held on the ray and the segment
        let share = if across > 1e-9 {
            ((e - b * d) / across).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let distance = (b * share - d).max(0.0);
        let share = if c > 1e-12 {
            ((e + b * distance) / c).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let gap = ray.get_point(distance).distance(pair[0] + along * share);
        if gap <= reach(distance) && best.is_none_or(|(least, _)| gap < least) {
            best = Some((gap, (distance, segment, share)));
        }
    }
    best.map(|(_, hit)| hit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ray(origin: Vec3, direction: Vec3) -> Ray3d {
        Ray3d::new(origin, Dir3::new(direction).unwrap())
    }

    #[test]
    fn a_ray_hits_a_sphere_in_front() {
        let hit = ray_sphere(ray(Vec3::ZERO, Vec3::NEG_Z), Vec3::new(0.0, 0.0, -5.0), 1.0);
        assert!((hit.unwrap() - 4.0).abs() < 1e-4);
        let beside = ray_sphere(
            ray(Vec3::X * 2.0, Vec3::NEG_Z),
            Vec3::new(0.0, 0.0, -5.0),
            1.0,
        );
        assert_eq!(beside, None);
    }

    #[test]
    fn ray_polyline_hits_within_tolerance() {
        let line = [
            Vec3::new(-2.0, 0.0, -5.0),
            Vec3::new(2.0, 0.0, -5.0),
            Vec3::new(2.0, 4.0, -5.0),
        ];
        let reach = |_: f32| 0.1;
        let (distance, segment, share) =
            ray_polyline(ray(Vec3::Y * 0.05, Vec3::NEG_Z), &line, reach).unwrap();
        assert!((distance - 5.0).abs() < 1e-4);
        assert_eq!(segment, 0);
        assert!((share - 0.5).abs() < 1e-4);
        assert_eq!(
            ray_polyline(ray(Vec3::Y * 0.2, Vec3::NEG_Z), &line, reach),
            None
        );
        // the second part, a quarter up
        let (_, segment, share) =
            ray_polyline(ray(Vec3::new(2.05, 1.0, 0.0), Vec3::NEG_Z), &line, reach).unwrap();
        assert_eq!(segment, 1);
        assert!((share - 0.25).abs() < 1e-4);
        // past the end and behind the ray
        assert_eq!(
            ray_polyline(ray(Vec3::new(2.0, 4.5, 0.0), Vec3::NEG_Z), &line, reach),
            None
        );
        assert_eq!(
            ray_polyline(ray(Vec3::Y * 0.05, Vec3::Z), &line, reach),
            None
        );
        // further away more is let through
        let wide = |distance: f32| distance * 0.05;
        assert!(ray_polyline(ray(Vec3::Y * 0.2, Vec3::NEG_Z), &line, wide).is_some());
        assert_eq!(
            ray_polyline(ray(Vec3::ZERO, Vec3::NEG_Z), &line[..1], reach),
            None
        );
    }

    #[test]
    fn a_ray_misses_a_sphere_behind() {
        let hit = ray_sphere(ray(Vec3::ZERO, Vec3::NEG_Z), Vec3::new(0.0, 0.0, 5.0), 1.0);
        assert_eq!(hit, None);
        let inside = ray_sphere(ray(Vec3::ZERO, Vec3::NEG_Z), Vec3::new(0.0, 0.0, -0.5), 1.0);
        assert_eq!(inside, None);
    }

    #[test]
    fn a_ray_from_inside_a_box_is_ignored() {
        let transform = GlobalTransform::from(Transform::from_xyz(0.0, 0.0, -5.0));
        let outside = ray_box(ray(Vec3::ZERO, Vec3::NEG_Z), &transform, Vec3::ONE);
        assert!((outside.unwrap() - 4.0).abs() < 1e-4);
        let inside = ray_box(
            ray(Vec3::new(0.0, 0.0, -5.0), Vec3::NEG_Z),
            &transform,
            Vec3::ONE,
        );
        assert_eq!(inside, None);
        let away = ray_box(ray(Vec3::ZERO, Vec3::Z), &transform, Vec3::ONE);
        assert_eq!(away, None);
    }

    #[test]
    fn a_rotated_box_is_hit() {
        // long along x, turned so it points at the camera, and twice as big
        let transform = GlobalTransform::from(
            Transform::from_xyz(0.0, 0.0, -10.0)
                .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2))
                .with_scale(Vec3::splat(2.0)),
        );
        let half = Vec3::new(2.0, 0.5, 0.5);
        let hit = ray_box(ray(Vec3::ZERO, Vec3::NEG_Z), &transform, half);
        assert!((hit.unwrap() - 6.0).abs() < 1e-3);
        // beside its thin side, where it would be without the turn
        let beside = ray_box(ray(Vec3::X * 3.0, Vec3::NEG_Z), &transform, half);
        assert_eq!(beside, None);
    }
}
