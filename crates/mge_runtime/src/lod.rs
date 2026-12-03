//! Detail levels of models: the further away a model is, the fewer triangles it is drawn with.
//!
//! An entity with a model and a lod gets one mesh per level and primitive. Bevy
//! picks the level by camera distance through [`VisibilityRange`], with a
//! dithered blend where two levels meet.

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, AssetPath, LoadContext, RenderAssetUsages};
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{
    DynamicSkinnedMeshBounds, NoFrustumCulling, RenderLayers, VisibilityRange,
};
use bevy::gltf::GltfAssetLabel;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::Indices;
use bevy::mesh::morph::MeshMorphWeights;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::world_serialization::{
    WorldAsset, WorldAssetRoot, WorldInstance, WorldInstanceReady, WorldInstanceSpawner,
};
use mge_format::{AssetRef, LodAssetDef, LodMeshesDef, LodPartMesh, LodSource};

use crate::assets::{DepLoader, MgeLoadError, read_document};
use crate::components::MgeEntity;
use crate::paths::resolve;
use crate::shader_material::MgeShaderMaterial;

/// Name of the entities that hold a generated level.
pub const LOD_MESH_NAME: &str = "mge_lod";

/// End of a range that never ends.
const FOREVER: f32 = f32::MAX;

/// Detail levels of a model.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct MgeLod {
    pub def: LodAssetDef,
    /// Generated geometry, missing when no level is generated.
    #[dependency]
    pub meshes: Option<Handle<MgeLodMeshes>>,
    /// Hand made models, in the order of the levels that use one.
    #[dependency]
    pub models: Vec<Handle<WorldAsset>>,
}

impl MgeLod {
    /// Loads what the levels need. `path` is the lod file, which sits next to its model.
    pub fn load(def: LodAssetDef, path: &AssetPath<'_>, ctx: &mut impl DepLoader) -> Self {
        let meshes = def.has_generated().then(|| {
            let own = AssetRef::new(path.path().to_string_lossy().replace('\\', "/"));
            let file = LodAssetDef::meshes_path(&own);
            ctx.load_dep(
                AssetPath::from_path_buf(file.as_str().into())
                    .with_source(path.source().clone_owned()),
            )
        });
        let root = sidecar_root(path, &def.source);
        let models = def
            .levels
            .iter()
            .filter_map(|level| match &level.source {
                LodSource::Model { source, scene } => {
                    let label = GltfAssetLabel::Scene(*scene as usize);
                    Some(ctx.load_dep(label.from_asset(resolve(&root, source))))
                }
                LodSource::Auto(_) => None,
            })
            .collect();
        Self {
            def,
            meshes,
            models,
        }
    }

    /// Hand made model of a level, counted from the first level after the original.
    pub(crate) fn model(&self, level: usize) -> Option<&Handle<WorldAsset>> {
        let before = self.def.levels[..level]
            .iter()
            .filter(|level| matches!(level.source, LodSource::Model { .. }))
            .count();
        match self.def.levels[level].source {
            LodSource::Model { .. } => self.models.get(before),
            LodSource::Auto(_) => None,
        }
    }
}

/// World folder of a file that sits next to the model it belongs to.
fn sidecar_root(path: &AssetPath<'_>, model: &AssetRef) -> AssetPath<'static> {
    let depth = model.as_str().split('/').count();
    let root = path.path().ancestors().nth(depth).unwrap_or(path.path());
    AssetPath::from_path_buf(root.to_path_buf()).with_source(path.source().clone_owned())
}

/// Generated geometry of the levels of a model.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct MgeLodMeshes {
    pub def: LodMeshesDef,
}

#[derive(TypePath, Default)]
pub struct MgeLodLoader;

impl AssetLoader for MgeLodLoader {
    type Asset = MgeLod;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<MgeLod, MgeLoadError> {
        let def: LodAssetDef = read_document(reader).await?;
        let path = ctx.path().clone_owned();
        Ok(MgeLod::load(def, &path, ctx))
    }

    fn extensions(&self) -> &[&str] {
        &["lod.ron", "lod.bin"]
    }
}

#[derive(TypePath, Default)]
pub struct MgeLodMeshesLoader;

impl AssetLoader for MgeLodMeshesLoader {
    type Asset = MgeLodMeshes;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _ctx: &mut LoadContext<'_>,
    ) -> Result<MgeLodMeshes, MgeLoadError> {
        let def = read_document(reader).await?;
        Ok(MgeLodMeshes { def })
    }

    fn extensions(&self) -> &[&str] {
        &["lodmesh.bin"]
    }
}

/// Detail levels of every model, change it at any time.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct LodSettings {
    /// Off draws every model with its original mesh.
    pub enabled: bool,
    /// Scales every switch distance, above 1 keeps detail for longer.
    pub bias: f32,
    pub crossfade: LodCrossfade,
    /// Coarsest level that is used, `None` uses all of them.
    pub max_level: Option<u8>,
    /// Whether models disappear past their cull distance.
    pub cull: bool,
    /// Keeps the generated meshes readable after they went to the GPU.
    /// Costs memory, only needed to read their vertices.
    pub keep_mesh_data: bool,
    /// Draws the scattered objects of a far away terrain tile as one mesh.
    pub merge_scatter: bool,
}

