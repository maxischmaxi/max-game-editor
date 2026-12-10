//! Animation workspace: a model on a stage, its bones and the clip that plays on it.

use std::collections::HashSet;

use bevy::{
    asset::LoadState,
    camera::primitives::Aabb,
    gizmos::transform_gizmo::{
        TransformGizmoFocus, TransformGizmoMode, TransformGizmoSettings, TransformGizmoState,
        TransformGizmoSystems,
    },
    gltf::GltfAssetLabel,
    mesh::{morph::MorphWeights, skinning::SkinnedMesh},
    prelude::*,
    window::PrimaryWindow,
    world_serialization::{WorldAssetRoot, WorldInstanceReady},
};
use mge_anim::{
    BoneTransform, ClipBinding, CurveId, CurveKey, FIT_ANGLE, FIT_DISTANCE, KeyValues, RetargetRig,
    SAME_TIME, clip_time, curve_of_mut, eval, guess_humanoid, ik_chain, key_rotation, key_scale,
    key_times, key_translation, reduce_curve, retarget_clip, sample_clip, sample_track, solve_ik,
    world_pose,
};
use mge_format::{
    AnimClipDef, AssetRef, BoneTrackDef, HumanBone, IkChainDef, Interp, MorphTrackDef, RigDef,
    ScalarKey, TangentMode, Vec3Channel,
};
use mge_runtime::paths::resolve;

use crate::{
    anim_graph::MachineState,
    camera::ViewportCamera,
    gltf_anim,
    jobs::Job,
    preview::{GizmoProxy, project_root},
    project::{self, ClipDoc, Disk, RigDoc},
    state::Editor,
    workspace::{self, Workspace},
};

/// Cursor travel in pixels up to which a press and release count as a click.
const CLICK_SLOP: f32 = 4.0;
/// Distance in pixels within which a click selects a bone.
const BONE_REACH: f32 = 12.0;
const BONE_COLOR: Color = Color::srgb(0.75, 0.78, 0.82);
const PICKED_COLOR: Color = Color::srgb(1.0, 0.62, 0.2);

/// A node of the staged model a clip can move.
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    pub depth: usize,
    /// A mesh is bound to it.
    pub joint: bool,
    /// Where the model has it without any clip.
    pub rest: BoneTransform,
}

pub struct AnimState {
    /// What a thread is making of a clip.
    pub work: Option<ClipWork>,
    /// Model on the stage.
    pub model: Option<AssetRef>,
    pub scene: u32,
    /// Index of the open clip in the project.
    pub open: Option<usize>,
    /// Seconds into the clip.
    pub time: f32,
    pub playing: bool,
    pub speed: f32,
    /// Bones of the staged model, parents before their children. Empty until it is loaded.
    pub bones: Vec<Bone>,
    /// Shapes the meshes of the staged model blend into.
    pub shapes: Vec<Shape>,
    pub selected: Option<usize>,
    pub show_bones: bool,
    pub show_model: bool,
    pub load_failed: bool,
    /// Selected keys: index of their track and their time. Shapes count from [`MORPH`].
    pub keys: Vec<(usize, f32)>,
    /// Copied keys: their bone, how far after the first one they are, and their values.
    pub copied: Vec<(String, f32, KeyValues)>,
    /// Copied keys of shapes: mesh and target, how far after the first one, and the key.
    pub copied_shapes: Vec<(String, String, f32, ScalarKey)>,
    /// Mesh and target of the shape the curve view shows while no bone is selected.
    pub shape: Option<(String, String)>,
    /// The timeline shows the curves of the selected bone instead of all keys.
    pub graph: bool,
    /// Selected keys of those curves.
    pub curve_keys: Vec<CurveKey>,
    /// Which of the nine curves are drawn.
    pub curve_shown: [bool; 9],
    /// Times and values in view, with the bone they were chosen for. Fitted without.
    pub curve_view: Option<(usize, [f32; 4])>,
    /// Selected event of the open clip.
    pub event: Option<usize>,
    /// The animator in the graph.
    pub machine: MachineState,
    /// Moving the end of an ik chain turns the bones above it.
    pub ik: bool,
    /// The rig was changed last, undo and redo go through its history.
    pub rig_focus: bool,
    /// The inspector lists the body parts of the model.
    pub show_body: bool,
    /// The stage shows the T pose of the rig and the rotate tool turns its bones.
    pub t_pose_edit: bool,
    /// Moving a chain end by ik shows the pose and sets no keys.
    pub ik_preview: bool,
    pub preview: Option<IkPreview>,
    /// The time span the dopesheet shows, the whole clip without one.
    pub view: Option<(f32, f32)>,
    /// The dopesheet keeps the playhead in view while the clip plays.
    pub follow: bool,
    /// The ruler counts frames, not seconds.
    pub in_frames: bool,
    /// Only bones with this in their name have a row in the dopesheet.
    pub track_filter: String,
    /// Keys or an event are dragged in the dopesheet right now.
    pub key_drag: bool,
    /// Escape was pressed during such a drag, the dopesheet takes it back.
    pub cancel_drag: bool,
    pub clip_list: ClipList,
    pub bone_list: BoneList,
    /// The pointer is over a list that takes the arrows and delete itself.
    pub list_keys: bool,
    bounds: Option<(Vec3, Vec3)>,
}

/// What the tab with the clips remembers.
#[derive(Default)]
pub struct ClipList {
    pub query: String,
    pub focus_search: bool,
    /// Paths of the picked clips.
    pub picked: Vec<String>,
    /// Where a range picked with shift starts.
    pub anchor: Option<String>,
    /// Folded folders.
    pub closed: HashSet<String>,
    /// The open clip the list last followed.
    pub seen: Option<String>,
}

/// What the tab with the bones remembers.
#[derive(Default)]
pub struct BoneList {
    pub query: String,
    pub focus_search: bool,
    /// Names of the folded bones.
    pub closed: HashSet<String>,
    /// The selection the list last scrolled to.
    pub seen: Option<usize>,
}

impl Default for AnimState {
    fn default() -> Self {
        Self {
            work: None,
            model: None,
            scene: 0,
            open: None,
            time: 0.0,
            playing: false,
            speed: 1.0,
            bones: Vec::new(),
            shapes: Vec::new(),
            selected: None,
            show_bones: true,
            show_model: true,
            load_failed: false,
            keys: Vec::new(),
            copied: Vec::new(),
            copied_shapes: Vec::new(),
            shape: None,
            graph: false,
            curve_keys: Vec::new(),
            curve_shown: [true; 9],
            curve_view: None,
            event: None,
            machine: MachineState::default(),
            ik: true,
            rig_focus: false,
            show_body: false,
            t_pose_edit: false,
            ik_preview: false,
            preview: None,
            view: None,
            follow: true,
            in_frames: false,
            track_filter: String::new(),
            key_drag: false,
            cancel_drag: false,
            clip_list: ClipList::default(),
            bone_list: BoneList::default(),
            list_keys: false,
            bounds: None,
        }
    }
}

impl AnimState {
    /// Center and size of the model.
    pub fn frame(&self) -> Option<(Vec3, f32)> {
        let (min, max) = self.bounds?;
        Some(((min + max) * 0.5, (max - min).length().max(0.01)))
    }

    fn unstage(&mut self) {
        self.bones.clear();
        self.shapes.clear();
        self.selected = None;
        self.bounds = None;
        self.load_failed = false;
    }
}

impl Editor {
    pub fn clip_doc(&self) -> Option<&ClipDoc> {
        self.project.clips.get(self.anim.open?)
    }

    /// The open clip, or an empty one to read from.
    pub fn clip(&self) -> Option<&AnimClipDef> {
        self.clip_doc().map(|doc| &doc.def)
    }

    pub fn clip_doc_mut(&mut self) -> Option<&mut ClipDoc> {
        self.project.clips.get_mut(self.anim.open?)
    }

    /// How much of a shape the open clip shows at the playhead, what the model rests at
    /// when the clip has no say.
    pub fn shape_now(&self, shape: &Shape) -> f32 {
        let Some(clip) = self.clip() else {
            return shape.rest;
        };
        let track = clip
            .morph(&shape.mesh, &shape.target)
            .or_else(|| clip.morph("", &shape.target));
        track
            .and_then(|track| eval(&track.weight, clip_time(clip, self.anim.time)))
            .unwrap_or(shape.rest)
    }

    /// Whether the open clip has a key for a shape at the playhead.
    pub fn morph_keyed(&self, mesh: &str, target: &str) -> bool {
        let time = self.clip_frame(self.anim.time);
        self.clip()
            .and_then(|clip| clip.morph(mesh, target))
            .is_some_and(|track| {
                let keys = &track.weight.keys;
                keys.iter().any(|key| (key.t - time).abs() < SAME_TIME)
            })
    }

    /// Keys how much of a shape shows at the playhead.
    pub fn key_morph(&mut self, mesh: &str, target: &str, weight: f32) {
        if self.clip().is_none() || !weight.is_finite() {
            return;
        }
        let time = self.clip_frame(self.anim.time);
        self.edit_clip(true, |clip| {
            let keys = &mut clip.morph_mut(mesh, target).weight.keys;
            match keys.iter_mut().find(|key| (key.t - time).abs() < SAME_TIME) {
                Some(key) => key.v = weight,
                None => {
                    let at = keys.partition_point(|key| key.t < time);
                    let mut key = ScalarKey::new(time, weight);
                    key.interp = Interp::Linear;
                    keys.insert(at, key);
                }
            }
        });
    }

    /// Keys a shape at a time with what it shows there, and selects the key.
    pub fn key_morph_at(&mut self, mesh: &str, target: &str, time: f32) {
        let Some(clip) = self.clip() else { return };
        let time = self.clip_frame(time);
        let shapes = &self.anim.shapes;
        let rest = shapes
            .iter()
            .find(|shape| shape.mesh == mesh && shape.target == target)
            .map_or(0.0, |shape| shape.rest);
        let track = clip.morph(mesh, target);
        let weight = track
            .and_then(|track| eval(&track.weight, time))
            .unwrap_or(rest);
        let mut key = ScalarKey::new(time, weight);
        key.interp = Interp::Linear;
        let mut at = None;
        self.edit_clip(false, |clip| {
            mge_anim::put_scalar_key(&mut clip.morph_mut(mesh, target).weight, key);
            let found = |track: &MorphTrackDef| track.mesh == mesh && track.target == target;
            at = clip.morphs.iter().position(found);
        });
        if let Some(at) = at {
            self.anim.keys = vec![(MORPH + at, time)];
        }
    }

    /// Takes the key of a shape at the playhead away, its track with the last one.
    pub fn unkey_morph(&mut self, mesh: &str, target: &str) {
        if !self.morph_keyed(mesh, target) {
            return;
        }
        let time = self.clip_frame(self.anim.time);
        self.edit_clip(false, |clip| {
            let keys = &mut clip.morph_mut(mesh, target).weight.keys;
            keys.retain(|key| (key.t - time).abs() >= SAME_TIME);
            clip.morphs.retain(|track| !track.weight.keys.is_empty());
        });
    }

    /// Changes the open clip as one undo step. Changes in quick succession
    /// join into one when `coalesce` is set.
    pub fn edit_clip(&mut self, coalesce: bool, change: impl FnOnce(&mut AnimClipDef)) {
        self.anim.machine.focus = false;
        self.anim.rig_focus = false;
        if let Some(doc) = self.clip_doc_mut() {
            doc.checkpoint(coalesce);
            change(&mut doc.def);
            doc.settle();
        }
    }

    /// Remembers the open clip before a change that takes a while, a drag.
    pub fn begin_clip_change(&mut self) {
        self.anim.machine.focus = false;
        self.anim.rig_focus = false;
        if let Some(doc) = self.clip_doc_mut() {
            doc.checkpoint(false);
        }
    }

    /// Changes the open clip within a change that was begun.
    pub fn change_clip(&mut self, change: impl FnOnce(&mut AnimClipDef)) {
        if let Some(doc) = self.clip_doc_mut() {
            change(&mut doc.def);
            doc.touch();
        }
    }

    pub fn end_clip_change(&mut self) {
        if let Some(doc) = self.clip_doc_mut() {
            doc.settle();
        }
    }

    /// Index of the track the open clip has for the selected bone, or for the chosen shape
    /// when there is none: those count from [`MORPH`].
    pub fn curve_track(&self) -> Option<usize> {
        let clip = self.clip()?;
        if let Some(selected) = self.anim.selected {
            let bone = &self.anim.bones.get(selected)?.name;
            return clip.tracks.iter().position(|track| track.bone == *bone);
        }
        let (mesh, target) = self.anim.shape.as_ref()?;
        let found = |track: &MorphTrackDef| track.mesh == *mesh && track.target == *target;
        Some(MORPH + clip.morphs.iter().position(found)?)
    }

