//! Turns the neutral physics components into avian3d components.

use avian3d::prelude::*;
use bevy::math::Affine3A;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::world_serialization::WorldAssetRoot;
use mge_format::{
    BakedGeometry, BodyKind, ColliderAssetDef, ColliderDef, ColliderShape, MapKind, MassDef,
    RigidBodyDef,
};

use crate::assets::{MgeCollider, MgeTerrainTile};
use crate::bones::MgeBoneFollow;
use crate::components::{
    ColliderAssets, ColliderMeshes, MapInfo, MapReady, MgeColliders, MgeRigidBody,
};
use crate::spawn::transform_of;
use crate::terrain::MgeTerrainCollider;
use crate::{MgeSettings, MgeSystems};

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<ColliderCache>()
        .add_observer(add_rigid_body)
        .add_observer(add_colliders)
        .add_observer(apply_gravity)
        .add_systems(
            PreUpdate,
            (
                forget_colliders.before(MgeSystems::Spawn),
                rest_colliders.after(MgeSystems::Spawn),
            ),
        )
        .add_systems(PostUpdate, build_terrain_colliders);
}

/// Heightfield of every terrain tile whose heights or holes changed.
fn build_terrain_colliders(
    tiles: Query<(Entity, &MgeTerrainCollider), Changed<MgeTerrainCollider>>,
    assets: Res<Assets<MgeTerrainTile>>,
    mut commands: Commands,
) {
    use avian3d::parry::shape::{HeightField, HeightFieldCellStatus, SharedShape};
    use avian3d::parry::utils::Array2;

    for (entity, collider) in &tiles {
        let Some(asset) = assets.get(&collider.tile) else {
            continue;
        };
        let tile = &asset.tile;
        let cells = collider.layout.cells as usize;
        let samples = cells + 1;
        if !tile.fits(collider.layout.cells) {
            continue;
        }
        // parry wants rows along z and stores them column by column
        let mut heights = Vec::with_capacity(samples * samples);
        for x in 0..samples {
            for z in 0..samples {
                heights.push(tile.heights[x + z * samples]);
            }
        }
        let size = collider.layout.tile_size;
        let mut field = HeightField::new(
            Array2::new(samples, samples, heights),
            Vec3::new(size, 1.0, size),
        );
        if !tile.holes.is_empty() {
            for z in 0..cells {
                for x in 0..cells {
                    if tile.is_hole(x + z * cells) {
                        field.set_cell_status(z, x, HeightFieldCellStatus::CELL_REMOVED);
                    }
                }
            }
        }
        commands
            .entity(entity)
            .insert((RigidBody::Static, Collider::from(SharedShape::new(field))));
    }
}

fn add_rigid_body(
    add: On<Add<MgeRigidBody>>,
    bodies: Query<(&MgeRigidBody, Option<&MgeColliders>)>,
    mut commands: Commands,
) {
    let Ok((MgeRigidBody(def), colliders)) = bodies.get(add.entity) else {
        return;
    };
    // with both physics features a body with 2d colliders belongs to avian2d
    if cfg!(feature = "avian2d") && colliders.is_some_and(MgeColliders::is_2d) {
        return;
    }
    let mut entity = commands.entity(add.entity);
    entity.insert((
        match def.kind {
            BodyKind::Static => RigidBody::Static,
            BodyKind::Dynamic => RigidBody::Dynamic,
            BodyKind::Kinematic => RigidBody::Kinematic,
        },
        LinearDamping(def.linear_damping),
        AngularDamping(def.angular_damping),
        GravityScale(def.gravity_scale),
        locked_axes(def),
        LinearVelocity(def.initial_linear_velocity),
        AngularVelocity(def.initial_angular_velocity),
    ));
    if !matches!(def.kind, BodyKind::Static) {
        // physics runs in fixed steps, drawn in between it would stutter
        entity.insert(TransformInterpolation);
    }
    if let MassDef::Explicit(mass) = def.mass {
        // without NoAutoMass the collider masses would be added on top
        entity.insert((Mass(mass), NoAutoMass));
    }
    if def.ccd {
        entity.insert(SweptCcd::new());
    }
}

