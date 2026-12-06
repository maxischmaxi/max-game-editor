# 08 – Game UI: documents and runtime

## Goal

HUD, menus, shop lists and settings screens are described in UI documents, shown by the
runtime with `bevy_ui`, filled with live game values and report button presses as events.
The game writes no layout code. Plan 09 adds the editor for these documents; this plan
makes them work (documents can be written by hand in RON until 09 exists).

## Scope

- Document kind `Ui` (`ui/<name>.ui.ron`): a tree of nodes with layout, style, widget.
- Runtime feature `ui`: spawns a document as `bevy_ui` entities, data binding
  (values, lists, visibility), actions, screens stack, tooltips, world-anchored nodes,
  floating numbers.
- Reload when the file changes.

Not in scope: animations/transitions beyond a fade, rich text markup, custom shaders,
text input fields, 3D world-space UI panels, gamepad navigation (plan 16 adds focus
navigation), localisation (plan 17 hooks into the text lookup defined here).

## Current state

- `mge_runtime` does not enable `bevy_ui` (`crates/mge_runtime/Cargo.toml`).
- Bevy 0.20 has no UI asset format: BSN exists only as the `bsn!` macro. So the document
  format is ours.
- Bevy 0.20 UI facts (conventions §9): `Node` holds layout incl. `border_radius`;
  widgets come headless from `bevy::ui_widgets` (`Button` + `On<Activate>`, `Slider` +
  `ValueChange<f32>`, `Checkbox`, `ScrollArea`); state components `Hovered`, `Pressed`,
  `InteractionDisabled`; text is `Text` + `TextFont { font: FontSource, font_size:
  FontSize }` + `TextColor`; `ImageNode` with `NodeImageMode::Sliced(TextureSlicer)`;
  `UiScale` resource; any node blocks picking of the world unless `Pickable::IGNORE`.

## Decisions

1. **Flexbox only.** The format exposes a small, fixed subset of `Node` (row/column,
   gap, padding, align, size, absolute anchoring). No grid. A small subset is what makes
   the editor (09) and weaker implementers succeed.
2. **Binding by name, not by code.** The game writes values into a resource
   (`UiValues`); text uses `{name}` placeholders; lists repeat a template per item;
   buttons send a named action. The UI never calls game code and the game never touches
   UI entities.
3. **Styles are shared**: a document has named styles (colours, text sizes) so a restyle
   does not touch every node; one project-wide theme document can be referenced.
4. **Widgets are built on `bevy_ui_widgets`** (headless) and styled by us; not
   `bevy_feathers` (editor look, not skinnable).
5. Widget enum is closed. A game that needs something special spawns its own `bevy_ui`
   children under a node of kind `Slot` and owns them.

## Data format: `crates/mge_format/src/ui.rs` (new), `DocumentKind::Ui = 13`

