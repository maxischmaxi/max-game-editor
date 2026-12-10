use std::collections::BTreeMap;

use bevy_math::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind, PropertyValue};

/// What somebody does by itself: a tree of decisions over values it remembers.
///
/// The tree is asked from its root every tick. A node answers that it is done,
/// that it failed, or that it still runs, and the nodes above decide by that
/// what is asked next.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct BehaviorDef {
    /// The values the tree remembers, its blackboard.
    #[serde(default)]
    pub keys: Vec<KeyDef>,
    /// All nodes, they name their children by index. Nodes nothing leads to are kept
    /// and never asked.
    #[serde(default)]
    pub nodes: Vec<BehaviorNodeDef>,
    /// The node the tree starts at.
    #[serde(default)]
    pub root: u32,
}

/// How deep a tree may go.
pub const DEEPEST_BEHAVIOR: usize = 32;

/// A value of the blackboard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyDef {
    pub name: String,
    pub kind: KeyKind,
}

/// The kind of a key with the value it starts with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum KeyKind {
    Bool(bool),
    Int(i32),
    Float(f32),
    Text(String),
    /// A place in the map, `None` starts without one.
    Point(Option<Vec3>),
    /// Somebody else. Starts empty, a map fills it per entity.
    Entity,
}

impl KeyKind {
    pub fn label(&self) -> &'static str {
        match self {
            KeyKind::Bool(_) => "bool",
            KeyKind::Int(_) => "int",
            KeyKind::Float(_) => "float",
            KeyKind::Text(_) => "text",
            KeyKind::Point(_) => "point",
            KeyKind::Entity => "entity",
        }
    }

    /// Whether the key says where something is.
    pub fn is_place(&self) -> bool {
        matches!(self, KeyKind::Point(_) | KeyKind::Entity)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BehaviorNodeDef {
    /// Free text shown instead of the kind, may be empty.
    #[serde(default)]
    pub name: String,
    pub kind: BehaviorKind,
    /// Asked in this order.
    #[serde(default)]
    pub children: Vec<u32>,
    /// Where the node sits in the editor.
    #[serde(default)]
    pub position: Vec2,
}

impl BehaviorNodeDef {
    pub fn new(kind: BehaviorKind) -> Self {
        Self {
            name: String::new(),
            kind,
            children: Vec::new(),
            position: Vec2::ZERO,
        }
    }

    /// The name, or what the node does when it has none.
    pub fn title(&self) -> String {
        match self.name.is_empty() {
            true => self.kind.summary(),
            false => self.name.clone(),
        }
    }
}

/// How many children a node takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slots {
    None,
    One,
    Many,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BehaviorKind {
    /// Asks its children in order until one fails. Done when all are done.
    Sequence {
        /// Starts at the first child every tick instead of where it still runs,
        /// so an earlier child that fails now ends what runs behind it.
        #[serde(default)]
        reactive: bool,
    },
    /// Asks its children in order until one does not fail. Fails when all fail.
    Selector {
        /// Starts at the first child every tick, so an earlier child that
        /// can go now takes over from the one that runs behind it.
        #[serde(default)]
        reactive: bool,
    },
    /// Asks all children every tick.
    Parallel {
        #[serde(default)]
        until: ParallelEnd,
    },
    /// Done when its child fails and the other way around.
    Invert,
    /// Done whatever its child says, once it no longer runs.
    Succeed,
    /// Asks its child again when it is done. Fails when the child fails.
    Repeat {
        /// How often, 0 never ends.
        #[serde(default)]
        times: u32,
    },
    /// Fails for some seconds after its child was done.
    Cooldown { seconds: f32 },
    /// Ends its child and fails when it runs longer than this.
    TimeLimit { seconds: f32 },
    /// Done when the key passes the test, fails otherwise. Never runs.
    Check { key: String, test: KeyTest },
    /// Runs for some seconds, then is done.
    Wait {
        seconds: f32,
        /// Up to this many seconds are added by chance.
        #[serde(default)]
        spread: f32,
    },
    /// Walks to where the key says, with the nav agent of the entity. Fails
    /// when the key is empty or there is no way.
    MoveTo {
        key: String,
        /// How close counts as there, 0 takes the stop distance of the agent.
        #[serde(default)]
        reach: f32,
    },
    /// Picks a place on the navigation mesh around the entity and writes it to the key.
    PickPlace { key: String, radius: f32 },
    /// Turns to where the key says. Done at once.
    Face { key: String },
    /// Writes a value to a key. Done at once.
    Set { key: String, value: SetValue },
    /// Holds the trigger of the weapon in the hand, aimed at where the key
    /// says. Runs for the seconds given, fails when the key is empty.
    Shoot {
        key: String,
        #[serde(default)]
        seconds: f32,
    },
    /// Something the game does. Runs until the game says how it ended.
    Action {
        name: String,
        #[serde(default)]
        argument: String,
    },
}

/// When a parallel node is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ParallelEnd {
    /// Done when all children are done, fails as soon as one fails.
    #[default]
    All,
    /// Done as soon as one child is done, fails when all fail.
    Any,
}

