//! The level of detail workspace: one model alone in the viewport, drawn with
//! fewer triangles the further the camera is away.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};
use std::time::{Duration, Instant};

use bevy::asset::LoadState;
use bevy::camera::primitives::Aabb;
use bevy::gltf::GltfAssetLabel;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::world_serialization::{WorldAssetRoot, WorldInstanceReady};
use mge_format::{
    AssetRef, LodAssetDef, LodLevelDef, LodMeshesDef, LodSource, SimplifyDef, SourceStamp,
};
use mge_lod::SourceMesh;
use mge_runtime::{
    LOD_MESH_NAME, LodBias, LodLevel, LodOverride, MapRoot, MgeLod, MgeLodMeshes, ModelLod,
    paths::resolve,
};

use crate::{
    preview::project_root,
    project::LodDoc,
    state::Editor,
    workspace::{self, Workspace},
};

/// How long the levels have to rest before their geometry is made again.
const GENERATE_DELAY: Duration = Duration::from_millis(200);
/// Closest the preview gets to the model.
const MIN_DISTANCE: f32 = 0.01;

/// Share of the triangles the levels of a new file keep.
const DEFAULT_RATIOS: [f32; 2] = [0.5, 0.25];

/// Colors the levels are marked with in the scene, the original first.
const LEVEL_COLORS: [Color; 5] = [
    Color::srgb(0.3, 0.9, 0.4),
    Color::srgb(0.95, 0.85, 0.2),
    Color::srgb(1.0, 0.55, 0.15),
    Color::srgb(0.95, 0.3, 0.3),
    Color::srgb(0.75, 0.4, 0.95),
];

pub fn level_color(level: usize) -> Color {
    LEVEL_COLORS[level.min(LEVEL_COLORS.len() - 1)]
}

/// What the workspace shows besides the file itself.
pub struct LodState {
    /// Index into the lod files of the project.
    pub open: Option<usize>,
    /// Level picked in the list, counted from the first one after the original.
    pub picked: Option<usize>,
    /// Level the preview stays at, it follows the camera when not set.
    pub pinned: Option<u8>,
    /// Distance the preview pretends the camera is at.
    pub simulated: Option<f32>,
    pub auto_generate: bool,
    pub generate_requested: bool,
    /// How the impostor of a model or prefab is baked, as far as it was looked at.
    pub impostor_setups: HashMap<AssetRef, crate::impostor::Setup>,
    pub impostor_requested: bool,
    /// Impostors that wait to be baked.
    pub impostor_queue: Vec<crate::impostor::Job>,
    pub impostor_baking: bool,
    pub impostor_error: Option<String>,
    pub load_failed: bool,
    /// Triangles of the model as it was imported.
    pub triangles: usize,
    /// Radius of the model around its origin.
    pub radius: f32,
    bounds: Option<(Vec3, Vec3)>,
    meshes: Option<Arc<Vec<SourceMesh>>>,
    stamp: SourceStamp,
    /// The file of the model is still being read for its stamp.
    stamping: Option<crate::jobs::Job<SourceStamp>>,
    job: Option<Job>,
}

impl Default for LodState {
    fn default() -> Self {
        Self {
            open: None,
            picked: None,
            pinned: None,
            simulated: None,
            auto_generate: true,
            generate_requested: false,
            impostor_setups: HashMap::default(),
            impostor_requested: false,
            impostor_queue: Vec::new(),
            impostor_baking: false,
            impostor_error: None,
            load_failed: false,
            triangles: 0,
            radius: 0.0,
            bounds: None,
            meshes: None,
            stamp: SourceStamp::default(),
            stamping: None,
            job: None,
        }
    }
}

struct Job {
    receiver: Mutex<Receiver<LodMeshesDef>>,
    cancel: Arc<AtomicBool>,
    doc: usize,
    stamp: SourceStamp,
    started: Instant,
}

impl LodState {
    /// Whether the meshes of the model are there.
    pub fn loaded(&self) -> bool {
        self.meshes.is_some()
    }

    pub fn generating(&self) -> bool {
        self.job.is_some()
    }

