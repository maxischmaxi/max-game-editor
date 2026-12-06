# 03 – Markers

## Goal

Logic entities without a mesh (spawn points, camera spots, the place where a generator
appears, areas) are visible, labelled and clickable in the editor viewport, and easy to
find from game code.

## Scope

- A `Marker` component with a kind name, a shape and a colour.
- Editor: drawing, viewport picking for markers **and** for lights and cameras (which are
  not clickable in the viewport today), a quick "Add > Marker" entry.
- Runtime: a component and a query helper.

Not in scope: spline paths (plan 20), trigger behaviour (plan 05), custom marker icons.

## Current state

- Entities without visuals show nothing. Lights and cameras get a small sphere and arrow
  in `draw_markers` (`crates/mge_editor/src/preview.rs`).
- `pick` in `preview.rs` selects through `MeshRayCast` and a manual sprite test, so
  anything without a mesh can only be selected in the hierarchy.
- Games find things through `Tags` today (`crates/mge_runtime/src/components.rs`).

## Decisions

- A dedicated component instead of tags: it carries a shape for the viewport and gives
  the game a typed query. Tags stay for free-form grouping.
- Marker shapes are editor-only visuals. The runtime spawns no mesh for them.
- Picking of markers is a manual ray test in `pick`, not pick meshes: no extra entities
  in the preview and no risk of exporting them.

## Data format (`crates/mge_format/src/entity.rs`)

Append `Marker(MarkerDef)` to `ComponentDef` (conventions §4).

```rust
/// A named spot or area for game logic. Not visible in the game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarkerDef {
    /// What the spot is for, e.g. "player_start". Free text, the game looks it up.
    pub kind: String,
    pub shape: MarkerShape,
    pub color: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum MarkerShape {
    /// A spot with a facing direction.
    Point,
    /// An area, full size in local space.
    Box { size: Vec3 },
    Sphere { radius: f32 },
}
```

Default: `kind: ""`, `shape: Point`, `color: Rgba::rgb(0.3, 0.9, 0.5)`.

## Runtime (`components.rs`, `spawn.rs`)

```rust
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Marker { pub kind: String, pub shape: MarkerShape }

/// Finds markers by kind.
#[derive(SystemParam)]
pub struct Markers<'w, 's> {
    markers: Query<'w, 's, (Entity, &'static Marker, &'static GlobalTransform)>,
}
impl Markers<'_, '_> {
    pub fn all(&self, kind: &str) -> impl Iterator<Item = (Entity, &GlobalTransform)>;
    pub fn first(&self, kind: &str) -> Option<(Entity, &GlobalTransform)>;
    /// True when the point lies inside a box or sphere marker (always false for points).
    pub fn contains(&self, entity: Entity, point: Vec3) -> bool;
}
```

`insert_component`: insert `Marker`. Export both from the prelude. `patchable` in
`history.rs`: yes (only the component value changes; add it to `spawn::patch_entity`).

Note for game code: `GlobalTransform` is only correct one frame after the spawn. In a
`MapReady` observer compute the position from `Transform` and parents, or wait a frame.

## Editor

### Inspector (`marker_ui`)

`grid` with rows: "kind" – `theme::text_field` with a dropdown of all kinds already used
in the project's open map (collect from `editor.map().def.entities`, pass through
`Catalog`); "shape" – `theme::segmented` Point / Box / Sphere; "size" (`vec3`) or
"radius" (`drag`) depending on the shape; "color" – `color`.
`component_name`: "marker". Hierarchy icon: `theme::icon::MAP_PIN`.

### Viewport drawing (`draw_markers`)

Extend the cached list to hold a small enum instead of only a colour:
`enum Mark { Light, Camera, Marker(MarkerShape) }` + colour.

- Point: `gizmos.sphere(.., 0.15, color)` + `gizmos.arrow(position, position + forward * 0.6, color)`
  + a vertical line down to `y - 0.0` is **not** drawn (keeps the view calm).
- Box: `gizmos.cube(transform.compute_transform().with_scale(size * scale), color)`
  (check the exact Bevy 0.20 gizmo name in `bevy_gizmos-0.20.1/src/primitives/`).
- Sphere: `gizmos.sphere(isometry, radius * max_scale, color)`.
- Selected markers are drawn in `theme::ACCENT` (convert with the helper the collider
  drawing uses).
- Labels: the kind text next to the marker. Draw with egui on the viewport panel
  (`ui/mod.rs::viewport`), using `camera.world_to_viewport` and the viewport rect; text
  size 11, `theme::TEXT_WEAK`, only for markers closer than 40 m and at most 64 labels.
  Add the setting "marker labels" (`Category::Viewport`, default on) in
  `ui/settings.rs` following the `Entry` table.

### Viewport picking (`pick`)

After the mesh and sprite hit tests, test the ray against every mark and take the nearest
hit overall (compare distances with the mesh hit):

- Light, Camera, Point marker: sphere of radius 0.25 at the entity position.
- Sphere marker: its sphere. Box marker: its oriented box (transform the ray into local
  space, slab test). Only the **surface** counts, but clicking inside a volume while the
  camera is inside it must not select it (ignore hits where the ray origin is inside).
- A mesh hit that is nearer than the mark wins.

Put the math in pure functions `ray_sphere(ray, centre, radius) -> Option<f32>` and
`ray_box(ray, transform: &GlobalTransform, half: Vec3) -> Option<f32>` in a new small
module `crates/mge_editor/src/hit.rs` with unit tests.

### Add menu (`add_menu` in `ui/mod.rs`)

New entry "Marker" (`theme::icon::MAP_PIN`) → `editor.add_entity("marker", None,
vec![ComponentDef::Marker(MarkerDef::default())])`, placed like other new entities.

## Steps

1. Format + runtime component + patching + tests.
2. Inspector, add menu, hierarchy icon.
3. `hit.rs`, picking for marks (lights and cameras included).
4. Drawing of shapes, selection colour.
5. Labels + setting.
6. Game: replace `terrain.height_at(0.0, 0.0)` start position with the marker
   "player_start" when present.

## Tests

- format round trip `markers_round_trip`.
- runtime `tests/spawn.rs`: `a_marker_is_spawned_without_a_mesh`.
- `hit.rs`: `a_ray_hits_a_sphere_in_front`, `a_ray_misses_a_sphere_behind`,
  `a_ray_from_inside_a_box_is_ignored`, `a_rotated_box_is_hit`.
- editor: `changing_a_marker_patches_instead_of_rebuilding` (follow the existing
  patch tests in `history.rs`).

## Done when

- Add > Marker creates a visible, clickable marker; lights and cameras are clickable too.
- Box and sphere markers scale with the transform gizmo.
- `Markers::first("player_start")` works in the game.

## Pitfalls

- `draw_markers` caches by `map.revision()`; a patched edit also bumps the revision –
  verify, otherwise shape edits do not show.
- Do not spawn helper entities for markers under the map root; the export and the
  runtime must stay identical to the editor preview.
- Label drawing must skip marks behind the camera (`world_to_viewport` returns `Err`).
