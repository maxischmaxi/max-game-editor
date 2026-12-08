//! Named actions instead of keys: the game asks for "jump", the player decides
//! which key, mouse button or gamepad button that is.
//!
//! ```ignore
//! app.add_action(ActionDef::button("jump", "Jump", "game", vec![
//!     Binding::key(KeyCode::Space),
//!     Binding::pad(GamepadButton::South),
//! ]));
//!
//! fn jump(actions: Res<Actions>) {
//!     if actions.just_pressed("jump") { /* … */ }
//! }
//! ```
//!
//! Actions belong to a context. Only those of the top context and of
//! [`ALWAYS`] are live; a shown screen puts [`MENU`] on top. Gamepads need the
//! `gamepad` feature.

mod names;
mod store;

use std::collections::{BTreeMap, HashMap, HashSet};

use bevy::input::{
    InputSystems,
    gamepad::{Gamepad, GamepadAxis, GamepadButton},
    keyboard::{Key, KeyCode, KeyboardInput},
    mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseButton},
};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

pub use names::{glyph_of, text_of};
pub use store::{Bindings, BindingsFile, Rebind, RebindDone};

/// The context whose actions are live whatever is on top.
pub const ALWAYS: &str = "always";
/// The context on top while a screen is shown.
pub const MENU: &str = "menu";
/// The context a game starts in.
pub const GAME: &str = "game";

/// Built-in actions that walk through interfaces.
pub const UI_MOVE: &str = "ui_move";
pub const UI_ACCEPT: &str = "ui_accept";
pub const UI_BACK: &str = "ui_back";

/// How far a stick or trigger has to go to count as pressed.
const PRESSED: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Sign {
    Positive,
    Negative,
}

