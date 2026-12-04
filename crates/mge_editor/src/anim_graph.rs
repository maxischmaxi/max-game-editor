//! The animator that is open in the graph, and how it runs on the stage.

use bevy::prelude::*;
use mge_anim::{
    BoneTransform, ClipBinding, ClipInfo, Machine, ParamValue, PoseScratch, Step, layer_masks,
    pose_layers,
};
use mge_format::{
    AnimatorDef, AssetRef, LayerDef, MotionDef, StateDef, TransitionDef, TransitionFrom,
};

use crate::{project::AnimatorDoc, state::Editor, workspace::Workspace};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picked {
    State(usize),
    Transition(usize),
}

#[derive(Default)]
pub struct MachineState {
    /// Index of the open animator in the project.
    pub open: Option<usize>,
    /// Layer the graph shows.
    pub layer: usize,
    pub picked: Option<Picked>,
    /// How far the graph is moved in its panel.
    pub pan: Vec2,
    pub running: bool,
    /// The graph was used last, so the stage and undo follow it and not the clip.
    pub focus: bool,
    /// A transition is being drawn from here.
    pub linking: Option<TransitionFrom>,
    live: Option<Live>,
}

/// The open animator as it runs on the stage.
struct Live {
    key: (usize, u32),
    def: AnimatorDef,
    machine: Machine,
    /// Clip document of each clip of the animator.
    docs: Vec<Option<usize>>,
    /// Revision and bones each clip was bound for.
    bound: Vec<Option<(u32, ClipBinding)>>,
    bones: usize,
    infos: Vec<ClipInfo>,
    masks: Vec<Option<Vec<bool>>>,
    scratch: PoseScratch,
    pose: Vec<BoneTransform>,
    step: Step,
}

impl MachineState {
    /// Pose the animator puts the bones in, when the stage follows it.
    pub fn pose(&self, bones: usize) -> Option<&[BoneTransform]> {
        let live = self.live.as_ref()?;
        (self.focus && self.open.is_some() && live.pose.len() == bones).then_some(&live.pose[..])
    }

    /// State a layer is in and how far, while the animator was started.
    pub fn playing(&self, layer: usize) -> Option<(usize, f32)> {
        let current = self.live.as_ref()?.machine.layers.get(layer)?.current?;
        Some((current.state, current.phase))
    }

    /// Value a parameter has on the stage.
    pub fn param(&self, index: usize) -> Option<ParamValue> {
        self.live.as_ref()?.machine.params.get(index).copied()
    }

    pub fn set_param(&mut self, index: usize, value: ParamValue) {
        if let Some(live) = &mut self.live {
            live.machine.set(index, value);
        }
    }

    /// Sends the stage to a state, as a game would with `play`.
    pub fn go(&mut self, layer: usize, state: usize) {
        if let Some(live) = &mut self.live
            && layer < live.machine.layers.len()
        {
            live.machine.go(layer, state, 0.15, 0.0);
        }
    }

    /// Puts the animator back to where it starts.
    pub fn reset(&mut self) {
        self.running = false;
        self.live = None;
    }
}

impl Editor {
    pub fn animator_doc(&self) -> Option<&AnimatorDoc> {
        self.project.animators.get(self.anim.machine.open?)
    }

    pub fn animator_doc_mut(&mut self) -> Option<&mut AnimatorDoc> {
        self.project.animators.get_mut(self.anim.machine.open?)
    }

    /// Layer of the open animator the graph shows.
    pub fn graph_layer(&self) -> Option<&LayerDef> {
        self.animator_doc()?.def.layers.get(self.anim.machine.layer)
    }

    pub fn edit_animator(&mut self, coalesce: bool, change: impl FnOnce(&mut AnimatorDef)) {
        self.anim.machine.focus = true;
        // what does not run starts over with the changed values
        if !self.anim.machine.running {
            self.anim.machine.live = None;
        }
        if let Some(doc) = self.animator_doc_mut() {
            doc.checkpoint(coalesce);
            change(&mut doc.def);
            doc.settle();
        }
    }

    /// Changes the layer the graph shows.
    pub fn edit_layer(&mut self, coalesce: bool, change: impl FnOnce(&mut LayerDef)) {
        let layer = self.anim.machine.layer;
        self.edit_animator(coalesce, |def| {
            if let Some(layer) = def.layers.get_mut(layer) {
                change(layer);
            }
        });
    }

    pub fn open_animator(&mut self, path: &AssetRef) {
        let index = match self.project.animator(path) {
            Ok(index) => index,
            Err(error) => {
                self.status = format!("could not open {}: {error}", path.as_str());
                return;
            }
        };
        self.show_animator(index);
    }