/// What a check asks of a key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum KeyTest {
    /// The key holds something.
    Set,
    /// The key is empty.
    Unset,
    Is(bool),
    Greater(f32),
    Less(f32),
    Equals(i32),
    Text(String),
    /// The place of the key is closer than this many metres.
    Nearer(f32),
    /// The place of the key is further away than this many metres.
    Further(f32),
}

/// What a set node writes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SetValue {
    /// Empties the key.
    Nothing,
    Bool(bool),
    Int(i32),
    Float(f32),
    Text(String),
    Point(Vec3),
    /// Where the entity stands now.
    Here,
    /// What another key holds.
    Key(String),
}

impl BehaviorKind {
    /// One of every kind, as the editor offers them.
    pub fn all() -> Vec<BehaviorKind> {
        vec![
            BehaviorKind::Sequence { reactive: false },
            BehaviorKind::Selector { reactive: false },
            BehaviorKind::Parallel {
                until: ParallelEnd::All,
            },
            BehaviorKind::Invert,
            BehaviorKind::Succeed,
            BehaviorKind::Repeat { times: 0 },
            BehaviorKind::Cooldown { seconds: 1.0 },
            BehaviorKind::TimeLimit { seconds: 5.0 },
            BehaviorKind::Check {
                key: String::new(),
                test: KeyTest::Set,
            },
            BehaviorKind::Wait {
                seconds: 1.0,
                spread: 0.0,
            },
            BehaviorKind::MoveTo {
                key: String::new(),
                reach: 0.0,
            },
            BehaviorKind::PickPlace {
                key: String::new(),
                radius: 10.0,
            },
            BehaviorKind::Face { key: String::new() },
            BehaviorKind::Set {
                key: String::new(),
                value: SetValue::Nothing,
            },
            BehaviorKind::Shoot {
                key: String::new(),
                seconds: 1.0,
            },
            BehaviorKind::Action {
                name: String::new(),
                argument: String::new(),
            },
        ]
    }

