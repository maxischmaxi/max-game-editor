//! Brings a clip made for one skeleton to another, by the body parts both have.
//!
//! Each part turns as far from its rest pose as it does in the source, seen from outside the
//! skeleton. That is right when both skeletons rest in the same pose, both in a T pose. One that
//! rests in another pose says how it stands in a T pose, and turns are counted from there.

use bevy_math::{Affine3A, Quat, Vec3};
use mge_format::{AnimClipDef, BoneTrackDef, HumanBone, RigDef, RotChannel, Vec3Channel};

use crate::{BoneTransform, ClipBinding, humanoid::extra_name, sample_clip, world_pose};

/// A skeleton and what its bones mean. Bones come parents first.
#[derive(Debug, Clone, Default)]
pub struct RetargetRig {
    pub names: Vec<String>,
    pub parents: Vec<Option<usize>>,
    pub rest: Vec<BoneTransform>,
    pub humanoid: Vec<(HumanBone, String)>,
    /// The pose turns are counted from, the rest pose when there is none.
    pub reference: Option<Vec<BoneTransform>>,
}

impl RetargetRig {
    /// The skeleton a rig file holds, none when it was saved without one.
    pub fn of(rig: &RigDef) -> Option<Self> {
        if rig.skeleton.is_empty() {
            return None;
        }
        let mut made = Self {
            humanoid: rig.humanoid.clone(),
            ..Self::default()
        };
        for (index, bone) in rig.skeleton.iter().enumerate() {
            made.names.push(bone.name.clone());
            made.parents.push(
                bone.parent
                    .map(|parent| parent as usize)
                    .filter(|parent| *parent < index),
            );
            made.rest.push(BoneTransform {
                translation: bone.translation,
                rotation: bone.rotation,
                scale: bone.scale,
            });
        }
        made.pose_as(&rig.t_pose);
        Some(made)
    }

    /// Counts turns from the rest pose with these bones turned another way.
    pub fn pose_as(&mut self, turned: &[(String, Quat)]) {
        let mut reference = self.rest.clone();
        let mut any = false;
        for (name, rotation) in turned {
            if let Some(bone) = self.names.iter().position(|each| each == name)
                && rotation.is_finite()
            {
                reference[bone].rotation = rotation.normalize();
                any = true;
            }
        }
        self.reference = any.then_some(reference);
    }

    fn reference(&self) -> &[BoneTransform] {
        match &self.reference {
            Some(reference) if reference.len() == self.rest.len() => reference,
            _ => &self.rest,
        }
    }

    /// Rotations that bring the limbs into a T pose: arms straight out to their side, legs
    /// straight down. Only bones that have to turn for it are named.
    pub fn t_pose(&self) -> Vec<(String, Quat)> {
        let mut pose = self.rest.clone();
        let rest = world_pose(&pose, &self.parents);
        let place = |world: &[Affine3A], bone: usize| Vec3::from(world[bone].translation);
        // the side an arm is on, by where it starts
        let middle = self
            .bone(HumanBone::Hips)
            .map_or(0.0, |hips| place(&rest, hips).x);
        let side = |part, fallback: f32| {
            let off = self
                .bone(part)
                .map_or(0.0, |bone| place(&rest, bone).x - middle);
            match off.abs() > 1e-4 {
                true => Vec3::X * off.signum(),
                false => Vec3::X * fallback,
            }
        };
        let left = side(HumanBone::LeftUpperArm, 1.0);
        let right = side(HumanBone::RightUpperArm, -1.0);
        use HumanBone::*;
        let limbs = [
            (LeftUpperArm, LeftLowerArm, left),
            (LeftLowerArm, LeftHand, left),
            (RightUpperArm, RightLowerArm, right),
            (RightLowerArm, RightHand, right),
            (LeftUpperLeg, LeftLowerLeg, Vec3::NEG_Y),
            (LeftLowerLeg, LeftFoot, Vec3::NEG_Y),
            (RightUpperLeg, RightLowerLeg, Vec3::NEG_Y),
            (RightLowerLeg, RightFoot, Vec3::NEG_Y),
        ];
        let mut turned = Vec::new();
        for (part, next, wanted) in limbs {
            let (Some(bone), Some(end)) = (self.bone(part), self.bone(next)) else {
                continue;
            };
            let world = world_pose(&pose, &self.parents);
            let Some(points) = (place(&world, end) - place(&world, bone)).try_normalize() else {
                continue;
            };
            let turn = Quat::from_rotation_arc(points, wanted);
            if turn.angle_between(Quat::IDENTITY) < 1e-3 {
                continue;
            }
            let above = match self.parents[bone] {
                Some(parent) => rotation(&world[parent]),
                None => Quat::IDENTITY,
            };
            let local = (above.inverse() * turn * rotation(&world[bone])).normalize();
            pose[bone].rotation = local;
            turned.push((self.names[bone].clone(), local));
        }
        turned
    }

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
/// and where the hips are. Bones that are no part, fingers and the like, come along when the
/// clip moves them and both skeletons name them alike. Events, length and looping stay.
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
    made.morphs = clip.morphs.clone();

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
    // what is no part goes by its name
    let mut named: Vec<(String, usize)> = Vec::new();
    for (theirs, name) in source.names.iter().enumerate() {
        let part = from.iter().flatten().any(|(bone, _)| *bone == theirs);
        if !part && clip.track(name).is_some() {
            named.push((extra_name(name), theirs));
        }
    }
    let mut extra: Vec<Option<usize>> = vec![None; target.names.len()];
    if !named.is_empty() {
        for (ours, name) in target.names.iter().enumerate() {
            if from[ours].is_none() {
                let name = extra_name(name);
                let found = named.iter().find(|(each, _)| *each == name);
                extra[ours] = found.map(|(_, theirs)| *theirs);
            }
        }
    }
    let source_rest = world_pose(source.reference(), &source.parents);
    let target_rest = world_pose(target.reference(), &target.parents);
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
            let pair = match (from[bone], extra[bone]) {
                (Some((theirs, part)), _) => Some((theirs, part == HumanBone::Hips)),
                (None, Some(theirs)) => Some((theirs, false)),
                (None, None) => None,
            };
            if let Some((theirs, hips)) = pair {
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
                if hips {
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
            reference: None,
        }
    }

