//! Changes single keys of the curves of a track, what a curve editor does.

use mge_format::{BoneTrackDef, Interp, RotChannel, ScalarCurve, TangentMode, Vec3Channel};

use crate::{
    edit::{drop_keys, retime, same},
    set_key, update_tangents,
};

/// What a curve of a track moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    Translation,
    Rotation,
    Scale,
}

/// One of the nine curves a track can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CurveId {
    pub channel: Channel,
    /// 0, 1 and 2 for x, y and z.
    pub axis: usize,
}

impl CurveId {
    pub const ALL: [CurveId; 9] = {
        let channels = [Channel::Translation, Channel::Rotation, Channel::Scale];
        let mut all = [CurveId {
            channel: Channel::Translation,
            axis: 0,
        }; 9];
        let mut at = 0;
        while at < 9 {
            all[at] = CurveId {
                channel: channels[at / 3],
                axis: at % 3,
            };
            at += 1;
        }
        all
    };

    /// Place of the curve in [`CurveId::ALL`].
    pub fn index(self) -> usize {
        self.channel as usize * 3 + self.axis
    }
}

/// A key of a curve, by the time it is at.
pub type CurveKey = (CurveId, f32);

fn curves_of(track: &BoneTrackDef, channel: Channel) -> Option<&[ScalarCurve; 3]> {
    match (channel, &track.translation, &track.rotation, &track.scale) {
        (Channel::Translation, Vec3Channel::Curves(curves), _, _) => Some(curves),
        (Channel::Rotation, _, RotChannel::Euler(curves), _) => Some(curves),
        (Channel::Scale, _, _, Vec3Channel::Curves(curves)) => Some(curves),
        _ => None,
    }
}

fn curves_of_mut(track: &mut BoneTrackDef, channel: Channel) -> Option<&mut [ScalarCurve; 3]> {
    match channel {
        Channel::Translation => match &mut track.translation {
            Vec3Channel::Curves(curves) => Some(curves),
            _ => None,
        },
        Channel::Rotation => match &mut track.rotation {
            RotChannel::Euler(curves) => Some(curves),
            _ => None,
        },
        Channel::Scale => match &mut track.scale {
            Vec3Channel::Curves(curves) => Some(curves),
            _ => None,
        },
    }
}

/// A curve of a track, `None` while its channel rests or holds dense keys.
pub fn curve_of(track: &BoneTrackDef, id: CurveId) -> Option<&ScalarCurve> {
    curves_of(track, id.channel).map(|curves| &curves[id.axis])
}

pub fn curve_of_mut(track: &mut BoneTrackDef, id: CurveId) -> Option<&mut ScalarCurve> {
    curves_of_mut(track, id.channel).map(|curves| &mut curves[id.axis])
}

fn times_of(keys: &[CurveKey], id: CurveId) -> Vec<f32> {
    keys.iter()
        .filter(|(of, _)| *of == id)
        .map(|(_, time)| *time)
        .collect()
}

/// Moves keys in time and value. `dv` says how far the keys of a curve go up.
pub fn shift_curve_keys(
    track: &mut BoneTrackDef,
    keys: &[CurveKey],
    dt: f32,
    dv: impl Fn(CurveId) -> f32,
) {
    for id in CurveId::ALL {
        let times = times_of(keys, id);
        let Some(curve) = curve_of_mut(track, id).filter(|_| !times.is_empty()) else {
            continue;
        };
        let up = dv(id);
        for key in &mut curve.keys {
            if times.iter().any(|time| same(*time, key.t)) {
                key.v += up;
            }
        }
        let moves: Vec<(f32, f32)> = times.iter().map(|time| (*time, time + dt)).collect();
        retime(&mut curve.keys, &moves);
        update_tangents(curve);
    }
}

/// Removes keys. A channel left without any rests again.
pub fn delete_curve_keys(track: &mut BoneTrackDef, keys: &[CurveKey]) {
    for id in CurveId::ALL {
        let times = times_of(keys, id);
        if let Some(curve) = curve_of_mut(track, id).filter(|_| !times.is_empty()) {
            drop_keys(&mut curve.keys, &times);
            update_tangents(curve);
        }
    }
    let empty = |track: &BoneTrackDef, channel| {
        curves_of(track, channel)
            .is_some_and(|curves| curves.iter().all(|curve| curve.keys.is_empty()))
    };
    if empty(track, Channel::Translation) {
        track.translation = Vec3Channel::Rest;
    }
    if empty(track, Channel::Rotation) {
        track.rotation = RotChannel::Rest;
    }
    if empty(track, Channel::Scale) {
        track.scale = Vec3Channel::Rest;
    }
}

/// Puts a key onto a curve where it runs at that time, the curve keeps its place there.
pub fn insert_curve_key(track: &mut BoneTrackDef, id: CurveId, t: f32) -> bool {
    let Some(curve) = curve_of_mut(track, id) else {
        return false;
    };
    let Some(value) = crate::eval(curve, t) else {
        return false;
    };
    set_key(curve, t, value);
    true
}