impl Default for LodSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            bias: 1.0,
            crossfade: LodCrossfade::PerModel,
            max_level: None,
            cull: true,
            keep_mesh_data: false,
            merge_scatter: true,
        }
    }
}

/// Blend between two levels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum LodCrossfade {
    /// As set up for each model in the editor.
    #[default]
    PerModel,
    /// Levels switch at once.
    Off,
    /// Every model blends over this fraction of the switch distance.
    Width(f32),
}

/// Detail levels of the model or mesh on this entity.
#[derive(Component, Debug, Clone)]
pub struct ModelLod(pub Handle<MgeLod>);

/// First level a mesh is drawn for, 0 is the original.
///
/// A mesh that looks the same in several levels in a row exists only once.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LodLevel(pub u8);

/// Entity with the [`ModelLod`] a mesh belongs to.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LodOf(pub Entity);

/// Original primitive a generated mesh stands in for.
///
/// Materials the runtime does not know are not copied over, use this to do so.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LodCopyOf(pub Entity);

/// Scales the switch distances of one model, on top of [`LodSettings::bias`].
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct LodBias(pub f32);

/// Takes one model out of the distance based choice.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum LodOverride {
    /// Always the original.
    Off,
    /// Always this level.
    Force(u8),
}

/// A model whose levels still have to be put into the world.
#[derive(Component)]
#[component(storage = "SparseSet")]
struct LodPending;

/// What the lod of a model has put into the world.
#[derive(Component)]
struct LodAttached {
    /// Meshes of all levels with the first and last level they are drawn for.
    meshes: Vec<(Entity, u8, u8)>,
    /// Entities that only exist for the lod.
    spawned: Vec<Entity>,
    /// The levels do not fit the model, only the original is drawn.
    broken: bool,
    /// The entity itself when it draws the original, its visibility is not ours.
    own: Option<Entity>,
}

/// Inputs the ranges of a model were last computed from.
#[derive(Component, PartialEq, Clone, Copy)]
struct LodApplied {
    factor: f32,
    forced: Option<LodOverride>,
    meshes: usize,
}

/// Root of a hand made level.
#[derive(Component)]
struct LodModelRoot {
    root: Entity,
    level: u8,
}

/// Generated meshes, shared by everything that draws a model.
#[derive(Resource, Default)]
pub(crate) struct LodMeshCache(HashMap<(AssetId<MgeLodMeshes>, u8, AssetId<Mesh>), Handle<Mesh>>);

/// The generated meshes do not fit the model anymore.
#[derive(Debug)]
pub(crate) struct Stale;

pub(crate) fn plugin(app: &mut App, settings: LodSettings) {
    app.init_asset::<MgeLod>()
        .init_asset::<MgeLodMeshes>()
        .init_asset_loader::<MgeLodLoader>()
        .init_asset_loader::<MgeLodMeshesLoader>()
        .insert_resource(settings)
        .init_resource::<LodMeshCache>()
        .add_observer(queue)
        .add_observer(tag_model_level)
        .add_observer(detach)
        .add_systems(
            PostUpdate,
            (refresh, queue_changed, attach, apply)
                .chain()
                .run_if(resource_exists::<Assets<Mesh>>),
        );
}

/// Visibility of one level.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Shown {
    Always,
    Never,
    /// Start and end margin of a [`VisibilityRange`].
    Within(std::ops::Range<f32>, std::ops::Range<f32>),
}

/// Visibility of every level of a model, the original first.
pub(crate) fn plan(
    def: &LodAssetDef,
    settings: &LodSettings,
    factor: f32,
    forced: Option<LodOverride>,
) -> Vec<Shown> {
    let count = def.levels.len() + 1;
    let only = |level: usize| {
        (0..count)
            .map(|index| match index == level {
                true => Shown::Always,
                false => Shown::Never,
            })
            .collect()
    };
    match forced {
        Some(LodOverride::Off) => return only(0),
        Some(LodOverride::Force(level)) => return only((level as usize).min(count - 1)),
        None if !settings.enabled => return only(0),
        None => {}
    }
    let last = settings
        .max_level
        .map_or(count - 1, |level| (level as usize).min(count - 1));
    let width = match settings.crossfade {
        LodCrossfade::PerModel if def.crossfade.enabled => def.crossfade.width,
        LodCrossfade::PerModel | LodCrossfade::Off => 0.0,
        LodCrossfade::Width(width) => width,
    }
    .max(0.0);

    // distances the levels 1..=last take over at, then where the model ends
    let mut switches = Vec::with_capacity(last + 1);
    let mut previous = 0.0f32;
    for level in &def.levels[..last] {
        previous = previous.max(level.distance * factor);
        switches.push(previous);
    }
    let culled = settings.cull && def.cull_distance > 0.0;
    if culled {
        switches.push(previous.max(def.cull_distance * factor));
    }
    if switches.is_empty() {
        return only(0);
    }
    let margin = |index: usize| -> std::ops::Range<f32> {
        let Some(&start) = switches.get(index) else {
            return FOREVER..FOREVER;
        };
        let next = switches.get(index + 1).copied().unwrap_or(FOREVER);
        start..(start * (1.0 + width)).min(next)
    };
    (0..count)
        .map(|level| {
            if level > last {
                return Shown::Never;
            }
            let start = match level {
                0 => 0.0..0.0,
                _ => margin(level - 1),
            };
            Shown::Within(start, margin(level))
        })
        .collect()
}