    /// An arm of two bones at a shoulder, hanging down by `droop` from straight out to +x.
    fn armed(droop: f32) -> RetargetRig {
        rig(
            &[
                ("hips", None, bone(Vec3::Y, Quat::IDENTITY, 1.0)),
                (
                    "upper",
                    Some(0),
                    bone(Vec3::new(0.2, 0.5, 0.0), Quat::from_rotation_z(-droop), 1.0),
                ),
                ("lower", Some(1), bone(Vec3::X * 0.3, Quat::IDENTITY, 1.0)),
                ("hand", Some(2), bone(Vec3::X * 0.3, Quat::IDENTITY, 1.0)),
            ],
            &[
                (HumanBone::Hips, "hips"),
                (HumanBone::LeftUpperArm, "upper"),
                (HumanBone::LeftLowerArm, "lower"),
                (HumanBone::LeftHand, "hand"),
            ],
        )
    }

    #[test]
    fn a_skeleton_that_rests_with_its_arms_down_plays_as_one_in_a_t_pose() {
        let source = armed(0.0);
        let level = armed(0.0);
        let mut hanging = armed(0.8);
        assert!(level.t_pose().is_empty());
        let turned = hanging.t_pose();
        assert_eq!(turned.len(), 1);
        assert_eq!(turned[0].0, "upper");
        assert!(turned[0].1.angle_between(Quat::IDENTITY) < 1e-4);

        // the source lifts its arm straight up
        let mut clip = AnimClipDef::new(1.0);
        clip.frame_rate = 4.0;
        clip.track_mut("upper").rotation = RotChannel::Sampled(vec![
            (0.0, Quat::IDENTITY),
            (1.0, Quat::from_rotation_z(1.5)),
        ]);
        let hand = |rig: &RetargetRig| {
            let made = retarget_clip(&clip, &source, rig);
            let binding = ClipBinding::new(&made, &rig.names);
            let mut pose = rig.rest.clone();
            sample_clip(&made, &binding, 1.0, &rig.rest, 1.0, &mut pose);
            Vec3::from(world_pose(&pose, &rig.parents)[3].translation)
        };
        let wanted = hand(&level);
        // counted from where it hangs, the arm stops short
        assert!(hand(&hanging).distance(wanted) > 0.2);
        hanging.pose_as(&turned);
        assert!(hand(&hanging).distance(wanted) < 1e-3);
    }

