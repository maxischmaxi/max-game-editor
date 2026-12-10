//! Keeps the tile entities of a spawned terrain in line with its tile assets.

use std::sync::Arc;

use bevy::asset::{AssetId, AssetPath, LoadState, RenderAssetUsages, UntypedAssetId};
use bevy::camera::visibility::VisibilityRange;
use bevy::ecs::system::SystemParam;
use bevy::mesh::morph::{MeshMorphWeights, MorphWeights};
use bevy::mesh::skinning::SkinnedMesh;
use bevy::mesh::{Indices, MeshVertexAttributeId, PrimitiveTopology};
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, ComputeTaskPool, Task, block_on, futures_lite::future};
use bevy::world_serialization::{WorldAsset, WorldAssetRoot};
use mge_format::{
    AssetRef, ComponentDef, LodAssetDef, LodLevelDef, ScatterInstance, TerrainDef, TerrainTile,
};

use super::field::march;
use super::material::TerrainLook;
use super::mesh::{TileLayout, build_tile_mesh};
use crate::assets::{Deps, MgeMaterial, MgePrefab, MgeTerrainTile};
use crate::components::{MapGrounded, MapReady, PrefabRoot};
use crate::lod::{
    Generated, LodMeshCache, LodSettings, MgeLod, MgeLodMeshes, ModelLod, NEVER, Shown, Stale,
    generated, largest_scale, level_data, level_mesh, plan, quantize,
};
use crate::spawn::transform_of;
use crate::stream::StreamAnchor;
use crate::wind::{self, WindMaterial, Winds};
use mge_format::LodSource;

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
    /// Files of the tiles of a terrain that loads by distance: `tiles` then
    /// holds the ones near a [`StreamAnchor`] only, or near a camera if there is none.
    pub paths: HashMap<IVec2, AssetPath<'static>>,
    /// Material of every layer, in the order of `def.layers`.
    pub materials: Vec<Option<Handle<MgeMaterial>>>,
    /// What every scatter kind spawns, in the order of `def.scatter`.
    pub scatter: Vec<ScatterSource>,
    /// Detail levels of every scatter kind, in the order of `def.scatter`.
    pub lods: Vec<Option<Handle<MgeLod>>>,
    /// What every ground cover grows instead of blades, in the order of `def.cover`.
    pub cover: Vec<ScatterSource>,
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
        let source = |source: &Option<AssetRef>| {
            let Some(source) = source else {
                return ScatterSource::Missing;
            };
            if let Some(prefab) = deps.prefabs.get(source) {
                ScatterSource::Prefab(prefab.clone())
            } else if let Some(scene) = deps.scenes.get(&(source.clone(), 0)) {
                ScatterSource::Model(scene.clone())
            } else {
                ScatterSource::Missing
            }
        };
        let scatter = def
            .scatter
            .iter()
            .map(|kind| source(&kind.source))
            .collect();
        let cover = def
            .cover
            .iter()
            .map(|cover| source(&cover.source))
            .collect();
        let lods = def
            .scatter
            .iter()
            .map(|kind| deps.lods.get(kind.lod.as_ref()?).cloned())
            .collect();
        Self {
            def: def.clone(),
            tiles: deps.tiles.clone(),
            paths: if def.load_distance > 0.0 {
                deps.tile_paths.clone()
            } else {
                HashMap::default()
            },
            materials,
            scatter,
            lods,
            cover,
        }
    }

    pub fn layout(&self) -> TileLayout {
        TileLayout::of(&self.def)
    }

    /// Whether the tiles come and go by distance.
    pub fn streams(&self) -> bool {
        !self.paths.is_empty()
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
    /// Meshes that threads are building, by tile.
    building: HashMap<IVec2, Task<Vec<Mesh>>>,
    /// Tiles were taken up or let go by distance since the last look.
    streamed: bool,
}

/// Up to this many changed tiles get their meshes within the frame, so a brush shows at once.
const INLINE_TILES: usize = 4;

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
    lod: Option<Handle<MgeLod>>,
    align_to_normal: f32,
    cull_distance: f32,
    sway: f32,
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
    /// Whether meshes of tiles are still being built.
    pub fn is_building(&self) -> bool {
        !self.building.is_empty()
    }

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
    /// How much the wind moves the objects, zero leaves them stiff.
    sway: f32,
    /// Where the objects of every group stand and end along their up axis,
    /// none for a group that is not known. Found once the source is flattened.
    stands: Option<Vec<Option<(f32, f32)>>>,
    source: ScatterSource,
    /// Where every object stands, local to the holder.
    objects: Vec<Transform>,
    /// The spawned objects of a source that is not flattened, in the order of `objects`.
    live: Vec<Entity>,
    /// How an object is spawned, known once the source is loaded.
    flat: Option<Flat>,
    /// Detail levels of the source.
    lod: Option<Handle<MgeLod>>,
    /// What is spawned of every group of a flattened source.
    groups: Vec<Spawned>,
    /// Distance of the nearest and the furthest camera when the levels were picked.
    band_at: Option<(f32, f32)>,
    /// Smallest and largest scale of an object.
    sizes: Option<(f32, f32)>,
    /// Entities that draw all objects at once, one per material.
    merged: Vec<Entity>,
    /// The objects changed since they were merged.
    merged_stale: bool,
    /// Merging the objects failed or is too much for one mesh.
    unmergeable: bool,
    /// Nothing is left to do until the objects, the settings or the distance change.
    done: bool,
}

/// What is spawned of one group of a flattened source.
#[derive(Debug, Clone, Default)]
struct Spawned {
    /// Levels that are drawn, one bit per level.
    band: u16,
    /// Levels whose entities stay around, the drawn ones and those next to them.
    keep: u16,
    /// Only the coarsest level can be seen from anywhere near.
    far: bool,
    /// More than one level is drawn, so every mesh needs its range.
    ranged: bool,
    crowds: Vec<Option<Crowd>>,
}

/// The meshes of one detail level of every object of a holder.
#[derive(Debug, Clone)]
struct Crowd {
    /// Parent of the meshes, hiding it hides the level.
    entity: Entity,
    /// Object after object, one entity per mesh of the level.
    pieces: Vec<Entity>,
    /// Objects that have their meshes.
    spawned: usize,
    /// Objects whose meshes have the range of the current band.
    tuned: usize,
    hidden: bool,
}

impl TerrainScatter {
    /// Objects of the holder, spawned or not.
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    fn new(kind: u16, look: &ScatterLook, reach: f32, objects: Vec<Transform>) -> Self {
        Self {
            kind,
            cull_distance: look.cull_distance,
            reach,
            sway: if look.sway.is_finite() {
                look.sway.max(0.0)
            } else {
                0.0
            },
            stands: None,
            source: look.source.clone(),
            objects,
            live: Vec::new(),
            flat: None,
            lod: look.lod.clone(),
            groups: Vec::new(),
            band_at: None,
            sizes: None,
            merged: Vec::new(),
            merged_stale: false,
            unmergeable: false,
            done: false,
        }
    }

    fn sizes(&mut self) -> (f32, f32) {
        *self.sizes.get_or_insert_with(|| {
            self.objects
                .iter()
                .map(|object| object.scale.max_element())
                .fold((f32::MAX, 0.0f32), |(small, large), scale| {
                    (small.min(scale), large.max(scale))
                })
        })
    }

    /// Whether the distance to a camera changes what is drawn.
    fn leveled(&self) -> bool {
        matches!(&self.flat, Some(Flat::Groups(groups)) if groups.iter().any(|group| group.lod.is_some()))
    }

