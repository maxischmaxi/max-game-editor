//! Brings a clip made for one skeleton to another, by the body parts both have.
//!
//! Each part turns as far from its rest pose as it does in the source, seen from outside the
//! skeleton. That is right when both skeletons rest in the same pose, both in a T pose.

use bevy_math::{Affine3A, Quat, Vec3};
use mge_format::{AnimClipDef, BoneTrackDef, HumanBone, RotChannel, Vec3Channel};

use crate::{BoneTransform, ClipBinding, sample_clip, world_pose};

/// A skeleton and what its bones mean. Bones come parents first.
#[derive(Debug, Clone, Default)]
pub struct RetargetRig {
    pub names: Vec<String>,
    pub parents: Vec<Option<usize>>,
    pub rest: Vec<BoneTransform>,
    pub humanoid: Vec<(HumanBone, String)>,
}

impl RetargetRig {
    fn bone(&self, part: HumanBone) -> Option<usize> {
        let (_, name) = self.humanoid.iter().find(|(each, _)| *each == part)?;
        self.names.iter().position(|each| each == name)
    }

    /// How long a leg is at rest, the measure the hips move by. Falls back to their height.
    fn leg(&self, world: &[Affine3A]) -> Option<f32> {
        let place = |part| Some(Vec3::from(world[self.bone(part)?].translation));
        let hips = place(HumanBone::Hips)?;
        let sides = [
            [
                HumanBone::LeftUpperLeg,
                HumanBone::LeftLowerLeg,
                HumanBone::LeftFoot,
            ],
            [
                HumanBone::RightUpperLeg,
                HumanBone::RightLowerLeg,
                HumanBone::RightFoot,
            ],
        ];
        let leg = sides.iter().find_map(|[upper, lower, foot]| {
            let (upper, lower, foot) = (place(*upper)?, place(*lower)?, place(*foot)?);
            Some(upper.distance(lower) + lower.distance(foot))
        });
        Some(leg.unwrap_or(hips.y.abs())).filter(|length| *length > 1e-5)
    }
}

fn affine(bone: BoneTransform) -> Affine3A {
    Affine3A::from_scale_rotation_translation(bone.scale, bone.rotation, bone.translation)
}

fn rotation(world: &Affine3A) -> Quat {
    world.to_scale_rotation_translation().1
}