    pub fn label(&self) -> &'static str {
        match self {
            BehaviorKind::Sequence { .. } => "sequence",
            BehaviorKind::Selector { .. } => "selector",
            BehaviorKind::Parallel { .. } => "parallel",
            BehaviorKind::Invert => "invert",
            BehaviorKind::Succeed => "succeed",
            BehaviorKind::Repeat { .. } => "repeat",
            BehaviorKind::Cooldown { .. } => "cooldown",
            BehaviorKind::TimeLimit { .. } => "time limit",
            BehaviorKind::Check { .. } => "check",
            BehaviorKind::Wait { .. } => "wait",
            BehaviorKind::MoveTo { .. } => "move to",
            BehaviorKind::PickPlace { .. } => "pick place",
            BehaviorKind::Face { .. } => "face",
            BehaviorKind::Set { .. } => "set",
            BehaviorKind::Shoot { .. } => "shoot",
            BehaviorKind::Action { .. } => "action",
        }
    }

    /// The kind with what it is about, like `move to target`.
    pub fn summary(&self) -> String {
        let label = self.label();
        match self {
            BehaviorKind::Sequence { reactive: true }
            | BehaviorKind::Selector { reactive: true } => {
                format!("{label} (reactive)")
            }
            BehaviorKind::Parallel {
                until: ParallelEnd::Any,
            } => format!("{label} (any)"),
            BehaviorKind::Repeat { times } if *times > 0 => format!("{label} {times}x"),
            BehaviorKind::Cooldown { seconds } | BehaviorKind::TimeLimit { seconds } => {
                format!("{label} {seconds}s")
            }
            BehaviorKind::Check { key, test } => match test {
                KeyTest::Set => format!("{key}?"),
                KeyTest::Unset => format!("no {key}?"),
                KeyTest::Is(true) => format!("{key}?"),
                KeyTest::Is(false) => format!("not {key}?"),
                KeyTest::Greater(value) => format!("{key} > {value}?"),
                KeyTest::Less(value) => format!("{key} < {value}?"),
                KeyTest::Equals(value) => format!("{key} = {value}?"),
                KeyTest::Text(value) => format!("{key} = \"{value}\"?"),
                KeyTest::Nearer(value) => format!("{key} nearer than {value}m?"),
                KeyTest::Further(value) => format!("{key} further than {value}m?"),
            },
            BehaviorKind::Wait { seconds, spread } if *spread > 0.0 => {
                format!("{label} {seconds}-{}s", seconds + spread)
            }
            BehaviorKind::Wait { seconds, .. } => format!("{label} {seconds}s"),
            BehaviorKind::MoveTo { key, .. }
            | BehaviorKind::Face { key }
            | BehaviorKind::Shoot { key, .. } => format!("{label} {key}"),
            BehaviorKind::PickPlace { key, radius } => format!("{key} = place within {radius}m"),
            BehaviorKind::Set { key, value } => match value {
                SetValue::Nothing => format!("clear {key}"),
                SetValue::Bool(value) => format!("{key} = {value}"),
                SetValue::Int(value) => format!("{key} = {value}"),
                SetValue::Float(value) => format!("{key} = {value}"),
                SetValue::Text(value) => format!("{key} = \"{value}\""),
                SetValue::Point(_) => format!("{key} = point"),
                SetValue::Here => format!("{key} = here"),
                SetValue::Key(other) => format!("{key} = {other}"),
            },
            BehaviorKind::Action { name, argument } if !argument.is_empty() => {
                format!("{name}({argument})")
            }
            BehaviorKind::Action { name, .. } if !name.is_empty() => name.clone(),
            _ => label.to_owned(),
        }
    }

    pub fn slots(&self) -> Slots {
        match self {
            BehaviorKind::Sequence { .. }
            | BehaviorKind::Selector { .. }
            | BehaviorKind::Parallel { .. } => Slots::Many,
            BehaviorKind::Invert
            | BehaviorKind::Succeed
            | BehaviorKind::Repeat { .. }
            | BehaviorKind::Cooldown { .. }
            | BehaviorKind::TimeLimit { .. } => Slots::One,
            BehaviorKind::Check { .. }
            | BehaviorKind::Wait { .. }
            | BehaviorKind::MoveTo { .. }
            | BehaviorKind::PickPlace { .. }
            | BehaviorKind::Face { .. }
            | BehaviorKind::Set { .. }
            | BehaviorKind::Shoot { .. }
            | BehaviorKind::Action { .. } => Slots::None,
        }
    }

    /// The keys the node reads or writes.
    pub fn visit_keys(&mut self, visit: &mut dyn FnMut(&mut String)) {
        match self {
            BehaviorKind::Check { key, .. }
            | BehaviorKind::MoveTo { key, .. }
            | BehaviorKind::PickPlace { key, .. }
            | BehaviorKind::Face { key }
            | BehaviorKind::Shoot { key, .. } => visit(key),
            BehaviorKind::Set { key, value } => {
                visit(key);
                if let SetValue::Key(other) = value {
                    visit(other);
                }
            }
            _ => {}
        }
    }
}

