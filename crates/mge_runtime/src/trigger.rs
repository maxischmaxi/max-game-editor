//! Zones that tell the game what walks into them.
//!
//! An entity with a [`Trigger`] reports through its sensor colliders: the
//! first collider of something that touches the zone triggers [`Entered`], the
//! last one that leaves triggers [`Left`]. Both arrive at the trigger entity.
//!
//! ```ignore
//! fn enter_shop(event: On<Entered>, triggers: Query<&Trigger>) {
//!     if triggers.get(event.entity).is_ok_and(|trigger| trigger.name == "shop") {
//!         info!("{} is in the shop", event.other);
//!     }
//! }
//! ```
//!
//! This needs the `avian3d` or `avian2d` feature. What enters has to be a
//! rigid body of any kind with a collider that is no sensor itself. A
//! kinematic body that is moved through its `Transform` is seen as well.
//!
//! `other` is the entity of the map the body belongs to, or the body itself
//! for entities the game spawned.

use bevy::ecs::entity::EntityHashSet;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use mge_format::TriggerDef;

use crate::components::MgeColliders;

/// Reports what enters and leaves the sensor colliders of the entity.
#[derive(Component, Debug, Clone, PartialEq, Default)]
#[require(Occupants, Contacts)]
pub struct Trigger {
    /// Free name the game tells zones apart by.
    pub name: String,
    /// Only entities with one of these tags count. Empty lets everything in.
    pub tags: Vec<String>,
    /// Stops reporting after the first entity entered.
    pub once: bool,
    /// Set once a trigger with `once` has reported. Clear it to arm it again.
    pub spent: bool,
}

impl From<&TriggerDef> for Trigger {
    fn from(def: &TriggerDef) -> Self {
        Self {
            name: def.name.clone(),
            tags: def.tags.clone(),
            once: def.once,
            spent: false,
        }
    }
}

/// What is inside a [`Trigger`] right now.
#[derive(Component, Debug, Default)]
pub struct Occupants(pub EntityHashSet);

/// Something entered a [`Trigger`].
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct Entered {
    /// The trigger.
    pub entity: Entity,
    pub other: Entity,
}

/// Something left a [`Trigger`], or was despawned inside of it.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct Left {
    /// The trigger.
    pub entity: Entity,
    pub other: Entity,
}

/// Touching collider pairs per entity inside. A body of two colliders is
/// inside until both left.
#[derive(Component, Debug, Default)]
pub struct Contacts(#[allow(dead_code)] HashMap<Entity, u32>);

/// Runs the triggers. Part of [`crate::MgePlugin`].
pub struct TriggerPlugin;

impl Plugin for TriggerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, check);
        #[cfg(feature = "avian3d")]
        three::plugin(app);
        #[cfg(feature = "avian2d")]
        two::plugin(app);
    }
}

/// Tells about triggers that can never report.
fn check(triggers: Query<(&Trigger, Option<&MgeColliders>), Added<Trigger>>) {
    for (trigger, colliders) in &triggers {
        // triggers the game builds itself bring their colliders along
        let Some(colliders) = colliders else {
            continue;
        };
        if !colliders.0.iter().any(|collider| collider.sensor) {
            warn!("trigger {} has no sensor collider", trigger.name);
        }
        if cfg!(not(any(feature = "avian3d", feature = "avian2d"))) {
            warn_once!("the map has triggers, they need the `avian3d` or `avian2d` feature");
        }
    }
}