/// Visibility of a mesh that is drawn for the levels `first..=last`.
pub(crate) fn span(levels: &[Shown], first: u8, last: u8) -> Shown {
    let Some(end) = levels.len().checked_sub(1) else {
        return Shown::Never;
    };
    let first = first as usize;
    if first > end {
        return Shown::Never;
    }
    let levels = &levels[first..=(last as usize).clamp(first, end)];
    if levels.contains(&Shown::Always) {
        return Shown::Always;
    }
    let mut within = levels.iter().filter_map(|shown| match shown {
        Shown::Within(start, end) => Some((start, end)),
        _ => None,
    });
    let Some((start, mut end)) = within.next() else {
        return Shown::Never;
    };
    for (_, later) in within {
        end = later;
    }
    // without a limit on either side no range is needed
    if start.end <= 0.0 && end.start >= FOREVER {
        return Shown::Always;
    }
    Shown::Within(start.clone(), end.clone())
}

/// Steps per doubling the scale of a model is rounded to. Models of about
/// the same size then share their ranges, which the renderer stores once.
const FACTOR_STEPS: f32 = 8.0;

/// Rounds the scale of the switch distances, staying on the value in use
/// while the scale only wobbles around it.
pub(crate) fn quantize(raw: f32, applied: Option<f32>) -> f32 {
    let steps = raw.max(1.0e-4).log2() * FACTOR_STEPS;
    if let Some(applied) = applied
        && applied > 0.0
        && (steps - applied.log2() * FACTOR_STEPS).abs() <= 0.6
    {
        return applied;
    }
    (steps.round() / FACTOR_STEPS).exp2()
}

/// Mesh and primitive index of a mesh that came out of a glTF file.
fn primitive_of(label: &str) -> Option<(u32, u32)> {
    let (mesh, primitive) = label.strip_prefix("Mesh")?.split_once("/Primitive")?;
    Some((mesh.parse().ok()?, primitive.parse().ok()?))
}

/// The simplified version of a mesh.
fn build_mesh(source: &Mesh, part: &LodPartMesh, keep_data: bool) -> Option<Mesh> {
    let vertices = source.count_vertices();
    let kept = part.keep.len();
    if vertices != part.source_vertices as usize
        || part.keep.iter().any(|&index| index as usize >= vertices)
        || part.indices.iter().any(|&index| index as usize >= kept)
    {
        return None;
    }
    let mut mesh = source.clone();
    // picks the kept vertices out of every attribute
    mesh.try_insert_indices(Indices::U32(part.keep.clone()))
        .ok()?;
    mesh.try_duplicate_vertices().ok()?;
    let indices = match kept <= u16::MAX as usize + 1 {
        true => Indices::U16(part.indices.iter().map(|&index| index as u16).collect()),
        false => Indices::U32(part.indices.clone()),
    };
    mesh.try_insert_indices(indices).ok()?;

    // morph targets are stored target after target, one entry per vertex
    let morphed = source.has_morph_targets();
    if morphed && vertices > 0 {
        let targets = source.morph_targets()?;
        let mut picked = Vec::with_capacity(targets.len() / vertices * kept);
        for target in targets.chunks_exact(vertices) {
            picked.extend(part.keep.iter().map(|&index| target[index as usize]));
        }
        mesh.set_morph_targets(picked);
    }
    // animated meshes are read every frame for their bounds and weights
    let animated = morphed || source.contains_attribute(Mesh::ATTRIBUTE_JOINT_INDEX);
    if !keep_data && !animated {
        mesh.asset_usage = RenderAssetUsages::RENDER_WORLD;
    }
    Some(mesh)
}

