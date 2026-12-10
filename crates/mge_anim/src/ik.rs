//! Turns a chain of bones so its last one reaches a point.
//!
//! Works in the space of the skeleton: a bone without a parent is placed by its own transform.

use bevy_math::{Affine3A, Quat, Vec3};

use crate::BoneTransform;

/// How close the tip has to get before a long chain stops trying.
const CLOSE: f32 = 1e-4;
const ROUNDS: usize = 24;

fn affine(bone: BoneTransform) -> Affine3A {
    Affine3A::from_scale_rotation_translation(bone.scale, bone.rotation, bone.translation)
}

fn rotation(world: &Affine3A) -> Quat {
    world.to_scale_rotation_translation().1
}

/// Where every bone of a pose is in the space of the skeleton, bones come parents first.
pub fn world_pose(pose: &[BoneTransform], parents: &[Option<usize>]) -> Vec<Affine3A> {
    let mut world = Vec::with_capacity(pose.len());
    place_all(pose, parents, &mut world);
    world
}

fn place_all(pose: &[BoneTransform], parents: &[Option<usize>], world: &mut Vec<Affine3A>) {
    world.clear();
    for (index, bone) in pose.iter().enumerate() {
        let local = affine(*bone);
        let placed = match parents.get(index).copied().flatten() {
            Some(parent) if parent < index => world[parent] * local,
            _ => local,
        };
        world.push(placed);
    }
}

/// The bones of a chain from its top to its tip: the tip and `length` bones above it.
pub fn ik_chain(parents: &[Option<usize>], tip: usize, length: usize) -> Vec<usize> {
    let mut chain = vec![tip];
    let mut at = tip;
    while chain.len() <= length {
        let Some(parent) = parents.get(at).copied().flatten() else {
            break;
        };
        chain.push(parent);
        at = parent;
    }
    chain.reverse();
    chain
}

/// Some direction at a right angle to `along`.
fn beside(along: Vec3) -> Vec3 {
    let other = if along.y.abs() < 0.9 {
        Vec3::Y
    } else {
        Vec3::X
    };
    along.cross(other).normalize_or_zero()
}

/// Joints of two bones that reach `target`, bent towards `bend`.
fn two_bones(joints: &[Vec3], target: Vec3, bend: Vec3, solved: &mut Vec<Vec3>) {
    let top = joints[0];
    let upper = joints[0].distance(joints[1]);
    let lower = joints[1].distance(joints[2]);
    let reach = upper + lower;
    let wanted = target - top;
    let along = wanted.try_normalize().unwrap_or(Vec3::Y);
    let least = (upper - lower).abs();
    if reach <= f32::EPSILON {
        // bones without length stay where they are
        solved.extend_from_slice(&joints[..3]);
        return;
    }
    // a bone much shorter than the other leaves no room between the limits
    let low = least + reach * 1e-4;
    let distance = wanted
        .length()
        .clamp(low.min(reach * 0.9999), reach * 0.9999);
    let side = (bend - along * bend.dot(along))
        .try_normalize()
        .unwrap_or_else(|| beside(along));
    let near = ((upper * upper + distance * distance - lower * lower)
        / (2.0 * upper * distance).max(f32::EPSILON))
    .clamp(-1.0, 1.0);
    let middle = top + (along * near + side * (1.0 - near * near).sqrt()) * upper;
    solved.extend([top, middle, top + along * distance]);
}

/// Joints of any number of bones that reach `target`, by pulling the chain back and forth.
fn many_bones(joints: &[Vec3], target: Vec3, lengths: &mut Vec<f32>, solved: &mut Vec<Vec3>) {
    lengths.clear();
    lengths.extend(joints.windows(2).map(|pair| pair[0].distance(pair[1])));
    let top = joints[0];
    solved.extend_from_slice(joints);
    let last = solved.len() - 1;
    if top.distance(target) >= lengths.iter().sum::<f32>() {
        // out of reach, it points straight at the target
        let along = (target - top).try_normalize().unwrap_or(Vec3::Y);
        for index in 1..=last {
            solved[index] = solved[index - 1] + along * lengths[index - 1];
        }
        return;
    }
    for _ in 0..ROUNDS {
        if solved[last].distance(target) <= CLOSE {
            break;
        }
        solved[last] = target;
        for index in (0..last).rev() {
            let along = (solved[index] - solved[index + 1])
                .try_normalize()
                .unwrap_or(Vec3::Y);
            solved[index] = solved[index + 1] + along * lengths[index];
        }
        solved[0] = top;
        for index in 1..=last {
            let along = (solved[index] - solved[index - 1])
                .try_normalize()
                .unwrap_or(Vec3::Y);
            solved[index] = solved[index - 1] + along * lengths[index - 1];
        }
    }
}