    /// Center and size of the model, for the camera.
    pub fn frame(&self) -> Option<(Vec3, f32)> {
        let (min, max) = self.bounds?;
        Some(((min + max) * 0.5, (max - min).length().max(0.01)))
    }

    fn unstage(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.stamping = None;
        self.meshes = None;
        self.bounds = None;
        self.triangles = 0;
        self.radius = 0.0;
        self.load_failed = false;
    }
}

impl Editor {
    pub fn lod_doc(&self) -> Option<&LodDoc> {
        self.project.lods.get(self.lod.open?)
    }

    pub fn lod_doc_mut(&mut self) -> Option<&mut LodDoc> {
        self.project.lods.get_mut(self.lod.open?)
    }

    /// Shows the file at `index` in the workspace.
    pub fn show_lod_doc(&mut self, index: usize) {
        if self.lod.open != Some(index) {
            self.lod.open = Some(index);
            self.lod.picked = None;
            self.lod.pinned = None;
        }
    }

    /// Opens the detail levels of `model` in their workspace, a new file is made when there is none.
    pub fn open_lod(&mut self, path: &AssetRef, model: &AssetRef, scene: u32) {
        let index = self.project.lod(path, model, scene);
        self.show_lod_doc(index);
        self.workspace = Workspace::Lod;
        workspace::remember(&self.project.root, self.workspace);
    }

    /// Changes the open file as one undo step.
    pub fn edit_lod(&mut self, coalesce: bool, change: impl FnOnce(&mut LodAssetDef)) {
        let Some(doc) = self.lod_doc_mut() else {
            return;
        };
        doc.checkpoint(coalesce);
        change(&mut doc.def);
        doc.settle();
    }

    /// Distance the model on the stage is drawn for.
    pub fn lod_distance(&self) -> f32 {
        self.lod.simulated.unwrap_or(self.camera_position.length())
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (tidy, stage, extract, generate, publish, pin, draw_levels).chain(),
    );
}

fn staged(editor: &Editor) -> bool {
    editor.workspace == Workspace::Lod
}

/// The model on the stage.
#[derive(Component)]
struct Stage {
    doc: usize,
    source: AssetRef,
    scene: u32,
    handle: Handle<bevy::world_serialization::WorldAsset>,
    ready: bool,
    extracted: bool,
}

/// Keeps what is picked inside the levels that exist.
fn tidy(mut editor: ResMut<Editor>) {
    let editor = editor.bypass_change_detection();
    if editor
        .lod
        .open
        .is_some_and(|open| open >= editor.project.lods.len())
    {
        editor.lod.open = None;
    }
    if editor.lod.open.is_none() && staged(editor) && !editor.project.lods.is_empty() {
        editor.lod.open = Some(0);
    }
    let levels = editor.lod_doc().map_or(0, |doc| doc.def.levels.len());
    if editor.lod.picked.is_some_and(|picked| picked >= levels) {
        editor.lod.picked = levels.checked_sub(1);
    }
    if editor
        .lod
        .pinned
        .is_some_and(|pinned| pinned as usize > levels)
    {
        editor.lod.pinned = None;
    }
}

