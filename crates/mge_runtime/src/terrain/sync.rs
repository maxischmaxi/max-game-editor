//! Keeps the tile entities of a spawned terrain in line with its tile assets.

use bevy::asset::{AssetId, LoadState, UntypedAssetId};
use bevy::camera::visibility::VisibilityRange;
use bevy::ecs::system::SystemParam;
use bevy::mesh::morph::{MeshMorphWeights, MorphWeights};
use bevy::mesh::skinning::SkinnedMesh;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::world_serialization::{WorldAsset, WorldAssetRoot};
use mge_format::{ComponentDef, ScatterInstance, TerrainDef, TerrainTile};

use super::field::march;
use super::material::TerrainLook;
use super::mesh::{TileLayout, build_tile_mesh};
use crate::assets::{Deps, MgeMaterial, MgePrefab, MgeTerrainTile};
use crate::components::PrefabRoot;
use crate::spawn::transform_of;

/// Detail levels of a tile, each one halves the resolution.
pub const TERRAIN_LODS: usize = 3;

/// Terrain of a spawned map, lives on the map root.
///
/// Its tiles are child entities of the root. Replace a tile handle or change
/// a tile asset and the affected tiles are rebuilt.
#[derive(Component, Debug, Clone)]
#[require(TerrainTiles, TerrainLook)]
pub struct MgeTerrain {
    pub def: TerrainDef,
    pub tiles: HashMap<IVec2, Handle<MgeTerrainTile>>,
    /// Material of every layer, in the order of `def.layers`.
    pub materials: Vec<Option<Handle<MgeMaterial>>>,
    /// What every scatter kind spawns, in the order of `def.scatter`.
    pub scatter: Vec<ScatterSource>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum ScatterSource {
    #[default]
    Missing,
    Prefab(Handle<MgePrefab>),
    Model(Handle<WorldAsset>),
}

impl MgeTerrain {
    pub fn new(def: &TerrainDef, deps: &Deps) -> Self {
        let materials = def
            .layers
            .iter()
            .map(|layer| {
                let material = layer.material.as_ref()?;
                deps.materials.get(material).cloned()
            })
            .collect();
        let scatter = def
            .scatter
            .iter()
            .map(|kind| {
                let Some(source) = &kind.source else {
                    return ScatterSource::Missing;
                };
                if let Some(prefab) = deps.prefabs.get(source) {
                    ScatterSource::Prefab(prefab.clone())
                } else if let Some(scene) = deps.scenes.get(&(source.clone(), 0)) {
                    ScatterSource::Model(scene.clone())
                } else {
                    ScatterSource::Missing
                }
            })
            .collect();
        Self {
            def: def.clone(),
            tiles: deps.tiles.clone(),
            materials,
            scatter,
        }
    }

    pub fn layout(&self) -> TileLayout {
        TileLayout::of(&self.def)
    }
}

/// The tile entities of a terrain.
#[derive(Component, Debug, Default)]
pub struct TerrainTiles {
    layout: Option<TileLayout>,
    tiles: HashMap<IVec2, TileState>,
    /// Loaded tiles that do not match the layout, they are not tried again until they change.
    unfit: HashSet<IVec2>,
    /// What the scattered objects were built from.
    kinds: Vec<ScatterLook>,
    /// Tiles changed during a draft, their collider, neighbours and scatter follow after it.
    late: HashSet<IVec2>,
}

/// While set, changed terrain tiles only get new meshes.
///
/// Colliders, the normals of neighbours and scattered objects follow once it is
/// cleared. Meant for tools that change tiles many times a second.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TerrainDraft(pub bool);

/// The parts of a scatter kind its spawned objects depend on.
#[derive(Debug, Clone, PartialEq)]
struct ScatterLook {
    source: ScatterSource,
    align_to_normal: f32,
    cull_distance: f32,
}

#[derive(Debug)]
struct TileState {
    entity: Entity,
    asset: AssetId<MgeTerrainTile>,
    meshes: Vec<Handle<Mesh>>,
    /// Parent of the objects of every scatter kind, made on demand.
    holders: Vec<Option<Entity>>,
    /// The instances the holders were filled from.
    placed: Vec<ScatterInstance>,
}

impl TerrainTiles {
    /// Entity of the tile at a coordinate.
    pub fn entity(&self, coord: IVec2) -> Option<Entity> {
        self.tiles.get(&coord).map(|tile| tile.entity)
    }

