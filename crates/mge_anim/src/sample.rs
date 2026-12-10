use bevy_math::{EulerRot, Quat, Vec3};
use mge_format::{AnimClipDef, BoneTrackDef, RotChannel, ScalarCurve, Vec3Channel};

use crate::{BoneTransform, ClipBinding, eval};

/// Brings a play time into the length of a clip: wraps when it loops, stops at the end otherwise.
pub fn clip_time(clip: &AnimClipDef, time: f32) -> f32 {
    if clip.duration <= 0.0 {
        0.0
    } else if clip.looping {
        time.rem_euclid(clip.duration)
    } else {
        time.clamp(0.0, clip.duration)
    }
}

/// Euler angles are applied in the order y, x, z.
pub fn euler_to_quat(angles: Vec3) -> Quat {
    Quat::from_euler(EulerRot::YXZ, angles.y, angles.x, angles.z)
}

pub fn quat_to_euler(rotation: Quat) -> Vec3 {
    let (y, x, z) = rotation.to_euler(EulerRot::YXZ);
    Vec3::new(x, y, z)
}

fn keyed<T: Copy>(keys: &[(f32, T)], t: f32, blend: impl Fn(T, T, f32) -> T) -> Option<T> {
    let (first, last) = (keys.first()?, keys.last()?);
    // a time that is no number holds the first key
    if t.is_nan() || t <= first.0 {
        return Some(first.1);
    }
    if t >= last.0 {
        return Some(last.1);
    }
    let next = keys
        .partition_point(|key| key.0 <= t)
        .clamp(1, keys.len() - 1);
    let (a, b) = (keys[next - 1], keys[next]);
    let span = b.0 - a.0;
    if span <= f32::EPSILON {
        return Some(b.1);
    }
    Some(blend(a.1, b.1, (t - a.0) / span))
}

fn axes(curves: &[ScalarCurve; 3], t: f32, rest: Vec3) -> Vec3 {
    Vec3::new(
        eval(&curves[0], t).unwrap_or(rest.x),
        eval(&curves[1], t).unwrap_or(rest.y),
        eval(&curves[2], t).unwrap_or(rest.z),
    )
}

/// Value of a channel at a time, axes without keys keep `rest`.
pub fn sample_vec3(channel: &Vec3Channel, t: f32, rest: Vec3) -> Vec3 {
    match channel {
        Vec3Channel::Rest => rest,
        Vec3Channel::Sampled(keys) => keyed(keys, t, |a, b, s| a.lerp(b, s)).unwrap_or(rest),
        Vec3Channel::Curves(curves) => axes(curves, t, rest),
    }
}

pub fn sample_rot(channel: &RotChannel, t: f32, rest: Quat) -> Quat {
    match channel {
        RotChannel::Rest => rest,
        RotChannel::Sampled(keys) => keyed(keys, t, |a, b, s| a.slerp(b, s)).unwrap_or(rest),
        RotChannel::Euler(curves) => {
            if curves.iter().all(|curve| curve.keys.is_empty()) {
                return rest;
            }
            euler_to_quat(axes(curves, t, quat_to_euler(rest)))
        }
    }
}

pub fn sample_track(track: &BoneTrackDef, t: f32, rest: BoneTransform) -> BoneTransform {
    BoneTransform {
        translation: sample_vec3(&track.translation, t, rest.translation),
        rotation: sample_rot(&track.rotation, t, rest.rotation),
        scale: sample_vec3(&track.scale, t, rest.scale),
    }
}

