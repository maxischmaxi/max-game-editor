# 19 – Navigation (navmesh and pathfinding)

## Goal

NPCs and click-to-move players find their way around obstacles: the editor bakes a
navigation mesh per map from terrain and static colliders, the runtime answers path
queries and steers agents along them.

## Scope

- Bake in the editor (job), stored as a document next to the map, visualised in the
  viewport.
- Runtime: load the mesh, path queries, a `NavAgent` component that produces a
  `MoveIntent` (plan 18).
- Markers to shape the result: nav modifier volumes (exclude / cost areas).

Not in scope: dynamic obstacles carving the mesh at run time, off-mesh links (jumps),
crowds with full local avoidance (simple separation only), 2D tilemap pathfinding
(section "Later"), multiple agent sizes (one size per map).

## Current state

Nothing. Crates supporting Bevy 0.20 / Avian 0.8 (from research, verify versions on
crates.io at implementation time):

- `rerecast` 1.0 (Rust port of Recast: voxel-based navmesh generation, engine
  independent), with `bevy_rerecast` 0.6 (asset type + editor glue) and
  `avian_rerecast` 0.7 (collects Avian colliders).
- `polyanya` 0.18 (any-angle path search on a polygon mesh, pure Rust, optional serde),
  `vleue_navigator` 0.17 (Bevy wrapper).
- `landmass` 0.9 / `bevy_landmass` 0.13 (pathfinding + steering + avoidance).

## Decisions

1. **Bake with `rerecast` (the core crate only), search with `polyanya`**, both wrapped
   in our own types. We do **not** use the Bevy wrappers: our editor already owns the
   geometry (terrain field, collider definitions) and the bake should run in a `Job`
   thread without an ECS world; the runtime only needs a mesh and a query function.
   If `polyanya` proves awkward for 3D layered meshes (it is 2.5D with layers), the
   fallback is our own A* over polygon centres + funnel smoothing (~300 lines) on the
   Recast polygon mesh – decide in the spike (step 1) and note the choice at the top of
   `nav.rs`.
2. **One navmesh per map, one agent size per map** (radius, height, max slope, step
   height in `MapSettings`). Enough for an incremental game with workers walking
   around; multiple sizes mean multiple meshes and are not planned.
3. **The mesh is a document** (`maps/<map>.nav`, binary only, postcard, written by the
   bake, never hand-edited, listed on the map), like LOD meshes are generated artefacts
   of an asset. Bake is explicit (button) plus an "out of date" indicator; no automatic
   rebake while editing.
4. **Steering is deliberately simple**: follow the corner list, slow down at the goal,
   push apart from nearby agents. Agents use the character controller (plan 18) or
   move a plain transform.

## Data format

`map.rs` – `MapSettings` gains (`#[serde(default)]`, version bump):

```rust
pub nav: NavSettingsDef,

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NavSettingsDef {
    pub enabled: bool,          // false
    pub agent_radius: f32,      // 0.4
    pub agent_height: f32,      // 1.8
    pub max_slope: f32,         // 45°
    pub step_height: f32,       // 0.3
    /// Voxel size on the ground plane; smaller = more precise and slower. 0.2
    pub cell_size: f32,
    /// Path of the baked mesh, set by the bake.
    pub mesh: Option<AssetRef>,
    /// Hash of everything the bake read; differs → out of date.
    pub baked_from: u64,
}
```

`nav.rs` (new), `DocumentKind::NavMesh = 17`:

```rust
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct NavMeshDef {
    pub vertices: Vec<Vec3>,
    /// Convex polygons as vertex indices, counter-clockwise seen from above.
    pub polygons: Vec<Vec<u32>>,
    /// Area id per polygon (0 = default).
    pub areas: Vec<u8>,
    /// Per polygon edge: neighbouring polygon or `u32::MAX`. Same nesting as `polygons`.
    pub neighbours: Vec<Vec<u32>>,
}
```

`entity.rs` – append `NavModifier(NavModifierDef)`:

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NavModifierDef {
    pub size: Vec3,                 // box, default 2×2×2, centred on the entity
    pub effect: NavEffect,          // Block | Area(u8)
}
```

Area ids 1–7 with names and cost multipliers in `NavSettingsDef.areas:
Vec<NavAreaDef { name, cost }>` (default empty; `Area(1)` e.g. "road" cost 0.5).

Which geometry counts: terrain surface; every entity whose `RigidBody` is static (or
that has colliders and no body) – its collider shapes, including collider assets
(`ColliderAssetDef` convex parts/trimeshes) and prefab instances (resolved recursively
like the spawner does). Entities tagged `no_nav` are skipped. Sensors are skipped.
Visual meshes are **not** used (colliders are the truth for where one can walk).

## Bake: `crates/mge_editor/src/nav_bake.rs` (new)

```rust
/// Triangle soup the bake reads, collected on the main thread.
pub struct NavInput { pub vertices: Vec<Vec3>, pub indices: Vec<u32>, pub blockers: Vec<(Transform, Vec3)>,
                      pub areas: Vec<(Transform, Vec3, u8)>, pub settings: NavSettingsDef }