    pub fn iter(&self) -> impl Iterator<Item = (IVec2, Entity)> + '_ {
        self.tiles.iter().map(|(coord, tile)| (*coord, tile.entity))
    }
}

/// A tile of a terrain, child of the map root and placed at the tile's center.
#[derive(Component, Debug, Clone, Copy)]
#[require(Transform, Visibility)]
pub struct TerrainTileEntity {
    pub terrain: Entity,
    pub coord: IVec2,
}

/// An entity that renders one detail level of a tile.
#[derive(Component, Debug, Clone, Copy)]
pub struct TerrainSurface {
    pub terrain: Entity,
}

/// Parent of the scattered objects of one kind on one tile.
///
/// Its objects are spawned while a 3d camera is within `cull_distance` and
/// despawned again a bit beyond it.
#[derive(Component, Debug, Clone)]
#[require(Transform, Visibility)]
pub struct TerrainScatter {
    pub kind: u16,
    /// Zero keeps the objects at any distance.
    pub cull_distance: f32,
    /// Furthest an object can be from the holder.
    reach: f32,
    source: ScatterSource,
    /// Where every object stands, local to the holder.
    objects: Vec<Transform>,
    /// The spawned objects, in the order of `objects`.
    live: Vec<Entity>,
    /// How an object is spawned, known once the source is loaded.
    flat: Option<Flat>,
}

impl TerrainScatter {
    /// Objects of the holder, spawned or not.
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }
}

/// Physics-engine independent collider of a tile: a heightfield centered on the entity.
///
/// Inserted again whenever the heights or holes of the tile change.
#[derive(Component, Debug, Clone)]
pub struct MgeTerrainCollider {
    pub tile: Handle<MgeTerrainTile>,
    pub layout: TileLayout,
}

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<TerrainDraft>()
        .add_systems(
            PostUpdate,
            (
                sync_terrain,
                stream_scatter
                    .after(sync_terrain)
                    .after(TransformSystems::Propagate)
                    .run_if(any_with_component::<TerrainScatter>),
            ),
        )
        .add_observer(despawn_tiles);
}

/// Objects a frame may spawn, so walking into a dense area does not stall.
const SCATTER_BUDGET: usize = 256;

