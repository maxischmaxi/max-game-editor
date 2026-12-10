//! The behavior tree that is open in the AI workspace.

use std::collections::HashSet;

use bevy::prelude::*;
use mge_format::{AssetRef, BehaviorDef, BehaviorKind, BehaviorNodeDef, KeyDef, KeyKind};

use crate::{project::BehaviorDoc, state::Editor, workspace::Workspace};

/// Where the first node of a tree is put.
const TREE_CORNER: Vec2 = Vec2::new(260.0, 30.0);
/// Room left and above a tree that was just opened.
const TREE_MARGIN: Vec2 = Vec2::new(24.0, 30.0);
/// How far below its parent a new child is put, and how far beside the last one.
const CHILD_STEP: Vec2 = Vec2::new(180.0, 84.0);

#[derive(Default)]
pub struct BehaviorState {
    /// Index of the open tree in the project.
    pub open: Option<usize>,
    pub picked: Option<u32>,
    /// How far the tree is moved in its panel.
    pub pan: Vec2,
    /// A child is being chosen for this node.
    pub linking: Option<u32>,
    /// Files a component asked for that could not be read.
    pub unreadable: HashSet<AssetRef>,
}

impl Editor {
    pub fn behavior_doc(&self) -> Option<&BehaviorDoc> {
        (self.project.behaviors.get(self.behavior.open?)).filter(|doc| !doc.gone)
    }

    pub fn behavior_doc_mut(&mut self) -> Option<&mut BehaviorDoc> {
        (self.project.behaviors.get_mut(self.behavior.open?)).filter(|doc| !doc.gone)
    }

    /// Changes the open tree. A change that would leave a tree that cannot run is not made.
    pub fn edit_behavior(&mut self, coalesce: bool, change: impl FnOnce(&mut BehaviorDef)) {
        let Some(doc) = self.behavior_doc_mut() else {
            return;
        };
        let before = doc.def.clone();
        doc.checkpoint(coalesce);
        change(&mut doc.def);
        if let Err(error) = doc.def.check() {
            doc.def = before;
            doc.settle();
            self.status = format!("the tree stays as it is: {error}");
            return;
        }
        doc.settle();
    }

    pub fn open_behavior(&mut self, path: &AssetRef) {
        match self.project.behavior(path) {
            Ok(index) => self.show_behavior(index),
            Err(error) => self.status = format!("could not open {}: {error}", path.as_str()),
        }
    }

    pub fn new_behavior(&mut self) {
        match self.project.new_behavior("new") {
            Ok(index) => {
                // the root is where the eye falls first
                if let Some(root) = self.project.behaviors[index].def.nodes.first_mut() {
                    root.position = TREE_CORNER;
                }
                self.show_behavior(index);
            }
            Err(error) => self.status = format!("could not create the tree: {error}"),
        }
    }

    fn show_behavior(&mut self, index: usize) {
        if self.behavior.open != Some(index) {
            let unreadable = std::mem::take(&mut self.behavior.unreadable);
            self.behavior = BehaviorState {
                unreadable,
                ..default()
            };
            // the corner of the tree goes into the corner of the view, a tree grows to the right and down
            let def = &self.project.behaviors[index].def;
            let corner = (def.nodes.iter().map(|node| node.position)).reduce(Vec2::min);
            self.behavior.pan = corner.map_or(Vec2::ZERO, |corner| TREE_MARGIN - corner);
        }
        self.behavior.open = Some(index);
        self.workspace = Workspace::Ai;
        crate::workspace::remember(&self.project.root, self.workspace);
    }

    /// Adds a node, under `parent` when one is given.
    pub fn add_behavior_node(&mut self, kind: BehaviorKind, position: Vec2, parent: Option<u32>) {
        let mut added = None;
        self.edit_behavior(false, |def| {
            let mut node = BehaviorNodeDef::new(kind);
            node.position = position;
            if let Some(parent) = parent
                && let Some(above) = def.nodes.get(parent as usize)
            {
                // right of the children that are there
                let last = above
                    .children
                    .iter()
                    .filter_map(|child| def.nodes.get(*child as usize));
                let right = last.map(|child| child.position.x).reduce(f32::max);
                node.position = match right {
                    Some(right) => Vec2::new(right + CHILD_STEP.x, above.position.y + CHILD_STEP.y),
                    None => above.position + Vec2::new(0.0, CHILD_STEP.y),
                };
            }
            let index = def.add(node);
            if let Some(parent) = parent
                && def.link(parent, index).is_ok()
            {
                def.order(parent);
            }
            added = Some(index);
        });
        if let Some(doc) = self.behavior_doc()
            && let Some(added) = added
            && (added as usize) < doc.def.nodes.len()
        {
            self.behavior.picked = Some(added);
        }
    }

    /// Puts `child` under `parent`.
    pub fn link_behavior(&mut self, parent: u32, child: u32) {
        let mut refused = None;
        self.edit_behavior(false, |def| match def.link(parent, child) {
            Ok(()) => def.order(parent),
            Err(error) => refused = Some(error),
        });
        if let Some(error) = refused {
            self.status = error;
        }
    }