fn stage(
    mut commands: Commands,
    mut editor: ResMut<Editor>,
    server: Res<AssetServer>,
    stages: Query<(Entity, &Stage), Without<MapRoot>>,
) {
    let editor = editor.bypass_change_detection();
    let wanted = editor.lod_doc().filter(|_| staged(editor)).map(|doc| {
        (
            editor.lod.open.unwrap_or(0),
            doc.def.source.clone(),
            doc.def.scene,
        )
    });
    let mut standing = false;
    for (entity, stage) in &stages {
        let fits = wanted.as_ref().is_some_and(|(doc, source, scene)| {
            (stage.doc, &stage.source, stage.scene) == (*doc, source, *scene)
        });
        if !fits {
            commands.entity(entity).despawn();
            editor.lod.unstage();
            continue;
        }
        standing = true;
        if matches!(
            server.get_load_state(&stage.handle),
            Some(LoadState::Failed(_))
        ) {
            editor.lod.load_failed = true;
        }
    }
    let Some((doc, source, scene)) = wanted else {
        return;
    };
    if standing {
        return;
    }
    editor.lod.unstage();
    if source.as_str().is_empty() {
        editor.lod.load_failed = true;
        return;
    }
    let file = editor.project.root.join(source.as_str());
    editor.lod.stamping = Some(crate::jobs::Job::quiet("stamp", move |_| {
        let bytes = std::fs::read(file).map_err(|error| error.to_string())?;
        Ok(mge_collider::stamp(&bytes))
    }));
    let root = project_root();
    let handle =
        server.load(GltfAssetLabel::Scene(scene as usize).from_asset(resolve(&root, &source)));
    let lod: Handle<MgeLod> = server.load(resolve(&root, &editor.project.lods[doc].path));
    commands
        .spawn((
            Stage {
                doc,
                source,
                scene,
                handle: handle.clone(),
                ready: false,
                extracted: false,
            },
            WorldAssetRoot(handle),
            ModelLod(lod),
            Transform::default(),
            Visibility::default(),
        ))
        .with_child((
            DirectionalLight {
                illuminance: 6000.0,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_xyz(3.0, 6.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
        ))
        .observe(
            |ready: On<WorldInstanceReady>, mut stages: Query<&mut Stage>| {
                if let Ok(mut stage) = stages.get_mut(ready.entity) {
                    stage.ready = true;
                }
            },
        );
}

/// Reads the meshes of the model once it stands on the stage.
fn extract(
    mut editor: ResMut<Editor>,
    mut stages: Query<(Entity, &mut Stage)>,
    children: Query<&Children>,
    parents: Query<&ChildOf>,
    nodes: Query<(&Transform, Option<&Mesh3d>, Option<&Name>)>,
    meshes: Res<Assets<Mesh>>,
) {
    let Ok((root, mut stage)) = stages.single_mut() else {
        return;
    };
    if !stage.ready || stage.extracted {
        return;
    }
    // what is made from the model is compared with the stamp of its file
    if let Some(stamping) = &editor.lod.stamping {
        let Some(stamp) = stamping.poll() else {
            return;
        };
        editor.lod.stamp = stamp.unwrap_or_default();
        editor.lod.stamping = None;
    }
    let made_for_lod = |entity: Entity| {
        nodes
            .get(entity)
            .is_ok_and(|(_, _, name)| name.is_some_and(|name| name.as_str() == LOD_MESH_NAME))
    };
    let mut found: Vec<SourceMesh> = Vec::new();
    let mut bounds: Option<(Vec3, Vec3)> = None;
    let mut radius = 0.0f32;
    for entity in children.iter_descendants_depth_first(root) {
        let Ok((transform, Some(mesh3d), _)) = nodes.get(entity) else {
            continue;
        };
        // the levels themselves are not what they are made from
        if made_for_lod(entity) || parents.iter_ancestors(entity).any(made_for_lod) {
            continue;
        }
        let Some(mesh) = meshes.get(&mesh3d.0) else {
            // still loading, the next frame tries again
            return;
        };
        if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            continue;
        }
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            continue;
        };
        let mut matrix = transform.to_matrix();
        for ancestor in parents.iter_ancestors(entity) {
            if ancestor == root {
                break;
            }
            if let Ok((transform, _, _)) = nodes.get(ancestor) {
                matrix = transform.to_matrix() * matrix;
            }
        }
        for position in positions {
            let point = matrix.transform_point3(Vec3::from_array(*position));
            radius = radius.max(point.length());
            bounds = Some(match bounds {
                Some((min, max)) => (min.min(point), max.max(point)),
                None => (point, point),
            });
        }
        let label = mesh3d
            .0
            .path()
            .and_then(|path| path.label().map(str::to_owned));
        let Some((mesh_index, primitive)) = label.as_deref().and_then(parse_label) else {
            continue;
        };
        // a mesh used by several nodes is simplified once
        if found
            .iter()
            .any(|mesh| (mesh.mesh, mesh.primitive) == (mesh_index, primitive))
        {
            continue;
        }
        let normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(normals)) if normals.len() == positions.len() => {
                normals.clone()
            }
            _ => Vec::new(),
        };
        let indices = match mesh.indices() {
            Some(Indices::U32(indices)) => indices.clone(),
            Some(Indices::U16(indices)) => indices.iter().map(|index| u32::from(*index)).collect(),
            None => (0..positions.len() as u32).collect(),
        };
        // positions stay as stored, the levels index the vertices of the mesh
        found.push(SourceMesh {
            mesh: mesh_index,
            primitive,
            positions: positions.clone(),
            normals,
            indices,
        });
    }
    if found.is_empty() {
        return;
    }
    stage.extracted = true;
    let editor = editor.bypass_change_detection();
    editor.lod.triangles = found.iter().map(SourceMesh::triangles).sum();
    editor.lod.radius = radius;
    editor.lod.bounds = bounds;
    editor.lod.meshes = Some(Arc::new(found));
    editor.focus_requested = true;
    let stamp = editor.lod.stamp;
    if let Some(doc) = editor.project.lods.get_mut(stage.doc) {
        if std::mem::take(&mut doc.seed) && doc.def.levels.is_empty() {
            let distances = mge_lod::auto_distances(radius, DEFAULT_RATIOS.len());
            doc.def.levels = DEFAULT_RATIOS
                .iter()
                .zip(distances)
                .map(|(&ratio, distance)| LodLevelDef {
                    distance,
                    source: LodSource::Auto(SimplifyDef { ratio, ..default() }),
                })
                .collect();
            doc.dirty = true;
            doc.revision += 1;
            doc.stale = Some(Instant::now());
        }
        // the model changed on disk since the levels were made
        if doc.def.has_generated() && doc.def.source_stamp != stamp && doc.stale.is_none() {
            doc.stale = Some(Instant::now());
        }
    }
}

