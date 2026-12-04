//! Turns dense keys, as files bring them, into curves with few keys that can be shaped by hand.

use std::f32::consts::{PI, TAU};

use bevy_math::Vec3;
use mge_format::{BoneTrackDef, RotChannel, ScalarCurve, ScalarKey, Vec3Channel};

use crate::{eval, quat_to_euler, update_tangents};

/// How far a fitted position may be off, in meters.
pub const FIT_DISTANCE: f32 = 0.0005;
/// How far a fitted angle may be off, in radians.
pub const FIT_ANGLE: f32 = 0.002;

/// A curve through as few of the samples as it takes to stay within `tolerance` of all of them.
pub fn fit_curve(samples: &[(f32, f32)], tolerance: f32) -> ScalarCurve {
    let mut curve = ScalarCurve::default();
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
        return curve;
    };
    curve.keys.push(ScalarKey::new(first.0, first.1));
    if samples
        .iter()
        .all(|sample| (sample.1 - first.1).abs() <= tolerance)
    {
        return curve;
    }
    curve.keys.push(ScalarKey::new(last.0, last.1));
    update_tangents(&mut curve);
    // the sample that is off the most becomes a key, until none is off
    loop {
        let mut worst: Option<(usize, f32)> = None;
        for (index, (t, v)) in samples.iter().enumerate() {
            let off = (eval(&curve, *t).unwrap_or(*v) - v).abs();
            if off > tolerance && worst.is_none_or(|(_, most)| off > most) {
                worst = Some((index, off));
            }
        }
        let Some((index, _)) = worst else {
            break;
        };
        let (t, v) = samples[index];
        let at = curve.keys.partition_point(|key| key.t < t);
        if curve.keys.get(at).is_some_and(|key| key.t == t) {
            // already a key, the curve cannot get closer here
            break;
        }
        curve.keys.insert(at, ScalarKey::new(t, v));
        update_tangents(&mut curve);
    }
    curve
}

/// Removes keys the curve stays within `tolerance` without. Returns how many went.
pub fn reduce_curve(curve: &mut ScalarCurve, tolerance: f32) -> usize {
    let before = curve.keys.len();
    let samples: Vec<(f32, f32)> = curve.keys.iter().map(|key| (key.t, key.v)).collect();
    let mut index = 1;
    while index + 1 < curve.keys.len() {
        let key = curve.keys.remove(index);
        let mut without = curve.clone();
        update_tangents(&mut without);
        let fits = samples
            .iter()
            .all(|(t, v)| (eval(&without, *t).unwrap_or(*v) - v).abs() <= tolerance);
        if fits {
            continue;
        }
        curve.keys.insert(index, key);
        index += 1;
    }
    update_tangents(curve);
    before - curve.keys.len()
}

fn axis(keys: &[(f32, Vec3)], axis: usize) -> Vec<(f32, f32)> {
    keys.iter().map(|(t, value)| (*t, value[axis])).collect()
}

fn vec3_curves(channel: &mut Vec3Channel, tolerance: f32) {
    if let Vec3Channel::Sampled(keys) = channel {
        let curves = std::array::from_fn(|at| fit_curve(&axis(keys, at), tolerance));
        *channel = Vec3Channel::Curves(curves);
    }
}

/// Angles of rotations in a row, each within half a turn of the one before.
fn unrolled(keys: &[(f32, bevy_math::Quat)]) -> Vec<(f32, Vec3)> {
    let mut out: Vec<(f32, Vec3)> = Vec::with_capacity(keys.len());
    for (t, rotation) in keys {
        let mut angles = quat_to_euler(*rotation);
        if let Some((_, before)) = out.last() {
            for at in 0..3 {
                angles[at] += ((before[at] - angles[at] + PI) / TAU).floor() * TAU;
            }
        }
        out.push((*t, angles));
    }
    out
}

/// Whether a channel of the track holds dense keys that curves could replace.
pub fn has_sampled(track: &BoneTrackDef) -> bool {
    matches!(track.translation, Vec3Channel::Sampled(_))
        || matches!(track.scale, Vec3Channel::Sampled(_))
        || matches!(track.rotation, RotChannel::Sampled(_))
}

/// Replaces the dense keys of a track by curves, rotations by angles.
pub fn to_curves(track: &mut BoneTrackDef) {
    vec3_curves(&mut track.translation, FIT_DISTANCE);
    vec3_curves(&mut track.scale, FIT_DISTANCE);
    if let RotChannel::Sampled(keys) = &track.rotation {
        let angles = unrolled(keys);
        let curves = std::array::from_fn(|at| fit_curve(&axis(&angles, at), FIT_ANGLE));
        track.rotation = RotChannel::Euler(curves);
    }
}

#[cfg(test)]
mod tests {
    use bevy_math::Quat;

    use super::*;
    use crate::{BoneTransform, key_times, sample_track};

    #[test]
    fn a_line_needs_two_keys() {
        let samples: Vec<_> = (0..=30)
            .map(|i| (i as f32 / 30.0, i as f32 * 0.1))
            .collect();
        assert_eq!(fit_curve(&samples, 1e-3).keys.len(), 2);
        let still: Vec<_> = (0..=30).map(|i| (i as f32 / 30.0, 4.0)).collect();
        assert_eq!(fit_curve(&still, 1e-3).keys.len(), 1);
        assert!(fit_curve(&[], 1e-3).keys.is_empty());
    }

    #[test]
    fn a_fitted_curve_stays_close_with_few_keys() {
        let samples: Vec<_> = (0..=120)
            .map(|i| {
                let t = i as f32 / 60.0;
                (t, (t * 4.0).sin())
            })
            .collect();
        let curve = fit_curve(&samples, 0.005);
        assert!(curve.keys.len() < 30, "{} keys", curve.keys.len());
        for (t, v) in &samples {
            assert!((eval(&curve, *t).unwrap() - v).abs() <= 0.005);
        }
    }

    #[test]
    fn keys_a_curve_does_not_need_go() {
        let samples: Vec<_> = (0..=20).map(|i| (i as f32, i as f32 * 2.0)).collect();
        let mut curve = ScalarCurve {
            keys: samples
                .iter()
                .map(|(t, v)| ScalarKey::new(*t, *v))
                .collect(),
        };
        assert_eq!(reduce_curve(&mut curve, 1e-3), 19);
        assert_eq!(curve.keys.len(), 2);
    }

    #[test]
    fn a_full_turn_becomes_curves_that_keep_turning() {
        let mut track = BoneTrackDef::new("wheel");
        let keys: Vec<_> = (0..=40)
            .map(|i| {
                let t = i as f32 / 40.0;
                (t, Quat::from_rotation_y(t * TAU))
            })
            .collect();
        track.rotation = RotChannel::Sampled(keys.clone());
        track.translation = Vec3Channel::Sampled(vec![(0.0, Vec3::ZERO), (1.0, Vec3::X)]);
        assert!(has_sampled(&track));
        to_curves(&mut track);
        assert!(!has_sampled(&track));

        let RotChannel::Euler(curves) = &track.rotation else {
            panic!("not euler");
        };
        // the angle runs on instead of jumping back at half a turn
        assert!((curves[1].keys.last().unwrap().v - TAU).abs() < 1e-3);
        assert_eq!(key_times(&track), [0.0, 1.0]);
        for (t, rotation) in keys {
            let pose = sample_track(&track, t, BoneTransform::IDENTITY);
            assert!(pose.rotation.dot(rotation).abs() > 0.9999, "at {t}");
        }
    }
}
