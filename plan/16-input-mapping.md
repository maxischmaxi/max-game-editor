# 16 – Input mapping

## Goal

Game code asks "was `jump` pressed?" instead of "was Space pressed?". Keyboard, mouse
and gamepad are bound to named actions, players can rebind them in a settings screen,
bindings are saved, and UI can show the right key or button glyph.

## Scope

- Runtime module `input` in `mge_runtime` (always compiled; gamepad support behind the
  Bevy feature `bevy_gilrs`).
- Default bindings declared in game code; player overrides in a small RON file.
- A rebinding flow and glyph names for the interface runtime (plan 08).
- Gamepad navigation of interfaces.

Not in scope: an input editor panel in the editor (bindings are code + player
settings, there is nothing per map), touch gestures, Steam Input, chords/combos,
input recording, local multiplayer (one player, all devices merged).

## Current state

- The game reads `ButtonInput<KeyCode>` and mouse motion directly
  (`/code/max-incremental/src/main.rs`).
- Bevy 0.20 has devices (`ButtonInput<KeyCode>`, `ButtonInput<MouseButton>`,
  `AccumulatedMouseMotion`, `AccumulatedMouseScroll`, `Gamepad` component) but no action
  mapping. Third party: `leafwing-input-manager` 0.22 and `bevy_enhanced_input` 0.27
  support Bevy 0.20.

## Decisions

1. **Own small module (~500 lines) instead of a crate.** The need is narrow: buttons,
   1D/2D axes, rebinding, one player. Both crates are larger than that, tie the game's
   action types to their traits, and are one more thing to break on every Bevy
   upgrade. (If chords, contexts with priorities or multiplayer are ever needed,
   switch to `bevy_enhanced_input` – the API below is close enough to wrap it.)
2. **Actions are strings** (`"jump"`, `"move"`), not an enum: the interface documents
   (plan 08) and settings files refer to them by name, and a typo is caught by a
   startup check (`Actions::validate` warns for bindings to unknown actions and
   unknown names queried in debug builds).
3. **Three action kinds**: `Button`, `Axis` (−1..1), `Stick` (Vec2, length ≤ 1).
4. **Contexts are a stack of names** (`"game"`, `"menu"`): an action belongs to one
   context (or `"always"`); only actions of the top context and `"always"` are live.
   Plan 08's `UiBlocksGame` pushes `"menu"` automatically.

## API: `crates/mge_runtime/src/input.rs` (new)

```rust
/// One physical input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    Key(KeyCode),
    Mouse(MouseButton),
    WheelUp, WheelDown,
    Pad(GamepadButton),
    /// Half of a stick or trigger axis.
    PadAxis(GamepadAxis, Sign),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Sign { Positive, Negative }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Binding {
    /// A button action.
    Press(Source),
    /// Two sources forming an axis.
    Pair { negative: Source, positive: Source },
    /// Four sources forming a stick (WASD).
    Cross { up: Source, down: Source, left: Source, right: Source },
    /// A gamepad stick as a whole.
    Stick(PadStick),            // Left | Right
    /// Mouse movement in pixels, scaled.
    MouseMotion { scale: f32 },
}

pub enum ActionKind { Button, Axis, Stick }

pub struct ActionDef {
    pub name: &'static str,
    /// Shown in the rebinding screen (a `#key` is translated, plan 17).
    pub label: &'static str,
    pub kind: ActionKind,
    pub context: &'static str,
    pub bindings: Vec<Binding>,     // defaults
    /// Hidden from the rebinding screen (mouse look).
    pub fixed: bool,
}

pub trait InputAppExt {
    fn add_action(&mut self, action: ActionDef) -> &mut Self;
}

/// Current state of all actions. Read this in game systems.
#[derive(Resource)]
pub struct Actions { .. }
impl Actions {
    pub fn pressed(&self, action: &str) -> bool;
    pub fn just_pressed(&self, action: &str) -> bool;
    pub fn just_released(&self, action: &str) -> bool;
    /// Seconds the button has been held, 0 when up.
    pub fn held_for(&self, action: &str) -> f32;
    pub fn axis(&self, action: &str) -> f32;
    pub fn stick(&self, action: &str) -> Vec2;
    /// Swallows the press so later systems do not see it.
    pub fn consume(&mut self, action: &str);

    pub fn push_context(&mut self, context: &str);
    pub fn pop_context(&mut self, context: &str);
    pub fn context(&self) -> &str;