    /// Despawns every object.
    fn clear(&mut self, commands: &mut Commands) {
        let crowds = self
            .groups
            .drain(..)
            .flat_map(|group| group.crowds)
            .flatten()
            .map(|crowd| crowd.entity);
        for entity in self
            .live
            .drain(..)
            .chain(self.merged.drain(..))
            .chain(crowds)
        {
            commands.entity(entity).try_despawn();
        }
        self.band_at = None;
        self.merged_stale = false;
        self.done = false;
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
                stream_tiles
                    .after(TransformSystems::Propagate)
                    .before(sync_terrain),
                sync_terrain,
                stream_scatter
                    .after(sync_terrain)
                    .after(crate::lod::refresh)
                    .after(TransformSystems::Propagate)
                    .run_if(any_with_component::<TerrainScatter>),
            ),
        )
        .add_observer(despawn_tiles)
        .add_observer(await_ground)
        .add_systems(
            PostUpdate,
            ground_maps
                .after(sync_terrain)
                .run_if(any_with_component::<Ungrounded>),
        );
}

/// A map that was spawned and has no ground yet, with how many frames in a
/// row it looked complete.
#[derive(Component, Debug, Default)]
struct Ungrounded(u8);

fn await_ground(ready: On<MapReady>, mut commands: Commands) {
    if let Ok(mut root) = commands.get_entity(ready.entity) {
        root.insert(Ungrounded::default());
    }
}

/// Tells [`MapGrounded`] once the tiles around the eyes stand. A second
/// frame lets the colliders asked for in the first one be built.
fn ground_maps(
    anchors: Query<&GlobalTransform, With<StreamAnchor>>,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    mut maps: Query<(
        Entity,
        &mut Ungrounded,
        Option<(&MgeTerrain, &TerrainTiles, &GlobalTransform)>,
    )>,
    mut commands: Commands,
) {
    let eyes = eyes(&anchors, &cameras);
    for (root, mut ungrounded, terrain) in &mut maps {
        let stands = match terrain {
            Some((terrain, state, place)) if terrain.streams() && !eyes.is_empty() => {
                let near = near_tiles(terrain, place, &eyes);
                (terrain.paths.keys())
                    .filter(|coord| near(**coord) <= terrain.def.load_distance)
                    .all(|coord| state.tiles.contains_key(coord) || state.unfit.contains(coord))
            }
            _ => true,
        };
        if !stands {
            ungrounded.0 = 0;
            continue;
        }
        ungrounded.0 += 1;
        if ungrounded.0 >= 2 {
            commands.entity(root).remove::<Ungrounded>();
            commands.trigger(MapGrounded { entity: root });
        }
    }
}

/// Objects a frame may spawn, so walking into a dense area does not stall.
const SCATTER_BUDGET: usize = 256;

/// How far a camera moves before the holders are looked at again.
const SCATTER_STEP: f32 = 0.5;

/// Vertices a frame may merge, so a view full of far tiles does not stall.
const MERGE_BUDGET: usize = 262_144;

/// Most vertices the merged objects of one holder may have, more stay single objects.
const MERGE_VERTICES: usize = 65_536;

/// Objects a frame may give other ranges.
const TUNE_BUDGET: usize = 2048;

type Plans = HashMap<(PlanKey, u32), Vec<Shown>>;

/// What [`stream_scatter`] remembers between frames.
#[derive(Default)]
struct Streaming {
    known: HashMap<(UntypedAssetId, Option<AssetId<MgeLod>>), Flat>,
    /// Levels of a model at a size, shared by every object of that size.
    plans: Plans,
    /// Readable vertices of the meshes that were merged, none if they cannot be.
    data: HashMap<AssetId<Mesh>, Option<Mesh>>,
    /// Lowest and highest corner of the meshes whose objects sway.
    bounds: HashMap<AssetId<Mesh>, Option<(Vec3, Vec3)>>,
    /// Where the cameras were when the holders were looked at last.
    cameras: Vec<Vec3>,
    /// A holder still waits for its source, its place or the budget.
    pending: bool,
}

