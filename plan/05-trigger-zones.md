# 05 – Trigger zones

## Goal

Sensor colliders report who enters and leaves them as simple events, with a filter and a
"once" option set in the editor. Game code writes one observer instead of dealing with
physics collision events.

## Scope

- A `Trigger` component (format, inspector) that sits next to a sensor collider.
- Runtime: `Entered` / `Left` events and an `Occupants` component. 3D (`avian3d`) and
  2D (`avian2d`).
- Editor: visible zones, one-click "Add > Trigger Zone".

Not in scope: actions configured in the editor ("on enter play sound X"); that is game
code. No visual scripting.

## Current state

- `ColliderDef::sensor` exists (`crates/mge_format/src/physics.rs`) and
  `physics3d::add_colliders` / `physics2d` insert avian's `Sensor`.
- Nothing listens. avian 0.8 sends `CollisionStart` / `CollisionEnd` (entity events and
  messages with `collider1`, `collider2`, `body1`, `body2`) **only** for entities that
  have `CollisionEventsEnabled`. `CollidingEntities` must be inserted by hand.
- Colliders of an entity are child entities or on the entity itself depending on the
  bridge – read `physics3d::add_colliders` before starting to know where `Sensor` lands.

## Decisions

- The trigger is its own component and not a flag on the collider: a zone can consist of
  several sensor colliders and must report one enter/leave for the whole zone.
- Filtering by **tag** and by **collision layers**. Layers decide what physics tests at
  all (cheap); the tag filter decides what is reported.
- Events are triggered on the trigger entity (so `observe` on that entity works) and the
  event names the other entity's *map entity* (the ancestor with `MgeEntity`) when there
  is one, else the body entity.

## Data format (`entity.rs`)

Append `Trigger(TriggerDef)` to `ComponentDef`.

```rust
/// Reports what enters and leaves the sensor colliders of the entity.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TriggerDef {
    /// Free name the game can match on, e.g. "shop".
    pub name: String,
    /// Only entities with one of these tags are reported, empty = everything.
    pub tags: Vec<String>,
    /// Stops reporting after the first entity entered.
    pub once: bool,
}
```

## Runtime: `crates/mge_runtime/src/trigger.rs` (new)

Compiled when `avian3d` or `avian2d` is enabled; the events and components are defined
unconditionally so game code compiles either way.

```rust
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Trigger { pub name: String, pub tags: Vec<String>, pub once: bool, pub spent: bool }

/// Entities currently inside the trigger.
#[derive(Component, Debug, Default)]
pub struct Occupants(pub EntityHashSet);

#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct Entered { pub entity: Entity /* the trigger */, pub other: Entity }
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct Left { pub entity: Entity, pub other: Entity }
```

Systems (shown for 3D; mirror for 2D in the same file behind the other feature):

1. When `Trigger` is added (`On<Add<Trigger>>` plus a pass after colliders are built):
   insert `Occupants::default()` and put `CollisionEventsEnabled` on **every entity that
   carries one of its sensor colliders**. If the entity has no sensor collider:
   `warn!("trigger {name} has no sensor collider")`.
2. Global observers `On<CollisionStart>` / `On<CollisionEnd>`:
   - Find which side is a trigger: walk from `collider1` (and `collider2`) up `ChildOf`
     to the first entity with `Trigger`.
   - `other` = for the opposite collider: `body` if set, else the collider entity; then
     walk up to the nearest ancestor with `MgeEntity`; fall back to the body entity
     (the player spawned by game code has no `MgeEntity`).
   - Tag filter: `other` must have `Tags` containing one of `trigger.tags`, unless empty.
   - Count contacts per `(trigger, other)` in a private component
     `Contacts(HashMap<Entity, u32>)` because a zone with several colliders, or a body
     with several colliders, starts and ends several pairs. First contact → insert into
     `Occupants`, trigger `Entered`. Last contact gone → remove, trigger `Left`.
   - `once`: after the first `Entered` set `spent = true`; a spent trigger reports
     nothing (neither enter nor leave).
3. Cleanup: when an occupant is despawned avian sends `CollisionEnd`? **UNVERIFIED.**
   Add a system that removes dead entities from `Occupants` each frame
   (`occupants.0.retain(|e| entities.contains(*e))`) and triggers `Left` for them.

Game code:

```rust
fn enter_shop(event: On<Entered>, triggers: Query<&Trigger>, mut ui: ResMut<ShopOpen>) {
    if triggers.get(event.entity).is_ok_and(|t| t.name == "shop") { ui.0 = true; }
}
```

**First step of the implementation: verify** in a tiny headless test that a kinematic
body moved by setting `Transform`/`Position` (as plan 18's controller does) produces
`CollisionStart` with a static `Sensor`. If kinematic vs static sensor pairs are not
reported, the documented requirement becomes: the moving body must be `Dynamic` or
`Kinematic` with a non-sensor collider and the trigger entity gets
`RigidBody::Static` (the runtime inserts it when a `Trigger` has colliders but no
`RigidBody` component). Write the outcome into the module docs.

## Editor

- Inspector `trigger_ui`: rows "name" (text field), "tags" (the same widget the inspector uses for the entity's own tags; pull it into a
  shared `fn tags(ui, &mut Vec<String>)` if it is inline today), "once" (switch). Warning line in
  `theme::WARN` when the entity has no collider with `sensor: true`:
  "needs a sensor collider" + a small button "Add" that appends
  `ColliderDef { sensor: true, ..ColliderDef::new(ColliderShape::Box { size: Vec3::splat(2.0) }) }`.
- `component_name`: "trigger"; hierarchy icon `theme::icon::BOUNDING_BOX`.
- Add menu: "Trigger Zone" → entity named "trigger" with a 2×2×2 m sensor box collider
  and `TriggerDef::default()`.
- Viewport: `draw_colliders` (`preview.rs`) draws sensor colliders of entities with a
  trigger in a distinct colour (orange `Color::srgb(1.0, 0.6, 0.2)`), all other colliders
  keep theirs. Add the name as a label using the label drawing from plan 03 (if plan 03
  is done; otherwise skip the label).
- `Edit::patchable`: no (rebuild); triggers change rarely.

## Steps

1. The verification test described above.
2. Format + runtime component + inspector + add menu.
3. Events, contact counting, tag filter, once.
4. 2D variant.
5. Viewport colour + label.
6. Example `crates/mge_runtime/examples/trigger.rs` (ball falls through a zone, console
   prints enter/leave).

## Tests (`crates/mge_runtime/tests/trigger.rs`, feature `avian3d`, headless physics)

Follow the physics setup of existing tests (`tests/feet.rs` uses avian headless):

- `a_body_entering_the_zone_is_reported_once`
- `leaving_is_reported_after_the_last_collider_left`
- `a_zone_of_two_colliders_reports_one_enter`
- `entities_without_the_tag_are_ignored`
- `a_spent_trigger_stays_quiet`
- `a_despawned_occupant_leaves`
- format: `triggers_round_trip`

## Done when

- The example prints exactly one enter and one leave per pass.
- In the editor a trigger zone is orange and warns when it has no sensor.
- Works with the player of `/code/max-incremental`.

## Pitfalls

- `CollisionEventsEnabled` must be on the entity that owns the **collider**, which may be
  a child of the map entity.
- Collision events are only produced in the physics schedule (`FixedPostUpdate` by
  default); tests must advance fixed time (`app.world_mut().resource_mut::<Time<Virtual>>()`
  … or run `FixedMain` manually as the existing physics tests do).
- Both colliders of a pair can belong to triggers (two overlapping zones): ignore pairs
  where `other` is itself a trigger without a body.