    /// Which device was used last; switches glyphs.
    pub fn device(&self) -> Device;          // KeyboardMouse | Gamepad
    /// Glyph name of the first binding for the current device, e.g. "key_space", "pad_south".
    pub fn glyph(&self, action: &str) -> Option<String>;
    /// Readable text for the same binding: "Space", "A".
    pub fn text(&self, action: &str) -> Option<String>;
}

/// Player overrides. Empty = defaults.
#[derive(Resource, Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Bindings { pub overrides: BTreeMap<String, Vec<Binding>>, pub pad_deadzone: f32 /* 0.15 */, pub mouse_sensitivity: f32 /* 1.0 */, pub invert_y: bool }
impl Bindings {
    pub fn load_or_default(path: impl AsRef<Path>) -> Self;
    pub fn save(&self, path: impl AsRef<Path>) -> io::Result<()>;
    pub fn reset(&mut self, action: Option<&str>);
}

/// Rebinding: call `start`, the next pressed source becomes slot `slot` of the action.
#[derive(Resource, Default)]
pub struct Rebind { .. }
impl Rebind {
    pub fn start(&mut self, action: &str, slot: usize);
    pub fn cancel(&mut self);
    pub fn active(&self) -> Option<(&str, usize)>;
}
#[derive(Message, Debug, Clone)]
pub enum RebindDone { Bound { action: String, replaced: Option<String> }, Cancelled }
```

### Systems (`PreUpdate`, after `bevy::input::InputSystems`)

1. `read_devices`: build a `Snapshot { down: HashSet<Source>, pad_sticks: [Vec2; 2],
   mouse_delta: Vec2, wheel: f32 }` from the Bevy resources and **all** connected
   `Gamepad`s merged (largest magnitude wins). `PadAxis` sources are "down" above 0.5;
   their analog value is kept for axes. Apply a radial deadzone to sticks
   (`(len - dz) / (1 - dz)` rescale).
2. `evaluate`: for each action in a live context compute the value from the override or
   default bindings (first non-zero binding wins for sticks, max for buttons) and update
   `pressed/just_pressed/just_released/held_for`. Actions in non-live contexts are
   forced to "up" **without** generating `just_released`.
   `Cross` results are clamped to length 1 (no faster diagonals).
3. `rebind`: while `Rebind::active`, all actions read as "up"; the first new `Source`
   in the snapshot (ignore mouse motion and stick noise < 0.7) is written to
   `Bindings.overrides`; Escape cancels; if another rebindable action of the same or
   `"always"` context used that source, it loses it (`replaced`).
   `Stick`/`Cross` actions rebind one direction at a time in the UI (slots 0–3).
4. `track_device`: any key/mouse button → `KeyboardMouse`; any pad button or stick
   beyond 0.5 → `Gamepad`. Mouse *motion* does not switch (prevents flicker from desk
   bumps).

`Actions::pressed` on an unknown name: `debug_assert!`-free; log `warn_once` and return
false.

### Glyphs and interface integration (plan 08)

- Glyph names: `key_<name>` (lowercase `KeyCode` names without the `Key`/`Digit`
  prefix: `key_w`, `key_1`, `key_space`, `key_shift_left`), `mouse_left/right/middle`,
  `pad_south/east/west/north`, `pad_l1/r1/l2/r2`, `pad_start`, `pad_select`,
  `pad_dpad_up…`, `pad_stick_left/right`. One function `glyph_of(Source) -> String` and
  `text_of(Source) -> String`.
- Text placeholders gain a form `{@jump}`: replaced with `Actions::text("jump")`
  (re-evaluated when `device()` or bindings change). Extend plan 08's `parse_template`
  with a `Token::Action(name)`.
- Image widgets may use the asset path `glyph://jump` … no: keep it simple – an image
  node with `binding: Some("jump")` (new optional field `UiWidgetDef::Image.action`,
  `#[serde(default)]`) loads `ui/glyphs/<glyph name>.png` from the project and hides
  itself when the file is missing. The editor does not ship glyph art; document the
  naming so a free pack (e.g. Kenney input prompts, CC0) can be renamed into place.
- `UiAction` buttons can be triggered by an action: optional `shortcut: String` on
  `UiWidgetDef::Button` – when that action is `just_pressed` in the `"menu"`/top
  context, the button activates (and shows its pressed style for 0.1 s).