```rust
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiDef {
    /// Size the layout was designed for; the runtime scales to the window.
    pub reference: Vec2,                 // default (1920, 1080)
    pub scale_mode: UiScaleMode,         // default Height
    /// Another ui document whose styles are used when a name is not found here.
    pub theme: Option<AssetRef>,
    pub styles: Vec<UiStyleDef>,
    pub nodes: Vec<UiNodeDef>,           // flat, like entities of a map
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiScaleMode { /* no scaling */ None, #[default] Height, Width, /* smaller of both */ Fit }

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiNodeDef {
    pub id: u32,                         // unique in the document, never reused
    pub parent: Option<u32>,             // None = root; order in `nodes` = sibling order
    pub name: String,
    pub layout: UiLayoutDef,
    pub look: UiLookDef,
    pub widget: UiWidgetDef,
    /// Name of a bool value; the node is removed from layout while it is false.
    pub visible_if: String,
    /// Name of a bool value; the node is greyed out and inert while it is false.
    pub enabled_if: String,
    /// Shown as a tooltip while hovered; may contain placeholders.
    pub tooltip: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiLayoutDef {
    pub direction: UiDirection,          // Row | Column (default Column)
    pub wrap: bool,
    pub gap: f32,
    pub padding: UiEdges,                // left, right, top, bottom in reference px
    pub margin: UiEdges,
    pub align: UiAlign,                  // cross axis of children: Start|Center|End|Stretch (default Stretch)
    pub justify: UiJustify,              // main axis: Start|Center|End|SpaceBetween|SpaceAround (default Start)
    pub width: UiSize,                   // Auto | Px(f32) | Percent(f32) | Fill(f32 /* flex grow */)
    pub height: UiSize,
    pub min: Vec2,                       // 0 = none
    pub max: Vec2,                       // 0 = none
    /// Takes the node out of the flow and pins it to an edge of its parent.
    pub anchor: Option<UiAnchorDef>,
    pub scroll: UiScroll,                // None | Vertical | Horizontal
    pub clip: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UiAnchorDef { pub to: UiCorner, pub offset: Vec2 }
/// TopLeft, Top, TopRight, Left, Center, Right, BottomLeft, Bottom, BottomRight
pub enum UiCorner { .. }

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiLookDef {
    /// Name of a style; fields set here override it.
    pub style: String,
    pub background: Option<UiFill>,
    pub border: Option<UiBorder>,        // width, color
    pub radius: Option<f32>,
    pub opacity: Option<f32>,
    pub text: Option<UiTextLook>,        // size, color, font: Option<AssetRef>, bold, align
    /// Looks while hovered / pressed / disabled, only for interactive widgets.
    pub hovered: Option<Box<UiStateLook>>,
    pub pressed: Option<Box<UiStateLook>>,
    pub disabled: Option<Box<UiStateLook>>,
}
pub struct UiStateLook { pub background: Option<UiFill>, pub border: Option<UiBorder>, pub text_color: Option<Rgba>, pub scale: Option<f32> }

pub enum UiFill {
    Color(Rgba),
    /// An image; `slice` > 0 keeps borders of that many pixels unstretched (9-slice).
    Image { image: AssetRef, tint: Rgba, slice: f32 },
}

pub struct UiStyleDef { pub name: String, pub look: UiLookDef }   // `look.style` here = parent style

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum UiWidgetDef {
    /// A container.
    #[default] Panel,
    Text { text: String },
    Image { image: AssetRef, tint: Rgba, keep_aspect: bool },
    /// Sends `UiAction { name: action, .. }` when pressed. Children are its content.
    Button { action: String, argument: String, repeat: f32 },
    /// A bar filled by a number value in 0..=1.
    Bar { value: String, fill: UiFill, direction: UiDirection },
    /// Repeats its single child once per item of a list value.
    List { items: String },
    Slider { value: String, min: f32, max: f32, step: f32, action: String },
    Toggle { value: String, action: String },
    /// Shows another ui document inside this node.
    Instance { ui: AssetRef },
    /// Empty node the game fills itself; found by name.
    Slot,
}
```

Rules: all sizes are in reference pixels. `References` visits images, fonts, theme and
instances. `UiDef::problems()` reports duplicate ids, missing parents, cycles, a `List`
without exactly one child, unknown style names, instances that include themselves.

### Placeholders

Inside `Text::text`, `tooltip` and `Button::argument`:

- `{gold}` – value `gold`, default formatting.
- `{gold:short}` (Big, default format) · `{gold:sci}` · `{rate:0.1}` (decimals) ·
  `{time:duration}` (seconds → "3m 20s") · `{chance:percent}` (0.25 → "25%") ·
  `{count:int}`.
- Inside a list template names resolve against the item first: `{name}`, `{cost}`.
  `{index}` is the item position (0-based), `{id}` the item id.
- `{{` and `}}` are literal braces. Unknown names render as `?name?` in debug builds
  (`cfg!(debug_assertions)`) and empty otherwise.
