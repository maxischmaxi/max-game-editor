# 20 – Paths (splines)

## Goal

Draw curves in a map – a conveyor route, a patrol loop, a camera rail, a cart track –
and let entities move along them at a constant speed, without navigation meshes.

## Scope

- `ComponentDef::Path` (control points on an entity) and `ComponentDef::PathFollower`.
- Runtime module `spline` (sampling by distance, followers, events).
- Editor: point editing in the viewport, inspector, preview of followers.

Not in scope: meshes generated along a path (roads, rails, pipes – section "Later"),
terrain deformation by paths, branching networks/junctions, per-point speed curves,
Bezier handles.

## Current state

- Nothing in format or runtime. Note: `crates/mge_runtime/src/paths.rs` already exists
  and holds **file path** constants – the new module is therefore named `spline.rs`,
  and the user-facing word stays "Path".
- `bevy::math` 0.20 has `CubicCardinalSpline::new_catmull_rom(points).to_curve()` /
  `to_curve_cyclic()` returning `CubicCurve<Vec3>` with `position(t)`, `velocity(t)`;
  `t` runs over segments (n points → n−1 segments, cyclic → n). No arc-length
  parameterisation.
- The editor's transform gizmo (`TransformGizmoPlugin`, `GizmoProxy` in
  `crates/mge_editor/src/preview.rs:57`) moves entities; there is no sub-object
  editing yet. Terrain and tile painting are examples of viewport tools with their own
  input handling (`editor.painting()`, `editor.terraforming()`).

## Decisions

1. **Catmull-Rom through the points** (plus a "straight" mode): what you click is where
   it goes; no handles to explain or edit. Corners are made with two close points or
   the straight mode.
2. **Points live in the path entity's local space**, so moving/rotating/scaling the
   entity moves the whole path, and paths work inside prefabs.
3. **Distance-based sampling** through a lookup table built once per path
   (16 samples per segment): constant speed regardless of point spacing.
