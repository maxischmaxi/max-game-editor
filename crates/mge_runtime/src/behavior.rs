//! Lets entities decide by themselves what they do.
//!
//! An [`MgeBehavior`] runs a behavior tree made in the editor: every fixed
//! tick the tree is asked from its root, and its nodes walk the entity with
//! its [`NavAgent`], wait, check and write the values of its blackboard.
//!
//! What only the game can do is an action node. The tree tells when one
//! starts, the game says how it ended:
//!
//! ```ignore
//! app.register_behavior_action("bark", "Plays the bark and waits for it.");
//! app.add_observer(|action: On<BehaviorAction>, mut dogs: Query<&mut MgeBehavior>| {
//!     if action.name == "bark" {
//!         // ... and once it is over:
//!         dogs.get_mut(action.entity).unwrap().finish("bark", true);
//!     }
//! });
//! ```
//!
//! The game steers a tree through the blackboard: `behavior.set("alarm", true)`.

use std::sync::Arc;

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use mge_format::{
    BehaviorDef, BehaviorKind, EntityId, KeyKind, KeyTest, ParallelEnd, PropertyValue, SetValue,
};

use crate::assets::{MgeLoadError, read_document};
use crate::controller::{MoveIntent, yaw_towards};
use crate::nav::{Nav, NavAgent};

/// How far a goal that moves may get from where the agent was sent before it
/// is sent again.
const RESEND: f32 = 0.5;
/// How close to the wanted direction counts as facing it, in radians.
const FACING: f32 = 0.1;
/// Where a shot starts above the feet of the shooter, and where it aims above
/// the feet of somebody.
const EYE: f32 = 1.5;
const CHEST: f32 = 1.0;

/// A loaded behavior tree.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct MgeBehaviorAsset {
    pub def: Arc<BehaviorDef>,
}

#[derive(TypePath, Default)]
pub struct MgeBehaviorLoader;

impl AssetLoader for MgeBehaviorLoader {
    type Asset = MgeBehaviorAsset;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _ctx: &mut LoadContext<'_>,
    ) -> Result<MgeBehaviorAsset, MgeLoadError> {
        let def: BehaviorDef = read_document(reader).await?;
        def.check().map_err(MgeLoadError::Behavior)?;
        Ok(MgeBehaviorAsset { def: Arc::new(def) })
    }

    fn extensions(&self) -> &[&str] {
        &["behavior.ron", "behavior.bin"]
    }
}

/// What a key of the blackboard holds.
#[derive(Debug, Clone, PartialEq)]
pub enum BoardValue {
    Bool(bool),
    Int(i32),
    Float(f32),
    Text(String),
    Point(Vec3),
    Entity(Entity),
}

impl From<bool> for BoardValue {
    fn from(value: bool) -> Self {
        BoardValue::Bool(value)
    }
}

impl From<i32> for BoardValue {
    fn from(value: i32) -> Self {
        BoardValue::Int(value)
    }
}

impl From<f32> for BoardValue {
    fn from(value: f32) -> Self {
        BoardValue::Float(value)
    }
}

impl From<&str> for BoardValue {
    fn from(value: &str) -> Self {
        BoardValue::Text(value.to_owned())
    }
}

impl From<Vec3> for BoardValue {
    fn from(value: Vec3) -> Self {
        BoardValue::Point(value)
    }
}

impl From<Entity> for BoardValue {
    fn from(value: Entity) -> Self {
        BoardValue::Entity(value)
    }
}

/// How a node answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BehaviorStatus {
    Done,
    #[default]
    Failed,
    Running,
}

use BehaviorStatus::{Done, Failed, Running};

/// What a node remembers between ticks.
#[derive(Debug, Clone, Default)]
struct Run {
    active: bool,
    /// The child a sequence or selector stands at.
    child: u32,
    count: u32,
    /// When a wait, a shot or a time limit is over.
    until: f64,
    /// Until when a cooldown fails. Outlives the node being stopped.
    cool: f64,
    /// Where the agent was sent.
    goal: Vec3,
    /// How the game ended an action.
    verdict: Option<bool>,
    /// How it ended under a parallel node that still runs.
    held: Option<BehaviorStatus>,
    /// The tick it was asked last, with what it answered.
    seen: u32,
    last: BehaviorStatus,
}

