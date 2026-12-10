//! Which components the server hands to the clients, and how.

use bevy::ecs::component::Mutable;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::client::NetClient;
use crate::ids::{NetEntities, NetId};
use crate::protocol::{State, Value, decode, encode};
use crate::server::NetServer;
use crate::smooth::{self, Blend, Smooth};
use crate::{NetSet, due};

/// One replicated component, as both sides know it.
pub(crate) struct Kind {
    pub name: &'static str,
    pub apply: fn(&mut World, Entity, &[u8]),
    pub remove: fn(&mut World, Entity),
}

/// The replicated components in the order they were registered in. The order
/// is the number a component has on the wire, so both sides register alike.
#[derive(Resource, Default)]
pub(crate) struct Kinds(pub Vec<Kind>);

/// What the server last saw of every value, and in which tick it changed.
#[derive(Resource, Default)]
pub(crate) struct Sent {
    pub tick: u32,
    pub values: HashMap<(NetId, u16), (u32, Vec<u8>)>,
    /// Components that were taken off an entity that is still there.
    pub removed: Vec<(NetId, u16)>,
    /// What the values of placed entities were when their map was spawned:
    /// a client that spawns the same map has them already.
    pub placed: HashMap<(NetId, u16), Vec<u8>>,
}

/// What a client holds of the state of the server.
#[derive(Resource, Default)]
pub(crate) struct Held {
    /// The tick the value it has is of.
    pub ticks: HashMap<(NetId, u16), u32>,
    /// Values of entities that are not there yet, like those of a map that still loads.
    pub waiting: HashMap<NetId, Vec<(u16, Vec<u8>)>>,
    /// Placed entities the server took away before they were there.
    pub gone: HashSet<NetId>,
    /// The newest tick a part came of, and which of its parts are there.
    pub newest: u32,
    pub parts: Vec<bool>,
    /// The newest tick that came whole.
    pub whole: u32,
}

/// The tick of the server the values that are taken right now are of.
#[derive(Resource, Default)]
pub(crate) struct Arriving(pub u32);

/// Registers what is replicated.
pub trait ReplicateExt {
    /// Sends this component of every entity with a [`NetId`] from the server
    /// to the clients, whenever it changed. Register the same components in
    /// the same order on both sides.
    fn replicate<C>(&mut self) -> &mut Self
    where
        C: Component<Mutability = Mutable> + Serialize + DeserializeOwned + PartialEq;

    /// Like [`replicate`](Self::replicate), but a client moves evenly from
    /// one value to the next instead of jumping there. For that it shows
    /// the values a little late, see [`NetView`](crate::NetView). Use it
    /// for the `Transform` of what moves.
    fn replicate_smooth<C>(&mut self) -> &mut Self
    where
        C: Component<Mutability = Mutable>
            + Serialize
            + DeserializeOwned
            + PartialEq
            + Clone
            + Blend;
}

impl ReplicateExt for App {
    fn replicate<C>(&mut self) -> &mut Self
    where
        C: Component<Mutability = Mutable> + Serialize + DeserializeOwned + PartialEq,
    {
        register::<C>(self, apply::<C>, |world, entity| {
            if let Ok(mut entity) = world.get_entity_mut(entity) {
                entity.remove::<C>();
            }
        })
    }

    fn replicate_smooth<C>(&mut self) -> &mut Self
    where
        C: Component<Mutability = Mutable>
            + Serialize
            + DeserializeOwned
            + PartialEq
            + Clone
            + Blend,
    {
        register::<C>(self, smooth::apply::<C>, |world, entity| {
            if let Ok(mut entity) = world.get_entity_mut(entity) {
                entity.remove::<(C, Smooth<C>)>();
            }
        })
        .add_systems(
            PreUpdate,
            smooth::show::<C>
                .after(smooth::advance)
                .after(NetSet::Receive)
                .run_if(resource_exists::<NetClient>),
        )
    }
}

