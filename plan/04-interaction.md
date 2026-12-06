# 04 – Clickable and hoverable world objects

## Goal

The player can click, hover and hold objects in the world (the core input of an
incremental game). The level designer marks objects as interactable in the editor; game
code reacts with observers. UI in front of the world blocks the click.

## Scope

- An `Interactable` component in the format, editable in the inspector.
- Runtime feature `picking`: sets up Bevy picking, emits simple events, hover state,
  optional highlight and cursor change, hold-to-repeat.
- Works for models, primitive meshes and sprites.

Not in scope: drag and drop of world objects, selection boxes, gamepad cursor, touch
gestures beyond what Bevy's pointer abstraction gives for free.

## Current state

- `mge_runtime` enables neither `bevy_picking` nor `mesh_picking`
  (`crates/mge_runtime/Cargo.toml`). Picking exists only in the editor.
- Colliders exist per entity (`MgeColliders`), models are glTF scenes whose meshes are
  **children** of the map entity.

## Decisions

1. **Bevy's picking with the mesh backend**, opt-in per entity
   (`MeshPickingSettings { require_markers: true, .. }`). The mesh backend tests rays
   against all candidate meshes without a BVH; `require_markers` keeps the candidate set
   to the few interactable objects. Rejected: avian's `PhysicsPickingPlugin` as default
   (needs colliders on everything clickable and the `avian3d` feature) – offered as an
   option per entity instead, see `InteractShape`.
2. **Own events on the map entity** instead of exposing raw `PointerClick`. Pointer events
   target the mesh child; they bubble up `ChildOf`, we catch them at the entity that owns
   `Interactable` and re-trigger a clean event there. Game code never deals with children.
3. **Highlighting is optional and simple**: an emissive tint on hover, done by the
   runtime, so every game has feedback immediately. Games that want their own turn it off.

## Data format (`entity.rs`)

Append `Interactable(InteractableDef)` to `ComponentDef`.

```rust
/// Lets the player point at and click the entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InteractableDef {
    pub enabled: bool,              // default true
    /// Farthest distance from the camera, 0 = unlimited.
    pub max_distance: f32,          // default 0.0
    /// What is tested against the pointer.
    pub shape: InteractShape,       // default Visual
    /// Tint added while the pointer is over it.
    pub highlight: Option<Rgba>,    // default Some(Rgba::rgb(0.25, 0.25, 0.25))
    pub cursor: InteractCursor,     // default Pointer
    /// Clicks per second while the button is held, 0 = only one click.
    pub repeat: f32,                // default 0.0
    /// Text for a tooltip the game may show (plan 08 uses it).
    pub hint: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InteractShape {
    /// The visible meshes or the sprite.
    #[default] Visual,
    /// The colliders of the entity. Needs the physics feature.
    Collider,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InteractCursor { Default, #[default] Pointer, Grab }
```

## Runtime: `crates/mge_runtime/src/interact.rs` (new), feature `picking`

`Cargo.toml`: `picking = ["bevy/bevy_picking", "bevy/mesh_picking", "bevy/sprite_picking"]`.
Without the feature the component `Interactable` is still inserted (data only) and a
one-time warning says the feature is off.

### Components and events

```rust
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Interactable {
    pub enabled: bool, pub max_distance: f32, pub shape: InteractShape,
    pub highlight: Option<Color>, pub cursor: InteractCursor, pub repeat: f32, pub hint: String,
}

/// Present while the pointer is over the entity.
#[derive(Component, Debug, Clone, Copy)]
pub struct Hovered3d;          // not Bevy's `Hovered` (that one is for UI widgets)

#[derive(EntityEvent, Debug, Clone)]
pub struct Clicked { pub entity: Entity, pub button: PointerButton, pub position: Option<Vec3>, pub repeated: bool }
#[derive(EntityEvent, Debug, Clone)] pub struct HoverStarted { pub entity: Entity }
#[derive(EntityEvent, Debug, Clone)] pub struct HoverEnded   { pub entity: Entity }

/// The entity under the pointer, if any.
#[derive(Resource, Default, Debug)] pub struct Hover(pub Option<Entity>);

/// Turns all interaction off, e.g. while a menu is open.
#[derive(Resource, Debug)] pub struct InteractionEnabled(pub bool);   // default true
```

Game code:

```rust
commands.entity(map_root).observe(|click: On<Clicked>, generators: Query<&Generator>| { .. });
// or globally: app.add_observer(on_click)
```

### Systems

- Plugin setup: add `MeshPickingPlugin` if not present
  (`app.is_plugin_added::<MeshPickingPlugin>()`), insert
  `MeshPickingSettings { require_markers: true, ray_cast_visibility: RayCastVisibility::VisibleInView }`.
  Document in the module docs: **the game's camera needs the `MeshPickingCamera`
  component**, otherwise nothing is clickable (because of `require_markers`).
- `mark_pickable`: for every entity with `Interactable` whose mesh descendants changed
  (`On<Add<Mesh3d>>` alone is not enough, glTF scenes spawn later): a system in `Update` that,
  for entities with `Interactable` and a `Children` change, walks descendants and inserts
  `Pickable::default()` on every entity with `Mesh3d`, `Mesh2d` or `Sprite`. Also run it
  on `WorldInstanceReady`. Remove `Pickable` when `enabled` is false.