/// Runs a behavior tree for the entity. See the [module](self).
#[derive(Component, Debug, Clone)]
#[require(Transform)]
pub struct MgeBehavior {
    /// The tree stands still, what runs is ended.
    pub paused: bool,
    asset: Option<Handle<MgeBehaviorAsset>>,
    def: Option<Arc<BehaviorDef>>,
    board: HashMap<String, BoardValue>,
    runs: Vec<Run>,
    clock: f64,
    tick: u32,
    seed: u32,
}

impl MgeBehavior {
    /// Runs a tree made in the editor.
    pub fn new(asset: Handle<MgeBehaviorAsset>) -> Self {
        Self {
            asset: Some(asset),
            ..Self::empty()
        }
    }

    /// Runs a tree built in code.
    ///
    /// # Panics
    /// When [`BehaviorDef::check`] refuses the tree.
    pub fn from_def(def: BehaviorDef) -> Self {
        if let Err(error) = def.check() {
            panic!("behavior tree can not be run: {error}");
        }
        let mut behavior = Self::empty();
        behavior.adopt(Arc::new(def));
        behavior
    }

    fn empty() -> Self {
        Self {
            paused: false,
            asset: None,
            def: None,
            board: HashMap::default(),
            runs: Vec::new(),
            clock: 0.0,
            tick: 0,
            seed: 0,
        }
    }

    /// Starts a key with a value, instead of what the tree says.
    pub fn with(mut self, key: &str, value: impl Into<BoardValue>) -> Self {
        self.set(key, value);
        self
    }

    pub fn asset(&self) -> Option<&Handle<MgeBehaviorAsset>> {
        self.asset.as_ref()
    }

    /// The tree, once it has loaded.
    pub fn def(&self) -> Option<&Arc<BehaviorDef>> {
        self.def.as_ref()
    }

    pub fn get(&self, key: &str) -> Option<&BoardValue> {
        self.board.get(key)
    }

    pub fn set(&mut self, key: &str, value: impl Into<BoardValue>) {
        let value = value.into();
        if self.board.get(key) != Some(&value) {
            self.board.insert(key.to_owned(), value);
        }
    }

    /// Empties a key.
    pub fn clear(&mut self, key: &str) {
        self.board.remove(key);
    }

    /// Whether a key holds `true`.
    pub fn flag(&self, key: &str) -> bool {
        self.board.get(key) == Some(&BoardValue::Bool(true))
    }

    /// The number a key holds, whole ones too.
    pub fn number(&self, key: &str) -> Option<f32> {
        match self.board.get(key)? {
            BoardValue::Float(value) => Some(*value),
            BoardValue::Int(value) => Some(*value as f32),
            _ => None,
        }
    }

    pub fn entity(&self, key: &str) -> Option<Entity> {
        match self.board.get(key)? {
            BoardValue::Entity(entity) => Some(*entity),
            _ => None,
        }
    }

    pub fn point(&self, key: &str) -> Option<Vec3> {
        match self.board.get(key)? {
            BoardValue::Point(point) => Some(*point),
            _ => None,
        }
    }

    /// All keys that hold something, in no order.
    pub fn board(&self) -> impl Iterator<Item = (&str, &BoardValue)> {
        self.board.iter().map(|(key, value)| (key.as_str(), value))
    }

    /// Whether an action node of that name waits for the game.
    pub fn acting(&self, action: &str) -> bool {
        self.actions(action).next().is_some()
    }

    /// Ends the action nodes of that name which run. `ok` tells the tree
    /// whether it worked.
    pub fn finish(&mut self, action: &str, ok: bool) {
        let waiting: Vec<usize> = self.actions(action).collect();
        for index in waiting {
            self.runs[index].verdict = Some(ok);
        }
    }

    fn actions<'a>(&'a self, action: &'a str) -> impl Iterator<Item = usize> + 'a {
        let nodes = self.def.as_ref().map(|def| def.nodes.as_slice());
        (nodes.unwrap_or_default().iter().enumerate())
            .filter(move |(index, node)| {
                matches!(&node.kind, BehaviorKind::Action { name, .. } if name == action)
                    && self.runs.get(*index).is_some_and(|run| run.active)
            })
            .map(|(index, _)| index)
    }