pub fn collect(project: &Project, map: usize) -> NavInput;         // main thread, pure data
pub fn hash(input: &NavInput) -> u64;                               // FNV over the bytes
pub fn bake(input: NavInput, progress: &Progress) -> Result<NavMeshDef>;   // job thread
```

- `collect`: terrain → triangles from the height field at the collider resolution
  (reuse the function that builds the terrain collider/mesh in the runtime; expose it
  if private) ; box/sphere/capsule colliders → triangulated primitives (sphere and
  capsule as 12-segment meshes); collider assets → their triangles/hulls. All in world
  space.
- `bake` follows the Recast pipeline through `rerecast` (read its docs and the
  `bevy_rerecast` source for the call order; do not guess): heightfield from triangles
  → filter walkable by slope → mark `Block` boxes as unwalkable and `Area` boxes with
  their id → compact heightfield → erode by agent radius → regions (watershed) →
  contours → polygon mesh → convert to `NavMeshDef` (merge duplicate vertices, compute
  `neighbours` from shared edges). Large maps: Recast works on the whole map in one
  go; with `cell_size` 0.2 a 500 m map is 2500² cells – acceptable for a bake job; warn
  in the UI above 4000² and suggest a larger cell size. Tiled baking is not planned.
- Result written to `maps/<map name>.nav` through the project (atomic write helper),
  `MapSettings.nav.mesh` and `baked_from` set through `Edit::Settings` so it is
  undoable and marks the map dirty.

## Runtime: `crates/mge_runtime/src/nav.rs` (new, always compiled; agents moving
characters need `avian3d`)

```rust
/// The navmesh of a spawned map; a component on the map root.
#[derive(Component)]
pub struct NavMesh { .. }

/// Path queries.
#[derive(SystemParam)]
pub struct Nav<'w, 's> { .. }
impl Nav<'_, '_> {
    pub fn ready(&self) -> bool;
    /// Corner points from start to goal, both snapped to the mesh (within 2 m).
    pub fn path(&self, from: Vec3, to: Vec3) -> Option<NavPath>;
    /// Nearest point on the mesh.
    pub fn snap(&self, point: Vec3, max_distance: f32) -> Option<Vec3>;
    /// A random reachable point within `radius` (wandering).
    pub fn random_point(&self, around: Vec3, radius: f32, seed: &mut u32) -> Option<Vec3>;
    pub fn reachable(&self, from: Vec3, to: Vec3) -> bool;
}
pub struct NavPath { pub points: Vec<Vec3>, pub length: f32 }