#[allow(clippy::too_many_arguments)]
fn stream_scatter(
    mut commands: Commands,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    mut holders: Query<(Entity, &mut TerrainScatter, Ref<GlobalTransform>)>,
    mut sources: FlatSources,
    mut winds: Winds,
    settings: Res<LodSettings>,
    mut lod_changes: MessageReader<AssetEvent<MgeLod>>,
    mut mesh_changes: MessageReader<AssetEvent<MgeLodMeshes>>,
    mut state: Local<Streaming>,
) {
    let state = &mut *state;
    let reloaded = lod_changes
        .read()
        .any(|event| matches!(event, AssetEvent::Modified { .. }))
        | mesh_changes
            .read()
            .any(|event| matches!(event, AssetEvent::Modified { .. }));
    let moved = cameras.iter().count() != state.cameras.len()
        || cameras.iter().zip(&state.cameras).any(|(camera, seen)| {
            camera.translation().distance_squared(*seen) > SCATTER_STEP * SCATTER_STEP
        });
    let retuned = settings.is_changed() && !settings.is_added();
    // nothing a holder depends on changed
    // reading leaves the change ticks alone
    let touched = holders
        .iter_mut()
        .any(|(_, scatter, transform)| scatter.is_changed() || transform.is_changed());
    if !(moved || reloaded || retuned || state.pending || sources.changed() || touched) {
        return;
    }
    if moved {
        state.cameras.clear();
        state
            .cameras
            .extend(cameras.iter().map(GlobalTransform::translation));
    }
    // a reloaded source may flatten differently
    if sources.changed() || reloaded {
        state.known.clear();
        state.data.clear();
        state.bounds.clear();
    }
    if reloaded || retuned || sources.changed() {
        state.plans.clear();
    }
    // the distance a model is hidden at does not count for scattered objects
    let tuning = LodSettings {
        cull: false,
        ..settings.clone()
    };
    let seen = !state.cameras.is_empty();
    state.pending = false;
    let mut budget = SCATTER_BUDGET;
    let mut tunes = TUNE_BUDGET;
    let mut merges = MERGE_BUDGET;
    let by_distance = seen && tuning.merge_scatter && tuning.merge_distance > 0.0;
    for (holder, mut scatter, transform) in &mut holders {
        // what happens here is no change others have to follow
        let scatter = scatter.bypass_change_detection();
        let leveled = scatter.leveled();
        if reloaded && (scatter.lod.is_some() || leveled) {
            scatter.clear(&mut commands);
            scatter.flat = None;
            scatter.stands = None;
            scatter.unmergeable = false;
        }
        // what is drawn depends on how far away the cameras are
        let banded = leveled || (by_distance && matches!(scatter.flat, Some(Flat::Groups(_))));
        if retuned && banded {
            scatter.done = false;
            // the merged mesh may be made of another level now
            scatter.merged_stale = !scatter.merged.is_empty();
        }
        let culled = scatter.cull_distance > 0.0 && seen;
        if scatter.done && !culled && !banded {
            continue;
        }
        // a new holder has no place in the world yet
        if transform.is_added() && seen {
            state.pending = true;
            continue;
        }
        let place = transform.translation();
        let (nearest, furthest) = state
            .cameras
            .iter()
            .map(|camera| camera.distance(place))
            .fold((f32::MAX, 0.0f32), |(near, far), distance| {
                (near.min(distance), far.max(distance))
            });
        if culled {
            let limit = scatter.cull_distance + scatter.reach;
            if nearest > limit * 1.1 + 4.0 {
                scatter.clear(&mut commands);
                continue;
            }
            if nearest > limit {
                continue;
            }
        }
        if scatter.flat.is_none() {
            scatter.flat = sources.flatten(&scatter.source, scatter.lod.as_ref(), &mut state.known);
        }
        let size = largest_scale(&transform) * tuning.bias;
        let (small, large) = scatter.sizes();
        if scatter.sway > 0.0
            && scatter.stands.is_none()
            && let Some(Flat::Groups(groups)) = &scatter.flat
        {
            scatter.stands = Some(sources.stands(groups, &mut state.bounds));
        }
        let TerrainScatter {
            reach,
            sway,
            stands,
            source,
            objects,
            live,
            flat: Some(flat),
            lod: follows,
            groups: spawned,
            band_at,
            merged,
            merged_stale,
            unmergeable,
            done,
            ..
        } = scatter
        else {
            // the source is still loading
            state.pending = true;
            continue;
        };
        let groups = match &*flat {
            Flat::Groups(groups) => groups,
            Flat::Whole => {
                let from = live.len();
                let count = (objects.len() - from).min(budget);
                budget -= count;
                for transform in &objects[from..from + count] {
                    let mut object =
                        commands.spawn((*transform, Visibility::default(), ChildOf(holder)));
                    match &*source {
                        ScatterSource::Prefab(prefab) => {
                            object.insert(PrefabRoot(prefab.clone()));
                            // the pictures of the prefab take over from afar
                            if let Some(lod) = &*follows {
                                object.insert(ModelLod(lod.clone()));
                            }
                        }
                        ScatterSource::Model(model) => {
                            object.insert(WorldAssetRoot(model.clone()));
                            // objects that keep their scene switch levels on their own
                            if let Some(lod) = &*follows {
                                object.insert(ModelLod(lod.clone()));
                            }
                        }
                        ScatterSource::Missing => {}
                    }
                    live.push(object.id());
                }
                *done = live.len() == objects.len();
                state.pending |= !*done;
                continue;
            }
        };

        // picks the levels every group is drawn with
        let slack = *reach * BAND_SLACK;
        let settled = !retuned
            && spawned.len() == groups.len()
            && band_at.is_some_and(|(near, far)| {
                (nearest - near).abs() <= slack && (furthest - far).abs() <= slack
            });
        if settled && *done {
            continue;
        }
        if !settled {
            // objects that never get simpler are merged from a fixed distance on
            let beyond = (by_distance && nearest - *reach - slack > tuning.merge_distance)
                || (seen && groups.iter().any(|group| group.lod.is_some()));
            // what sways is drawn object by object, one mesh of all stands still
            let calm = *sway <= 0.0 || nearest - *reach - slack > wind::WIND_REACH;
            spawned.resize_with(groups.len(), Spawned::default);
            for (group, spawned) in groups.iter().zip(spawned.iter_mut()) {
                let lod = group
                    .lod
                    .as_ref()
                    .filter(|_| seen)
                    .and_then(|lod| lod.def(&sources.lods));
                let (band, keep, far) = match lod {
                    // without a camera everything keeps full detail
                    None => (1, 1, beyond),
                    Some((id, lod)) => {
                        let factors =
                            [small, large].map(|scale| quantize(size * group.scale * scale, None));
                        for factor in factors {
                            state
                                .plans
                                .entry((id, factor.to_bits()))
                                .or_insert_with(|| plan(lod, &tuning, factor, None));
                        }
                        let small = &state.plans[&(id, factors[0].to_bits())];
                        let large = &state.plans[&(id, factors[1].to_bits())];
                        let levels = group.levels.len().min(16);
                        let mask = ((1u32 << levels) - 1) as u16;
                        let pick = |margin: f32| {
                            (band_mask(small, large, nearest - margin, furthest + margin) & mask)
                                .max(1)
                        };
                        let band = pick(*reach + slack);
                        let keep = band | pick(*reach * 2.0 + slack);
                        let last = (0..levels)
                            .rev()
                            .find(|&level| {
                                !matches!(
                                    (small.get(level), large.get(level)),
                                    (Some(Shown::Never) | None, Some(Shown::Never) | None)
                                )
                            })
                            .unwrap_or(0);
                        match last {
                            0 => (band, keep, beyond),
                            _ => (band, keep, keep == 1 << last),
                        }
                    }
                };
                let ranged = band.count_ones() > 1;
                if ranged != spawned.ranged || (retuned && ranged) {
                    for crowd in spawned.crowds.iter_mut().flatten() {
                        crowd.tuned = 0;
                    }
                }
                (spawned.band, spawned.keep, spawned.far, spawned.ranged) =
                    (band, keep, far && calm, ranged);
            }
            *band_at = Some((nearest, furthest));
            *done = false;
        }

        // far away all objects are one mesh
        let merge = tuning.merge_scatter
            && seen
            && !*unmergeable
            && spawned.iter().all(|spawned| spawned.far);
        if merge {
            let finish = |commands: &mut Commands, spawned: &mut Vec<Spawned>| {
                let crowds = spawned.iter_mut().flat_map(|group| group.crowds.drain(..));
                for crowd in crowds.flatten() {
                    commands.entity(crowd.entity).try_despawn();
                }
            };
            if !merged.is_empty() && !*merged_stale {
                finish(&mut commands, spawned);
                *done = true;
                continue;
            }
            if merges == 0 {
                state.pending = true;
                continue;
            }
            match sources.merge(groups, spawned, objects, &mut state.data) {
                Some((vertices, built)) => {
                    merges = merges.saturating_sub(vertices);
                    for entity in merged.drain(..) {
                        commands.entity(entity).try_despawn();
                    }
                    merged.extend(built.into_iter().map(|(mesh, material)| {
                        commands
                            .spawn((
                                Mesh3d(mesh),
                                MeshMaterial3d(material),
                                Transform::IDENTITY,
                                Visibility::default(),
                                ChildOf(holder),
                            ))
                            .id()
                    }));
                    finish(&mut commands, spawned);
                    *merged_stale = false;
                    *done = true;
                    continue;
                }
                None => *unmergeable = true,
            }
        }

        let count = objects.len();
        let (mut ready, mut tuned) = (true, true);
        for (index, (group, spawned)) in groups.iter().zip(spawned.iter_mut()).enumerate() {
            let lod = group
                .lod
                .as_ref()
                .filter(|_| spawned.ranged)
                .and_then(|lod| lod.def(&sources.lods));
            let scale = size * group.scale;
            let stand = (stands.as_ref())
                .and_then(|stands| *stands.get(index)?)
                .filter(|_| *sway > 0.0);
            spawned.crowds.resize(group.levels.len(), None);
            let covered = !merged.is_empty()
                || spawned
                    .crowds
                    .iter()
                    .flatten()
                    .any(|crowd| !crowd.hidden && crowd.spawned > 0);
            let mut full = true;
            for (level, parts) in group.levels.iter().enumerate().take(16) {
                if spawned.band & (1 << level) == 0 {
                    continue;
                }
                // a level that takes over stays hidden until it is all there
                let crowd = spawned.crowds[level].get_or_insert_with(|| Crowd {
                    entity: commands
                        .spawn((
                            Transform::IDENTITY,
                            match covered {
                                true => Visibility::Hidden,
                                false => Visibility::Inherited,
                            },
                            ChildOf(holder),
                        ))
                        .id(),
                    pieces: Vec::new(),
                    spawned: 0,
                    tuned: 0,
                    hidden: covered,
                });
                let from = crowd.spawned;
                let fresh = (count - from).min(budget);
                budget -= fresh;
                // the materials of the parts as they sway
                let windy: Vec<Option<Handle<WindMaterial>>> = match stand.filter(|_| fresh > 0) {
                    Some((foot, top)) => parts
                        .iter()
                        .map(|(_, material, local)| {
                            winds.material(material, wind::plane(local, foot, top), *sway)
                        })
                        .collect(),
                    None => Vec::new(),
                };
                for object in &objects[from..from + fresh] {
                    let range = range_of(
                        &mut state.plans,
                        &tuning,
                        lod,
                        scale * object.scale.max_element(),
                        level,
                    );
                    for (part, (mesh, material, local)) in parts.iter().enumerate() {
                        let mut piece = commands.spawn((
                            Mesh3d(mesh.clone()),
                            *object * *local,
                            ChildOf(crowd.entity),
                        ));
                        match windy.get(part).cloned().flatten() {
                            Some(windy) => piece.insert(MeshMaterial3d(windy)),
                            None => piece.insert(MeshMaterial3d(material.clone())),
                        };
                        if let Some(range) = range.clone() {
                            piece.insert(range);
                        }
                        crowd.pieces.push(piece.id());
                    }
                }
                if crowd.tuned == from {
                    crowd.tuned += fresh;
                }
                crowd.spawned += fresh;
                if crowd.hidden {
                    tune(
                        &mut commands,
                        crowd,
                        parts.len(),
                        objects,
                        &mut tunes,
                        |object| range_of(&mut state.plans, &tuning, lod, scale * object, level),
                    );
                    if crowd.spawned == count && crowd.tuned == count {
                        commands
                            .entity(crowd.entity)
                            .try_insert(Visibility::Inherited);
                        crowd.hidden = false;
                    }
                }
                full &= !crowd.hidden && crowd.spawned == count;
            }
            ready &= full;
            if !full {
                continue;
            }
            // the band is all there, so the other levels can go
            for (level, slot) in spawned.crowds.iter_mut().enumerate() {
                let Some(crowd) = slot else {
                    continue;
                };
                let (drawn, kept) = (
                    spawned.band & (1 << level) != 0,
                    spawned.keep & (1 << level) != 0,
                );
                if drawn {
                    tune(
                        &mut commands,
                        crowd,
                        group.levels[level].len(),
                        objects,
                        &mut tunes,
                        |object| range_of(&mut state.plans, &tuning, lod, scale * object, level),
                    );
                    tuned &= crowd.tuned == count;
                } else if !kept {
                    commands.entity(crowd.entity).try_despawn();
                    *slot = None;
                } else if !crowd.hidden {
                    commands.entity(crowd.entity).try_insert(Visibility::Hidden);
                    crowd.hidden = true;
                }
            }
        }
        if ready {
            for entity in merged.drain(..) {
                commands.entity(entity).try_despawn();
            }
            *merged_stale = false;
        }
        *done = ready && tuned;
        state.pending |= !*done;
    }
}