/// Mesh a primitive is drawn with in one generated level, `level` counts
/// the levels of the file from 0. Without a simpler version it is the
/// primitive itself.
pub(crate) fn level_mesh(
    cache: &mut LodMeshCache,
    meshes: &mut Assets<Mesh>,
    server: &AssetServer,
    keep_data: bool,
    generated: (AssetId<MgeLodMeshes>, &LodMeshesDef),
    level: usize,
    source: &Handle<Mesh>,
) -> Result<Handle<Mesh>, Stale> {
    let (id, def) = generated;
    let key = (id, level.min(u8::MAX as usize) as u8, source.id());
    if let Some(handle) = cache.0.get(&key) {
        return Ok(handle.clone());
    }
    let index = server
        .get_path(source.id())
        .and_then(|path| primitive_of(path.label()?));
    let part = index.and_then(|index| {
        def.levels
            .get(level)?
            .iter()
            .find(|part| (part.mesh, part.primitive) == index)
    });
    let Some(part) = part else {
        return Ok(source.clone());
    };
    let built = meshes
        .get(source.id())
        .and_then(|mesh| build_mesh(mesh, part, keep_data))
        .ok_or(Stale)?;
    let handle = meshes.add(built);
    cache.0.insert(key, handle.clone());
    Ok(handle)
}

/// Readable vertices of a mesh, also of a generated one that only lives on the GPU.
pub(crate) fn level_data(
    cache: &LodMeshCache,
    meshes: &Assets<Mesh>,
    lod_meshes: &Assets<MgeLodMeshes>,
    server: &AssetServer,
    id: AssetId<Mesh>,
) -> Option<Mesh> {
    if let Some(mesh) = meshes.get(id)
        && mesh.try_attribute(Mesh::ATTRIBUTE_POSITION).is_ok()
    {
        return Some(mesh.clone());
    }
    // builds it once more out of the primitive it was made from
    let (&(generated, level, source), _) = cache.0.iter().find(|(_, handle)| handle.id() == id)?;
    let def = &lod_meshes.get(generated)?.def;
    let index = server
        .get_path(source)
        .and_then(|path| primitive_of(path.label()?))?;
    let part = def
        .levels
        .get(level as usize)?
        .iter()
        .find(|part| (part.mesh, part.primitive) == index)?;
    build_mesh(meshes.get(source)?, part, true)
}

/// The generated geometry of a lod once it is loaded and fits its settings.
pub(crate) enum Generated<'a> {
    /// Still loading.
    Waiting,
    /// The lod has none or it failed to load.
    None,
    OutOfDate,
    Ready(AssetId<MgeLodMeshes>, &'a LodMeshesDef),
}

pub(crate) fn generated<'a>(
    lod: &MgeLod,
    lod_meshes: &'a Assets<MgeLodMeshes>,
    server: &AssetServer,
) -> Generated<'a> {
    let found = match &lod.meshes {
        Some(handle) => match lod_meshes.get(handle) {
            Some(generated) => Some((handle.id(), &generated.def)),
            None if server.load_state(handle).is_failed() => None,
            None => return Generated::Waiting,
        },
        None => None,
    };
    match found {
        Some((id, def))
            if def.source_stamp == lod.def.source_stamp
                && def.levels.len() == lod.def.levels.len() =>
        {
            Generated::Ready(id, def)
        }
        _ if lod.def.has_generated() => Generated::OutOfDate,
        _ => Generated::None,
    }
}

/// Undoes what [`attach`] did to a model.
fn release(commands: &mut Commands, attached: &LodAttached) {
    for &entity in &attached.spawned {
        if let Ok(mut entity) = commands.get_entity(entity) {
            entity.try_despawn();
        }
    }
    for &(entity, first, _) in &attached.meshes {
        if first != 0 {
            continue;
        }
        let Ok(mut commands) = commands.get_entity(entity) else {
            continue;
        };
        commands.try_remove::<(LodLevel, LodOf, VisibilityRange)>();
        if attached.own != Some(entity) {
            commands.try_insert(Visibility::Inherited);
        }
    }
}

fn detach(removed: On<Remove<ModelLod>>, attached: Query<&LodAttached>, mut commands: Commands) {
    if let Ok(attached) = attached.get(removed.entity) {
        release(&mut commands, attached);
    }
    commands
        .entity(removed.entity)
        .try_remove::<(LodAttached, LodApplied, LodPending)>();
}

/// A new or replaced lod is attached by [`attach`].
fn queue(added: On<Insert<ModelLod>>, mut commands: Commands) {
    commands.entity(added.entity).try_insert(LodPending);
}

/// A mesh component that got another mesh needs other levels.
fn queue_changed(
    changed: Query<Entity, (With<ModelLod>, Changed<Mesh3d>, Without<LodPending>)>,
    mut commands: Commands,
) {
    for entity in &changed {
        commands.entity(entity).try_insert(LodPending);
    }
}