    /// What the nodes answered in the last tick, by index. Nodes that were
    /// not asked are left out.
    pub fn trace(&self) -> impl Iterator<Item = (u32, BehaviorStatus)> + '_ {
        (self.runs.iter().enumerate())
            .filter(|(_, run)| run.seen == self.tick && self.tick > 0)
            .map(|(index, run)| (index as u32, run.last))
    }

    /// Takes over a tree that has loaded or changed. What ran starts over,
    /// what the blackboard holds stays.
    fn adopt(&mut self, def: Arc<BehaviorDef>) {
        for key in &def.keys {
            if self.board.contains_key(&key.name) {
                continue;
            }
            let value = match &key.kind {
                KeyKind::Bool(value) => BoardValue::Bool(*value),
                KeyKind::Int(value) => BoardValue::Int(*value),
                KeyKind::Float(value) => BoardValue::Float(*value),
                KeyKind::Text(value) => BoardValue::Text(value.clone()),
                KeyKind::Point(Some(point)) => BoardValue::Point(*point),
                KeyKind::Point(None) | KeyKind::Entity => continue,
            };
            self.board.insert(key.name.clone(), value);
        }
        self.runs = vec![Run::default(); def.nodes.len()];
        self.def = Some(def);
    }

    /// Takes `by` from every place it remembers, the origin of the scene moved.
    pub(crate) fn shift(&mut self, by: Vec3) {
        for value in self.board.values_mut() {
            if let BoardValue::Point(point) = value {
                *point -= by;
            }
        }
        for run in &mut self.runs {
            run.goal -= by;
        }
    }
}

/// What a map sets for a key, as the blackboard holds it.
pub(crate) fn start_value(
    value: &PropertyValue,
    ids: &HashMap<EntityId, Entity>,
) -> Option<BoardValue> {
    Some(match value {
        PropertyValue::Bool(value) => BoardValue::Bool(*value),
        PropertyValue::Int(value) => BoardValue::Int(*value as i32),
        PropertyValue::Float(value) => BoardValue::Float(*value as f32),
        PropertyValue::String(value) => BoardValue::Text(value.clone()),
        PropertyValue::Vec3(value) => BoardValue::Point(*value),
        PropertyValue::Entity(Some(id)) => BoardValue::Entity(*ids.get(id)?),
        _ => return None,
    })
}

/// An action node started, the game takes it from here and ends it with
/// [`MgeBehavior::finish`].
#[derive(EntityEvent, Debug, Clone, PartialEq)]
pub struct BehaviorAction {
    pub entity: Entity,
    pub name: String,
    pub argument: String,
}

/// The tree turned away from an action node before the game ended it.
#[derive(EntityEvent, Debug, Clone, PartialEq)]
pub struct BehaviorActionStopped {
    pub entity: Entity,
    pub name: String,
}

/// The actions the game offers to trees, for the editor to list.
#[derive(Resource, Debug, Default, Clone)]
pub struct BehaviorActions(pub Vec<(String, String)>);

pub trait BehaviorActionsExt {
    /// Tells the editor about an action of the game: its name as action
    /// nodes use it and what it does.
    fn register_behavior_action(&mut self, name: &str, doc: &str) -> &mut Self;
}

impl BehaviorActionsExt for App {
    fn register_behavior_action(&mut self, name: &str, doc: &str) -> &mut Self {
        let mut actions = self
            .world_mut()
            .get_resource_or_insert_with(BehaviorActions::default);
        if !actions.0.iter().any(|(known, _)| known == name) {
            actions.0.push((name.to_owned(), doc.to_owned()));
        }
        self
    }
}

/// The trees are asked in it, in [`FixedUpdate`] before agents and bodies move.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BehaviorTick;

#[cfg(feature = "avian3d")]
type Hands<'w, 's> = Query<'w, 's, &'static mut crate::combat::WeaponIntent>;
#[cfg(not(feature = "avian3d"))]
type Hands<'w, 's> = Query<'w, 's, Entity, With<MgeBehavior>>;

