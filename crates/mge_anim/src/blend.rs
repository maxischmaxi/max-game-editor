//! How much each motion of a blend counts for a value of its parameters.

use bevy_math::Vec2;
use mge_format::MotionDef;

/// Weights of the points on a line, the two around `at` share it.
pub fn blend_1d(points: &[f32], at: f32) -> Vec<f32> {
    let mut weights = vec![0.0; points.len()];
    let below = (0..points.len())
        .filter(|index| points[*index] <= at)
        .max_by(|a, b| points[*a].total_cmp(&points[*b]));
    let above = (0..points.len())
        .filter(|index| points[*index] > at)
        .min_by(|a, b| points[*a].total_cmp(&points[*b]));
    match (below, above) {
        (Some(below), Some(above)) => {
            let part = (at - points[below]) / (points[above] - points[below]);
            weights[below] = 1.0 - part;
            weights[above] = part;
        }
        (Some(only), None) | (None, Some(only)) => weights[only] = 1.0,
        (None, None) => {}
    }
    weights
}

/// Weights of points on a plane: a point loses weight the further `at` lies
/// on the way to any other point.
pub fn blend_2d(points: &[Vec2], at: Vec2) -> Vec<f32> {
    let mut weights: Vec<f32> = (0..points.len())
        .map(|index| {
            let mut weight = 1.0f32;
            for (other, point) in points.iter().enumerate() {
                let way = *point - points[index];
                if other == index || way.length_squared() < 1e-12 {
                    continue;
                }
                let along = (at - points[index]).dot(way) / way.length_squared();
                weight = weight.min((1.0 - along).clamp(0.0, 1.0));
            }
            weight
        })
        .collect();
    let sum: f32 = weights.iter().sum();
    if sum > 1e-6 {
        weights.iter_mut().for_each(|weight| *weight /= sum);
    } else if let Some(nearest) =
        (0..points.len()).min_by(|a, b| points[*a].distance(at).total_cmp(&points[*b].distance(at)))
    {
        weights[nearest] = 1.0;
    }
    weights
}

/// Adds the clips a motion plays to `out`, with how much each counts.
///
/// `value` reads a float parameter. A clip two branches share is listed once.
pub fn motion_clips(
    motion: &MotionDef,
    value: &dyn Fn(&str) -> f32,
    weight: f32,
    out: &mut Vec<(u32, f32)>,
) {
    if weight <= 1e-5 {
        return;
    }
    match motion {
        MotionDef::Clip(clip) => match out.iter_mut().find(|other| other.0 == *clip) {
            Some(other) => other.1 += weight,
            None => out.push((*clip, weight)),
        },
        MotionDef::Blend1d { param, children } => {
            let points: Vec<f32> = children.iter().map(|child| child.0).collect();
            let weights = blend_1d(&points, value(param));
            for (child, part) in children.iter().zip(weights) {
                motion_clips(&child.1, value, weight * part, out);
            }
        }
        MotionDef::Blend2d { x, y, children } => {
            let points: Vec<Vec2> = children.iter().map(|child| child.0).collect();
            let weights = blend_2d(&points, Vec2::new(value(x), value(y)));
            for (child, part) in children.iter().zip(weights) {
                motion_clips(&child.1, value, weight * part, out);
            }
        }
        // A machine plays the states inside it, the machine asks for those itself.
        MotionDef::Machine(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_blends_the_two_points_around_the_value() {
        let points = [4.0, 0.0, 1.0];
        assert_eq!(blend_1d(&points, -1.0), [0.0, 1.0, 0.0]);
        assert_eq!(blend_1d(&points, 0.25), [0.0, 0.75, 0.25]);
        assert_eq!(blend_1d(&points, 1.0), [0.0, 0.0, 1.0]);
        assert_eq!(blend_1d(&points, 2.5), [0.5, 0.0, 0.5]);
        assert_eq!(blend_1d(&points, 9.0), [1.0, 0.0, 0.0]);
        assert_eq!(blend_1d(&[], 1.0), [0.0; 0]);
    }

    #[test]
    fn a_plane_gives_a_point_all_the_weight_when_it_is_hit() {
        let points = [Vec2::ZERO, Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y];
        for (index, point) in points.iter().enumerate() {
            let weights = blend_2d(&points, *point);
            for (other, weight) in weights.iter().enumerate() {
                let expected = if other == index { 1.0 } else { 0.0 };
                assert!((weight - expected).abs() < 1e-5, "{index} {weights:?}");
            }
        }
    }

    #[test]
    fn a_plane_shares_the_weight_in_between() {
        let points = [Vec2::ZERO, Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y];
        let weights = blend_2d(&points, Vec2::new(0.5, 0.0));
        assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert!((weights[0] - 0.5).abs() < 1e-5, "{weights:?}");
        assert!((weights[1] - 0.5).abs() < 1e-5, "{weights:?}");
        // far outside the points the nearest ones still add up to one
        let weights = blend_2d(&points, Vec2::new(5.0, 5.0));
        assert!(
            (weights.iter().sum::<f32>() - 1.0).abs() < 1e-5,
            "{weights:?}"
        );
    }

    #[test]
    fn a_motion_is_flattened_to_its_clips() {
        let motion = MotionDef::Blend1d {
            param: "speed".into(),
            children: vec![
                (0.0, MotionDef::Clip(0)),
                (
                    2.0,
                    MotionDef::Blend1d {
                        param: "lean".into(),
                        children: vec![(0.0, MotionDef::Clip(1)), (1.0, MotionDef::Clip(0))],
                    },
                ),
            ],
        };
        let value = |name: &str| if name == "speed" { 1.0 } else { 0.5 };
        let mut clips = Vec::new();
        motion_clips(&motion, &value, 1.0, &mut clips);
        assert_eq!(clips, [(0, 0.75), (1, 0.25)]);
    }
}