/// Colliders without a body of their own, or of an entity above them, stand
/// still: avian only lets things collide with colliders that have a body.
fn rest_colliders(
    added: Query<(Entity, &MgeColliders), (Added<MgeColliders>, Without<MgeRigidBody>)>,
    parents: Query<&ChildOf>,
    bodies: Query<(), Or<(With<MgeRigidBody>, With<RigidBody>)>>,
    mut commands: Commands,
) {
    for (entity, colliders) in &added {
        // with both physics features 2d colliders belong to avian2d
        if cfg!(feature = "avian2d") && colliders.is_2d() {
            continue;
        }
        if bodies.contains(entity)
            || parents
                .iter_ancestors(entity)
                .any(|above| bodies.contains(above))
        {
            continue;
        }
        commands.entity(entity).insert(RigidBody::Static);
    }
}

fn locked_axes(def: &RigidBodyDef) -> LockedAxes {
    let [tx, ty, tz] = def.locked_axes.translation;
    let [rx, ry, rz] = def.locked_axes.rotation;
    let mut axes = LockedAxes::new();
    if tx {
        axes = axes.lock_translation_x();
    }
    if ty {
        axes = axes.lock_translation_y();
    }
    if tz {
        axes = axes.lock_translation_z();
    }
    if rx {
        axes = axes.lock_rotation_x();
    }
    if ry {
        axes = axes.lock_rotation_y();
    }
    if rz {
        axes = axes.lock_rotation_z();
    }
    axes
}

#[derive(Clone)]
enum Built {
    Collider(Collider),
    /// Built by avian from the `Mesh3d` of the entity.
    FromMesh(ColliderConstructor),
    /// Built by avian from all meshes of the gltf scene of the entity.
    FromScene(ColliderConstructor),
}

/// A bone a collider follows and where that bone rests inside the model.
type Bone = (String, Affine3A);

/// Colliders of one definition with their pose relative to its offset.
type Pieces = Vec<(Transform, Built, Option<Bone>)>;

/// Colliders built from meshes and collider files. Building one takes long,
/// every entity that names the same asset shares what the first one built.
#[derive(Resource, Default)]
struct ColliderCache {
    baked: HashMap<AssetId<MgeCollider>, Pieces>,
    /// By mesh and whether its hull is taken, `None` when nothing could be built.
    meshes: HashMap<(AssetId<Mesh>, bool), Option<Collider>>,
}

/// Drops what was built from an asset that changed or went away.
fn forget_colliders(
    mut cache: ResMut<ColliderCache>,
    mut baked: MessageReader<AssetEvent<MgeCollider>>,
    mut meshes: MessageReader<AssetEvent<Mesh>>,
) {
    fn gone<A: Asset>(event: &AssetEvent<A>) -> Option<AssetId<A>> {
        match event {
            AssetEvent::Modified { id }
            | AssetEvent::Removed { id }
            | AssetEvent::Unused { id } => Some(*id),
            _ => None,
        }
    }
    let cache = cache.bypass_change_detection();
    for id in baked.read().filter_map(gone) {
        cache.baked.remove(&id);
    }
    if cache.meshes.is_empty() {
        meshes.clear();
        return;
    }
    for id in meshes.read().filter_map(gone) {
        cache.meshes.remove(&(id, true));
        cache.meshes.remove(&(id, false));
    }
}

/// Everything `build` looks up to resolve the shapes that live in other assets.
struct Sources<'a> {
    collider_meshes: Option<&'a ColliderMeshes>,
    collider_assets: Option<&'a ColliderAssets>,
    has_mesh: bool,
    has_scene: bool,
    meshes: &'a Assets<Mesh>,
    baked: &'a Assets<MgeCollider>,
}

