# 21 – Water

## Goal

Lakes, ponds, rivers-as-flat-strips and a sea around an island: a water surface with
moving waves, depth-based colour, soft shorelines and foam where it meets the terrain,
placed and tuned in the editor.

## Scope

- `ComponentDef::Water` (a flat rectangular or circular surface) and a map-level
  "sea level" plane.
- Runtime water material (`ExtendedMaterial` on `StandardMaterial`) with a WESL shader.
- Editor: inspector, add menu, sea level in the terrain workspace.
- Game queries: "is this point under water", water height at a point.

Not in scope: flowing rivers along splines, waterfalls, buoyancy physics, underwater
post effect, caustics, refraction with screen copy, tessellated/displaced ocean, planar
reflections. (See "Later".)

## Current state

- No water. Terrain exists with its own material (`crates/mge_runtime/src/terrain/`,
  `terrain.wesl`); a custom material path exists (`crates/mge_runtime/src/shader_material.rs`:
  `MgeShaderExt` implementing `MaterialExtension`, `template.wesl`) – this is the
  pattern to copy for registering a shader and an extended material.
- Sky provides sun direction/colour and fog (`crates/mge_runtime/src/sky/`).
- No camera in the runtime enables `DepthPrepass` today (grep finds none).
- Bevy 0.20: `ScreenSpaceReflections` is deferred-only and not on WebGL2; depth can be
  read in a forward material via `prepass_depth(..)` (`bevy_pbr-0.20.1/src/prepass/utils.wesl`)
  when the camera has `DepthPrepass` and the shader def `DEPTH_PREPASS` is set.
  Bevy's example `examples/3d/ssr.rs` contains a small water material.

## Decisions

1. **Flat mesh + shader, forward rendered, alpha blended.** Waves are normal-map
   animation plus a small vertex bob – no displacement mesh. Looks right for lakes and
   a stylised sea, cheap, works everywhere.
2. **Depth effects need `DepthPrepass` on the camera.** The runtime adds it to the
   game camera automatically when a water surface (or a decal, plan 22) exists and a
   graphics setting allows it. Without it (low preset, WebGL2 without depth read) the
   shader falls back to a constant colour and no shoreline – via a shader def.
3. **Reflections come from the environment map / sky only** (what `StandardMaterial`
   already does with low roughness). No SSR.
4. **Water is not a physics body.** Game code asks `Water` queries; the character
   controller ignores it for now.

## Data format

