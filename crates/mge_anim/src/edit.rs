//! Changes the keys of a track, whatever way its channels are stored in.

use std::f32::consts::{PI, TAU};

use bevy_math::{Quat, Vec3};
use mge_format::{BoneTrackDef, RotChannel, ScalarCurve, ScalarKey, Vec3Channel};

use crate::{
    BoneTransform, SAME_TIME, eval, quat_to_euler, sample_rot, sample_vec3, set_key,
    update_tangents,
};

pub(crate) trait Timed {
    fn time(&self) -> f32;
    fn set_time(&mut self, time: f32);
}

impl<T> Timed for (f32, T) {
    fn time(&self) -> f32 {
        self.0
    }

    fn set_time(&mut self, time: f32) {
        self.0 = time;
    }
}

impl Timed for ScalarKey {
    fn time(&self) -> f32 {
        self.t
    }

    fn set_time(&mut self, time: f32) {
        self.t = time;
    }
}

pub(crate) fn same(a: f32, b: f32) -> bool {
    (a - b).abs() <= SAME_TIME
}

fn has<K: Timed>(keys: &[K], t: f32) -> bool {
    keys.iter().any(|key| same(key.time(), t))
}

/// Puts a key into a list in order, in place of one at the same time.
fn put<T>(keys: &mut Vec<(f32, T)>, t: f32, value: T) -> usize {
    if let Some(at) = keys.iter().position(|key| same(key.0, t)) {
        keys[at].1 = value;
        return at;
    }
    let at = keys.partition_point(|key| key.0 < t);
    keys.insert(at, (t, value));
    at
}

pub(crate) fn retime<K: Timed>(keys: &mut Vec<K>, moves: &[(f32, f32)]) {
    let mut moved = vec![false; keys.len()];
    for (key, moved) in keys.iter_mut().zip(&mut moved) {
        if let Some((_, to)) = moves.iter().find(|(from, _)| same(*from, key.time())) {
            key.set_time(*to);
            *moved = true;
        }
    }
    if !moved.contains(&true) {
        return;
    }
    let landed: Vec<f32> = keys
        .iter()
        .zip(&moved)
        .filter(|(_, moved)| **moved)
        .map(|(key, _)| key.time())
        .collect();
    // a key that stayed gives way to one that lands on it
    let mut at = 0;
    keys.retain(|key| {
        let keep = moved[at] || !landed.iter().any(|time| same(*time, key.time()));
        at += 1;
        keep
    });
    keys.sort_by(|a, b| a.time().total_cmp(&b.time()));
    keys.dedup_by(|a, b| same(a.time(), b.time()));
}

pub(crate) fn drop_keys<K: Timed>(keys: &mut Vec<K>, times: &[f32]) {
    keys.retain(|key| !times.iter().any(|time| same(*time, key.time())));
}

fn settle(curves: &mut [ScalarCurve; 3]) -> bool {
    curves.iter_mut().for_each(update_tangents);
    curves.iter().all(|curve| curve.keys.is_empty())
}

fn key_vec3(channel: &mut Vec3Channel, t: f32, value: Vec3) {
    match channel {
        Vec3Channel::Rest => *channel = Vec3Channel::Sampled(vec![(t, value)]),
        Vec3Channel::Sampled(keys) => {
            put(keys, t, value);
        }
        Vec3Channel::Curves(curves) => {
            for (curve, value) in curves.iter_mut().zip(value.to_array()) {
                set_key(curve, t, value);
                update_tangents(curve);
            }
        }
    }
}

/// Keys the position of a bone at a time.
pub fn key_translation(track: &mut BoneTrackDef, t: f32, value: Vec3) {
    key_vec3(&mut track.translation, t, value);
}

/// Keys the scale of a bone at a time.
pub fn key_scale(track: &mut BoneTrackDef, t: f32, value: Vec3) {
    key_vec3(&mut track.scale, t, value);
}

/// Keys the rotation of a bone at a time.
pub fn key_rotation(track: &mut BoneTrackDef, t: f32, value: Quat) {
    let value = value.normalize();
    match &mut track.rotation {
        RotChannel::Rest => track.rotation = RotChannel::Sampled(vec![(t, value)]),
        RotChannel::Sampled(keys) => {
            let at = put(keys, t, value);
            // the same side as the key before, so the short way is taken
            for at in at.max(1)..keys.len() {
                if keys[at - 1].1.dot(keys[at].1) < 0.0 {
                    keys[at].1 = -keys[at].1;
                }
            }
        }
        RotChannel::Euler(curves) => {
            let angles = quat_to_euler(value).to_array();
            for (curve, mut angle) in curves.iter_mut().zip(angles) {
                // the turn that is nearest to where the curve is
                if let Some(near) = eval(curve, t) {
                    angle += ((near - angle + PI) / TAU).floor() * TAU;
                }
                set_key(curve, t, angle);
                update_tangents(curve);
            }
        }
    }
}