    /// Makes an animator for the staged model out of its clips.
    pub fn new_animator(&mut self) {
        let model = self.anim.model.clone();
        match self.project.new_animator(model.as_ref()) {
            Ok(index) => self.show_animator(index),
            Err(error) => self.status = format!("could not create the animator: {error}"),
        }
    }

    fn show_animator(&mut self, index: usize) {
        if self.anim.machine.open != Some(index) {
            self.anim.machine = MachineState::default();
        }
        self.anim.machine.open = Some(index);
        self.anim.machine.focus = true;
        self.anim.playing = false;
        // stage the model its clips were made for
        let clips: Vec<AssetRef> = self.project.animators[index]
            .def
            .clips
            .iter()
            .map(|clip| clip.path.clone())
            .collect();
        let model = clips.iter().find_map(|path| {
            let clip = self.project.clip(path).ok()?;
            self.project.clips[clip].def.model.clone()
        });
        if let Some(model) = model
            && self.project.root.join(model.as_str()).is_file()
            && self.anim.model.as_ref() != Some(&model)
        {
            self.anim.model = Some(model);
            self.anim.scene = 0;
        }
        self.workspace = Workspace::Animation;
        crate::workspace::remember(&self.project.root, self.workspace);
    }

    pub fn toggle_machine(&mut self) {
        self.anim.machine.focus = true;
        self.anim.machine.running = !self.anim.machine.running;
        self.anim.playing = false;
    }

    /// Adds a state that plays a clip of the animator.
    pub fn add_state(&mut self, position: Vec2, clip: u32) {
        let Some(name) = self
            .animator_doc()
            .and_then(|doc| doc.def.clips.get(clip as usize))
            .map(|clip| clip.name.clone())
        else {
            return;
        };
        self.edit_layer(false, |layer| {
            let mut state = StateDef::new(&layer.free_name(&name), MotionDef::Clip(clip));
            state.position = position;
            layer.states.push(state);
        });
        let last = self.graph_layer().map(|layer| layer.states.len());
        self.anim.machine.picked = last
            .and_then(|count| count.checked_sub(1))
            .map(Picked::State);
    }

    /// Adds a transition, one out of a state waits for its end until it is told otherwise.
    pub fn link_states(&mut self, from: TransitionFrom, to: usize) {
        if from == TransitionFrom::State(to as u32) {
            return;
        }
        self.edit_layer(false, |layer| {
            let mut transition = TransitionDef::new(from, to as u32);
            if matches!(from, TransitionFrom::State(_)) {
                transition.exit_time = Some(1.0);
            }
            layer.transitions.push(transition);
        });
        let last = self.graph_layer().map(|layer| layer.transitions.len());
        self.anim.machine.picked = last
            .and_then(|count| count.checked_sub(1))
            .map(Picked::Transition);
    }

    pub fn delete_picked(&mut self) {
        let Some(picked) = self.anim.machine.picked.take() else {
            return;
        };
        self.edit_layer(false, |layer| match picked {
            Picked::State(state) if state < layer.states.len() => layer.remove_state(state as u32),
            Picked::Transition(index) if index < layer.transitions.len() => {
                layer.transitions.remove(index);
            }
            _ => {}
        });
    }

    /// Adds a clip file to the open animator, its index either way.
    pub fn animator_clip(&mut self, path: &str) -> Option<u32> {
        let doc = self.animator_doc()?;
        if let Some(index) = doc
            .def
            .clips
            .iter()
            .position(|clip| clip.path.as_str() == path)
        {
            return Some(index as u32);
        }
        let file = path.rsplit('/').next().unwrap_or(path);
        let name = file.split('.').next().unwrap_or(file).to_owned();
        let path = AssetRef::new(path);
        self.edit_animator(false, |def| {
            def.clips.push(mge_format::NamedRef { name, path });
        });
        Some(self.animator_doc()?.def.clips.len() as u32 - 1)
    }
}