/// Starts over for the models whose lod changed.
pub(crate) fn refresh(
    mut lod_events: MessageReader<AssetEvent<MgeLod>>,
    mut mesh_events: MessageReader<AssetEvent<MgeLodMeshes>>,
    lods: Res<Assets<MgeLod>>,
    lod_meshes: Res<Assets<MgeLodMeshes>>,
    roots: Query<(Entity, &ModelLod)>,
    mut cache: ResMut<LodMeshCache>,
    mut commands: Commands,
) {
    let mut changed: HashSet<AssetId<MgeLod>> = lod_events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Modified { id } => Some(*id),
            _ => None,
        })
        .collect();
    let changed_meshes: HashSet<AssetId<MgeLodMeshes>> = mesh_events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => Some(*id),
            _ => None,
        })
        .collect();
    if !changed_meshes.is_empty() {
        changed.extend(lods.iter().filter_map(|(id, lod)| {
            let meshes = lod.meshes.as_ref()?;
            changed_meshes.contains(&meshes.id()).then_some(id)
        }));
    }
    if changed.is_empty() {
        return;
    }
    cache.0.retain(|(meshes, _, _), _| {
        !changed_meshes.contains(meshes) && lod_meshes.contains(*meshes)
    });
    for (entity, lod) in &roots {
        if changed.contains(&lod.0.id()) {
            commands.entity(entity).try_insert(LodPending);
        }
    }
}

type Primitive<'a> = (
    &'a Mesh3d,
    &'a Transform,
    Option<&'a ChildOf>,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a MeshMaterial3d<MgeShaderMaterial>>,
    Option<&'a SkinnedMesh>,
    Option<&'a MeshMorphWeights>,
    Option<&'a Aabb>,
    Option<&'a RenderLayers>,
    Has<NotShadowCaster>,
    Has<NotShadowReceiver>,
    Has<DynamicSkinnedMeshBounds>,
    Has<NoFrustumCulling>,
);

type PendingRoot<'a> = (
    Entity,
    &'a ModelLod,
    Option<&'a WorldInstance>,
    Has<WorldAssetRoot>,
    Has<Mesh3d>,
    Option<&'a LodAttached>,
);

/// Gives every waiting model the meshes of its levels, once all it needs
/// is loaded.
fn attach(
    mut commands: Commands,
    roots: Query<PendingRoot, With<LodPending>>,
    spawner: Option<Res<WorldInstanceSpawner>>,
    settings: Res<LodSettings>,
    server: Res<AssetServer>,
    lods: Res<Assets<MgeLod>>,
    lod_meshes: Res<Assets<MgeLodMeshes>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut cache: ResMut<LodMeshCache>,
    children: Query<&Children>,
    foreign: Query<(), Or<(With<MgeEntity>, With<LodModelRoot>, With<LodCopyOf>)>>,
    primitives: Query<Primitive>,
) {
    for (root, model, instance, scene, own_mesh, attached) in &roots {
        match instance {
            Some(instance) => {
                let ready = spawner
                    .as_ref()
                    .is_some_and(|spawner| spawner.instance_is_ready(**instance));
                if !ready {
                    continue;
                }
            }
            // the scene is not in the world yet
            None if scene => continue,
            None if !own_mesh => {
                commands.entity(root).remove::<LodPending>();
                continue;
            }
            None => {}
        }
        let Some(lod) = lods.get(&model.0) else {
            if server.load_state(&model.0).is_failed() {
                commands.entity(root).remove::<LodPending>();
            }
            continue;
        };
        let generated = match generated(lod, &lod_meshes, &server) {
            Generated::Waiting => continue,
            other => other,
        };

        // primitives of the model, without those of entities below it
        let mut originals = Vec::new();
        if own_mesh {
            originals.push(root);
        }
        let mut open: Vec<Entity> = children
            .get(root)
            .map_or_else(|_| Vec::new(), |c| c.to_vec());
        while let Some(entity) = open.pop() {
            if foreign.contains(entity) {
                continue;
            }
            if primitives.contains(entity) {
                originals.push(entity);
            }
            if let Ok(below) = children.get(entity) {
                open.extend(below.iter());
            }
        }
        // a mesh component may still load its mesh
        let loading = originals.iter().any(|&original| {
            primitives.get(original).is_ok_and(|primitive| {
                let id = primitive.0.id();
                !meshes.contains(id) && server.load_state(id).is_loading()
            })
        });
        if loading {
            continue;
        }

        if let Some(attached) = attached {
            release(&mut commands, attached);
        }
        let mut state = LodAttached {
            meshes: Vec::new(),
            spawned: Vec::new(),
            broken: false,
            own: own_mesh.then_some(root),
        };
        let finish = |commands: &mut Commands, state: LodAttached| {
            commands
                .entity(root)
                .insert(state)
                .remove::<(LodApplied, LodPending)>();
        };
        if matches!(generated, Generated::OutOfDate) {
            warn!(
                "the detail levels of {} are out of date, open it in the editor to rebuild them",
                lod.def.source.as_str()
            );
            finish(&mut commands, state);
            continue;
        }

        let mut stale = false;
        for &original in &originals {
            let Ok(primitive) = primitives.get(original) else {
                continue;
            };
            let mesh = primitive.0;
            // mesh of every level, none where a hand made model takes over
            let mut handles = vec![Some(mesh.0.clone())];
            for (level, def) in lod.def.levels.iter().enumerate() {
                let handle = match (&def.source, &generated) {
                    (LodSource::Auto(_), &Generated::Ready(id, def)) => level_mesh(
                        &mut cache,
                        &mut meshes,
                        &server,
                        settings.keep_mesh_data,
                        (id, def),
                        level,
                        &mesh.0,
                    )
                    .map_err(|Stale| stale = true)
                    .ok(),
                    _ => None,
                };
                handles.push(handle);
            }

            // levels in a row that look the same share one entity
            let mut first = 0;
            while first < handles.len() {
                let Some(handle) = handles[first].clone() else {
                    first += 1;
                    continue;
                };
                let mut last = first;
                while handles
                    .get(last + 1)
                    .is_some_and(|next| next.as_ref() == Some(&handle))
                {
                    last += 1;
                }
                let levels = (
                    first.min(u8::MAX as usize) as u8,
                    last.min(u8::MAX as usize) as u8,
                );
                first = last + 1;
                if levels.0 == 0 {
                    commands.entity(original).insert((LodLevel(0), LodOf(root)));
                    state.meshes.push((original, 0, levels.1));
                    continue;
                }
                let copy = copy(&mut commands, root, original, handle, levels.0, &primitive);
                state.meshes.push((copy, levels.0, levels.1));
                state.spawned.push(copy);
            }
        }
        if stale {
            warn!(
                "the detail levels of {} do not fit the model, open it in the editor to rebuild them",
                lod.def.source.as_str()
            );
            for entity in state.spawned.drain(..) {
                commands.entity(entity).try_despawn();
            }
            state.meshes.retain(|&(_, first, _)| first == 0);
            state.broken = true;
            finish(&mut commands, state);
            continue;
        }

        for level in 0..lod.def.levels.len() {
            let Some(scene) = lod.model(level) else {
                continue;
            };
            let level = (level + 1).min(u8::MAX as usize) as u8;
            let entity = commands
                .spawn((
                    Name::new(LOD_MESH_NAME),
                    WorldAssetRoot(scene.clone()),
                    Transform::IDENTITY,
                    Visibility::Inherited,
                    LodModelRoot { root, level },
                    ChildOf(root),
                ))
                .id();
            state.spawned.push(entity);
        }
        finish(&mut commands, state);
    }
}

