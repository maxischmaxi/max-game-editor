//! Animation workspace: a model on a stage, its bones and the clip that plays on it.

use bevy::{
    asset::LoadState,
    camera::primitives::Aabb,
    gizmos::transform_gizmo::{
        TransformGizmoFocus, TransformGizmoMode, TransformGizmoSettings, TransformGizmoState,
        TransformGizmoSystems,
    },
    gltf::GltfAssetLabel,
    mesh::skinning::SkinnedMesh,
    prelude::*,
    window::PrimaryWindow,
    world_serialization::{WorldAssetRoot, WorldInstanceReady},
};
use mge_anim::{
    BoneTransform, ClipBinding, CurveId, CurveKey, FIT_ANGLE, FIT_DISTANCE, KeyValues, RetargetRig,
    SAME_TIME, clip_time, curve_of_mut, guess_humanoid, ik_chain, key_rotation, key_scale,
    key_translation, reduce_curve, retarget_clip, sample_clip, sample_track, solve_ik, world_pose,
};
use mge_format::{AnimClipDef, AssetRef, HumanBone, IkChainDef, Interp, RigDef, TangentMode};
use mge_runtime::paths::resolve;

use crate::{
    anim_graph::MachineState,
    camera::ViewportCamera,
    gltf_anim,
    preview::{GizmoProxy, project_root},
    project::{self, ClipDoc},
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
    pub selected: Option<usize>,
    pub show_bones: bool,
    pub show_model: bool,
    pub load_failed: bool,
    /// Selected keys: index of their track and their time.
    pub keys: Vec<(usize, f32)>,
    /// Copied keys: their bone, how far after the first one they are, and their values.
    pub copied: Vec<(String, f32, KeyValues)>,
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
    /// The inspector lists the body parts of the model.
    pub show_body: bool,
    bounds: Option<(Vec3, Vec3)>,
}