/// Runs the open animator and works out the pose it gives.
pub(crate) fn run(mut editor: ResMut<Editor>, time: Res<Time>) {
    if editor.workspace != Workspace::Animation || editor.anim.machine.open.is_none() {
        return;
    }
    let editor = editor.as_mut();
    let Some((open, revision)) = editor
        .anim
        .machine
        .open
        .and_then(|open| Some((open, editor.project.animators.get(open)?.revision)))
    else {
        editor.anim.machine = MachineState::default();
        return;
    };
    if !editor.anim.machine.focus || editor.anim.bones.is_empty() {
        return;
    }

    let old = editor.anim.machine.live.take();
    let mut live = match old {
        Some(live) if live.key == (open, revision) => live,
        old => {
            let def = editor.project.animators[open].def.clone();
            let machine = match &old {
                Some(old) => Machine::renewed(&def, &old.def, &old.machine),
                None => Machine::new(&def),
            };
            let docs: Vec<Option<usize>> = def
                .clips
                .iter()
                .map(|clip| editor.project.clip(&clip.path).ok())
                .collect();
            Live {
                key: (open, revision),
                bound: vec![None; docs.len()],
                docs,
                def,
                machine,
                bones: 0,
                infos: Vec::new(),
                masks: Vec::new(),
                scratch: PoseScratch::default(),
                pose: Vec::new(),
                step: Step::default(),
            }
        }
    };

    let bones = &editor.anim.bones;
    let names: Vec<&str> = bones.iter().map(|bone| bone.name.as_str()).collect();
    if live.bones != bones.len() || live.masks.len() != live.def.layers.len() {
        let parents: Vec<Option<usize>> = bones.iter().map(|bone| bone.parent).collect();
        live.masks = layer_masks(&live.def, &names, &parents);
        live.bound.iter_mut().for_each(|bound| *bound = None);
        live.bones = bones.len();
    }
    let clips = &editor.project.clips;
    live.infos.clear();
    for (doc, bound) in live.docs.iter().zip(&mut live.bound) {
        let Some(doc) = doc.and_then(|doc| clips.get(doc)) else {
            live.infos.push(ClipInfo {
                duration: 0.0,
                looping: true,
            });
            continue;
        };
        live.infos.push(ClipInfo {
            duration: doc.def.duration,
            looping: doc.def.looping,
        });
        if bound.as_ref().is_none_or(|bound| bound.0 != doc.revision) {
            *bound = Some((doc.revision, ClipBinding::new(&doc.def, &names)));
        }
    }

    if editor.anim.machine.running {
        live.step.clear();
        let seconds = time.delta_secs() * editor.anim.speed;
        live.machine
            .advance(&live.def, &live.infos, seconds, &mut live.step);
    }

    let rest: Vec<BoneTransform> = bones.iter().map(|bone| bone.rest).collect();
    let (docs, bound) = (&live.docs, &live.bound);
    let clip = |index: u32| {
        let index = index as usize;
        let doc = clips.get((*docs.get(index)?)?)?;
        Some((&doc.def, &bound.get(index)?.as_ref()?.1))
    };
    pose_layers(
        &live.def,
        &live.machine,
        &live.infos,
        &clip,
        &rest,
        &live.masks,
        &mut live.scratch,
        &mut live.pose,
    );
    editor.anim.machine.live = Some(live);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::tests::editor;

    #[test]
    fn a_new_animator_has_a_state_for_each_clip_of_the_model() {
        let (mut editor, root) = editor("animator_new");
        editor.new_animator();
        let doc = editor.animator_doc().unwrap();
        assert!(root.join(doc.path.as_str()).is_file());
        assert_eq!(doc.def.layers.len(), 1);
        assert_eq!(editor.workspace, Workspace::Animation);
    }

    #[test]
    fn states_and_transitions_come_and_go_with_undo() {
        let (mut editor, _root) = editor("animator_edit");
        editor.new_animator();
        let clip = editor.animator_clip("assets/anims/walk.anim.ron").unwrap();
        assert_eq!(
            editor.animator_clip("assets/anims/walk.anim.ron"),
            Some(clip)
        );
        let before = editor.graph_layer().unwrap().states.len();

        editor.add_state(Vec2::new(10.0, 20.0), clip);
        editor.add_state(Vec2::new(10.0, 90.0), clip);
        let layer = editor.graph_layer().unwrap();
        assert_eq!(layer.states.len(), before + 2);
        assert_ne!(layer.states[before].name, layer.states[before + 1].name);

        editor.link_states(TransitionFrom::State(before as u32), before + 1);
        editor.link_states(TransitionFrom::State(before as u32), before);
        let layer = editor.graph_layer().unwrap();
        assert_eq!(layer.transitions.len(), 1);
        assert_eq!(layer.transitions[0].exit_time, Some(1.0));

        editor.anim.machine.picked = Some(Picked::State(before + 1));
        editor.delete_picked();
        let layer = editor.graph_layer().unwrap();
        assert_eq!(layer.states.len(), before + 1);
        assert!(layer.transitions.is_empty());

        editor.undo();
        let layer = editor.graph_layer().unwrap();
        assert_eq!(layer.states.len(), before + 2);
        assert_eq!(layer.transitions.len(), 1);
        assert!(editor.project.is_dirty());
    }
}