/// Writes the bones a clip moves into `pose`, which holds the rest pose of every bone.
///
/// `time` is taken as it is, see [`clip_time`]. `weight` below 1 blends from what
/// `pose` already holds.
pub fn sample_clip(
    clip: &AnimClipDef,
    binding: &ClipBinding,
    time: f32,
    rest: &[BoneTransform],
    weight: f32,
    pose: &mut [BoneTransform],
) {
    for (track, bone) in clip.tracks.iter().zip(&binding.bones) {
        let Some(bone) = *bone else { continue };
        let (Some(rest), Some(out)) = (rest.get(bone), pose.get_mut(bone)) else {
            continue;
        };
        let sampled = sample_track(track, time, *rest);
        *out = if weight >= 1.0 {
            sampled
        } else {
            out.blend(sampled, weight)
        };
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use super::*;
    use crate::update_tangents;
    use mge_format::ScalarKey;

    fn clip() -> AnimClipDef {
        let mut clip = AnimClipDef::new(2.0);
        let hips = clip.track_mut("hips");
        hips.translation = Vec3Channel::Sampled(vec![(0.0, Vec3::ZERO), (2.0, Vec3::X * 4.0)]);
        hips.rotation = RotChannel::Sampled(vec![
            (0.0, Quat::IDENTITY),
            (2.0, Quat::from_rotation_y(FRAC_PI_2)),
        ]);
        clip.track_mut("ghost").scale = Vec3Channel::Sampled(vec![(0.0, Vec3::splat(3.0))]);
        clip
    }

    #[test]
    fn time_wraps_or_stops() {
        let mut clip = clip();
        assert!((clip_time(&clip, 2.5) - 0.5).abs() < 1e-6);
        assert!((clip_time(&clip, -0.5) - 1.5).abs() < 1e-6);
        clip.looping = false;
        assert_eq!(clip_time(&clip, 2.5), 2.0);
        assert_eq!(clip_time(&clip, -0.5), 0.0);
        clip.duration = 0.0;
        assert_eq!(clip_time(&clip, 1.0), 0.0);
    }

    #[test]
    fn a_clip_moves_only_the_bones_it_has_tracks_for() {
        let clip = clip();
        let names = ["root", "hips", "arm"];
        let binding = ClipBinding::new(&clip, &names);
        assert_eq!(binding.bones, [Some(1), None]);
        assert_eq!(binding.bound(), 1);

        let mut rest = [BoneTransform::IDENTITY; 3];
        rest[2].translation = Vec3::Y;
        let mut pose = rest;
        sample_clip(&clip, &binding, 1.0, &rest, 1.0, &mut pose);
        assert_eq!(pose[0], rest[0]);
        assert_eq!(pose[2], rest[2]);
        assert!((pose[1].translation - Vec3::X * 2.0).length() < 1e-5);
        let half = Quat::from_rotation_y(FRAC_PI_2 * 0.5);
        assert!(pose[1].rotation.angle_between(half) < 1e-4);
        // the scale has no keys and stays at rest
        assert_eq!(pose[1].scale, Vec3::ONE);
    }

    #[test]
    fn a_weight_blends_from_the_pose() {
        let clip = clip();
        let binding = ClipBinding::new(&clip, &["hips"]);
        let rest = [BoneTransform::IDENTITY];
        let mut pose = rest;
        sample_clip(&clip, &binding, 2.0, &rest, 0.25, &mut pose);
        assert!((pose[0].translation - Vec3::X).length() < 1e-5);
    }

    #[test]
    fn euler_curves_turn_the_bone() {
        let mut turn = ScalarCurve {
            keys: vec![ScalarKey::new(0.0, 0.0), ScalarKey::new(1.0, 1.0)],
        };
        update_tangents(&mut turn);
        let channel = RotChannel::Euler([ScalarCurve::default(), turn, ScalarCurve::default()]);
        let rotation = sample_rot(&channel, 0.5, Quat::IDENTITY);
        assert!(rotation.angle_between(Quat::from_rotation_y(0.5)) < 1e-4);
        // axes without keys keep the angle of the rest pose
        let rest = Quat::from_rotation_x(0.3);
        let rotation = sample_rot(&channel, 0.0, rest);
        assert!(rotation.angle_between(rest) < 1e-4);
        let empty = RotChannel::Euler(Default::default());
        assert_eq!(sample_rot(&empty, 0.0, rest), rest);
    }

    #[test]
    fn euler_angles_round_trip() {
        let angles = Vec3::new(0.4, -1.2, 0.7);
        assert!((quat_to_euler(euler_to_quat(angles)) - angles).length() < 1e-5);
    }
}