    /// Moves a node, with everything under it when `whole` is set.
    pub fn move_behavior_node(&mut self, node: u32, by: Vec2, whole: bool) {
        self.edit_behavior(true, |def| {
            let mut moved = vec![node];
            let mut next = 0;
            while whole && next < moved.len() {
                if let Some(above) = def.nodes.get(moved[next] as usize) {
                    moved.extend(above.children.iter().copied());
                }
                next += 1;
            }
            for index in moved {
                if let Some(node) = def.nodes.get_mut(index as usize) {
                    node.position += by;
                }
            }
            // children are asked from left to right
            if let Some(parent) = def.parent(node) {
                def.order(parent);
            }
        });
    }

    pub fn delete_behavior_node(&mut self) {
        let Some(picked) = self.behavior.picked.take() else {
            return;
        };
        self.behavior.linking = None;
        self.edit_behavior(false, |def| {
            if (picked as usize) < def.nodes.len() {
                def.remove(picked);
            }
        });
    }

    /// Adds a key with a name no other one has.
    pub fn add_behavior_key(&mut self, kind: KeyKind) {
        self.edit_behavior(false, |def| {
            let mut name = "key".to_owned();
            let mut count = 1;
            while def.key(&name).is_some() {
                count += 1;
                name = format!("key_{count}");
            }
            def.keys.push(KeyDef { name, kind });
        });
    }
}

#[cfg(test)]
mod tests {
    use mge_format::Document;

    use super::*;

    fn editor(name: &str) -> Editor {
        crate::anim::tests::editor(&format!("behavior_{name}")).0
    }

    fn wait() -> BehaviorKind {
        BehaviorKind::Wait {
            seconds: 1.0,
            spread: 0.0,
        }
    }

    #[test]
    fn a_tree_is_built_saved_and_read_again() {
        let mut editor = editor("build");
        editor.new_behavior();
        assert_eq!(editor.workspace, Workspace::Ai, "{}", editor.status);
        let path = editor.behavior_doc().unwrap().path.clone();
        assert_eq!(path.as_str(), "assets/ai/new.behavior.ron");

        editor.add_behavior_node(
            BehaviorKind::Sequence { reactive: false },
            Vec2::ZERO,
            Some(0),
        );
        assert_eq!(editor.behavior.picked, Some(1));
        editor.add_behavior_node(wait(), Vec2::ZERO, Some(1));
        editor.add_behavior_node(BehaviorKind::Invert, Vec2::ZERO, Some(1));
        editor.add_behavior_key(KeyKind::Entity);
        editor.add_behavior_key(KeyKind::Bool(false));
        let def = editor.behavior_doc().unwrap().def.clone();
        assert_eq!(def.nodes[0].children, vec![1]);
        assert_eq!(def.nodes[1].children, vec![2, 3]);
        assert!(def.nodes[3].position.x > def.nodes[2].position.x);
        assert_eq!(def.nodes[2].position.y, def.nodes[3].position.y);
        let names: Vec<_> = def.keys.iter().map(|key| key.name.as_str()).collect();
        assert_eq!(names, ["key", "key_2"]);

        // the order of children follows where they are
        let far = Vec2::new(-1000.0, 0.0);
        editor.move_behavior_node(3, far, true);
        assert_eq!(
            editor.behavior_doc().unwrap().def.nodes[1].children,
            vec![3, 2]
        );

        assert!(editor.project.is_dirty());
        editor.save();
        assert!(!editor.project.is_dirty(), "{}", editor.status);
        let stored = std::fs::read(editor.project.root.join(path.as_str())).unwrap();
        assert_eq!(
            BehaviorDef::decode(&stored).unwrap(),
            editor.behavior_doc().unwrap().def
        );
        let _ = std::fs::remove_dir_all(&editor.project.root);
    }

    #[test]
    fn what_cannot_run_is_not_made() {
        let mut editor = editor("refuse");
        editor.new_behavior();
        editor.add_behavior_node(
            BehaviorKind::Sequence { reactive: false },
            Vec2::ZERO,
            Some(0),
        );
        editor.add_behavior_node(wait(), Vec2::ZERO, Some(1));
        let before = editor.behavior_doc().unwrap().def.clone();
        // a node cannot hang under what hangs under it, and a leaf takes nothing
        editor.link_behavior(1, 0);
        assert_eq!(
            editor.behavior_doc().unwrap().def,
            before,
            "{}",
            editor.status
        );
        editor.link_behavior(2, 1);
        assert_eq!(
            editor.behavior_doc().unwrap().def,
            before,
            "{}",
            editor.status
        );

        // moving a node with what is under it
        editor.move_behavior_node(1, Vec2::new(10.0, 5.0), true);
        let def = &editor.behavior_doc().unwrap().def;
        assert_eq!(
            def.nodes[2].position,
            before.nodes[2].position + Vec2::new(10.0, 5.0)
        );
        editor.undo();
        assert_eq!(editor.behavior_doc().unwrap().def, before);

        // what was under a deleted node stays, loose
        editor.behavior.picked = Some(1);
        editor.delete_behavior_node();
        let def = &editor.behavior_doc().unwrap().def;
        assert_eq!(def.nodes.len(), 2);
        assert!(def.nodes[0].children.is_empty());
        assert_eq!(def.warnings().len(), 2, "{:?}", def.warnings());
        editor.undo();
        assert_eq!(editor.behavior_doc().unwrap().def, before);
        let _ = std::fs::remove_dir_all(&editor.project.root);
    }
}