/// Index of mesh and primitive out of a label like `Mesh3/Primitive1`.
fn parse_label(label: &str) -> Option<(u32, u32)> {
    let (mesh, primitive) = label.split_once('/')?;
    Some((
        mesh.strip_prefix("Mesh")?.parse().ok()?,
        primitive.strip_prefix("Primitive")?.parse().ok()?,
    ))
}

/// Makes the geometry of the levels in the background.
fn generate(mut editor: ResMut<Editor>) {
    let editor = editor.bypass_change_detection();
    if let Some(job) = editor.lod.job.take() {
        let result = job.receiver.lock().ok().map(|receiver| receiver.try_recv());
        let doc = editor.project.lods.get_mut(job.doc);
        match (result, doc) {
            (Some(Err(TryRecvError::Empty)), Some(doc)) => {
                // the levels changed meanwhile, the result would be thrown away
                if doc.stale.is_some_and(|stale| stale > job.started) {
                    job.cancel.store(true, Ordering::Relaxed);
                } else {
                    editor.lod.job = Some(job);
                    return;
                }
            }
            (Some(Ok(made)), Some(doc)) => {
                doc.meshes = made;
                doc.def.source_stamp = job.stamp;
                doc.dirty = true;
                doc.revision += 1;
                if doc.stale.is_some_and(|stale| stale <= job.started) {
                    doc.stale = None;
                }
            }
            _ => {}
        }
    }
    if !staged(editor) {
        return;
    }
    let (Some(index), Some(meshes)) = (editor.lod.open, editor.lod.meshes.clone()) else {
        return;
    };
    let requested = std::mem::take(&mut editor.lod.generate_requested);
    let auto = editor.lod.auto_generate;
    let stamp = editor.lod.stamp;
    let Some(doc) = editor.project.lods.get_mut(index) else {
        return;
    };
    if requested && doc.stale.is_none() {
        doc.stale = Some(Instant::now());
    }
    let due = doc
        .stale
        .is_some_and(|stale| requested || (auto && stale.elapsed() >= GENERATE_DELAY));
    if !due {
        return;
    }
    let def = doc.def.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        if let Ok(made) = mge_lod::generate(&def, &meshes, stamp, &stop) {
            let _ = sender.send(made);
        }
    });
    editor.lod.job = Some(Job {
        receiver: Mutex::new(receiver),
        cancel,
        doc: index,
        stamp,
        started: Instant::now(),
    });
}

