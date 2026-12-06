# 18 – Character controller

## Goal

A reusable player/NPC body that walks on terrain and colliders, slides along walls,
climbs steps and slopes, jumps, and rides moving platforms – as a component set up in
the editor, so each game does not hand-build a capsule with forces.

## Scope

- Runtime module `controller` (feature `avian3d`): kinematic capsule controller on
  Avian's `MoveAndSlide`.
- `ComponentDef::CharacterController` + inspector.
- Optional ready-made follow cameras (third person orbit, top down) as components.
- 2D: a platformer/top-down variant is **out of scope for the first version**
  (section "Later").

Not in scope: swimming, climbing/ladders, crouching, root-motion driven movement
(the animator's `RootMotion` stays separate), network prediction, ragdolls.

## Current state

- The game builds its own dynamic capsule (`RigidBody::Dynamic`, locked rotation,
  friction 0, ray cast ground check) in `/code/max-incremental/src/main.rs`: slides
  down slopes, bounces on steps, pushed around by anything.
- Avian 0.8 has no finished controller, only the `MoveAndSlide` system param
  (`avian3d-0.8.0/src/character_controller/move_and_slide.rs`) and an example
  (`avian3d-0.8.0/examples/kinematic_character_3d/plugin.rs`) without step-up or
  platforms.
- `BodyKind::Kinematic` exists in `crates/mge_format/src/physics.rs`; `FootIk` exists
  in the runtime for avian3d.
- Alternatives: `bevy_tnua` 0.33 (dynamic floating body, feature-rich) and `bevy_ahoy`
  0.3 (kinematic, forces `bevy_enhanced_input`).

## Decisions

1. **Own kinematic controller on `MoveAndSlide`** (~600 lines). Reasons: full control
   over feel, no input crate forced on the game (plan 16 is ours), terrain and triggers
   behave predictably, and the data to configure it lives in our format.
   `bevy_tnua` remains the documented alternative for a physics-driven character; a
   game can ignore our component and use it.
2. **The controller does not read input.** Game code (or AI, plan 19) writes a
   `MoveIntent` each frame; the controller turns intent into motion. This keeps
   players and NPCs on the same code.
3. **Runs in `FixedUpdate`** inside Avian's schedule order (before the solver), with
   Avian's transform interpolation for smooth rendering.
4. **Capsule only**, upright, no rotation by physics. Facing is a yaw value.

## Data format

`entity.rs` – append `CharacterController(CharacterControllerDef)` to `ComponentDef`:

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CharacterControllerDef {
    pub radius: f32,            // 0.35
    pub height: f32,            // 1.8, total including caps
    pub speed: f32,             // 5.0 m/s
    pub sprint_speed: f32,      // 8.0
    /// Seconds to reach full speed on the ground / in the air.
    pub acceleration_time: f32, // 0.08
    pub air_control: f32,       // 0.3, share of ground acceleration
    pub jump_height: f32,       // 1.2 m; 0 disables jumping
    pub gravity_scale: f32,     // 1.0, multiplies the map's gravity; falling uses 1.5×
    pub max_slope: f32,         // 45°, steeper ground is a wall
    pub step_height: f32,       // 0.3 m
    /// Turn to face the movement direction, degrees per second; 0 = game sets facing.
    pub turn_speed: f32,        // 720
    pub push_force: f32,        // 0 = do not push dynamic bodies
    pub layers: CollisionLayersDef,
}
```

The component brings its own collider and body: an entity with a
`CharacterController` must not also have `RigidBody`/`Collider` components (the
inspector shows an error row and the spawner ignores them with a warning). The
entity's origin is at the **feet**; the capsule is offset upwards by `height / 2`.

## Runtime: `crates/mge_runtime/src/controller.rs` (new, `#[cfg(feature = "avian3d")]`)

```rust
/// What the character should do this tick. Written by game code, kept until changed.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct MoveIntent {
    /// World-space direction on the XZ plane, length 0..=1.
    pub direction: Vec3,
    pub sprint: bool,
    /// Set to true to jump; cleared by the controller when used or expired.
    pub jump: bool,
    /// Overrides facing when `turn_speed` is 0 or this is `Some`.
    pub face: Option<Vec3>,
}

#[derive(Component, Debug, Clone)]
pub struct CharacterController { pub def: CharacterControllerDef, /* runtime tuning copy */ }

/// Read-only state for animation and game logic.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct CharacterState {
    pub velocity: Vec3,
    pub grounded: bool,
    pub ground_normal: Vec3,
    pub ground_entity: Option<Entity>,
    /// Seconds since the feet left the ground.
    pub air_time: f32,
    pub yaw: f32,
}

#[derive(EntityEvent, Debug, Clone, Copy)] pub struct Jumped { pub entity: Entity }
#[derive(EntityEvent, Debug, Clone, Copy)] pub struct Landed { pub entity: Entity, pub speed: f32 }

impl CharacterController {
    /// Moves instantly (respawn, teleporter); clears velocity.
    pub fn teleport(commands: &mut Commands, entity: Entity, position: Vec3);
}
/// Adds an impulse-like velocity change (knockback, jump pad).
#[derive(Component)] pub struct Fling(pub Vec3);
```

Spawned components: `RigidBody::Kinematic`, `Collider::capsule(radius, height - 2r)`
on a child or with the collider offset used elsewhere in `spawn.rs` (follow how
`ColliderDef::offset` is applied), `CustomPositionIntegration` (we move it ourselves),
`TransformInterpolation`, `CollisionLayers`, `CharacterState`, `MoveIntent`.
Read the Avian example file first and mirror its component set and schedule placement.

### Tick (one system, `FixedUpdate`, ordered like the Avian example's chain)

For each character, `dt` = fixed delta:

1. **Ground probe**: `SpatialQuery::cast_shape` with the capsule, direction down,
   max distance `step_height + 0.05` (when moving upwards from a jump in the last
   0.1 s: skip → not grounded). Grounded when a hit exists and
   `normal.angle_between(Vec3::Y) <= max_slope`. Store normal and entity.
2. **Platform velocity**: when `ground_entity` has `LinearVelocity`/`AngularVelocity`
   (kinematic platforms), add its point velocity at the feet to this tick's
   displacement and rotate `yaw` by the platform's yaw rate.
3. **Horizontal velocity**: target = `direction * (sprint ? sprint_speed : speed)`;
   move the current horizontal velocity towards the target with rate
   `speed / acceleration_time` (× `air_control` in the air). On the ground project the
   target onto the ground plane (keeps speed on slopes, no bouncing down ramps).
4. **Vertical**: grounded and not jumping → vertical velocity 0. Otherwise
   `v.y -= g * gravity_scale * (v.y < 0 ? 1.5 : 1.0) * dt` with `g` from Avian's
   `Gravity` resource; clamp to −50 m/s.
5. **Jump**: `intent.jump` is buffered for 0.12 s; allowed when grounded or
   `air_time < 0.1` (coyote time) → `v.y = sqrt(2 * g * gravity_scale * jump_height)`,
   trigger `Jumped`, clear the buffer. Clear `intent.jump` when the buffer expires.
6. **Move**: `MoveAndSlide::move_and_slide(shape, position, rotation, velocity, dt,
   config, filter, on_hit)` with a filter excluding the own entity and sensors;
   `on_hit`: when `push_force > 0` and the hit body is dynamic, queue an impulse
   (`velocity.normalize() * push_force * dt` at the hit point) applied after the loop.
   Use the returned position and `projected_velocity`.
7. **Step up**: when grounded, moving horizontally, and the result moved less than
   60 % of the wanted horizontal distance: try again from `position + Y * step_height`
   (only if a shape cast upwards is free), then cast down by `step_height`; accept when
   the landing surface is walkable and the horizontal progress is larger than before.
8. **Snap to ground**: was grounded last tick, not jumping, now within `step_height`
   above walkable ground → move down onto it (no hopping down stairs and slopes).
9. **Landing**: not grounded → grounded: trigger `Landed { speed: previous v.y }`.
10. **Facing**: `turn_speed > 0` and horizontal speed > 0.1 → rotate `yaw` towards the
    velocity direction; `intent.face` overrides. Write `Transform.rotation` from `yaw`.
11. `Fling` component present → add to velocity, remove the component, mark not
    grounded for 0.1 s.
12. Write `CharacterState`.

Keep steps 3–5 and the step-up decision as **pure functions** taking plain numbers and
returning new values, so they are unit tested without physics.

Terrain: the map's terrain already has colliders when the `avian3d` feature is on
(check `crates/mge_runtime/src/terrain/` for the collider it creates); nothing special
needed. Triggers (plan 05): verify that the kinematic character fires `Entered`/`Left`
– that plan's step 1 covers it; if kinematic–static sensor pairs do not report, the
fix belongs there (an overlap query per trigger), not here.

### Animation glue (optional helper)

```rust
/// Feeds the animator from the character state: floats "speed", "vertical_speed",
/// bool "grounded", trigger "jump" / "land".
pub fn drive_animator(..);   // add as a system if wanted
```

Parameter names are constants in the module; the Animation workspace's graph must use
the same names (document them). `FootIk` keeps working (it is independent).

### Cameras

`ComponentDef::FollowCamera(FollowCameraDef)` appended as well (it is small and every
3D game needs one):

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FollowCameraDef {
    pub target: Option<EntityId>,      // entity reference (plan 02 remap rules apply)
    pub mode: FollowMode,              // Orbit | TopDown | Fixed
    pub distance: f32,                 // 6
    pub height: f32,                   // 1.6, look-at offset above the target's origin
    pub pitch: f32,                    // degrees, Orbit start / TopDown fixed (55)
    pub yaw: f32,
    pub min_pitch: f32, pub max_pitch: f32,   // -30, 75
    pub smoothing: f32,                // seconds, 0.12
    pub collide: bool,                 // pull in front of walls, default true
}
```

Runtime `FollowCamera` component + `CameraInput { pub rotate: Vec2, pub zoom: f32 }`
component written by the game (again no input reading inside). System in `PostUpdate`
before transform propagation: smooth the pivot towards the target
(`1 - exp(-dt / smoothing)`), apply yaw/pitch/zoom, sphere-cast (radius 0.2) from pivot
to the wanted position and shorten on a hit when `collide`.
Helper for movement relative to the camera:
`pub fn camera_relative(camera: &Transform, input: Vec2) -> Vec3`.

## Editor

- Add menu: "Character" (creates an entity with the controller and, if a model is
  selected in the asset browser, that model as component), "Follow Camera" (entity with
  `Camera` + `FollowCamera`, target = current selection if any).
- Inspector `character_controller_ui` (sections with `theme::section`):
  *Body* radius, height; *Movement* speed, sprint speed, acceleration time, air
  control, turn speed; *Jump* jump height, gravity scale; *Ground* max slope
  (`theme::Slider` 0–80°), step height; *Physics* push force, collision layers (the
  existing layers widget used by `collider_ui`). An error row
  (`theme::ERROR` text, `WARNING` icon) when the entity also has a rigid body or
  collider component, with a button "remove them".
  `component_name`: "character controller"; hierarchy icon `theme::icon::PERSON_SIMPLE_WALK`.
- Inspector `follow_camera_ui`: target with plan 02's `entity_field`, mode `segmented`,
  the numeric fields; hidden fields per mode (TopDown hides min/max pitch).
- Viewport (`draw_colliders` in `preview.rs`): draw the capsule for entities with a
  controller in the collider colour, plus a short line at `step_height` and, when
  selected, a small arc showing `max_slope`. A model sitting inside the capsule is the
  main visual check – no further gizmos.
- The running game with live save (plan 01) is how the feel is tuned; because the runtime hot-reloads the
  map, changing `speed` in the inspector while the game runs updates the live
  character: `patch_entity` (`crates/mge_runtime/src/spawn.rs`) must update
  `CharacterController.def` in place instead of respawning – add that case.

## Steps

1. Read the Avian example; spike a kinematic capsule moved by `MoveAndSlide` on the
   demo terrain in `crates/mge_runtime/examples/character.rs` (hard-coded values).
2. Pure functions (acceleration, gravity, jump, step decision) + tests.
3. Full tick: ground probe, slopes, snap, step-up. 4. Platforms, push, `Fling`,
   teleport, events.
5. Format + spawner + `patch_entity` (conventions §4).
6. Follow camera (format, runtime, entity reference remap).
7. Editor inspector, add menu, capsule gizmo.
8. `drive_animator` + example with an animated model.
9. Port the game's player to the component; delete its hand-built controller.

## Tests

- pure: `speed_approaches_the_target`, `air_control_is_weaker`,
  `jump_velocity_reaches_the_height` (integrate, peak within 2 %),
  `coyote_time_allows_a_late_jump`, `a_buffered_jump_fires_on_landing`,
  `falling_is_faster_than_rising`, `steep_ground_is_not_walkable`.
- physics (headless app with Avian, pattern from `crates/mge_runtime/tests/feet.rs`):
  `the_character_stands_on_a_floor` (no drift after 2 s),
  `it_walks_up_a_gentle_slope_at_full_speed`, `it_does_not_climb_a_steep_slope`,
  `it_steps_onto_a_low_ledge`, `it_stops_at_a_high_ledge`,
  `it_does_not_hop_walking_down_stairs` (grounded every tick),
  `it_rides_a_moving_platform`, `walls_do_not_stop_sliding`,
  `teleport_clears_velocity`.
- format: `controllers_round_trip`, `follow_cameras_remap_their_target`.

## Done when

- In the example the capsule walks over the terrain, up stairs built from boxes, does
  not slide on slopes below 45°, jumps with consistent height at 30 and 144 fps.
- The game's player is an entity placed in the editor with two components and ~30
  lines of input code.

## Later

2D variant (`avian2d`: platformer with one-way platforms, top-down without gravity)
as `CharacterController2d`; crouch; swimming volumes; ladders.

## Pitfalls

- Moving a kinematic body by writing `Transform` after Avian synced positions causes
  one-frame lag or jitter: follow the example's use of `Position`/`CustomPositionIntegration`.
- Ground probe distance too large makes the character "grounded" while jumping: skip
  the probe for 0.1 s after a jump (step 1).
- Step-up without the upward free-space check lets characters pop through low ceilings.
- `FixedUpdate` + camera in `Update` stutters unless the character transform is
  interpolated and the camera follows the *interpolated* transform.
- Capsule height must be ≥ 2 × radius; clamp in the spawner and the inspector.
