//! Looks at the keys of a track as a whole.

use mge_format::{BoneTrackDef, RotChannel, Vec3Channel};

/// Keys closer than this count as one.
pub const SAME_TIME: f32 = 1e-4;

fn vec3_times(channel: &Vec3Channel, times: &mut Vec<f32>) {
    match channel {
        Vec3Channel::Rest => {}
        Vec3Channel::Sampled(keys) => times.extend(keys.iter().map(|key| key.0)),
        Vec3Channel::Curves(curves) => {
            times.extend(curves.iter().flat_map(|curve| &curve.keys).map(|key| key.t));
        }
    }
}

/// Every time a track has a key at, in order.
pub fn key_times(track: &BoneTrackDef) -> Vec<f32> {
    let mut times = Vec::new();
    vec3_times(&track.translation, &mut times);
    vec3_times(&track.scale, &mut times);
    match &track.rotation {
        RotChannel::Rest => {}
        RotChannel::Sampled(keys) => times.extend(keys.iter().map(|key| key.0)),
        RotChannel::Euler(curves) => {
            times.extend(curves.iter().flat_map(|curve| &curve.keys).map(|key| key.t));
        }
    }
    times.sort_by(f32::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() <= SAME_TIME);
    times
}

#[cfg(test)]
mod tests {
    use bevy_math::{Quat, Vec3};
    use mge_format::{ScalarCurve, ScalarKey};

    use super::*;

    #[test]
    fn keys_of_all_channels_are_listed_once() {
        let mut track = BoneTrackDef::new("hip");
        track.translation = Vec3Channel::Sampled(vec![(0.0, Vec3::ZERO), (1.0, Vec3::X)]);
        track.rotation = RotChannel::Sampled(vec![(0.5, Quat::IDENTITY), (1.0, Quat::IDENTITY)]);
        let curve = |t| ScalarCurve {
            keys: vec![ScalarKey::new(t, 1.0)],
        };
        track.scale = Vec3Channel::Curves([curve(0.25), curve(0.25), curve(2.0)]);
        assert_eq!(key_times(&track), [0.0, 0.25, 0.5, 1.0, 2.0]);
        assert!(key_times(&BoneTrackDef::new("still")).is_empty());
    }
}