#[cfg(any(feature = "avian3d", feature = "avian2d"))]
macro_rules! bridge {
    ($name:ident, $avian:ident) => {
        mod $name {
            use bevy::prelude::*;
            use $avian::prelude::*;

            use super::{Contacts, Entered, Left, Occupants, Trigger};
            use crate::components::{MgeEntity, Tags};

            pub(super) fn plugin(app: &mut App) {
                app.add_systems(Update, (listen, sweep))
                    .add_observer(started)
                    .add_observer(ended);
            }

            /// The trigger a sensor collider belongs to: its own entity or
            /// the one above.
            fn zone(
                collider: Entity,
                parents: &Query<&ChildOf>,
                triggers: &Query<(&mut Trigger, &mut Occupants, &mut Contacts)>,
            ) -> Option<Entity> {
                if triggers.contains(collider) {
                    return Some(collider);
                }
                let parent = parents.get(collider).ok()?.parent();
                triggers.contains(parent).then_some(parent)
            }

            /// Sensors only report with this marker, it sits on the collider.
            fn listen(
                sensors: Query<
                    (Entity, Option<&ChildOf>),
                    (With<Sensor>, Without<CollisionEventsEnabled>),
                >,
                triggers: Query<(), With<Trigger>>,
                mut commands: Commands,
            ) {
                for (entity, parent) in &sensors {
                    let above = parent.is_some_and(|parent| triggers.contains(parent.parent()));
                    if triggers.contains(entity) || above {
                        // avian reads the marker when the collider is switched
                        // on, so it is switched off and on again
                        commands
                            .entity(entity)
                            .insert((CollisionEventsEnabled, ColliderDisabled))
                            .remove::<ColliderDisabled>();
                    }
                }
            }

            /// Who a collider stands for: the entity of the map it belongs
            /// to, else its body.
            fn owner(
                collider: Entity,
                body: Option<Entity>,
                parents: &Query<&ChildOf>,
                placed: &Query<(), With<MgeEntity>>,
            ) -> Entity {
                let start = body.unwrap_or(collider);
                std::iter::once(start)
                    .chain(parents.iter_ancestors(start))
                    .find(|entity| placed.contains(*entity))
                    .unwrap_or(start)
            }

            fn started(
                event: On<CollisionStart>,
                sensors: Query<(), With<Sensor>>,
                parents: Query<&ChildOf>,
                placed: Query<(), With<MgeEntity>>,
                tags: Query<&Tags>,
                mut triggers: Query<(&mut Trigger, &mut Occupants, &mut Contacts)>,
                mut commands: Commands,
            ) {
                // only a sensor of the zone counts, and nothing that is one itself
                if !sensors.contains(event.collider1) || sensors.contains(event.collider2) {
                    return;
                }
                let Some(entity) = zone(event.collider1, &parents, &triggers) else {
                    return;
                };
                let other = owner(event.collider2, event.body2, &parents, &placed);
                let Ok((mut trigger, mut occupants, mut contacts)) = triggers.get_mut(entity)
                else {
                    return;
                };
                if other == entity {
                    return;
                }
                let wanted = trigger.tags.is_empty()
                    || tags
                        .get(other)
                        .is_ok_and(|tags| trigger.tags.iter().any(|tag| tags.has(tag)));
                if !wanted {
                    return;
                }
                let count = contacts.0.entry(other).or_insert(0);
                *count += 1;
                if *count > 1 {
                    return;
                }
                occupants.0.insert(other);
                if trigger.spent {
                    return;
                }
                if trigger.once {
                    trigger.spent = true;
                }
                commands.trigger(Entered { entity, other });
            }

            fn ended(
                event: On<CollisionEnd>,
                parents: Query<&ChildOf>,
                placed: Query<(), With<MgeEntity>>,
                mut triggers: Query<(&mut Trigger, &mut Occupants, &mut Contacts)>,
                mut commands: Commands,
            ) {
                let Some(entity) = zone(event.collider1, &parents, &triggers) else {
                    return;
                };
                let other = owner(event.collider2, event.body2, &parents, &placed);
                let Ok((trigger, mut occupants, mut contacts)) = triggers.get_mut(entity) else {
                    return;
                };
                // what was never let in does not leave either
                let Some(count) = contacts.0.get_mut(&other) else {
                    return;
                };
                *count -= 1;
                if *count > 0 {
                    return;
                }
                contacts.0.remove(&other);
                occupants.0.remove(&other);
                if !trigger.once {
                    commands.trigger(Left { entity, other });
                }
            }

            /// What was despawned inside a zone has left it.
            fn sweep(
                mut triggers: Query<(Entity, &Trigger, &mut Occupants, &mut Contacts)>,
                alive: Query<()>,
                mut commands: Commands,
            ) {
                for (entity, trigger, mut occupants, mut contacts) in &mut triggers {
                    if contacts.0.keys().all(|other| alive.contains(*other)) {
                        continue;
                    }
                    let gone: Vec<Entity> = contacts
                        .0
                        .keys()
                        .copied()
                        .filter(|other| !alive.contains(*other))
                        .collect();
                    for other in gone {
                        contacts.0.remove(&other);
                        occupants.0.remove(&other);
                        if !trigger.once {
                            commands.trigger(Left { entity, other });
                        }
                    }
                }
            }
        }
    };
}

#[cfg(feature = "avian3d")]
bridge!(three, avian3d);
#[cfg(feature = "avian2d")]
bridge!(two, avian2d);