/// Holds or lets go of the trigger of what the entity has in the hand.
/// Tells whether there is one.
#[cfg(feature = "avian3d")]
fn trigger(hands: &mut Hands, entity: Entity, aim: Option<(Vec3, Vec3)>) -> bool {
    let Ok(mut intent) = hands.get_mut(entity) else {
        return false;
    };
    match aim {
        Some((origin, direction)) => {
            intent.fire = true;
            intent.origin = origin;
            intent.direction = direction;
        }
        None => intent.fire = false,
    }
    true
}

#[cfg(not(feature = "avian3d"))]
fn trigger(_: &mut Hands, _: Entity, _: Option<(Vec3, Vec3)>) -> bool {
    false
}

/// One entity and what its tree may touch, for one tick.
struct Walk<'a, 'w, 's, 'hw, 'hs> {
    def: &'a BehaviorDef,
    runs: &'a mut [Run],
    board: &'a mut HashMap<String, BoardValue>,
    seed: &'a mut u32,
    clock: f64,
    tick: u32,
    entity: Entity,
    here: Vec3,
    yaw: f32,
    agent: Option<Mut<'a, NavAgent>>,
    intent: Option<Mut<'a, MoveIntent>>,
    /// Set when the tree turned an entity that has no body to do it.
    turned: Option<f32>,
    hands: &'a mut Hands<'hw, 'hs>,
    nav: &'a Nav<'w, 's>,
    places: &'a Query<'w, 's, &'static GlobalTransform>,
    started: Vec<(String, String)>,
    stopped: Vec<String>,
}