fn add_colliders(
    add: On<Add<MgeColliders>>,
    colliders: Query<(
        &MgeColliders,
        Option<&ColliderMeshes>,
        Option<&ColliderAssets>,
        Has<Mesh3d>,
        Has<WorldAssetRoot>,
    )>,
    meshes: Res<Assets<Mesh>>,
    baked: Res<Assets<MgeCollider>>,
    mut cache: ResMut<ColliderCache>,
    mut commands: Commands,
) {
    let Ok((MgeColliders(defs), collider_meshes, collider_assets, has_mesh, has_scene)) =
        colliders.get(add.entity)
    else {
        return;
    };
    let sources = Sources {
        collider_meshes,
        collider_assets,
        has_mesh,
        has_scene,
        meshes: &meshes,
        baked: &baked,
    };
    let built: Vec<(&ColliderDef, Transform, Built, Option<MgeBoneFollow>)> = defs
        .iter()
        .flat_map(|def| {
            let offset = transform_of(&def.offset);
            build(def, &sources, &mut cache)
                .into_iter()
                .map(move |(pose, built, bone)| {
                    let follow = bone.map(|(bone, rest)| {
                        MgeBoneFollow::new(bone, rest, pose.compute_affine())
                            .with_offset(offset.compute_affine())
                    });
                    (def, offset * pose, built, follow)
                })
        })
        .collect();

    // a single centered collider lives on the entity itself, anything else gets
    // child entities so every collider keeps its own offset and surface values
    // one that follows a bone moves on its own and needs an entity for that
    let on_entity = built.len() == 1 && built[0].1 == Transform::IDENTITY && built[0].3.is_none();
    for (def, pose, built, follow) in built {
        let on_entity = on_entity || matches!(built, Built::FromScene(_));
        let mut entity = if on_entity {
            commands.entity(add.entity)
        } else {
            let mut child = commands.spawn((pose, Visibility::default()));
            child.insert(ChildOf(add.entity));
            child
        };
        let layers = CollisionLayers::from_bits(def.layers.memberships, def.layers.filters);
        let density = ColliderDensity(def.density);
        entity.insert((
            Friction::new(def.friction),
            Restitution::new(def.restitution),
        ));
        if def.sensor {
            entity.insert(Sensor);
        }
        if let Some(follow) = follow {
            entity.insert(follow);
        }
        match built {
            Built::Collider(collider) => entity.insert((collider, layers, density)),
            Built::FromMesh(constructor) => entity.insert((constructor, layers, density)),
            Built::FromScene(constructor) => {
                // generated detail levels share the collider of the original
                let mut hierarchy = ColliderConstructorHierarchy::new(constructor)
                    .without_constructor_for_name(crate::lod::LOD_MESH_NAME);
                hierarchy.default_layers = layers;
                hierarchy.default_density = density;
                entity.insert(hierarchy)
            }
        };
    }
}

fn build(def: &ColliderDef, sources: &Sources, cache: &mut ColliderCache) -> Pieces {
    let collider = match &def.shape {
        ColliderShape::Box { size } => Collider::cuboid(size.x, size.y, size.z),
        ColliderShape::Sphere { radius } => Collider::sphere(*radius),
        ColliderShape::Capsule { radius, height } => capsule(*radius, *height),
        ColliderShape::Cylinder { radius, height } => Collider::cylinder(*radius, *height),
        ColliderShape::ConvexHull { mesh } | ColliderShape::Trimesh { mesh } => {
            let convex = matches!(def.shape, ColliderShape::ConvexHull { .. });
            let Some(source) = mesh else {
                let constructor = if convex {
                    ColliderConstructor::ConvexHullFromMesh
                } else {
                    ColliderConstructor::TrimeshFromMesh
                };
                return if sources.has_scene {
                    vec![(Transform::IDENTITY, Built::FromScene(constructor), None)]
                } else if sources.has_mesh {
                    vec![(Transform::IDENTITY, Built::FromMesh(constructor), None)]
                } else {
                    warn!("mesh collider without a mesh on its entity");
                    Vec::new()
                };
            };
            let handle = sources
                .collider_meshes
                .and_then(|collider_meshes| collider_meshes.0.get(source));
            let collider = handle.and_then(|handle| {
                let key = (handle.id(), convex);
                if let Some(built) = cache.meshes.get(&key) {
                    return built.clone();
                }
                let mesh = sources.meshes.get(handle)?;
                let built = if convex {
                    Collider::convex_hull_from_mesh(mesh)
                } else {
                    Collider::trimesh_from_mesh(mesh)
                };
                cache.meshes.insert(key, built.clone());
                built
            });
            let Some(collider) = collider else {
                warn!("could not build a collider from mesh {:?}", source.as_str());
                return Vec::new();
            };
            collider
        }
        ColliderShape::Baked { asset } => {
            let handle = sources
                .collider_assets
                .and_then(|assets| assets.0.get(asset));
            if let Some(pieces) = handle.and_then(|handle| cache.baked.get(&handle.id())) {
                return pieces.clone();
            }
            let baked = handle.and_then(|handle| Some((handle.id(), sources.baked.get(handle)?)));
            let Some((id, baked)) = baked else {
                warn!("collider file {:?} is missing", asset.as_str());
                return Vec::new();
            };
            let pieces = baked_pieces(&baked.def);
            cache.baked.insert(id, pieces.clone());
            return pieces;
        }
        // handled by the 2d bridge
        ColliderShape::Rect { .. }
        | ColliderShape::Circle { .. }
        | ColliderShape::Capsule2d { .. }
        | ColliderShape::Polygon { .. } => return Vec::new(),
    };
    vec![(Transform::IDENTITY, Built::Collider(collider), None)]
}