/// What of a file the running game was last given.
struct Published {
    handle: Handle<MgeLod>,
    revision: Option<u64>,
    meshes: Option<Handle<MgeLodMeshes>>,
}

/// Hands the open files to the runtime, so the scene shows them before they are saved.
fn publish(
    editor: Res<Editor>,
    server: Res<AssetServer>,
    mut lods: ResMut<Assets<MgeLod>>,
    mut lod_meshes: ResMut<Assets<MgeLodMeshes>>,
    mut published: Local<HashMap<AssetRef, Published>>,
) {
    let root = project_root();
    published.retain(|path, _| editor.project.lods.iter().any(|doc| doc.path == *path));
    for doc in &editor.project.lods {
        let entry = published
            .entry(doc.path.clone())
            .or_insert_with(|| Published {
                handle: server.load(resolve(&root, &doc.path)),
                // what is on disk is what the loader reads
                revision: (!doc.dirty).then_some(doc.revision),
                meshes: None,
            });
        if entry.revision == Some(doc.revision) || !doc.fresh() {
            continue;
        }
        if matches!(
            server.get_load_state(&entry.handle),
            Some(LoadState::Loading)
        ) {
            continue;
        }
        entry.revision = Some(doc.revision);
        let meshes = doc.def.has_generated().then(|| {
            let kept = entry.meshes.take().filter(|handle| {
                lod_meshes
                    .get(handle)
                    .is_some_and(|meshes| meshes.def == doc.meshes)
            });
            kept.unwrap_or_else(|| {
                lod_meshes.add(MgeLodMeshes {
                    def: doc.meshes.clone(),
                })
            })
        });
        entry.meshes = meshes.clone();
        let models = doc
            .def
            .levels
            .iter()
            .filter_map(|level| match &level.source {
                LodSource::Model { source, scene } => Some(server.load(
                    GltfAssetLabel::Scene(*scene as usize).from_asset(resolve(&root, source)),
                )),
                LodSource::Auto(_) => None,
            })
            .collect();
        let _ = lods.insert(
            entry.handle.id(),
            MgeLod {
                def: doc.def.clone(),
                meshes,
                models,
            },
        );
    }
}

/// Holds the model on the stage at the level and the distance of the preview.
fn pin(
    mut commands: Commands,
    editor: Res<Editor>,
    stages: Query<(Entity, Option<&LodOverride>, Option<&LodBias>), With<Stage>>,
) {
    // stretching the switch distances stands in for moving the camera
    let bias = editor.lod.simulated.map(|simulated| {
        let camera = editor.camera_position.length().max(MIN_DISTANCE);
        camera / simulated.max(MIN_DISTANCE)
    });
    for (entity, current, stretched) in &stages {
        match (bias, stretched) {
            (Some(bias), Some(stretched)) if stretched.0 == bias => {}
            (Some(bias), _) => {
                commands.entity(entity).insert(LodBias(bias));
            }
            (None, Some(_)) => {
                commands.entity(entity).remove::<LodBias>();
            }
            (None, None) => {}
        }
        let wanted = editor.lod.pinned.map(LodOverride::Force);
        if current.copied() == wanted {
            continue;
        }
        match wanted {
            Some(wanted) => commands.entity(entity).insert(wanted),
            None => commands.entity(entity).remove::<LodOverride>(),
        };
    }
}

/// Marks every model of the scene with the color of the level it is drawn at.
fn draw_levels(
    editor: Res<Editor>,
    mut gizmos: Gizmos,
    meshes: Query<(&GlobalTransform, &Aabb, &LodLevel, &ViewVisibility)>,
) {
    if !editor.show_lod || editor.staging() {
        return;
    }
    for (transform, aabb, level, visible) in &meshes {
        if !visible.get() {
            continue;
        }
        let size = Vec3::from(aabb.half_extents) * 2.0;
        let local = Transform::from_translation(Vec3::from(aabb.center)).with_scale(size);
        gizmos.cube(*transform * local, level_color(level.0 as usize));
    }
}