impl Walk<'_, '_, '_, '_, '_> {
    /// Where a key says, and whether it is somebody rather than a point.
    fn place(&self, key: &str) -> Option<(Vec3, bool)> {
        match self.board.get(key)? {
            BoardValue::Point(point) => Some((*point, false)),
            BoardValue::Entity(entity) => {
                (self.places.get(*entity).ok()).map(|place| (place.translation(), true))
            }
            _ => None,
        }
    }

    fn chance(&mut self) -> f32 {
        let mut seed = *self.seed;
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        *self.seed = seed;
        (seed >> 8) as f32 / (1u32 << 24) as f32
    }

    fn ask(&mut self, index: u32) -> BehaviorStatus {
        let status = self.decide(index);
        let run = &mut self.runs[index as usize];
        run.seen = self.tick;
        run.last = status;
        status
    }

    fn decide(&mut self, index: u32) -> BehaviorStatus {
        let def = self.def;
        let node = &def.nodes[index as usize];
        let at = index as usize;
        let only = node.children.first().copied();
        match &node.kind {
            BehaviorKind::Sequence { reactive } => self.row(at, &node.children, *reactive, Done),
            BehaviorKind::Selector { reactive } => self.row(at, &node.children, *reactive, Failed),
            BehaviorKind::Parallel { until } => self.all(at, &node.children, *until),
            BehaviorKind::Invert => match only.map(|child| self.ask(child)) {
                Some(Done) | None => Failed,
                Some(Failed) => Done,
                Some(Running) => Running,
            },
            BehaviorKind::Succeed => match only.map(|child| self.ask(child)) {
                Some(Running) => Running,
                Some(_) => Done,
                None => Failed,
            },
            BehaviorKind::Repeat { times } => match only.map(|child| self.ask(child)) {
                Some(Running) => Running,
                Some(Done) => {
                    let run = &mut self.runs[at];
                    run.count += 1;
                    match *times > 0 && run.count >= *times {
                        true => {
                            run.count = 0;
                            Done
                        }
                        // asked again in the next tick, a tree never spins inside one
                        false => Running,
                    }
                }
                Some(Failed) | None => {
                    self.runs[at].count = 0;
                    Failed
                }
            },
            BehaviorKind::Cooldown { seconds } => {
                let Some(child) = only else {
                    return Failed;
                };
                if !self.runs[child as usize].active && self.clock < self.runs[at].cool {
                    return Failed;
                }
                let status = self.ask(child);
                if status == Done {
                    self.runs[at].cool = self.clock + f64::from(*seconds);
                }
                status
            }
            BehaviorKind::TimeLimit { seconds } => {
                let Some(child) = only else {
                    return Failed;
                };
                if !self.runs[at].active {
                    self.runs[at].until = self.clock + f64::from(*seconds);
                }
                let status = self.ask(child);
                self.runs[at].active = status == Running;
                if status == Running && self.clock >= self.runs[at].until {
                    self.stop(child);
                    self.runs[at].active = false;
                    return Failed;
                }
                status
            }
            BehaviorKind::Check { key, test } => match self.passes(key, test) {
                true => Done,
                false => Failed,
            },
            BehaviorKind::Wait { seconds, spread } => {
                if !self.runs[at].active {
                    let extra = spread.max(0.0) * self.chance();
                    let run = &mut self.runs[at];
                    run.active = true;
                    run.until = self.clock + f64::from(seconds + extra);
                }
                self.until(at)
            }
            BehaviorKind::MoveTo { key, reach } => self.walk(at, key, *reach),
            BehaviorKind::PickPlace { key, radius } => {
                match self.nav.random_point(self.here, *radius, self.seed) {
                    Some(point) => {
                        self.board.insert(key.clone(), BoardValue::Point(point));
                        Done
                    }
                    None => Failed,
                }
            }
            BehaviorKind::Face { key } => {
                let Some((place, _)) = self.place(key) else {
                    return Failed;
                };
                self.face(place - self.here)
            }
            BehaviorKind::Set { key, value } => {
                let value = match value {
                    SetValue::Nothing => None,
                    SetValue::Bool(value) => Some(BoardValue::Bool(*value)),
                    SetValue::Int(value) => Some(BoardValue::Int(*value)),
                    SetValue::Float(value) => Some(BoardValue::Float(*value)),
                    SetValue::Text(value) => Some(BoardValue::Text(value.clone())),
                    SetValue::Point(point) => Some(BoardValue::Point(*point)),
                    SetValue::Here => Some(BoardValue::Point(self.here)),
                    SetValue::Key(other) => self.board.get(other).cloned(),
                };
                match value {
                    Some(value) => self.board.insert(key.clone(), value),
                    None => self.board.remove(key),
                };
                Done
            }
            BehaviorKind::Shoot { key, seconds } => {
                let Some((place, somebody)) = self.place(key) else {
                    self.stop(index);
                    return Failed;
                };
                let origin = self.here + Vec3::Y * EYE;
                let aim = match somebody {
                    true => place + Vec3::Y * CHEST,
                    false => place,
                };
                let direction = (aim - origin).normalize_or_zero();
                if !trigger(self.hands, self.entity, Some((origin, direction))) {
                    return Failed;
                }
                self.face(place - self.here);
                if !self.runs[at].active {
                    let run = &mut self.runs[at];
                    run.active = true;
                    run.until = self.clock + f64::from(*seconds);
                }
                let status = self.until(at);
                if status == Done {
                    trigger(self.hands, self.entity, None);
                }
                status
            }
            BehaviorKind::Action { name, argument } => {
                let run = &mut self.runs[at];
                if !run.active {
                    run.active = true;
                    run.verdict = None;
                    self.started.push((name.clone(), argument.clone()));
                    return Running;
                }
                match run.verdict.take() {
                    Some(ok) => {
                        run.active = false;
                        if ok { Done } else { Failed }
                    }
                    None => Running,
                }
            }
        }
    }

    /// A sequence or a selector: `pass` is the answer that moves on to the next child.
    fn row(
        &mut self,
        at: usize,
        children: &[u32],
        reactive: bool,
        pass: BehaviorStatus,
    ) -> BehaviorStatus {
        if children.is_empty() {
            return Failed;
        }
        let was = (self.runs[at].active).then_some(self.runs[at].child as usize);
        let first = match reactive {
            true => 0,
            false => was.unwrap_or(0),
        };
        for (place, child) in children.iter().enumerate().skip(first) {
            let status = self.ask(*child);
            if status == pass {
                continue;
            }
            // it holds or ends here, what ran behind is over
            if let Some(was) = was
                && was > place
            {
                self.stop(children[was]);
            }
            let run = &mut self.runs[at];
            run.active = status == Running;
            run.child = place as u32;
            return status;
        }
        self.runs[at].active = false;
        pass
    }

    fn all(&mut self, at: usize, children: &[u32], until: ParallelEnd) -> BehaviorStatus {
        if children.is_empty() {
            return Failed;
        }
        let (mut done, mut failed) = (0, 0);
        for child in children {
            let status = match self.runs[*child as usize].held {
                Some(held) => held,
                None => {
                    let status = self.ask(*child);
                    if status != Running {
                        self.runs[*child as usize].held = Some(status);
                    }
                    status
                }
            };
            match status {
                Done => done += 1,
                Failed => failed += 1,
                Running => {}
            }
        }
        let end = match until {
            ParallelEnd::All if failed > 0 => Some(Failed),
            ParallelEnd::All if done == children.len() => Some(Done),
            ParallelEnd::Any if done > 0 => Some(Done),
            ParallelEnd::Any if failed == children.len() => Some(Failed),
            _ => None,
        };
        match end {
            Some(status) => {
                for child in children {
                    self.stop(*child);
                }
                self.runs[at].active = false;
                status
            }
            None => {
                self.runs[at].active = true;
                Running
            }
        }
    }

    /// Runs until the clock passes what the node waits for.
    fn until(&mut self, at: usize) -> BehaviorStatus {
        match self.clock >= self.runs[at].until {
            true => {
                self.runs[at].active = false;
                Done
            }
            false => Running,
        }
    }

    fn passes(&self, key: &str, test: &KeyTest) -> bool {
        let value = self.board.get(key);
        let number = match value {
            Some(BoardValue::Float(value)) => Some(*value),
            Some(BoardValue::Int(value)) => Some(*value as f32),
            _ => None,
        };
        let distance = || {
            self.place(key)
                .map(|(place, _)| place.distance(self.here))
        };
        // somebody who is gone is as good as nobody
        let there = match value {
            Some(BoardValue::Entity(_)) => self.place(key).is_some(),
            Some(_) => true,
            None => false,
        };
        match test {
            KeyTest::Set => there,
            KeyTest::Unset => !there,
            KeyTest::Is(wanted) => value == Some(&BoardValue::Bool(*wanted)),
            KeyTest::Greater(than) => number.is_some_and(|number| number > *than),
            KeyTest::Less(than) => number.is_some_and(|number| number < *than),
            KeyTest::Equals(wanted) => value == Some(&BoardValue::Int(*wanted)),
            KeyTest::Text(wanted) => {
                matches!(value, Some(BoardValue::Text(text)) if text == wanted)
            }
            KeyTest::Nearer(than) => distance().is_some_and(|distance| distance < *than),
            KeyTest::Further(than) => distance().is_some_and(|distance| distance > *than),
        }
    }

    fn walk(&mut self, at: usize, key: &str, reach: f32) -> BehaviorStatus {
        let place = self.place(key).map(|(place, _)| place);
        let Some(agent) = &mut self.agent else {
            return Failed;
        };
        let Some(place) = place else {
            if self.runs[at].active {
                agent.stop();
                self.runs[at].active = false;
            }
            return Failed;
        };
        let run = &mut self.runs[at];
        let flat = (place - self.here).with_y(0.0).length();
        if reach > 0.0 && flat <= reach {
            if run.active {
                agent.stop();
                run.active = false;
            }
            return Done;
        }
        if !run.active || run.goal.distance(place) > RESEND {
            agent.go_to(place);
            run.active = true;
            run.goal = place;
            return Running;
        }
        if agent.moving() {
            return Running;
        }
        run.active = false;
        match agent.arrived() {
            true => Done,
            false => Failed,
        }
    }

    /// Turns towards a direction. Runs while a body still turns.
    fn face(&mut self, direction: Vec3) -> BehaviorStatus {
        let Some(yaw) = yaw_towards(direction) else {
            return Done;
        };
        match &mut self.intent {
            Some(intent) => {
                intent.face = Some(direction);
                let off = (yaw - self.yaw + std::f32::consts::PI)
                    .rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI;
                match off.abs() < FACING {
                    true => Done,
                    false => Running,
                }
            }
            None => {
                self.turned = Some(yaw);
                Done
            }
        }
    }

    /// Ends a node and everything under it that runs.
    fn stop(&mut self, index: u32) {
        let def = self.def;
        let node = &def.nodes[index as usize];
        for child in &node.children {
            self.stop(*child);
        }
        let run = &mut self.runs[index as usize];
        if run.active {
            match &node.kind {
                BehaviorKind::MoveTo { .. } => {
                    // another node may have sent the agent on already
                    if let Some(agent) = &mut self.agent
                        && agent.destination() == Some(run.goal)
                    {
                        agent.stop();
                    }
                }
                BehaviorKind::Shoot { .. } => {
                    trigger(self.hands, self.entity, None);
                }
                BehaviorKind::Action { name, .. } => self.stopped.push(name.clone()),
                _ => {}
            }
        }
        let run = &mut self.runs[index as usize];
        *run = Run {
            cool: run.cool,
            seen: run.seen,
            last: run.last,
            ..Run::default()
        };
    }
}