- Global observers `On<PointerOver>`, `On<PointerOut>`, `On<PointerClick>`,
  `On<PointerPress>`, `On<PointerRelease>`: find the nearest ancestor (self included)
  with `Interactable` via `ChildOf` walk from `original_event_target()`; ignore when
  `!InteractionEnabled.0`, `!enabled`, or the hit is farther than `max_distance`
  (`hit.depth`). Then:
  - Over → insert `Hovered3d`, set `Hover`, trigger `HoverStarted` (only if it was not
    hovered already; moving between two child meshes of one model must not flicker –
    count hovered children in a `HoverCount(u32)` component).
  - Out → decrement, at zero remove `Hovered3d`, trigger `HoverEnded`.
  - Click → trigger `Clicked { repeated: false }` with `hit.position`.
  - Press/Release → maintain `Held { since, next }` for `repeat > 0`; a system triggers
    `Clicked { repeated: true }` at the configured rate while held and still hovered.
- Highlight: on `HoverStarted`/`HoverEnded`, for entities with `highlight: Some(color)`:
  for each mesh descendant with `MeshMaterial3d<StandardMaterial>`, clone the material
  once into a per-entity override (`Highlighted { original: Handle<StandardMaterial> }`),
  add the tint to `emissive`, restore the original handle on hover end. Sprites: multiply
  `Sprite::color` and restore. Skip meshes with other material types.
- Cursor: on hover start set the window's `CursorIcon`
  (`bevy::window::SystemCursorIcon::{Pointer, Grab}`), on end restore `Default`.
- `InteractShape::Collider`: only with feature `avian3d`; add `PhysicsPickingPlugin` with
  `PhysicsPickingSettings { require_markers: true }` and put `PhysicsPickable` on the
  entity instead of `Pickable` on meshes. **UNVERIFIED** details – read
  `avian3d-0.8.0/src/picking/mod.rs` first. If it does not fit, log a warning and fall
  back to `Visual`. This step is optional (last).

### UI blocking

Bevy UI nodes are pickable and sit in front of the world, so a click on a HUD button
never reaches the world. Full-screen layout containers must carry `Pickable::IGNORE`,
otherwise they swallow every click. Plan 08 does this for its root nodes; write this
rule into the module docs here as well.

## Editor

- Inspector `interactable_ui`: `grid` rows: "enabled" switch; "shape" segmented
  Visual / Collider (Collider disabled with hover text "add a collider first" when the
  entity has none); "max distance" drag (0 shows "unlimited"); "highlight" switch + color;
  "cursor" choice; "repeat" drag with suffix "/s"; "hint" text field.
- `component_name`: "interactable"; add menu options array; icon
  `theme::icon::CURSOR_CLICK` (also shown as a small badge at the end of the hierarchy
  row, not as the main entity icon).
- Warning line (`theme::WARN`) under the section when the entity has no model, mesh,
  sprite or collider: "nothing to click, add a model, mesh or sprite".
- `Edit::patchable`: yes; `patch_entity` replaces the `Interactable` component.
- The editor itself must not react to these components: the editor does not enable the
  runtime's `picking` feature systems. Because `mge_editor` depends on `mge_runtime` with
  shared features, guard the interaction plugin with a resource check:
  `MgePlugin` gets a field `pub interaction: bool` (default true) and the editor sets
  it to false. (Check how `MgePlugin` is constructed in `main.rs` and keep `Default`.)

## Steps

1. Format + data-only runtime component + inspector (conventions §4).
2. Feature `picking`, plugin setup, `mark_pickable`, click event; example
   `crates/mge_runtime/examples/interact.rs`: three cubes, click prints the name.
3. Hover events, `Hover` resource, hover counting.
4. Highlight and cursor.
5. Repeat while held.
6. `max_distance`, `InteractionEnabled`.
7. Game: click the first generator to earn currency.
8. Optional: collider shape.

## Tests (`crates/mge_runtime/tests/interact.rs`, headless `App` with `MinimalPlugins`)

Trigger pointer events by hand (`world.trigger(PointerClick { .. })` on a child entity;
build the event with the constructors in `bevy_picking-0.20.1/src/events.rs`):

- `a_click_on_a_child_mesh_reaches_the_interactable`
- `a_disabled_interactable_ignores_clicks`
- `moving_between_children_keeps_the_hover`
- `hover_ends_when_the_last_child_is_left`
- `a_click_beyond_the_distance_is_ignored`
- `held_clicks_repeat_at_the_rate` (advance `Time` manually)
- format: `interactables_round_trip`

## Done when

- The example reacts to clicks and hover with highlight and pointer cursor.
- In the game a HUD button in front of an object receives the click, the object does not.
- Frame time does not change measurably with 2 000 non-interactable models in the map
  (run `examples/bench` before/after).

## Pitfalls

- Without `MeshPickingCamera` on the camera nothing works; this is the first thing to
  check when "clicks do nothing".
- glTF children arrive frames after the spawn; marking only at spawn time misses them.
- Do not mutate shared material assets for the highlight – clone per entity, and restore
  on despawn of the hover (entity despawned while hovered → `On<Remove<Hovered3d>>`).
- `PointerClick` fires on release over the same entity as the press; do not also trigger
  on `PointerPress`.