`entity.rs` – append `Water(WaterDef)`:

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaterDef {
    pub shape: WaterShape,          // Rect { size: Vec2 } (default 20×20) | Circle { radius }
    pub look: WaterLook,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaterLook {
    pub shallow: Rgba,              // colour at the shore, default (0.25, 0.75, 0.75, 0.55)
    pub deep: Rgba,                 // default (0.02, 0.18, 0.32, 0.95)
    /// Depth in metres at which `deep` is reached.
    pub depth_range: f32,           // 4
    pub roughness: f32,             // 0.08
    pub wave_scale: f32,            // metres per normal-map tile, 6
    pub wave_strength: f32,         // 0.35
    pub wave_speed: f32,            // m/s, 0.4
    pub wave_direction: f32,        // degrees
    pub bob_height: f32,            // vertical vertex motion, 0.03
    pub foam_width: f32,            // metres from the shore, 0.4; 0 = none
    pub foam_color: Rgba,           // white
    /// Edge fade against geometry in metres (soft intersection).
    pub edge_fade: f32,             // 0.15
    /// Custom normal map; `None` uses the built-in procedural waves.
    pub normal_map: Option<AssetRef>,
}
```

`map.rs` – `MapSettings` gains `pub sea: Option<SeaDef>` with
`SeaDef { level: f32, look: WaterLook }`: an "infinite" plane at `level` that follows
the camera in XZ (snapped to the wave tile size so the pattern does not swim).
Version bump per conventions §3.

## Runtime: `crates/mge_runtime/src/water.rs` + `water.wesl` (new, always compiled)

```rust
#[derive(Component, Debug, Clone)]
pub struct Water { pub def: WaterDef }
#[derive(Component)] pub struct Sea;

/// Water queries for game code.
#[derive(SystemParam)]
pub struct Waters<'w, 's> { .. }
impl Waters<'_, '_> {
    /// Height of the water surface above this XZ position, if any (highest wins).
    pub fn surface_at(&self, x: f32, z: f32) -> Option<f32>;
    /// Metres below the surface, 0 when dry.
    pub fn depth_at(&self, point: Vec3) -> f32;
}
```

- Mesh: `Plane3d` subdivided so vertices are ≤ 2 m apart up to 64×64 (bob needs
  vertices; beyond that keep 64); circle = `Circle` mesh rotated flat or a disc built
  by hand. One mesh asset per distinct shape (cache by size). `NotShadowCaster`.
- Material: `ExtendedMaterial<StandardMaterial, WaterExt>` with
  `base.alpha_mode = AlphaMode::Blend`, `perceptual_roughness = look.roughness`,
  `reflectance` 0.5, base colour white (the shader writes colour).
  `WaterExt` uniform: shallow, deep, foam colour, and two `Vec4`s of parameters
  (depth_range, wave_scale, wave_strength, wave_speed / direction.xy, bob_height,
  foam_width, edge_fade) + optional normal texture. Materials are cached per distinct
  `WaterLook` (hash of the bytes) so many ponds share one.
- Shader (`water.wesl`, start from `template.wesl` and the Bevy `ssr.rs` example's
  water shader; keep the same import style as `surface.wesl`):
  - vertex: `position.y += bob_height * sin(dot(world.xz, dir) * 0.8 + time * 1.3)`
    (two summed sines of different frequency); world-space UVs from `world_position.xz`
    so adjacent water entities tile seamlessly.
  - fragment normal: two samples of the normal map (or a procedural gradient-noise
    normal when none) scrolling in different directions/speeds, blended, scaled by
    `wave_strength`, applied in the surface's tangent frame (plane: T = +X, B = +Z).
  - depth: `#ifdef DEPTH_PREPASS` scene depth from `prepass_depth` → linear view
    depth; water fragment's own view depth; `thickness = scene − water` (clamp ≥ 0).
    `t = saturate(thickness / depth_range)`; colour = mix(shallow, deep, t) (rgb and
    alpha); foam = `1 − smoothstep(0, foam_width, thickness)` modulated by a scrolling
    noise so it breaks up; final alpha × `smoothstep(0, edge_fade, thickness)`.
    `#else` colour = deep with alpha 0.85, no foam.
  - feed colour as `base_color`, the perturbed normal as `N`, then run the standard
    PBR lighting functions (as `surface.wesl` does) so sun specular, environment
    reflections, fog and tonemapping match the rest of the scene.
  - Verify the reverse-Z depth conversion with a test scene (a ramp entering the
    water): the gradient must follow the ramp. Bevy uses reverse-Z infinite
    perspective: `view_z = near / depth`.
- Prepass: a system adds `DepthPrepass` to cameras marked `MgeCamera` (and the
  editor's `ViewportCamera` through a public marker/trait the editor can use –
  simplest: a public component `WantsDepthPrepass` the system looks for on any camera,
  inserted by the spawner on game cameras and by the editor on its viewport camera)
  when any `Water`/`Sea` (or decal) exists and `GraphicsSettings.water_depth` is true
  (new field; Low preset false). Removing it when none exists avoids the cost
  elsewhere. The water material itself must not write to the depth prepass
  (alpha blend materials do not) – otherwise it reads its own depth.
- MSAA: reading prepass depth with MSAA needs the multisampled path
  (`sample_index` argument); test MSAA 4× and Off in the editor settings.
- Sea: one large quad (2 km, 64×64 near the centre is unnecessary – use a single quad
  of 4 vertices without bob beyond 200 m: build the mesh as a 128 m inner grid plus an
  outer ring to 4 km), centred on the camera each frame in XZ snapped to `wave_scale`,
  Y = level. Far plane fog hides the edge.
- `Waters`: analytic (rect/circle test in the entity's local space, flat at the
  entity's Y; sea = level). No waves in the query.
- `patch_entity`: look changes update the material without respawn.

## Editor

- Add menu: "Water". Hierarchy icon `theme::icon::WAVES`. The entity gizmo
  moves/rotates(yaw)/scales it; size handles are not needed – the size fields and
  uniform scale suffice (non-uniform scale is baked into the size: when scale ≠ 1 the
  inspector offers "apply scale to size").
- Inspector `water_ui` with `theme::section`s:
  *Shape* `segmented` Rect / Circle, size `vec2` or radius;
  *Colour* shallow, deep (`color` rows with alpha), depth range;
  *Waves* scale, strength, speed, direction (`theme::Slider` 0–360°), bob height,
  roughness, normal map `pick`;
  *Shore* foam width, foam colour, edge fade.
  A row of preset `theme::button`s at the top: Lake, Tropical, Swamp, Stylised
  (fixed `WaterLook` values in `crates/mge_editor/src/water_presets.rs`).
- Sea level: in the Terraform workspace's terrain settings panel (where terrain size
  and material layers are edited) a section "Sea": switch "enabled", level `drag`
  (dragging shows the plane live), the same look controls through a shared
  `fn water_look_ui(ui, &mut WaterLook) -> bool` used by both places.
  Changes go through `Edit::Settings`.
- The terrain template `TerrainIsland` gets a sea by default.
- Viewport: nothing extra; the surface itself is visible and pickable through the
  existing mesh picking (the mesh entity is a child of the `MgeEntity` like models).
  When depth read is disabled by settings, a weak info row in the inspector says
  "shore effects are off (graphics setting)".
- Settings (`ui/settings.rs`, `Category::Graphics`): entry "water depth effects"
  bound to `GraphicsSettings.water_depth`.

## Steps

1. Spike in `crates/mge_runtime/examples/water.rs`: extended material on a plane over
   the demo terrain, scrolling normals, PBR lighting. Look at it on screen.
2. Depth read: prepass on the camera, thickness → colour/foam/edge fade; verify with
   the ramp scene, with MSAA on and off.
3. Format (`WaterDef`, `SeaDef`) + spawner + material cache + `patch_entity`.
4. Sea plane following the camera. 5. `Waters` queries + tests.
6. Editor: add menu, inspector, presets, sea section, settings entry.
7. Fallback path without depth (shader def) and Low preset.
8. Template update; game: sea around the island.

## Tests

- format: `water_round_trips`, `maps_keep_their_sea`.
- runtime: `a_point_over_a_rect_finds_the_surface`, `rotated_water_is_tested_in_local_space`,
  `outside_a_circle_is_dry`, `the_sea_is_everywhere`, `the_highest_surface_wins`,
  `equal_looks_share_a_material`, headless: `water_adds_the_depth_prepass`,
  `the_prepass_goes_away_with_the_last_water`.
- editor: id test for `water_ui`, `presets_differ_from_each_other`.
- Visual checks (manual, list in the PR): shoreline gradient on the ramp, foam band,
  no hard intersection line, waves move in the set direction, fog matches terrain at
  distance, no sorting flicker against particles (plan 13).

## Done when

- The island template shows a sea with a visible shallow band and foam at the beach,
  in the editor and in an exported build.
- A pond placed in a hollow blends softly into the terrain on all sides.
- With depth effects off the water is still acceptable (flat colour, waves, sun glint).

## Later

Rivers along paths (plan 20) with flow direction in UV; underwater fog + tint when the
camera is below the surface (`Waters::depth_at(camera)`); buoyancy for dynamic bodies;
SSR on the deferred path if the renderer ever moves there.

## Pitfalls

- A transparent mesh that reads scene depth must be excluded from the prepass and must
  render after opaque geometry: `AlphaMode::Blend` does both; never use `Mask`/`Opaque`
  for water.
- Two overlapping transparent surfaces (water + particles + glass) sort by distance of
  their centres: a huge sea quad sorts badly. Bevy sorts transparent items by view-space
  depth of the mesh origin; keep the sea mesh origin under the camera (it already
  follows it).
- World-space UVs lose precision far from the origin: wrap the scroll offset with
  `fract` and compute UVs from `world.xz / wave_scale` relative to a camera-snapped
  origin passed as a uniform.
- WebGL2 (plan 24): depth texture sampling in a forward material with MSAA is not
  available; force the fallback def on wasm.
- The import path of `prepass_depth` in WESL is not verified – open
  `bevy_pbr-0.20.1/src/prepass/utils.wesl` and an existing Bevy shader that calls it.