impl Default for AnimState {
    fn default() -> Self {
        Self {
            model: None,
            scene: 0,
            open: None,
            time: 0.0,
            playing: false,
            speed: 1.0,
            bones: Vec::new(),
            selected: None,
            show_bones: true,
            show_model: true,
            load_failed: false,
            keys: Vec::new(),
            copied: Vec::new(),
            graph: false,
            curve_keys: Vec::new(),
            curve_shown: [true; 9],
            curve_view: None,
            event: None,
            machine: MachineState::default(),
            ik: true,
            show_body: false,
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

    /// Changes the open clip as one undo step. Changes in quick succession
    /// join into one when `coalesce` is set.
    pub fn edit_clip(&mut self, coalesce: bool, change: impl FnOnce(&mut AnimClipDef)) {
        self.anim.machine.focus = false;
        if let Some(doc) = self.clip_doc_mut() {
            doc.checkpoint(coalesce);
            change(&mut doc.def);
            doc.settle();
        }
    }

    /// Remembers the open clip before a change that takes a while, a drag.
    pub fn begin_clip_change(&mut self) {
        self.anim.machine.focus = false;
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

    /// Index of the track the open clip has for the selected bone.
    pub fn curve_track(&self) -> Option<usize> {
        let bone = &self.anim.bones.get(self.anim.selected?)?.name;
        self.clip()?
            .tracks
            .iter()
            .position(|track| track.bone == *bone)
    }

    /// Replaces dense keys by curves, on the track of the selected bone or on all.
    pub fn convert_to_curves(&mut self, all: bool) {
        let only = self.curve_track();
        if !all && only.is_none() {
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
        self.edit_clip(false, |clip| change(&mut clip.tracks[index], &keys));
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
            mge_anim::insert_curve_key(&mut clip.tracks[index], id, time);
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
                if let Some(curve) = curve_of_mut(&mut clip.tracks[index], id) {
                    gone += reduce_curve(curve, tolerance);
                }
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

    pub fn edit_rig(&mut self, change: impl FnOnce(&mut RigDef)) {
        let Some(model) = self.anim.model.clone() else {
            return;
        };
        let index = self.project.rig(&model, self.anim.scene);
        let doc = &mut self.project.rigs[index];
        let before = doc.def.clone();
        change(&mut doc.def);
        doc.dirty |= doc.def != before;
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
        self.edit_rig(|rig| {
            rig.ik_chains.push(IkChainDef {
                name: name.clone(),
                tip: name,
                length,
                pole: None,
            });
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
        keys.retain(|(track, _)| *track < clip.tracks.len());
        keys
    }

    pub fn delete_keys(&mut self) {
        let keys = self.picked_keys();
        if keys.is_empty() {
            return;
        }
        self.edit_clip(false, |clip| {
            for (track, time) in &keys {
                mge_anim::delete_keys(&mut clip.tracks[*track], &[*time]);
            }
            // tracks stay where they are, the selection goes by their index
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
            .filter_map(|(index, time)| {
                let track = &clip.tracks[*index];
                let values = mge_anim::keys_at(track, *time, self.rest_of(&track.bone));
                (!values.is_empty()).then(|| (track.bone.clone(), time - first, values))
            })
            .collect();
        if !copied.is_empty() {
            self.status = format!("copied {} key(s)", copied.len());
            self.anim.copied = copied;
        }
    }

    /// Puts the copied keys at the playhead, on the bones they came from.
    pub fn paste_keys(&mut self) {
        if self.anim.copied.is_empty() || self.clip().is_none() {
            return;
        }
        let copied = self.anim.copied.clone();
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
        self.edit_rig(|rig| {
            // what was guessed so far is kept with the change
            if rig.humanoid.is_empty() {
                rig.humanoid = guessed;
            }
            rig.set_human(part, bone);
        });
    }

    /// Names the body parts by the bone names again.
    pub fn guess_body(&mut self) {
        let names: Vec<&str> = self
            .anim
            .bones
            .iter()
            .map(|bone| bone.name.as_str())
            .collect();
        let guessed = guess_humanoid(&names);
        self.edit_rig(|rig| rig.humanoid = guessed);
    }

    /// Brings a clip made for another model to the staged one, as a new clip of its own.
    pub fn retarget_clip(&mut self, path: &AssetRef) {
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
        let Some(model) = self.anim.model.clone() else {
            return Err("there is no model on the stage".into());
        };
        if self.anim.bones.is_empty() {
            return Err("the model on the stage is still loading".into());
        }
        let index = self.project.clip(path)?;
        let clip = self.project.clips[index].def.clone();
        let Some(from) = clip.model.clone() else {
            return Err("the clip does not say which model it was made for".into());
        };
        if from == model {
            return Err("the clip is of this model already".into());
        }
        let mut source = gltf_anim::skeleton(&self.project.root.join(from.as_str()), 0)?;
        let rig = self.project.rig(&from, 0);
        source.humanoid = self.project.rigs[rig].def.humanoid.clone();
        if source.humanoid.is_empty() {
            source.humanoid = guess_humanoid(&source.names);
        }
        let bones = &self.anim.bones;
        let target = RetargetRig {
            names: bones.iter().map(|bone| bone.name.clone()).collect(),
            parents: bones.iter().map(|bone| bone.parent).collect(),
            rest: bones.iter().map(|bone| bone.rest).collect(),
            humanoid: self.humanoid(),
        };
        let mut made = retarget_clip(&clip, &source, &target);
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
}

/// Lines of the bones, drawn over the model.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct BoneGizmos;

pub fn plugin(app: &mut App) {
    app.init_gizmo_group::<BoneGizmos>()
        .add_systems(Startup, on_top)
        .add_systems(
            Update,
            (
                stage,
                collect,
                advance,
                crate::anim_graph::run,
                pick,
                hold_grip,
                draw,
            )
                .chain(),
        )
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

    for (entity, bone) in stage.entities.iter().zip(pose.iter()) {
        if let Ok(mut transform) = transforms.get_mut(*entity) {
            transform.set_if_neq(Transform {
                translation: bone.translation,
                rotation: bone.rotation,
                scale: bone.scale,
            });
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
        editor.clip()?;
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
            && let Some(doc) = editor.clip_doc_mut()
        {
            doc.settle();
        }
        return;
    };
    let Some((name, now)) = editor.bone_now() else {
        return;
    };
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
        editor.anim.time = time;
        if let Some(doc) = editor.clip_doc_mut() {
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
        editor.ik_reach(target);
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

    use mge_anim::key_times;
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

    fn bones(names: &[(&str, Option<usize>, Vec3)]) -> Vec<Bone> {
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
}