    /// Replaces dense keys by curves, on the track of the selected bone or on all.
    pub fn convert_to_curves(&mut self, all: bool) {
        let only = self.curve_track();
        if !all && only.is_none() {
            return;
        }
        // every track of a long clip takes a while, a thread fits them
        if all && !cfg!(test) {
            let Some(doc) = self.clip_doc() else {
                return;
            };
            let (path, revision, mut clip) = (doc.path.clone(), doc.revision, doc.def.clone());
            let job = Job::pooled("Fitting curves", crate::jobs::Priority::Soon, move |_| {
                clip.tracks.iter_mut().for_each(mge_anim::to_curves);
                Ok(clip)
            });
            self.anim.work = Some(ClipWork::Curves {
                job,
                path,
                revision,
            });
            return;
        }
        self.edit_clip(false, |clip| {
            for (index, track) in clip.tracks.iter_mut().enumerate() {
                if all || only == Some(index) {
                    mge_anim::to_curves(track);
                }
            }
        });
        // keys were selected by times that may be gone
        self.anim.keys.clear();
        self.anim.curve_keys.clear();
    }

    /// Changes the track of the selected bone by its selected curve keys.
    fn edit_curve_keys(&mut self, change: impl FnOnce(&mut mge_format::BoneTrackDef, &[CurveKey])) {
        let Some(index) = self.curve_track() else {
            return;
        };
        let keys = self.anim.curve_keys.clone();
        if keys.is_empty() {
            return;
        }
        self.edit_clip(false, |clip| {
            on_curve_track(clip, index, |track| change(track, &keys));
        });
    }

    pub fn delete_curve_keys(&mut self) {
        self.edit_curve_keys(mge_anim::delete_curve_keys);
        self.anim.curve_keys.clear();
    }

    pub fn set_curve_tangents(&mut self, mode: TangentMode) {
        self.edit_curve_keys(|track, keys| mge_anim::set_tangent_mode(track, keys, mode));
    }

    pub fn set_curve_interp(&mut self, interp: Interp) {
        self.edit_curve_keys(|track, keys| mge_anim::set_interp(track, keys, interp));
    }

    /// Puts a key onto a curve of the selected bone and selects it.
    pub fn insert_curve_key(&mut self, id: CurveId, time: f32) {
        let Some(index) = self.curve_track() else {
            return;
        };
        let time = self.clip_frame(time);
        self.edit_clip(false, |clip| {
            on_curve_track(clip, index, |track| {
                mge_anim::insert_curve_key(track, id, time)
            });
        });
        self.anim.curve_keys = vec![(id, time)];
    }

    /// Drops the keys the shown curves of the selected bone run the same without.
    pub fn reduce_curves(&mut self) {
        let Some(index) = self.curve_track() else {
            return;
        };
        let shown = self.anim.curve_shown;
        let mut gone = 0;
        self.edit_clip(false, |clip| {
            for id in CurveId::ALL {
                if !shown[id.index()] {
                    continue;
                }
                let tolerance = match id.channel {
                    mge_anim::Channel::Rotation => FIT_ANGLE,
                    _ => FIT_DISTANCE,
                };
                on_curve_track(clip, index, |track| {
                    if let Some(curve) = curve_of_mut(track, id) {
                        gone += reduce_curve(curve, tolerance);
                    }
                });
            }
        });
        self.anim.curve_keys.clear();
        self.status = format!("removed {gone} key(s)");
    }

    /// Puts an event onto the frame nearest to `time` and selects it.
    pub fn add_event(&mut self, time: f32) {
        if self.clip().is_none() {
            return;
        }
        let time = self.clip_frame(time);
        self.edit_clip(false, |clip| {
            clip.events.push(mge_format::AnimEventDef {
                time,
                name: "event".to_owned(),
                value: mge_format::EventValue::None,
            });
        });
        self.anim.event = self.clip().map(|clip| clip.events.len() - 1);
    }

    pub fn delete_event(&mut self) {
        let Some(index) = self.anim.event.take() else {
            return;
        };
        if self.clip().is_some_and(|clip| index < clip.events.len()) {
            self.edit_clip(false, |clip| {
                clip.events.remove(index);
            });
        }
    }

    /// Takes root motion from a bone, guessing the bone when none is named yet.
    pub fn set_root_motion(&mut self, mode: mge_format::RootMotionMode, bone: Option<String>) {
        let Some(clip) = self.clip() else {
            return;
        };
        let moves = |track: &&mge_format::BoneTrackDef| {
            !matches!(track.translation, mge_format::Vec3Channel::Rest)
        };
        let named = |track: &&mge_format::BoneTrackDef| {
            let name = track.bone.to_lowercase();
            name.contains("hips") || name.contains("pelvis") || name.contains("root")
        };
        let guess = || {
            let tracks = &clip.tracks;
            let found = tracks.iter().filter(moves).find(named);
            found
                .or_else(|| tracks.iter().find(moves))
                .map(|track| track.bone.clone())
        };
        let bone = bone
            .or_else(|| Some(clip.root_motion.bone.clone()).filter(|bone| !bone.is_empty()))
            .or_else(guess)
            .unwrap_or_default();
        self.edit_clip(false, |clip| {
            clip.root_motion = mge_format::RootMotionDef { bone, mode };
        });
    }

    /// The time of the frame nearest to `time`, within the open clip.
    pub fn clip_frame(&self, time: f32) -> f32 {
        let Some(clip) = self.clip() else {
            return 0.0;
        };
        let time = if clip.frame_rate > 0.0 {
            (time * clip.frame_rate).round() / clip.frame_rate
        } else {
            time
        };
        time.clamp(0.0, clip.duration.max(0.0))
    }

    /// Where the selected bone rests, and where the open clip has it now.
    fn bone_now(&self) -> Option<(String, BoneTransform)> {
        let bone = self.anim.bones.get(self.anim.selected?)?;
        let clip = self.clip()?;
        let now = match clip.track(&bone.name) {
            Some(track) => sample_track(track, clip_time(clip, self.anim.time), bone.rest),
            None => bone.rest,
        };
        Some((bone.name.clone(), now))
    }

    /// Keys the pose of the selected bone at the playhead.
    pub fn key_bone(&mut self) {
        let Some((name, now)) = self.bone_now() else {
            return;
        };
        let time = self.clip_frame(self.anim.time);
        self.anim.time = time;
        self.edit_clip(false, |clip| {
            let track = clip.track_mut(&name);
            key_translation(track, time, now.translation);
            key_rotation(track, time, now.rotation);
            key_scale(track, time, now.scale);
        });
    }

    /// Sets the selected bone to a pose and keys what differs from where it was.
    pub fn pose_bone(&mut self, coalesce: bool, pose: BoneTransform) {
        let Some((name, now)) = self.bone_now() else {
            return;
        };
        let time = self.clip_frame(self.anim.time);
        self.anim.time = time;
        self.edit_clip(coalesce, |clip| {
            let track = clip.track_mut(&name);
            if pose.translation != now.translation {
                key_translation(track, time, pose.translation);
            }
            if pose.rotation != now.rotation {
                key_rotation(track, time, pose.rotation);
            }
            if pose.scale != now.scale {
                key_scale(track, time, pose.scale);
            }
        });
    }

    /// Rig of the staged model, once something asked to change or show it.
    pub fn rig(&self) -> Option<&RigDef> {
        let path = RigDef::path_for(self.anim.model.as_ref()?);
        let doc = self.project.rigs.iter().find(|doc| doc.path == path)?;
        Some(&doc.def)
    }

    /// Reads the rig of the staged model, so `rig` has it.
    pub fn load_rig(&mut self) {
        if let Some(model) = self.anim.model.clone() {
            self.project.rig(&model, self.anim.scene);
        }
    }

    pub fn rig_doc(&self) -> Option<&RigDoc> {
        let path = RigDef::path_for(self.anim.model.as_ref()?);
        self.project.rigs.iter().find(|doc| doc.path == path)
    }

    pub fn rig_doc_mut(&mut self) -> Option<&mut RigDoc> {
        let path = RigDef::path_for(self.anim.model.as_ref()?);
        self.project.rigs.iter_mut().find(|doc| doc.path == path)
    }

    /// Changes the rig of the staged model as a step of its history, named `label`.
    /// Changes of the same name in quick succession join into one when `coalesce` is set.
    pub fn edit_rig(&mut self, label: &str, coalesce: bool, change: impl FnOnce(&mut RigDef)) {
        let Some(model) = self.anim.model.clone() else {
            return;
        };
        let index = self.project.rig(&model, self.anim.scene);
        let doc = &mut self.project.rigs[index];
        let before = doc.def.clone();
        change(&mut doc.def);
        if doc.def == before {
            return;
        }
        doc.dirty = true;
        doc.history.record(doc.def.clone(), label, coalesce);
        // undo takes back what was changed last
        self.anim.machine.focus = false;
        self.anim.rig_focus = true;
    }

    /// The ik chain that ends at the selected bone.
    pub fn ik_chain(&self) -> Option<&IkChainDef> {
        let bone = self.anim.bones.get(self.anim.selected?)?;
        let chains = &self.rig()?.ik_chains;
        chains.iter().find(|chain| chain.tip == bone.name)
    }

    /// A chain of two bones that ends at the selected bone, as far up as the skeleton goes.
    pub fn add_ik_chain(&mut self) {
        let Some(bone) = self
            .anim
            .selected
            .and_then(|bone| self.anim.bones.get(bone))
        else {
            return;
        };
        let (name, length) = (bone.name.clone(), bone.depth.min(2) as u32);
        if length == 0 || self.ik_chain().is_some() {
            return;
        }
        self.edit_rig("Add IK chain", false, |rig| {
            rig.ik_chains
                .push(IkChainDef::new(name.clone(), name, length));
        });
    }

    /// Rotations that bring the selected bone to `target`, by its ik chain. `target` is in the
    /// space the bones without a parent are in.
    fn ik_rotations(&self, target: Vec3) -> Option<Vec<(String, Quat)>> {
        let chain = self.ik_chain()?;
        let clip = self.clip()?;
        let bones = &self.anim.bones;
        let parents: Vec<Option<usize>> = bones.iter().map(|bone| bone.parent).collect();
        let names: Vec<&str> = bones.iter().map(|bone| bone.name.as_str()).collect();
        let rest: Vec<BoneTransform> = bones.iter().map(|bone| bone.rest).collect();
        let mut pose = rest.clone();
        let binding = ClipBinding::new(clip, &names);
        let time = clip_time(clip, self.anim.time);
        sample_clip(clip, &binding, time, &rest, 1.0, &mut pose);

        let links = ik_chain(&parents, self.anim.selected?, chain.length as usize);
        let pole = chain
            .pole
            .as_ref()
            .and_then(|pole| names.iter().position(|name| name == pole))
            .map(|pole| Vec3::from(world_pose(&pose, &parents)[pole].translation));
        let before = pose.clone();
        solve_ik(&mut pose, &parents, &links, target, pole);
        let turned = links
            .into_iter()
            .filter(|bone| pose[*bone].rotation.angle_between(before[*bone].rotation) > 1e-5)
            .map(|bone| (bones[bone].name.clone(), pose[bone].rotation))
            .collect();
        Some(turned)
    }

    /// Keys the bones of the selected bone's ik chain so it gets to `target`, as part of a
    /// change that was begun.
    pub fn ik_reach(&mut self, target: Vec3) {
        let Some(turned) = self.ik_rotations(target) else {
            return;
        };
        let time = self.clip_frame(self.anim.time);
        self.anim.time = time;
        self.change_clip(|clip| {
            for (bone, rotation) in turned {
                key_rotation(clip.track_mut(&bone), time, rotation);
            }
        });
    }

    /// The ik preview, as long as it is of the bone and the time that show.
    pub fn ik_preview(&self) -> Option<&IkPreview> {
        let preview = self.anim.preview.as_ref()?;
        let same = Some(preview.selected) == self.anim.selected
            && (preview.time - self.anim.time).abs() < SAME_TIME;
        (same && !self.anim.playing).then_some(preview)
    }

    /// Shows where the ik chain of the selected bone gets to `target`, without a key.
    pub fn ik_show(&mut self, target: Vec3) {
        let (Some(selected), Some(turned)) = (self.anim.selected, self.ik_rotations(target)) else {
            return;
        };
        self.anim.preview = Some(IkPreview {
            time: self.anim.time,
            selected,
            turned,
        });
    }

    /// Keys what the ik preview shows.
    pub fn key_ik_preview(&mut self) {
        let preview = self.ik_preview().cloned();
        self.anim.preview = None;
        let Some(preview) = preview else {
            return;
        };
        let time = self.clip_frame(preview.time);
        self.anim.time = time;
        self.edit_clip(false, |clip| {
            for (bone, rotation) in preview.turned {
                key_rotation(clip.track_mut(&bone), time, rotation);
            }
        });
    }

    /// Turns a bone of the T pose, local to the bone above it.
    pub fn turn_t_pose(&mut self, coalesce: bool, bone: &str, rotation: Quat) {
        let name = bone.to_owned();
        self.edit_rig("Turn T pose", coalesce, |rig| {
            match rig.t_pose.iter_mut().find(|(each, _)| *each == name) {
                Some(entry) => entry.1 = rotation,
                None => rig.t_pose.push((name, rotation)),
            }
        });
    }