/// The clip as `target` plays it: a rotation key per frame for every part both skeletons have,
/// and where the hips are. Events, length and looping stay.
pub fn retarget_clip(
    clip: &AnimClipDef,
    source: &RetargetRig,
    target: &RetargetRig,
) -> AnimClipDef {
    let mut made = AnimClipDef::new(clip.duration);
    made.frame_rate = clip.frame_rate;
    made.looping = clip.looping;
    made.events = clip.events.clone();
    made.root_motion = clip.root_motion.clone();

    // source bone and part per target bone
    let mut from: Vec<Option<(usize, HumanBone)>> = vec![None; target.names.len()];
    for part in HumanBone::ALL {
        if let (Some(theirs), Some(ours)) = (source.bone(part), target.bone(part)) {
            from[ours] = Some((theirs, part));
            if source.names[theirs] == clip.root_motion.bone {
                made.root_motion.bone = target.names[ours].clone();
            }
        }
    }
    let source_rest = world_pose(&source.rest, &source.parents);
    let target_rest = world_pose(&target.rest, &target.parents);
    let scale = match (source.leg(&source_rest), target.leg(&target_rest)) {
        (Some(theirs), Some(ours)) => ours / theirs,
        _ => 1.0,
    };

    let mut tracks: Vec<Option<BoneTrackDef>> = vec![None; target.names.len()];
    let binding = ClipBinding::new(clip, &source.names);
    let rate = clip.frame_rate.max(1.0);
    let frames = (clip.duration * rate).round().max(0.0) as usize;
    let mut pose = source.rest.clone();
    let mut world: Vec<Affine3A> = Vec::with_capacity(target.names.len());
    for frame in 0..=frames {
        let time = (frame as f32 / rate).min(clip.duration);
        pose.copy_from_slice(&source.rest);
        // not wrapped, the last frame of a loop is its end
        sample_clip(clip, &binding, time, &source.rest, 1.0, &mut pose);
        let moved = world_pose(&pose, &source.parents);

        world.clear();
        for (bone, rest) in target.rest.iter().enumerate() {
            let above = match target.parents[bone] {
                Some(parent) if parent < bone => world[parent],
                _ => Affine3A::IDENTITY,
            };
            let mut local = *rest;
            if let Some((theirs, part)) = from[bone] {
                let turned = rotation(&moved[theirs]) * rotation(&source_rest[theirs]).inverse();
                let wanted = turned * rotation(&target_rest[bone]);
                let mut turn = (rotation(&above).inverse() * wanted).normalize();
                let track = tracks[bone].get_or_insert_with(|| {
                    let mut track = BoneTrackDef::new(target.names[bone].clone());
                    track.rotation = RotChannel::Sampled(Vec::new());
                    track
                });
                if let RotChannel::Sampled(keys) = &mut track.rotation {
                    // the same turn has two signs, the keys stay on one side
                    if keys.last().is_some_and(|(_, last)| last.dot(turn) < 0.0) {
                        turn = -turn;
                    }
                    keys.push((time, turn));
                }
                local.rotation = turn;
                if part == HumanBone::Hips {
                    let went = Vec3::from(moved[theirs].translation)
                        - Vec3::from(source_rest[theirs].translation);
                    let place = Vec3::from(target_rest[bone].translation) + went * scale;
                    local.translation = above.inverse().transform_point3(place);
                    if track.translation == Vec3Channel::Rest {
                        track.translation = Vec3Channel::Sampled(Vec::new());
                    }
                    if let Vec3Channel::Sampled(keys) = &mut track.translation {
                        keys.push((time, local.translation));
                    }
                }
            }
            world.push(above * affine(local));
        }
    }
    made.tracks = tracks.into_iter().flatten().collect();
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::{AnimEventDef, EventValue};

    fn bone(translation: Vec3, rotation: Quat, scale: f32) -> BoneTransform {
        BoneTransform {
            translation,
            rotation,
            scale: Vec3::splat(scale),
        }
    }

    fn rig(
        bones: &[(&str, Option<usize>, BoneTransform)],
        parts: &[(HumanBone, &str)],
    ) -> RetargetRig {
        RetargetRig {
            names: bones.iter().map(|bone| bone.0.to_owned()).collect(),
            parents: bones.iter().map(|bone| bone.1).collect(),
            rest: bones.iter().map(|bone| bone.2).collect(),
            humanoid: parts
                .iter()
                .map(|(part, name)| (*part, (*name).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn a_clip_moves_another_skeleton_the_same_way() {
        let source = rig(
            &[
                ("Hips", None, bone(Vec3::Y, Quat::IDENTITY, 1.0)),
                ("Spine", Some(0), bone(Vec3::Y * 0.5, Quat::IDENTITY, 1.0)),
                ("Tail", Some(0), bone(Vec3::Z, Quat::IDENTITY, 1.0)),
            ],
            &[(HumanBone::Hips, "Hips"), (HumanBone::Spine, "Spine")],
        );
        // twice as big, under a node that scales it, and its bones rest turned
        let turned = Quat::from_rotation_z(1.2);
        let target = rig(
            &[
                (
                    "Armature",
                    None,
                    bone(Vec3::ZERO, Quat::from_rotation_y(0.4), 2.0),
                ),
                ("pelvis", Some(0), bone(Vec3::Y, turned, 1.0)),
                (
                    "spine_01",
                    Some(1),
                    bone(Vec3::X * 0.5, Quat::from_rotation_x(0.3), 1.0),
                ),
                ("extra", Some(2), bone(Vec3::X, Quat::IDENTITY, 1.0)),
            ],
            &[(HumanBone::Hips, "pelvis"), (HumanBone::Spine, "spine_01")],
        );

        let mut clip = AnimClipDef::new(1.0);
        clip.frame_rate = 10.0;
        clip.root_motion.bone = "Hips".to_owned();
        clip.events.push(AnimEventDef {
            time: 0.5,
            name: "step".to_owned(),
            value: EventValue::None,
        });
        let bend = Quat::from_rotation_x(1.0);
        let lean = Quat::from_rotation_z(0.5);
        clip.track_mut("Hips").translation =
            Vec3Channel::Sampled(vec![(0.0, Vec3::Y), (1.0, Vec3::new(0.3, 1.2, 0.0))]);
        clip.track_mut("Hips").rotation =
            RotChannel::Sampled(vec![(0.0, Quat::IDENTITY), (1.0, lean)]);
        clip.track_mut("Spine").rotation =
            RotChannel::Sampled(vec![(0.0, Quat::IDENTITY), (1.0, bend)]);
        clip.track_mut("Tail").rotation =
            RotChannel::Sampled(vec![(0.0, Quat::IDENTITY), (1.0, bend)]);

        let made = retarget_clip(&clip, &source, &target);
        assert_eq!(made.tracks.len(), 2);
        assert_eq!(made.root_motion.bone, "pelvis");
        assert_eq!(made.events, clip.events);
        let RotChannel::Sampled(keys) = &made.track("spine_01").unwrap().rotation else {
            panic!("no keys");
        };
        assert_eq!(keys.len(), 11);

        let rest = world_pose(&target.rest, &target.parents);
        let binding = ClipBinding::new(&made, &target.names);
        let mut pose = target.rest.clone();
        sample_clip(&made, &binding, 1.0, &target.rest, 1.0, &mut pose);
        let end = world_pose(&pose, &target.parents);
        // seen from outside, each part turned as its source did
        let hips = rotation(&end[1]) * rotation(&rest[1]).inverse();
        assert!(hips.angle_between(lean) < 1e-3);
        let spine = rotation(&end[2]) * rotation(&rest[2]).inverse();
        assert!(spine.angle_between(lean * bend) < 1e-3);
        // the hips went twice as far, the skeleton is twice as tall
        let went = Vec3::from(end[1].translation) - Vec3::from(rest[1].translation);
        assert!(went.distance(Vec3::new(0.6, 0.4, 0.0)) < 1e-3, "{went}");

        // at the start nothing moved
        sample_clip(&made, &binding, 0.0, &target.rest, 1.0, &mut pose);
        for (now, rest) in pose.iter().zip(&target.rest) {
            assert!(now.rotation.angle_between(rest.rotation) < 1e-3);
            assert!(now.translation.distance(rest.translation) < 1e-4);
        }
    }
}
