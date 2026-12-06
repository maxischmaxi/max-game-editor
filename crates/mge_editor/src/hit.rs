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