impl BehaviorDef {
    pub fn key(&self, name: &str) -> Option<usize> {
        self.keys.iter().position(|key| key.name == name)
    }

    /// The node that has `node` as a child.
    pub fn parent(&self, node: u32) -> Option<u32> {
        (self.nodes.iter())
            .position(|other| other.children.contains(&node))
            .map(|index| index as u32)
    }

    /// Adds a node nothing leads to yet. The first node of a tree is its root.
    pub fn add(&mut self, node: BehaviorNodeDef) -> u32 {
        if self.nodes.is_empty() {
            self.root = 0;
        }
        self.nodes.push(node);
        self.nodes.len() as u32 - 1
    }

    /// Whether `below` sits somewhere under `node`, or is it.
    pub fn is_under(&self, below: u32, node: u32) -> bool {
        let mut at = Some(below);
        let mut steps = 0;
        while let Some(index) = at {
            if index == node {
                return true;
            }
            steps += 1;
            if steps > self.nodes.len() {
                return false;
            }
            at = self.parent(index);
        }
        false
    }

    /// Makes `child` the last child of `parent`, taking it from where it was.
    /// A node that takes one child lets go of the one it had.
    pub fn link(&mut self, parent: u32, child: u32) -> Result<(), String> {
        let count = self.nodes.len() as u32;
        if parent >= count || child >= count {
            return Err("no such node".to_owned());
        }
        if self.is_under(parent, child) {
            return Err("a node can not sit under itself".to_owned());
        }
        if child == self.root {
            return Err("the root has nothing above it".to_owned());
        }
        match self.nodes[parent as usize].kind.slots() {
            Slots::None => {
                return Err(format!(
                    "{} takes no children",
                    self.nodes[parent as usize].kind.label()
                ));
            }
            Slots::One => self.nodes[parent as usize].children.clear(),
            Slots::Many => {}
        }
        self.unlink(child);
        self.nodes[parent as usize].children.push(child);
        self.order(parent);
        Ok(())
    }

    /// Takes the node from its parent, it stays with what is under it.
    pub fn unlink(&mut self, child: u32) {
        for node in &mut self.nodes {
            node.children.retain(|other| *other != child);
        }
    }

    /// Orders the children of a node from left to right as the editor shows them.
    pub fn order(&mut self, parent: u32) {
        let Some(node) = self.nodes.get(parent as usize) else {
            return;
        };
        let mut children = node.children.clone();
        children.sort_by(|a, b| {
            let x =
                |index: &u32| (self.nodes.get(*index as usize)).map_or(0.0, |node| node.position.x);
            x(a).total_cmp(&x(b))
        });
        self.nodes[parent as usize].children = children;
    }

    /// Removes a node. What was under it stays, with nothing above it.
    pub fn remove(&mut self, index: u32) {
        if index as usize >= self.nodes.len() {
            return;
        }
        self.nodes.remove(index as usize);
        for node in &mut self.nodes {
            node.children.retain(|child| *child != index);
            for child in &mut node.children {
                if *child > index {
                    *child -= 1;
                }
            }
        }
        if self.root > index {
            self.root -= 1;
        } else if self.root == index {
            // The first node nothing leads to takes over.
            self.root = (0..self.nodes.len() as u32)
                .find(|node| self.parent(*node).is_none())
                .unwrap_or(0);
        }
    }

    /// Makes a node the root, taking it from its parent.
    pub fn set_root(&mut self, node: u32) {
        if (node as usize) < self.nodes.len() {
            self.unlink(node);
            self.root = node;
        }
    }

    pub fn rename_key(&mut self, index: usize, name: &str) {
        let Some(key) = self.keys.get_mut(index) else {
            return;
        };
        let old = std::mem::replace(&mut key.name, name.to_owned());
        for node in &mut self.nodes {
            node.kind.visit_keys(&mut |key| {
                if *key == old {
                    name.clone_into(key);
                }
            });
        }
    }

