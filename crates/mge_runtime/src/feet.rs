//! Keeps the feet of an animator on the ground under them.

use avian3d::prelude::*;
use bevy::math::Affine3A;
use bevy::prelude::*;
use mge_anim::bone_world;

use crate::anim::{MgeAnimSystems, MgeAnimator, MgeSkeleton};
use crate::ik::{IkTarget, MgePose, MgeRig, world_of};

/// How far a foot goes up or down to find the ground, in world units.
pub const DEFAULT_MAX_STEP: f32 = 0.4;
/// Seconds a foot takes to follow the ground.
pub const DEFAULT_FOOT_SMOOTH: f32 = 0.06;

/// Puts both feet of an [`MgeAnimator`] on the colliders under them and lowers the hips
/// so the lower foot still reaches. Needs an ik chain per leg, from the rig or from
/// [`MgeAnimator::with_ik_chain`].
///
/// ```no_run
/// # use bevy::prelude::*;
/// # use mge_runtime::prelude::*;
/// # fn setup(mut commands: Commands, hero: Entity) {
/// commands.entity(hero).insert(FootIk::new("left leg", "right leg", "Hips"));
/// # }
/// ```
#[derive(Component, Debug, Clone)]
pub struct FootIk {
    /// Names of the ik chains that end in the feet.
    pub chains: [String; 2],
    /// Bone that carries both legs.
    pub hips: String,
    /// Ground further above or below the animator than this is out of reach.
    pub max_step: f32,
    /// What counts as ground. The animator itself never does.
    pub filter: SpatialQueryFilter,
    /// Height of the ground the clips walk on, from the origin of the animator. Below zero
    /// for a character whose origin is not at its soles.
    pub ground: f32,
    /// Seconds a foot takes to follow a step in the ground, zero for at once.
    pub smooth: f32,
    /// How far each foot is moved right now.
    moved: [Option<f32>; 2],
}

impl FootIk {
    pub fn new(left: impl Into<String>, right: impl Into<String>, hips: impl Into<String>) -> Self {
        Self {
            chains: [left.into(), right.into()],
            hips: hips.into(),
            max_step: DEFAULT_MAX_STEP,
            filter: SpatialQueryFilter::default(),
            ground: 0.0,
            smooth: DEFAULT_FOOT_SMOOTH,
            moved: [None; 2],
        }
    }

    pub fn with_max_step(mut self, max_step: f32) -> Self {
        self.max_step = max_step;
        self
    }

    pub fn with_ground(mut self, ground: f32) -> Self {
        self.ground = ground;
        self
    }

    pub fn with_smooth(mut self, seconds: f32) -> Self {
        self.smooth = seconds;
        self
    }

    pub fn with_filter(mut self, filter: SpatialQueryFilter) -> Self {
        self.filter = filter;
        self
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.add_observer(lift).add_systems(
        PostUpdate,
        plant
            .in_set(MgeAnimSystems::Ik)
            .before(crate::ik::follow_goals),
    );
}

fn plant(
    // without the physics plugins there is no ground to find
    If(spatial): If<SpatialQuery>,
    time: Res<Time>,
    mut animators: Query<(
        Entity,
        &mut FootIk,
        &mut MgeAnimator,
        &MgeSkeleton,
        &MgePose,
        Option<&MgeRig>,
    )>,
    parents: Query<&ChildOf>,
    transforms: Query<&Transform>,
) {
    for (entity, mut feet, mut animator, skeleton, pose, rig) in &mut animators {
        let feet = feet.bypass_change_detection();
        // targets that follow the ground are no change anyone has to hear of
        let animator = animator.bypass_change_detection();
        let bones = &skeleton.parents;
        let pose = match pose.local.len() == bones.len() {
            true => &pose.local,
            false => &skeleton.rest,
        };
        let ground = world_of(entity, &parents, &transforms).translation.y + feet.ground;
        let follow = match feet.smooth > 0.0 {
            true => 1.0 - (-time.delta_secs() / feet.smooth).exp(),
            false => 1.0,
        };
        let reach = feet.max_step.max(0.0);

        // per foot where it is and how far the ground under it is from that of the animator
        let mut found: [Option<(Affine3A, f32, Vec3)>; 2] = [None, None];
        for (chain, found) in feet.chains.iter().zip(&mut found) {
            let tip = animator.chain_tip(chain, rig);
            let Some(bone) = tip.and_then(|tip| skeleton.names.iter().position(|bone| bone == tip))
            else {
                continue;
            };
            let mut root = bone;
            while let Some(above) = bones[root] {
                root = above;
            }
            let space = match parents.get(skeleton.entities[root]) {
                Ok(above) => world_of(above.parent(), &parents, &transforms),
                Err(_) => Affine3A::IDENTITY,
            };
            let foot = space * bone_world(pose, bones, bone);
            let from = Vec3::new(foot.translation.x, ground + reach, foot.translation.z);
            let hit = spatial.cast_ray_predicate(
                from,
                Dir3::NEG_Y,
                reach * 2.0,
                true,
                &feet.filter,
                &|hit| hit != entity,
            );
            if let Some(hit) = hit {
                *found = Some((foot, reach - hit.distance, hit.normal));
            }
        }
        // a foot that finds ground again starts where the clip has it
        for (moved, found) in feet.moved.iter_mut().zip(&mut found) {
            *moved = found.as_mut().map(|(_, offset, _)| {
                let from = moved.unwrap_or(0.0);
                *offset = from + (*offset - from) * follow;
                *offset
            });
        }

        let lowest = found
            .iter()
            .flatten()
            .map(|(_, offset, _)| *offset)
            .reduce(f32::min);
        animator.shift_bone(&feet.hips, Vec3::Y * lowest.unwrap_or(0.0));
        for (chain, found) in feet.chains.iter().zip(found) {
            let Some((foot, offset, normal)) = found else {
                animator.clear_ik(chain);
                continue;
            };
            let (_, rotation, place) = foot.to_scale_rotation_translation();
            let weight = animator.ik(chain).map_or(1.0, |target| target.weight);
            animator.set_ik_with(
                chain,
                IkTarget {
                    position: place + Vec3::Y * offset,
                    rotation: Some(Quat::from_rotation_arc(Vec3::Y, normal) * rotation),
                    pole: None,
                    weight,
                },
            );
        }
    }
}

/// Gives the legs back to the clips once the feet are no longer planted.
fn lift(gone: On<Remove<FootIk>>, mut animators: Query<(&FootIk, &mut MgeAnimator)>) {
    if let Ok((feet, mut animator)) = animators.get_mut(gone.entity) {
        for chain in &feet.chains {
            animator.clear_ik(chain);
        }
        animator.shift_bone(&feet.hips, Vec3::ZERO);
    }
}