/// Spawns the stand-in of a primitive for the levels from `level` on.
fn copy(
    commands: &mut Commands,
    root: Entity,
    original: Entity,
    mesh: Handle<Mesh>,
    level: u8,
    primitive: &<Primitive as bevy::ecs::query::QueryData>::Item<'_, '_>,
) -> Entity {
    let &(
        _,
        transform,
        parent,
        standard,
        shader,
        skin,
        morph,
        aabb,
        layers,
        no_shadow,
        no_shadows_on_it,
        skinned_bounds,
        unculled,
    ) = primitive;
    // a mesh component carries its copies, a primitive of a scene has them next to it
    let (parent, transform) = match parent {
        Some(parent) if original != root => (parent.parent(), *transform),
        _ => (root, Transform::IDENTITY),
    };
    let mut copy = commands.spawn((
        Name::new(LOD_MESH_NAME),
        Mesh3d(mesh),
        transform,
        // hidden until its range is known
        Visibility::Hidden,
        LodLevel(level),
        LodOf(root),
        LodCopyOf(original),
        ChildOf(parent),
    ));
    if let Some(material) = standard {
        copy.insert(material.clone());
    }
    if let Some(material) = shader {
        copy.insert(material.clone());
    }
    if let Some(skin) = skin {
        copy.insert(skin.clone());
    }
    if let Some(morph) = morph {
        copy.insert(morph.clone());
    }
    if let Some(aabb) = aabb {
        copy.insert(*aabb);
    }
    if let Some(layers) = layers {
        copy.insert(layers.clone());
    }
    if no_shadow {
        copy.insert(NotShadowCaster);
    }
    if no_shadows_on_it {
        copy.insert(NotShadowReceiver);
    }
    if skinned_bounds {
        copy.insert(DynamicSkinnedMeshBounds);
    }
    if unculled {
        copy.insert(NoFrustumCulling);
    }
    copy.id()
}

/// Meshes of a hand made level, once its scene is in the world. A model
/// whose own scene arrived is queued for its levels.
fn tag_model_level(
    ready: On<WorldInstanceReady>,
    level_roots: Query<&LodModelRoot>,
    models: Query<(), With<ModelLod>>,
    children: Query<&Children>,
    with_mesh: Query<(), With<Mesh3d>>,
    mut attached: Query<&mut LodAttached>,
    mut commands: Commands,
) {
    if models.contains(ready.entity) {
        commands.entity(ready.entity).try_insert(LodPending);
        return;
    }
    let Ok(level_root) = level_roots.get(ready.entity) else {
        return;
    };
    let Ok(mut attached) = attached.get_mut(level_root.root) else {
        return;
    };
    for entity in children.iter_descendants(ready.entity) {
        if !with_mesh.contains(entity) {
            continue;
        }
        commands.entity(entity).insert((
            LodLevel(level_root.level),
            LodOf(level_root.root),
            Visibility::Hidden,
        ));
        attached
            .meshes
            .push((entity, level_root.level, level_root.level));
    }
}