    /// Whether the tree can be run, with what is wrong when it can not.
    pub fn check(&self) -> Result<(), String> {
        let count = self.nodes.len();
        if count == 0 {
            return Ok(());
        }
        if self.root as usize >= count {
            return Err(format!("the root is node {}, there are {count}", self.root));
        }
        let mut parents = vec![0u32; count];
        for (index, node) in self.nodes.iter().enumerate() {
            let allowed = match node.kind.slots() {
                Slots::None => 0,
                Slots::One => 1,
                Slots::Many => usize::MAX,
            };
            if node.children.len() > allowed {
                return Err(format!(
                    "node {index} ({}) has {} children, it takes {allowed}",
                    node.kind.label(),
                    node.children.len()
                ));
            }
            for child in &node.children {
                let Some(seen) = parents.get_mut(*child as usize) else {
                    return Err(format!(
                        "node {index} names child {child}, there are {count}"
                    ));
                };
                *seen += 1;
                if *seen > 1 {
                    return Err(format!("node {child} sits under more than one node"));
                }
            }
        }
        if parents[self.root as usize] > 0 {
            return Err("the root sits under another node".to_owned());
        }
        // Every node has one parent at most, so a walk from the root can only
        // run long, never in a circle.
        let mut open = vec![(self.root, 0usize)];
        while let Some((index, depth)) = open.pop() {
            if depth > DEEPEST_BEHAVIOR {
                return Err(format!(
                    "more than {DEEPEST_BEHAVIOR} nodes under each other"
                ));
            }
            for child in &self.nodes[index as usize].children {
                open.push((*child, depth + 1));
            }
        }
        Ok(())
    }

    /// What runs but most likely not as meant, for the editor to show.
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        if self.check().is_err() {
            return warnings;
        }
        let mut reached = vec![false; self.nodes.len()];
        let mut open = match self.nodes.is_empty() {
            true => Vec::new(),
            false => vec![self.root],
        };
        while let Some(index) = open.pop() {
            reached[index as usize] = true;
            open.extend(&self.nodes[index as usize].children);
        }
        for (index, node) in self.nodes.iter().enumerate() {
            if !reached[index] {
                continue;
            }
            if node.kind.slots() != Slots::None && node.children.is_empty() {
                warnings.push(format!(
                    "node {index} ({}) has nothing under it and fails",
                    node.kind.label()
                ));
            }
            let mut kind = node.kind.clone();
            kind.visit_keys(&mut |key| match self.key(key) {
                None if key.is_empty() => {
                    warnings.push(format!("node {index} ({}) names no key", node.kind.label()));
                }
                None => warnings.push(format!(
                    "node {index} ({}) names the key {key}, there is none",
                    node.kind.label()
                )),
                Some(_) => {}
            });
            if let BehaviorKind::Action { name, .. } = &node.kind
                && name.is_empty()
            {
                warnings.push(format!("node {index} (action) names no action"));
            }
        }
        let loose = reached.iter().filter(|reached| !**reached).count();
        if loose > 0 {
            warnings.push(format!("{loose} nodes are not part of the tree"));
        }
        warnings
    }
}

/// Runs a behavior tree for the entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BehaviorRefDef {
    pub asset: AssetRef,
    /// What keys start with for this entity instead of what the tree says,
    /// by name. An entity of the same map goes into a key for somebody else.
    #[serde(default)]
    pub values: BTreeMap<String, PropertyValue>,
}

impl Document for BehaviorDef {
    const KIND: DocumentKind = DocumentKind::Behavior;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(kind: BehaviorKind, children: &[u32]) -> BehaviorNodeDef {
        BehaviorNodeDef {
            children: children.to_vec(),
            ..BehaviorNodeDef::new(kind)
        }
    }

    fn wait() -> BehaviorKind {
        BehaviorKind::Wait {
            seconds: 1.0,
            spread: 0.0,
        }
    }

