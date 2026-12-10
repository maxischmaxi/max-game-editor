//! What holds two bodies together.
//!
//! A [`Joint`] joins the body of its entity to the body of another one, or
//! to the place it stands at. The physics hold them together from the pose
//! they have when they are joined. A joint that is pulled too hard breaks.

use bevy::prelude::*;
use mge_format::EntityId;
pub use mge_format::{JointDef, JointKind, JointMotorDef};

/// Joins the body of the entity to another body.
#[derive(Component, Debug, Clone)]
#[require(Transform)]
pub struct Joint {
    pub def: JointDef,
    /// The entity with the other body. Found from `def.other`, or set by the game.
    pub other: Option<Entity>,
    /// The `def.other` that `other` was found for.
    linked: Option<EntityId>,
    /// What the physics were given for it.
    made: Option<Made>,
    broken: bool,
}

#[cfg_attr(not(feature = "avian3d"), allow(dead_code))]
#[derive(Debug, Clone, Copy)]
struct Made {
    joint: Entity,
    /// A body that stands still, for a joint to the world.
    post: Option<Entity>,
    other: Option<Entity>,
}

impl Joint {
    pub fn new(def: JointDef) -> Self {
        Self {
            def,
            other: None,
            linked: None,
            made: None,
            broken: false,
        }
    }

    /// Joins to `other`, whatever the definition names.
    pub fn with_other(mut self, other: Entity) -> Self {
        self.other = Some(other);
        self.linked = self.def.other;
        self
    }

    /// Whether the two bodies are held together now.
    pub fn holds(&self) -> bool {
        self.made.is_some()
    }

    /// Whether it was pulled apart.
    pub fn broken(&self) -> bool {
        self.broken
    }

    /// Lets it go, as if it had been pulled apart.
    pub fn snap(&mut self) {
        self.broken = true;
    }

    /// Joins the bodies again, in the pose they have now.
    pub fn mend(&mut self) {
        self.broken = false;
    }
}

/// The joint of `entity` was pulled apart.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct JointBroke {
    pub entity: Entity,
}

/// When the joints are made and broken.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct JointTick;

#[cfg(feature = "avian3d")]
mod physics {
    use avian3d::prelude::*;
    use bevy::ecs::lifecycle::Discard;
    use bevy::prelude::*;

    use super::{Joint, JointBroke, JointDef, JointKind, JointTick, Made};
    use crate::game::MgeIndex;

    /// Metres a newton pulls a joint of softness 1 apart.
    const SOFT: f32 = 0.001;
    /// How much of what a motor lacks to its speed it makes up in one step of
    /// the solver, as far as its strength lets it. More than 1 swings past it.
    const MOTOR_DAMPING: f32 = 1.0;

    /// The joint of the physics a [`Joint`] was made into, by its entity.
    #[derive(Component, Debug, Clone, Copy)]
    pub(crate) struct JointOf(pub Entity);

    /// The two ends of a joint, each in the space of its body.
    struct Ends {
        body1: Entity,
        body2: Entity,
        anchor1: Vec3,
        anchor2: Vec3,
        /// The turn of the second body, seen from the first.
        basis1: Quat,
        /// Metres between the anchors.
        apart: f32,
    }

    fn spawn(commands: &mut Commands, owner: Entity, def: &JointDef, ends: Ends) -> Entity {
        let Ends {
            body1,
            body2,
            anchor1,
            anchor2,
            basis1,
            apart,
        } = ends;
        let axis = def.axis.try_normalize().unwrap_or(Vec3::Y);
        let soft = def.softness.max(0.0) * SOFT;
        let span = def.span();
        let mut joint = match def.kind {
            JointKind::Fixed => commands.spawn(
                FixedJoint::new(body1, body2)
                    .with_local_anchor1(anchor1)
                    .with_local_anchor2(anchor2)
                    .with_local_basis1(basis1)
                    .with_point_compliance(soft)
                    .with_angle_compliance(soft),
            ),
            JointKind::Hinge => {
                let mut hinge = RevoluteJoint::new(body1, body2)
                    .with_local_anchor1(anchor1)
                    .with_local_anchor2(anchor2)
                    .with_local_basis1(basis1)
                    .with_hinge_axis(axis)
                    .with_point_compliance(soft);
                if let Some((least, most)) = span {
                    hinge = hinge.with_angle_limits(least.to_radians(), most.to_radians());
                }
                if let Some(motor) = def.motor {
                    hinge = hinge.with_motor(
                        AngularMotor::new(MotorModel::AccelerationBased {
                            stiffness: 0.0,
                            damping: MOTOR_DAMPING,
                        })
                        .with_target_velocity(motor.speed.to_radians())
                        .with_max_torque(motor.strength.max(0.0)),
                    );
                }
                commands.spawn(hinge)
            }
            JointKind::Ball => {
                let mut ball = SphericalJoint::new(body1, body2)
                    .with_local_anchor1(anchor1)
                    .with_local_anchor2(anchor2)
                    .with_local_basis1(basis1)
                    .with_twist_axis(axis)
                    .with_point_compliance(soft);
                if let Some(swing) = def.swing {
                    let swing = swing.abs().to_radians();
                    ball = ball.with_swing_limits(-swing, swing);
                }
                if let Some(twist) = def.twist {
                    let twist = twist.abs().to_radians();
                    ball = ball.with_twist_limits(-twist, twist);
                }
                commands.spawn(ball)
            }
            JointKind::Slider => {
                let mut slider = PrismaticJoint::new(body1, body2)
                    .with_local_anchor1(anchor1)
                    .with_local_anchor2(anchor2)
                    .with_local_basis1(basis1)
                    .with_slider_axis(axis)
                    .with_align_compliance(soft);
                if let Some((least, most)) = span {
                    slider = slider.with_limits(least, most);
                }
                if let Some(motor) = def.motor {
                    slider = slider.with_motor(
                        LinearMotor::new(MotorModel::AccelerationBased {
                            stiffness: 0.0,
                            damping: MOTOR_DAMPING,
                        })
                        .with_target_velocity(motor.speed)
                        .with_max_force(motor.strength.max(0.0)),
                    );
                }
                commands.spawn(slider)
            }
            JointKind::Distance => {
                let (least, most) = span.unwrap_or((apart, apart));
                commands.spawn(
                    DistanceJoint::new(body1, body2)
                        .with_local_anchor1(anchor1)
                        .with_local_anchor2(anchor2)
                        .with_limits(least.max(0.0), most.max(0.0))
                        .with_compliance(soft),
                )
            }
        };
        joint.insert(JointOf(owner));
        if !def.collide {
            joint.insert(JointCollisionDisabled);
        }
        if def.breaks_at > 0.0 {
            joint.insert(JointForces::new());
        }
        joint.id()
    }