/// Moves the keys of a curve at the first time of every pair to the second one.
pub fn move_scalar_keys(curve: &mut ScalarCurve, moves: &[(f32, f32)]) {
    retime(&mut curve.keys, moves);
    update_tangents(curve);
}

/// Takes the keys of a curve at these times away.
pub fn drop_scalar_keys(curve: &mut ScalarCurve, times: &[f32]) {
    drop_keys(&mut curve.keys, times);
    update_tangents(curve);
}

/// Puts a key into a curve, in place of the one at its time.
pub fn put_scalar_key(curve: &mut ScalarCurve, key: ScalarKey) {
    drop_keys(&mut curve.keys, &[key.t]);
    let at = curve.keys.partition_point(|other| other.t < key.t);
    curve.keys.insert(at, key);
    update_tangents(curve);
}

/// Moves the keys at the first time of every pair to the second one.
pub fn move_keys(track: &mut BoneTrackDef, moves: &[(f32, f32)]) {
    for channel in [&mut track.translation, &mut track.scale] {
        match channel {
            Vec3Channel::Rest => {}
            Vec3Channel::Sampled(keys) => retime(keys, moves),
            Vec3Channel::Curves(curves) => {
                for curve in curves {
                    retime(&mut curve.keys, moves);
                    update_tangents(curve);
                }
            }
        }
    }
    match &mut track.rotation {
        RotChannel::Rest => {}
        RotChannel::Sampled(keys) => retime(keys, moves),
        RotChannel::Euler(curves) => {
            for curve in curves {
                retime(&mut curve.keys, moves);
                update_tangents(curve);
            }
        }
    }
}

/// Removes the keys at the given times. A channel left without keys rests.
pub fn delete_keys(track: &mut BoneTrackDef, times: &[f32]) {
    for channel in [&mut track.translation, &mut track.scale] {
        let empty = match channel {
            Vec3Channel::Rest => false,
            Vec3Channel::Sampled(keys) => {
                drop_keys(keys, times);
                keys.is_empty()
            }
            Vec3Channel::Curves(curves) => {
                for curve in curves.iter_mut() {
                    drop_keys(&mut curve.keys, times);
                }
                settle(curves)
            }
        };
        if empty {
            *channel = Vec3Channel::Rest;
        }
    }
    let empty = match &mut track.rotation {
        RotChannel::Rest => false,
        RotChannel::Sampled(keys) => {
            drop_keys(keys, times);
            keys.is_empty()
        }
        RotChannel::Euler(curves) => {
            for curve in curves.iter_mut() {
                drop_keys(&mut curve.keys, times);
            }
            settle(curves)
        }
    };
    if empty {
        track.rotation = RotChannel::Rest;
    }
}

/// What the channels of a track are keyed to at one time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KeyValues {
    pub translation: Option<Vec3>,
    pub rotation: Option<Quat>,
    pub scale: Option<Vec3>,
}

impl KeyValues {
    pub fn is_empty(&self) -> bool {
        self.translation.is_none() && self.rotation.is_none() && self.scale.is_none()
    }
}

fn vec3_at(channel: &Vec3Channel, t: f32, rest: Vec3) -> Option<Vec3> {
    let keyed = match channel {
        Vec3Channel::Rest => false,
        Vec3Channel::Sampled(keys) => has(keys, t),
        Vec3Channel::Curves(curves) => curves.iter().any(|curve| has(&curve.keys, t)),
    };
    keyed.then(|| sample_vec3(channel, t, rest))
}

/// The values of the channels that have a key at a time.
pub fn keys_at(track: &BoneTrackDef, t: f32, rest: BoneTransform) -> KeyValues {
    let turned = match &track.rotation {
        RotChannel::Rest => false,
        RotChannel::Sampled(keys) => has(keys, t),
        RotChannel::Euler(curves) => curves.iter().any(|curve| has(&curve.keys, t)),
    };
    KeyValues {
        translation: vec3_at(&track.translation, t, rest.translation),
        rotation: turned.then(|| sample_rot(&track.rotation, t, rest.rotation)),
        scale: vec3_at(&track.scale, t, rest.scale),
    }
}

