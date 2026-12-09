//! The name an entity has on every machine.

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use mge_runtime::game::MgeIndex;
use mge_runtime::{MapByName, MapReady, MapRoot};
use serde::{Deserialize, Serialize};

use crate::protocol::hash;

/// What an entity is called on the server and on every client.
///
/// Entities placed in a map get theirs when the map is spawned, from the id
/// the editor gave them. Entities the server spawns with [`NetSpawn`] get a
/// running number.
#[derive(Component, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetId {
    Placed {
        /// The name of the map as a number.
        map: u32,
        id: u64,
    },
    Spawned(u32),
}

impl NetId {
    /// The entity with this id in the map of this name.
    pub fn placed(map: &str, id: u64) -> Self {
        Self::Placed {
            map: hash(map) as u32,
            id,
        }
    }
}

/// An entity the server makes while the game runs. Clients spawn the same
/// prefab under the same [`NetId`], an empty name is an entity without one.
#[derive(Component, Debug, Clone, Default, PartialEq)]
#[require(Transform)]
pub struct NetSpawn {
    pub prefab: String,
}

impl NetSpawn {
    pub fn new(prefab: impl Into<String>) -> Self {
        Self {
            prefab: prefab.into(),
        }
    }
}

/// The client an entity belongs to, the host of a listen server is [`crate::HOST`].
/// Replicated, so every side knows whose it is.
#[derive(Component, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetOwner(pub u64);

/// The entities that have a [`NetId`].
#[derive(Resource, Debug, Default)]
pub struct NetEntities {
    by_id: HashMap<NetId, Entity>,
    by_entity: HashMap<Entity, NetId>,
}

impl NetEntities {
    pub fn get(&self, id: NetId) -> Option<Entity> {
        self.by_id.get(&id).copied()
    }

    pub fn id_of(&self, entity: Entity) -> Option<NetId> {
        self.by_entity.get(&entity).copied()
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }
}

/// Entities that lost their id since the server last sent, gone or not.
#[derive(Resource, Debug, Default)]
pub(crate) struct Lost(pub Vec<NetId>);

pub(crate) fn remember(add: On<Add<NetId>>, ids: Query<&NetId>, mut known: ResMut<NetEntities>) {
    let Ok(id) = ids.get(add.entity) else {
        return;
    };
    if let Some(old) = known.by_id.insert(*id, add.entity) {
        // a map that was spawned again took the name over
        if old != add.entity {
            known.by_entity.remove(&old);
        }
    }
    known.by_entity.insert(add.entity, *id);
}

pub(crate) fn forget(
    remove: On<Remove<NetId>>,
    mut known: ResMut<NetEntities>,
    mut lost: ResMut<Lost>,
) {
    let Some(id) = known.by_entity.remove(&remove.entity) else {
        return;
    };
    if known.by_id.get(&id) == Some(&remove.entity) {
        known.by_id.remove(&id);
        lost.0.push(id);
    }
}

/// The name a map goes by: the one it was asked for with, else its file.
pub(crate) fn map_name(world: &World, root: Entity) -> Option<String> {
    if let Some(name) = world.get::<MapByName>(root) {
        return Some(name.0.clone());
    }
    let path = world.get::<MapRoot>(root)?.0.path()?;
    Some(path.path().to_string_lossy().into_owned())
}

/// The id of what an instance with the id `outer` spawned from its prefab
/// as `inner`. The top bit set, the editor counts from 1 and never gets there.
fn nested(outer: u64, inner: u64) -> u64 {
    let mut text = [0u8; 16];
    text[..8].copy_from_slice(&outer.to_le_bytes());
    text[8..].copy_from_slice(&inner.to_le_bytes());
    // FNV-1a over both numbers
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash | 1 << 63
}

/// Names what a map placed, on both sides the same.
pub(crate) fn name_placed(ready: On<MapReady>, mut commands: Commands) {
    let root = ready.entity;
    commands.queue(move |world: &mut World| {
        let Some(name) = map_name(world, root) else {
            return;
        };
        let Some(index) = world.get::<MgeIndex>(root) else {
            return;
        };
        let mut placed: Vec<(u64, Entity)> =
            index.0.iter().map(|(id, entity)| (id.0, *entity)).collect();
        // what an instance of a prefab spawned is named by the instance and
        // its id in the prefab, as deep as they go
        let mut next = 0;
        while next < placed.len() {
            let (outer, entity) = placed[next];
            next += 1;
            if entity != root
                && let Some(inner) = world.get::<MgeIndex>(entity)
            {
                for (id, child) in &inner.0 {
                    if *child != entity {
                        placed.push((nested(outer, id.0), *child));
                    }
                }
            }
        }
        for (id, entity) in placed {
            if let Ok(mut entity) = world.get_entity_mut(entity) {
                entity.insert(NetId::placed(&name, id));
            }
        }
    });
}