- `#key` at the very start of a text is a localisation key (plan 17); until then the
  text is shown as written.

Pure parser in `mge_format`: `pub fn parse_template(text: &str) -> Vec<TemplatePart>`
(`Literal(String) | Value { name: String, format: ValueFormat }`) + tests. The runtime and
the editor both use it.

## Runtime: `crates/mge_runtime/src/ui/` (new), feature `ui`

`Cargo.toml`: `ui = ["bevy/bevy_ui", "bevy/bevy_ui_render", "bevy/bevy_ui_widgets",
"bevy/bevy_text", "bevy/default_font", "bevy/bevy_picking", "bevy/ui_picking"]`
(verify the exact feature names against `bevy-0.20.1/Cargo.toml`; add what a missing
symbol requires). The game's own `bevy` dependency with default features already has all
of them.

Modules: `mod.rs` (plugin, public API), `values.rs`, `spawn.rs`, `bind.rs`, `widgets.rs`,
`screens.rs`, `tooltip.rs`, `world.rs` (anchors, floating text).

### Public API

```rust
/// Values the interfaces show. The game writes, the ui reads.
#[derive(Resource, Default)]
pub struct UiValues { .. }
impl UiValues {
    pub fn set(&mut self, name: &str, value: impl Into<UiValue>);   // only marks changed when different
    pub fn get(&self, name: &str) -> Option<&UiValue>;
    pub fn set_list(&mut self, name: &str, items: Vec<UiItem>);
    pub fn bool(&self, name: &str) -> bool;                         // missing → false
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiValue { Bool(bool), Number(f64), Big(Big), Text(String), Color(Color), Image(Handle<Image>) }
// From<bool>, From<f32>, From<f64>, From<i32>, From<u32>, From<u64>, From<Big>, From<&str>, From<String>

#[derive(Debug, Clone, PartialEq, Default)]
pub struct UiItem { pub id: String, pub values: HashMap<String, UiValue> }
impl UiItem { pub fn new(id: impl Into<String>) -> Self; pub fn with(self, name: &str, value: impl Into<UiValue>) -> Self; }

/// A button was pressed, a slider moved or a toggle switched.
#[derive(Message, Debug, Clone)]
pub struct UiAction {
    pub name: String,
    /// The button's argument with placeholders filled, e.g. the item id in a list.
    pub argument: String,
    /// New value of a slider (or 0/1 of a toggle).
    pub value: f32,
    /// Id of the list item the widget sits in, empty outside lists.
    pub item: String,
}

/// Shows interfaces. One screen stack plus any number of overlays (hud).
#[derive(SystemParam)]
pub struct Ui<'w, 's> { .. }
impl Ui<'_, '_> {
    pub fn show(&mut self, name: &str) -> Entity;        // overlay, stays until hidden
    pub fn hide(&mut self, name: &str);
    pub fn is_shown(&self, name: &str) -> bool;
    pub fn push(&mut self, name: &str);                  // screen on top of the stack (menu); covers input below
    pub fn pop(&mut self);
    pub fn top(&self) -> Option<&str>;
    /// Entity of a `Slot` node by name inside a shown interface.
    pub fn slot(&self, interface: &str, node: &str) -> Option<Entity>;
    /// A number that rises and fades at a world position ("+1.5 K").
    pub fn float_text(&mut self, text: impl Into<String>, at: Vec3, color: Color);
}

/// Format used by `{value}` and `{value:short}` for big numbers.
#[derive(Resource, Default)] pub struct UiNumberFormat(pub mge_num::Format);

/// Pins a shown interface or node to a world position (name plates, prices over objects).
#[derive(Component)] pub struct UiFollow { pub target: Entity, pub offset: Vec3 }
```

Names are the `NamedRef::name`s of `.ui.ron` entries in `WorldDef::documents`
(plan 07 added that list; if 07 is not done yet, add the list here exactly as 07
describes it).

### Spawning (`spawn.rs`)