    /// Rest pose of the bone a track of the open clip moves.
    fn rest_of(&self, bone: &str) -> BoneTransform {
        let bones = &self.anim.bones;
        bones
            .iter()
            .find(|each| each.name == bone)
            .map_or(BoneTransform::IDENTITY, |bone| bone.rest)
    }

    /// Selected keys by track, without the ones that are gone.
    fn picked_keys(&self) -> Vec<(usize, f32)> {
        let Some(clip) = self.clip() else {
            return Vec::new();
        };
        let mut keys = self.anim.keys.clone();
        keys.retain(|(track, time)| {
            row_keys(clip, *track)
                .is_some_and(|keys| keys.iter().any(|key| (key - time).abs() <= SAME_TIME))
        });
        keys
    }

    /// Forgets selected keys and the selected event when they are gone: after an undo,
    /// a reload or a change made elsewhere.
    pub fn prune_keys(&mut self) {
        if !self.anim.keys.is_empty() {
            let kept = self.picked_keys();
            if kept.len() != self.anim.keys.len() {
                self.anim.keys = kept;
            }
        }
        let events = self.clip().map_or(0, |clip| clip.events.len());
        self.anim.event = self.anim.event.filter(|event| *event < events);
    }

    pub fn select_all_keys(&mut self) {
        let Some(clip) = self.clip() else { return };
        let bones = 0..clip.tracks.len();
        let shapes = MORPH..MORPH + clip.morphs.len();
        let keys = bones
            .chain(shapes)
            .flat_map(|index| {
                let keys = row_keys(clip, index).unwrap_or_default();
                keys.into_iter().map(move |key| (index, key))
            })
            .collect();
        self.anim.keys = keys;
    }

    /// Selects every key of one bone or shape.
    pub fn select_track_keys(&mut self, track: usize, add: bool) {
        let Some(times) = self.clip().and_then(|clip| row_keys(clip, track)) else {
            return;
        };
        if !add {
            self.anim.keys.clear();
        }
        for time in times {
            if !self.anim.keys.contains(&(track, time)) {
                self.anim.keys.push((track, time));
            }
        }
    }

    /// Moves the playhead by whole frames.
    pub fn step_frame(&mut self, by: i32) {
        let Some(rate) = self.clip().map(|clip| clip.frame_rate.max(1.0)) else {
            return;
        };
        self.anim.playing = false;
        let time = self.clip_frame(self.anim.time) + by as f32 / rate;
        self.seek_clip(self.clip_frame(time));
    }

    /// Moves the playhead to the next key of any bone, or to the one before.
    pub fn step_key(&mut self, forward: bool) {
        let Some(clip) = self.clip() else { return };
        let now = self.anim.time;
        let shapes = clip.morphs.iter().flat_map(|track| &track.weight.keys);
        let times = clip
            .tracks
            .iter()
            .flat_map(key_times)
            .chain(shapes.map(|key| key.t));
        let target = if forward {
            times
                .filter(|time| *time > now + SAME_TIME)
                .min_by(f32::total_cmp)
        } else {
            times
                .filter(|time| *time < now - SAME_TIME)
                .max_by(f32::total_cmp)
        };
        if let Some(target) = target {
            self.anim.playing = false;
            self.seek_clip(target);
        }
    }

    /// Keys a bone with the pose it has at a time, whether it is selected or not.
    pub fn key_bone_at(&mut self, bone: &str, time: f32) {
        let Some(clip) = self.clip() else { return };
        let time = self.clip_frame(time);
        let rest = self.rest_of(bone);
        let now = match clip.track(bone) {
            Some(track) => sample_track(track, time, rest),
            None => rest,
        };
        let name = bone.to_owned();
        self.edit_clip(false, |clip| {
            let track = clip.track_mut(&name);
            key_translation(track, time, now.translation);
            key_rotation(track, time, now.rotation);
            key_scale(track, time, now.scale);
        });
        let track = self
            .clip()
            .and_then(|clip| clip.tracks.iter().position(|track| track.bone == bone));
        if let Some(track) = track {
            self.anim.keys = vec![(track, time)];
        }
        if let Some(index) = self.anim.bones.iter().position(|each| each.name == bone) {
            self.anim.selected = Some(index);
        }
    }

    /// Copies the selected keys to where they would be when moved by `by`, the copies
    /// are selected.
    pub fn duplicate_keys(&mut self, by: f32) {
        let keys = self.picked_keys();
        let Some(first) = keys.iter().map(|(_, time)| *time).min_by(f32::total_cmp) else {
            return;
        };
        let by = by.max(-first);
        if by.abs() <= SAME_TIME {
            return;
        }
        let Some(clip) = self.clip() else { return };
        let copies: Vec<(usize, f32, KeyValues)> = keys
            .iter()
            .filter(|(index, _)| *index < MORPH)
            .map(|(index, time)| {
                let track = &clip.tracks[*index];
                let values = mge_anim::keys_at(track, *time, self.rest_of(&track.bone));
                (*index, time + by, values)
            })
            .collect();
        let shapes: Vec<(usize, ScalarKey)> = keys
            .iter()
            .filter_map(|(index, time)| {
                let keys = &clip.morphs.get(index.checked_sub(MORPH)?)?.weight.keys;
                let key = keys.iter().find(|key| (key.t - time).abs() <= SAME_TIME)?;
                Some((
                    *index,
                    ScalarKey {
                        t: time + by,
                        ..*key
                    },
                ))
            })
            .collect();
        self.edit_clip(false, |clip| {
            for (index, time, values) in &copies {
                mge_anim::paste_keys(&mut clip.tracks[*index], *time, values);
                clip.duration = clip.duration.max(*time);
            }
            for (index, key) in &shapes {
                mge_anim::put_scalar_key(&mut clip.morphs[index - MORPH].weight, *key);
                clip.duration = clip.duration.max(key.t);
            }
        });
        let copies = copies.into_iter().map(|(index, time, _)| (index, time));
        let shapes = shapes.into_iter().map(|(index, key)| (index, key.t));
        self.anim.keys = copies.chain(shapes).collect();
    }

    /// Looks what became of the files of the open clips. One that was written elsewhere
    /// is read again when nothing was changed here, else the user is asked.
    pub fn follow_clip_files(&mut self) {
        self.project.check_clips();
        for index in 0..self.project.clips.len() {
            let doc = &self.project.clips[index];
            if doc.disk != Disk::Changed || doc.dirty {
                continue;
            }
            let path = doc.path.as_str().to_owned();
            match self.project.reload_clip(index) {
                Ok(()) => {
                    self.status = format!("{path} was changed outside the editor, read it again");
                }
                Err(error) => self.status = format!("could not read {path} again: {error}"),
            }
        }
        self.prune_keys();
        let limit = self.clip().map_or(0.0, |clip| clip.duration.max(0.0));
        self.anim.time = self.anim.time.clamp(0.0, limit);
    }

    /// Takes the file of the open clip over what was changed here.
    pub fn reload_open_clip(&mut self) {
        let Some(index) = self.anim.open else { return };
        let path = self.project.clips[index].path.as_str().to_owned();
        self.status = match self.project.reload_clip(index) {
            Ok(()) => format!("read {path} again, undo brings back what was here"),
            Err(error) => format!("could not read {path}: {error}"),
        };
        self.prune_keys();
    }

    /// Writes the open clip over its file, or anew when the file is gone.
    pub fn rewrite_open_clip(&mut self) {
        let Some(index) = self.anim.open else { return };
        let path = self.project.clips[index].path.as_str().to_owned();
        self.status = match self.project.rewrite_clip(index) {
            Ok(()) => format!("wrote {path}"),
            Err(error) => format!("could not write {path}: {error}"),
        };
    }

    pub fn close_clip(&mut self) {
        self.anim.open = None;
        self.anim.playing = false;
        self.anim.keys.clear();
        self.anim.curve_keys.clear();
        self.anim.event = None;
        self.anim.view = None;
    }

    pub fn delete_keys(&mut self) {
        let keys = self.picked_keys();
        if keys.is_empty() {
            return;
        }
        self.edit_clip(false, |clip| {
            for (track, time) in &keys {
                match track.checked_sub(MORPH) {
                    Some(shape) => {
                        mge_anim::drop_scalar_keys(&mut clip.morphs[shape].weight, &[*time]);
                    }
                    None => mge_anim::delete_keys(&mut clip.tracks[*track], &[*time]),
                }
            }
            // tracks of bones stay where they are, a shape without keys is left to the model
            clip.morphs.retain(|track| !track.weight.keys.is_empty());
        });
        self.anim.keys.clear();
    }

    pub fn copy_keys(&mut self) {
        let keys = self.picked_keys();
        let Some(clip) = self.clip() else {
            return;
        };
        let first = keys.iter().map(|key| key.1).fold(f32::MAX, f32::min);
        let copied: Vec<_> = keys
            .iter()
            .filter(|(index, _)| *index < MORPH)
            .filter_map(|(index, time)| {
                let track = &clip.tracks[*index];
                let values = mge_anim::keys_at(track, *time, self.rest_of(&track.bone));
                (!values.is_empty()).then(|| (track.bone.clone(), time - first, values))
            })
            .collect();
        let shapes: Vec<_> = keys
            .iter()
            .filter_map(|(index, time)| {
                let track = clip.morphs.get(index.checked_sub(MORPH)?)?;
                let keys = &track.weight.keys;
                let key = keys.iter().find(|key| (key.t - time).abs() <= SAME_TIME)?;
                Some((track.mesh.clone(), track.target.clone(), time - first, *key))
            })
            .collect();
        if !copied.is_empty() || !shapes.is_empty() {
            self.status = format!("copied {} key(s)", copied.len() + shapes.len());
            self.anim.copied = copied;
            self.anim.copied_shapes = shapes;
        }
    }

    /// Puts the copied keys at the playhead, on the bones they came from.
    pub fn paste_keys(&mut self) {
        let nothing = self.anim.copied.is_empty() && self.anim.copied_shapes.is_empty();
        if nothing || self.clip().is_none() {
            return;
        }
        let copied = self.anim.copied.clone();
        let shapes = self.anim.copied_shapes.clone();
        let start = self.clip_frame(self.anim.time);
        let mut picked = Vec::new();
        self.edit_clip(false, |clip| {
            for (bone, after, values) in &copied {
                let time = start + after;
                clip.duration = clip.duration.max(time);
                mge_anim::paste_keys(clip.track_mut(bone), time, values);
                if let Some(index) = clip.tracks.iter().position(|track| track.bone == *bone) {
                    picked.push((index, time));
                }
            }
            for (mesh, target, after, key) in &shapes {
                let time = start + after;
                clip.duration = clip.duration.max(time);
                let key = ScalarKey { t: time, ..*key };
                mge_anim::put_scalar_key(&mut clip.morph_mut(mesh, target).weight, key);
                let found = |track: &MorphTrackDef| track.mesh == *mesh && track.target == *target;
                if let Some(index) = clip.morphs.iter().position(found) {
                    picked.push((MORPH + index, time));
                }
            }
        });
        self.anim.keys = picked;
    }

    /// Moves the selected keys by a time. They stop at the start of the clip.
    pub fn move_keys(&mut self, by: f32) {
        let keys = self.picked_keys();
        let first = keys.iter().map(|key| key.1).fold(f32::MAX, f32::min);
        if keys.is_empty() {
            return;
        }
        let by = by.max(-first);
        if by.abs() <= SAME_TIME {
            return;
        }
        self.edit_clip(false, |clip| {
            for index in 0..clip.tracks.len() {
                let moves: Vec<(f32, f32)> = keys
                    .iter()
                    .filter(|key| key.0 == index)
                    .map(|key| (key.1, key.1 + by))
                    .collect();
                if !moves.is_empty() {
                    mge_anim::move_keys(&mut clip.tracks[index], &moves);
                }
            }
            for (index, track) in clip.morphs.iter_mut().enumerate() {
                let moves: Vec<(f32, f32)> = keys
                    .iter()
                    .filter(|key| key.0 == MORPH + index)
                    .map(|key| (key.1, key.1 + by))
                    .collect();
                if !moves.is_empty() {
                    mge_anim::move_scalar_keys(&mut track.weight, &moves);
                }
            }
            let last = keys.iter().map(|key| key.1 + by).fold(0.0, f32::max);
            clip.duration = clip.duration.max(last);
        });
        self.anim.keys = keys
            .into_iter()
            .map(|(index, time)| (index, time + by))
            .collect();
    }

    /// Body parts of the staged model: what its rig says, else what its bone names suggest.
    pub fn humanoid(&self) -> Vec<(HumanBone, String)> {
        match self.rig() {
            Some(rig) if !rig.humanoid.is_empty() => rig.humanoid.clone(),
            _ => {
                let names: Vec<&str> = self
                    .anim
                    .bones
                    .iter()
                    .map(|bone| bone.name.as_str())
                    .collect();
                guess_humanoid(&names)
            }
        }
    }

