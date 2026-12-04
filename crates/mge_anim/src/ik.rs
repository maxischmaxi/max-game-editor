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
    let mut world: Vec<Affine3A> = Vec::with_capacity(pose.len());
    for (index, bone) in pose.iter().enumerate() {
        let local = affine(*bone);
        let placed = match parents.get(index).copied().flatten() {
            Some(parent) if parent < index => world[parent] * local,
            _ => local,
        };
        world.push(placed);
    }
    world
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
fn two_bones(joints: &[Vec3], target: Vec3, bend: Vec3) -> Vec<Vec3> {
    let top = joints[0];
    let upper = joints[0].distance(joints[1]);
    let lower = joints[1].distance(joints[2]);
    let reach = upper + lower;
    let wanted = target - top;
    let along = wanted.try_normalize().unwrap_or(Vec3::Y);
    let least = (upper - lower).abs();
    let distance = wanted.length().clamp(least + reach * 1e-4, reach * 0.9999);
    let side = (bend - along * bend.dot(along))
        .try_normalize()
        .unwrap_or_else(|| beside(along));
    let near = ((upper * upper + distance * distance - lower * lower) / (2.0 * upper * distance))
        .clamp(-1.0, 1.0);
    let middle = top + (along * near + side * (1.0 - near * near).sqrt()) * upper;
    vec![top, middle, top + along * distance]
}

/// Joints of any number of bones that reach `target`, by pulling the chain back and forth.
fn many_bones(joints: &[Vec3], target: Vec3) -> Vec<Vec3> {
    let lengths: Vec<f32> = joints
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .collect();
    let top = joints[0];
    let mut solved = joints.to_vec();
    let last = solved.len() - 1;
    if top.distance(target) >= lengths.iter().sum::<f32>() {
        // out of reach, it points straight at the target
        let along = (target - top).try_normalize().unwrap_or(Vec3::Y);
        for index in 1..=last {
            solved[index] = solved[index - 1] + along * lengths[index - 1];
        }
        return solved;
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
    solved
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
    if chain.len() < 2 || chain.iter().any(|bone| *bone >= pose.len()) {
        return;
    }
    let world = world_pose(pose, parents);
    let joints: Vec<Vec3> = chain
        .iter()
        .map(|bone| Vec3::from(world[*bone].translation))
        .collect();
    let solved = match chain.len() {
        3 => {
            let bend = match pole {
                Some(pole) => pole - joints[0],
                None => joints[1] - joints[0],
            };
            two_bones(&joints, target, bend)
        }
        _ => many_bones(&joints, target),
    };

    let tip = chain[chain.len() - 1];
    let tip_facing = rotation(&world[tip]);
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