#[allow(clippy::type_complexity)]
fn think(
    time: Res<Time>,
    assets: Res<Assets<MgeBehaviorAsset>>,
    mut minds: Query<(
        Entity,
        &mut MgeBehavior,
        &GlobalTransform,
        &mut Transform,
        Option<&mut NavAgent>,
        Option<&mut MoveIntent>,
    )>,
    places: Query<&'static GlobalTransform>,
    nav: Nav,
    mut hands: Hands,
    mut commands: Commands,
) {
    let dt = f64::from(time.delta_secs());
    for (entity, mut behavior, global, mut transform, agent, mut intent) in &mut minds {
        let loaded = (behavior.asset.as_ref())
            .and_then(|handle| assets.get(handle))
            .map(|asset| &asset.def);
        if let Some(def) = loaded
            && !(behavior.def.as_ref()).is_some_and(|known| Arc::ptr_eq(known, def))
        {
            behavior.adopt(def.clone());
        }
        let Some(def) = behavior.def.clone() else {
            continue;
        };
        if def.nodes.is_empty() {
            continue;
        }
        let behavior = behavior.into_inner();
        if behavior.seed == 0 {
            behavior.seed = (entity.index_u32().wrapping_mul(0x9E37_79B9)) | 1;
        }
        let resting = behavior.paused;
        if resting && !behavior.runs.iter().any(|run| run.active) {
            continue;
        }
        behavior.clock += dt;
        behavior.tick = behavior.tick.wrapping_add(1).max(1);
        // the tree says anew every tick where to look
        if let Some(intent) = &mut intent
            && intent.face.is_some()
        {
            intent.face = None;
        }
        let mut walk = Walk {
            def: &def,
            runs: &mut behavior.runs,
            board: &mut behavior.board,
            seed: &mut behavior.seed,
            clock: behavior.clock,
            tick: behavior.tick,
            entity,
            here: global.translation(),
            yaw: transform.rotation.to_euler(EulerRot::YXZ).0,
            agent,
            intent,
            turned: None,
            hands: &mut hands,
            nav: &nav,
            places: &places,
            started: Vec::new(),
            stopped: Vec::new(),
        };
        match resting {
            true => walk.stop(def.root),
            false => {
                walk.ask(def.root);
            }
        }
        if let Some(yaw) = walk.turned {
            let (_, pitch, roll) = transform.rotation.to_euler(EulerRot::YXZ);
            transform.rotation = Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll);
        }
        for name in walk.stopped {
            commands.trigger(BehaviorActionStopped { entity, name });
        }
        for (name, argument) in walk.started {
            commands.trigger(BehaviorAction {
                entity,
                name,
                argument,
            });
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.init_asset::<MgeBehaviorAsset>()
        .init_asset_loader::<MgeBehaviorLoader>()
        .init_resource::<BehaviorActions>()
        .add_systems(
            FixedUpdate,
            think
                .in_set(BehaviorTick)
                .before(crate::nav::NavTick)
                .before(crate::controller::CharacterTick),
        );
}