fn register<C>(
    app: &mut App,
    apply: fn(&mut World, Entity, &[u8]),
    remove: fn(&mut World, Entity),
) -> &mut App
where
    C: Component<Mutability = Mutable> + Serialize,
{
    let mut kinds = app.world_mut().get_resource_or_init::<Kinds>();
    let kind = kinds.0.len() as u16;
    kinds.0.push(Kind {
        name: std::any::type_name::<C>(),
        apply,
        remove,
    });
    app.add_observer(
        move |add: On<Add<NetId>>, placed: Query<(&NetId, &C)>, mut sent: ResMut<Sent>| {
            // what the map gave it the moment it was named, a client has that too
            if let Ok((id @ NetId::Placed { .. }, value)) = placed.get(add.entity) {
                sent.placed.insert((*id, kind), encode(value));
            }
        },
    )
    .add_systems(
        PostUpdate,
        collect::<C>(kind)
            .in_set(NetSet::Collect)
            .run_if(resource_exists::<NetServer>)
            .run_if(due),
    )
}

fn apply<C>(world: &mut World, entity: Entity, bytes: &[u8])
where
    C: Component<Mutability = Mutable> + DeserializeOwned + PartialEq,
{
    let Some(value) = decode::<C>(bytes) else {
        return;
    };
    let Ok(mut entity) = world.get_entity_mut(entity) else {
        return;
    };
    // a value that is the same must not look changed to the game
    if entity.get::<C>() != Some(&value) {
        entity.insert(value);
    }
}

fn collect<C>(
    kind: u16,
) -> impl FnMut(Query<(&NetId, Ref<C>)>, RemovedComponents<C>, Res<NetEntities>, ResMut<Sent>)
where
    C: Component<Mutability = Mutable> + Serialize,
{
    move |values, mut removed, entities, mut sent| {
        let tick = sent.tick;
        for (id, value) in &values {
            let key = (*id, kind);
            if !value.is_changed() && sent.values.contains_key(&key) {
                continue;
            }
            let bytes = encode(&*value);
            match sent.values.get_mut(&key) {
                Some((_, old)) if *old == bytes => {}
                Some(held) => *held = (tick, bytes),
                None => {
                    sent.values.insert(key, (tick, bytes));
                }
            }
        }
        for entity in removed.read() {
            let Some(id) = entities.id_of(entity) else {
                continue;
            };
            if !values.contains(entity) && sent.values.remove(&(id, kind)).is_some() {
                sent.removed.push((id, kind));
            }
        }
    }
}

impl Sent {
    /// Everything that changed after a tick, in messages that fit a packet each.
    pub fn since(&self, after: u32, size: usize) -> Vec<State> {
        self.parts(size, |_, tick, _| tick > after)
    }

    /// What a client that joins needs: all but the values of placed entities
    /// that are still as their map gave them.
    pub fn joining(&self, size: usize) -> Vec<State> {
        self.parts(size, |key, _, value| {
            self.placed.get(key).is_none_or(|placed| placed != value)
        })
    }

    fn parts(&self, size: usize, wanted: impl Fn(&(NetId, u16), u32, &[u8]) -> bool) -> Vec<State> {
        let mut parts: Vec<Vec<Value>> = vec![Vec::new()];
        let mut bytes = 0;
        for ((id, kind), (tick, value)) in &self.values {
            if !wanted(&(*id, *kind), *tick, value) {
                continue;
            }
            // the id and the lengths come on top
            let length = value.len() + 16;
            if bytes + length > size && bytes > 0 {
                parts.push(Vec::new());
                bytes = 0;
            }
            bytes += length;
            parts.last_mut().unwrap().push(Value {
                id: *id,
                kind: *kind,
                bytes: value.clone(),
            });
        }
        // the count goes out as 16 bits: a state too big for that many parts
        // goes in bigger parts instead of a count that wrapped around
        if parts.len() > usize::from(u16::MAX) {
            return self.parts(size.saturating_mul(2), wanted);
        }
        let count = parts.len() as u16;
        (parts.into_iter().enumerate())
            .map(|(part, values)| State {
                tick: self.tick,
                part: part as u16,
                parts: count,
                values,
            })
            .collect()
    }
}