/// Walks to a destination.
#[derive(Component, Debug, Clone)]
pub struct NavAgent {
    pub speed: f32,                 // used when the entity has no CharacterController
    /// Stop this far from the goal.
    pub stop_distance: f32,         // 0.2
    /// Push apart from other agents within this radius; 0 = off.
    pub separation: f32,            // 0.6
    destination: Option<Vec3>, path: Option<NavPath>, corner: usize, /* repath timer */
}
impl NavAgent {
    pub fn go_to(&mut self, destination: Vec3);
    pub fn stop(&mut self);
    pub fn destination(&self) -> Option<Vec3>;
    pub fn remaining(&self) -> f32;
    pub fn moving(&self) -> bool;
}
#[derive(EntityEvent, Debug, Clone, Copy)] pub struct Arrived { pub entity: Entity }
#[derive(EntityEvent, Debug, Clone, Copy)] pub struct PathFailed { pub entity: Entity }
```

- Loading: when a map with `nav.mesh` spawns, load the document (asset loader for
  `.nav`), build the search structure (polyanya mesh or own graph), insert `NavMesh` on
  the map root. `MapReady` is **not** delayed by it; `Nav::ready()` tells.
- Height: search works in XZ; Y of path points is interpolated from the polygon's
  vertices. Overlapping floors (bridges) need layers: Recast's polygon mesh already
  separates them by connectivity; snapping picks the polygon whose height is nearest to
  the query's Y. If the chosen search library cannot represent overlapping layers,
  use the own A* fallback (decision 1).
- Agent system (`FixedUpdate`, before the character tick): compute the path when a
  destination is set (at most 8 path searches per tick over all agents, others wait a
  tick; repath every 1 s while moving and when the mesh was reloaded); steer towards
  the current corner, advance when within 0.3 m (XZ); desired direction + separation
  (sum of pushes away from agents within `separation`, weight 0.5, found with a simple
  grid hash rebuilt per tick); slow linearly inside 1 m of the goal; write
  `MoveIntent.direction` (plan 18) or, without a controller, move `Transform` directly
  and set Y from `Nav::snap`. Reaching `stop_distance` → `Arrived`; no path →
  `PathFailed` (once per `go_to`).
- Area costs multiply edge lengths in the search.
- Debug: `NavDebug(bool)` resource draws polygon edges and agent paths with gizmos.

`ComponentDef::NavAgent(NavAgentDef { speed, stop_distance, separation })` is appended
too so agents can be configured on prefabs.

## Editor

- Map settings panel (where `MapSettings` are edited today): section "Navigation":
  switch "enabled", agent radius/height, max slope, step height, cell size, area list
  (name + cost rows), `theme::primary_button` "Bake" (also "Game > Bake Navigation",
  no shortcut), status row: "baked, up to date" (`OK` colour) / "out of date"
  (`WARN`) / "not baked" – computed by comparing `hash(collect(..))` with
  `baked_from`; hashing a big map every frame is too slow: recompute only when
  `map.revision()` changed and at most once per second, off the critical path.
- The bake is a `Job` (progress in the existing jobs UI, cancellable between pipeline
  stages). On success: status "navigation baked: 1 842 polygons".
- Viewport: `theme::icon_toggle` "navigation" (`theme::icon::POLYGON`) in the viewport
  toolbar; when on, draw the mesh from the open map's document: filled translucent
  polygons are expensive as gizmos → build one preview `Mesh` (triangulated fan,
  lifted 0.05 m, unlit material `theme::ACCENT` at 30 % alpha, area ids tinted by
  hue) plus gizmo lines for polygon edges; rebuilt only when the document changes.
- `NavModifier`: add menu "Navigation Modifier"; inspector: size `vec3`, effect
  `segmented` Block / Area + area `choice`; viewport box gizmo (red for Block, the
  area's tint otherwise), box handles as for trigger zones (plan 05); hierarchy icon
  `POLYGON`. `NavAgent` inspector: three `drag`s.
- Test tool: with the navigation overlay on, **Alt+click** two points in the viewport
  draws the path between them (start, then goal; a third click starts over). Uses the
  runtime's search on the loaded document. Shows length in the status line or
  "no path".
- Build preflight (plan 14): Warn when a map has navigation enabled and is out of date.
- Export: `.nav` documents referenced by map settings are copied (they are already
  binary); `References` for `MapDef` reports `nav.mesh`.

## Steps

1. **Spike** outside the editor (`crates/mge_editor/examples/` or a test): bake a
   hand-made triangle soup (floor + box obstacle + ramp + bridge over the floor) with
   `rerecast`, search with `polyanya`; decide on the search fallback. Record crate
   versions that work with the workspace's `glam`/`bevy_math`.
2. Format (`NavMeshDef`, settings, modifier, agent) + version bump + tests.
3. `collect` + `hash` + `bake` job. 4. Editor settings section, status, bake action.
5. Runtime loader, `Nav` queries + tests on a fixed small mesh.
6. Viewport overlay + Alt+click test tool.
7. `NavAgent` steering with plain transforms; then with the character controller.
8. Modifiers and area costs. 9. Preflight, export. 10. Game: workers walking between
   buildings (markers, plan 03) with `go_to`.

## Tests

- format: `navmeshes_round_trip`, `maps_report_their_navmesh`.
- bake (small inputs, run in CI time): `a_flat_floor_becomes_polygons`,
  `an_obstacle_leaves_a_hole`, `the_mesh_keeps_the_agent_radius_from_walls`,
  `steep_slopes_are_excluded`, `a_block_volume_removes_polygons`,
  `neighbours_are_symmetric`, `the_hash_changes_with_the_input`.
- runtime: `a_straight_path_has_two_points`, `a_path_goes_around_a_hole`,
  `points_off_the_mesh_are_snapped`, `separate_islands_are_unreachable`,
  `cheap_areas_are_preferred`, `the_upper_floor_is_chosen_by_height`,
  `an_agent_arrives` (headless, plain transform, 5 s simulated),
  `agents_do_not_stack` (two agents, same goal, distance > 0.3 at the end),
  `a_failed_path_reports_once`.

## Done when

- Baking the island template map takes seconds, the overlay shows walkable areas that
  stop at steep slopes and around placed props.
- Alt+click shows sensible paths; an NPC with `NavAgent` + `CharacterController` walks
  them in the running game.

## Later

Tiled baking + runtime obstacle carving; off-mesh links; 2D: A* on tilemap cells with a
"walkable" tile flag (belongs with plan 23).

## Pitfalls

- Recast uses a Y-up, right-handed world with its own winding expectations; one
  flipped triangle order yields an empty mesh. The spike's first assert is "polygon
  count > 0" on a single floor quad.
- Collecting geometry must apply each entity's full world transform including parents
  and prefab nesting – reuse the editor's existing world-transform helper
  (`LiveIndex`/outline code in `state.rs`), do not recompute by hand.
- Erosion by agent radius means doors narrower than 2 × radius vanish: show the agent
  radius in the bake status so the cause is obvious.
- Path points sit on the mesh, which hovers up to `cell_height` above the ground;
  agents with a controller ignore Y, plain transforms must snap to physics/terrain.
- Do not search paths in `Update` for hundreds of agents in one frame; the per-tick
  budget (8) is part of the design.
