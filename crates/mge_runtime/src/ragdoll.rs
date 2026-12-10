//! A body that falls as its bones fall.
//!
//! A [`Ragdoll`] that is switched on makes the parts of a model with the
//! build of a human into bodies of the physics, each joined to the part it
//! hangs on. Switched off the bones go back to where they were and the
//! animation has them again. Needs the physics plugins of avian.
//!
//! The entity itself stays where it is, only its bones fall. What it collides
//! with as a whole, a character controller for example, is for the game to
//! take away.

use bevy::prelude::*;
pub use mge_format::RagdollDef;

/// Lets the bones below the entity fall.
#[derive(Component, Debug, Clone)]
#[require(Transform)]
pub struct Ragdoll {
    pub def: RagdollDef,
    /// Whether it falls. The game switches it while it runs.
    pub active: bool,
    #[cfg_attr(not(feature = "avian3d"), allow(dead_code))]
    parts: Vec<Part>,
    #[cfg_attr(not(feature = "avian3d"), allow(dead_code))]
    fallen: bool,
}

/// A bone that became a body.
#[cfg_attr(not(feature = "avian3d"), allow(dead_code))]
#[derive(Debug, Clone, Copy)]
struct Part {
    bone: Entity,
    /// Where the bone was before it fell.
    before: Transform,
}

impl Ragdoll {
    pub fn new(def: RagdollDef) -> Self {
        Self {
            def,
            active: def.active,
            parts: Vec::new(),
            fallen: false,
        }
    }

    /// The bones that are bodies now, to push them for example.
    pub fn parts(&self) -> impl Iterator<Item = Entity> + '_ {
        self.parts.iter().map(|part| part.bone)
    }
}

/// On an entity whose bones are left to the physics: its animator does not pose them.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct Limp;

/// When ragdolls fall and get up, before the joints are made.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct RagdollTick;

#[cfg(feature = "avian3d")]
mod physics {
    use avian3d::prelude::*;
    use bevy::prelude::*;
    use mge_format::{HumanBone, JointDef, JointKind};

    use super::{Limp, Part, Ragdoll, RagdollTick};
    use crate::anim::MgeAnimator;
    use crate::ik::MgeRig;
    use crate::joint::{Joint, JointTick};

    /// Metres from the hip to the ankle of the body the sizes below are for.
    const LEG: f32 = 0.85;
    /// How far the head reaches above its bone, for the same body.
    const HEAD: f32 = 0.12;

    /// A part of the body: its bone, what it hangs on, where it ends, how
    /// thick it is in metres, its share of the mass, and how far it swings
    /// and twists in degrees.
    struct Limb {
        bone: &'static [HumanBone],
        above: &'static [HumanBone],
        end: &'static [HumanBone],
        radius: f32,
        share: f32,
        swing: f32,
        twist: f32,
    }

    const fn limb(
        bone: &'static [HumanBone],
        above: &'static [HumanBone],
        end: &'static [HumanBone],
        sizes: [f32; 4],
    ) -> Limb {
        let [radius, share, swing, twist] = sizes;
        Limb {
            bone,
            above,
            end,
            radius,
            share,
            swing,
            twist,
        }
    }

    use HumanBone::*;
    const TORSO: &[HumanBone] = &[Chest, Spine, UpperChest];
    /// From the hips outwards, so what a part hangs on comes before it.
    const LIMBS: [Limb; 11] = [
        limb(&[Hips], &[], TORSO, [0.13, 0.15, 0.0, 0.0]),
        limb(TORSO, &[Hips], &[Neck, Head], [0.14, 0.30, 25.0, 20.0]),
        limb(&[Head], TORSO, &[], [0.10, 0.08, 40.0, 40.0]),
        limb(
            &[LeftUpperArm],
            TORSO,
            &[LeftLowerArm],
            [0.05, 0.03, 80.0, 40.0],
        ),
        limb(
            &[LeftLowerArm],
            &[LeftUpperArm],
            &[LeftHand],
            [0.04, 0.025, 70.0, 20.0],
        ),
        limb(
            &[RightUpperArm],
            TORSO,
            &[RightLowerArm],
            [0.05, 0.03, 80.0, 40.0],
        ),
        limb(
            &[RightLowerArm],
            &[RightUpperArm],
            &[RightHand],
            [0.04, 0.025, 70.0, 20.0],
        ),
        limb(
            &[LeftUpperLeg],
            &[Hips],
            &[LeftLowerLeg],
            [0.07, 0.10, 60.0, 20.0],
        ),
        limb(
            &[LeftLowerLeg],
            &[LeftUpperLeg],
            &[LeftFoot],
            [0.055, 0.065, 70.0, 10.0],
        ),
        limb(
            &[RightUpperLeg],
            &[Hips],
            &[RightLowerLeg],
            [0.07, 0.10, 60.0, 20.0],
        ),
        limb(
            &[RightLowerLeg],
            &[RightUpperLeg],
            &[RightFoot],
            [0.055, 0.065, 70.0, 10.0],
        ),
    ];

    /// What a part gets when it falls, and loses when it gets up.
    type Fallen = (
        RigidBody,
        Collider,
        Mass,
        LinearDamping,
        AngularDamping,
        CollisionLayers,
        LinearVelocity,
        AngularVelocity,
        Joint,
    );