    /// Says which bone of the staged model a body part is, an empty name forgets the part.
    pub fn set_human(&mut self, part: HumanBone, bone: &str) {
        let guessed = self.humanoid();
        self.edit_rig("Set body part", false, |rig| {
            // what was guessed so far is kept with the change
            if rig.humanoid.is_empty() {
                rig.humanoid = guessed;
            }
            rig.set_human(part, bone);
        });
    }

    /// Names the body parts by the bone names again.
    /// Notes how the bones turn to stand in a T pose, the pose clips are brought over from.
    pub fn make_t_pose(&mut self) {
        let bones = &self.anim.bones;
        let rig = RetargetRig {
            names: bones.iter().map(|bone| bone.name.clone()).collect(),
            parents: bones.iter().map(|bone| bone.parent).collect(),
            rest: bones.iter().map(|bone| bone.rest).collect(),
            humanoid: self.humanoid(),
            reference: None,
        };
        let pose = rig.t_pose();
        self.edit_rig("Make T pose", false, |rig| rig.t_pose = pose);
    }

    pub fn guess_body(&mut self) {
        let names: Vec<&str> = self
            .anim
            .bones
            .iter()
            .map(|bone| bone.name.as_str())
            .collect();
        let guessed = guess_humanoid(&names);
        self.edit_rig("Find body parts", false, |rig| rig.humanoid = guessed);
    }

    /// Brings a clip made for another model to the staged one, as a new clip of its own.
    pub fn retarget_clip(&mut self, path: &AssetRef) {
        // tests have no frames that would pick up the result
        if !cfg!(test) {
            let work = self.project.clip(path).and_then(|index| {
                let clip = self.project.clips[index].def.clone();
                self.bringing_over(&clip)
            });
            match work {
                Ok(work) => {
                    let job = Job::pooled(
                        "Bringing the clip over",
                        crate::jobs::Priority::Soon,
                        move |_| work().map_err(|error| error.to_string()),
                    );
                    let (path, model) = (path.clone(), self.anim.model.clone());
                    self.anim.work = Some(ClipWork::Retarget { job, path, model });
                }
                Err(error) => {
                    self.status = format!("could not bring {} over: {error}", path.as_str());
                }
            }
            return;
        }
        match self.retargeted(path) {
            Ok((index, parts)) => {
                self.show_clip(index);
                let name = self.project.clips[index].path.as_str().to_owned();
                self.status = format!("made {name}, {parts} body parts follow the clip");
            }
            Err(error) => {
                self.status = format!("could not bring {} over: {error}", path.as_str());
            }
        }
    }

    /// Index of the new clip and how many bones it moves.
    fn retargeted(&mut self, path: &AssetRef) -> project::Result<(usize, usize)> {
        let index = self.project.clip(path)?;
        let clip = self.project.clips[index].def.clone();
        let made = self.brought_over(&clip)?;
        self.keep_retargeted(path, made)
    }

    /// Adds a clip that was brought over to the project.
    fn keep_retargeted(
        &mut self,
        path: &AssetRef,
        mut made: AnimClipDef,
    ) -> project::Result<(usize, usize)> {
        let Some(model) = self.anim.model.clone() else {
            return Err("there is no model on the stage".into());
        };
        let parts = made.tracks.len();
        if parts == 0 {
            return Err(
                "the two skeletons have no body part in common, name them under Body".into(),
            );
        }
        made.model = Some(model.clone());
        let file = path.as_str().rsplit('/').next().unwrap_or_default();
        let name = file
            .split('.')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("clip");
        let index = self.project.add_clip(Some(&model), name, made)?;
        Ok((index, parts))
    }

    /// What tells two builds of the staged body apart: its bones and the parts named on it.
    pub fn body_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.anim.bones.len().hash(&mut hasher);
        format!("{:?}", self.humanoid()).hash(&mut hasher);
        if let Some(rig) = self.rig_doc() {
            format!("{:?}", rig.def.t_pose).hash(&mut hasher);
        }
        hasher.finish()
    }

    /// A clip made for another model as the staged one plays it.
    pub fn brought_over(&mut self, clip: &AnimClipDef) -> project::Result<AnimClipDef> {
        self.bringing_over(clip)?()
    }

    /// The work of `brought_over`, apart from the editor so a thread can do it.
    fn bringing_over(
        &mut self,
        clip: &AnimClipDef,
    ) -> project::Result<impl FnOnce() -> project::Result<AnimClipDef> + Send + 'static + use<>>
    {
        let Some(model) = self.anim.model.clone() else {
            return Err("there is no model on the stage".into());
        };
        if self.anim.bones.is_empty() {
            return Err("the model on the stage is still loading".into());
        }
        let Some(from) = clip.model.clone() else {
            return Err("the clip does not say which model it was made for".into());
        };
        if from == model {
            return Err("the clip is of this model already".into());
        }
        let file = self.project.root.join(from.as_str());
        let rig = self.project.rig(&from, 0);
        let humanoid = self.project.rigs[rig].def.humanoid.clone();
        let t_pose = self.project.rigs[rig].def.t_pose.clone();
        let bones = &self.anim.bones;
        let mut target = RetargetRig {
            names: bones.iter().map(|bone| bone.name.clone()).collect(),
            parents: bones.iter().map(|bone| bone.parent).collect(),
            rest: bones.iter().map(|bone| bone.rest).collect(),
            humanoid: self.humanoid(),
            reference: None,
        };
        if let Some(rig) = self.rig_doc() {
            target.pose_as(&rig.def.t_pose);
        }
        let clip = clip.clone();
        Ok(move || {
            let mut source = gltf_anim::skeleton(&file, 0)?;
            source.humanoid = humanoid;
            if source.humanoid.is_empty() {
                source.humanoid = guess_humanoid(&source.names);
            }
            source.pose_as(&t_pose);
            Ok(retarget_clip(&clip, &source, &target))
        })
    }

    /// Picks up what a thread made of a clip, called once a frame.
    pub fn poll_clip_work(&mut self) {
        match self.anim.work.take() {
            None => {}
            Some(ClipWork::Curves {
                job,
                path,
                revision,
            }) => {
                let Some(result) = job.poll() else {
                    self.anim.work = Some(ClipWork::Curves {
                        job,
                        path,
                        revision,
                    });
                    return;
                };
                let same = self
                    .clip_doc()
                    .is_some_and(|doc| doc.path == path && doc.revision == revision);
                match result {
                    Ok(clip) if same => {
                        self.edit_clip(false, |open| *open = clip);
                        // keys were selected by times that may be gone
                        self.anim.keys.clear();
                        self.anim.curve_keys.clear();
                        self.status = "fitted curves to every track".to_owned();
                    }
                    Ok(_) => {
                        self.status =
                            "the clip changed meanwhile, no curves were fitted".to_owned();
                    }
                    Err(error) => self.status = format!("could not fit curves: {error}"),
                }
            }
            Some(ClipWork::Retarget { job, path, model }) => {
                let Some(result) = job.poll() else {
                    self.anim.work = Some(ClipWork::Retarget { job, path, model });
                    return;
                };
                let made = match result {
                    Ok(_) if self.anim.model != model => {
                        Err("another model is on the stage now".into())
                    }
                    Ok(made) => self.keep_retargeted(&path, made),
                    Err(error) => Err(error.into()),
                };
                match made {
                    Ok((index, parts)) => {
                        self.show_clip(index);
                        let name = self.project.clips[index].path.as_str().to_owned();
                        self.status = format!("made {name}, {parts} body parts follow the clip");
                    }
                    Err(error) => {
                        self.status = format!("could not bring {} over: {error}", path.as_str());
                    }
                }
            }
        }
    }

    /// Opens a clip of the project at its start, on the model that is staged.
    fn show_clip(&mut self, index: usize) {
        self.anim.open = Some(index);
        self.anim.time = 0.0;
        self.anim.playing = false;
        self.anim.keys.clear();
        self.anim.curve_keys.clear();
        self.anim.event = None;
        self.anim.machine.focus = false;
    }

    /// Starts a clip for the staged model and opens it.
    pub fn new_clip(&mut self) {
        let model = self.anim.model.clone();
        match self.project.new_clip(model.as_ref()) {
            Ok(index) => self.show_clip(index),
            Err(error) => self.status = format!("could not make a clip: {error}"),
        }
    }

    /// Copies a clip next to itself and opens the copy.
    pub fn duplicate_clip(&mut self, path: &AssetRef) {
        match self.project.copy_clip(path) {
            Ok(index) => self.show_clip(index),
            Err(error) => self.status = format!("could not copy {}: {error}", path.as_str()),
        }
    }

    /// Takes the track of a bone out of the open clip.
    pub fn delete_track(&mut self, bone: &str) {
        self.edit_clip(false, |clip| clip.tracks.retain(|track| track.bone != bone));
        self.prune_keys();
    }

    fn enter_animation(&mut self) {
        self.workspace = Workspace::Animation;
        workspace::remember(&self.project.root, self.workspace);
    }

    /// Opens a clip on the model it was made for.
    pub fn open_clip(&mut self, path: &AssetRef) {
        let index = match self.project.clip(path) {
            Ok(index) => index,
            Err(error) => {
                self.status = format!("could not open {}: {error}", path.as_str());
                return;
            }
        };
        let model = self.project.clips[index].def.model.clone();
        if let Some(model) = model
            && self.project.root.join(model.as_str()).is_file()
            && self.anim.model.as_ref() != Some(&model)
        {
            self.anim.model = Some(model);
            self.anim.scene = 0;
        }
        if self.anim.open != Some(index) {
            self.anim.view = None;
            self.anim.keys.clear();
            self.anim.curve_keys.clear();
            self.anim.event = None;
        }
        self.anim.open = Some(index);
        self.anim.time = 0.0;
        self.anim.playing = false;
        self.anim.machine.focus = false;
        self.enter_animation();
    }

    /// Puts a model on the stage of the animation workspace.
    pub fn animate_model(&mut self, model: &AssetRef) {
        if self.anim.model.as_ref() != Some(model) {
            self.anim.model = Some(model.clone());
            self.anim.scene = 0;
            // a clip of another model stays open, bones are found by name
            self.anim.time = 0.0;
            self.anim.playing = false;
        }
        self.enter_animation();
    }

    /// Plays or pauses the open clip. At its end it starts over.
    pub fn toggle_clip(&mut self) {
        let Some(duration) = self.clip().map(|clip| clip.duration) else {
            return;
        };
        self.anim.playing = !self.anim.playing;
        self.anim.machine.focus = false;
        if self.anim.playing && self.anim.time >= duration {
            self.anim.time = 0.0;
        }
    }

    /// Moves the playhead, within the clip.
    pub fn seek_clip(&mut self, time: f32) {
        let duration = self.clip().map_or(0.0, |clip| clip.duration);
        self.anim.time = time.clamp(0.0, duration.max(0.0));
        self.anim.machine.focus = false;
    }
}

/// Where the tracks of shapes start among the rows of the timeline, after those of bones.
pub const MORPH: usize = 1 << 20;

/// Times of the keys of a row of the timeline: a bone, or a shape from [`MORPH`] on.
pub fn row_keys(clip: &AnimClipDef, track: usize) -> Option<Vec<f32>> {
    match track.checked_sub(MORPH) {
        Some(shape) => {
            let keys = &clip.morphs.get(shape)?.weight.keys;
            Some(keys.iter().map(|key| key.t).collect())
        }
        None => clip.tracks.get(track).map(key_times),
    }
}

/// The track the curve view shows: the one of a bone, or the weight of a shape as the first
/// curve of a track that is made up for it.
pub fn curve_track_of(clip: &AnimClipDef, index: usize) -> Option<BoneTrackDef> {
    if index < MORPH {
        return clip.tracks.get(index).cloned();
    }
    let weight = clip.morphs.get(index - MORPH)?.weight.clone();
    let mut track = BoneTrackDef::new("");
    track.translation = Vec3Channel::Curves([weight, default(), default()]);
    Some(track)
}

/// Changes the track the curve view shows, see [`curve_track_of`].
pub fn on_curve_track<R>(
    clip: &mut AnimClipDef,
    index: usize,
    change: impl FnOnce(&mut BoneTrackDef) -> R,
) -> Option<R> {
    if index < MORPH {
        return clip.tracks.get_mut(index).map(change);
    }
    let mut track = curve_track_of(clip, index)?;
    let out = change(&mut track);
    if let Vec3Channel::Curves([weight, ..]) = track.translation {
        clip.morphs[index - MORPH].weight = weight;
    }
    Some(out)
}

/// A shape a mesh of the staged model blends into.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// Node that carries the mesh.
    pub mesh: String,
    pub target: String,
    /// How much of it the model shows without a clip.
    pub rest: f32,
}

/// Rotations an ik drag came to, shown without keys.
#[derive(Debug, Clone, PartialEq)]
pub struct IkPreview {
    pub time: f32,
    /// The bone that was moved.
    pub selected: usize,
    pub turned: Vec<(String, Quat)>,
}

