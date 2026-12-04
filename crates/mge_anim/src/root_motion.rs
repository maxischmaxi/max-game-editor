//! Events a clock passes and the motion a clip hands from its root bone to what it animates.

use bevy_math::{Quat, Vec3};
use mge_format::{AnimClipDef, AnimEventDef, RootMotionMode};

use crate::{BoneTransform, sample_track};

/// How a clock got from one time of a clip to another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub from: f32,
    pub to: f32,
    /// The clock runs backwards.
    pub backwards: bool,
    /// The clock went over the end of a looping clip and came in at the other one.
    pub wrapped: bool,
    /// The clock stopped at `to` for good, so what sits right there is passed too.
    pub stopped: bool,
}

impl Span {
    /// The stretches the clock ran through, each in the direction it ran.
    fn stretches(&self, duration: f32) -> [Option<(f32, f32)>; 2] {
        match (self.wrapped, self.backwards) {
            (false, _) => [Some((self.from, self.to)), None],
            (true, false) => [Some((self.from, duration)), Some((0.0, self.to))],
            (true, true) => [Some((self.from, 0.0)), Some((duration, self.to))],
        }
    }

    fn passes(&self, time: f32, duration: f32) -> bool {
        let inside = |from: f32, to: f32, closed: bool| match self.backwards {
            false => time >= from && (time < to || closed && time <= to),
            true => time <= from && (time > to || closed && time >= to),
        };
        if !self.wrapped {
            return inside(self.from, self.to, self.stopped);
        }
        match self.backwards {
            false => inside(self.from, duration, true) || inside(0.0, self.to, false),
            true => inside(self.from, 0.0, true) || inside(duration, self.to, false),
        }
    }
}

/// The events of a clip a clock passed, each once.
pub fn events_in(clip: &AnimClipDef, span: Span) -> impl Iterator<Item = &AnimEventDef> {
    clip.events
        .iter()
        .filter(move |event| span.passes(event.time.clamp(0.0, clip.duration), clip.duration))
}

/// Index of the track root motion is taken from, when the clip has any.
pub fn root_track(clip: &AnimClipDef) -> Option<usize> {
    if clip.root_motion.mode == RootMotionMode::Off {
        return None;
    }
    clip.tracks
        .iter()
        .position(|track| track.bone == clip.root_motion.bone)
}

/// The turn of a rotation about the up axis.
fn yaw(rotation: Quat) -> Quat {
    let twist = Quat::from_xyzw(0.0, rotation.y, 0.0, rotation.w);
    if twist.length_squared() < 1e-8 {
        Quat::IDENTITY
    } else {
        twist.normalize()
    }
}

/// The part of the root bone that is motion.
fn motion(mode: RootMotionMode, bone: BoneTransform) -> (Vec3, Quat) {
    let flat = Vec3::new(bone.translation.x, 0.0, bone.translation.z);
    match mode {
        RootMotionMode::Off => (Vec3::ZERO, Quat::IDENTITY),
        RootMotionMode::Planar => (flat, Quat::IDENTITY),
        RootMotionMode::PlanarYaw => (flat, yaw(bone.rotation)),
        RootMotionMode::Full => (bone.translation, bone.rotation),
    }
}

fn then(a: (Vec3, Quat), b: (Vec3, Quat)) -> (Vec3, Quat) {
    (a.0 + a.1 * b.0, (a.1 * b.1).normalize())
}

fn back(a: (Vec3, Quat)) -> (Vec3, Quat) {
    let turn = a.1.inverse();
    (-(turn * a.0), turn)
}

/// The root bone with its motion taken out: it stays where the clip starts.
pub fn root_pose(
    mode: RootMotionMode,
    sampled: BoneTransform,
    start: BoneTransform,
) -> BoneTransform {
    let stay = then(motion(mode, start), back(motion(mode, sampled)));
    BoneTransform {
        translation: stay.0 + stay.1 * sampled.translation,
        rotation: (stay.1 * sampled.rotation).normalize(),
        scale: sampled.scale,
    }
}