// the format stores the full height, avian wants the cylinder part only
fn capsule(radius: f32, height: f32) -> Collider {
    Collider::capsule(radius, (height - 2.0 * radius).max(0.0))
}

/// Convex shapes share one compound, triangle meshes and voxels cannot be
/// part of one and get a collider each. So does every shape that follows a
/// bone, those move apart from each other.
fn baked_pieces(def: &ColliderAssetDef) -> Pieces {
    let mut pieces = Pieces::new();
    let mut convex = Vec::new();
    for shape in &def.baked {
        // a bone the file knows no rest of cannot be followed
        let bone = shape.bone.as_ref().and_then(|bone| {
            let rest = def
                .bone_rest(bone)
                .map(|rest| transform_of(rest).compute_affine());
            if rest.is_none() {
                warn!("a baked collider shape follows the unknown bone {bone:?}");
            }
            Some((bone.clone(), rest?))
        });
        let pose = transform_of(&shape.pose).with_scale(Vec3::ONE);
        let collider = match &shape.geometry {
            geometry if !geometry.indices_fit() => {
                warn!("a shape of a collider file points at corners it does not have");
                None
            }
            BakedGeometry::Box { size } => Some(Collider::cuboid(size.x, size.y, size.z)),
            BakedGeometry::Sphere { radius } => Some(Collider::sphere(*radius)),
            BakedGeometry::Capsule { radius, height } => Some(capsule(*radius, *height)),
            BakedGeometry::Cylinder { radius, height } => {
                Some(Collider::cylinder(*radius, *height))
            }
            BakedGeometry::Hull { points, .. } => Collider::convex_hull(points),
            BakedGeometry::Trimesh { vertices, indices } => {
                Collider::try_trimesh(vertices.clone(), indices.clone()).ok()
            }
            BakedGeometry::Voxels { size, cells, .. } if cells.is_empty() || *size <= 0.0 => None,
            BakedGeometry::Voxels { size, cells, .. } => {
                Some(Collider::voxels(Vec3::splat(*size), cells))
            }
        };
        let Some(collider) = collider else {
            warn!("skipped a baked collider shape that is not valid");
            continue;
        };
        if let BakedGeometry::Voxels { origin, .. } = &shape.geometry {
            pieces.push((
                pose * Transform::from_translation(*origin),
                Built::Collider(collider),
                bone,
            ));
        } else if bone.is_some() || !shape.geometry.is_convex() {
            pieces.push((pose, Built::Collider(collider), bone));
        } else {
            convex.push((pose.translation, pose.rotation, collider));
        }
    }
    match convex.len() {
        0 => {}
        1 => {
            let (translation, rotation, collider) = convex.remove(0);
            let pose = Transform::from_translation(translation).with_rotation(rotation);
            pieces.push((pose, Built::Collider(collider), None));
        }
        _ => pieces.push((
            Transform::IDENTITY,
            Built::Collider(Collider::compound(convex)),
            None,
        )),
    }
    pieces
}

fn apply_gravity(
    ready: On<MapReady>,
    maps: Query<&MapInfo>,
    settings: Res<MgeSettings>,
    mut commands: Commands,
) {
    let Ok(map) = maps.get(ready.entity) else {
        return;
    };
    if settings.apply_map_settings && map.kind == MapKind::D3 {
        commands.insert_resource(Gravity(map.settings.gravity));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_systems(PreUpdate, rest_colliders);
        app
    }

    fn colliders() -> MgeColliders {
        MgeColliders(vec![ColliderDef::new(mge_format::ColliderShape::Sphere {
            radius: 1.0,
        })])
    }

    #[test]
    fn a_collider_without_a_body_stands_still() {
        let mut app = app();
        let alone = app.world_mut().spawn(colliders()).id();
        app.update();
        assert_eq!(
            app.world().get::<RigidBody>(alone),
            Some(&RigidBody::Static)
        );
    }

    #[test]
    fn a_collider_of_a_body_is_left_alone() {
        let mut app = app();
        let own = app
            .world_mut()
            .spawn((colliders(), MgeRigidBody(RigidBodyDef::dynamic())))
            .id();
        let body = app.world_mut().spawn(RigidBody::Dynamic).id();
        let below = app.world_mut().spawn((colliders(), ChildOf(body))).id();
        app.update();
        assert!(app.world().get::<RigidBody>(own).is_none());
        assert!(app.world().get::<RigidBody>(below).is_none());
    }
}