    fn unmake(commands: &mut Commands, made: Made) {
        commands.entity(made.joint).try_despawn();
        if let Some(post) = made.post {
            commands.entity(post).try_despawn();
        }
    }

    /// Finds the other body and gives the joint to the physics.
    fn join(
        mut joints: Query<(Entity, &mut Joint)>,
        bodies: Query<(), With<RigidBody>>,
        parents: Query<&ChildOf>,
        indexes: Query<&MgeIndex>,
        places: TransformHelper,
        mut commands: Commands,
    ) {
        for (entity, mut joint) in &mut joints {
            if joint.linked != joint.def.other {
                let wanted = joint.def.other;
                let found = wanted.and_then(|wanted| {
                    (parents.iter_ancestors(entity))
                        .find_map(|parent| indexes.get(parent).ok()?.get(wanted))
                });
                // not there yet while the map still spawns
                if wanted.is_none() || found.is_some() {
                    joint.linked = wanted;
                    joint.other = found;
                }
            }
            if let Some(made) = joint.made {
                let gone = made.other.is_some_and(|other| !bodies.contains(other));
                if joint.broken || gone || made.other != joint.other {
                    unmake(&mut commands, made);
                    joint.made = None;
                }
                continue;
            }
            let waits = joint.linked != joint.def.other
                || joint.other == Some(entity)
                || !bodies.contains(entity)
                || joint.other.is_some_and(|other| !bodies.contains(other));
            if joint.broken || waits {
                continue;
            }
            let Ok(here) = places.compute_global_transform(entity) else {
                continue;
            };
            let (_, turn2, place2) = here.to_scale_rotation_translation();
            let anchor = here.transform_point(joint.def.anchor);
            let there = match joint.other {
                Some(other) => match places.compute_global_transform(other) {
                    Ok(there) => Some(there),
                    Err(_) => continue,
                },
                None => None,
            };
            let rope = joint.def.kind == JointKind::Distance;
            let (body1, post, turn1, place1, held) = match (joint.other, there) {
                (Some(other), Some(there)) => {
                    let (_, turn, place) = there.to_scale_rotation_translation();
                    // a rope goes to the middle of the other body
                    (other, None, turn, place, if rope { place } else { anchor })
                }
                _ => {
                    let post = (commands)
                        .spawn((
                            RigidBody::Static,
                            Transform::from_translation(anchor).with_rotation(turn2),
                        ))
                        .id();
                    (post, Some(post), turn2, anchor, anchor)
                }
            };
            let ends = Ends {
                body1,
                body2: entity,
                anchor1: turn1.inverse() * (held - place1),
                anchor2: turn2.inverse() * (anchor - place2),
                basis1: turn1.inverse() * turn2,
                apart: held.distance(anchor),
            };
            let made = spawn(&mut commands, entity, &joint.def, ends);
            joint.made = Some(Made {
                joint: made,
                post,
                other: joint.other,
            });
        }
    }

    /// A joint that is pulled harder than it holds lets go.
    fn strain(
        made: Query<(&JointForces, &JointOf)>,
        mut joints: Query<&mut Joint>,
        mut commands: Commands,
    ) {
        for (forces, JointOf(owner)) in &made {
            let Ok(mut joint) = joints.get_mut(*owner) else {
                continue;
            };
            let holds = joint.def.breaks_at;
            if joint.broken || holds <= 0.0 || forces.force().length() <= holds {
                continue;
            }
            joint.broken = true;
            commands.trigger(JointBroke { entity: *owner });
        }
    }

    /// What the physics were given goes with the joint, also when it is replaced.
    fn forget(replaced: On<Discard<Joint>>, joints: Query<&Joint>, mut commands: Commands) {
        if let Some(made) = joints
            .get(replaced.entity)
            .ok()
            .and_then(|joint| joint.made)
        {
            unmake(&mut commands, made);
        }
    }

    pub(super) fn plugin(app: &mut App) {
        app.add_observer(forget)
            .add_systems(FixedUpdate, (strain, join).chain().in_set(JointTick));
    }
}

pub(crate) fn plugin(app: &mut App) {
    #[cfg(feature = "avian3d")]
    physics::plugin(app);
    let _ = app;
}