    #[allow(clippy::type_complexity)]
    fn fall(
        mut ragdolls: Query<(
            Entity,
            &mut Ragdoll,
            Option<&MgeRig>,
            Option<&LinearVelocity>,
            Option<&mut MgeAnimator>,
        )>,
        children: Query<&Children>,
        names: Query<&Name>,
        mut transforms: Query<&mut Transform>,
        // the bones were placed when the frame before ended
        places: Query<&GlobalTransform>,
        mut commands: Commands,
    ) {
        for (entity, mut ragdoll, rig, speed, animator) in &mut ragdolls {
            if ragdoll.active == ragdoll.fallen {
                continue;
            }
            if !ragdoll.active {
                for part in std::mem::take(&mut ragdoll.parts) {
                    commands.entity(part.bone).try_remove::<Fallen>();
                    if let Ok(mut transform) = transforms.get_mut(part.bone) {
                        *transform = part.before;
                    }
                }
                ragdoll.fallen = false;
                commands.entity(entity).try_remove::<Limp>();
                // it poses its bones again, also those no clip moves now
                if let Some(mut animator) = animator {
                    animator.set_changed();
                }
                continue;
            }

            // bones come top down
            let bones: Vec<(Entity, &str)> = (children.iter_descendants(entity))
                .filter_map(|bone| Some((bone, names.get(bone).ok()?.as_str())))
                .collect();
            if bones.is_empty() {
                // the model is not there yet
                continue;
            }
            let guessed;
            let humanoid = match rig {
                Some(rig) if !rig.0.humanoid.is_empty() => &rig.0.humanoid,
                _ => {
                    let names: Vec<&str> = bones.iter().map(|(_, name)| *name).collect();
                    guessed = mge_anim::guess_humanoid(&names);
                    &guessed
                }
            };
            let find = |wanted: &[HumanBone]| {
                wanted.iter().find_map(|wanted| {
                    let (_, name) = humanoid.iter().find(|(part, _)| part == wanted)?;
                    let (bone, _) = bones.iter().find(|(_, bone)| bone == name)?;
                    let place = *places.get(*bone).ok()?;
                    Some((*bone, place))
                })
            };
            ragdoll.fallen = true;
            commands.entity(entity).insert(Limp);
            if find(&[Hips]).is_none() {
                warn!("a ragdoll finds no hips among the bones of its model, it does not fall");
                continue;
            }
            // how much bigger than the body the sizes are for this one is
            let leg = |upper, lower, foot| {
                let (upper, lower, foot) = (find(&[upper])?.1, find(&[lower])?.1, find(&[foot])?.1);
                let thigh = upper.translation().distance(lower.translation());
                Some(thigh + lower.translation().distance(foot.translation()))
            };
            let build = leg(LeftUpperLeg, LeftLowerLeg, LeftFoot)
                .or_else(|| leg(RightUpperLeg, RightLowerLeg, RightFoot))
                .map_or(1.0, |leg| leg / LEG);
            let def = ragdoll.def;
            let thick = build * def.thickness.max(0.05);
            let shares: f32 = (LIMBS.iter())
                .filter(|limb| find(limb.bone).is_some())
                .map(|limb| limb.share)
                .sum();
            let layers = CollisionLayers::from_bits(def.layers.memberships, def.layers.filters);
            let speed = speed.map_or(Vec3::ZERO, |speed| speed.0);

            for limb in &LIMBS {
                let Some((bone, place)) = find(limb.bone) else {
                    continue;
                };
                // what it would hang on may be missing, then it hangs on the hips
                let above = match limb.above {
                    [] => None,
                    above => match find(above).or_else(|| find(&[Hips])) {
                        Some((above, _)) if above != bone => Some(above),
                        _ => continue,
                    },
                };
                let (scale, _, start) = place.to_scale_rotation_translation();
                let scale = scale.abs().max_element().max(f32::EPSILON);
                let end = match find(limb.end) {
                    Some((_, end)) => end.translation(),
                    // the head, it goes on the way the neck came
                    None if limb.end.is_empty() => {
                        let way = find(&[Neck])
                            .and_then(|(_, neck)| (start - neck.translation()).try_normalize())
                            .unwrap_or(place.up().as_vec3());
                        start + way * HEAD * build
                    }
                    None => continue,
                };
                let to_bone = place.affine().inverse();
                let reach = to_bone.transform_point3(end);
                let Some(way) = reach.try_normalize() else {
                    continue;
                };
                let radius = limb.radius * thick / scale;
                // the round ends of the capsule stay within the part
                let inset = radius.min(reach.length() * 0.45);
                let shape = Collider::capsule_endpoints(radius, way * inset, reach - way * inset);
                let joint = Joint::new(JointDef {
                    kind: JointKind::Ball,
                    axis: way,
                    swing: Some(limb.swing),
                    twist: Some(limb.twist),
                    collide: false,
                    ..default()
                });
                let Ok(before) = transforms.get(bone).copied() else {
                    continue;
                };
                ragdoll.parts.push(Part { bone, before });
                let mut part = commands.entity(bone);
                part.insert((
                    RigidBody::Dynamic,
                    shape,
                    Mass(def.mass.max(0.1) * limb.share / shares),
                    LinearDamping(def.damping.max(0.0)),
                    AngularDamping(def.damping.max(0.0)),
                    layers,
                    LinearVelocity(speed),
                ));
                if let Some(above) = above {
                    part.insert(joint.with_other(above));
                }
            }
        }
    }

    pub(super) fn plugin(app: &mut App) {
        app.add_systems(FixedUpdate, fall.in_set(RagdollTick).before(JointTick));
    }
}

pub(crate) fn plugin(app: &mut App) {
    #[cfg(feature = "avian3d")]
    physics::plugin(app);
    let _ = app;
}
