# 13 – Particles and effects

## Goal

Visual feedback: bursts when clicking or buying, coins flying up, smoke and sparks on
machines, ambient dust. Effects are documents edited with live preview, placed in maps
or spawned from game code by name.

## Scope

- Document kind `Effect` (`vfx/<name>.vfx.ron`).
- A CPU particle system in the runtime (3D billboards and 2D), one mesh per emitter.
- `ParticleEmitter` component in the format.
- Editor workspace "VFX" (stage preview + property panel with curve and gradient
  widgets).

Not in scope: GPU simulation, collisions, mesh particles, trails/ribbons, lit particles,
soft particles, sub-emitters, vector fields, a node graph. (Listed under "Later".)

## Current state

Nothing exists. Bevy 0.20 has no particle system. `bevy_hanabi` 0.20.0 supports Bevy
0.20 but simulates in compute shaders (no WebGL2, plan 24) and its effect files are
reflection dumps that are not practical to edit from our editor. An incremental game
needs hundreds to a few thousand cheap particles, which a CPU system handles easily.

## Decisions

1. **Own CPU system**, one dynamic mesh per emitter (4 vertices per particle, rebuilt
   each frame), unlit material with a texture, alpha or additive blending. Budget:
   10 000 live particles total on a mid-range machine at 60 fps.
2. **Data over nodes**: an effect is a flat struct with value ranges and curves over
   particle lifetime. This covers the listed use cases and maps 1:1 to an inspector.
3. **Billboarding in the vertex shader** (a small WESL material), not on the CPU:
   the mesh stores centre, corner offset, size and rotation per vertex.
4. Effects spawned by code are **pooled**: `Effects::spawn` reuses finished emitters.