- Asset `MgeUi { def: UiDef, images: Vec<Handle<Image>>, fonts, theme: Option<Handle<MgeUi>>, instances }`,
  loader (conventions §5.4), folder `ui` in `DOCUMENT_DIRS`.
- A shown interface is a root entity `UiRoot { name, handle }` with a full-window
  `Node { width: percent(100), height: percent(100), position_type: Absolute }` and
  **`Pickable::IGNORE`**. Its nodes are spawned beneath once the asset and its
  dependencies are loaded; on `AssetEvent::Modified` they are despawned and spawned again
  (state such as scroll position is lost; fine).
- Every spawned node gets `UiNode { id, interface: Entity }` and `Name`.
- Layout mapping (`fn node_of(layout: &UiLayoutDef) -> Node`): direct translation to
  `Node` fields; `Fill(g)` → `flex_grow: g, flex_basis: px(0)`; `anchor` →
  `position_type: Absolute` and the matching `left/right/top/bottom` (`Center` uses
  `left: percent(50)` + `UiTransform` translation of −50 %; check `UiTransform` in
  `bevy_ui-0.20.1/src/ui_transform.rs`); `scroll` → `overflow: scroll_y()` +
  `ScrollPosition` + the `ScrollArea` marker from `bevy_ui_widgets`.
  Panels without background, border or widget get `Pickable::IGNORE` so empty layout
  containers do not block world clicks; everything visible blocks.
- Look: resolve `style` chain (node → named style → its parent style → theme document),
  first `Some` wins per field → `BackgroundColor` / `ImageNode` (sliced when
  `slice > 0`) / `BorderColor::all` + `Node.border` / `Node.border_radius` /
  `TextFont` + `TextColor` + `TextLayout`. Opacity multiplies alpha of all colours of the
  node (not inherited by children in Bevy; apply recursively when spawning).
- Scaling: a system sets `UiScale` from window size, `reference` and `scale_mode` of the
  top-most interface (overlay or screen) each time the window resizes.

### Binding (`bind.rs`)

- At spawn each text with placeholders gets `BoundText { parts: Vec<TemplatePart>, scope: Option<(String /*list*/, String /*item id*/)> }`;
  nodes with `visible_if`/`enabled_if` get `BoundFlag`; bars `BoundBar`; lists `BoundList`.
- One system per kind runs only when `UiValues` changed (`resource_changed::<UiValues>`)
  and rewrites only when the rendered string/value differs from the current one.
  `UiValues::set` compares before marking, so setting the same value every frame is free.
- `visible_if` false → `Node.display = Display::None` (keeps the entity).
  `enabled_if` false → insert `InteractionDisabled`, apply the `disabled` look.
- Lists: keep children keyed by item id. On change: despawn children of removed ids,
  spawn the template for new ids, reorder with `insert_children`/`ChildOf` order to
  match, leave unchanged items alone (their texts update through `BoundText`). Never
  rebuild the whole list for a value change – shop lists update every frame in an
  incremental game.
- Number formatting: `Number` → up to 2 decimals trimmed, or the placeholder's format;
  `Big` → `UiNumberFormat`.

### Widgets (`widgets.rs`)

- Button: `bevy::ui_widgets::Button` on the node; observer `On<Activate>` writes
  `UiAction` (argument rendered through the same template code, list scope included).
  `repeat > 0`: while `Pressed`, send again at that rate. Looks: a system reacting to
  changes of `Hovered` / `Pressed` / `InteractionDisabled` swaps background, border,
  text colour and `UiTransform` scale according to `hovered/pressed/disabled`.
- Slider / Toggle: `Slider` + `SliderValue`/`SliderRange`/`SliderStep` and `Checkbox`
  with our own visuals (track, fill and thumb nodes spawned by us). They are
  **controlled**: on `ValueChange` write `UiAction { name: action, value }` and, if
  `value` names a `UiValues` entry, the widget follows that entry. The game is expected
  to store the value and write it back to `UiValues` (document this; it is the same
  pattern for settings menus).
