use std::collections::BTreeMap;

use bevy::ecs::system::SystemParam;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use mge_format::{
    AssetRef, CameraDef, ColliderDef, EntityId, MapKind, MapSettings, MarkerDef, MarkerShape,
    PropertyValue, RigidBodyDef, TilemapLayerDef,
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

/// Set on a map root while its entities are spawned over several frames, see
/// [`MgePlugin::spawn_budget`](crate::MgePlugin::spawn_budget).
#[derive(Component, Debug, Clone)]
pub struct MapSpawning {
    /// Entities of the map that exist so far.
    pub done: usize,
    pub total: usize,
    pub(crate) ids: HashMap<EntityId, Entity>,
}

impl MapSpawning {
    /// How far the map is, from 0 to 1.
    pub fn progress(&self) -> f32 {
        self.done as f32 / self.total.max(1) as f32
    }
}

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

/// Triggered on a map root after [`MapReady`] once there is ground to stand
/// on: a terrain with a load distance has the tiles around its stream anchors
/// or cameras, built and with their colliders asked for. Right after
/// [`MapReady`] for any other map, and for one where nobody is to load for.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct MapGrounded {
    pub entity: Entity,
}

/// Entities of a spawned map that are spawned again from its document, the others stay.
///
/// Their children and whatever refers to them go with them. Ids the document no longer
/// has are despawned.
#[derive(Component, Debug, Clone, Default)]
pub struct Respawn(pub Vec<mge_format::EntityId>);

impl Respawn {
    /// Asks for entities on top of the ones that are asked for already.
    pub fn request(root: &mut EntityCommands, ids: Vec<mge_format::EntityId>) {
        root.queue(
            move |mut root: EntityWorldMut| match root.get_mut::<Respawn>() {
                Some(mut respawn) => respawn.0.extend(ids),
                None => {
                    root.insert(Respawn(ids));
                }
            },
        );
    }
}

/// Triggered on a map root after some of its entities were spawned again.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct MapRespawned {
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

/// A named spot or area placed in the editor, like a spawn point. It draws nothing.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Marker {
    pub kind: String,
    pub shape: MarkerShape,
}

impl From<&MarkerDef> for Marker {
    fn from(def: &MarkerDef) -> Self {
        Self {
            kind: def.kind.clone(),
            shape: def.shape,
        }
    }
}

/// Looks markers up by their kind.
///
/// The positions are right one frame after the map was spawned, [`MapReady`]
/// fires early enough for `Transform` but not for `GlobalTransform` of nested
/// entities. Markers right below the map root are fine.
#[derive(SystemParam)]
pub struct Markers<'w, 's> {
    markers: Query<'w, 's, (Entity, &'static Marker, &'static GlobalTransform)>,
}

impl Markers<'_, '_> {
    /// Every marker of a kind.
    pub fn all(&self, kind: &str) -> impl Iterator<Item = (Entity, &GlobalTransform)> {
        self.markers
            .iter()
            .filter(move |(_, marker, _)| marker.kind == kind)
            .map(|(entity, _, transform)| (entity, transform))
    }

    /// Any marker of a kind.
    pub fn first(&self, kind: &str) -> Option<(Entity, &GlobalTransform)> {
        self.all(kind).next()
    }

    /// Whether a point in the world lies inside the area of a marker.
    /// Markers that are only a point contain nothing.
    pub fn contains(&self, entity: Entity, point: Vec3) -> bool {
        let Ok((_, marker, transform)) = self.markers.get(entity) else {
            return false;
        };
        marker_contains(marker.shape, transform, point)
    }
}

fn marker_contains(shape: MarkerShape, transform: &GlobalTransform, point: Vec3) -> bool {
    match shape {
        MarkerShape::Point => false,
        MarkerShape::Box { size } => {
            let local = transform.affine().inverse().transform_point3(point);
            local.abs().cmple(size.abs() * 0.5).all()
        }
        MarkerShape::Sphere { radius } => {
            let scale = transform.compute_transform().scale.abs().max_element();
            transform.translation().distance(point) <= radius.abs() * scale
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_marker_contains_points_in_its_own_space() {
        let transform = GlobalTransform::from(
            Transform::from_xyz(10.0, 0.0, 0.0)
                .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2))
                .with_scale(Vec3::splat(2.0)),
        );
        let shape = MarkerShape::Box {
            size: Vec3::new(4.0, 1.0, 1.0),
        };
        // the long side points along z after the turn
        assert!(marker_contains(
            shape,
            &transform,
            Vec3::new(10.0, 0.0, 3.5)
        ));
        assert!(!marker_contains(
            shape,
            &transform,
            Vec3::new(13.5, 0.0, 0.0)
        ));
    }

    #[test]
    fn a_sphere_marker_grows_with_its_scale() {
        let transform = GlobalTransform::from(Transform::from_scale(Vec3::splat(3.0)));
        let shape = MarkerShape::Sphere { radius: 1.0 };
        assert!(marker_contains(shape, &transform, Vec3::new(2.5, 0.0, 0.0)));
        assert!(!marker_contains(
            shape,
            &transform,
            Vec3::new(3.5, 0.0, 0.0)
        ));
        assert!(!marker_contains(MarkerShape::Point, &transform, Vec3::ZERO));
    }
}
