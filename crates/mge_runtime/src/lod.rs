//! Detail levels of models: the further away a model is, the fewer triangles it is drawn with.
//!
//! An entity with a model and a lod gets one mesh per level and primitive. Bevy
//! picks the level by camera distance through [`VisibilityRange`], with a
//! dithered blend where two levels meet.

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, AssetPath, LoadContext};
use bevy::camera::visibility::VisibilityRange;
use bevy::gltf::GltfAssetLabel;
use bevy::mesh::Indices;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::world_serialization::{
    InstanceId, WorldAsset, WorldAssetRoot, WorldInstance, WorldInstanceReady, WorldInstanceSpawner,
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
    fn model(&self, level: usize) -> Option<&Handle<WorldAsset>> {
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
}

impl Default for LodSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            bias: 1.0,
            crossfade: LodCrossfade::PerModel,
            max_level: None,
            cull: true,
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

/// Detail levels of the model on this entity.
#[derive(Component, Debug, Clone)]
pub struct ModelLod(pub Handle<MgeLod>);

/// Level a mesh belongs to, 0 is the original.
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

/// What the lod of a model has put into the world.
#[derive(Component)]
struct LodAttached {
    instance: InstanceId,
    /// Meshes of all levels.
    meshes: Vec<(Entity, u8)>,
    /// Entities that only exist for the lod.
    spawned: Vec<Entity>,
    /// The levels do not fit the model, only the original is drawn.
    broken: bool,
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

/// Generated meshes, shared by all instances of a model.
#[derive(Resource, Default)]
struct LodMeshCache(HashMap<(AssetId<MgeLodMeshes>, u8, AssetId<Mesh>), Handle<Mesh>>);

pub(crate) fn plugin(app: &mut App, settings: LodSettings) {
    app.init_asset::<MgeLod>()
        .init_asset::<MgeLodMeshes>()
        .init_asset_loader::<MgeLodLoader>()
        .init_asset_loader::<MgeLodMeshesLoader>()
        .insert_resource(settings)
        .init_resource::<LodMeshCache>()
        .add_observer(tag_model_level)
        .add_observer(detach)
        .add_systems(
            PostUpdate,
            (refresh, attach, apply)
                .chain()
                .run_if(resource_exists::<Assets<Mesh>>)
                .run_if(resource_exists::<WorldInstanceSpawner>),
        );
}

/// Visibility of one level.
#[derive(Debug, Clone, PartialEq)]
enum Shown {
    Always,
    Never,
    /// Start and end margin of a [`VisibilityRange`].
    Within(std::ops::Range<f32>, std::ops::Range<f32>),
}

/// Visibility of every level of a model, the original first.
fn plan(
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

/// Mesh and primitive index of a mesh that came out of a glTF file.
fn primitive_of(label: &str) -> Option<(u32, u32)> {
    let (mesh, primitive) = label.strip_prefix("Mesh")?.split_once("/Primitive")?;
    Some((mesh.parse().ok()?, primitive.parse().ok()?))
}

/// The simplified version of a mesh.
fn build_mesh(source: &Mesh, part: &LodPartMesh) -> Option<Mesh> {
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
    Some(mesh)
}

/// Undoes what [`attach`] did to a model.
fn release(commands: &mut Commands, attached: &LodAttached) {
    for &entity in &attached.spawned {
        if let Ok(mut entity) = commands.get_entity(entity) {
            entity.try_despawn();
        }
    }
    for &(entity, level) in &attached.meshes {
        if level != 0 {
            continue;
        }
        if let Ok(mut entity) = commands.get_entity(entity) {
            entity
                .try_remove::<(LodLevel, LodOf, VisibilityRange)>()
                .try_insert(Visibility::Inherited);
        }
    }
}

fn detach(removed: On<Remove<ModelLod>>, attached: Query<&LodAttached>, mut commands: Commands) {
    let Ok(attached) = attached.get(removed.entity) else {
        return;
    };
    release(&mut commands, attached);
    commands
        .entity(removed.entity)
        .try_remove::<(LodAttached, LodApplied)>();
}

/// Starts over for the models whose lod changed.
fn refresh(
    mut lod_events: MessageReader<AssetEvent<MgeLod>>,
    mut mesh_events: MessageReader<AssetEvent<MgeLodMeshes>>,
    lods: Res<Assets<MgeLod>>,
    lod_meshes: Res<Assets<MgeLodMeshes>>,
    roots: Query<(Entity, &ModelLod, &LodAttached)>,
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
    for (entity, lod, attached) in &roots {
        if changed.contains(&lod.0.id()) {
            release(&mut commands, attached);
            commands
                .entity(entity)
                .try_remove::<(LodAttached, LodApplied)>();
        }
    }
}

type Primitive<'a> = (
    &'a Mesh3d,
    &'a Transform,
    &'a ChildOf,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a MeshMaterial3d<MgeShaderMaterial>>,
);

/// Gives every model whose scene is in the world the meshes of its levels.
fn attach(
    mut commands: Commands,
    roots: Query<(Entity, &ModelLod, &WorldInstance, Option<&LodAttached>)>,
    spawner: Res<WorldInstanceSpawner>,
    server: Res<AssetServer>,
    lods: Res<Assets<MgeLod>>,
    lod_meshes: Res<Assets<MgeLodMeshes>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut cache: ResMut<LodMeshCache>,
    children: Query<&Children>,
    foreign: Query<(), Or<(With<MgeEntity>, With<LodModelRoot>, With<LodCopyOf>)>>,
    primitives: Query<Primitive>,
) {
    for (root, model, instance, attached) in &roots {
        if attached.is_some_and(|attached| attached.instance == **instance) {
            continue;
        }
        if !spawner.instance_is_ready(**instance) {
            continue;
        }
        let Some(lod) = lods.get(&model.0) else {
            continue;
        };
        // generated geometry that is still on its way
        let generated = match &lod.meshes {
            Some(handle) => match lod_meshes.get(handle) {
                Some(generated) => Some((handle.id(), &generated.def)),
                None if server.load_state(handle).is_failed() => None,
                None => continue,
            },
            None => None,
        };
        if let Some(attached) = attached {
            release(&mut commands, attached);
        }
        let mut state = LodAttached {
            instance: **instance,
            meshes: Vec::new(),
            spawned: Vec::new(),
            broken: false,
        };

        // primitives of the model, without those of entities below it
        let mut originals = Vec::new();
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

        let usable = !lod.def.has_generated()
            || generated.is_some_and(|(_, generated)| {
                generated.source_stamp == lod.def.source_stamp
                    && generated.levels.len() == lod.def.levels.len()
            });
        if !usable {
            warn!(
                "the detail levels of {} are out of date, open it in the editor to rebuild them",
                lod.def.source.as_str()
            );
            commands.entity(root).insert(state).remove::<LodApplied>();
            continue;
        }

        let mut stale = false;
        for &original in &originals {
            let Ok((mesh, transform, parent, standard, shader)) = primitives.get(original) else {
                continue;
            };
            commands.entity(original).insert((LodLevel(0), LodOf(root)));
            state.meshes.push((original, 0));
            let Some((generated_id, generated)) = generated else {
                continue;
            };
            let Some(index) = server
                .get_path(mesh.id())
                .and_then(|path| primitive_of(path.label()?))
            else {
                continue;
            };
            for (level, parts) in generated.levels.iter().enumerate() {
                let part = parts
                    .iter()
                    .find(|part| (part.mesh, part.primitive) == index);
                let level = (level + 1).min(u8::MAX as usize) as u8;
                let key = (generated_id, level, mesh.id());
                let handle = match (cache.0.get(&key), part) {
                    (Some(handle), _) => handle.clone(),
                    // a primitive without a simpler version stays as it is
                    (None, None) => mesh.0.clone(),
                    (None, Some(part)) => {
                        let Some(built) = meshes.get(mesh.id()).and_then(|m| build_mesh(m, part))
                        else {
                            stale = true;
                            continue;
                        };
                        let handle = meshes.add(built);
                        cache.0.insert(key, handle.clone());
                        handle
                    }
                };
                let mut copy = commands.spawn((
                    Name::new(LOD_MESH_NAME),
                    Mesh3d(handle),
                    *transform,
                    // hidden until its range is known
                    Visibility::Hidden,
                    LodLevel(level),
                    LodOf(root),
                    LodCopyOf(original),
                    ChildOf(parent.parent()),
                ));
                if let Some(material) = standard {
                    copy.insert(material.clone());
                }
                if let Some(material) = shader {
                    copy.insert(material.clone());
                }
                let copy = copy.id();
                state.meshes.push((copy, level));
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
            state.meshes.retain(|&(_, level)| level == 0);
            state.broken = true;
            commands.entity(root).insert(state).remove::<LodApplied>();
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
        commands.entity(root).insert(state).remove::<LodApplied>();
    }
}

/// Meshes of a hand made level, once its scene is in the world.
fn tag_model_level(
    ready: On<WorldInstanceReady>,
    level_roots: Query<&LodModelRoot>,
    children: Query<&Children>,
    with_mesh: Query<(), With<Mesh3d>>,
    mut attached: Query<&mut LodAttached>,
    mut commands: Commands,
) {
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
        attached.meshes.push((entity, level_root.level));
    }
}

/// Largest scale of a transform along its axes.
fn largest_scale(transform: &GlobalTransform) -> f32 {
    let axes = transform.affine().matrix3;
    axes.x_axis
        .length()
        .max(axes.y_axis.length())
        .max(axes.z_axis.length())
}

/// Keeps the ranges of every level in line with the settings.
fn apply(
    settings: Res<LodSettings>,
    lods: Res<Assets<MgeLod>>,
    roots: Query<(
        Entity,
        &ModelLod,
        &LodAttached,
        &GlobalTransform,
        Option<&LodBias>,
        Option<&LodOverride>,
        Option<&LodApplied>,
    )>,
    mut commands: Commands,
) {
    let all = settings.is_changed();
    for (root, model, attached, transform, bias, forced, applied) in &roots {
        let bias = settings.bias * bias.map_or(1.0, |bias| bias.0);
        let mut factor = (largest_scale(transform) * bias).max(1.0e-4);
        // a rotating model must not look like a rescaled one
        if let Some(applied) = applied
            && (applied.factor - factor).abs() <= applied.factor * 0.01
        {
            factor = applied.factor;
        }
        let now = LodApplied {
            factor,
            forced: match attached.broken {
                true => Some(LodOverride::Off),
                false => forced.copied(),
            },
            meshes: attached.meshes.len(),
        };
        if !all && applied == Some(&now) {
            continue;
        }
        let Some(lod) = lods.get(&model.0) else {
            continue;
        };
        let levels = plan(&lod.def, &settings, factor, now.forced);
        for &(entity, level) in &attached.meshes {
            let Ok(mut entity) = commands.get_entity(entity) else {
                continue;
            };
            match levels.get(level as usize) {
                Some(Shown::Within(start, end)) => {
                    let range = VisibilityRange {
                        start_margin: start.clone(),
                        end_margin: end.clone(),
                        use_aabb: false,
                    };
                    entity.try_insert((range, Visibility::Inherited));
                }
                Some(Shown::Always) => {
                    entity
                        .try_remove::<VisibilityRange>()
                        .try_insert(Visibility::Inherited);
                }
                Some(Shown::Never) | None => {
                    entity
                        .try_remove::<VisibilityRange>()
                        .try_insert(Visibility::Hidden);
                }
            }
        }
        commands.entity(root).try_insert(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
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
        let mesh = build_mesh(&source, &part).unwrap();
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
        assert!(build_mesh(&source, &stale).is_none());
    }

    #[test]
    fn the_world_folder_is_found_from_the_model() {
        let path = AssetPath::from("project://demo/models/trees/oak.lod.ron");
        let root = sidecar_root(&path, &"models/trees/oak.glb".into());
        assert_eq!(root.to_string(), "project://demo");
    }
}
