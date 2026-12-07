//! The collider workspace: one model on an empty stage and the collision
//! shapes that are generated for it.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};
use std::time::{Duration, Instant};

use bevy::asset::LoadState;
use bevy::gizmos::transform_gizmo::{
    TransformGizmoFocus, TransformGizmoState, TransformGizmoSystems,
};
use bevy::gltf::{GltfAssetLabel, GltfMeshName};
use bevy::light::AmbientLight;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy::world_serialization::{WorldAssetRoot, WorldInstanceReady};
use mge_collider::{Baked, PartMesh, PartSkin};
use mge_format::{
    Algorithm, AssetRef, BakedGeometry, BoneRestDef, ColliderAssetDef, ManualShape, PartKey,
    PartRule, ShapeOrigin, SourceStamp, TransformDef,
};
use mge_runtime::{MapRoot, paths::resolve};

use crate::{
    camera::ViewportCamera,
    preview::{GizmoProxy, project_root},
    project::ColliderDoc,
    state::Editor,
    workspace::{self, Workspace},
};

/// Pause after the last change before the shapes are generated again.
const BAKE_DELAY: Duration = Duration::from_millis(200);
const CLICK_SLOP: f32 = 4.0;
/// Distance in pixels a click may miss a hull point by.
const VERTEX_REACH: f32 = 10.0;
const STAGE_COLOR: Color = Color::srgb(0.16, 0.17, 0.19);
const SELECTED_COLOR: Color = Color::srgb(1.0, 0.6, 0.1);
const VERTEX_COLOR: Color = Color::srgb(1.0, 1.0, 1.0);

/// What is selected in the collider workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Picked {
    #[default]
    None,
    /// Index into the part rules of the file.
    Part(usize),
    /// Index into the hand placed shapes.
    Manual(usize),
}

/// A part of the staged model.
pub struct PartInfo {
    pub key: PartKey,
    pub triangles: usize,
    /// Bones move the part, so its shapes can follow them.
    pub skinned: bool,
}

pub struct ColliderState {
    /// Index of the open file in the project.
    pub open: Option<usize>,
    pub picked: Picked,
    /// Selected point of the selected hand placed hull.
    pub vertex: Option<usize>,
    pub auto_bake: bool,
    pub bake_requested: bool,
    pub show_model: bool,
    /// Draws the shapes over the model instead of behind its surface.
    pub on_top: bool,
    /// Parts of the staged model, empty until it is loaded.
    pub parts: Vec<PartInfo>,
    /// Bones of the staged model and where they rest, in model space.
    pub bones: Vec<BoneRestDef>,
    /// The model file is not the one the shapes were generated from.
    pub model_changed: bool,
    pub load_failed: bool,
    meshes: Arc<Vec<PartMesh>>,
    stamp: SourceStamp,
    /// The file of the model is still being read for its stamp.
    stamping: Option<crate::jobs::Job<SourceStamp>>,
    bounds: Option<(Vec3, Vec3)>,
    job: Option<Job>,
}

impl Default for ColliderState {
    fn default() -> Self {
        Self {
            open: None,
            picked: Picked::None,
            vertex: None,
            auto_bake: true,
            bake_requested: false,
            show_model: true,
            on_top: true,
            parts: Vec::new(),
            bones: Vec::new(),
            model_changed: false,
            load_failed: false,
            meshes: Arc::default(),
            stamp: SourceStamp::default(),
            stamping: None,
            bounds: None,
            job: None,
        }
    }
}

impl ColliderState {
    pub fn baking(&self) -> bool {
        self.job.is_some()
    }

    pub fn loaded(&self) -> bool {
        !self.parts.is_empty()
    }

    /// Center and size of the staged model.
    pub fn frame(&self) -> Option<(Vec3, f32)> {
        let (min, max) = self.bounds?;
        Some(((min + max) * 0.5, (max - min).length().max(0.01)))
    }