/// Takes what the server sent, values of entities that are not there wait.
pub(crate) fn take(world: &mut World, state: State) {
    world.resource_mut::<Arriving>().0 = state.tick;
    for value in state.values {
        let key = (value.id, value.kind);
        let entity = {
            let mut held = world.resource_mut::<Held>();
            if held.ticks.get(&key).is_some_and(|tick| *tick >= state.tick) {
                continue;
            }
            held.ticks.insert(key, state.tick);
            world.resource::<NetEntities>().get(value.id)
        };
        let Some(entity) = entity else {
            let mut held = world.resource_mut::<Held>();
            let waiting = held.waiting.entry(value.id).or_default();
            waiting.retain(|(kind, _)| *kind != value.kind);
            waiting.push((value.kind, value.bytes));
            continue;
        };
        // an older value that waited for the entity must not come after it
        let mut held = world.resource_mut::<Held>();
        if let Some(waiting) = held.waiting.get_mut(&value.id) {
            waiting.retain(|(kind, _)| *kind != value.kind);
            if waiting.is_empty() {
                held.waiting.remove(&value.id);
            }
        }
        if let Some(apply) = apply_of(world, value.kind) {
            apply(world, entity, &value.bytes);
        }
    }
}

fn apply_of(world: &World, kind: u16) -> Option<fn(&mut World, Entity, &[u8])> {
    let kinds = world.get_resource::<Kinds>()?;
    kinds.0.get(usize::from(kind)).map(|kind| kind.apply)
}

/// Gives entities that showed up what waited for them.
pub(crate) fn settle(world: &mut World) {
    let held = world.resource::<Held>();
    if held.waiting.is_empty() && held.gone.is_empty() {
        return;
    }
    let known = world.resource::<NetEntities>();
    let there: Vec<(NetId, Entity)> = (held.waiting.keys().chain(held.gone.iter()))
        .filter_map(|id| Some((*id, known.get(*id)?)))
        .collect();
    for (id, entity) in there {
        let mut held = world.resource_mut::<Held>();
        let values = held.waiting.remove(&id).unwrap_or_default();
        if held.gone.remove(&id) {
            world.try_despawn(entity).ok();
            continue;
        }
        for (kind, bytes) in values {
            if let Some(apply) = apply_of(world, kind) {
                apply(world, entity, &bytes);
            }
        }
    }
}

#[cfg(test)]
mod join_tests {
    use super::*;

    #[test]
    fn a_join_leaves_out_what_the_map_gives_anyway() {
        let lamp = NetId::placed("level", 1);
        let crate_ = NetId::placed("level", 2);
        let made = NetId::Spawned(1);
        let mut sent = Sent {
            tick: 9,
            ..default()
        };
        for (id, value) in [(lamp, 1u8), (crate_, 2), (made, 3)] {
            sent.values.insert((id, 0), (1, vec![value]));
        }
        sent.placed.insert((lamp, 0), vec![1]);
        sent.placed.insert((crate_, 0), vec![7]);
        let values: Vec<NetId> = (sent.joining(usize::MAX).into_iter())
            .flat_map(|state| state.values)
            .map(|value| value.id)
            .collect();
        // the lamp is as the map put it, the crate moved, the rest is new
        assert!(!values.contains(&lamp), "{values:?}");
        assert!(
            values.contains(&crate_) && values.contains(&made),
            "{values:?}"
        );
        // after a join everything that changed still goes out
        assert_eq!(sent.since(0, usize::MAX)[0].values.len(), 3);
    }
}