/// Range of the meshes of one level of an object, none if it is always drawn.
fn range_of(
    plans: &mut Plans,
    tuning: &LodSettings,
    lod: Option<(PlanKey, &LodAssetDef)>,
    size: f32,
    level: usize,
) -> Option<VisibilityRange> {
    let (id, def) = lod?;
    let factor = quantize(size, None);
    let shown = plans
        .entry((id, factor.to_bits()))
        .or_insert_with(|| plan(def, tuning, factor, None));
    match shown.get(level)? {
        Shown::Always => None,
        Shown::Never => Some(NEVER),
        Shown::Within(start, end) => Some(VisibilityRange {
            start_margin: start.clone(),
            end_margin: end.clone(),
            use_aabb: false,
        }),
    }
}

/// Gives the spawned meshes of a crowd the range of the current band.
fn tune(
    commands: &mut Commands,
    crowd: &mut Crowd,
    parts: usize,
    objects: &[Transform],
    budget: &mut usize,
    mut range: impl FnMut(f32) -> Option<VisibilityRange>,
) {
    let from = crowd.tuned;
    let count = (crowd.spawned - from).min(*budget);
    *budget -= count;
    for (index, object) in objects.iter().enumerate().skip(from).take(count) {
        let range = range(object.scale.max_element());
        for piece in &crowd.pieces[index * parts..(index + 1) * parts] {
            let mut piece = commands.entity(*piece);
            match range.clone() {
                Some(range) => piece.try_insert(range),
                None => piece.try_remove::<VisibilityRange>(),
            };
        }
    }
    crowd.tuned += count;
}

/// Levels a group can have, one bit each in the bands.
const MAX_LEVELS: usize = 16;

/// Share of the reach of a holder its distance may change by before its levels are picked again.
const BAND_SLACK: f32 = 0.2;

/// The levels that can be seen between two distances, one bit per level.
///
/// `small` and `large` are the plans of the smallest and the largest object.
fn band_mask(small: &[Shown], large: &[Shown], nearest: f32, furthest: f32) -> u16 {
    let mut mask = 0;
    for (level, (small, large)) in small.iter().zip(large).enumerate().take(16) {
        let seen = match (small, large) {
            (Shown::Always, _) | (_, Shown::Always) => true,
            (Shown::Never, Shown::Never) => false,
            (Shown::Within(start, _), Shown::Within(_, end)) => {
                start.start <= furthest && end.end > nearest
            }
            (Shown::Within(start, end), Shown::Never)
            | (Shown::Never, Shown::Within(start, end)) => {
                start.start <= furthest && end.end > nearest
            }
        };
        if seen {
            mask |= 1 << level;
        }
    }
    // something is always drawn
    mask.max(1)
}

/// The meshes of a model, its lod and its place below the object.
type FlatModel = (Vec<FlatPart>, Option<Handle<MgeLod>>, Transform);

/// Names the levels a plan was made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PlanKey {
    Asset(AssetId<MgeLod>),
    /// Address of the levels of a prefab, they live as long as its groups are known.
    Own(usize),
}

/// The distances the levels of a group switch at.
#[derive(Debug, Clone)]
enum GroupLod {
    Asset(Handle<MgeLod>),
    /// Levels of several models put together, a prefab has no file for them.
    Own(Arc<LodAssetDef>),
}

impl GroupLod {
    fn def<'a>(&'a self, lods: &'a Assets<MgeLod>) -> Option<(PlanKey, &'a LodAssetDef)> {
        match self {
            Self::Asset(handle) => Some((PlanKey::Asset(handle.id()), &lods.get(handle)?.def)),
            Self::Own(def) => Some((PlanKey::Own(Arc::as_ptr(def) as usize), def)),
        }
    }
}

/// A mesh of a scatter source with its place below the object.
pub(crate) type FlatPart = (Handle<Mesh>, Handle<StandardMaterial>, Transform);

/// The static meshes of one model of a scatter source.
#[derive(Debug, Clone)]
struct FlatGroup {
    /// Meshes of every detail level, the original first.
    levels: Vec<Vec<FlatPart>>,
    /// Picks the level, none with a single one.
    lod: Option<GroupLod>,
    /// Scale of the model below its object.
    scale: f32,
}

