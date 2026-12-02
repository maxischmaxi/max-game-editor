use std::collections::BTreeMap;

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use mge_format::{
    AssetRef, CameraDef, ColliderDef, EntityId, MapKind, MapSettings, PropertyValue, RigidBodyDef,
    TilemapLayerDef,
};

use crate::assets::{MgeCollider, MgeMap, MgePrefab};

/// Spawns the map as children of this entity. Despawn the entity to unload it.
#[derive(Component, Debug, Clone)]
#[require(Transform, Visibility)]
pub struct MapRoot(pub Handle<MgeMap>);

/// Spawns the prefab as children of this entity.
#[derive(Component, Debug, Clone)]
#[require(Transform, Visibility)]
pub struct PrefabRoot(pub Handle<MgePrefab>);

/// Like [`MapRoot`], looked up by name in the [`ActiveWorld`](crate::ActiveWorld).
#[derive(Component, Debug, Clone)]
#[require(Transform, Visibility)]
pub struct MapByName(pub String);

/// Like [`PrefabRoot`], looked up by name in the [`ActiveWorld`](crate::ActiveWorld).
#[derive(Component, Debug, Clone)]
#[require(Transform, Visibility)]
pub struct PrefabByName(pub String);

/// Set on a root once its children exist.
#[derive(Component, Debug, Clone, Copy)]
pub struct MgeSpawned;

/// Set on a root that can not be spawned.
#[derive(Component, Debug, Clone, Copy)]
pub struct MgeFailed;

/// Kind and settings of a spawned map, set on the map root.
#[derive(Component, Debug, Clone)]
pub struct MapInfo {
    pub kind: MapKind,
    pub settings: MapSettings,
}

/// Triggered on a map root after its entities were spawned.
///
/// gltf models are instantiated by bevy afterwards, watch
/// `WorldInstanceReady` on the model entity for those.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct MapReady {
    pub entity: Entity,
}

/// Triggered on a prefab root after its entities were spawned.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct PrefabReady {
    pub entity: Entity,
}

/// Stable id of the editor entity this entity was spawned from.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MgeEntity {
    pub id: EntityId,
}

/// Marks an entity that instantiates a prefab, its children come from that prefab.
#[derive(Component, Debug, Clone)]
pub struct PrefabInstance(pub AssetRef);

/// Tags assigned in the editor.
#[derive(Component, Debug, Clone, Default)]
pub struct Tags(pub Vec<String>);

impl Tags {
    pub fn has(&self, tag: &str) -> bool {
        self.0.iter().any(|own| own == tag)
    }
}

/// Custom properties assigned in the editor.
#[derive(Component, Debug, Clone, Default)]
pub struct Properties(pub BTreeMap<String, PropertyValue>);

impl Properties {
    pub fn get(&self, key: &str) -> Option<&PropertyValue> {
        self.0.get(key)
    }
}

/// Camera placed in the editor. The game decides what to do with it.
#[derive(Component, Debug, Clone)]
pub struct MgeCamera(pub CameraDef);

/// Physics-engine independent colliders of an entity.
#[derive(Component, Debug, Clone)]
pub struct MgeColliders(pub Vec<ColliderDef>);

impl MgeColliders {
    /// True if any of the colliders is a 2d shape.
    pub fn is_2d(&self) -> bool {
        self.0.iter().any(|collider| collider.shape.is_2d())
    }
}

/// Tile layer of an entity, its chunks are spawned as children.
///
/// Changing the tiles at runtime updates the affected chunks.
#[derive(Component, Debug, Clone)]
pub struct MgeTilemapLayer {
    pub def: TilemapLayerDef,
    pub tileset: Handle<Image>,
}

/// Loaded meshes of the mesh colliders in [`MgeColliders`] that name their own mesh.
#[derive(Component, Debug, Clone, Default)]
pub struct ColliderMeshes(pub HashMap<AssetRef, Handle<Mesh>>);

/// Loaded collider files of the baked colliders in [`MgeColliders`].
#[derive(Component, Debug, Clone, Default)]
pub struct ColliderAssets(pub HashMap<AssetRef, Handle<MgeCollider>>);

/// Physics-engine independent rigid body of an entity.
#[derive(Component, Debug, Clone)]
pub struct MgeRigidBody(pub RigidBodyDef);