/// Where a chain is asked to go, in the space of the skeleton.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IkAim {
    pub target: Vec3,
    /// What a chain of two bones bends towards, else it keeps bending the way it does.
    pub pole: Option<Vec3>,
    /// The way the tip faces in the end, else the way it did.
    pub facing: Option<Quat>,
}

impl IkAim {
    pub fn at(target: Vec3) -> Self {
        Self {
            target,
            pole: None,
            facing: None,
        }
    }
}

/// What solving a chain needs to keep, so nothing is allocated again each time.
#[derive(Debug, Default)]
pub struct IkScratch {
    world: Vec<Affine3A>,
    joints: Vec<Vec3>,
    solved: Vec<Vec3>,
    lengths: Vec<f32>,
}

/// Turns the bones of `chain` so its tip gets to `target`, as far as it reaches.
///
/// `chain` runs from its top to its tip, each bone the parent of the next. A chain of two
/// bones bends towards `pole`, or keeps bending the way it does. The tip keeps facing the way it
/// did. Only rotations change.
pub fn solve_ik(
    pose: &mut [BoneTransform],
    parents: &[Option<usize>],
    chain: &[usize],
    target: Vec3,
    pole: Option<Vec3>,
) {
    let aim = IkAim {
        target,
        pole,
        facing: None,
    };
    solve_ik_with(&mut IkScratch::default(), pose, parents, chain, aim);
}

/// [`solve_ik`] with everything a chain can be asked for, and room that is used again.
pub fn solve_ik_with(
    scratch: &mut IkScratch,
    pose: &mut [BoneTransform],
    parents: &[Option<usize>],
    chain: &[usize],
    aim: IkAim,
) {
    if chain.len() < 2 || chain.iter().any(|bone| *bone >= pose.len()) || !aim.target.is_finite() {
        return;
    }
    place_all(pose, parents, &mut scratch.world);
    let world = &scratch.world;
    let joints = &mut scratch.joints;
    joints.clear();
    joints.extend(
        chain
            .iter()
            .map(|bone| Vec3::from(world[*bone].translation)),
    );
    let solved = &mut scratch.solved;
    solved.clear();
    match chain.len() {
        3 => {
            let bend = match aim.pole {
                Some(pole) => pole - joints[0],
                None => joints[1] - joints[0],
            };
            two_bones(joints, aim.target, bend, solved);
        }
        _ => many_bones(joints, aim.target, &mut scratch.lengths, solved),
    }

    let tip = chain[chain.len() - 1];
    let tip_facing = aim.facing.unwrap_or_else(|| rotation(&world[tip]));
    let mut above = match parents.get(chain[0]).copied().flatten() {
        Some(parent) => world[parent],
        None => Affine3A::IDENTITY,
    };
    for (index, bone) in chain.iter().enumerate() {
        let above_facing = rotation(&above);
        if index + 1 == chain.len() {
            pose[*bone].rotation = (above_facing.inverse() * tip_facing).normalize();
            break;
        }
        let placed = above * affine(pose[*bone]);
        let next = placed.transform_point3(pose[chain[index + 1]].translation);
        let here = Vec3::from(placed.translation);
        let from = (next - here).try_normalize();
        let to = (solved[index + 1] - solved[index]).try_normalize();
        if let (Some(from), Some(to)) = (from, to) {
            let turned = Quat::from_rotation_arc(from, to) * rotation(&placed);
            pose[*bone].rotation = (above_facing.inverse() * turned).normalize();
        }
        above *= affine(pose[*bone]);
    }
}

/// Where one bone is in the space of the skeleton.
pub fn bone_world(pose: &[BoneTransform], parents: &[Option<usize>], bone: usize) -> Affine3A {
    let mut placed = affine(pose[bone]);
    let mut at = bone;
    while let Some(parent) = parents.get(at).copied().flatten() {
        if parent >= at {
            break;
        }
        placed = affine(pose[parent]) * placed;
        at = parent;
    }
    placed
}