/// Keys every channel that has a value.
pub fn paste_keys(track: &mut BoneTrackDef, t: f32, values: &KeyValues) {
    if let Some(value) = values.translation {
        key_translation(track, t, value);
    }
    if let Some(value) = values.rotation {
        key_rotation(track, t, value);
    }
    if let Some(value) = values.scale {
        key_scale(track, t, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{euler_to_quat, key_times, sample_track};

    fn rest() -> BoneTransform {
        BoneTransform::IDENTITY
    }

    #[test]
    fn a_key_on_a_resting_channel_starts_it() {
        let mut track = BoneTrackDef::new("arm");
        key_translation(&mut track, 0.5, Vec3::X);
        key_translation(&mut track, 0.0, Vec3::ZERO);
        key_translation(&mut track, 0.5, Vec3::Y);
        assert_eq!(
            track.translation,
            Vec3Channel::Sampled(vec![(0.0, Vec3::ZERO), (0.5, Vec3::Y)])
        );
        assert_eq!(track.rotation, RotChannel::Rest);
    }

    #[test]
    fn a_rotation_key_stays_on_the_side_of_its_neighbour() {
        let mut track = BoneTrackDef::new("arm");
        let turn = Quat::from_rotation_y(0.4);
        key_rotation(&mut track, 0.0, turn);
        key_rotation(&mut track, 1.0, -turn);
        let RotChannel::Sampled(keys) = &track.rotation else {
            panic!("not sampled");
        };
        assert!(keys[0].1.dot(keys[1].1) > 0.0);
    }

    #[test]
    fn an_euler_key_takes_the_turn_next_to_the_curve() {
        let mut track = BoneTrackDef::new("arm");
        let mut curves: [ScalarCurve; 3] = Default::default();
        // y is at three quarters of a turn already
        curves[1].keys.push(ScalarKey::new(0.0, 4.6));
        track.rotation = RotChannel::Euler(curves);
        key_rotation(&mut track, 1.0, euler_to_quat(Vec3::new(0.0, -1.5, 0.0)));
        let RotChannel::Euler(curves) = &track.rotation else {
            panic!("not euler");
        };
        assert!((curves[1].keys[1].v - (TAU - 1.5)).abs() < 1e-4);
    }

    #[test]
    fn moved_keys_replace_the_ones_they_land_on() {
        let mut track = BoneTrackDef::new("arm");
        for (t, x) in [(0.0, 0.0), (0.5, 1.0), (1.0, 2.0)] {
            key_translation(&mut track, t, Vec3::X * x);
            key_scale(&mut track, t, Vec3::ONE);
        }
        move_keys(&mut track, &[(0.5, 1.0)]);
        assert_eq!(key_times(&track), [0.0, 1.0]);
        assert_eq!(sample_track(&track, 1.0, rest()).translation, Vec3::X);
    }

    #[test]
    fn keys_that_move_together_keep_their_order() {
        let mut track = BoneTrackDef::new("arm");
        for t in [0.0, 0.25, 0.5] {
            key_translation(&mut track, t, Vec3::X * t);
        }
        // each one lands where the next one was
        move_keys(&mut track, &[(0.0, 0.25), (0.25, 0.5), (0.5, 0.75)]);
        assert_eq!(key_times(&track), [0.25, 0.5, 0.75]);
        assert_eq!(sample_track(&track, 0.25, rest()).translation, Vec3::ZERO);
    }

    #[test]
    fn a_channel_without_keys_rests_again() {
        let mut track = BoneTrackDef::new("arm");
        key_translation(&mut track, 0.0, Vec3::X);
        key_rotation(&mut track, 0.0, Quat::from_rotation_x(1.0));
        key_rotation(&mut track, 1.0, Quat::IDENTITY);
        delete_keys(&mut track, &[0.0]);
        assert_eq!(track.translation, Vec3Channel::Rest);
        assert_eq!(key_times(&track), [1.0]);
        delete_keys(&mut track, &[1.0]);
        assert!(track.is_rest());
    }

    #[test]
    fn copied_keys_paste_only_the_channels_they_had() {
        let mut track = BoneTrackDef::new("arm");
        key_translation(&mut track, 0.0, Vec3::X);
        key_rotation(&mut track, 0.5, Quat::from_rotation_z(1.0));
        let copied = keys_at(&track, 0.0, rest());
        assert_eq!(copied.translation, Some(Vec3::X));
        assert_eq!(copied.rotation, None);
        assert!(keys_at(&track, 0.3, rest()).is_empty());

        paste_keys(&mut track, 1.0, &copied);
        assert_eq!(sample_track(&track, 1.0, rest()).translation, Vec3::X);
        let RotChannel::Sampled(keys) = &track.rotation else {
            panic!("not sampled");
        };
        assert_eq!(keys.len(), 1);
    }
}