/// Largest scale of a transform along its axes.
pub(crate) fn largest_scale(transform: &GlobalTransform) -> f32 {
    let axes = transform.affine().matrix3;
    axes.x_axis
        .length()
        .max(axes.y_axis.length())
        .max(axes.z_axis.length())
}

/// Range of a mesh that is never drawn but must stay visible for what is below it.
pub(crate) const NEVER: VisibilityRange = VisibilityRange {
    start_margin: FOREVER..FOREVER,
    end_margin: FOREVER..FOREVER,
    use_aabb: false,
};

type AppliedRoot<'a> = (
    Entity,
    &'a ModelLod,
    &'a LodAttached,
    &'a GlobalTransform,
    Option<&'a LodBias>,
    Option<&'a LodOverride>,
    Option<&'a LodApplied>,
);

type Touched = (
    With<LodAttached>,
    Or<(
        Changed<GlobalTransform>,
        Changed<LodAttached>,
        Changed<LodBias>,
        Changed<LodOverride>,
    )>,
);

/// Keeps the ranges of every level in line with the settings. Only looks
/// at the models something changed for.
fn apply(
    settings: Res<LodSettings>,
    lods: Res<Assets<MgeLod>>,
    roots: Query<AppliedRoot>,
    touched: Query<Entity, Touched>,
    mut lost_bias: RemovedComponents<LodBias>,
    mut lost_override: RemovedComponents<LodOverride>,
    current: Query<(Option<&VisibilityRange>, Option<&Visibility>)>,
    mut commands: Commands,
) {
    let all = settings.is_changed();
    let mut one = |(root, model, attached, transform, bias, forced, applied): AppliedRoot| {
        let bias = settings.bias * bias.map_or(1.0, |bias| bias.0);
        let factor = quantize(
            largest_scale(transform) * bias,
            applied.map(|applied| applied.factor),
        );
        let now = LodApplied {
            factor,
            forced: match attached.broken {
                true => Some(LodOverride::Off),
                false => forced.copied(),
            },
            meshes: attached.meshes.len(),
        };
        if !all && applied == Some(&now) {
            return;
        }
        let Some(lod) = lods.get(&model.0) else {
            return;
        };
        let levels = plan(&lod.def, &settings, factor, now.forced);
        for &(entity, first, last) in &attached.meshes {
            let Ok((range, visibility)) = current.get(entity) else {
                continue;
            };
            let (range_wanted, visibility_wanted) = match span(&levels, first, last) {
                Shown::Within(start, end) => (
                    Some(VisibilityRange {
                        start_margin: start,
                        end_margin: end,
                        use_aabb: false,
                    }),
                    Visibility::Inherited,
                ),
                Shown::Always => (None, Visibility::Inherited),
                Shown::Never if attached.own == Some(entity) => {
                    (Some(NEVER), Visibility::Inherited)
                }
                Shown::Never => (None, Visibility::Hidden),
            };
            let Ok(mut entity_commands) = commands.get_entity(entity) else {
                continue;
            };
            // every changed range makes the renderer take all of them again
            let same = match (range, &range_wanted) {
                (None, None) => true,
                (Some(have), Some(want)) => {
                    have.start_margin == want.start_margin && have.end_margin == want.end_margin
                }
                _ => false,
            };
            if !same {
                match range_wanted {
                    Some(range) => entity_commands.try_insert(range),
                    None => entity_commands.try_remove::<VisibilityRange>(),
                };
            }
            if attached.own != Some(entity) && visibility != Some(&visibility_wanted) {
                entity_commands.try_insert(visibility_wanted);
            }
        }
        commands.entity(root).try_insert(now);
    };
    if all {
        lost_bias.clear();
        lost_override.clear();
        roots.iter().for_each(&mut one);
        return;
    }
    let mut seen = HashSet::new();
    for entity in touched
        .iter()
        .chain(lost_bias.read())
        .chain(lost_override.read())
    {
        if seen.insert(entity)
            && let Ok(root) = roots.get(entity)
        {
            one(root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::PrimitiveTopology;
    use mge_format::{CrossfadeDef, LodLevelDef, SimplifyDef};

    fn tree() -> LodAssetDef {
        let mut def = LodAssetDef::new("models/tree.glb".into(), 0);
        let level = |distance| LodLevelDef {
            distance,
            source: LodSource::Auto(SimplifyDef::default()),
        };
        def.levels = vec![level(10.0), level(40.0)];
        def.crossfade = CrossfadeDef {
            enabled: true,
            width: 0.5,
        };
        def
    }

    fn ranges(levels: &[Shown]) -> Vec<(std::ops::Range<f32>, std::ops::Range<f32>)> {
        levels
            .iter()
            .map(|level| match level {
                Shown::Within(start, end) => (start.clone(), end.clone()),
                other => panic!("expected a range, got {other:?}"),
            })
            .collect()
    }

    #[test]
    fn neighbouring_levels_share_their_margin() {
        let levels = ranges(&plan(&tree(), &LodSettings::default(), 1.0, None));
        assert_eq!(levels[0], (0.0..0.0, 10.0..15.0));
        assert_eq!(levels[1], (10.0..15.0, 40.0..60.0));
        assert_eq!(levels[2], (40.0..60.0, FOREVER..FOREVER));
    }

    #[test]
    fn scale_and_bias_move_the_switches() {
        let levels = ranges(&plan(&tree(), &LodSettings::default(), 2.0, None));
        assert_eq!(levels[1], (20.0..30.0, 80.0..120.0));
    }

    #[test]
    fn a_margin_stops_at_the_next_switch() {
        let mut def = tree();
        def.levels[1].distance = 12.0;
        def.cull_distance = 13.0;
        let levels = ranges(&plan(&def, &LodSettings::default(), 1.0, None));
        assert_eq!(levels[0].1, 10.0..12.0);
        assert_eq!(levels[1].1, 12.0..13.0);
        assert_eq!(levels[2].1, 13.0..19.5);
    }

    #[test]
    fn crossfade_can_be_overruled() {
        let settings = LodSettings {
            crossfade: LodCrossfade::Off,
            ..default()
        };
        let levels = ranges(&plan(&tree(), &settings, 1.0, None));
        assert_eq!(levels[1], (10.0..10.0, 40.0..40.0));
    }

    #[test]
    fn levels_past_the_coarsest_allowed_are_never_shown() {
        let settings = LodSettings {
            max_level: Some(1),
            ..default()
        };
        let levels = plan(&tree(), &settings, 1.0, None);
        assert_eq!(levels[2], Shown::Never);
        assert_eq!(ranges(&levels[..2])[1], (10.0..15.0, FOREVER..FOREVER));
    }

    #[test]
    fn switched_off_shows_the_original() {
        let off = LodSettings {
            enabled: false,
            ..default()
        };
        let original = vec![Shown::Always, Shown::Never, Shown::Never];
        assert_eq!(plan(&tree(), &off, 1.0, None), original);
        let on = LodSettings::default();
        assert_eq!(plan(&tree(), &on, 1.0, Some(LodOverride::Off)), original);
        assert_eq!(
            plan(&tree(), &off, 1.0, Some(LodOverride::Force(9))),
            vec![Shown::Never, Shown::Never, Shown::Always]
        );
    }

    #[test]
    fn culling_follows_the_settings() {
        let mut def = tree();
        def.cull_distance = 100.0;
        let levels = ranges(&plan(&def, &LodSettings::default(), 1.0, None));
        assert_eq!(levels[2].1, 100.0..150.0);
        let settings = LodSettings {
            cull: false,
            ..default()
        };
        let levels = ranges(&plan(&def, &settings, 1.0, None));
        assert_eq!(levels[2].1, FOREVER..FOREVER);
    }

    #[test]
    fn primitives_are_found_by_their_label() {
        assert_eq!(primitive_of("Mesh3/Primitive12"), Some((3, 12)));
        assert_eq!(primitive_of("Mesh3"), None);
        assert_eq!(primitive_of("Scene0"), None);
    }

    #[test]
    fn a_level_keeps_the_attributes_of_its_vertices() {
        let mut source = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        source.insert_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
        );
        source.insert_attribute(
            Mesh::ATTRIBUTE_UV_0,
            vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        );
        source.insert_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
        let part = LodPartMesh {
            mesh: 0,
            primitive: 0,
            source_vertices: 4,
            keep: vec![3, 0, 2],
            indices: vec![1, 2, 0],
        };
        let mesh = build_mesh(&source, &part, true).unwrap();
        assert_eq!(mesh.count_vertices(), 3);
        let uvs = match mesh.attribute(Mesh::ATTRIBUTE_UV_0).unwrap() {
            bevy::mesh::VertexAttributeValues::Float32x2(uvs) => uvs.clone(),
            other => panic!("unexpected uvs {other:?}"),
        };
        assert_eq!(uvs, vec![[0.0, 1.0], [0.0, 0.0], [1.0, 1.0]]);
        assert_eq!(
            mesh.indices().unwrap().iter().collect::<Vec<_>>(),
            [1, 2, 0]
        );

        // a model that changed since the levels were built is refused
        let stale = LodPartMesh {
            source_vertices: 5,
            ..part
        };
        assert!(build_mesh(&source, &stale, true).is_none());
    }

    #[test]
    fn the_world_folder_is_found_from_the_model() {
        let path = AssetPath::from("project://demo/models/trees/oak.lod.ron");
        let root = sidecar_root(&path, &"models/trees/oak.glb".into());
        assert_eq!(root.to_string(), "project://demo");
    }
}
