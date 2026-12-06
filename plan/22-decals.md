# 22 – Decals

## Goal

Project images onto terrain and meshes without editing their materials: dirt, cracks,
painted markings, a selection ring under a building, a range circle, blob shadows.

## Scope

- `ComponentDef::Decal` placed in maps and prefabs.
- Runtime on Bevy's forward decals.
- Runtime-spawned decals from game code (selection rings) with a small helper.
- Editor: inspector, add menu, drag an image onto the viewport → decal.

Not in scope: clustered decals (need bindless and a non-default feature; not on web or
macOS), decals affecting normals/roughness only, mesh decals baked into geometry,
decal atlases, automatic fade-out pooling for bullet holes (a note under "Later").

## Current state

- None. Bevy 0.20 ships `ForwardDecal` (`bevy::pbr::decal`): a marker that gives the
  entity a unit quad facing +Y, rendered with
  `MeshMaterial3d<ForwardDecalMaterial<StandardMaterial>>`
  (`ForwardDecalMaterial { base, extension: ForwardDecalMaterialExt { depth_fade_factor } }`);
  the camera needs `DepthPrepass`; the plugin for `StandardMaterial` is registered by
  default with `bevy_pbr`. On wasm it needs WebGPU and MSAA off.
- Plan 21 introduced the `WantsDepthPrepass` mechanism and a graphics setting for depth
  reads.

## Decisions

1. **Forward decals only.** They work on every native target, need no new shader, and
   cover the use cases. Limitation accepted: they are quads that fade by depth
   difference, so on steep or very bumpy ground they clip or float slightly; the
   `depth_fade` and height fields exist to tune that.
2. A decal is **texture + tint + emissive**, not a full material document: fewer
   concepts, and decals rarely need more. (A `material` override can be appended
   later.)
3. Decals are entities with normal transforms: position = centre, the projection goes
   along the entity's local −Y, scale X/Z = size. The format stores `size` explicitly
   so the entity scale stays 1 by default.

## Data format (`entity.rs`, append `Decal(DecalDef)`)

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DecalDef {
    pub image: Option<AssetRef>,
    pub size: Vec2,                 // metres, default 2×2
    pub color: Rgba,                // tint and opacity, default white
    pub emissive: f32,              // 0; >0 makes the image glow (range rings)
    /// How quickly the decal fades where the surface leaves its plane. Default 8.
    pub depth_fade: f32,
    pub blend: DecalBlend,          // Alpha (default) | Multiply | Additive
    /// Draw order among overlapping decals, higher on top.
    pub order: i8,
}
```

## Runtime: `crates/mge_runtime/src/decal.rs` (new, always compiled)

```rust
#[derive(Component, Debug, Clone)]
pub struct Decal { pub def: DecalDef }