fn stream_scatter(
    mut commands: Commands,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    mut holders: Query<(Entity, &mut TerrainScatter, Ref<GlobalTransform>)>,
    sources: FlatSources,
    mut known: Local<HashMap<UntypedAssetId, Flat>>,
) {
    // a reloaded source may flatten differently
    if sources.changed() {
        known.clear();
    }
    let mut budget = SCATTER_BUDGET;
    for (holder, mut scatter, transform) in &mut holders {
        let complete = scatter.live.len() == scatter.objects.len();
        let culled = scatter.cull_distance > 0.0 && !cameras.is_empty();
        if complete && !culled {
            continue;
        }
        let (near, far) = if culled {
            // a new holder has no place in the world yet
            if transform.is_added() {
                continue;
            }
            let limit = scatter.cull_distance + scatter.reach;
            let release = limit * 1.1 + 4.0;
            let nearest = cameras
                .iter()
                .map(|camera| {
                    camera
                        .translation()
                        .distance_squared(transform.translation())
                })
                .fold(f32::MAX, f32::min);
            (nearest <= limit * limit, nearest > release * release)
        } else {
            (true, false)
        };
        if far {
            if !scatter.live.is_empty() {
                for entity in scatter.live.drain(..) {
                    commands.entity(entity).try_despawn();
                }
            }
            continue;
        }
        if !near || complete || budget == 0 {
            continue;
        }
        let TerrainScatter {
            source,
            objects,
            live,
            flat,
            ..
        } = &mut *scatter;
        if flat.is_none() {
            *flat = sources.flatten(source, &mut known);
        }
        // the source is still loading
        let Some(flat) = flat else {
            continue;
        };
        let from = live.len();
        let count = (objects.len() - from).min(budget);
        budget -= count;
        for transform in &objects[from..from + count] {
            let mut object = commands.spawn((
                flat.root(*transform),
                Visibility::default(),
                ChildOf(holder),
            ));
            match (&*flat, &*source) {
                (Flat::Parts(parts), _) => match parts.as_slice() {
                    [(mesh, material, _)] => {
                        object.insert((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
                    }
                    parts => {
                        object.with_children(|children| {
                            for (mesh, material, local) in parts {
                                children.spawn((
                                    Mesh3d(mesh.clone()),
                                    MeshMaterial3d(material.clone()),
                                    *local,
                                ));
                            }
                        });
                    }
                },
                (Flat::Whole, ScatterSource::Prefab(prefab)) => {
                    object.insert(PrefabRoot(prefab.clone()));
                }
                (Flat::Whole, ScatterSource::Model(model)) => {
                    object.insert(WorldAssetRoot(model.clone()));
                }
                (Flat::Whole, ScatterSource::Missing) => {}
            };
            live.push(object.id());
        }
    }
}

/// A mesh of a scatter source with its place below the object.
type FlatPart = (Handle<Mesh>, Handle<StandardMaterial>, Transform);

/// How the objects of a scatter kind are spawned.
#[derive(Debug, Clone)]
enum Flat {
    /// The source needs its scene or prefab, one instance per object.
    Whole,
    /// Only static meshes, spawned directly so equal ones are drawn in batches.
    Parts(Vec<FlatPart>),
}

impl Flat {
    /// Transform of the entity of an object, a single mesh sits on it directly.
    fn root(&self, object: Transform) -> Transform {
        match self {
            Flat::Parts(parts) if parts.len() == 1 => object * parts[0].2,
            _ => object,
        }
    }
}

#[derive(SystemParam)]
struct FlatSources<'w> {
    server: Res<'w, AssetServer>,
    /// Missing in apps without scenes.
    models: Option<Res<'w, Assets<WorldAsset>>>,
    prefabs: Res<'w, Assets<MgePrefab>>,
}

impl FlatSources<'_> {
    fn changed(&self) -> bool {
        self.prefabs.is_changed()
            || self
                .models
                .as_ref()
                .is_some_and(|models| models.is_changed())
    }

    /// None while the source is still loading.
    fn flatten(
        &self,
        source: &ScatterSource,
        known: &mut HashMap<UntypedAssetId, Flat>,
    ) -> Option<Flat> {
        let id = match source {
            ScatterSource::Missing => return Some(Flat::Whole),
            ScatterSource::Prefab(prefab) => prefab.id().untyped(),
            ScatterSource::Model(model) => model.id().untyped(),
        };
        if let Some(flat) = known.get(&id) {
            return Some(flat.clone());
        }
        let parts = match source {
            ScatterSource::Missing => None,
            ScatterSource::Model(model) => self.model(model)?,
            ScatterSource::Prefab(prefab) => self.prefab(prefab)?,
        };
        let flat = match parts {
            Some(parts) => Flat::Parts(parts),
            None => Flat::Whole,
        };
        known.insert(id, flat.clone());
        Some(flat)
    }

    /// Outer none: not loaded yet. Inner none: cannot be flattened.
    fn model(&self, model: &Handle<WorldAsset>) -> Option<Option<Vec<FlatPart>>> {
        let Some(models) = &self.models else {
            return Some(None);
        };
        match models.get(model) {
            Some(scene) => Some(flat_scene(&scene.world)),
            None => self.gone(model.id().untyped()),
        }
    }

    fn prefab(&self, prefab: &Handle<MgePrefab>) -> Option<Option<Vec<FlatPart>>> {
        let Some(prefab) = self.prefabs.get(prefab) else {
            return self.gone(prefab.id().untyped());
        };
        let entities = &prefab.def.entities;
        let mut parts = Vec::new();
        for entity in entities {
            if !entity.tags.is_empty() || !entity.properties.is_empty() {
                return Some(None);
            }
            // place of the entity below the prefab root
            let mut place = transform_of(&entity.transform);
            let (mut parent, mut depth) = (entity.parent, 0);
            while let Some(above) = parent
                .and_then(|parent| entities.iter().find(|other| other.id == parent))
                .filter(|_| depth < 64)
            {
                place = transform_of(&above.transform) * place;
                parent = above.parent;
                depth += 1;
            }
            for component in &entity.components {
                let ComponentDef::Model(model) = component else {
                    return Some(None);
                };
                let Some(scene) = prefab.deps.scenes.get(&(model.source.clone(), model.scene))
                else {
                    return Some(None);
                };
                let Some(scene) = self.model(scene)? else {
                    return Some(None);
                };
                parts.extend(
                    scene
                        .into_iter()
                        .map(|(mesh, material, local)| (mesh, material, place * local)),
                );
            }
        }
        Some((!parts.is_empty()).then_some(parts))
    }

    /// A source that failed to load is spawned as it is, others are waited for.
    fn gone(&self, id: UntypedAssetId) -> Option<Option<Vec<FlatPart>>> {
        let loading = matches!(self.server.get_load_state(id), Some(LoadState::Loading));
        (!loading).then_some(None)
    }
}