/// The model of the animation workspace.
#[derive(Component)]
struct AnimStage {
    model: AssetRef,
    scene: u32,
    handle: Handle<bevy::world_serialization::WorldAsset>,
    ready: bool,
    collected: bool,
    /// Entities of `AnimState::bones`, in the same order.
    entities: Vec<Entity>,
    /// Node and weight of `AnimState::shapes`, in the same order.
    shapes: Vec<(Entity, usize)>,
}

/// Lines of the bones, drawn over the model.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct BoneGizmos;

/// Work on a clip a thread is doing.
pub enum ClipWork {
    /// Every track of a clip as curves, kept when the clip did not change meanwhile.
    Curves {
        job: Job<AnimClipDef>,
        path: AssetRef,
        revision: u32,
    },
    /// A clip of another model for the one that was staged then.
    Retarget {
        job: Job<AnimClipDef>,
        path: AssetRef,
        model: Option<AssetRef>,
    },
}

fn clip_work(mut editor: ResMut<Editor>) {
    if editor.anim.work.is_some() {
        editor.poll_clip_work();
    }
}

pub fn plugin(app: &mut App) {
    app.init_gizmo_group::<BoneGizmos>()
        .add_systems(Startup, on_top)
        .add_systems(
            Update,
            (
                stage,
                clip_work,
                collect,
                advance,
                crate::anim_graph::run,
                pick,
                hold_grip,
                draw,
            )
                .chain(),
        )
        .add_systems(Update, watch_clip_files)
        .add_systems(
            PostUpdate,
            (
                pose.before(TransformSystems::Propagate),
                drag_grip.after(TransformGizmoSystems),
            ),
        );
}

fn on_top(mut store: ResMut<GizmoConfigStore>) {
    store.config_mut::<BoneGizmos>().0.depth_bias = -1.0;
}

fn staged(editor: &Editor) -> bool {
    editor.workspace == Workspace::Animation
}