/// Spawns decals from code.
pub trait DecalCommands {
    /// A decal lying on the ground at `position` (projecting down).
    fn spawn_decal(&mut self, image: Handle<Image>, position: Vec3, size: Vec2, color: Color) -> EntityCommands<'_>;
}
```

- Spawner (`insert_component`): insert `Decal`, `ForwardDecal`, a material from a
  cache keyed by (image, colour, emissive, depth_fade, blend) – many identical decals
  share one material – `NotShadowCaster`, and scale the decal child: put the
  `ForwardDecal` on a **child** entity with `Transform::from_scale(vec3(size.x, 1, size.y))`
  so the `MgeEntity`'s own transform stays as authored (same pattern as models being
  children; check how `ComponentDef::Mesh` is spawned and follow it).
- Material: `base.base_color_texture = image`, `base_color = color`,
  `emissive = color.rgb * emissive`, `alpha_mode`: Alpha → `Blend`, Multiply →
  `Multiply`, Additive → `Add`; `unlit = false` (decals receive light like the ground;
  for rings `emissive` > 0), `perceptual_roughness = 1`, `reflectance = 0`.
  Images are loaded with sRGB on; clamp-to-edge sampling is needed or the border
  bleeds: check how `crates/mge_runtime/src/texture.rs`/the image loader settings are
  chosen for materials and request clamp for decal images
  (`ImageLoaderSettings` sampler) – if the same image is also used tiled elsewhere, a
  second handle with different settings is not possible for the same path; in that
  case document "decal images need a transparent 1 px border".
- Order: forward decals are transparent meshes sorted by depth; overlapping decals on
  the same plane flicker. Apply `order` as a tiny lift along the decal's +Y
  (`order as f32 * 0.002` m) **and** as `depth_bias` on the material (part of the cache
  key).
- Prepass: decals insert the need for `DepthPrepass` through plan 21's mechanism
  (`WantsDepthPrepass` cameras get it while any `Decal` or `Water` exists and the
  graphics setting allows). If plan 21 is not done yet, this plan creates that
  mechanism exactly as described there (`crates/mge_runtime/src/render.rs` is the
  place for camera render setup).
  Without the prepass forward decals do not render correctly: when depth reads are
  disabled, hide decal children (`Visibility::Hidden`) rather than showing broken
  quads.
- `patch_entity`: field changes swap the material/scale without respawn.
- `spawn_decal`: spawns `Transform::from_translation(position)`, the child quad, no
  `MgeEntity`. Game code moves/despawns it (selection ring follows a unit). Document a
  blob-shadow recipe (soft dark circle image, Multiply, size from the unit's radius).

2D maps: not supported (sprites with z-order do the job); the add menu hides "Decal"
when the map kind is 2D (`Editor::view_kind()`).

## Editor

- Add menu: "Decal" (placed at the focus point on the ground like other spawns).
- **Drag and drop**: dragging an image from the asset browser onto the 3D viewport
  currently … check what `ui/assets.rs` does for image drops (models spawn entities;
  images may be ignored or create sprites in 2D). In 3D maps make an image drop create
  a decal at the surface hit point, oriented to the surface normal (decal +Y = hit
  normal), size from the image aspect (2 m on the long side). Reuse the model drop's
  ray cast and placement code.
- Inspector `decal_ui`: image `pick` with a 48 px preview, size `vec2` with an aspect
  lock toggle (`theme::icon_toggle` with `LINK`), colour (with alpha), emissive
  `theme::Slider` 0–10, blend `segmented`, depth fade `theme::Slider` 0.5–32
  (tooltip: "higher = thinner projection, less bleed onto walls"), order `drag`.
  `component_name`: "decal"; hierarchy icon `theme::icon::STAMP`.
- Viewport: when selected, draw the footprint rectangle and a short arrow along the
  projection direction with gizmos (`theme::ACCENT`). Picking: the decal quad is a mesh
  and is hit by the existing `MeshRayCast` picking; because large transparent quads
  would steal clicks from what is under them, only count a hit when the click is
  inside the quad **and** the entity is already selected or nothing else is hit closer
  than 0.05 m behind it – simplest robust rule: decals are picked only through their
  marker sphere at the centre (plan 03's mark picking) and the hierarchy; exclude
  decal meshes from mesh picking (`Pickable::IGNORE` / skip in `pick` by component).
- Snap helper: button "Drop to surface" in the inspector: ray cast down (and along
  −normal) from the decal, move it onto the hit and align to the normal. The same
  action is useful for any entity; if a generic "drop to ground" already exists in the
  editor (search `state.rs`), reuse it.

## Steps

1. Spike: one `ForwardDecal` on the demo terrain in an example with `DepthPrepass` on
   the camera; check MSAA settings used by `GraphicsSettings` (if forward decals need
   MSAA off on native too, record it here and gate accordingly).
2. Format + spawner + material cache + child quad + `patch_entity`.
3. Prepass mechanism shared with water. 4. `spawn_decal` helper + example.
5. Editor: add menu, inspector, gizmo, picking rule. 6. Image drop → decal,
   "drop to surface". 7. Game: selection ring / range ring.

## Tests

- format: `decals_round_trip`, `decals_report_their_image`.
- runtime (headless): `a_decal_spawns_a_forward_decal_child`,
  `equal_decals_share_a_material`, `order_lifts_the_decal`,
  `decals_ask_for_the_depth_prepass`, `changing_the_size_does_not_respawn`.
- editor: id test for `decal_ui`, `an_image_drop_makes_a_decal_facing_the_normal`
  (pure placement function: hit point + normal → transform).
- Visual checks (manual): decal on terrain slope, across a prop edge (fades instead of
  wrapping onto the wall with high `depth_fade`), two overlapping decals with different
  `order` do not flicker, Multiply darkens only.

## Done when

- An image dragged onto terrain becomes a decal hugging the ground; tint, size and
  blend update live.
- The game shows a ring under the selected building with three lines of code.

## Later

Fading pool for many short-lived decals (`DecalPool { max }` recycling the oldest);
normal-only decals; material override.

## Pitfalls

- Forward decals read the depth buffer: anything transparent (water, particles) is
  invisible to them – a decal over water projects onto the lake floor. Expected; say so
  in the inspector tooltip of `depth_fade`.
- Skinned or moving meshes under a static decal: the decal stays in world space.
  Parent the decal entity to the moving object if it should stick (then it is a flat
  quad near the surface, which is usually fine).
- The decal quad's bounds are a thin slab; a camera inside the slab clips it. Keep the
  quad slightly above the surface (the `order` lift helps) and do not scale Y.
- `ForwardDecalMaterial` plugin registration: it exists for `StandardMaterial` by
  default; do not register it twice.