/// Turns one bone so its `forward` points at `target`, by `limit` radians at most.
///
/// `forward` is in the space of the bone, `target` in the one of the skeleton. `weight` is how
/// much of the turn is taken.
pub fn look_at(
    pose: &mut [BoneTransform],
    parents: &[Option<usize>],
    bone: usize,
    forward: Vec3,
    target: Vec3,
    limit: f32,
    weight: f32,
) {
    if bone >= pose.len() || !target.is_finite() {
        return;
    }
    let placed = bone_world(pose, parents, bone);
    let facing = rotation(&placed);
    let now = (facing * forward).try_normalize();
    let wanted = (target - Vec3::from(placed.translation)).try_normalize();
    let (Some(now), Some(wanted)) = (now, wanted) else {
        return;
    };
    let (axis, angle) = Quat::from_rotation_arc(now, wanted).to_axis_angle();
    let angle = angle.min(limit.max(0.0)) * weight.clamp(0.0, 1.0);
    let turned = Quat::from_axis_angle(axis, angle) * facing;
    // what is above the bone did not turn
    let above = facing * pose[bone].rotation.inverse();
    pose[bone].rotation = (above.inverse() * turned).normalize();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_bones_of_which_one_has_no_length_do_not_panic() {
        let mut solved = Vec::new();
        let joints = [Vec3::ZERO, Vec3::Y, Vec3::Y];
        two_bones(&joints, Vec3::new(0.5, 0.5, 0.0), Vec3::Z, &mut solved);
        assert!(solved.iter().all(|joint| joint.is_finite()), "{solved:?}");
        solved.clear();
        two_bones(&[Vec3::ZERO; 3], Vec3::X, Vec3::Z, &mut solved);
        assert!(solved.iter().all(|joint| joint.is_finite()), "{solved:?}");
    }

    /// A chain of bones one unit long each, pointing up, under a root that stays put.
    fn chain(bones: usize) -> (Vec<BoneTransform>, Vec<Option<usize>>) {
        let mut pose = vec![BoneTransform::IDENTITY];
        let mut parents = vec![None];
        for index in 0..bones {
            pose.push(BoneTransform {
                translation: Vec3::Y,
                ..BoneTransform::IDENTITY
            });
            parents.push(Some(index));
        }
        // the root is turned and moved so nothing depends on it sitting at the origin
        pose[0].translation = Vec3::new(0.5, 0.0, 0.0);
        pose[0].rotation = Quat::from_rotation_y(0.7);
        (pose, parents)
    }

    fn place(pose: &[BoneTransform], parents: &[Option<usize>], bone: usize) -> Vec3 {
        world_pose(pose, parents)[bone].translation.into()
    }

    #[test]
    fn a_chain_is_the_tip_and_the_bones_above_it() {
        let (_, parents) = chain(4);
        assert_eq!(ik_chain(&parents, 4, 2), vec![2, 3, 4]);
        assert_eq!(ik_chain(&parents, 2, 9), vec![0, 1, 2]);
    }

    #[test]
    fn two_bones_reach_a_point_and_bend_towards_the_pole() {
        let (mut pose, parents) = chain(3);
        let links = ik_chain(&parents, 3, 2);
        let top = place(&pose, &parents, 1);
        let target = top + Vec3::new(1.2, 0.3, 0.0);
        let pole = top + Vec3::new(0.0, 0.0, 5.0);
        let facing = rotation(&world_pose(&pose, &parents)[3]);
        solve_ik(&mut pose, &parents, &links, target, Some(pole));
        assert!(place(&pose, &parents, 3).distance(target) < 1e-3);
        assert!(place(&pose, &parents, 1).distance(top) < 1e-5);
        assert!(place(&pose, &parents, 2).z > top.z + 0.1);
        // the bones keep their length and the tip its facing
        assert!((place(&pose, &parents, 2).distance(top) - 1.0).abs() < 1e-3);
        let now = rotation(&world_pose(&pose, &parents)[3]);
        assert!(now.angle_between(facing) < 1e-3);

        let pole = top + Vec3::new(0.0, 0.0, -5.0);
        solve_ik(&mut pose, &parents, &links, target, Some(pole));
        assert!(place(&pose, &parents, 3).distance(target) < 1e-3);
        assert!(place(&pose, &parents, 2).z < top.z - 0.1);
    }

    #[test]
    fn a_point_out_of_reach_is_pointed_at() {
        let (mut pose, parents) = chain(3);
        let links = ik_chain(&parents, 3, 2);
        let top = place(&pose, &parents, 1);
        solve_ik(&mut pose, &parents, &links, top + Vec3::X * 10.0, None);
        assert!(place(&pose, &parents, 3).distance(top + Vec3::X * 2.0) < 1e-2);
    }

    #[test]
    fn a_long_chain_reaches_a_point_too() {
        let (mut pose, parents) = chain(5);
        let links = ik_chain(&parents, 5, 4);
        let top = place(&pose, &parents, 1);
        let target = top + Vec3::new(1.5, 1.0, -0.8);
        solve_ik(&mut pose, &parents, &links, target, None);
        assert!(place(&pose, &parents, 5).distance(target) < 1e-2);
        assert!(place(&pose, &parents, 1).distance(top) < 1e-5);
        for bone in 2..=5 {
            let length = place(&pose, &parents, bone).distance(place(&pose, &parents, bone - 1));
            assert!((length - 1.0).abs() < 1e-3);
        }

        solve_ik(&mut pose, &parents, &links, top + Vec3::Z * 9.0, None);
        assert!(place(&pose, &parents, 5).distance(top + Vec3::Z * 4.0) < 1e-2);
    }

    #[test]
    fn the_tip_faces_the_way_it_is_asked_to() {
        let (mut pose, parents) = chain(3);
        let links = ik_chain(&parents, 3, 2);
        let top = place(&pose, &parents, 1);
        let facing = Quat::from_rotation_x(0.9);
        let aim = IkAim {
            facing: Some(facing),
            ..IkAim::at(top + Vec3::new(1.0, 0.5, 0.2))
        };
        let mut scratch = IkScratch::default();
        solve_ik_with(&mut scratch, &mut pose, &parents, &links, aim);
        // the room is used again and gives the same
        let once = pose.clone();
        solve_ik_with(&mut scratch, &mut pose, &parents, &links, aim);
        assert!(place(&pose, &parents, 3).distance(aim.target) < 1e-3);
        assert!(rotation(&world_pose(&pose, &parents)[3]).angle_between(facing) < 1e-3);
        assert!(pose[3].rotation.angle_between(once[3].rotation) < 1e-3);
        assert!(bone_world(&pose, &parents, 3).abs_diff_eq(world_pose(&pose, &parents)[3], 1e-5));
    }

    #[test]
    fn a_target_that_is_no_number_changes_nothing() {
        let (mut pose, parents) = chain(3);
        let before = pose.clone();
        let links = ik_chain(&parents, 3, 2);
        solve_ik(&mut pose, &parents, &links, Vec3::NAN, None);
        look_at(&mut pose, &parents, 3, Vec3::Z, Vec3::NAN, 1.0, 1.0);
        assert_eq!(pose, before);
    }

    #[test]
    fn a_bone_looks_at_a_point_as_far_as_it_may() {
        let (mut pose, parents) = chain(3);
        let head = place(&pose, &parents, 3);
        let forward = Vec3::Z;
        let facing = |pose: &[BoneTransform]| rotation(&world_pose(pose, &parents)[3]) * forward;
        let before = facing(&pose);
        let target = head + Vec3::new(3.0, 1.0, 0.5);
        let wanted = (target - head).normalize();

        let mut full = pose.clone();
        look_at(&mut full, &parents, 3, forward, target, 4.0, 1.0);
        assert!(facing(&full).angle_between(wanted) < 1e-3);
        // only the one bone turned, nothing moved
        assert_eq!(full[..3], pose[..3]);
        assert!(place(&full, &parents, 3).distance(head) < 1e-5);

        let mut held = pose.clone();
        look_at(&mut held, &parents, 3, forward, target, 0.3, 1.0);
        assert!((facing(&held).angle_between(before) - 0.3).abs() < 1e-3);

        let mut half = pose.clone();
        look_at(&mut half, &parents, 3, forward, target, 4.0, 0.5);
        let whole = before.angle_between(wanted);
        assert!((facing(&half).angle_between(before) - whole * 0.5).abs() < 1e-3);

        look_at(&mut pose, &parents, 3, forward, target, 4.0, 0.0);
        assert!(facing(&pose).angle_between(before) < 1e-4);
    }
}