4. A follower is a component on any entity; it references the path entity by
   `EntityId` (plan 02's entity references and remap rules).

## Data format (`entity.rs`, append both variants; conventions §4)

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathDef {
    /// Local-space points, at least 2 to be usable.
    pub points: Vec<Vec3>,
    pub closed: bool,
    pub curve: PathCurve,          // Smooth (Catmull-Rom) | Straight
    pub color: Rgba,               // editor and debug colour
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathFollowerDef {
    pub path: Option<EntityId>,
    pub speed: f32,                // m/s, default 2; negative runs backwards
    /// Start position as a share of the length, 0..=1.
    pub start: f32,
    pub end: PathEnd,              // Stop | Loop | PingPong | Despawn
    /// Rotate to look along the path.
    pub align: PathAlign,          // None | Yaw | Full
    pub offset: Vec3,              // in the path's frame (x = right, y = up, z = forward)
    pub autoplay: bool,            // default true
}
```

`PathDef::default()` = two points `(0,0,0)` and `(2,0,0)`.
`visit_entities` (plan 02) must visit `PathFollowerDef::path`.

## Runtime: `crates/mge_runtime/src/spline.rs` (new, always compiled)

```rust
/// A sampled path in the entity's local space.
#[derive(Component, Debug, Clone)]
pub struct Path { def: PathDef, table: Vec<Sample>, length: f32 }
struct Sample { distance: f32, position: Vec3, tangent: Vec3 }

impl Path {
    pub fn new(def: PathDef) -> Self;
    pub fn length(&self) -> f32;
    pub fn closed(&self) -> bool;
    /// Local position at a distance from the start; wraps when closed, clamps otherwise.
    pub fn position(&self, distance: f32) -> Vec3;
    pub fn tangent(&self, distance: f32) -> Vec3;      // unit length
    /// Closest distance along the path to a local point.
    pub fn nearest(&self, point: Vec3) -> f32;
    pub fn points(&self) -> &[Vec3];
}

#[derive(Component, Debug, Clone)]
pub struct PathFollower {
    pub path: Entity,
    pub speed: f32,
    pub distance: f32,
    pub end: PathEnd,
    pub align: PathAlign,
    pub offset: Vec3,
    pub playing: bool,
}

#[derive(EntityEvent, Debug, Clone, Copy)] pub struct PathEnded { pub entity: Entity }
/// Fired when a follower passes a control point (index into `points`).
#[derive(EntityEvent, Debug, Clone, Copy)] pub struct PathPointPassed { pub entity: Entity, pub point: usize }

/// World-space queries by path entity.
#[derive(SystemParam)]
pub struct Paths<'w, 's> { .. }
impl Paths<'_, '_> {
    pub fn position(&self, path: Entity, distance: f32) -> Option<Vec3>;
    pub fn length(&self, path: Entity) -> Option<f32>;
    pub fn nearest(&self, path: Entity, world_point: Vec3) -> Option<f32>;
}
```

- Table: Smooth → `CubicCardinalSpline::new_catmull_rom(points)` with
  `to_curve()`/`to_curve_cyclic()` (errors for < 2 points → empty path, length 0);
  sample 16 steps per segment, accumulate chord lengths. Straight → the points
  themselves (plus the first again when closed), tangents per segment.
  Lookup: binary search by distance, linear interpolation between samples.
  Also store the distance of every control point (for `PathPointPassed` and the
  editor).
- Spawner: `ComponentDef::Path` → `Path::new`; `ComponentDef::PathFollower` → resolved
  after all entities of the map exist (the spawner already builds an id map up front;
  use `MgeIndex` from plan 02 for the lookup); an unresolved reference logs a warning
  and inserts nothing.
- System `follow` (`Update`, before transform propagation): `distance += speed * dt`;
  at an end: `Stop` clamps, sets `playing = false`, triggers `PathEnded`;
  `Loop` wraps (on closed paths always wraps); `PingPong` reflects and flips `speed`;
  `Despawn` despawns the follower. Set the follower's **global** pose: path entity
  `GlobalTransform` × local position; write `Transform` by converting into the
  follower's parent space (`GlobalTransform::reparented_to` or manual inverse).
  Align: `Yaw` rotates around Y to the tangent's XZ direction, `Full` uses
  `Transform::looking_to(tangent, up)`; `offset` applied in the path frame.
  Scaled path entities: speed is in world metres – compute world length by scaling
  samples with the path's global scale when building world queries (non-uniform scale:
  rebuild the table in world space when the path's `GlobalTransform` scale changes;
  keep it simple: store `world_scale` and rebuild on change).
- A follower with physics: do not combine with a dynamic rigid body; kinematic bodies
  are fine (document; for a kinematic body write `Position` instead when the `avian3d`
  feature is on – follow what plan 18 does).
- `PathPointPassed`: compare previous and new distance against the control point
  distances (handle wrap).
- Debug draw: `PathDebug(bool)` resource → gizmo polyline per path.

## Editor

### Creating and showing

- Add menu: "Path". Hierarchy icon `theme::icon::PATH`. Inspector `path_ui`:
  curve `segmented` Smooth / Straight, closed switch, colour, read-only "length 12.4 m",
  a point list (index + `vec3` row + trash, plus button at the end), and the button
  `theme::primary_button` **"Edit points"** (toggle; also key **P** while a path is
  selected and the viewport has focus – check the shortcut list in conventions §7
  first; pick another free key if P is taken).
- Viewport (`draw_markers` in `preview.rs`): every path as a polyline from the runtime
  table (the runtime runs in the editor, so `Path` exists) in its colour, a small arrow
  every 2 m showing direction; selected path: thicker (draw twice with a slight
  offset, as gizmos have no width per line – or use the gizmo config group's width if
  one exists for selection) and control points as spheres (radius scaled by camera
  distance so they stay ~8 px).
- Clicking a path line in the viewport selects the entity: extend plan 03's mark
  picking with "distance from ray to polyline < 6 px" (pure function `ray_polyline` in
  `crates/mge_editor/src/hit.rs`).

### Point edit mode

A viewport tool like painting: `Editor::path_edit: Option<PathEdit { entity, selected:
Option<usize>, drag: .. }>`; while active, normal picking and the entity gizmo are off
(add `editor.editing_path()` next to `painting()`/`terraforming()` where `pick`
returns early) and a hint row is shown at the bottom of the viewport
("click point: select · drag: move · click line: insert · Ctrl+click ground: append ·
Del: remove · Esc: done").

- **Select**: click a point sphere (`ray_sphere`). The selected point gets the
  translate gizmo: reuse the transform gizmo by pointing `GizmoProxy` at a temporary
  proxy entity placed at the point (the proxy pattern exists for multi-selection – read
  how `GizmoProxy` feeds movement back and do the same for a point), translate only.
- **Move**: gizmo, or drag the sphere directly = move on the plane through the point
  facing the camera; with **Shift** held snap to the surface under the cursor (terrain
  height / mesh ray cast – the same ray cast `pick` uses) so paths can be laid on
  ground quickly. Grid snapping follows the existing snapping settings.
- **Insert**: click on the line → new point at that spot between its neighbours.
- **Append**: Ctrl+click on a surface → new point at the hit, after the selected point
  (or at the end).
- **Delete**: Delete/Backspace removes the selected point (minimum 2 remain).
- Each completed action is one `Edit::Entity { before, after }` through
  `Editor::apply`; gizmo drags coalesce like entity moves do.
- Esc or toggling the button leaves the mode; selecting another entity in the hierarchy
  leaves it too.

### Followers

Inspector `path_follower_ui`: path `entity_field` (filtered to entities with a `Path`
component), speed, start `theme::Slider` 0–1, end `choice`, align `segmented`, offset
`vec3`, autoplay. Hierarchy icon `theme::icon::ARROW_BEND_UP_RIGHT`.
Preview: followers do **not** run in the scene viewport by default (the scene must not
move while editing); the viewport toolbar gets `theme::icon_toggle` "animate paths";
when off, followers are shown at their `start` position (the runtime system is gated
by a resource `PathsRunning(bool)` that the editor sets; the game leaves it true).
When the toggle is switched off again, followers return to `start`.

## Steps

1. Format + `visit_entities` + tests. 2. `Path` table, sampling, `nearest` + tests.
3. Spawner, follower system, events, `Paths` param; example
   `crates/mge_runtime/examples/paths.rs` (cubes on a loop).
4. Editor: add menu, inspectors, drawing, line picking.
5. Point edit mode: select/move with gizmo. 6. Insert/append/delete, surface snapping.
7. "animate paths" toggle. 8. Game: a cart or drone looping between buildings.

## Tests

- format: `paths_round_trip`, `followers_remap_their_path`.
- runtime: `a_straight_path_measures_its_length`, `a_smooth_path_passes_its_points`,
  `distance_sampling_is_uniform` (equal distance steps → equal chord lengths ± 3 %),
  `a_closed_path_wraps`, `an_open_path_clamps`, `nearest_finds_the_distance`,
  `fewer_than_two_points_is_empty`; headless: `a_follower_reaches_the_end_and_reports`,
  `ping_pong_turns_around`, `looping_never_ends`, `points_are_reported_in_order`,
  `a_moved_path_moves_its_follower`.
- editor: `ray_polyline_hits_within_tolerance`, `inserting_keeps_the_order`,
  `the_last_two_points_cannot_be_removed`, id test for the inspector.

## Done when

- A path drawn over terrain with Shift-drag follows the ground; a prefab instance with
  a follower drives along it at constant speed in the game.
- Editing points is undoable step by step.

## Later

Mesh along a path (extrude a profile or repeat a model, with collider) for roads,
rails, fences and conveyor belts – a separate plan when needed; it builds on `Path`.

## Pitfalls

- Catmull-Rom overshoots when neighbouring points are very unevenly spaced; that is the
  reason for the Straight mode – do not add tension parameters.
- The curve API's `t` is per segment, not 0..1 for the whole curve.
- Followers parented under a moving entity: always convert world pose to the parent's
  space; a test covers a rotated parent.
- Gizmo spheres sized in world units vanish at distance; scale by camera distance.
- Do not rebuild the table every frame; only on `Changed<Path>` or scale change.