/// The meshes of a scene, if it holds nothing that needs the scene itself.
fn flat_scene(world: &World) -> Option<Vec<FlatPart>> {
    fn any<C: Component>(world: &World) -> bool {
        world
            .try_query::<&C>()
            .is_some_and(|mut query| query.iter(world).next().is_some())
    }
    if any::<SkinnedMesh>(world)
        || any::<MorphWeights>(world)
        || any::<MeshMorphWeights>(world)
        || any::<PointLight>(world)
        || any::<SpotLight>(world)
        || any::<DirectionalLight>(world)
        || any::<Camera>(world)
    {
        return None;
    }
    let mut meshes =
        world.try_query::<(Entity, &Mesh3d, Option<&MeshMaterial3d<StandardMaterial>>)>()?;
    let mut places = world.try_query::<(&Transform, Option<&ChildOf>)>()?;
    let mut parts = Vec::new();
    for (entity, mesh, material) in meshes.iter(world) {
        let material = material?;
        let mut place = Transform::IDENTITY;
        let (mut at, mut depth) = (Some(entity), 0);
        while let Some((transform, parent)) = at.and_then(|at| places.get(world, at).ok()) {
            place = *transform * place;
            at = parent.map(ChildOf::parent).filter(|_| depth < 64);
            depth += 1;
        }
        parts.push((mesh.0.clone(), material.0.clone(), place));
    }
    (!parts.is_empty()).then_some(parts)
}

/// Height and normal of a tile at a position measured from its corner, holes ignored.
fn surface(layout: TileLayout, tile: &TerrainTile, position: Vec2) -> (f32, Vec3) {
    let cells = layout.cells as i32;
    let local = position / layout.cell_size();
    let cell = local
        .floor()
        .as_ivec2()
        .clamp(IVec2::ZERO, IVec2::splat(cells - 1));
    let f = (local - cell.as_vec2()).clamp(Vec2::ZERO, Vec2::ONE);
    let at = |x: i32, z: i32| tile.heights[(cell.x + x + (cell.y + z) * (cells + 1)) as usize];
    let (h00, h10, h01, h11) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
    let size = layout.cell_size();
    // same split as the mesh and the collider
    if f.x + f.y <= 1.0 {
        (
            h00 + f.x * (h10 - h00) + f.y * (h01 - h00),
            Vec3::new(h00 - h10, size, h00 - h01).normalize(),
        )
    } else {
        (
            h11 + (1.0 - f.x) * (h01 - h11) + (1.0 - f.y) * (h10 - h11),
            Vec3::new(h01 - h11, size, h10 - h11).normalize(),
        )
    }
}