- Bar: a child node whose width (or height) is `percent(value * 100)`, clamped.
- Tooltip (`tooltip.rs`): one shared tooltip entity (`GlobalZIndex(1000)`,
  `Pickable::IGNORE`); when a node with a tooltip is `Hovered` for 0.4 s show it near the
  pointer, clamped to the window; text rendered through the template code. Style name
  `tooltip` from the document or theme.
- Screens (`screens.rs`): `push` shows the interface with a higher `GlobalZIndex` and a
  full-window node that is pickable (blocks everything below, world included);
  resource `UiBlocksGame(bool)` is true while the stack is not empty – the interaction
  plugin (plan 04) sets `InteractionEnabled` from it. Escape handling is game code.
- Floating text (`world.rs`): pooled text nodes; each frame project the stored world
  position with `Camera::world_to_viewport` (camera = the one with `IsDefaultUiCamera`
  or the first active 3D/2D camera), write `Node.left/top`, rise 60 px/s, fade over
  0.9 s, then return to the pool. Cap 64 live; drop the oldest.
- `UiFollow`: same projection for a whole interface root or node; hidden when the target
  is behind the camera.

## Export

Conventions §5.8; all `.ui.ron` in `world.documents` are exported; images and fonts
through `References`.

## Steps

1. Format (`ui.rs`, template parser, problems) + tests; `documents` list if missing.
2. Feature + loader + `Ui::show` spawning panels, text, images with layout and look.
   Example `crates/mge_runtime/examples/ui.rs` with a hand-written document in
   `examples/data/`.
3. `UiValues`, bound text, flags, bars. 4. Buttons + `UiAction` + state looks.
5. Lists with keyed diffing. 6. Screens stack, scaling. 7. Slider, toggle.
8. Tooltip. 9. Floating text, `UiFollow`. 10. Styles/theme chain, instances, slots.
11. Reload on change. 12. Game: HUD with currency, a generator list with buy buttons.

## Tests

- format: `interfaces_round_trip`, `templates_split_into_parts`, `braces_can_be_escaped`,
  `a_list_needs_one_child`, `an_instance_must_not_include_itself`.
- runtime `tests/ui.rs` (headless: `MinimalPlugins` + the plugins `bevy_ui` layout needs;
  look at how Bevy's own `bevy_ui` tests build an app; assert on components, not pixels):
  `nodes_are_spawned_in_order`, `a_text_shows_its_value`,
  `setting_the_same_value_changes_nothing` (change detection on `Text`),
  `a_hidden_node_takes_no_space` (`Display::None`), `a_button_sends_its_action`
  (trigger `Activate` by hand), `a_list_adds_and_removes_items_by_id`,
  `list_items_keep_their_entities`, `an_item_button_carries_the_item_id`,
  `a_disabled_button_is_inert`, `styles_fall_back_to_the_theme`,
  `pushing_a_screen_blocks_the_game`.

## Done when

- The example shows a HUD with a counter that follows `UiValues`, a scrolling list with
  30 items updating every frame at stable frame time, and a button that sends an action.
- Editing the `.ui.ron` while the example runs (with `file_watcher`) updates the screen.
- World clicks pass through empty areas of the HUD and are blocked by visible panels.

## Pitfalls

- `Interaction` and `bevy::ui::Button` are deprecated in 0.20; use `ui_widgets`.
- Headless widgets do not update themselves; without handling `ValueChange` a slider
  never moves.
- Mouse-wheel scrolling needs the `ScrollArea` marker; `Overflow::scroll_y()` alone only
  clips.
- Text rewrite every frame is the main cost of an incremental HUD; the compare-before-
  write rule is not optional.
- Roots and empty containers must be `Pickable::IGNORE` or the world is never clickable.
- `FontSize::Px` is not affected by reference scaling unless `UiScale` is set; do not
  scale sizes by hand in addition.