/// Sets the slope a key is left with, or the one it is reached with. A key that
/// found its slopes itself keeps the one it is given from now on.
pub fn set_tangent(track: &mut BoneTrackDef, key: CurveKey, out: bool, slope: f32) {
    let Some(curve) = curve_of_mut(track, key.0) else {
        return;
    };
    let Some(key) = curve.keys.iter_mut().find(|at| same(at.t, key.1)) else {
        return;
    };
    if key.tangent == TangentMode::Broken {
        if out {
            key.tan_out = slope;
        } else {
            key.tan_in = slope;
        }
    } else {
        key.tangent = TangentMode::Free;
        key.tan_in = slope;
        key.tan_out = slope;
    }
}

fn each_key(
    track: &mut BoneTrackDef,
    keys: &[CurveKey],
    change: impl Fn(&mut mge_format::ScalarKey),
) {
    for id in CurveId::ALL {
        let times = times_of(keys, id);
        let Some(curve) = curve_of_mut(track, id).filter(|_| !times.is_empty()) else {
            continue;
        };
        for key in &mut curve.keys {
            if times.iter().any(|time| same(*time, key.t)) {
                change(key);
            }
        }
        update_tangents(curve);
    }
}

/// Says how keys find their slopes.
pub fn set_tangent_mode(track: &mut BoneTrackDef, keys: &[CurveKey], mode: TangentMode) {
    each_key(track, keys, |key| key.tangent = mode);
}

/// Says how the curve runs on from keys.
pub fn set_interp(track: &mut BoneTrackDef, keys: &[CurveKey], interp: Interp) {
    each_key(track, keys, |key| key.interp = interp);
}

#[cfg(test)]
mod tests {
    use bevy_math::Vec3;
    use mge_format::ScalarKey;

    use super::*;

    const X: CurveId = CurveId {
        channel: Channel::Translation,
        axis: 0,
    };

    fn track() -> BoneTrackDef {
        let mut track = BoneTrackDef::new("arm");
        let mut curves: [ScalarCurve; 3] = Default::default();
        for (t, v) in [(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)] {
            curves[0].keys.push(ScalarKey::new(t, v));
        }
        update_tangents(&mut curves[0]);
        track.translation = Vec3Channel::Curves(curves);
        track
    }

    #[test]
    fn every_curve_has_its_place() {
        for (at, id) in CurveId::ALL.into_iter().enumerate() {
            assert_eq!(id.index(), at);
        }
        let track = track();
        assert!(curve_of(&track, X).is_some());
        assert!(curve_of(&track, CurveId::ALL[4]).is_none());
    }

    #[test]
    fn a_key_moves_in_time_and_value() {
        let mut track = track();
        shift_curve_keys(&mut track, &[(X, 0.5)], 0.25, |_| 2.0);
        let keys = &curve_of(&track, X).unwrap().keys;
        assert_eq!((keys[1].t, keys[1].v), (0.75, 3.0));
        // onto the last key, which gives way
        shift_curve_keys(&mut track, &[(X, 0.75)], 0.25, |_| 0.0);
        let keys = &curve_of(&track, X).unwrap().keys;
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[1].v, 3.0);
    }

    #[test]
    fn a_channel_without_curve_keys_rests() {
        let mut track = track();
        delete_curve_keys(&mut track, &[(X, 0.0), (X, 0.5)]);
        assert_eq!(curve_of(&track, X).unwrap().keys.len(), 1);
        delete_curve_keys(&mut track, &[(X, 1.0)]);
        assert_eq!(track.translation, Vec3Channel::Rest);
    }

    #[test]
    fn a_new_key_sits_on_the_curve() {
        let mut track = track();
        let before = crate::sample_vec3(&track.translation, 0.25, Vec3::ZERO).x;
        assert!(insert_curve_key(&mut track, X, 0.25));
        let key = curve_of(&track, X).unwrap().keys[1];
        assert_eq!((key.t, key.v), (0.25, before));
        assert!(!insert_curve_key(&mut track, CurveId::ALL[4], 0.25));
    }

    #[test]
    fn a_slope_set_by_hand_is_kept() {
        let mut track = track();
        set_tangent(&mut track, (X, 0.5), true, 3.0);
        let key = curve_of(&track, X).unwrap().keys[1];
        assert_eq!(
            (key.tangent, key.tan_in, key.tan_out),
            (TangentMode::Free, 3.0, 3.0)
        );

        set_tangent_mode(&mut track, &[(X, 0.5)], TangentMode::Broken);
        set_tangent(&mut track, (X, 0.5), false, -1.0);
        let key = curve_of(&track, X).unwrap().keys[1];
        assert_eq!((key.tan_in, key.tan_out), (-1.0, 3.0));

        set_tangent_mode(&mut track, &[(X, 0.5)], TangentMode::Auto);
        let key = curve_of(&track, X).unwrap().keys[1];
        assert_eq!((key.tan_in, key.tan_out), (0.0, 0.0));

        set_interp(&mut track, &[(X, 0.0)], Interp::Step);
        assert_eq!(
            crate::sample_vec3(&track.translation, 0.4, Vec3::ZERO).x,
            0.0
        );
    }
}