/// Brings the scattered objects of a tile in line with its data.
fn place_scatter(
    commands: &mut Commands,
    layout: TileLayout,
    tile: &TerrainTile,
    state: &mut TileState,
    kinds: &[ScatterLook],
    rebuild: bool,
    holders: &mut Query<&mut TerrainScatter>,
) {
    if rebuild {
        for holder in state.holders.drain(..).flatten() {
            commands.entity(holder).try_despawn();
        }
    }
    state.holders.resize(kinds.len(), None);
    state.placed.clone_from(&tile.instances);
    let half = layout.tile_size * 0.5;
    let mut wanted: Vec<Vec<Transform>> = vec![Vec::new(); kinds.len()];
    for instance in &tile.instances {
        let kind = usize::from(instance.kind);
        let Some(look) = kinds
            .get(kind)
            .filter(|look| look.source != ScatterSource::Missing)
        else {
            continue;
        };
        let (height, normal) = surface(layout, tile, Vec2::new(instance.x, instance.z));
        let lean = Quat::IDENTITY.slerp(
            Quat::from_rotation_arc(Vec3::Y, normal),
            look.align_to_normal,
        );
        wanted[kind].push(Transform {
            translation: Vec3::new(instance.x - half, height, instance.z - half),
            rotation: lean * Quat::from_rotation_y(instance.yaw),
            scale: Vec3::splat(instance.scale),
        });
    }
    for (kind, objects) in wanted.into_iter().enumerate() {
        if objects.is_empty() {
            if let Some(holder) = state.holders[kind].take() {
                commands.entity(holder).try_despawn();
            }
            continue;
        }
        let known = state.holders[kind].and_then(|holder| holders.get_mut(holder).ok());
        if let Some(mut scatter) = known {
            if scatter.objects == objects {
                continue;
            }
            // objects of a kind are all alike, so the spawned ones only move
            let scatter = &mut *scatter;
            let kept = scatter.live.len().min(objects.len());
            for entity in scatter.live.drain(kept..) {
                commands.entity(entity).try_despawn();
            }
            for (index, entity) in scatter.live.iter().enumerate() {
                if scatter.objects[index] != objects[index] {
                    let transform = scatter
                        .flat
                        .as_ref()
                        .map_or(objects[index], |flat| flat.root(objects[index]));
                    commands.entity(*entity).insert(transform);
                }
            }
            scatter.objects = objects;
            continue;
        }
        if let Some(stale) = state.holders[kind].take() {
            commands.entity(stale).try_despawn();
        }
        let look = &kinds[kind];
        let holder = commands
            .spawn((
                TerrainScatter {
                    kind: kind as u16,
                    cull_distance: look.cull_distance,
                    reach: layout.tile_size * std::f32::consts::FRAC_1_SQRT_2,
                    source: look.source.clone(),
                    objects,
                    live: Vec::new(),
                    flat: None,
                },
                ChildOf(state.entity),
            ))
            .id();
        state.holders[kind] = Some(holder);
    }
}

fn despawn_tiles(
    remove: On<Remove<MgeTerrain>>,
    mut terrains: Query<&mut TerrainTiles>,
    mut commands: Commands,
) {
    let Ok(mut state) = terrains.get_mut(remove.entity) else {
        return;
    };
    for (_, tile) in state.tiles.drain() {
        commands.entity(tile.entity).try_despawn();
    }
    state.layout = None;
}

fn lod_range(layout: TileLayout, lod: usize, lods: usize) -> Option<VisibilityRange> {
    if lods < 2 {
        return None;
    }
    let margin = layout.tile_size * 0.5;
    let edge = |index: usize| {
        let start = layout.tile_size * 4.0 * (1 << index) as f32;
        start..start + margin
    };
    Some(VisibilityRange {
        start_margin: if lod == 0 { 0.0..0.0 } else { edge(lod - 1) },
        end_margin: if lod + 1 == lods {
            f32::MAX..f32::MAX
        } else {
            edge(lod)
        },
        use_aabb: false,
    })
}