- Rebinding list: a `List` widget fed by the game from `UiValues::set_list("bindings",
  …)` with items `{ label, slot0, slot1 }` and the action
  `UiAction { name: "rebind", argument: "<action>:<slot>" }` → the game calls
  `Rebind::start`. Provide this as a ready helper
  `pub fn publish_bindings(actions: Res<Actions>, values: ResMut<UiValues>)` and
  `pub fn handle_rebind_actions(..)` behind the `ui` feature so games get the screen
  with two `add_systems` calls.

### Gamepad navigation of interfaces

Bevy 0.20 ships directional navigation (`bevy::input_focus::directional_navigation`,
bevy_ui `AutoDirectionalNavigation`). In the `ui` module:

- Buttons, sliders and toggles spawned from a `UiDef` get `AutoDirectionalNavigation`
  and `TabIndex(0)`.
- Built-in actions registered by `UiPlugin` in context `"always"`: `ui_move` (Stick:
  left pad stick, d-pad, arrow keys), `ui_accept` (pad south, Enter), `ui_back`
  (pad east, Escape).
- A system moves `InputFocus` with the navigator (`navigate(CompassOctant)`) on
  `ui_move` edges (initial delay 0.35 s, repeat 0.12 s), activates the focused widget on
  `ui_accept`, and calls `Ui::pop()` on `ui_back`.
- Focus is only *shown* (style state "focused" = same look as hover) while
  `Actions::device() == Gamepad`; with the mouse the hover state rules.
- When an interface is pushed, focus the first focusable node (or the one named
  `focus` in the document: new optional `UiDef.focus: Option<u32>`).

Read `bevy_ui-0.20.1/src/` for `AutoDirectionalNavigation` and
`bevy_input_focus-0.20.1/src/directional_navigation.rs` before writing; add the plugins
that are not in `DefaultPlugins` (`DirectionalNavigationPlugin`).

## Editor

- Interface inspector (plan 09): button field "shortcut" (`theme::text_field` with a
  popup of known action names – known = names found in `game.schema.ron`; extend plan
  02's schema dump with `actions: Vec<String>` so the editor can offer them), image
  field "binding glyph", document field "initial focus" (node `choice`).
- UI preview (plan 09): `segmented` "keyboard / gamepad" in the Preview panel to switch
  which glyphs and texts `{@action}` shows; focused-state button next to the forced
  hover/pressed buttons.
- Nothing else. No bindings panel.

## Steps

1. `Source`, `Binding`, pure evaluation (`evaluate(def, bindings, snapshot, previous)`)
   + tests.
2. Device reading, plugin, `Actions` resource, contexts; port the game's movement.
3. Gamepad: enable `bevy_gilrs` in the runtime features, deadzone, merge.
4. `Bindings` file + `Rebind` + tests. 5. Glyph/text names, `{@action}`.
6. Navigation + built-in ui actions. 7. Rebinding helpers + example interface.
8. Editor fields, schema `actions`.

## Tests

`input.rs`: `a_key_presses_its_action`, `just_pressed_lasts_one_frame`,
`a_pair_makes_an_axis`, `a_cross_is_not_faster_diagonally`, `deadzones_rescale`,
`overrides_replace_defaults`, `actions_outside_the_context_are_up`,
`leaving_a_context_does_not_release`, `consume_hides_the_press`,
`rebinding_takes_the_next_source`, `rebinding_steals_from_the_same_context_only`,
`escape_cancels_rebinding`, `fixed_actions_cannot_be_rebound`,
`mouse_motion_does_not_switch_the_device`, `glyph_names_are_stable` (table test over
all `Source`s used in defaults), `bindings_round_trip` (RON).
Headless app test: `pressing_accept_activates_the_focused_button` (send key messages,
needs feature `ui`).

## Done when

- The game has no direct `KeyCode` reads left; a gamepad moves the player and navigates
  every menu.
- A binding changed in the settings screen survives a restart and the HUD hint
  ("Press E") follows it and the device.

## Pitfalls

- `KeyCode` is the physical key; show the *label* (`text_of`) from the layout when
  possible: Bevy's `KeyboardInput.logical_key` gives the character – cache the last seen
  logical key per `KeyCode` and use it for `text()`, fall back to the US name.
- Gamepad axis noise: never treat a small axis value as "a source was pressed" during
  rebinding.
- egui-style "press any key" loops must ignore the click that started the rebind:
  require all sources to be released once before listening.
- Mouse look needs raw motion; `MouseMotion { scale }` × `mouse_sensitivity`,
  not affected by frame time.
- Serialising `KeyCode`/`GamepadButton` needs Bevy's `serialize` feature
  (`bevy_input/serialize`); enable it in `mge_runtime`'s Bevy feature list.