    fn unstage(&mut self) {
        self.parts.clear();
        self.bones.clear();
        self.meshes = Arc::default();
        self.stamping = None;
        self.bounds = None;
        self.model_changed = false;
        self.load_failed = false;
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

struct Job {
    receiver: Mutex<Receiver<Baked>>,
    cancel: Arc<AtomicBool>,
    doc: usize,
    started: Instant,
}

impl Editor {
    pub fn collider_doc(&self) -> Option<&ColliderDoc> {
        self.project.colliders.get(self.collider.open?)
    }

    pub fn collider_doc_mut(&mut self) -> Option<&mut ColliderDoc> {
        self.project.colliders.get_mut(self.collider.open?)
    }

    /// Opens the collider file at `path` in its workspace. A missing one is made for `model`.
    pub fn open_collider(&mut self, path: &AssetRef, model: &AssetRef, scene: u32) {
        let index = self.project.collider(path, model, scene);
        self.show_collider(index);
        self.workspace = Workspace::Collider;
        workspace::remember(&self.project.root, self.workspace);
    }

    pub fn show_collider(&mut self, index: usize) {
        if self.collider.open != Some(index) {
            self.collider.open = Some(index);
            self.collider.picked = Picked::None;
            self.collider.vertex = None;
        }
    }

    /// Changes the open collider file as one undo step.
    pub fn edit_collider(&mut self, coalesce: bool, change: impl FnOnce(&mut ColliderAssetDef)) {
        let Some(doc) = self.collider_doc_mut() else {
            return;
        };
        let parts = doc.def.parts.clone();
        doc.checkpoint(coalesce);
        change(&mut doc.def);
        if doc.settle() {
            if doc.def.parts != parts {
                doc.stale = Some(Instant::now());
            }
            doc.refresh_manual();
        }
        self.note_bone_rests();
    }

    /// Writes down where the bones rest that the shapes follow, a game moves
    /// the shapes by how far a bone is away from there.
    pub fn note_bone_rests(&mut self) {
        let staged = std::mem::take(&mut self.collider.bones);
        if let Some(doc) = self.collider_doc_mut() {
            let def = &doc.def;
            let mut names: Vec<&String> = (def.parts.iter().map(|rule| &rule.bone))
                .chain(def.manual.iter().map(|shape| &shape.bone))
                .chain(def.baked.iter().map(|shape| &shape.bone))
                .flatten()
                .collect();
            names.sort();
            names.dedup();
            // without the model on the stage the rests of the file stay
            let rest = |name: &String| {
                let of =
                    |bones: &[BoneRestDef]| bones.iter().find(|bone| bone.name == *name).cloned();
                of(&staged).or_else(|| of(&def.bones))
            };
            let bones: Vec<BoneRestDef> = names.into_iter().filter_map(rest).collect();
            if bones != def.bones {
                doc.def.bones = bones;
                doc.dirty = true;
            }
        }
        self.collider.bones = staged;
    }

    pub fn bake_collider(&mut self) {
        if let Some(doc) = self.collider_doc_mut() {
            doc.stale = Some(Instant::now());
            self.collider.bake_requested = true;
        }
    }

    pub fn add_manual_shape(&mut self, name: &str, geometry: BakedGeometry) {
        let center = self.collider.frame().map_or(Vec3::ZERO, |frame| frame.0);
        let shape = ManualShape {
            name: name.to_string(),
            pose: TransformDef::from_translation(center),
            geometry,
            bone: None,
        };
        self.edit_collider(false, |def| def.manual.push(shape));
        if let Some(doc) = self.collider_doc() {
            self.collider.picked = Picked::Manual(doc.def.manual.len() - 1);
            self.collider.vertex = None;
        }
    }

    /// Copies a hand placed shape, a bit to the side so both can be seen.
    pub fn duplicate_manual_shape(&mut self, index: usize) {
        let Some(mut shape) = self
            .collider_doc()
            .and_then(|doc| doc.def.manual.get(index))
            .cloned()
        else {
            return;
        };
        shape.name.push_str(" copy");
        shape.pose.translation.x += self.collider.frame().map_or(0.1, |frame| frame.1 * 0.05);
        self.edit_collider(false, |def| def.manual.push(shape));
        if let Some(doc) = self.collider_doc() {
            self.collider.picked = Picked::Manual(doc.def.manual.len() - 1);
            self.collider.vertex = None;
        }
    }

    pub fn remove_manual_shape(&mut self, index: usize) {
        self.edit_collider(false, |def| {
            if index < def.manual.len() {
                def.manual.remove(index);
            }
        });
        self.collider.picked = Picked::None;
        self.collider.vertex = None;
    }

    /// Takes a point out of a hand placed hull, as long as a volume is left.
    pub fn remove_hull_point(&mut self, shape: usize, point: usize) {
        self.edit_collider(false, |def| {
            let Some(BakedGeometry::Hull { points, indices }) =
                def.manual.get_mut(shape).map(|shape| &mut shape.geometry)
            else {
                return;
            };
            let mut rest = points.clone();
            if point < rest.len() {
                rest.remove(point);
            }
            if let Some((hull, faces)) = mge_collider::rehull(&rest) {
                *points = hull;
                *indices = faces;
            }
        });
        self.collider.vertex = None;
    }

    /// Turns the generated hulls of a part into hand placed ones that can be edited.
    pub fn convert_to_manual(&mut self, part: usize) {
        let Some(doc) = self.collider_doc() else {
            return;
        };
        let Some(rule) = doc.def.parts.get(part) else {
            return;
        };
        let label = mge_collider::part_label(&rule.part);
        let origin = ShapeOrigin::Part(part as u32);
        let shapes: Vec<ManualShape> = doc
            .def
            .baked
            .iter()
            .filter(|shape| shape.origin == origin)
            .enumerate()
            .map(|(index, shape)| ManualShape {
                name: format!("{label} {}", index + 1),
                pose: shape.pose,
                geometry: shape.geometry.clone(),
                bone: shape.bone.clone(),
            })
            .collect();
        if shapes.is_empty() {
            return;
        }
        let first = doc.def.manual.len();
        self.edit_collider(false, |def| {
            def.manual.extend(shapes);
            def.parts[part].algorithm = Algorithm::None;
            def.baked.retain(|shape| shape.origin != origin);
        });
        if let Some(doc) = self.collider_doc_mut() {
            doc.rewire();
            doc.refresh_manual();
        }
        self.collider.picked = Picked::Manual(first);
        self.collider.vertex = None;
    }
}

/// The model that is shown in the collider workspace.
#[derive(Component)]
struct Stage {
    doc: usize,
    source: AssetRef,
    scene: u32,
    handle: Handle<bevy::world_serialization::WorldAsset>,
    ready: bool,
    extracted: bool,
    /// Mesh entity of every part, in the order of the parts.
    entities: Vec<Entity>,
}

/// Stands in for the selected shape or hull point so the gizmo can move it.
#[derive(Component)]
struct Grip;

#[derive(Default, Reflect, GizmoConfigGroup)]
struct StageGizmos;

pub fn plugin(app: &mut App) {
    app.init_gizmo_group::<StageGizmos>()
        .add_systems(
            Update,
            (stage, extract, bake, dress_camera, pick, hold_grip, draw).chain(),
        )
        .add_systems(PostUpdate, drag_grip.after(TransformGizmoSystems));
}

fn staged(editor: &Editor) -> bool {
    editor.workspace == Workspace::Collider
}

/// Puts the model of the open file on the stage and hides the map meanwhile.
fn stage(
    mut commands: Commands,
    mut editor: ResMut<Editor>,
    server: Res<AssetServer>,
    mut stages: Query<(Entity, &Stage, &mut Visibility), Without<MapRoot>>,
    mut maps: Query<&mut Visibility, With<MapRoot>>,
) {
    let active = staged(&editor);
    // the other stage hides the map as well
    let map = if editor.staging() {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut visibility in &mut maps {
        if *visibility != map {
            *visibility = map;
        }
    }

    let wanted = editor.collider_doc().filter(|_| active).map(|doc| {
        (
            editor.collider.open.unwrap_or_default(),
            doc.def.source.clone(),
            doc.def.scene,
        )
    });
    let mut kept = false;
    for (entity, stage, mut visibility) in &mut stages {
        let fits = wanted.as_ref().is_some_and(|(doc, source, scene)| {
            stage.doc == *doc && stage.source == *source && stage.scene == *scene
        });
        if !fits {
            commands.entity(entity).despawn();
            editor.collider.unstage();
            continue;
        }
        kept = true;
        let wanted = if editor.collider.show_model {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
        if !editor.collider.load_failed
            && matches!(server.load_state(&stage.handle), LoadState::Failed(_))
        {
            editor.collider.load_failed = true;
        }
    }
    let Some((doc, source, scene)) = wanted.filter(|_| !kept) else {
        return;
    };
    if source.as_str().is_empty() {
        editor.collider.load_failed = true;
        return;
    }

    editor.collider.unstage();
    let file = editor.project.root.join(source.as_str());
    editor.collider.stamping = Some(crate::jobs::Job::quiet("stamp", move |_| {
        let bytes = std::fs::read(file).map_err(|error| error.to_string())?;
        Ok(mge_collider::stamp(&bytes))
    }));
    let handle = server
        .load(GltfAssetLabel::Scene(scene as usize).from_asset(resolve(&project_root(), &source)));
    commands
        .spawn((
            Stage {
                doc,
                source,
                scene,
                handle: handle.clone(),
                ready: false,
                extracted: false,
                entities: Vec::new(),
            },
            WorldAssetRoot(handle),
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

/// Reads the triangles of the staged model, one part per mesh that is drawn.
fn extract(
    mut editor: ResMut<Editor>,
    mut stages: Query<(Entity, &mut Stage)>,
    children: Query<&Children>,
    parents: Query<&ChildOf>,
    nodes: StageNodes,
    skins: Query<&SkinnedMesh>,
    bindposes: Res<Assets<SkinnedMeshInverseBindposes>>,
    meshes: Res<Assets<Mesh>>,
) {
    let Ok((root, mut stage)) = stages.single_mut() else {
        return;
    };
    if !stage.ready || stage.extracted {
        return;
    }
    // what is made from the model is compared with the stamp of its file
    if let Some(stamping) = &editor.collider.stamping {
        let Some(stamp) = stamping.poll() else {
            return;
        };
        editor.collider.stamp = stamp.unwrap_or_default();
        editor.collider.stamping = None;
    }
    // model space, the same space the runtime places the shapes in
    let in_model = |entity: Entity| {
        let mut matrix = Mat4::IDENTITY;
        for entity in std::iter::once(entity).chain(parents.iter_ancestors(entity)) {
            if entity == root {
                break;
            }
            if let Ok((transform, ..)) = nodes.get(entity) {
                matrix = transform.to_matrix() * matrix;
            }
        }
        matrix
    };
    let mut parts: Vec<PartMesh> = Vec::new();
    let mut bones: Vec<BoneRestDef> = Vec::new();
    let mut entities = Vec::new();
    for entity in children.iter_descendants_depth_first(root) {
        let Ok((_, Some(mesh3d), mesh_name, name)) = nodes.get(entity) else {
            continue;
        };
        let Some(mesh) = meshes.get(&mesh3d.0) else {
            // not loaded yet, the next frame tries again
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
        let skinned = match skins.get(entity) {
            Ok(skinned) => {
                let Some(inverse) = bindposes.get(&skinned.inverse_bindposes) else {
                    // not loaded yet, the next frame tries again
                    return;
                };
                let joints: Vec<Mat4> = skinned
                    .joints
                    .iter()
                    .map(|joint| in_model(*joint))
                    .collect();
                for (joint, rest) in skinned.joints.iter().zip(&joints) {
                    let Ok((.., Some(name))) = nodes.get(*joint) else {
                        continue;
                    };
                    if bones.iter().all(|bone| bone.name != name.as_str()) {
                        let rest = Transform::from_matrix(*rest);
                        bones.push(BoneRestDef {
                            name: name.to_string(),
                            pose: TransformDef {
                                translation: rest.translation,
                                rotation: rest.rotation,
                                scale: rest.scale,
                            },
                        });
                    }
                }
                skin_of(mesh, skinned, &joints, inverse, &parents, &nodes)
            }
            Err(_) => None,
        };
        let (vertices, skin) = match skinned {
            Some((vertices, skin)) if vertices.len() == positions.len() => (vertices, Some(skin)),
            _ => {
                let matrix = in_model(entity);
                let place =
                    |position: &[f32; 3]| matrix.transform_point3(Vec3::from_array(*position));
                (positions.iter().map(place).collect(), None)
            }
        };
        let flat: Vec<u32> = match mesh.indices() {
            Some(Indices::U32(indices)) => indices.clone(),
            Some(Indices::U16(indices)) => indices.iter().map(|index| u32::from(*index)).collect(),
            None => (0..vertices.len() as u32).collect(),
        };
        let indices: Vec<[u32; 3]> = flat
            .chunks_exact(3)
            .map(|triangle| [triangle[0], triangle[1], triangle[2]])
            .collect();

        let label = mesh3d
            .0
            .path()
            .and_then(|path| path.label().map(str::to_owned));
        let (mesh_index, primitive) = label
            .as_deref()
            .and_then(parse_label)
            .unwrap_or((parts.len() as u32, 0));
        let instance = parts
            .iter()
            .filter(|part| part.key.mesh == mesh_index && part.key.primitive == primitive)
            .count() as u32;
        let name = mesh_name
            .map(|name| name.0.clone())
            .or_else(|| name.map(|name| name.to_string()))
            .unwrap_or_default();
        parts.push(PartMesh {
            key: PartKey {
                mesh: mesh_index,
                primitive,
                instance,
                name,
            },
            vertices,
            indices,
            skin,
        });
        entities.push(entity);
    }
    stage.extracted = true;
    stage.entities = entities;

    let all: Vec<Vec3> = parts
        .iter()
        .flat_map(|part| part.vertices.iter().copied())
        .collect();
    let bounds = all
        .iter()
        .copied()
        .fold(None, |bounds, point| match bounds {
            None => Some((point, point)),
            Some((min, max)) => Some((point.min(min), point.max(max))),
        });

    let stamp = editor.collider.stamp;
    let state = &mut editor.collider;
    state.parts = parts
        .iter()
        .map(|part| PartInfo {
            key: part.key.clone(),
            triangles: part.indices.len(),
            skinned: part.skin.is_some(),
        })
        .collect();
    state.bones = bones;
    state.bounds = bounds;
    state.meshes = Arc::new(parts);
    editor.focus_requested = true;

    let keys: Vec<PartKey> = editor
        .collider
        .parts
        .iter()
        .map(|part| part.key.clone())
        .collect();
    let mut changed = false;
    if let Some(doc) = editor.collider_doc_mut() {
        let mut added = false;
        for key in keys {
            match doc
                .def
                .parts
                .iter_mut()
                .find(|rule| rule.part.same_part(&key))
            {
                Some(rule) => rule.part.name = key.name,
                None => {
                    doc.def.parts.push(PartRule::new(key));
                    added = true;
                }
            }
        }
        if added || (doc.def.baked.is_empty() && doc.stale.is_none()) {
            doc.stale = Some(Instant::now());
        }
        let known = doc.def.source_stamp != SourceStamp::default();
        changed = known && doc.def.source_stamp != stamp && !doc.def.baked.is_empty();
    }
    editor.collider.model_changed = changed;
    editor.note_bone_rests();
}

type StageNodes<'w, 's> = Query<
    'w,
    's,
    (
        &'static Transform,
        Option<&'static Mesh3d>,
        Option<&'static GltfMeshName>,
        Option<&'static Name>,
    ),
>;

/// The vertices where the bones hold them at rest, and what moves them.
fn skin_of(
    mesh: &Mesh,
    skinned: &SkinnedMesh,
    joints: &[Mat4],
    inverse: &[Mat4],
    parents: &Query<&ChildOf>,
    nodes: &StageNodes,
) -> Option<(Vec<Vec3>, PartSkin)> {
    let VertexAttributeValues::Float32x3(positions) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?
    else {
        return None;
    };
    let VertexAttributeValues::Uint16x4(indices) = mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX)?
    else {
        return None;
    };
    let VertexAttributeValues::Float32x4(weights) = mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT)?
    else {
        return None;
    };
    if indices.len() != positions.len() || weights.len() != positions.len() {
        return None;
    }
    let skinning: Vec<Mat4> = joints
        .iter()
        .zip(inverse)
        .map(|(joint, inverse)| *joint * *inverse)
        .collect();
    let mut vertices = Vec::with_capacity(positions.len());
    let mut vertex_bones = Vec::with_capacity(positions.len());
    for ((position, indices), weights) in positions.iter().zip(indices).zip(weights) {
        let position = Vec3::from_array(*position);
        let mut placed = Vec3::ZERO;
        let mut total = 0.0;
        let mut strongest = (0, 0.0);
        for (joint, weight) in indices.iter().zip(weights) {
            let Some(matrix) = skinning.get(usize::from(*joint)) else {
                continue;
            };
            placed += matrix.transform_point3(position) * *weight;
            total += *weight;
            if *weight > strongest.1 {
                strongest = (u32::from(*joint), *weight);
            }
        }
        if total <= 0.0 {
            return None;
        }
        vertices.push(placed / total);
        vertex_bones.push(strongest.0);
    }
    let name = |joint: &Entity| match nodes.get(*joint) {
        Ok((.., Some(name))) => name.to_string(),
        _ => String::new(),
    };
    // the bone above is the next joint up, whatever lies between them
    let above = |joint: &Entity| {
        parents
            .iter_ancestors(*joint)
            .find_map(|parent| skinned.joints.iter().position(|joint| *joint == parent))
    };
    let skin = PartSkin {
        bones: skinned.joints.iter().map(name).collect(),
        parents: skinned.joints.iter().map(above).collect(),
        vertex_bones,
    };
    Some((vertices, skin))
}

/// Reads `Mesh3/Primitive1`.
fn parse_label(label: &str) -> Option<(u32, u32)> {
    let (mesh, primitive) = label.split_once('/')?;
    Some((
        mesh.strip_prefix("Mesh")?.parse().ok()?,
        primitive.strip_prefix("Primitive")?.parse().ok()?,
    ))
}

/// Generates the shapes in the background once the rules stopped changing.
fn bake(mut editor: ResMut<Editor>) {
    if let Some(job) = editor.collider.job.take() {
        let received = match job.receiver.lock() {
            Ok(receiver) => receiver.try_recv(),
            Err(_) => Err(TryRecvError::Disconnected),
        };
        match received {
            Err(TryRecvError::Empty) => {
                // a change during the bake makes its result worthless
                let outdated = editor
                    .project
                    .colliders
                    .get(job.doc)
                    .and_then(|doc| doc.stale)
                    .is_some_and(|stale| stale > job.started);
                if outdated {
                    job.cancel.store(true, Ordering::Relaxed);
                }
                editor.collider.job = Some(job);
                return;
            }
            Ok(baked) => {
                let stamp = editor.collider.stamp;
                editor.collider.model_changed = false;
                if let Some(doc) = editor.project.colliders.get_mut(job.doc) {
                    doc.def.baked = baked.shapes;
                    doc.def.source_stamp = stamp;
                    doc.warnings = baked.warnings;
                    doc.dirty = true;
                    doc.rewire();
                    doc.refresh_manual();
                    if doc.stale.is_some_and(|stale| stale <= job.started) {
                        doc.stale = None;
                    }
                }
                editor.note_bone_rests();
            }
            // a cancelled bake ends without a result
            Err(TryRecvError::Disconnected) => {}
        }
    }

    if !staged(&editor) || !editor.collider.loaded() {
        return;
    }
    let ready = editor
        .collider_doc()
        .and_then(|doc| doc.stale)
        .is_some_and(|stale| {
            editor.collider.bake_requested
                || (editor.collider.auto_bake && stale.elapsed() >= BAKE_DELAY)
        });
    let (Some(index), true) = (editor.collider.open, ready) else {
        return;
    };
    let Some(def) = editor.collider_doc().map(|doc| doc.def.clone()) else {
        return;
    };
    let parts = editor.collider.meshes.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = mpsc::channel();
    let stop = cancel.clone();
    std::thread::spawn(move || {
        if let Ok(baked) = mge_collider::bake(&def, &parts, &stop) {
            let _ = sender.send(baked);
        }
    });
    editor.collider.bake_requested = false;
    editor.collider.job = Some(Job {
        receiver: Mutex::new(receiver),
        cancel,
        doc: index,
        started: Instant::now(),
    });
}

/// Gives the stage its plain background and an even light.
fn dress_camera(
    mut commands: Commands,
    editor: Res<Editor>,
    mut cameras: Query<(Entity, &mut Camera, Has<AmbientLight>), With<ViewportCamera>>,
    mut store: ResMut<GizmoConfigStore>,
) {
    let active = editor.staging();
    for (entity, mut camera, lit) in &mut cameras {
        let dressed = matches!(camera.clear_color, ClearColorConfig::Custom(_));
        let wanted = crate::vfx_stage::backdrop(&editor).unwrap_or(STAGE_COLOR);
        let fits = matches!(camera.clear_color, ClearColorConfig::Custom(color) if color == wanted);
        if active && !fits {
            camera.clear_color = ClearColorConfig::Custom(wanted);
        } else if !active && dressed {
            camera.clear_color = ClearColorConfig::Default;
        }
        if active && !lit {
            commands.entity(entity).insert(AmbientLight {
                brightness: 500.0,
                ..default()
            });
        } else if !active && lit {
            commands.entity(entity).remove::<AmbientLight>();
        }
    }
    let bias = if editor.collider.on_top { -1.0 } else { -0.01 };
    if store.config::<StageGizmos>().0.depth_bias != bias {
        store.config_mut::<StageGizmos>().0.depth_bias = bias;
    }
}

/// Selects the shape, hull point or model part under the cursor.
fn pick(
    mut editor: ResMut<Editor>,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    gizmo: Res<TransformGizmoState>,
    stages: Query<&Stage>,
    mut ray_cast: MeshRayCast,
    mut pressed_at: Local<Option<Vec2>>,
) {
    if !staged(&editor) {
        *pressed_at = None;
        return;
    }
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    if mouse.just_pressed(MouseButton::Left) {
        let free = editor.viewport_hovered && gizmo.hovered_axis.is_none() && !gizmo.active;
        *pressed_at = free.then_some(cursor);
    }
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let Some(start) = pressed_at.take() else {
        return;
    };
    if start.distance(cursor) > CLICK_SLOP {
        return;
    }
    let (camera, camera_transform) = *camera;
    let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
        return;
    };
    let Some(doc) = editor.collider_doc() else {
        return;
    };

    // points of the selected hull come first, they sit on its surface
    if let Picked::Manual(index) = editor.collider.picked
        && let Some(shape) = doc.def.manual.get(index)
        && let BakedGeometry::Hull { points, .. } = &shape.geometry
    {
        let near = points
            .iter()
            .enumerate()
            .filter_map(|(point, local)| {
                let world = shape.pose.rotation * *local + shape.pose.translation;
                let screen = camera.world_to_viewport(camera_transform, world).ok()?;
                Some((point, screen.distance(cursor)))
            })
            .filter(|(_, distance)| *distance <= VERTEX_REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((point, _)) = near {
            editor.collider.vertex = Some(point);
            return;
        }
    }

    let shape = doc
        .def
        .baked
        .iter()
        .filter_map(|shape| {
            let distance = mge_collider::ray_shape(ray.origin, *ray.direction, shape)?;
            Some((shape.origin, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(origin, _)| match origin {
            ShapeOrigin::Part(part) => Picked::Part(part as usize),
            ShapeOrigin::Manual(manual) => Picked::Manual(manual as usize),
        });
    let part = || {
        let stage = stages.single().ok()?;
        let (hit, _) = ray_cast
            .cast_ray(ray, &MeshRayCastSettings::default())
            .first()?;
        let part = stage.entities.iter().position(|entity| entity == hit)?;
        let key = &editor.collider.parts.get(part)?.key;
        let rule = doc
            .def
            .parts
            .iter()
            .position(|rule| rule.part.same_part(key))?;
        Some(Picked::Part(rule))
    };
    let picked = shape.or_else(part).unwrap_or_default();
    editor.collider.picked = picked;
    editor.collider.vertex = None;
}

/// Where the gizmo has to sit for the current selection.
fn grip_pose(editor: &Editor) -> Option<Transform> {
    let Picked::Manual(index) = editor.collider.picked else {
        return None;
    };
    let shape = editor.collider_doc()?.def.manual.get(index)?;
    let pose = shape.pose;
    if let Some(vertex) = editor.collider.vertex
        && let BakedGeometry::Hull { points, .. } = &shape.geometry
    {
        let point = points.get(vertex)?;
        return Some(Transform::from_translation(
            pose.rotation * *point + pose.translation,
        ));
    }
    Some(Transform {
        translation: pose.translation,
        rotation: pose.rotation,
        scale: Vec3::ONE,
    })
}

fn hold_grip(
    mut commands: Commands,
    editor: Res<Editor>,
    state: Res<TransformGizmoState>,
    mut grips: Query<(Entity, &mut Transform), With<Grip>>,
) {
    let wanted = grip_pose(&editor).filter(|_| staged(&editor));
    let Some(wanted) = wanted else {
        for (entity, _) in &grips {
            commands.entity(entity).despawn();
        }
        return;
    };
    let Ok((_, mut transform)) = grips.single_mut() else {
        commands.spawn((Grip, GizmoProxy, TransformGizmoFocus, wanted));
        return;
    };
    if !state.active && *transform != wanted {
        *transform = wanted;
    }
}

/// Shape and selection at the start of a gizmo drag.
struct Drag {
    index: usize,
    vertex: Option<usize>,
    start: ManualShape,
}

/// Writes the pose of the grip into the shape while the gizmo drags it.
fn drag_grip(
    mut editor: ResMut<Editor>,
    state: Res<TransformGizmoState>,
    grips: Query<&Transform, With<Grip>>,
    mut drag: Local<Option<Drag>>,
) {
    let grip = state
        .entity
        .filter(|_| state.active)
        .and_then(|entity| grips.get(entity).ok());
    let Some(grip) = grip else {
        let Some(drag) = drag.take() else {
            return;
        };
        if let Some(doc) = editor.collider_doc_mut() {
            doc.settle();
        }
        // the hull was built again, the point may have another index now
        if drag.vertex.is_some() {
            let moved = grips.single().ok().map(|grip| grip.translation);
            let shape = editor
                .collider_doc()
                .and_then(|doc| doc.def.manual.get(drag.index));
            let vertex = moved.zip(shape).and_then(|(moved, shape)| {
                let BakedGeometry::Hull { points, .. } = &shape.geometry else {
                    return None;
                };
                let local = shape.pose.rotation.inverse() * (moved - shape.pose.translation);
                points
                    .iter()
                    .enumerate()
                    .map(|(index, point)| (index, point.distance(local)))
                    .filter(|(_, distance)| *distance < 1e-3)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(index, _)| index)
            });
            editor.collider.vertex = vertex;
        }
        return;
    };

    if drag.is_none() {
        let Picked::Manual(index) = editor.collider.picked else {
            return;
        };
        let vertex = editor.collider.vertex;
        let Some(doc) = editor.collider_doc_mut() else {
            return;
        };
        let Some(start) = doc.def.manual.get(index).cloned() else {
            return;
        };
        doc.checkpoint(false);
        *drag = Some(Drag {
            index,
            vertex,
            start,
        });
    }
    let Some(drag) = drag.as_ref() else {
        return;
    };
    let mut shape = drag.start.clone();
    match (drag.vertex, &drag.start.geometry) {
        (Some(vertex), BakedGeometry::Hull { points, .. }) => {
            let pose = drag.start.pose;
            let mut moved = points.clone();
            if let Some(point) = moved.get_mut(vertex) {
                *point = pose.rotation.inverse() * (grip.translation - pose.translation);
            }
            let Some((points, indices)) = mge_collider::rehull(&moved) else {
                return;
            };
            shape.geometry = BakedGeometry::Hull { points, indices };
        }
        _ => {
            shape.pose.translation = grip.translation;
            shape.pose.rotation = grip.rotation;
            shape.geometry = scaled(&drag.start.geometry, grip.scale.abs());
        }
    }
    let index = drag.index;
    if let Some(doc) = editor.collider_doc_mut()
        && doc
            .def
            .manual
            .get(index)
            .is_some_and(|current| *current != shape)
    {
        doc.def.manual[index] = shape;
        doc.refresh_manual();
    }
}

/// Folds a scale into a shape, poses carry none.
fn scaled(geometry: &BakedGeometry, scale: Vec3) -> BakedGeometry {
    let radial = scale.x.max(scale.z);
    match geometry {
        BakedGeometry::Box { size } => BakedGeometry::Box {
            size: *size * scale,
        },
        BakedGeometry::Sphere { radius } => BakedGeometry::Sphere {
            radius: radius * scale.max_element(),
        },
        BakedGeometry::Capsule { radius, height } => BakedGeometry::Capsule {
            radius: radius * radial,
            height: (height * scale.y).max(radius * radial * 2.0),
        },
        BakedGeometry::Cylinder { radius, height } => BakedGeometry::Cylinder {
            radius: radius * radial,
            height: height * scale.y,
        },
        BakedGeometry::Hull { points, indices } => BakedGeometry::Hull {
            points: points.iter().map(|point| *point * scale).collect(),
            indices: indices.clone(),
        },
        other => other.clone(),
    }
}

/// A color per shape so neighbouring hulls can be told apart.
fn shape_color(index: usize) -> Color {
    Color::hsl((index as f32 * 137.5) % 360.0, 0.75, 0.6)
}

fn draw(editor: Res<Editor>, mut gizmos: Gizmos<StageGizmos>) {
    if !staged(&editor) {
        return;
    }
    let Some(doc) = editor.collider_doc() else {
        return;
    };
    let picked = editor.collider.picked;
    for (index, (shape, edges)) in doc.def.baked.iter().zip(&doc.wires).enumerate() {
        let selected = match shape.origin {
            ShapeOrigin::Part(part) => picked == Picked::Part(part as usize),
            ShapeOrigin::Manual(manual) => picked == Picked::Manual(manual as usize),
        };
        let color = if selected {
            SELECTED_COLOR
        } else {
            shape_color(index)
        };
        for [from, to] in edges {
            gizmos.line(*from, *to, color);
        }
    }

    let Picked::Manual(index) = picked else {
        return;
    };
    let Some(shape) = doc.def.manual.get(index) else {
        return;
    };
    let BakedGeometry::Hull { points, .. } = &shape.geometry else {
        return;
    };
    for (point, local) in points.iter().enumerate() {
        let world = shape.pose.rotation * *local + shape.pose.translation;
        let size = world.distance(editor.camera_position) * 0.008;
        let color = if editor.collider.vertex == Some(point) {
            SELECTED_COLOR
        } else {
            VERTEX_COLOR
        };
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            gizmos.line(world - axis * size, world + axis * size, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn skinned_vertices_rest_where_the_bones_hold_them() {
        let mut world = World::new();
        let hip = world
            .spawn((Name::new("hip"), Transform::from_xyz(0.0, 1.0, 0.0)))
            .id();
        // something between two bones does not break their order
        let between = world.spawn((Transform::default(), ChildOf(hip))).id();
        let knee = world
            .spawn((
                Name::new("knee"),
                Transform::from_xyz(0.0, -0.5, 0.0),
                ChildOf(between),
            ))
            .id();
        let skinned = SkinnedMesh {
            joints: vec![hip, knee],
            ..default()
        };
        // the mesh was bound with the hip on the ground
        let joints = [
            Mat4::from_translation(Vec3::Y),
            Mat4::from_translation(Vec3::Y * 0.5),
        ];
        let inverse = [
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::Y * -0.5).inverse(),
        ];
        let mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![[0.0, 0.0, 0.0], [1.0, -0.5, 0.0]],
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_JOINT_INDEX,
            VertexAttributeValues::Uint16x4(vec![[0, 1, 0, 0], [0, 1, 0, 0]]),
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_JOINT_WEIGHT,
            vec![[1.0, 0.0, 0.0, 0.0], [0.25, 0.75, 0.0, 0.0]],
        );
        let (vertices, skin) = world
            .run_system_once(move |parents: Query<&ChildOf>, nodes: StageNodes| {
                skin_of(&mesh, &skinned, &joints, &inverse, &parents, &nodes)
            })
            .unwrap()
            .unwrap();
        assert!(vertices[0].abs_diff_eq(Vec3::Y, 1e-6), "{vertices:?}");
        assert!(
            vertices[1].abs_diff_eq(Vec3::new(1.0, 0.5, 0.0), 1e-6),
            "{vertices:?}"
        );
        assert_eq!(skin.bones, ["hip", "knee"]);
        assert_eq!(skin.parents, [None, Some(0)]);
        assert_eq!(skin.vertex_bones, [0, 1]);
    }

    #[test]
    fn gltf_labels_name_mesh_and_primitive() {
        assert_eq!(parse_label("Mesh3/Primitive1"), Some((3, 1)));
        assert_eq!(parse_label("Scene0"), None);
    }

    #[test]
    fn a_scale_is_folded_into_the_shape() {
        let capsule = BakedGeometry::Capsule {
            radius: 0.5,
            height: 2.0,
        };
        assert_eq!(
            scaled(&capsule, Vec3::new(2.0, 1.0, 1.0)),
            BakedGeometry::Capsule {
                radius: 1.0,
                height: 2.0
            }
        );
        let cube = BakedGeometry::Box { size: Vec3::ONE };
        assert_eq!(
            scaled(&cube, Vec3::new(1.0, 2.0, 3.0)),
            BakedGeometry::Box {
                size: Vec3::new(1.0, 2.0, 3.0)
            }
        );
    }
}