pub(crate) fn sync_terrain(
    mut commands: Commands,
    mut events: MessageReader<AssetEvent<MgeTerrainTile>>,
    assets: Res<Assets<MgeTerrainTile>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut terrains: Query<(Entity, Ref<MgeTerrain>, &mut TerrainTiles)>,
    draft: Res<TerrainDraft>,
    mut holders: Query<&mut TerrainScatter>,
) {
    let draft = draft.0;
    let changed: HashSet<AssetId<MgeTerrainTile>> = events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Added { id }
            | AssetEvent::Modified { id }
            | AssetEvent::LoadedWithDependencies { id } => Some(*id),
            _ => None,
        })
        .collect();
    for (root, terrain, mut state) in &mut terrains {
        // tiles that failed to load or do not fit must not keep this running every frame
        let waiting = terrain.tiles.len() != state.tiles.len()
            && terrain.tiles.iter().any(|(coord, handle)| {
                !state.tiles.contains_key(coord)
                    && !state.unfit.contains(coord)
                    && assets.contains(handle)
            });
        let settle = !draft && !state.late.is_empty();
        if !terrain.is_changed() && !waiting && !settle && changed.is_empty() {
            continue;
        }
        let layout = terrain.layout();
        if state.layout != Some(layout) {
            for (_, tile) in state.tiles.drain() {
                commands.entity(tile.entity).try_despawn();
            }
            state.layout = Some(layout);
            state.unfit.clear();
            state.late.clear();
        }
        if terrain.is_changed() {
            state.unfit.clear();
        }
        let lods: Vec<u32> = (0..TERRAIN_LODS as u32)
            .map(|lod| layout.stride(lod))
            .enumerate()
            .take_while(|(lod, stride)| *lod == 0 || *stride > 1)
            .map(|(_, stride)| stride)
            .collect();

        // tiles whose own data changed, their neighbours only need new normals
        let mut own: HashSet<IVec2> = HashSet::default();
        // tiles a draft changed, only their own meshes follow for now
        let mut quick: HashSet<IVec2> = HashSet::default();
        let gone: Vec<IVec2> = state
            .tiles
            .iter()
            .filter(|(coord, tile)| {
                terrain.tiles.get(*coord).map(|handle| handle.id()) != Some(tile.asset)
            })
            .map(|(coord, _)| *coord)
            .collect();
        for coord in gone {
            if let Some(tile) = state.tiles.remove(&coord) {
                commands.entity(tile.entity).try_despawn();
            }
            own.insert(coord);
        }
        for (coord, handle) in &terrain.tiles {
            let Some(asset) = assets.get(handle) else {
                continue;
            };
            if !asset.tile.fits(layout.cells) {
                if !state.tiles.contains_key(coord) && changed.contains(&handle.id()) {
                    warn!("terrain tile {coord} does not match the terrain's resolution");
                }
                state.unfit.insert(*coord);
                continue;
            }
            state.unfit.remove(coord);
            if let Some(tile) = state.tiles.get(coord) {
                let touched = changed.contains(&handle.id());
                if touched && draft {
                    quick.insert(*coord);
                } else if touched || (settle && state.late.contains(coord)) {
                    own.insert(*coord);
                    commands.entity(tile.entity).insert(MgeTerrainCollider {
                        tile: handle.clone(),
                        layout,
                    });
                }
                continue;
            }
            let entity = commands
                .spawn((
                    Name::new(format!("terrain {} {}", coord.x, coord.y)),
                    TerrainTileEntity {
                        terrain: root,
                        coord: *coord,
                    },
                    Transform::from_translation(layout.center(*coord)),
                    MgeTerrainCollider {
                        tile: handle.clone(),
                        layout,
                    },
                    ChildOf(root),
                ))
                .id();
            let tile_meshes: Vec<Handle<Mesh>> = lods
                .iter()
                .enumerate()
                .map(|(lod, _)| {
                    let mesh = meshes.reserve_handle();
                    let surface = (Mesh3d(mesh.clone()), TerrainSurface { terrain: root });
                    let mut target = if lod == 0 {
                        commands.entity(entity)
                    } else {
                        commands.spawn((
                            Transform::default(),
                            Visibility::default(),
                            ChildOf(entity),
                        ))
                    };
                    target.insert(surface);
                    if let Some(range) = lod_range(layout, lod, lods.len()) {
                        target.insert(range);
                    }
                    mesh
                })
                .collect();
            state.tiles.insert(
                *coord,
                TileState {
                    entity,
                    asset: handle.id(),
                    meshes: tile_meshes,
                    holders: Vec::new(),
                    placed: Vec::new(),
                },
            );
            own.insert(*coord);
        }

        if !draft {
            state.late.clear();
        }
        let mut dirty = own.clone();
        dirty.extend(quick.iter().copied());
        state.late.extend(quick.iter().copied());
        // normals only read the samples next to an edge, corners never matter
        for coord in &own {
            for offset in [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y] {
                dirty.insert(*coord + offset);
            }
        }
        let tile_at = |coord: IVec2| -> Option<&TerrainTile> {
            let tile = &assets.get(terrain.tiles.get(&coord)?)?.tile;
            tile.fits(layout.cells).then_some(tile)
        };
        for coord in dirty {
            let (Some(tile_state), Some(tile)) = (state.tiles.get(&coord), tile_at(coord)) else {
                continue;
            };
            for (handle, stride) in tile_state.meshes.iter().zip(&lods) {
                let mesh = build_tile_mesh(layout, tile, |offset| tile_at(coord + offset), *stride);
                let _ = meshes.insert(handle.id(), mesh);
            }
        }

        let kinds: Vec<ScatterLook> = terrain
            .def
            .scatter
            .iter()
            .zip(&terrain.scatter)
            .map(|(kind, source)| ScatterLook {
                source: source.clone(),
                align_to_normal: kind.align_to_normal,
                cull_distance: kind.cull_distance,
            })
            .collect();
        let rebuild = state.kinds != kinds;
        // a draft leaves the objects alone unless the tool placed or removed some
        own.extend(quick.into_iter().filter(|coord| {
            match (state.tiles.get(coord), tile_at(*coord)) {
                (Some(tile_state), Some(tile)) => tile_state.placed != tile.instances,
                _ => false,
            }
        }));
        if !rebuild && own.is_empty() {
            continue;
        }
        let state = &mut *state;
        state.kinds = kinds;
        let coords: Vec<IVec2> = if rebuild {
            state.tiles.keys().copied().collect()
        } else {
            own.into_iter().collect()
        };
        for coord in coords {
            if let (Some(tile_state), Some(tile)) = (state.tiles.get_mut(&coord), tile_at(coord)) {
                place_scatter(
                    &mut commands,
                    layout,
                    tile,
                    tile_state,
                    &state.kinds,
                    rebuild,
                    &mut holders,
                );
            }
        }
    }
}