/// One thing a player can press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    Key(KeyCode),
    Mouse(MouseButton),
    WheelUp,
    WheelDown,
    Pad(GamepadButton),
    PadAxis(GamepadAxis, Sign),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PadStick {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Binding {
    Press(Source),
    /// Two sources as one axis.
    Pair {
        negative: Source,
        positive: Source,
    },
    /// Four sources as a stick, never faster diagonally.
    Cross {
        up: Source,
        down: Source,
        left: Source,
        right: Source,
    },
    Stick(PadStick),
    /// Pixels the mouse moved, times `scale` and the sensitivity.
    MouseMotion {
        scale: f32,
    },
}

impl Binding {
    pub fn key(key: KeyCode) -> Self {
        Binding::Press(Source::Key(key))
    }

    pub fn mouse(button: MouseButton) -> Self {
        Binding::Press(Source::Mouse(button))
    }

    pub fn pad(button: GamepadButton) -> Self {
        Binding::Press(Source::Pad(button))
    }

    pub fn keys(negative: KeyCode, positive: KeyCode) -> Self {
        Binding::Pair {
            negative: Source::Key(negative),
            positive: Source::Key(positive),
        }
    }

    pub fn cross(up: KeyCode, down: KeyCode, left: KeyCode, right: KeyCode) -> Self {
        Binding::Cross {
            up: Source::Key(up),
            down: Source::Key(down),
            left: Source::Key(left),
            right: Source::Key(right),
        }
    }

    pub fn wasd() -> Self {
        Self::cross(KeyCode::KeyW, KeyCode::KeyS, KeyCode::KeyA, KeyCode::KeyD)
    }

    pub fn arrows() -> Self {
        use KeyCode::*;
        Self::cross(ArrowUp, ArrowDown, ArrowLeft, ArrowRight)
    }

    pub fn dpad() -> Self {
        use GamepadButton::*;
        Binding::Cross {
            up: Source::Pad(DPadUp),
            down: Source::Pad(DPadDown),
            left: Source::Pad(DPadLeft),
            right: Source::Pad(DPadRight),
        }
    }

    /// The device a binding is pressed on.
    pub fn device(&self) -> Device {
        let of = |source: &Source| match source {
            Source::Pad(_) | Source::PadAxis(..) => Device::Gamepad,
            _ => Device::KeyboardMouse,
        };
        match self {
            Binding::Press(source) => of(source),
            Binding::Pair { positive, .. } => of(positive),
            Binding::Cross { up, .. } => of(up),
            Binding::Stick(_) => Device::Gamepad,
            Binding::MouseMotion { .. } => Device::KeyboardMouse,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Button,
    /// From -1 to 1.
    Axis,
    /// A direction not longer than 1.
    Stick,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionDef {
    pub name: &'static str,
    /// What a settings screen calls it.
    pub label: &'static str,
    pub kind: ActionKind,
    pub context: &'static str,
    pub bindings: Vec<Binding>,
    /// The player cannot rebind it.
    pub fixed: bool,
}

impl ActionDef {
    pub fn new(
        kind: ActionKind,
        name: &'static str,
        label: &'static str,
        context: &'static str,
        bindings: Vec<Binding>,
    ) -> Self {
        Self {
            name,
            label,
            kind,
            context,
            bindings,
            fixed: false,
        }
    }

    pub fn button(
        name: &'static str,
        label: &'static str,
        context: &'static str,
        bindings: Vec<Binding>,
    ) -> Self {
        Self::new(ActionKind::Button, name, label, context, bindings)
    }

    pub fn axis(
        name: &'static str,
        label: &'static str,
        context: &'static str,
        bindings: Vec<Binding>,
    ) -> Self {
        Self::new(ActionKind::Axis, name, label, context, bindings)
    }

    pub fn stick(
        name: &'static str,
        label: &'static str,
        context: &'static str,
        bindings: Vec<Binding>,
    ) -> Self {
        Self::new(ActionKind::Stick, name, label, context, bindings)
    }

    pub fn fixed(mut self) -> Self {
        self.fixed = true;
        self
    }
}

pub trait InputAppExt {
    /// Makes an action known. One of the same name is replaced.
    fn add_action(&mut self, action: ActionDef) -> &mut Self;
}

impl InputAppExt for App {
    fn add_action(&mut self, action: ActionDef) -> &mut Self {
        self.init_resource::<Actions>();
        self.world_mut().resource_mut::<Actions>().add(action);
        self
    }
}

/// What the player used last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Device {
    #[default]
    KeyboardMouse,
    Gamepad,
}

/// What is held on all devices in one frame.
#[derive(Debug, Clone, Default)]
pub(crate) struct Snapshot {
    pub down: HashSet<Source>,
    /// How far analog sources are pressed, from 0 to 1.
    pub amounts: HashMap<Source, f32>,
    /// Left and right stick, dead zone taken off.
    pub sticks: [Vec2; 2],
    pub mouse: Vec2,
}

impl Snapshot {
    fn amount(&self, source: &Source) -> f32 {
        let held = f32::from(u8::from(self.down.contains(source)));
        self.amounts.get(source).copied().unwrap_or(held)
    }

    /// The device that is used in this frame, none when it cannot be told.
    /// Moving the mouse says nothing, it is bumped too easily.
    pub fn device(&self) -> Option<Device> {
        let pad = |source: &Source| matches!(source, Source::Pad(_) | Source::PadAxis(..));
        let on_pad =
            self.down.iter().any(pad) || self.sticks.iter().any(|stick| stick.length() > PRESSED);
        let on_keys = self.down.iter().any(|source| !pad(source));
        match (on_pad, on_keys) {
            (true, false) => Some(Device::Gamepad),
            (false, true) => Some(Device::KeyboardMouse),
            _ => None,
        }
    }
}

/// Takes the dead zone off a stick and stretches the rest back to full length.
pub fn deadzone(stick: Vec2, zone: f32) -> Vec2 {
    let length = stick.length();
    if length <= zone || zone >= 1.0 {
        return Vec2::ZERO;
    }
    stick / length * ((length - zone) / (1.0 - zone)).min(1.0)
}

fn value(binding: &Binding, snapshot: &Snapshot, settings: &Bindings) -> Vec2 {
    match binding {
        Binding::Press(source) => {
            Vec2::new(f32::from(u8::from(snapshot.down.contains(source))), 0.0)
        }
        Binding::Pair { negative, positive } => {
            Vec2::new(snapshot.amount(positive) - snapshot.amount(negative), 0.0)
        }
        Binding::Cross {
            up,
            down,
            left,
            right,
        } => Vec2::new(
            snapshot.amount(right) - snapshot.amount(left),
            snapshot.amount(up) - snapshot.amount(down),
        )
        .clamp_length_max(1.0),
        Binding::Stick(stick) => snapshot.sticks[*stick as usize],
        Binding::MouseMotion { scale } => {
            let mut moved = snapshot.mouse * *scale * settings.mouse_sensitivity;
            if settings.invert_y {
                moved.y = -moved.y;
            }
            moved
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct State {
    value: Vec2,
    down: bool,
    was: bool,
    held: f32,
    /// Up until everything bound to it was let go once.
    blocked: bool,
}

#[derive(Debug, Clone)]
struct Entry {
    def: ActionDef,
    /// The bindings in use: those of the player or the defaults.
    active: Vec<Binding>,
    state: State,
}

/// The state of all actions. Unknown names are up and warn once.
#[derive(Resource, Debug)]
pub struct Actions {
    entries: Vec<Entry>,
    contexts: Vec<String>,
    /// A screen is shown.
    covered: bool,
    device: Device,
    /// What the keys are called on the layout of the player.
    labels: HashMap<KeyCode, String>,
    /// Counts what changes the texts of bindings.
    revision: u32,
}

impl Default for Actions {
    fn default() -> Self {
        let mut actions = Self {
            entries: Vec::new(),
            contexts: vec![GAME.to_owned()],
            covered: false,
            device: Device::default(),
            labels: HashMap::new(),
            revision: 0,
        };
        use GamepadButton::{East, South};
        let moves = vec![
            Binding::Stick(PadStick::Left),
            Binding::dpad(),
            Binding::arrows(),
        ];
        actions.add(ActionDef::stick(UI_MOVE, "Move", ALWAYS, moves).fixed());
        let accept = vec![Binding::key(KeyCode::Enter), Binding::pad(South)];
        actions.add(ActionDef::button(UI_ACCEPT, "Accept", ALWAYS, accept).fixed());
        let back = vec![Binding::key(KeyCode::Escape), Binding::pad(East)];
        actions.add(ActionDef::button(UI_BACK, "Back", ALWAYS, back).fixed());
        actions
    }
}

impl Actions {
    pub fn add(&mut self, def: ActionDef) {
        let entry = Entry {
            active: def.bindings.clone(),
            def,
            state: State::default(),
        };
        match self.place(entry.def.name) {
            Some(place) => self.entries[place] = entry,
            None => self.entries.push(entry),
        }
        self.revision += 1;
    }

    fn place(&self, action: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.def.name == action)
    }

    fn entry(&self, action: &str) -> Option<&Entry> {
        let found = self.place(action).map(|place| &self.entries[place]);
        if found.is_none() {
            warn_once!("an action that was never added is asked for: \"{action}\"");
        }
        found
    }

    fn state(&self, action: &str) -> State {
        self.entry(action)
            .map(|entry| entry.state)
            .unwrap_or_default()
    }

    pub fn pressed(&self, action: &str) -> bool {
        self.state(action).down
    }

    pub fn just_pressed(&self, action: &str) -> bool {
        let state = self.state(action);
        state.down && !state.was
    }

    pub fn just_released(&self, action: &str) -> bool {
        let state = self.state(action);
        !state.down && state.was
    }

    /// Seconds the action is held, 0 while it is up.
    pub fn held_for(&self, action: &str) -> f32 {
        self.state(action).held
    }

    pub fn axis(&self, action: &str) -> f32 {
        self.state(action).value.x
    }

    pub fn stick(&self, action: &str) -> Vec2 {
        self.state(action).value
    }

    /// Takes the press away for everybody who asks later, until it is let go.
    pub fn consume(&mut self, action: &str) {
        if let Some(place) = self.place(action) {
            self.entries[place].state = State {
                blocked: true,
                ..default()
            };
        }
    }

    pub fn push_context(&mut self, context: &str) {
        self.contexts.push(context.to_owned());
    }

    pub fn pop_context(&mut self) {
        if self.contexts.len() > 1 {
            self.contexts.pop();
        }
    }

    /// While covered the context is [`MENU`], whatever was pushed.
    #[cfg(feature = "ui")]
    pub(crate) fn cover(&mut self, covered: bool) {
        self.covered = covered;
    }

    /// The context on top.
    pub fn context(&self) -> &str {
        if self.covered {
            return MENU;
        }
        self.contexts.last().map_or(GAME, String::as_str)
    }

    pub fn device(&self) -> Device {
        self.device
    }

    /// All actions in the order they were added.
    pub fn defs(&self) -> impl Iterator<Item = &ActionDef> {
        self.entries.iter().map(|entry| &entry.def)
    }

    /// The bindings in use, those of the player or the defaults.
    pub fn bindings(&self, action: &str) -> &[Binding] {
        self.entry(action).map_or(&[], |entry| &entry.active)
    }

    /// The binding to show: the first one of the device in use.
    fn shown(&self, action: &str) -> Option<&Binding> {
        self.shown_on(action, self.device)
    }

    fn shown_on(&self, action: &str, device: Device) -> Option<&Binding> {
        let bindings = self.bindings(action);
        let fits = |binding: &&Binding| binding.device() == device;
        bindings.iter().find(fits).or(bindings.first())
    }

    /// Text and glyph name of an action on a device, whatever is in use.
    pub fn shown_as(&self, action: &str, device: Device) -> (String, String) {
        let Some(binding) = self.shown_on(action, device) else {
            return default();
        };
        let text = names::binding_text(binding, &self.labels);
        (text, names::binding_glyph(binding).unwrap_or_default())
    }

    /// Name of the picture of the binding, e.g. `key_space` or `pad_south`.
    pub fn glyph(&self, action: &str) -> Option<String> {
        names::binding_glyph(self.shown(action)?)
    }

    /// The binding as text, e.g. "Space" or "W A S D".
    pub fn text(&self, action: &str) -> Option<String> {
        Some(names::binding_text(self.shown(action)?, &self.labels))
    }

    /// One binding of an action as text, for settings screens.
    pub fn slot_text(&self, action: &str, slot: usize) -> Option<String> {
        let binding = self.bindings(action).get(slot)?;
        Some(names::binding_text(binding, &self.labels))
    }

    /// Changes whenever the texts of bindings may have changed.
    pub fn revision(&self) -> u32 {
        self.revision
    }

    /// Takes over what the player bound.
    pub(crate) fn adopt(&mut self, overrides: &BTreeMap<String, Vec<Binding>>) {
        for entry in &mut self.entries {
            let wanted = overrides.get(entry.def.name).unwrap_or(&entry.def.bindings);
            if entry.active != *wanted {
                entry.active = wanted.clone();
                self.revision += 1;
            }
        }
    }

    /// Everything is up until it was let go once.
    pub(crate) fn block_all(&mut self) {
        for entry in &mut self.entries {
            entry.state = State {
                blocked: true,
                ..default()
            };
        }
    }

    pub(crate) fn step(&mut self, snapshot: &Snapshot, settings: &Bindings, dt: f32, frozen: bool) {
        if let Some(device) = snapshot.device()
            && device != self.device
        {
            self.device = device;
            self.revision += 1;
        }
        let top = self.context().to_owned();
        for entry in &mut self.entries {
            let values = (entry.active.iter()).map(|binding| value(binding, snapshot, settings));
            let raw = match entry.def.kind {
                // a stick takes the first binding that is moved
                ActionKind::Stick => values.into_iter().find(|value| *value != Vec2::ZERO),
                _ => values.max_by(|a, b| a.length_squared().total_cmp(&b.length_squared())),
            }
            .unwrap_or_default();
            let live = !frozen && (entry.def.context == ALWAYS || entry.def.context == top);
            let state = &mut entry.state;
            state.blocked |= !live;
            if state.blocked {
                // nothing is released: a held key does not fire when its context comes back
                *state = State {
                    blocked: !live || raw != Vec2::ZERO,
                    ..default()
                };
                continue;
            }
            state.was = state.down;
            state.value = raw;
            state.down = raw.length() > PRESSED;
            state.held = if state.down { state.held + dt } else { 0.0 };
        }
    }
}

/// Reads the devices into one snapshot. All gamepads count as one.
#[allow(clippy::too_many_arguments)]
fn read(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    buttons: Option<Res<ButtonInput<MouseButton>>>,
    motion: Option<Res<AccumulatedMouseMotion>>,
    scroll: Option<Res<AccumulatedMouseScroll>>,
    pads: Query<&Gamepad>,
    settings: &Bindings,
) -> Snapshot {
    let mut snapshot = Snapshot::default();
    if let Some(keys) = keys {
        snapshot
            .down
            .extend(keys.get_pressed().map(|key| Source::Key(*key)));
    }
    if let Some(buttons) = buttons {
        let pressed = buttons.get_pressed();
        snapshot
            .down
            .extend(pressed.map(|button| Source::Mouse(*button)));
    }
    snapshot.mouse = motion.map_or(Vec2::ZERO, |motion| motion.delta);
    match scroll.map_or(0.0, |scroll| scroll.delta.y) {
        wheel if wheel > 0.0 => _ = snapshot.down.insert(Source::WheelUp),
        wheel if wheel < 0.0 => _ = snapshot.down.insert(Source::WheelDown),
        _ => {}
    }
    let mut triggers = [0.0f32; 2];
    for pad in &pads {
        snapshot
            .down
            .extend(pad.get_pressed().map(|button| Source::Pad(*button)));
        let sticks = [pad.left_stick(), pad.right_stick()];
        for (best, stick) in snapshot.sticks.iter_mut().zip(sticks) {
            let stick = deadzone(stick, settings.pad_deadzone);
            if stick.length_squared() > best.length_squared() {
                *best = stick;
            }
        }
        let axes = [GamepadAxis::LeftZ, GamepadAxis::RightZ];
        for (best, axis) in triggers.iter_mut().zip(axes) {
            *best = best.max(pad.get(axis).unwrap_or(0.0));
        }
    }
    use GamepadAxis::*;
    let [left, right] = snapshot.sticks;
    let axes = [
        (LeftStickX, left.x),
        (LeftStickY, left.y),
        (RightStickX, right.x),
        (RightStickY, right.y),
        (LeftZ, triggers[0]),
        (RightZ, triggers[1]),
    ];
    for (axis, amount) in axes {
        for (sign, amount) in [(Sign::Positive, amount), (Sign::Negative, -amount)] {
            let source = Source::PadAxis(axis, sign);
            let amount = amount.max(0.0);
            snapshot.amounts.insert(source, amount);
            if amount > PRESSED {
                snapshot.down.insert(source);
            }
        }
    }
    snapshot
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn update(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    buttons: Option<Res<ButtonInput<MouseButton>>>,
    motion: Option<Res<AccumulatedMouseMotion>>,
    scroll: Option<Res<AccumulatedMouseScroll>>,
    pads: Query<&Gamepad>,
    mut typed: MessageReader<KeyboardInput>,
    time: Res<Time>,
    mut actions: ResMut<Actions>,
    mut bindings: ResMut<Bindings>,
    mut rebind: ResMut<Rebind>,
    mut done: MessageWriter<RebindDone>,
) {
    let actions = actions.bypass_change_detection();
    for key in typed.read() {
        // the letter on the layout of the player, not the one of a US keyboard
        if let Key::Character(letter) = &key.logical_key {
            let label = letter.to_uppercase();
            if actions.labels.get(&key.key_code) != Some(&label) {
                actions.labels.insert(key.key_code, label);
                actions.revision += 1;
            }
        }
    }
    if bindings.is_changed() {
        actions.adopt(&bindings.overrides);
    }
    let snapshot = read(keys, buttons, motion, scroll, pads, &bindings);
    let listening = rebind.active().is_some();
    if listening
        && let Some(result) = rebind.step(actions, bindings.bypass_change_detection(), &snapshot)
    {
        if matches!(result, RebindDone::Bound { .. }) {
            bindings.set_changed();
        }
        done.write(result);
    }
    actions.step(&snapshot, &bindings, time.delta_secs(), listening);
}

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<Actions>()
        .init_resource::<Bindings>()
        .init_resource::<Rebind>()
        .add_message::<RebindDone>()
        .add_message::<KeyboardInput>()
        .add_systems(PreUpdate, update.after(InputSystems))
        .add_systems(Last, store::keep);
}

#[cfg(test)]
mod tests;