/// Puts the model on the stage. The map is hidden by the collider stage.
fn stage(
    mut commands: Commands,
    mut editor: ResMut<Editor>,
    server: Res<AssetServer>,
    mut stages: Query<(Entity, &AnimStage, &mut Visibility)>,
) {
    let wanted = editor
        .anim
        .model
        .clone()
        .filter(|_| staged(&editor))
        .map(|model| (model, editor.anim.scene));
    let mut kept = false;
    for (entity, stage, mut visibility) in &mut stages {
        let fits = wanted
            .as_ref()
            .is_some_and(|(model, scene)| stage.model == *model && stage.scene == *scene);
        if !fits {
            commands.entity(entity).despawn();
            editor.anim.unstage();
            continue;
        }
        kept = true;
        let wanted = if editor.anim.show_model {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
        if !editor.anim.load_failed
            && matches!(server.load_state(&stage.handle), LoadState::Failed(_))
        {
            editor.anim.load_failed = true;
        }
    }
    let Some((model, scene)) = wanted.filter(|_| !kept) else {
        return;
    };

    editor.anim.unstage();
    let handle = server
        .load(GltfAssetLabel::Scene(scene as usize).from_asset(resolve(&project_root(), &model)));
    commands
        .spawn((
            AnimStage {
                model,
                scene,
                handle: handle.clone(),
                ready: false,
                collected: false,
                entities: Vec::new(),
                shapes: Vec::new(),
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
            |ready: On<WorldInstanceReady>, mut stages: Query<&mut AnimStage>| {
                if let Ok(mut stage) = stages.get_mut(ready.entity) {
                    stage.ready = true;
                }
            },
        );
}

/// Lists the bones of the model once it is loaded, then measures it.
fn collect(
    mut editor: ResMut<Editor>,
    mut stages: Query<(Entity, &mut AnimStage)>,
    children: Query<&Children>,
    nodes: Query<(&Name, &Transform), Without<Mesh3d>>,
    skins: Query<&SkinnedMesh>,
    meshes: Query<(&GlobalTransform, Option<&Aabb>), With<Mesh3d>>,
    globals: Query<&GlobalTransform>,
    morphed: Query<(&Name, &MorphWeights)>,
    mesh_assets: Res<Assets<Mesh>>,
) {
    let Ok((root, mut stage)) = stages.single_mut() else {
        return;
    };
    if !stage.ready {
        return;
    }
    if !stage.collected {
        stage.collected = true;
        let joints: Vec<Entity> = children
            .iter_descendants(root)
            .filter_map(|entity| skins.get(entity).ok())
            .flat_map(|skin| skin.joints.iter().copied())
            .collect();
        let mut bones = Vec::new();
        let mut entities = Vec::new();
        // depth first, a parent is listed before its children
        let mut open: Vec<(Entity, Option<usize>, usize)> = vec![(root, None, 0)];
        while let Some((entity, parent, depth)) = open.pop() {
            let mut parent = parent;
            let mut depth = depth;
            if entity != root
                && let Ok((name, transform)) = nodes.get(entity)
            {
                bones.push(Bone {
                    name: name.to_string(),
                    parent,
                    depth,
                    joint: joints.contains(&entity),
                    rest: BoneTransform {
                        translation: transform.translation,
                        rotation: transform.rotation,
                        scale: transform.scale,
                    },
                });
                entities.push(entity);
                parent = Some(bones.len() - 1);
                depth += 1;
            }
            if let Ok(below) = children.get(entity) {
                for child in below.iter().rev() {
                    open.push((child, parent, depth));
                }
            }
        }
        editor.anim.bones = bones;
        editor.anim.selected = None;
        stage.entities = entities;
        // the shapes go by the names a game finds them under
        let mut shapes = Vec::new();
        stage.shapes.clear();
        for entity in children.iter_descendants(root) {
            let Ok((name, weights)) = morphed.get(entity) else {
                continue;
            };
            let names = weights
                .first_mesh()
                .and_then(|mesh| mesh_assets.get(mesh))
                .and_then(|mesh| mesh.try_morph_target_names().ok().flatten());
            for (slot, rest) in weights.weights().iter().enumerate() {
                let target = names.and_then(|names| names.get(slot).cloned());
                shapes.push(Shape {
                    mesh: name.to_string(),
                    target: target.unwrap_or_else(|| format!("target_{slot}")),
                    rest: *rest,
                });
                stage.shapes.push((entity, slot));
            }
        }
        editor.anim.shapes = shapes;
        return;
    }
    if editor.anim.bounds.is_some() {
        return;
    }

    let mut min = Vec3::splat(f32::MAX);
    let mut max = Vec3::splat(f32::MIN);
    let mut found = false;
    for entity in children.iter_descendants(root) {
        let Ok((transform, aabb)) = meshes.get(entity) else {
            continue;
        };
        // bounds show up a frame after the mesh
        let Some(aabb) = aabb else { return };
        for corner in 0..8 {
            let sign = Vec3::new(
                if corner & 1 == 0 { -1.0 } else { 1.0 },
                if corner & 2 == 0 { -1.0 } else { 1.0 },
                if corner & 4 == 0 { -1.0 } else { 1.0 },
            );
            let local = Vec3::from(aabb.center) + Vec3::from(aabb.half_extents) * sign;
            let world = transform.transform_point(local);
            min = min.min(world);
            max = max.max(world);
            found = true;
        }
    }
    // a skeleton without a mesh is as big as its bones reach
    for entity in &stage.entities {
        if let Ok(transform) = globals.get(*entity) {
            min = min.min(transform.translation());
            max = max.max(transform.translation());
            found = true;
        }
    }
    if found {
        editor.anim.bounds = Some((min, max));
        editor.focus_requested = true;
    }
}

/// Looks at the files of the open clips now and then, they can change under the editor.
fn watch_clip_files(mut editor: ResMut<Editor>, time: Res<Time<Real>>, mut since: Local<f32>) {
    *since += time.delta_secs();
    // the files a save is writing are not changes from outside
    let idle = !staged(&editor) || editor.project.clips.is_empty() || editor.project.saving();
    if *since < 1.0 || idle {
        return;
    }
    *since = 0.0;
    // a clip in the middle of a drag is not swapped under the pointer
    if !editor.anim.key_drag {
        editor.bypass_change_detection().follow_clip_files();
    }
}

/// Moves the playhead while the clip plays.
fn advance(mut editor: ResMut<Editor>, time: Res<Time>) {
    if !staged(&editor) || !editor.anim.playing {
        return;
    }
    let Some((duration, looping)) = editor.clip().map(|clip| (clip.duration, clip.looping)) else {
        editor.anim.playing = false;
        return;
    };
    let next = editor.anim.time + time.delta_secs() * editor.anim.speed;
    if looping && duration > 0.0 {
        editor.anim.time = next.rem_euclid(duration);
    } else if next >= duration {
        editor.anim.time = duration.max(0.0);
        editor.anim.playing = false;
    } else {
        editor.anim.time = next.max(0.0);
    }
}

/// What the bones of a clip were looked up for.
#[derive(Default)]
struct Bound {
    stage: Option<Entity>,
    clip: Option<(usize, u32)>,
    binding: Option<ClipBinding>,
}

/// Puts the bones where the clip has them at the playhead.
fn pose(
    editor: Res<Editor>,
    stages: Query<(Entity, &AnimStage)>,
    mut transforms: Query<&mut Transform>,
    mut morphed: Query<&mut MorphWeights>,
    mut bound: Local<Bound>,
    mut pose: Local<Vec<BoneTransform>>,
) {
    let Ok((root, stage)) = stages.single() else {
        return;
    };
    let bones = &editor.anim.bones;
    if bones.is_empty() || stage.entities.len() != bones.len() {
        return;
    }
    pose.clear();
    pose.extend(bones.iter().map(|bone| bone.rest));

    if let Some(live) = editor.anim.machine.pose(bones.len()) {
        pose.copy_from_slice(live);
    } else if let Some(doc) = editor.clip_doc() {
        let key = editor.anim.open.map(|open| (open, doc.revision));
        if bound.stage != Some(root) || bound.clip != key || bound.binding.is_none() {
            let names: Vec<&str> = bones.iter().map(|bone| bone.name.as_str()).collect();
            bound.binding = Some(ClipBinding::new(&doc.def, &names));
            bound.stage = Some(root);
            bound.clip = key;
        }
        if let Some(binding) = &bound.binding {
            let rest: Vec<BoneTransform> = bones.iter().map(|bone| bone.rest).collect();
            let time = clip_time(&doc.def, editor.anim.time);
            sample_clip(&doc.def, binding, time, &rest, 1.0, &mut pose);
        }
    }

    let by_name = |pose: &mut Vec<BoneTransform>, turned: &[(String, Quat)]| {
        for (name, rotation) in turned {
            if let Some(index) = bones.iter().position(|bone| bone.name == *name) {
                pose[index].rotation = *rotation;
            }
        }
    };
    if editor.anim.t_pose_edit {
        // the pose clips are brought over from, to correct by hand
        pose.clear();
        pose.extend(bones.iter().map(|bone| bone.rest));
        if let Some(rig) = editor.rig() {
            by_name(&mut pose, &rig.t_pose);
        }
    } else if let Some(preview) = editor.ik_preview() {
        by_name(&mut pose, &preview.turned);
    }

    for (entity, bone) in stage.entities.iter().zip(pose.iter()) {
        if let Ok(mut transform) = transforms.get_mut(*entity) {
            transform.set_if_neq(Transform {
                translation: bone.translation,
                rotation: bone.rotation,
                scale: bone.scale,
            });
        }
    }

    let machine = &editor.anim.machine;
    let follows = machine.focus && machine.open.is_some();
    for (index, (shape, (entity, slot))) in editor.anim.shapes.iter().zip(&stage.shapes).enumerate()
    {
        // an animator leaves a shape none of its clips has where the model has it
        let weight = match follows {
            true => machine.shape(index).unwrap_or(shape.rest),
            false => editor.shape_now(shape),
        };
        if let Ok(mut weights) = morphed.get_mut(*entity)
            && weights
                .weights()
                .get(*slot)
                .is_some_and(|now| *now != weight)
        {
            weights.weights_mut()[*slot] = weight;
        }
    }
}

/// Bones that are drawn: the joints of a skinned model, else every node.
fn shown(bones: &[Bone]) -> impl Fn(usize) -> bool + '_ {
    let skinned = bones.iter().any(|bone| bone.joint);
    move |index| !skinned || bones[index].joint
}

/// Selects the bone a click lands next to.
fn pick(
    mut editor: ResMut<Editor>,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    gizmo: Res<TransformGizmoState>,
    stages: Query<&AnimStage>,
    globals: Query<&GlobalTransform>,
    mut pressed_at: Local<Option<Vec2>>,
) {
    if !staged(&editor) || !editor.anim.show_bones {
        *pressed_at = None;
        return;
    }
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    if mouse.just_pressed(MouseButton::Left) {
        *pressed_at = (editor.viewport_hovered && gizmo.hovered_axis.is_none() && !gizmo.active)
            .then_some(cursor);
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
    let Ok(stage) = stages.single() else {
        return;
    };
    let (camera, camera_transform) = *camera;
    let shown = shown(&editor.anim.bones);
    let nearest = stage
        .entities
        .iter()
        .enumerate()
        .filter(|(index, _)| *index < editor.anim.bones.len() && shown(*index))
        .filter_map(|(index, entity)| {
            let world = globals.get(*entity).ok()?.translation();
            let screen = camera.world_to_viewport(camera_transform, world).ok()?;
            let distance = screen.distance(cursor);
            (distance <= BONE_REACH).then_some((index, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index);
    drop(shown);
    editor.anim.selected = nearest;
}

/// Draws the skeleton over the model.
fn draw(
    editor: Res<Editor>,
    stages: Query<&AnimStage>,
    globals: Query<&GlobalTransform>,
    mut gizmos: Gizmos<BoneGizmos>,
) {
    if !staged(&editor) || !editor.anim.show_bones {
        return;
    }
    let Ok(stage) = stages.single() else {
        return;
    };
    let bones = &editor.anim.bones;
    if stage.entities.len() != bones.len() {
        return;
    }
    let size = editor.anim.frame().map_or(1.0, |(_, size)| size);
    let shown = shown(bones);
    let place = |index: usize| {
        globals
            .get(stage.entities[index])
            .ok()
            .map(GlobalTransform::translation)
    };
    for (index, bone) in bones.iter().enumerate() {
        if !shown(index) {
            continue;
        }
        let Some(at) = place(index) else { continue };
        let picked = editor.anim.selected == Some(index);
        let color = if picked { PICKED_COLOR } else { BONE_COLOR };
        let radius = size * if picked { 0.012 } else { 0.007 };
        gizmos.sphere(Isometry3d::from_translation(at), radius, color);
        if let Some(parent) = bone.parent.filter(|parent| shown(*parent))
            && let Some(from) = place(parent)
        {
            let color = if editor.anim.selected == Some(parent) {
                PICKED_COLOR
            } else {
                BONE_COLOR
            };
            gizmos.line(from, at, color);
        }
    }
}

/// Handle the gizmo moves in place of the selected bone, which the clip poses.
#[derive(Component)]
struct BoneGrip;

/// Keeps the handle on the selected bone while it is not dragged.
fn hold_grip(
    mut commands: Commands,
    editor: Res<Editor>,
    state: Res<TransformGizmoState>,
    stages: Query<&AnimStage>,
    globals: Query<&GlobalTransform>,
    mut grips: Query<(Entity, &mut Transform), With<BoneGrip>>,
) {
    let wanted = (|| {
        if !staged(&editor) || editor.anim.playing {
            return None;
        }
        if !editor.anim.t_pose_edit {
            editor.clip()?;
        }
        let entity = *stages.iter().next()?.entities.get(editor.anim.selected?)?;
        Some(globals.get(entity).ok()?.compute_transform())
    })();
    let Some(wanted) = wanted else {
        for (grip, _) in &grips {
            commands.entity(grip).despawn();
        }
        return;
    };
    let Some((_, mut transform)) = grips.iter_mut().next() else {
        commands.spawn((BoneGrip, GizmoProxy, TransformGizmoFocus, wanted));
        return;
    };
    if !state.active && *transform != wanted {
        *transform = wanted;
    }
}

/// How the bone and its handle were when a drag began.
struct BoneDrag {
    grip: Transform,
    bone: BoneTransform,
}

/// Keys the selected bone to where its handle is dragged.
fn drag_grip(
    mut editor: ResMut<Editor>,
    state: Res<TransformGizmoState>,
    settings: Res<TransformGizmoSettings>,
    stages: Query<&AnimStage>,
    parents: Query<&ChildOf>,
    globals: Query<&GlobalTransform>,
    grips: Query<&Transform, With<BoneGrip>>,
    mut drag: Local<Option<BoneDrag>>,
) {
    let grip = state
        .entity
        .filter(|_| state.active)
        .and_then(|entity| grips.get(entity).ok());
    let Some(grip) = grip else {
        if drag.take().is_some()
            && !editor.anim.t_pose_edit
            && let Some(doc) = editor.clip_doc_mut()
        {
            doc.settle();
        }
        return;
    };
    if editor.anim.t_pose_edit {
        let bone = editor
            .anim
            .selected
            .and_then(|at| Some((at, *stages.iter().next()?.entities.get(at)?)));
        if let Some((at, entity)) = bone
            && settings.mode == TransformGizmoMode::Rotate
        {
            let above = parents
                .get(entity)
                .ok()
                .and_then(|parent| globals.get(parent.parent()).ok())
                .copied()
                .unwrap_or_default();
            let (_, above, _) = above.to_scale_rotation_translation();
            let name = editor.anim.bones[at].name.clone();
            let began = drag.is_none();
            if began {
                *drag = Some(BoneDrag {
                    grip: *grip,
                    bone: editor.anim.bones[at].rest,
                });
            }
            editor.turn_t_pose(!began, &name, above.inverse() * grip.rotation);
        }
        return;
    }
    let Some((name, now)) = editor.bone_now() else {
        return;
    };
    // a pose that is only shown changes nothing of the clip
    let showing = settings.mode == TransformGizmoMode::Translate
        && editor.anim.ik
        && editor.anim.ik_preview
        && editor.ik_chain().is_some();
    let entity = (|| {
        stages
            .iter()
            .next()?
            .entities
            .get(editor.anim.selected?)
            .copied()
    })();
    let Some(entity) = entity else {
        return;
    };
    let time = editor.clip_frame(editor.anim.time);
    if drag.is_none() {
        if !showing {
            editor.anim.time = time;
        }
        if !showing && let Some(doc) = editor.clip_doc_mut() {
            doc.checkpoint(false);
        }
        *drag = Some(BoneDrag {
            grip: *grip,
            bone: now,
        });
    }
    let Some(start) = drag.as_ref() else {
        return;
    };
    let parent = parents
        .get(entity)
        .ok()
        .and_then(|parent| globals.get(parent.parent()).ok())
        .copied()
        .unwrap_or_default();
    let (_, parent_rotation, _) = parent.to_scale_rotation_translation();
    // the end of an ik chain is moved by turning the bones above it
    let reaching = settings.mode == TransformGizmoMode::Translate
        && editor.anim.ik
        && editor.ik_chain().is_some();
    if reaching {
        let top = editor
            .anim
            .bones
            .iter()
            .position(|bone| bone.parent.is_none());
        let skeleton = top
            .and_then(|top| stages.iter().next()?.entities.get(top).copied())
            .and_then(|top| parents.get(top).ok())
            .and_then(|parent| globals.get(parent.parent()).ok())
            .copied()
            .unwrap_or_default();
        let target = skeleton
            .affine()
            .inverse()
            .transform_point3(grip.translation);
        match showing {
            true => editor.ik_show(target),
            false => editor.ik_reach(target),
        }
        return;
    }
    let Some(doc) = editor.clip_doc_mut() else {
        return;
    };
    let track = doc.def.track_mut(&name);
    // only what the tool moves, the other channels keep the keys they have
    match settings.mode {
        TransformGizmoMode::Translate => {
            let value = parent.affine().inverse().transform_point3(grip.translation);
            key_translation(track, time, value);
        }
        TransformGizmoMode::Rotate => {
            key_rotation(track, time, parent_rotation.inverse() * grip.rotation);
        }
        TransformGizmoMode::Scale => {
            key_scale(
                track,
                time,
                start.bone.scale * grip.scale / start.grip.scale,
            );
        }
    }
    doc.touch();
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::{Path, PathBuf};

    use mge_format::{Document, Vec3Channel};

    use super::*;
    use crate::project::Project;

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    /// An editor with a clip of two bones open, `hips` selected.
    pub(crate) fn editor(name: &str) -> (Editor, PathBuf) {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mge_runtime/assets/demo_world");
        let root = std::env::temp_dir().join(format!("mge_editor_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        copy_dir(&source, &root);
        let mut clip = AnimClipDef::new(1.0);
        clip.frame_rate = 10.0;
        for bone in ["hips", "spine"] {
            clip.track_mut(bone).translation =
                Vec3Channel::Sampled(vec![(0.0, Vec3::ZERO), (1.0, Vec3::Y)]);
        }
        std::fs::create_dir_all(root.join("assets/anims")).unwrap();
        let file = root.join("assets/anims/walk.anim.ron");
        std::fs::write(file, clip.to_ron().unwrap()).unwrap();

        let mut editor = Editor::new(Project::open(&root).unwrap());
        editor.open_clip(&AssetRef::new("assets/anims/walk.anim.ron"));
        assert!(editor.clip().is_some(), "{}", editor.status);
        editor.anim.bones = ["hips", "spine"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| Bone {
                name: name.to_owned(),
                parent: index.checked_sub(1),
                depth: index,
                joint: true,
                rest: BoneTransform::IDENTITY,
            })
            .collect();
        editor.anim.selected = Some(0);
        (editor, root)
    }

    fn times(editor: &Editor, track: usize) -> Vec<f32> {
        key_times(&editor.clip().unwrap().tracks[track])
    }

    #[test]
    fn dense_keys_become_curves_that_take_keys() {
        let (mut editor, root) = editor("anim_curves");
        let y = mge_anim::CurveId::ALL[1];
        let keys = |editor: &Editor| {
            let track = &editor.clip().unwrap().tracks[0];
            mge_anim::curve_of(track, y).map(|curve| curve.keys.len())
        };
        assert_eq!(keys(&editor), None);

        editor.convert_to_curves(false);
        assert_eq!(keys(&editor), Some(2));
        // the other bone keeps its samples
        assert!(mge_anim::has_sampled(&editor.clip().unwrap().tracks[1]));

        editor.insert_curve_key(y, 0.52);
        assert_eq!(keys(&editor), Some(3));
        assert_eq!(editor.anim.curve_keys, [(y, 0.5)]);
        let track = &editor.clip().unwrap().tracks[0];
        let value = mge_anim::eval(mge_anim::curve_of(track, y).unwrap(), 0.5).unwrap();
        assert!((value - 0.5).abs() < 1e-3, "{value}");

        editor.delete_curve_keys();
        assert_eq!(keys(&editor), Some(2));
        assert!(editor.anim.curve_keys.is_empty());

        editor.undo();
        assert_eq!(keys(&editor), Some(3));
        editor.undo();
        editor.undo();
        assert_eq!(keys(&editor), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn events_and_root_motion_are_part_of_the_clip() {
        let (mut editor, root) = editor("anim_events");
        editor.add_event(0.52);
        assert_eq!(editor.anim.event, Some(0));
        assert_eq!(editor.clip().unwrap().events[0].time, 0.5);

        // the bone is guessed from its name
        editor.set_root_motion(mge_format::RootMotionMode::Planar, None);
        assert_eq!(editor.clip().unwrap().root_motion.bone, "hips");
        editor.set_root_motion(mge_format::RootMotionMode::Full, Some("spine".to_owned()));
        assert_eq!(editor.clip().unwrap().root_motion.bone, "spine");

        editor.delete_event();
        assert!(editor.clip().unwrap().events.is_empty());
        editor.undo();
        assert_eq!(editor.clip().unwrap().events.len(), 1);
        assert_eq!(editor.anim.event, None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_key_at_the_playhead_can_be_undone() {
        let (mut editor, root) = editor("anim_key");
        editor.seek_clip(0.52);
        editor.key_bone();
        // keyed on the frame next to the playhead
        assert_eq!(times(&editor, 0), [0.0, 0.5, 1.0]);
        assert_eq!(times(&editor, 1), [0.0, 1.0]);
        assert!(editor.clip_doc().unwrap().dirty);

        assert!(editor.can_undo());
        editor.undo();
        assert_eq!(times(&editor, 0), [0.0, 1.0]);
        editor.redo();
        assert_eq!(times(&editor, 0), [0.0, 0.5, 1.0]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_shape_is_keyed_at_the_playhead() {
        let (mut editor, root) = editor("anim_shape");
        let shape = Shape {
            mesh: "face".to_owned(),
            target: "smile".to_owned(),
            rest: 0.25,
        };
        // without a track the model's own weight shows
        assert_eq!(editor.shape_now(&shape), 0.25);
        assert!(!editor.morph_keyed("face", "smile"));

        editor.seek_clip(0.0);
        editor.key_morph("face", "smile", 0.0);
        editor.seek_clip(0.52);
        editor.key_morph("face", "smile", 1.0);
        editor.key_morph("face", "smile", f32::NAN);
        let keys = &editor
            .clip()
            .unwrap()
            .morph("face", "smile")
            .unwrap()
            .weight;
        let times: Vec<f32> = keys.keys.iter().map(|key| key.t).collect();
        assert_eq!(times, [0.0, 0.5]);
        assert!(editor.morph_keyed("face", "smile"));
        editor.seek_clip(0.25);
        assert!((editor.shape_now(&shape) - 0.5).abs() < 1e-4);
        assert!(!editor.morph_keyed("face", "smile"));

        // the last key takes the track along
        editor.unkey_morph("face", "smile");
        assert_eq!(editor.clip().unwrap().morphs.len(), 1);
        for time in [0.0, 0.5] {
            editor.seek_clip(time);
            editor.unkey_morph("face", "smile");
        }
        assert!(editor.clip().unwrap().morphs.is_empty());
        editor.undo();
        assert_eq!(editor.clip().unwrap().morphs.len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_pose_keys_only_what_it_changes() {
        let (mut editor, root) = editor("anim_pose");
        editor.seek_clip(0.5);
        let mut pose = BoneTransform::IDENTITY;
        pose.translation = Vec3::new(0.0, 0.5, 0.0);
        // where the clip has the bone anyway
        editor.pose_bone(false, pose);
        assert!(!editor.can_undo());

        pose.rotation = Quat::from_rotation_y(1.0);
        editor.pose_bone(false, pose);
        let track = &editor.clip().unwrap().tracks[0];
        assert_ne!(track.rotation, mge_format::RotChannel::Rest);
        assert_eq!(track.scale, Vec3Channel::Rest);
        assert_eq!(times(&editor, 0), [0.0, 0.5, 1.0]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn selected_keys_move_copy_and_go() {
        let (mut editor, root) = editor("anim_keys");
        editor.anim.keys = vec![(0, 1.0), (1, 1.0)];
        editor.move_keys(0.5);
        assert_eq!(times(&editor, 0), [0.0, 1.5]);
        assert_eq!(editor.clip().unwrap().duration, 1.5);
        assert_eq!(editor.anim.keys, [(0, 1.5), (1, 1.5)]);

        editor.anim.keys = vec![(0, 1.5)];
        editor.copy_keys();
        editor.seek_clip(0.7);
        editor.paste_keys();
        assert_eq!(times(&editor, 0), [0.0, 0.7, 1.5]);
        assert_eq!(times(&editor, 1), [0.0, 1.5]);

        editor.anim.keys = vec![(1, 0.0), (1, 1.5)];
        editor.delete_keys();
        assert!(editor.anim.keys.is_empty());
        assert_eq!(
            editor.clip().unwrap().tracks[1].translation,
            Vec3Channel::Rest
        );
        let _ = std::fs::remove_dir_all(root);
    }

    pub(crate) fn bones(names: &[(&str, Option<usize>, Vec3)]) -> Vec<Bone> {
        let mut bones: Vec<Bone> = Vec::new();
        for (name, parent, translation) in names {
            bones.push(Bone {
                name: (*name).to_owned(),
                parent: *parent,
                depth: parent.map_or(0, |parent| bones[parent].depth + 1),
                joint: true,
                rest: BoneTransform {
                    translation: *translation,
                    ..BoneTransform::IDENTITY
                },
            });
        }
        bones
    }

    #[test]
    fn keys_of_shapes_are_rows_of_the_timeline() {
        let (mut editor, root) = editor("anim_shape_keys");
        editor.anim.shapes = vec![Shape {
            mesh: "Face".into(),
            target: "smile".into(),
            rest: 0.25,
        }];
        let same = |times: &[f32], wanted: &[f32]| {
            let near = |(a, b): (&f32, &f32)| (a - b).abs() < 1e-4;
            assert!(
                times.len() == wanted.len() && times.iter().zip(wanted).all(near),
                "{times:?} are not {wanted:?}"
            );
        };
        let times = |editor: &Editor| row_keys(editor.clip().unwrap(), MORPH).unwrap_or_default();
        let picked = |editor: &Editor| -> Vec<f32> {
            assert!(editor.anim.keys.iter().all(|key| key.0 == MORPH));
            editor.anim.keys.iter().map(|key| key.1).collect()
        };

        // a key where there is none yet shows what the model shows
        editor.key_morph_at("Face", "smile", 0.5);
        same(&picked(&editor), &[0.5]);
        let track = editor.clip().unwrap().morph("Face", "smile").unwrap();
        assert_eq!(track.weight.keys[0].v, 0.25);

        editor.move_keys(0.2);
        same(&times(&editor), &[0.7]);
        same(&picked(&editor), &[0.7]);
        editor.duplicate_keys(-0.5);
        same(&times(&editor), &[0.2, 0.7]);

        // copies land at the playhead, with the keys of bones
        editor.select_all_keys();
        let bones = editor.anim.keys.iter().filter(|key| key.0 < MORPH).count();
        assert_eq!(editor.anim.keys.len(), bones + 2);
        editor.anim.keys.retain(|key| key.0 >= MORPH);
        editor.copy_keys();
        editor.seek_clip(0.4);
        editor.paste_keys();
        same(&times(&editor), &[0.2, 0.4, 0.7, 0.9]);
        same(&picked(&editor), &[0.4, 0.9]);

        // the playhead stops at them
        editor.seek_clip(0.25);
        editor.step_key(true);
        assert!((editor.anim.time - 0.4).abs() < 1e-4);

        // without its last key the shape is left to the model, and undo brings it back
        editor.select_track_keys(MORPH, false);
        editor.delete_keys();
        assert!(editor.clip().unwrap().morphs.is_empty());
        assert!(editor.anim.keys.is_empty());
        editor.undo();
        same(&times(&editor), &[0.2, 0.4, 0.7, 0.9]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_t_pose_is_turned_by_hand() {
        let (mut editor, root) = editor("anim_t_pose_turn");
        editor.anim.model = Some(AssetRef::new("assets/models/hero.glb"));
        let turn = Quat::from_rotation_z(0.3);
        editor.turn_t_pose(false, "spine", turn);
        editor.turn_t_pose(true, "spine", turn * turn);
        let pose = editor.rig().unwrap().t_pose.clone();
        assert_eq!(pose, [("spine".to_owned(), turn * turn)]);
        editor.undo();
        assert!(editor.rig().is_none_or(|rig| rig.t_pose.is_empty()));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_weight_of_a_shape_is_a_curve_like_any_other() {
        let (mut editor, root) = editor("anim_shape_curve");
        editor.key_morph_at("Face", "smile", 0.0);
        editor.key_morph_at("Face", "smile", 1.0);
        let weight = CurveId::ALL[0];

        // a bone that is selected comes first, a shape counts without one
        editor.anim.selected = Some(0);
        editor.anim.shape = Some(("Face".to_owned(), "smile".to_owned()));
        assert_eq!(editor.curve_track(), Some(0));
        editor.anim.selected = None;
        assert_eq!(editor.curve_track(), Some(MORPH));
        let track = curve_track_of(editor.clip().unwrap(), MORPH).unwrap();
        assert_eq!(mge_anim::curve_of(&track, weight).unwrap().keys.len(), 2);
        assert!(mge_anim::curve_of(&track, CurveId::ALL[3]).is_none());

        let keys = |editor: &Editor| editor.clip().unwrap().morphs[0].weight.keys.clone();
        editor.insert_curve_key(weight, 0.5);
        assert_eq!(keys(&editor).len(), 3);
        assert_eq!(editor.anim.curve_keys, [(weight, 0.5)]);
        editor.set_curve_interp(Interp::Step);
        assert_eq!(keys(&editor)[1].interp, Interp::Step);
        editor.delete_curve_keys();
        assert_eq!(keys(&editor).len(), 2);
        editor.undo();
        assert_eq!(keys(&editor).len(), 3);

        // a shape without keys in the clip has no curve to show
        editor.anim.shape = Some(("Face".to_owned(), "frown".to_owned()));
        assert_eq!(editor.curve_track(), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_clip_of_another_model_is_brought_to_the_staged_one() {
        use crate::glb_write::{Imported, Node, write};
        use mge_format::RotChannel;

        let (mut editor, root) = editor("anim_retarget");
        // the model the clip was made for, with mixamo names and twice the size
        let node = |name: &str, parent, translation: Vec3| Node {
            name: name.to_owned(),
            parent,
            translation,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            mesh: None,
            skin: None,
        };
        let source = Imported {
            nodes: vec![
                node("mixamorig:Hips", None, Vec3::Y * 2.0),
                node("mixamorig:LeftUpLeg", Some(0), Vec3::X * 0.2),
                node("mixamorig:LeftLeg", Some(1), Vec3::NEG_Y),
                node("mixamorig:LeftFoot", Some(2), Vec3::NEG_Y),
                node("mixamorig:Spine", Some(0), Vec3::Y * 0.4),
            ],
            meshes: Vec::new(),
            skins: Vec::new(),
            materials: Vec::new(),
            images: Vec::new(),
            clips: Vec::new(),
        };
        std::fs::create_dir_all(root.join("assets/models")).unwrap();
        std::fs::write(root.join("assets/models/dancer.glb"), write(&source)).unwrap();
        let skeleton = gltf_anim::skeleton(&root.join("assets/models/dancer.glb"), 0).unwrap();
        assert_eq!(skeleton.names.len(), 5);
        assert_eq!(skeleton.parents, [None, Some(0), Some(1), Some(2), Some(0)]);

        let bend = Quat::from_rotation_x(0.6);
        let mut clip = AnimClipDef::new(1.0);
        clip.frame_rate = 10.0;
        clip.model = Some(AssetRef::new("assets/models/dancer.glb"));
        clip.track_mut("mixamorig:LeftUpLeg").rotation =
            RotChannel::Sampled(vec![(0.0, Quat::IDENTITY), (1.0, bend)]);
        clip.track_mut("mixamorig:Hips").translation =
            Vec3Channel::Sampled(vec![(0.0, Vec3::Y * 2.0), (1.0, Vec3::Y * 1.0)]);
        let path = AssetRef::new("assets/anims/dancer/kick.anim.ron");
        std::fs::create_dir_all(root.join("assets/anims/dancer")).unwrap();
        std::fs::write(root.join(path.as_str()), clip.to_ron().unwrap()).unwrap();

        // nothing staged, nothing made
        editor.anim.model = None;
        editor.retarget_clip(&path);
        assert!(editor.status.contains("no model"), "{}", editor.status);

        editor.anim.model = Some(AssetRef::new("assets/models/hero.glb"));
        editor.anim.bones = bones(&[
            ("pelvis", None, Vec3::Y),
            ("thigh_l", Some(0), Vec3::X * 0.1),
            ("calf_l", Some(1), Vec3::NEG_Y * 0.5),
            ("foot_l", Some(2), Vec3::NEG_Y * 0.5),
        ]);
        assert_eq!(editor.humanoid().len(), 4, "{:?}", editor.humanoid());
        editor.retarget_clip(&path);
        let doc = editor.clip_doc().unwrap();
        assert_eq!(
            doc.path.as_str(),
            "assets/anims/hero/kick.anim.ron",
            "{}",
            editor.status
        );
        assert!(root.join(doc.path.as_str()).is_file());
        let made = &doc.def;
        assert_eq!(made.model, Some(AssetRef::new("assets/models/hero.glb")));
        let names = ["pelvis", "thigh_l", "calf_l", "foot_l"];
        let rest: Vec<BoneTransform> = editor.anim.bones.iter().map(|bone| bone.rest).collect();
        let mut pose = rest.clone();
        sample_clip(
            made,
            &ClipBinding::new(made, &names),
            1.0,
            &rest,
            1.0,
            &mut pose,
        );
        assert!(pose[1].rotation.angle_between(bend) < 1e-3);
        // legs are half as long, the hips sink half as far
        assert!(
            (pose[0].translation.y - 0.5).abs() < 1e-3,
            "{}",
            pose[0].translation
        );

        // a part that was named by hand is kept with the guessed ones
        editor.set_human(HumanBone::Spine, "calf_l");
        let rig = editor.rig().unwrap();
        assert_eq!(rig.human(HumanBone::Spine), Some("calf_l"));
        assert_eq!(rig.human(HumanBone::Hips), Some("pelvis"));
        editor.guess_body();
        assert_eq!(editor.rig().unwrap().human(HumanBone::Spine), None);

        // a second one gets a name of its own
        editor.retarget_clip(&path);
        let again = editor.clip_doc().unwrap().path.as_str().to_owned();
        assert_eq!(
            again, "assets/anims/hero/kick_2.anim.ron",
            "{}",
            editor.status
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn changes_of_the_rig_are_undone_and_branch() {
        let (mut editor, root) = editor("anim_rig_undo");
        editor.anim.model = Some(AssetRef::new("assets/models/hero.glb"));
        editor.anim.selected = Some(1);
        editor.add_ik_chain();
        editor.set_human(HumanBone::Hips, "hips");
        let chains = |editor: &Editor| editor.rig().unwrap().ik_chains.len();
        assert_eq!(chains(&editor), 1);
        assert!(editor.can_undo());

        editor.undo();
        assert_eq!(editor.rig().unwrap().human(HumanBone::Hips), None);
        editor.undo();
        assert_eq!(chains(&editor), 0);
        assert!(!editor.can_undo());
        editor.redo();
        editor.redo();
        assert_eq!(editor.rig().unwrap().human(HumanBone::Hips), Some("hips"));
        assert!(!editor.can_redo());

        // a change after going back keeps what was taken back on a branch
        editor.undo();
        editor.set_human(HumanBone::Hips, "spine");
        let doc = editor.rig_doc().unwrap();
        assert_eq!(doc.history.len(), 4);
        let taken_back = (0..4)
            .find(|step| doc.history.step(*step).state.human(HumanBone::Hips) == Some("hips"))
            .unwrap();
        editor.rig_doc_mut().unwrap().jump(taken_back);
        assert_eq!(editor.rig().unwrap().human(HumanBone::Hips), Some("hips"));
        assert_eq!(chains(&editor), 1);

        // a change of the clip takes undo back to the clip
        editor.seek_clip(0.5);
        editor.key_bone();
        editor.undo();
        assert_eq!(editor.rig().unwrap().human(HumanBone::Hips), Some("hips"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_end_of_an_ik_chain_is_moved_by_the_bones_above_it() {
        let (mut editor, root) = editor("anim_ik");
        editor.anim.model = Some(AssetRef::new("assets/models/hero.glb"));
        editor.anim.bones = ["hips", "thigh", "shin", "foot"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| Bone {
                name: name.to_owned(),
                parent: index.checked_sub(1),
                depth: index,
                joint: true,
                rest: BoneTransform {
                    translation: Vec3::NEG_Y * index.min(1) as f32,
                    ..BoneTransform::IDENTITY
                },
            })
            .collect();
        editor.edit_clip(false, |clip| clip.tracks.clear());
        editor.anim.selected = Some(3);
        assert!(editor.rig().is_none());
        editor.add_ik_chain();
        let chain = editor.ik_chain().unwrap();
        assert_eq!((chain.tip.as_str(), chain.length), ("foot", 2));
        editor.add_ik_chain();
        assert_eq!(editor.rig().unwrap().ik_chains.len(), 1);

        // the foot hangs at -3, it is pulled up and forward
        let target = Vec3::new(0.0, -2.0, 0.8);
        editor.seek_clip(0.5);
        editor.begin_clip_change();
        editor.ik_reach(target);
        editor.end_clip_change();
        let clip = editor.clip().unwrap();
        let moved: Vec<&str> = clip
            .tracks
            .iter()
            .map(|track| track.bone.as_str())
            .collect();
        assert!(
            moved.contains(&"thigh") && moved.contains(&"shin"),
            "{moved:?}"
        );
        assert!(!moved.contains(&"hips"));
        let rest: Vec<BoneTransform> = editor.anim.bones.iter().map(|bone| bone.rest).collect();
        let parents: Vec<Option<usize>> =
            editor.anim.bones.iter().map(|bone| bone.parent).collect();
        let names = ["hips", "thigh", "shin", "foot"];
        let mut pose = rest.clone();
        sample_clip(
            clip,
            &ClipBinding::new(clip, &names),
            0.5,
            &rest,
            1.0,
            &mut pose,
        );
        let foot = Vec3::from(world_pose(&pose, &parents)[3].translation);
        assert!(foot.distance(target) < 1e-3, "{foot}");

        editor.undo();
        assert!(editor.clip().unwrap().tracks.is_empty());

        // the rig is a file next to the model, and no asset to pick
        editor.project.save().unwrap();
        assert!(root.join("assets/models/hero.rig.ron").is_file());
        editor.project.scan_assets();
        assert!(
            !editor
                .project
                .assets
                .iter()
                .any(|file| file.ends_with(".rig.ron"))
        );
        let mut again = Project::open(&root).unwrap();
        let index = again.rig(&AssetRef::new("assets/models/hero.glb"), 0);
        assert_eq!(again.rigs[index].def.ik_chains.len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_changed_clip_is_saved_with_the_project() {
        let (mut editor, root) = editor("anim_save");
        editor.edit_clip(false, |clip| clip.looping = false);
        editor.project.save().unwrap();
        assert!(!editor.clip_doc().unwrap().dirty);
        let text = std::fs::read(root.join("assets/anims/walk.anim.ron")).unwrap();
        assert!(!AnimClipDef::decode(&text).unwrap().looping);

        editor.new_clip();
        let path = editor.clip_doc().unwrap().path.clone();
        assert!(root.join(path.as_str()).is_file(), "{}", editor.status);
        assert_ne!(path.as_str(), "assets/anims/walk.anim.ron");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_playhead_steps_by_frames_and_keys() {
        let (mut editor, root) = editor("anim_steps");
        editor.key_bone_at("spine", 0.52);
        assert_eq!(times(&editor, 1), [0.0, 0.5, 1.0]);
        // the bone that got the key is the one at hand, and so is the key
        assert_eq!(editor.anim.selected, Some(1));
        assert_eq!(editor.anim.keys, [(1, 0.5)]);

        editor.seek_clip(0.0);
        editor.step_frame(1);
        assert!((editor.anim.time - 0.1).abs() < 1e-5);
        // the ends hold
        editor.step_frame(-5);
        assert_eq!(editor.anim.time, 0.0);
        editor.step_key(false);
        assert_eq!(editor.anim.time, 0.0);
        editor.step_key(true);
        assert_eq!(editor.anim.time, 0.5);
        editor.step_key(true);
        assert_eq!(editor.anim.time, 1.0);
        editor.step_key(true);
        editor.step_frame(1);
        assert_eq!(editor.anim.time, 1.0);
        editor.step_key(false);
        assert_eq!(editor.anim.time, 0.5);
        // stepping stops the clip
        editor.anim.playing = true;
        editor.step_frame(1);
        assert!(!editor.anim.playing);

        // without a clip nothing happens
        editor.close_clip();
        editor.step_frame(1);
        editor.step_key(true);
        editor.key_bone_at("spine", 0.2);
        editor.select_all_keys();
        editor.duplicate_keys(0.5);
        assert!(editor.anim.keys.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn keys_are_selected_copied_aside_and_forgotten_when_gone() {
        let (mut editor, root) = editor("anim_select");
        editor.select_all_keys();
        assert_eq!(editor.anim.keys.len(), 4);
        editor.select_track_keys(1, false);
        assert_eq!(editor.anim.keys, [(1, 0.0), (1, 1.0)]);
        editor.select_track_keys(0, true);
        editor.select_track_keys(0, true);
        assert_eq!(editor.anim.keys.len(), 4);
        // a track that is not there selects nothing and keeps what is
        editor.select_track_keys(9, false);
        assert_eq!(editor.anim.keys.len(), 4);

        // a copy lands beside the keys, they stay
        editor.anim.keys = vec![(0, 0.0)];
        editor.duplicate_keys(0.3);
        assert_eq!(times(&editor, 0), [0.0, 0.3, 1.0]);
        assert_eq!(editor.anim.keys, [(0, 0.3)]);
        // not before the start, and not onto itself
        editor.anim.keys = vec![(0, 0.0)];
        editor.duplicate_keys(-0.5);
        editor.duplicate_keys(0.0);
        assert_eq!(times(&editor, 0), [0.0, 0.3, 1.0]);
        // past the end the clip grows
        editor.anim.keys = vec![(0, 1.0)];
        editor.duplicate_keys(0.5);
        assert_eq!(times(&editor, 0), [0.0, 0.3, 1.0, 1.5]);
        assert_eq!(editor.clip().unwrap().duration, 1.5);

        // an undo takes the key away, the selection does not point at nothing
        assert_eq!(editor.anim.keys, [(0, 1.5)]);
        editor.undo();
        editor.prune_keys();
        assert!(editor.anim.keys.is_empty(), "{:?}", editor.anim.keys);
        editor.anim.keys = vec![(0, 0.0), (7, 0.0), (1, 0.25)];
        editor.anim.event = Some(3);
        editor.prune_keys();
        assert_eq!(editor.anim.keys, [(0, 0.0)]);
        assert_eq!(editor.anim.event, None);
        // moving or deleting with a stale selection is harmless
        editor.anim.keys = vec![(7, 0.0), (0, 0.77)];
        editor.move_keys(0.2);
        editor.delete_keys();
        editor.copy_keys();
        assert_eq!(times(&editor, 0), [0.0, 0.3, 1.0]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_clip_follows_what_happens_to_its_file() {
        let (mut editor, root) = editor("anim_files");
        let file = root.join("assets/anims/walk.anim.ron");
        let other = |duration: f32| {
            let mut clip = AnimClipDef::new(duration);
            clip.track_mut("hips").translation =
                Vec3Channel::Sampled(vec![(0.0, Vec3::ZERO), (duration, Vec3::X)]);
            clip.to_ron().unwrap()
        };

        // untouched here: what was written elsewhere is taken, undo brings the old back
        editor.anim.keys = vec![(1, 1.0)];
        editor.anim.time = 1.0;
        std::fs::write(&file, other(0.5)).unwrap();
        editor.follow_clip_files();
        let doc = editor.clip_doc().unwrap();
        assert_eq!(
            (doc.disk, doc.dirty),
            (Disk::Same, false),
            "{}",
            editor.status
        );
        assert_eq!(editor.clip().unwrap().tracks.len(), 1);
        // selection and playhead fit the new clip
        assert!(editor.anim.keys.is_empty());
        assert_eq!(editor.anim.time, 0.5);
        editor.follow_clip_files();
        assert_eq!(editor.clip().unwrap().duration, 0.5);
        editor.undo();
        assert_eq!(editor.clip().unwrap().tracks.len(), 2);
        editor.redo();

        // changed on both sides: nothing is taken or written until the user chose
        editor.edit_clip(false, |clip| clip.looping = false);
        std::fs::write(&file, other(0.25)).unwrap();
        editor.follow_clip_files();
        assert_eq!(editor.clip_doc().unwrap().disk, Disk::Changed);
        assert_eq!(editor.clip().unwrap().duration, 0.5);
        editor.save();
        assert!(
            editor.status.contains("changed outside"),
            "{}",
            editor.status
        );
        let on_disk = AnimClipDef::decode(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(on_disk.duration, 0.25);
        // "keep mine"
        editor.rewrite_open_clip();
        let doc = editor.clip_doc().unwrap();
        assert_eq!((doc.disk, doc.dirty), (Disk::Same, false));
        let on_disk = AnimClipDef::decode(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(on_disk.duration, 0.5);
        // "take the file"
        editor.edit_clip(false, |clip| clip.looping = true);
        std::fs::write(&file, other(0.75)).unwrap();
        editor.follow_clip_files();
        editor.reload_open_clip();
        assert_eq!(editor.clip().unwrap().duration, 0.75);
        assert!(!editor.clip_doc().unwrap().dirty);

        // a file that can not be read leaves the clip alone and is not read every second
        std::fs::write(&file, "not a clip").unwrap();
        editor.follow_clip_files();
        assert_eq!(
            editor.clip_doc().unwrap().disk,
            Disk::Broken,
            "{}",
            editor.status
        );
        assert_eq!(editor.clip().unwrap().duration, 0.75);
        editor.status.clear();
        editor.follow_clip_files();
        assert!(editor.status.is_empty(), "{}", editor.status);
        std::fs::write(&file, other(0.6)).unwrap();
        editor.follow_clip_files();
        assert_eq!(
            editor.clip_doc().unwrap().disk,
            Disk::Same,
            "{}",
            editor.status
        );
        assert_eq!(editor.clip().unwrap().duration, 0.6);

        // gone: the clip stays open, a save does not bring the file back by itself
        std::fs::remove_file(&file).unwrap();
        editor.follow_clip_files();
        assert_eq!(editor.clip_doc().unwrap().disk, Disk::Gone);
        assert!(editor.clip().is_some());
        editor.rewrite_open_clip();
        assert!(file.is_file());
        assert_eq!(editor.clip_doc().unwrap().disk, Disk::Same);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_open_clip_goes_along_when_its_file_is_renamed() {
        let (mut editor, root) = editor("anim_rename");
        editor.edit_clip(false, |clip| clip.looping = false);
        let new = editor
            .project
            .rename_asset("assets/anims/walk.anim.ron", "run")
            .unwrap();
        // the name changes, what kind of file it is does not
        assert_eq!(new, "assets/anims/run.anim.ron");
        assert_eq!(editor.clip_doc().unwrap().path.as_str(), new);
        editor.follow_clip_files();
        assert_eq!(editor.clip_doc().unwrap().disk, Disk::Same);
        editor.project.save().unwrap();
        assert!(root.join(&new).is_file());
        assert!(!root.join("assets/anims/walk.anim.ron").exists());
        let text = std::fs::read(root.join(&new)).unwrap();
        assert!(!AnimClipDef::decode(&text).unwrap().looping);

        // deleted in the editor: the next save does not bring it back
        editor.edit_clip(false, |clip| clip.looping = true);
        editor.project.remove_asset(&new).unwrap();
        editor.project.save().unwrap();
        assert!(!root.join(&new).exists());
        assert_eq!(editor.clip_doc().unwrap().disk, Disk::Gone);
        let _ = std::fs::remove_dir_all(root);
    }
}