/// Queries the terrain of every spawned map, in world space.
#[derive(SystemParam)]
pub struct Terrain<'w, 's> {
    terrains: Query<'w, 's, (&'static MgeTerrain, &'static GlobalTransform)>,
    tiles: Res<'w, Assets<MgeTerrainTile>>,
}

impl Terrain<'_, '_> {
    /// Height and normal of one terrain at a position in its own space.
    fn sample(&self, terrain: &MgeTerrain, position: Vec2) -> Option<(f32, Vec3)> {
        let layout = terrain.layout();
        let coord = (position / layout.tile_size).floor().as_ivec2();
        let tile = &self.tiles.get(terrain.tiles.get(&coord)?)?.tile;
        if !tile.fits(layout.cells) {
            return None;
        }
        let cells = layout.cells as i32;
        let local = position - coord.as_vec2() * layout.tile_size;
        let cell = (local / layout.cell_size())
            .floor()
            .as_ivec2()
            .clamp(IVec2::ZERO, IVec2::splat(cells - 1));
        if tile.is_hole((cell.x + cell.y * cells) as usize) {
            return None;
        }
        Some(surface(layout, tile, local))
    }

    fn hit(&self, x: f32, z: f32) -> Option<(f32, Vec3)> {
        self.terrains
            .iter()
            .filter_map(|(terrain, transform)| {
                let offset = transform.translation();
                let (height, normal) =
                    self.sample(terrain, Vec2::new(x - offset.x, z - offset.z))?;
                Some((height + offset.y, normal))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Height of the ground at a world position, `None` over holes and outside of every tile.
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        self.hit(x, z).map(|(height, _)| height)
    }

    /// Normal of the ground at a world position.
    pub fn normal_at(&self, x: f32, z: f32) -> Option<Vec3> {
        self.hit(x, z).map(|(_, normal)| normal)
    }

    /// First point where a ray hits the ground from above.
    pub fn raycast(&self, origin: Vec3, direction: Dir3, max_distance: f32) -> Option<Vec3> {
        let step = self
            .terrains
            .iter()
            .map(|(terrain, _)| terrain.layout().cell_size() * 0.5)
            .reduce(f32::min)?;
        march(
            |point| {
                self.height_at(point.x, point.z)
                    .map(|height| point.y - height)
            },
            origin,
            *direction,
            step,
            max_distance,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_static_scene_is_flattened_and_a_skinned_one_is_not() {
        let mut world = World::new();
        let root = world.spawn(Transform::from_xyz(1.0, 0.0, 0.0)).id();
        world.spawn((
            Mesh3d(Handle::default()),
            MeshMaterial3d::<StandardMaterial>(Handle::default()),
            Transform::from_xyz(0.0, 2.0, 0.0),
            ChildOf(root),
        ));
        let parts = flat_scene(&world).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].2.translation, Vec3::new(1.0, 2.0, 0.0));
        let flat = Flat::Parts(parts);
        assert_eq!(
            flat.root(Transform::from_xyz(0.0, 0.0, 5.0)).translation,
            Vec3::new(1.0, 2.0, 5.0)
        );

        world.spawn(PointLight::default());
        assert!(flat_scene(&world).is_none());
    }
}