    #[test]
    fn a_rig_file_gives_its_skeleton() {
        use mge_format::{AssetRef, RigBone};
        let mut rig = RigDef::new(AssetRef::new("hero.glb"), 0);
        assert!(RetargetRig::of(&rig).is_none());
        rig.set_human(HumanBone::Hips, "hips");
        for (name, parent) in [("hips", None), ("spine", Some(0)), ("odd", Some(7))] {
            rig.skeleton.push(RigBone {
                name: name.to_owned(),
                parent,
                translation: Vec3::Y,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            });
        }
        rig.t_pose
            .push(("spine".to_owned(), Quat::from_rotation_x(0.5)));
        rig.t_pose
            .push(("gone".to_owned(), Quat::from_rotation_x(0.5)));
        let made = RetargetRig::of(&rig).unwrap();
        assert_eq!(made.parents, [None, Some(0), None]);
        assert_eq!(made.bone(HumanBone::Hips), Some(0));
        let reference = made.reference.unwrap();
        assert_eq!(reference[0], made.rest[0]);
        assert!(
            reference[1]
                .rotation
                .angle_between(Quat::from_rotation_x(0.5))
                < 1e-5
        );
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

    #[test]
    fn fingers_follow_the_bone_of_the_same_name() {
        let source = rig(
            &[
                ("mixamorig:Hips", None, bone(Vec3::Y, Quat::IDENTITY, 1.0)),
                (
                    "mixamorig:LeftHandIndex1",
                    Some(0),
                    bone(Vec3::X, Quat::IDENTITY, 1.0),
                ),
                (
                    "mixamorig:LeftHandRing1",
                    Some(0),
                    bone(Vec3::X, Quat::IDENTITY, 1.0),
                ),
            ],
            &[(HumanBone::Hips, "mixamorig:Hips")],
        );
        let turned = Quat::from_rotation_y(0.7);
        let target = rig(
            &[
                ("pelvis", None, bone(Vec3::Y, Quat::IDENTITY, 1.0)),
                ("index_01_l", Some(0), bone(Vec3::X, turned, 1.0)),
                ("index_01_r", Some(0), bone(Vec3::NEG_X, turned, 1.0)),
                ("ring_01_l", Some(0), bone(Vec3::X, turned, 1.0)),
            ],
            &[(HumanBone::Hips, "pelvis")],
        );

        let curl = Quat::from_rotation_z(0.8);
        let mut clip = AnimClipDef::new(1.0);
        clip.frame_rate = 10.0;
        clip.track_mut("mixamorig:LeftHandIndex1").rotation =
            RotChannel::Sampled(vec![(0.0, Quat::IDENTITY), (1.0, curl)]);

        let made = retarget_clip(&clip, &source, &target);
        // the other hand has no such bone, and the ring finger no keys
        assert!(made.track("index_01_r").is_none());
        assert!(made.track("ring_01_l").is_none());
        let rest = world_pose(&target.rest, &target.parents);
        let binding = ClipBinding::new(&made, &target.names);
        let mut pose = target.rest.clone();
        sample_clip(&made, &binding, 1.0, &target.rest, 1.0, &mut pose);
        let end = world_pose(&pose, &target.parents);
        let finger = rotation(&end[1]) * rotation(&rest[1]).inverse();
        assert!(finger.angle_between(curl) < 1e-3);
    }

    /// Not a test of what is right: prints what bringing a long clip over costs.
    ///
    /// `cargo test -p mge_anim --release bake -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn a_long_clip_is_baked_in_time() {
        const BONES: usize = 65;
        const SECONDS: f32 = 60.0;
        let names: Vec<String> = (0..BONES).map(|bone| format!("bone{bone}")).collect();
        let bones: Vec<(&str, Option<usize>, BoneTransform)> = names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let rest = bone(Vec3::Y * 0.1, Quat::IDENTITY, 1.0);
                (name.as_str(), index.checked_sub(1), rest)
            })
            .collect();
        let build = rig(&bones, &[(HumanBone::Hips, "bone0")]);
        let mut clip = AnimClipDef::new(SECONDS);
        clip.frame_rate = 30.0;
        for (index, name) in names.iter().enumerate() {
            let keys = (0..=(SECONDS * 30.0) as usize).map(|frame| {
                let time = frame as f32 / 30.0;
                (
                    time,
                    Quat::from_rotation_z((time + index as f32).sin() * 0.3),
                )
            });
            clip.track_mut(name).rotation = RotChannel::Sampled(keys.collect());
        }
        let start = std::time::Instant::now();
        let made = retarget_clip(&clip, &build, &build);
        let took = start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(made.tracks.len(), BONES);
        println!("{BONES} bones over {SECONDS} s at 30 fps: {took:.1} ms");
    }
}