    fn sample() -> BehaviorDef {
        BehaviorDef {
            keys: vec![KeyDef {
                name: "target".to_owned(),
                kind: KeyKind::Entity,
            }],
            nodes: vec![
                node(BehaviorKind::Selector { reactive: true }, &[1, 3]),
                node(BehaviorKind::Sequence { reactive: false }, &[2]),
                node(
                    BehaviorKind::MoveTo {
                        key: "target".to_owned(),
                        reach: 2.0,
                    },
                    &[],
                ),
                node(wait(), &[]),
            ],
            root: 0,
        }
    }

    #[test]
    fn a_tree_passes() {
        assert_eq!(sample().check(), Ok(()));
        assert!(sample().warnings().is_empty(), "{:?}", sample().warnings());
        assert_eq!(BehaviorDef::default().check(), Ok(()));
    }

    #[test]
    fn what_can_not_run_is_refused() {
        let mut twice = sample();
        twice.nodes[1].children.push(3);
        assert!(twice.check().unwrap_err().contains("more than one"));

        let mut circle = sample();
        circle.nodes[1].children = vec![0];
        assert!(circle.check().is_err());

        let mut far = sample();
        far.nodes[0].children.push(9);
        assert!(far.check().unwrap_err().contains("child 9"));

        let mut leaf = sample();
        leaf.nodes[3].children.push(2);
        assert!(leaf.check().is_err());

        let mut deep = BehaviorDef::default();
        for index in 0..=DEEPEST_BEHAVIOR as u32 + 1 {
            deep.nodes.push(node(BehaviorKind::Invert, &[index + 1]));
        }
        deep.nodes.push(node(wait(), &[]));
        assert!(deep.check().unwrap_err().contains("under each other"));
    }

    #[test]
    fn linking_keeps_it_a_tree() {
        let mut tree = sample();
        assert!(tree.link(2, 0).is_err(), "a leaf takes nothing");
        assert!(tree.link(1, 0).is_err(), "the root goes nowhere");
        let invert = tree.add(BehaviorNodeDef::new(BehaviorKind::Invert));
        assert_eq!(tree.link(invert, 1), Ok(()));
        assert!(tree.link(1, invert).is_err(), "not under itself");
        assert_eq!(tree.parent(1), Some(invert));
        assert_eq!(tree.nodes[0].children, vec![3]);
        // One slot: the new child takes the place of the old one.
        assert_eq!(tree.link(invert, 3), Ok(()));
        assert_eq!(tree.nodes[invert as usize].children, vec![3]);
        assert_eq!(tree.parent(1), None);
        assert_eq!(tree.check(), Ok(()));
    }

    #[test]
    fn children_follow_their_places() {
        let mut tree = sample();
        tree.nodes[1].position.x = 50.0;
        tree.nodes[3].position.x = -50.0;
        tree.order(0);
        assert_eq!(tree.nodes[0].children, vec![3, 1]);
    }

    #[test]
    fn removing_moves_the_indices() {
        let mut tree = sample();
        tree.remove(1);
        assert_eq!(tree.nodes.len(), 3);
        assert_eq!(tree.nodes[0].children, vec![2]);
        assert_eq!(tree.check(), Ok(()));
        assert_eq!(tree.warnings(), vec!["1 nodes are not part of the tree"]);
        tree.remove(0);
        assert_eq!(tree.root, 0);
        assert_eq!(tree.check(), Ok(()));
    }

    #[test]
    fn a_renamed_key_is_followed() {
        let mut tree = sample();
        tree.rename_key(0, "enemy");
        assert!(tree.warnings().is_empty());
        tree.keys.clear();
        assert_eq!(tree.warnings().len(), 1);
    }

    #[test]
    fn it_survives_both_formats() {
        let tree = sample();
        let text = tree.to_ron().unwrap();
        assert_eq!(BehaviorDef::decode(text.as_bytes()).unwrap(), tree);
        let bytes = tree.to_bytes().unwrap();
        assert_eq!(BehaviorDef::decode(&bytes).unwrap(), tree);
    }
}