/// How far the root bone carried the model while a clock ran, in the space the bone lives in.
///
/// Applied after what the model moved so far, this and [`root_pose`] together look
/// like the clip as it was made.
pub fn root_delta(
    clip: &AnimClipDef,
    track: usize,
    rest: BoneTransform,
    span: Span,
) -> (Vec3, Quat) {
    let mode = clip.root_motion.mode;
    let Some(track) = clip.tracks.get(track) else {
        return (Vec3::ZERO, Quat::IDENTITY);
    };
    let at = |time: f32| motion(mode, sample_track(track, time, rest));
    let start = at(0.0);
    let mut moved = (Vec3::ZERO, Quat::IDENTITY);
    for (from, to) in span.stretches(clip.duration).into_iter().flatten() {
        moved = then(moved, then(back(at(from)), at(to)));
    }
    then(then(start, moved), back(start))
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use mge_format::{AnimEventDef, EventValue, RootMotionDef, RotChannel, Vec3Channel};

    use super::*;

    fn span(from: f32, to: f32) -> Span {
        Span {
            from,
            to,
            backwards: false,
            wrapped: false,
            stopped: false,
        }
    }

    fn clip() -> AnimClipDef {
        let mut clip = AnimClipDef::new(1.0);
        for (time, name) in [(0.0, "start"), (0.5, "step"), (1.0, "end")] {
            clip.events.push(AnimEventDef {
                time,
                name: name.to_owned(),
                value: EventValue::None,
            });
        }
        clip
    }

    fn names(clip: &AnimClipDef, span: Span) -> Vec<&str> {
        events_in(clip, span)
            .map(|event| event.name.as_str())
            .collect()
    }

    #[test]
    fn an_event_fires_once_as_the_clock_passes() {
        let clip = clip();
        assert_eq!(names(&clip, span(0.0, 0.3)), ["start"]);
        assert_eq!(names(&clip, span(0.3, 0.5)), [""; 0]);
        assert_eq!(names(&clip, span(0.5, 0.7)), ["step"]);
        assert_eq!(names(&clip, span(0.7, 1.0)), [""; 0]);
    }

    #[test]
    fn a_clock_that_stops_passes_the_end() {
        let clip = clip();
        let stopped = Span {
            stopped: true,
            ..span(0.7, 1.0)
        };
        assert_eq!(names(&clip, stopped), ["end"]);
    }

    #[test]
    fn a_wrap_passes_both_ends() {
        let clip = clip();
        let wrapped = Span {
            wrapped: true,
            ..span(0.9, 0.1)
        };
        assert_eq!(names(&clip, wrapped), ["start", "end"]);
        let backwards = Span {
            backwards: true,
            wrapped: true,
            ..span(0.1, 0.6)
        };
        assert_eq!(names(&clip, backwards), ["start", "end"]);
        let backwards = Span {
            backwards: true,
            ..span(0.6, 0.4)
        };
        assert_eq!(names(&clip, backwards), ["step"]);
    }

    fn walk(mode: RootMotionMode) -> AnimClipDef {
        let mut clip = AnimClipDef::new(1.0);
        clip.root_motion = RootMotionDef {
            bone: "hips".to_owned(),
            mode,
        };
        let track = clip.track_mut("hips");
        track.translation = Vec3Channel::Sampled(vec![
            (0.0, Vec3::new(0.0, 1.0, 0.0)),
            (1.0, Vec3::new(0.0, 1.5, 2.0)),
        ]);
        track.rotation = RotChannel::Sampled(vec![
            (0.0, Quat::IDENTITY),
            (1.0, Quat::from_rotation_y(FRAC_PI_2)),
        ]);
        clip
    }

    #[test]
    fn a_clip_without_root_motion_has_no_root_track() {
        assert_eq!(root_track(&walk(RootMotionMode::Off)), None);
        assert_eq!(root_track(&walk(RootMotionMode::Planar)), Some(0));
    }

    #[test]
    fn planar_motion_leaves_the_height_to_the_bone() {
        let clip = walk(RootMotionMode::Planar);
        let rest = BoneTransform::IDENTITY;
        let (moved, turned) = root_delta(&clip, 0, rest, span(0.0, 0.5));
        assert!(moved.abs_diff_eq(Vec3::new(0.0, 0.0, 1.0), 1e-5), "{moved}");
        assert!(turned.abs_diff_eq(Quat::IDENTITY, 1e-5));

        let start = sample_track(&clip.tracks[0], 0.0, rest);
        let sampled = sample_track(&clip.tracks[0], 0.5, rest);
        let bone = root_pose(clip.root_motion.mode, sampled, start);
        assert!(
            bone.translation
                .abs_diff_eq(Vec3::new(0.0, 1.25, 0.0), 1e-5)
        );
        assert!(bone.rotation.abs_diff_eq(sampled.rotation, 1e-5));
    }

    #[test]
    fn motion_and_pose_together_are_the_clip() {
        for mode in [
            RootMotionMode::Planar,
            RootMotionMode::PlanarYaw,
            RootMotionMode::Full,
        ] {
            let clip = walk(mode);
            let rest = BoneTransform::IDENTITY;
            let start = sample_track(&clip.tracks[0], 0.0, rest);
            // the model, moved in three steps
            let mut model = (Vec3::ZERO, Quat::IDENTITY);
            for (from, to) in [(0.0, 0.2), (0.2, 0.7), (0.7, 1.0)] {
                model = then(model, root_delta(&clip, 0, rest, span(from, to)));
            }
            let sampled = sample_track(&clip.tracks[0], 1.0, rest);
            let bone = root_pose(mode, sampled, start);
            let seen = then(model, (bone.translation, bone.rotation));
            assert!(
                seen.0.abs_diff_eq(sampled.translation, 1e-4),
                "{mode:?} {}",
                seen.0
            );
            assert!(
                seen.1.abs_diff_eq(sampled.rotation, 1e-4),
                "{mode:?} {}",
                seen.1
            );
        }
    }

    #[test]
    fn a_wrap_keeps_walking() {
        let clip = walk(RootMotionMode::Planar);
        let wrapped = Span {
            wrapped: true,
            ..span(0.9, 0.1)
        };
        let (moved, _) = root_delta(&clip, 0, BoneTransform::IDENTITY, wrapped);
        assert!(moved.abs_diff_eq(Vec3::new(0.0, 0.0, 0.4), 1e-5), "{moved}");
    }
}