/// How the objects of a scatter kind are spawned.
#[derive(Debug, Clone)]
enum Flat {
    /// The source needs its scene or prefab, one instance per object.
    Whole,
    /// Only static meshes, spawned directly so equal ones are drawn in batches.
    Groups(Vec<FlatGroup>),
}

/// A copy of a mesh that others can be merged into.
fn mergeable(mut mesh: Mesh) -> Option<Mesh> {
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return None;
    }
    let indices: Vec<u32> = match mesh.indices() {
        Some(indices) => indices.iter().map(|index| index as u32).collect(),
        None => (0..mesh.count_vertices() as u32).collect(),
    };
    mesh.insert_indices(Indices::U32(indices));
    Some(mesh)
}

#[derive(SystemParam)]
pub(crate) struct FlatSources<'w> {
    server: Res<'w, AssetServer>,
    /// Missing in apps without scenes.
    models: Option<Res<'w, Assets<WorldAsset>>>,
    prefabs: Res<'w, Assets<MgePrefab>>,
    lods: Res<'w, Assets<MgeLod>>,
    lod_meshes: Res<'w, Assets<MgeLodMeshes>>,
    /// Missing in apps that draw nothing.
    meshes: Option<ResMut<'w, Assets<Mesh>>>,
    cache: ResMut<'w, LodMeshCache>,
    settings: Res<'w, LodSettings>,
}