## Data format: `crates/mge_format/src/effect.rs` (new), `DocumentKind::Effect = 15`

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EffectDef {
    pub emitters: Vec<EmitterDef>,      // an effect layers several emitters (sparks + smoke)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmitterDef {
    pub name: String,
    pub texture: Option<AssetRef>,      // None = soft round dot generated at startup
    /// Columns and rows of a flipbook in the texture, (1, 1) = single image.
    pub frames: UVec2,
    pub frame_mode: FrameMode,          // OverLife | Random | Fixed(u32)
    pub blend: EffectBlend,             // Alpha | Additive
    pub space: EffectSpace,             // World (particles stay behind) | Local (follow the emitter)
    pub max_particles: u32,             // default 256, hard cap 4096

    // emission
    /// Particles per second while active.
    pub rate: f32,
    /// Particles emitted at once at given times (seconds since start).
    pub bursts: Vec<BurstDef>,          // { time: f32, count: Range }
    /// How long the emitter emits, seconds; 0 = one frame (bursts only).
    pub duration: f32,
    pub looping: bool,
    pub delay: f32,

    // start values, each a range picked per particle
    pub shape: EmitShape,
    pub lifetime: Range,                // seconds, default 0.8..1.2
    pub speed: Range,                   // m/s along the shape's direction
    pub size: Range,                    // metres (2D: pixels)
    pub rotation: Range,                // degrees
    pub spin: Range,                    // degrees per second
    pub color: Rgba,                    // multiplied with the gradient

    // over lifetime
    pub gravity: Vec3,                  // default (0, -9.8, 0) * 0; default ZERO
    pub drag: f32,                      // velocity loss per second, 0..10
    pub size_over_life: Curve,          // factor, default constant 1
    pub alpha_over_life: Curve,         // factor, default 1 → 0
    pub color_over_life: Gradient,      // default white
    pub speed_over_life: Curve,         // factor
    /// Stretches the quad along its velocity, 0 = off.
    pub stretch: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Range { pub min: f32, pub max: f32 }

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum EmitShape {
    Point,
    /// Directions inside a cone around +Y, angle in degrees (180 = sphere).
    Cone { angle: f32, radius: f32 },
    Sphere { radius: f32, surface: bool },
    Box { size: Vec3 },
    /// Ring in the XZ plane, particles move outwards.
    Circle { radius: f32 },
}

/// Piecewise linear, keys sorted by `t` in 0..=1. At most 8 keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Curve { pub keys: Vec<(f32, f32)> }
impl Curve { pub fn constant(v: f32) -> Self; pub fn sample(&self, t: f32) -> f32; }

/// At most 8 stops.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gradient { pub stops: Vec<(f32, Rgba)> }
impl Gradient { pub fn sample(&self, t: f32) -> Rgba; }
```

`entity.rs` – append `ParticleEmitter(ParticleEmitterDef)`:

```rust
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ParticleEmitterDef { pub effect: Option<AssetRef>, pub autoplay: bool /* default true */, pub scale: f32 /* default 1 */ }
```

`EffectDef::default()` = one emitter that looks reasonable (cone 25°, rate 30, lifetime
1 s, speed 2, size 0.15, alpha fade).

## Runtime: `crates/mge_runtime/src/particles/` (new; always compiled, it only needs
`bevy_pbr`/`bevy_sprite_render` which the runtime already has)

Files: `mod.rs` (plugin, API), `sim.rs` (pure simulation), `mesh.rs` (vertex building),
`material.rs` + `particles.wesl`.

### API

```rust
/// Plays the effect document on this entity.
#[derive(Component, Debug, Clone)]
pub struct ParticleEffect { pub handle: Handle<MgeEffect>, pub scale: f32, pub playing: bool }
impl ParticleEffect { pub fn restart(&mut self); pub fn stop(&mut self); /* stops emitting, particles finish */ }

/// Present while particles are alive or being emitted.
#[derive(Component)] pub struct EffectAlive;
#[derive(EntityEvent, Debug, Clone, Copy)] pub struct EffectFinished { pub entity: Entity }

/// Spawns one-shot effects by name, pooled.
#[derive(SystemParam)]
pub struct Effects<'w, 's> { .. }
impl Effects<'_, '_> {
    pub fn spawn(&mut self, effect: &str, at: Vec3) -> Entity;
    pub fn spawn_with(&mut self, effect: &str, transform: Transform, scale: f32, tint: Color) -> Entity;
}

/// Global limits.
#[derive(Resource)] pub struct ParticleBudget { pub max_particles: u32 /* 10_000 */, pub quality: f32 /* rate multiplier 0..=1 */ }
```

Effects are named through `world.documents` (plan 07) like tables and interfaces.
`GraphicsSettings` (`crates/mge_runtime/src/graphics.rs`) presets set `quality`
(Low 0.5, Medium 0.75, High/Ultra 1.0) – add a field following the existing ones.

### Simulation (`sim.rs`, no Bevy types except math – unit testable)

```rust
pub struct Particle { pub position: Vec3, pub velocity: Vec3, pub age: f32, pub life: f32,
                      pub size: f32, pub rotation: f32, pub spin: f32, pub frame: u32, pub seed: u32 }

pub struct EmitterState { pub particles: Vec<Particle>, pub time: f32, pub carry: f32 /* fractional emission */,
                          pub burst_at: usize, pub rng: u32, pub done: bool }

impl EmitterState {
    /// Advances by `dt`. `origin` is the emitter transform (for world space spawning).
    pub fn step(&mut self, def: &EmitterDef, origin: &Transform3 /* own small struct */, dt: f32, rate_scale: f32);
}
```

- Emit: `carry += rate * rate_scale * dt`; spawn `floor(carry)`; bursts whose time was
  crossed; respect `max_particles` (drop new ones). Spread spawn positions along the
  emitter's movement since last frame when in world space (no clumps on fast emitters).
- Update: `velocity += gravity * dt; velocity *= (1 - drag * dt).max(0)`;
  `position += velocity * speed_over_life(t) * dt`; `age += dt`; remove with
  `swap_remove` when `age >= life`.
- Random: xorshift32 in `rng`; helper `range(&mut rng, Range) -> f32`.
- `dt` is clamped to 0.1 s; a long frame does not explode the effect.
- `done` = not looping, `time > delay + duration`, no particles left.

### Rendering

- Each emitter is a child entity with `Mesh3d` (or `Mesh2d` in 2D maps) and
  `MeshMaterial3d<ParticleMaterial>`; the mesh asset is rewritten in place every frame
  (`Assets<Mesh>::get_mut`, reuse the attribute `Vec`s; keep capacity).
  Attributes: `POSITION` = particle centre (all 4 vertices), `UV_0` = corner uv within
  the flipbook frame, `COLOR` = colour × gradient × alpha, custom
  `ATTRIBUTE_PARTICLE: Vec4 = (corner.x, corner.y, size, rotation)` and
  `ATTRIBUTE_STRETCH: Vec3 = velocity * stretch`.
- `ParticleMaterial` implements `Material` (and a `Material2d` twin): uniform-free except
  the texture; `alpha_mode()` = `Blend` or `Add`; vertex shader offsets the corner in
  view space (camera right/up from the view matrix), applies rotation and stretch;
  fragment = texture × vertex colour, unlit, no fog, no shadows
  (`NotShadowCaster`, `NotShadowReceiver`). Follow the existing custom material in
  `crates/mge_runtime/src/shader_material.rs` and `template.wesl` for how this workspace
  registers WESL shaders and material plugins.
- Culling: set the mesh entity's `Aabb` each frame from the particle bounds (min/max of
  centres ± max size). Do not use `NoFrustumCulling`.
- Sorting: per emitter no sort for additive; for alpha blend sort particles back to
  front by view depth when the count ≤ 512, else unsorted. Between emitters Bevy sorts
  by mesh centre.
- Local space: vertices in emitter space, child follows the parent. World space: the
  mesh child has `GlobalTransform` identity – achieve this by spawning the mesh entity
  **without** a parent and despawning it together with the emitter
  (`On<Remove<ParticleEffect>>`), not by fighting transform propagation.
- Schedule: `PostUpdate`, after `TransformSystems::Propagate`, before visibility
  calculation. Pause with `Time<Virtual>` (use `Res<Time>`).
- Emitters whose `Aabb` was not visible last frame (`ViewVisibility`) and that are
  looping skip simulation except advancing `time` (cheap off-screen effects).

### Pool

`Effects::spawn` keeps finished one-shot effect entities per effect name in a resource
(`Visibility::Hidden`, state reset on reuse); at most 32 idle per effect, extras are
despawned. If `ParticleBudget.max_particles` is exceeded, new one-shots are dropped
(not looping placed emitters).

## Editor

### Plumbing (conventions §5)

`EFFECT_EXTENSION = ".vfx.ron"`, `EffectDoc` (undo like `ClipDoc`), browser kind
`Effect` (icon `theme::icon::SPARKLE`), "New Effect", export of all effects in
`world.documents`, save unit.

### Component

Inspector `particle_emitter_ui`: effect `pick`, autoplay switch, scale `drag`, button
"Edit effect" (`Wish::OpenEffect(path)` → switches workspace). Hierarchy icon `SPARKLE`.
Add menu "Particle Effect". Placed emitters play in the scene viewport (the runtime
runs); add `theme::icon_toggle` "effects" to the viewport toolbar next to the existing
show toggles (`show_colliders` etc. in `state.rs`) to pause them.

### Workspace "VFX" (conventions §7)

`Workspace::Vfx`, label "VFX"; `staging()` true: the stage shows only the effect (the
stage handling of the Animation workspace in `preview.rs` is the template: empty scene,
grid, orbit camera, preview light is not needed for unlit particles).

```
+-------------+-------------------------------+----------------+
| Emitters    | Viewport (stage)              | Properties     |
| (list)      |                               |                |
+-------------+-------------------------------+----------------+
     16 %                  54 %                      30 %
```

Tabs `VfxEmitters`, `Viewport` (reused), `VfxProperties`.
Toolbar: effect name, `icon_button` restart (R), `icon_toggle` loop preview,
playback speed `segmented` 0.25× / 1× , weak readout "n particles", `icon_toggle`
"move emitter" (the stage emitter circles with radius 2 m to judge world-space trails),
background `segmented` dark / light / map sky.

**Emitters panel**: `theme::list_row` per emitter with an eye toggle (solo/mute for
preview only, not stored), name, drag to reorder; plus button (adds
`EmitterDef::default()`), context menu Rename / Duplicate / Delete.

**Properties panel** (selected emitter; clone–edit–compare with the doc's undo):
sections with `theme::section`:

1. *Render*: texture `pick` (images) with a 48 px preview, frames `vec2`-style two int
   drags, frame mode `choice`, blend `segmented`, space `segmented`, max particles.
2. *Emission*: rate, duration, looping, delay; bursts as a small list (time, min, max,
   trash; plus button).
3. *Shape*: `choice` + its parameters. The stage draws the shape with gizmos in
   `theme::ACCENT` for the selected emitter.
4. *Start*: lifetime, speed, size, rotation, spin – each a **range row**: two `drag`s
   "min" "max" in one row with a link toggle that keeps them equal; colour.
5. *Over lifetime*: gravity `vec3`, drag, stretch; size / alpha / speed curves with the
   **curve widget**; colour with the **gradient widget**.

New shared widgets in `theme.rs` (pure egui, reusable by other plans):

- `pub fn curve_edit(ui, curve: &mut Curve, range: RangeInclusive<f32>) -> Response`:
  a 100 px high rect, `theme::SURFACE` background, `theme::BORDER` grid at quarters,
  polyline in `theme::ACCENT`; keys as 8 px circles – drag to move (first/last keep
  `t` 0/1), double click on the line adds a key, right click or Delete on a key removes
  it (minimum 2 keys); a small preset `menu_item` list on right click of the background
  (constant, fade out, fade in, bell, ease out).
- `pub fn gradient_edit(ui, gradient: &mut Gradient) -> Response`: a 20 px bar painted
  with the gradient (mesh with per-vertex colours, checker underneath for alpha), stop
  handles below (triangles); click selects a stop and shows the existing `color` picker
  row beneath; drag moves, double click on the bar adds, dragging a handle far down
  removes.

Both return a `Response` whose `changed()` is true on edits and report
`drag_stopped` so the caller can end undo coalescing.

## Export

Effects through `world.documents`; textures through `References`.

## Steps

1. Format + `Curve`/`Gradient` sampling + tests.
2. `sim.rs` + tests (no rendering).
3. Material, shader, mesh building; example `crates/mge_runtime/examples/particles.rs`
   with a hand-written effect. Check it on screen (colours, billboard orientation,
   additive blend) before going on.
4. `ParticleEffect` component from maps, loader, reload on change, `EffectFinished`.
5. `Effects::spawn` + pool + budget. 6. 2D path (`Mesh2d`/`Material2d`).
7. Editor plumbing + component inspector.
8. VFX workspace: stage + emitters panel + properties without curves.
9. `curve_edit`, `gradient_edit`. 10. Toolbar options, shape gizmos.
11. Three starter effects created in the editor and saved into the templates
    (`click_burst`, `coin_pop`, `smoke`), used by the game.

## Tests

- format: `effects_round_trip`, `curves_interpolate_between_keys`,
  `curves_clamp_outside_their_keys`, `gradients_blend_stops`.
- `sim.rs`: `the_rate_emits_over_time` (10/s for 1 s in 60 steps → 10 ± 1),
  `fractional_emission_is_carried`, `bursts_fire_once`, `particles_die_after_their_life`,
  `the_limit_is_respected`, `gravity_accelerates`, `a_finished_emitter_is_done`,
  `a_looping_emitter_never_finishes`, `long_frames_are_clamped`,
  `the_same_seed_gives_the_same_effect`.
- `mesh.rs`: `each_particle_has_four_vertices_and_six_indices`, `the_bounds_cover_all_particles`.
- runtime `tests/particles.rs` (headless): `a_placed_emitter_spawns_its_mesh`,
  `a_one_shot_reports_when_it_finished`, `finished_effects_are_reused`.
- editor: pure hit-test functions of `curve_edit`/`gradient_edit`
  (`adding_a_key_keeps_them_sorted`, `end_keys_stay_at_the_ends`), id tests for the
  panels.

## Done when

- The example shows 10 000 particles at 60 fps in a release build (`--profile profiling`).
- An effect edited in the VFX workspace updates on the stage immediately and in the
  running game after saving.
- `effects.spawn("click_burst", position)` works in the game and reuses entities.

## Later (do not build now)

Trails, mesh particles, collisions with the ground plane, soft particles (needs
`DepthPrepass`), lit particles, sub-emitters on death.

## Pitfalls

- Rewriting a mesh asset marks it changed and re-uploads: that is intended; do **not**
  create a new mesh asset per frame (leaks handles, thrashes the allocator).
- Additive particles over a bright sky vanish; test on the "light" stage background.
- Alpha-blended meshes are sorted by their origin; world-space emitters with identity
  transform all sort at (0,0,0). Set the mesh entity's `Transform` to the bounds centre
  and subtract it from the vertices.
- Per-particle `seed` must drive every "random per particle" choice (frame, curve
  variation) so particles do not flicker between frames.
- WebGL2 (plan 24): no storage buffers needed here – keep it that way.