impl FlatSources<'_> {
    /// The meshes a ground cover grows: those of its model, or of every model
    /// of its prefab placed below it. Some(None) for a source that is not
    /// only static meshes, None while it loads.
    pub(crate) fn cover_parts(&self, source: &ScatterSource) -> Option<Option<Vec<FlatPart>>> {
        match source {
            ScatterSource::Missing => Some(None),
            ScatterSource::Model(model) => self.model(model),
            ScatterSource::Prefab(prefab) => Some(
                self.prefab(prefab)?
                    .map(|models| models.into_iter().flat_map(|(parts, _, _)| parts).collect()),
            ),
        }
    }

    /// The meshes there are, None in apps that draw nothing.
    pub(crate) fn meshes(&mut self) -> Option<&mut Assets<Mesh>> {
        self.meshes.as_deref_mut()
    }

    pub(crate) fn changed(&self) -> bool {
        self.prefabs.is_changed()
            || self
                .models
                .as_ref()
                .is_some_and(|models| models.is_changed())
    }

    /// None while the source is still loading.
    fn flatten(
        &mut self,
        source: &ScatterSource,
        lod: Option<&Handle<MgeLod>>,
        known: &mut HashMap<(UntypedAssetId, Option<AssetId<MgeLod>>), Flat>,
    ) -> Option<Flat> {
        let id = match source {
            ScatterSource::Missing => return Some(Flat::Whole),
            ScatterSource::Prefab(prefab) => prefab.id().untyped(),
            ScatterSource::Model(model) => model.id().untyped(),
        };
        let key = (id, lod.map(Handle::id));
        if let Some(flat) = known.get(&key) {
            return Some(flat.clone());
        }
        let models = match source {
            ScatterSource::Missing => None,
            ScatterSource::Model(model) => self
                .model(model)?
                .map(|parts| vec![(parts, lod.cloned(), Transform::IDENTITY)]),
            ScatterSource::Prefab(prefab) => self.prefab(prefab)?,
        };
        let flat = match models {
            None => Flat::Whole,
            Some(models) => {
                let mut groups = Vec::with_capacity(models.len());
                let prefab = matches!(source, ScatterSource::Prefab(_));
                for (parts, lod, place) in models {
                    // the levels of a prefab are its pictures, its models bring their own
                    let levels = match &lod {
                        Some(lod) => self.levels(parts, lod, place)?,
                        None => vec![parts],
                    };
                    groups.push(FlatGroup {
                        lod: lod.filter(|_| levels.len() > 1).map(GroupLod::Asset),
                        levels,
                        scale: place.scale.max_element(),
                    });
                }
                if let (true, Some(lod)) = (prefab, lod)
                    && let Some(group) = self.stand_in(&groups, lod)?
                {
                    groups = vec![group];
                }
                Flat::Groups(groups)
            }
        };
        known.insert(key, flat.clone());
        Some(flat)
    }

    /// The meshes of every detail level, none while one of them is still loading.
    ///
    /// `place` is where the model stands below its object.
    fn levels(
        &mut self,
        parts: Vec<FlatPart>,
        handle: &Handle<MgeLod>,
        place: Transform,
    ) -> Option<Vec<Vec<FlatPart>>> {
        let Some(lod) = self.lods.get(handle) else {
            let loading = matches!(
                self.server.get_load_state(handle.id()),
                Some(LoadState::Loading)
            );
            return (!loading).then_some(vec![parts]);
        };
        let name = || {
            self.server
                .get_path(handle.id())
                .map(|path| path.to_string())
                .unwrap_or_default()
        };
        let generated = match generated(lod, &self.lod_meshes, &self.server) {
            Generated::Waiting => return None,
            Generated::None => None,
            Generated::Ready(id, def) => Some((id, def)),
            Generated::OutOfDate => {
                warn!(
                    "the detail levels of {} are out of date, open it in the editor to rebuild them",
                    name()
                );
                return Some(vec![parts]);
            }
        };
        let mut levels = Vec::with_capacity(lod.def.levels.len() + 1);
        for (index, level) in lod.def.levels.iter().enumerate() {
            let level = match (&level.source, generated) {
                (LodSource::Model { .. }, _) => {
                    let flat = match lod.model(index) {
                        Some(model) => self.model(model)?,
                        None => None,
                    };
                    let Some(flat) = flat else {
                        warn!(
                            "a detail level of {} cannot be scattered, its objects keep full detail",
                            name()
                        );
                        return Some(vec![parts]);
                    };
                    flat.into_iter()
                        .map(|(mesh, material, local)| (mesh, material, place * local))
                        .collect()
                }
                (LodSource::Auto(_), Some(generated)) => {
                    let Some(meshes) = &mut self.meshes else {
                        return Some(vec![parts]);
                    };
                    let built: Result<Vec<FlatPart>, _> = parts
                        .iter()
                        .map(|(mesh, material, place)| {
                            let mesh = level_mesh(
                                &mut self.cache,
                                meshes,
                                &self.server,
                                self.settings.keep_mesh_data,
                                generated,
                                index,
                                mesh,
                            )?;
                            Ok::<_, Stale>((mesh, material.clone(), *place))
                        })
                        .collect();
                    let Ok(built) = built else {
                        warn!(
                            "the detail levels of {} do not fit the model, open it in the editor to rebuild them",
                            name()
                        );
                        return Some(vec![parts]);
                    };
                    built
                }
                (LodSource::Auto(_), None) => parts.clone(),
            };
            levels.push(level);
        }
        levels.insert(0, parts);
        Some(levels)
    }

    /// The groups of a prefab as one, with the pictures of the whole prefab as
    /// its last levels. Up to the first picture every model switches its own
    /// levels where it would on its own.
    ///
    /// Outer none: not loaded yet. Inner none: the prefab has no pictures.
    fn stand_in(
        &mut self,
        groups: &[FlatGroup],
        handle: &Handle<MgeLod>,
    ) -> Option<Option<FlatGroup>> {
        let Some(lod) = self.lods.get(handle) else {
            let loading = matches!(
                self.server.get_load_state(handle.id()),
                Some(LoadState::Loading)
            );
            return (!loading).then_some(None);
        };
        let mut pictures = Vec::new();
        for (index, level) in lod.def.levels.iter().enumerate() {
            if !matches!(level.source, LodSource::Model { .. }) {
                continue;
            }
            let parts = match lod.model(index) {
                Some(model) => self.model(model)?,
                None => None,
            };
            if let Some(parts) = parts {
                pictures.push((level.clone(), parts));
            }
        }
        pictures.sort_by(|a, b| a.0.distance.total_cmp(&b.0.distance));
        pictures.truncate(MAX_LEVELS - 1);
        let Some(first) = pictures.first().map(|(level, _)| level.distance) else {
            return Some(None);
        };

        // distances the levels of every model start at
        let steps: Vec<Vec<f32>> = groups
            .iter()
            .map(|group| {
                let def = group.lod.as_ref().and_then(|lod| lod.def(&self.lods));
                let Some((_, def)) = def else {
                    return Vec::new();
                };
                let mut reached = 0.0f32;
                def.levels
                    .iter()
                    .take(group.levels.len().saturating_sub(1))
                    .map(|level| {
                        reached = reached.max(level.distance * group.scale);
                        reached
                    })
                    .collect()
            })
            .collect();
        let mut cuts: Vec<f32> = steps
            .iter()
            .flatten()
            .copied()
            .filter(|step| *step < first * 0.999)
            .collect();
        cuts.sort_by(f32::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() <= b.abs() * 1.0e-3);
        cuts.truncate(MAX_LEVELS - 1 - pictures.len());

        let mut levels = Vec::with_capacity(1 + cuts.len() + pictures.len());
        for start in std::iter::once(0.0).chain(cuts.iter().copied()) {
            let mut parts = Vec::new();
            for (group, steps) in groups.iter().zip(&steps) {
                let level = steps
                    .iter()
                    .filter(|step| **step <= start * 1.001)
                    .count()
                    .min(group.levels.len().saturating_sub(1));
                parts.extend(group.levels.get(level).into_iter().flatten().cloned());
            }
            levels.push(parts);
        }
        let mut def = lod.def.clone();
        def.cull_distance = 0.0;
        def.levels = cuts
            .iter()
            .map(|&distance| LodLevelDef {
                distance,
                source: pictures[0].0.source.clone(),
            })
            .collect();
        for (level, parts) in pictures {
            def.levels.push(level);
            levels.push(parts);
        }
        Some(Some(FlatGroup {
            levels,
            lod: Some(GroupLod::Own(Arc::new(def))),
            scale: 1.0,
        }))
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

    /// The models of a prefab with their detail levels and their scale below it.
    fn prefab(&self, prefab: &Handle<MgePrefab>) -> Option<Option<Vec<FlatModel>>> {
        let Some(prefab) = self.prefabs.get(prefab) else {
            return self.gone(prefab.id().untyped()).map(|_| None);
        };
        let entities = &prefab.def.entities;
        let mut models = Vec::new();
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
            let lod = entity
                .components
                .iter()
                .find_map(|component| match component {
                    ComponentDef::Lod(lod) => prefab.deps.lods.get(&lod.asset).cloned(),
                    _ => None,
                });
            for component in &entity.components {
                let model = match component {
                    ComponentDef::Model(model) => model,
                    ComponentDef::Lod(_) => continue,
                    _ => return Some(None),
                };
                let Some(scene) = prefab.deps.scenes.get(&(model.source.clone(), model.scene))
                else {
                    return Some(None);
                };
                let Some(scene) = self.model(scene)? else {
                    return Some(None);
                };
                let parts = scene
                    .into_iter()
                    .map(|(mesh, material, local)| (mesh, material, place * local))
                    .collect();
                models.push((parts, lod.clone(), place));
            }
        }
        Some((!models.is_empty()).then_some(models))
    }

    /// From where to where the objects of every group reach along their up
    /// axis, by their finest meshes. None for a group with a mesh that
    /// cannot be measured, it stays stiff.
    fn stands(
        &self,
        groups: &[FlatGroup],
        bounds: &mut HashMap<AssetId<Mesh>, Option<(Vec3, Vec3)>>,
    ) -> Vec<Option<(f32, f32)>> {
        use bevy::camera::primitives::MeshAabb;
        let Some(meshes) = &self.meshes else {
            return vec![None; groups.len()];
        };
        groups
            .iter()
            .map(|group| {
                let (mut foot, mut top) = (f32::MAX, f32::MIN);
                for (mesh, _, local) in group.levels.first()? {
                    let id = mesh.id();
                    let (low, high) = (*bounds.entry(id).or_insert_with(|| {
                        let aabb = match meshes.get(id).and_then(|mesh| mesh.get_aabb()) {
                            Some(aabb) => aabb,
                            None => {
                                level_data(&self.cache, meshes, &self.lod_meshes, &self.server, id)?
                                    .get_aabb()?
                            }
                        };
                        Some((Vec3::from(aabb.min()), Vec3::from(aabb.max())))
                    }))?;
                    for corner in 0..8 {
                        let pick = |bit: u32, low: f32, high: f32| match corner >> bit & 1 {
                            0 => low,
                            _ => high,
                        };
                        let corner = Vec3::new(
                            pick(0, low.x, high.x),
                            pick(1, low.y, high.y),
                            pick(2, low.z, high.z),
                        );
                        let height = local.transform_point(corner).y;
                        (foot, top) = (foot.min(height), top.max(height));
                    }
                }
                (top - foot > 1.0e-4).then_some((foot, top))
            })
            .collect()
    }

    /// One mesh per material that holds every object at its coarsest level,
    /// with the number of its vertices. None if they cannot be merged.
    fn merge(
        &mut self,
        groups: &[FlatGroup],
        spawned: &[Spawned],
        objects: &[Transform],
        data: &mut HashMap<AssetId<Mesh>, Option<Mesh>>,
    ) -> Option<(usize, Vec<(Handle<Mesh>, Handle<StandardMaterial>)>)> {
        let meshes = self.meshes.as_mut()?;
        let mut sets: Vec<(Handle<StandardMaterial>, Vec<(AssetId<Mesh>, Transform)>)> = Vec::new();
        let mut vertices = 0;
        for (group, spawned) in groups.iter().zip(spawned) {
            let level = match group.lod {
                Some(_) => spawned.keep.trailing_zeros() as usize,
                None => 0,
            };
            for (mesh, material, place) in group.levels.get(level)? {
                let id = mesh.id();
                let template = data.entry(id).or_insert_with(|| {
                    level_data(&self.cache, meshes, &self.lod_meshes, &self.server, id)
                        .and_then(mergeable)
                });
                vertices += template.as_ref()?.count_vertices() * objects.len();
                match sets
                    .iter_mut()
                    .find(|(known, _)| known.id() == material.id())
                {
                    Some((_, parts)) => parts.push((id, *place)),
                    None => sets.push((material.clone(), vec![(id, *place)])),
                }
            }
        }
        if vertices == 0 || vertices > MERGE_VERTICES {
            return None;
        }
        let mut built = Vec::with_capacity(sets.len());
        for (material, parts) in sets {
            let sources: Vec<&Mesh> = parts
                .iter()
                .map(|(id, _)| data.get(id)?.as_ref())
                .collect::<Option<_>>()?;
            // merging needs the same attributes in every mesh
            let shared: Vec<MeshVertexAttributeId> = sources[0]
                .attributes()
                .map(|(attribute, _)| attribute.id)
                .filter(|id| sources.iter().all(|mesh| mesh.contains_attribute(*id)))
                .collect();
            let templates: Vec<Mesh> = sources
                .into_iter()
                .map(|source| {
                    let mut mesh = source.clone();
                    let extra: Vec<MeshVertexAttributeId> = mesh
                        .attributes()
                        .map(|(attribute, _)| attribute.id)
                        .filter(|id| !shared.contains(id))
                        .collect();
                    for id in extra {
                        mesh.remove_attribute(id);
                    }
                    mesh
                })
                .collect();
            let mut whole: Option<Mesh> = None;
            for object in objects {
                for (template, (_, place)) in templates.iter().zip(&parts) {
                    let piece = template.clone().transformed_by(*object * *place);
                    match &mut whole {
                        Some(whole) => whole.merge(&piece).ok()?,
                        None => whole = Some(piece),
                    }
                }
            }
            let mut whole = whole?;
            whole.asset_usage = match self.settings.keep_mesh_data {
                true => RenderAssetUsages::default(),
                false => RenderAssetUsages::RENDER_WORLD,
            };
            built.push((whole, material));
        }
        let built = built
            .into_iter()
            .map(|(mesh, material)| (meshes.add(mesh), material))
            .collect();
        Some((vertices, built))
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
pub(crate) fn surface(layout: TileLayout, tile: &TerrainTile, position: Vec2) -> (f32, Vec3) {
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

/// Where the scattered objects of a tile stand, one list per kind.
fn scatter_transforms(
    layout: TileLayout,
    tile: &TerrainTile,
    kinds: &[ScatterLook],
) -> Vec<Vec<Transform>> {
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
    wanted
}

/// Brings the scattered objects of a tile in line with its data, `wanted`
/// comes from [`scatter_transforms`].
fn place_scatter(
    commands: &mut Commands,
    tile: &TerrainTile,
    wanted: Vec<Vec<Transform>>,
    state: &mut TileState,
    kinds: &[ScatterLook],
    layout: TileLayout,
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
            let scatter = &mut *scatter;
            scatter.sizes = None;
            // which levels an object is drawn with depends on where it stands
            scatter.band_at = None;
            scatter.done = false;
            scatter.unmergeable = false;
            scatter.merged_stale = !scatter.merged.is_empty();
            // objects of a kind are all alike, so the spawned ones only move
            let kept = scatter.live.len().min(objects.len());
            for entity in scatter.live.drain(kept..) {
                commands.entity(entity).try_despawn();
            }
            for (index, entity) in scatter.live.iter().enumerate() {
                if scatter.objects[index] != objects[index] {
                    commands.entity(*entity).try_insert(objects[index]);
                }
            }
            if let Some(Flat::Groups(groups)) = &scatter.flat {
                for (group, spawned) in groups.iter().zip(&mut scatter.groups) {
                    for (crowd, parts) in spawned.crowds.iter_mut().zip(&group.levels) {
                        let Some(crowd) = crowd else {
                            continue;
                        };
                        let kept = crowd.spawned.min(objects.len());
                        for entity in crowd.pieces.drain(kept * parts.len()..) {
                            commands.entity(entity).try_despawn();
                        }
                        crowd.spawned = kept;
                        crowd.tuned = crowd.tuned.min(kept);
                        for (index, object) in objects.iter().enumerate().take(kept) {
                            if scatter.objects[index] == *object {
                                continue;
                            }
                            // its size decides where it switches levels
                            crowd.tuned = crowd.tuned.min(index);
                            let pieces = &crowd.pieces[index * parts.len()..];
                            for (part, entity) in parts.iter().zip(pieces) {
                                commands.entity(*entity).try_insert(*object * part.2);
                            }
                        }
                    }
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
                TerrainScatter::new(
                    kind as u16,
                    look,
                    layout.tile_size * std::f32::consts::FRAC_1_SQRT_2,
                    objects,
                ),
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

/// How far a point is from the square of a tile, on the ground.
pub(crate) fn tile_distance(layout: TileLayout, coord: IVec2, point: Vec3) -> f32 {
    let center = layout.center(coord);
    let half = layout.tile_size * 0.5;
    let x = ((point.x - center.x).abs() - half).max(0.0);
    let z = ((point.z - center.z).abs() - half).max(0.0);
    x.hypot(z)
}

/// Loads the tiles near a camera and lets go of the far ones.
/// Where tiles are loaded for: the stream anchors, else the cameras, as the
/// scenery of a map does.
pub(crate) fn eyes(
    anchors: &Query<&GlobalTransform, With<StreamAnchor>>,
    cameras: &Query<&GlobalTransform, With<Camera3d>>,
) -> Vec<Vec3> {
    let mut eyes: Vec<Vec3> = anchors.iter().map(GlobalTransform::translation).collect();
    if eyes.is_empty() {
        eyes.extend(cameras.iter().map(GlobalTransform::translation));
    }
    eyes
}

/// How far a tile of a terrain is from the nearest of the eyes.
fn near_tiles(
    terrain: &MgeTerrain,
    place: &GlobalTransform,
    eyes: &[Vec3],
) -> impl Fn(IVec2) -> f32 + use<> {
    let layout = terrain.layout();
    let inverse = place.affine().inverse();
    let points: Vec<Vec3> = (eyes.iter())
        .map(|eye| inverse.transform_point3(*eye))
        .collect();
    move |coord| {
        let distances = points
            .iter()
            .map(|point| tile_distance(layout, coord, *point));
        distances.fold(f32::INFINITY, f32::min)
    }
}

pub(crate) fn stream_tiles(
    server: Res<AssetServer>,
    anchors: Query<&GlobalTransform, With<StreamAnchor>>,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    mut terrains: Query<(&mut MgeTerrain, &mut TerrainTiles, &GlobalTransform)>,
) {
    let eyes = eyes(&anchors, &cameras);
    // nobody to load for, a server marks its players as anchors
    if eyes.is_empty() {
        return;
    }
    for (mut terrain, mut state, place) in &mut terrains {
        if !terrain.streams() {
            continue;
        }
        let reach = terrain.def.load_distance;
        // a tile at the edge must not come and go with every step
        let keep = reach + terrain.layout().tile_size * 0.5;
        let nearest = near_tiles(&terrain, place, &eyes);
        let wanted: Vec<IVec2> = (terrain.paths.keys())
            .filter(|coord| !terrain.tiles.contains_key(*coord) && nearest(**coord) <= reach)
            .copied()
            .collect();
        let gone: Vec<IVec2> = (terrain.tiles.keys())
            .filter(|coord| terrain.paths.contains_key(*coord) && nearest(**coord) > keep)
            .copied()
            .collect();
        if wanted.is_empty() && gone.is_empty() {
            continue;
        }
        // not a change of the terrain itself: its material stays as it is
        let terrain = terrain.bypass_change_detection();
        for coord in gone {
            terrain.tiles.remove(&coord);
        }
        for coord in wanted {
            let handle = server.load(terrain.paths[&coord].clone());
            terrain.tiles.insert(coord, handle);
        }
        state.streamed = true;
    }
}

/// Tiles whose meshes are taken from the threads in one frame.
const TILES_PER_FRAME: usize = 6;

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
        // meshes that threads finished since the last frame
        if state.is_building() {
            let state = &mut *state;
            let (building, tiles) = (&mut state.building, &state.tiles);
            // every new mesh is copied for the gpu in the frame it comes,
            // a few tiles a frame keep that short
            let mut taken = 0;
            building.retain(|coord, task| {
                if taken >= TILES_PER_FRAME {
                    return true;
                }
                let Some(built) = block_on(future::poll_once(task)) else {
                    return true;
                };
                taken += 1;
                // a tile that is gone or has other levels by now gets new meshes anyway
                if let Some(tile) = tiles.get(coord)
                    && tile.meshes.len() == built.len()
                {
                    for (handle, mesh) in tile.meshes.iter().zip(built) {
                        let _ = meshes.insert(handle.id(), mesh);
                    }
                }
                false
            });
        }
        // tiles that failed to load or do not fit must not keep this running every frame
        let waiting = terrain.tiles.len() != state.tiles.len()
            && terrain.tiles.iter().any(|(coord, handle)| {
                !state.tiles.contains_key(coord)
                    && !state.unfit.contains(coord)
                    && assets.contains(handle)
            });
        let settle = !draft && !state.late.is_empty();
        let streamed = std::mem::take(&mut state.streamed);
        if !terrain.is_changed() && !waiting && !settle && !streamed && changed.is_empty() {
            continue;
        }
        let layout = terrain.layout();
        if state.layout != Some(layout) {
            for (_, tile) in state.tiles.drain() {
                commands.entity(tile.entity).try_despawn();
            }
            state.building.clear();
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
        let dirty: Vec<IVec2> = dirty
            .into_iter()
            .filter(|coord| state.tiles.contains_key(coord) && tile_at(*coord).is_some())
            .collect();
        // tiles that arrive on the way are never worth a long frame
        if dirty.len() <= INLINE_TILES && !terrain.streams() {
            for coord in dirty {
                let (Some(tile_state), Some(tile)) = (state.tiles.get(&coord), tile_at(coord))
                else {
                    continue;
                };
                for (handle, stride) in tile_state.meshes.iter().zip(&lods) {
                    let mesh =
                        build_tile_mesh(layout, tile, |offset| tile_at(coord + offset), *stride);
                    let _ = meshes.insert(handle.id(), mesh);
                }
                // what a thread still builds of this tile is older
                state.building.remove(&coord);
            }
        } else {
            // many tiles at once would stall the frame, threads build them from a copy
            let mut copies: HashMap<IVec2, Arc<TerrainTile>> = HashMap::default();
            for coord in &dirty {
                for y in -1..=1 {
                    for x in -1..=1 {
                        let at = *coord + IVec2::new(x, y);
                        if !copies.contains_key(&at)
                            && let Some(tile) = tile_at(at)
                        {
                            // the mesh never reads the scatter, the bulk of a tile
                            let surface = TerrainTile {
                                heights: tile.heights.clone(),
                                layer_ids: tile.layer_ids.clone(),
                                weights: tile.weights.clone(),
                                holes: tile.holes.clone(),
                                instances: Vec::new(),
                            };
                            copies.insert(at, Arc::new(surface));
                        }
                    }
                }
            }
            let pool = AsyncComputeTaskPool::get();
            for coord in dirty {
                let around: HashMap<IVec2, Arc<TerrainTile>> = copies
                    .iter()
                    .filter(|(at, _)| (**at - coord).abs().max_element() <= 1)
                    .map(|(at, tile)| (*at - coord, tile.clone()))
                    .collect();
                let strides = lods.clone();
                let task = pool.spawn(async move {
                    let tile = &around[&IVec2::ZERO];
                    let near = |offset: IVec2| around.get(&offset).map(|tile| &**tile);
                    let meshes = strides.iter();
                    meshes
                        .map(|stride| build_tile_mesh(layout, tile, near, *stride))
                        .collect()
                });
                // replaces what a thread still builds of this tile, that is older
                state.building.insert(coord, task);
            }
        }

        let kinds: Vec<ScatterLook> = terrain
            .def
            .scatter
            .iter()
            .zip(&terrain.scatter)
            .zip(&terrain.lods)
            .map(|((kind, source), lod)| ScatterLook {
                source: source.clone(),
                lod: lod.clone(),
                align_to_normal: kind.align_to_normal,
                cull_distance: kind.cull_distance,
                sway: kind.sway,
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
        // placing reads the ground under every object, the tiles share the threads
        let placed: Vec<(IVec2, Vec<Vec<Transform>>)> = {
            let kinds = &state.kinds;
            let tiles: Vec<(IVec2, &TerrainTile)> = coords
                .iter()
                .filter(|coord| state.tiles.contains_key(*coord))
                .filter_map(|coord| Some((*coord, tile_at(*coord)?)))
                .collect();
            ComputeTaskPool::get()
                .scope(|scope| {
                    for chunk in tiles.chunks(tiles.len().div_ceil(8).max(1)) {
                        scope.spawn(async move {
                            chunk
                                .iter()
                                .map(|(coord, tile)| {
                                    (*coord, scatter_transforms(layout, tile, kinds))
                                })
                                .collect::<Vec<_>>()
                        });
                    }
                })
                .into_iter()
                .flatten()
                .collect()
        };
        for (coord, wanted) in placed {
            if let (Some(tile_state), Some(tile)) = (state.tiles.get_mut(&coord), tile_at(coord)) {
                place_scatter(
                    &mut commands,
                    tile,
                    wanted,
                    tile_state,
                    &state.kinds,
                    layout,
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
                // turned and scaled with its root as it is drawn; a tilted
                // root moves the point under (x, z) with its height, the
                // height is found again until the point stays put
                let affine = transform.affine();
                let inverse = affine.inverse();
                let mut y = transform.translation().y;
                let mut found = None;
                for _ in 0..8 {
                    let local = inverse.transform_point3(Vec3::new(x, y, z));
                    let (height, normal) = self.sample(terrain, Vec2::new(local.x, local.z))?;
                    let world = affine.transform_point3(Vec3::new(local.x, height, local.z));
                    let settled = (world.y - y).abs() < 1e-4;
                    y = world.y;
                    found = Some((world, normal));
                    if settled {
                        break;
                    }
                }
                let (world, normal) = found?;
                let normal = (affine.matrix3.inverse().transpose() * Vec3A::from(normal))
                    .normalize_or(Vec3A::Y);
                Some((world.y, normal.into()))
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
    fn only_levels_within_reach_are_in_the_band() {
        let within = |from: f32, to: f32| Shown::Within(from..from, to..to + 10.0);
        // the larger object switches twice as far out
        let small = [
            within(0.0, 100.0),
            within(100.0, 300.0),
            within(300.0, 1.0e9),
        ];
        let large = [
            within(0.0, 200.0),
            within(200.0, 600.0),
            within(600.0, 1.0e9),
        ];
        assert_eq!(band_mask(&small, &large, 0.0, 50.0), 0b001);
        assert_eq!(band_mask(&small, &large, 80.0, 120.0), 0b011);
        // between the switch of the small and the large object
        assert_eq!(band_mask(&small, &large, 150.0, 160.0), 0b011);
        assert_eq!(band_mask(&small, &large, 250.0, 280.0), 0b010);
        assert_eq!(band_mask(&small, &large, 250.0, 700.0), 0b110);
        assert_eq!(band_mask(&small, &large, 2000.0, 3000.0), 0b100);
        // a forced level is the only one
        let forced = [Shown::Never, Shown::Always, Shown::Never];
        assert_eq!(band_mask(&forced, &forced, 0.0, 50.0), 0b010);
        assert_eq!(band_mask(&[Shown::Never], &[Shown::Never], 0.0, 50.0), 1);
    }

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

        world.spawn(PointLight::default());
        assert!(flat_scene(&world).is_none());
    }
}
