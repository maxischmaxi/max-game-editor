//! A body that walks: slides along walls, climbs steps and gentle
//! slopes, jumps and rides platforms.
//!
//! The editor puts a character controller on an entity, the runtime
//! makes it a kinematic capsule with the entity at its feet. The
//! controller reads no input. The game, or whatever steers a creature,
//! writes a [`MoveIntent`]:
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use mge_runtime::prelude::*;
//! fn walk(
//!     actions: Res<Actions>,
//!     camera: Single<&Transform, With<Camera3d>>,
//!     mut player: Single<&mut MoveIntent>,
//! ) {
//!     player.direction = camera_relative(&camera, actions.stick("move"));
//!     player.sprint = actions.pressed("run");
//!     player.jump |= actions.just_pressed("jump");
//! }
//! ```
//!
//! [`CharacterState`] tells what came of it. The body moves in
//! `FixedUpdate` and is shown smoothed in between. It needs the
//! `avian3d` feature, without it only the types exist.

use bevy::prelude::*;
pub use mge_format::CharacterControllerDef;
use serde::{Deserialize, Serialize};

/// Seconds a jump wish waits for ground.
pub const JUMP_BUFFER: f32 = 0.12;
/// Seconds after walking off a ledge a jump still counts.
pub const COYOTE_TIME: f32 = 0.1;
/// Falling pulls this much harder than rising.
pub const FALL_FACTOR: f32 = 1.5;
/// Fastest fall, metres a second.
pub const MAX_FALL: f32 = 50.0;
/// Seconds the ground is not looked for after a jump.
pub const PROBE_PAUSE: f32 = 0.1;
/// A blocked move that got less far than this share of its way tries a step.
pub const STEP_SHARE: f32 = 0.6;

/// Animator parameters [`drive_animator`] writes.
pub const ANIM_SPEED: &str = "speed";
pub const ANIM_VERTICAL_SPEED: &str = "vertical_speed";
pub const ANIM_GROUNDED: &str = "grounded";
pub const ANIM_JUMP: &str = "jump";
pub const ANIM_LAND: &str = "land";

/// When the bodies move, in `FixedUpdate`. What steers them runs before.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CharacterTick;

/// Makes the entity a walking body. Changing `def` takes effect at once.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(MoveIntent, CharacterState, Transform)]
pub struct CharacterController {
    pub def: CharacterControllerDef,
}

impl CharacterController {
    pub fn new(def: CharacterControllerDef) -> Self {
        Self { def }
    }

    /// Puts the body somewhere else and stops it.
    pub fn teleport(commands: &mut Commands, entity: Entity, position: Vec3) {
        commands
            .entity(entity)
            .queue(move |mut entity: EntityWorldMut| {
                if let Some(mut transform) = entity.get_mut::<Transform>() {
                    transform.translation = position;
                }
                #[cfg(feature = "avian3d")]
                if let Some(mut place) = entity.get_mut::<avian3d::prelude::Position>() {
                    place.0 = position;
                }
                if let Some(mut motion) = entity.get_mut::<Motion>() {
                    let yaw = motion.yaw;
                    *motion = Motion { yaw, ..default() };
                }
                if let Some(mut state) = entity.get_mut::<CharacterState>() {
                    state.velocity = Vec3::ZERO;
                    state.grounded = false;
                    state.ground_entity = None;
                }
            });
    }
}

/// Where the body wants to go. Written by the game.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct MoveIntent {
    /// In the world, on the ground plane, as long as 1 for full speed.
    pub direction: Vec3,
    pub sprint: bool,
    /// Set it to jump, the controller clears it.
    pub jump: bool,
    /// Where to look, when not where it walks.
    pub face: Option<Vec3>,
}

/// What the body does. Written by the controller.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct CharacterState {
    /// How it really moved, metres a second.
    pub velocity: Vec3,
    pub grounded: bool,
    pub ground_normal: Vec3,
    pub ground_entity: Option<Entity>,
    /// Seconds since it last stood.
    pub air_time: f32,
    /// Where it faces, radians around the up axis.
    pub yaw: f32,
}

impl Default for CharacterState {
    fn default() -> Self {
        Self {
            velocity: Vec3::ZERO,
            grounded: false,
            ground_normal: Vec3::Y,
            ground_entity: None,
            air_time: 0.0,
            yaw: 0.0,
        }
    }
}

/// The controller does not move this body by itself, somebody else calls
/// [`CharacterSim::step_with`] for it: a server that waits for the input of a
/// client, or a client that shows what the server decided.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Puppet;

/// The body is where its `Transform` is put, every frame and by somebody
/// else: a client shows a player of another client like that. Nothing steps
/// it and nothing eases it between two steps, which would put it back.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[require(Puppet)]
pub struct Led;

/// Everything the next step of a body depends on. Taken with
/// [`CharacterSim::snapshot`] and put back with [`CharacterSim::restore`].
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CharacterSnapshot {
    /// Of the feet.
    pub position: Vec3,
    pub yaw: f32,
    pub velocity: Vec3,
    pub grounded: bool,
    pub ground_normal: Vec3,
    pub air_time: f32,
    legs: Vec3,
    rise: f32,
    wish: f32,
    pause: f32,
    platform: Vec3,
}

impl CharacterSnapshot {
    /// How far two of them are apart, metres and metres a second.
    pub fn distance(&self, other: &Self) -> f32 {
        let place = self.position.distance(other.position);
        let speed = (self.legs + Vec3::Y * self.rise).distance(other.legs + Vec3::Y * other.rise);
        place.max(speed * 0.1)
    }
}

/// What the ground does to the feet standing on it in a step: metres a
/// second and the turn about up in radians a second.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Carry {
    pub velocity: Vec3,
    pub turn: f32,
}

/// Throws the body: the velocity is added once, then this is removed.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Fling(pub Vec3);

/// The body left the ground by jumping.
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq)]
pub struct Jumped {
    pub entity: Entity,
}

/// The body came down on ground it can stand on.
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq)]
pub struct Landed {
    pub entity: Entity,
    /// How fast it fell, metres a second.
    pub speed: f32,
}

/// A jump that was asked for and waits for ground.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct JumpWish {
    left: f32,
}

impl JumpWish {
    pub fn press(&mut self) {
        self.left = JUMP_BUFFER;
    }

    pub fn tick(&mut self, dt: f32) {
        self.left = (self.left - dt).max(0.0);
    }

    pub fn waits(&self) -> bool {
        self.left > 0.0
    }

    /// True once when the wish can come true.
    pub fn take(&mut self, grounded: bool, air_time: f32) -> bool {
        let jumps = self.waits() && may_jump(grounded, air_time);
        if jumps {
            self.left = 0.0;
        }
        jumps
    }
}

/// What the controller remembers between ticks.
#[derive(Component, Debug, Clone, Copy, Default)]
#[cfg_attr(not(feature = "avian3d"), allow(dead_code))]
pub(crate) struct Motion {
    /// The speed of its own legs, on the ground plane.
    horizontal: Vec3,
    vertical: f32,
    wish: JumpWish,
    /// Seconds the ground is not looked for.
    pause: f32,
    /// What the ground it stood on last moved at.
    platform: Vec3,
    yaw: f32,
}

/// Whether a jump may start.
pub fn may_jump(grounded: bool, air_time: f32) -> bool {
    grounded || air_time < COYOTE_TIME
}

/// Whether ground with this normal can be stood on.
pub fn walkable(normal: Vec3, max_slope: f32) -> bool {
    // a little slack keeps ground of exactly the limit walkable
    normal.y > 0.0 && normal.y >= (max_slope.clamp(0.0, 89.0).to_radians().cos() - 1e-4)
}

/// The speed of the legs after `dt`: goes towards what is wanted.
pub fn horizontal(
    def: &CharacterControllerDef,
    current: Vec3,
    direction: Vec3,
    sprint: bool,
    grounded: bool,
    dt: f32,
) -> Vec3 {
    let top = if sprint { def.sprint_speed } else { def.speed };
    let wanted = Vec3::new(direction.x, 0.0, direction.z).clamp_length_max(1.0) * top;
    let mut rate = top.max(def.speed) / def.acceleration_time.max(1e-3);
    if !grounded {
        rate *= def.air_control.clamp(0.0, 1.0);
    }
    let gap = wanted - current;
    let step = rate * dt;
    if gap.length() <= step {
        wanted
    } else {
        current + gap.normalize() * step
    }
}

/// The speed a jump starts with to get `jump_height` high.
pub fn jump_velocity(def: &CharacterControllerDef, gravity: f32) -> f32 {
    (2.0 * gravity * def.gravity_scale * def.jump_height.max(0.0))
        .max(0.0)
        .sqrt()
}

/// Falling for `dt`: the new speed and the speed the body moves at
/// meanwhile. The second is the mean of old and new, which makes a jump
/// as high at any frame rate.
pub fn vertical(def: &CharacterControllerDef, speed: f32, gravity: f32, dt: f32) -> (f32, f32) {
    let factor = if speed < 0.0 { FALL_FACTOR } else { 1.0 };
    let next = (speed - gravity * def.gravity_scale * factor * dt).max(-MAX_FALL);
    (next, (speed + next) * 0.5)
}

/// Whether a move that made `made` of `wanted` metres should try a step.
pub fn should_step(wanted: f32, made: f32) -> bool {
    wanted > 1e-4 && made < wanted * STEP_SHARE
}

/// Lays a speed on the ground plane onto ground with this normal. The
/// speed stays as fast.
pub fn along_ground(speed: Vec3, normal: Vec3) -> Vec3 {
    if normal.y <= 1e-3 {
        return speed;
    }
    let rise = -(speed.x * normal.x + speed.z * normal.z) / normal.y;
    Vec3::new(speed.x, rise, speed.z).normalize_or_zero() * speed.length()
}

/// The yaw that looks along `direction`, forward being -Z.
pub fn yaw_towards(direction: Vec3) -> Option<f32> {
    let flat = Vec2::new(direction.x, direction.z);
    (flat.length_squared() > 1e-6).then(|| (-flat.x).atan2(-flat.y))
}

/// Turns `yaw` towards `target` by at most `step` radians.
pub fn turn(yaw: f32, target: f32, step: f32) -> f32 {
    use std::f32::consts::{PI, TAU};

    let gap = (target - yaw + PI).rem_euclid(TAU) - PI;
    yaw + gap.clamp(-step, step)
}

/// Feeds the animator on the entity of a controller: the floats
/// [`ANIM_SPEED`] and [`ANIM_VERTICAL_SPEED`], the bool [`ANIM_GROUNDED`]
/// and the triggers [`ANIM_JUMP`] and [`ANIM_LAND`]. A parameter the
/// animator lacks is left out. Add it to `Update` if you want it.
pub fn drive_animator(
    mut bodies: Query<(Entity, &CharacterState, &mut crate::anim::MgeAnimator)>,
    mut stood: Local<bevy::platform::collections::HashMap<Entity, bool>>,
) {
    stood.retain(|entity, _| bodies.contains(*entity));
    for (entity, state, mut animator) in &mut bodies {
        let flat = Vec2::new(state.velocity.x, state.velocity.z).length();
        animator
            .set_float(ANIM_SPEED, flat)
            .set_float(ANIM_VERTICAL_SPEED, state.velocity.y)
            .set_bool(ANIM_GROUNDED, state.grounded);
        let before = stood
            .insert(entity, state.grounded)
            .unwrap_or(state.grounded);
        if before && !state.grounded && state.velocity.y > 0.5 {
            animator.trigger(ANIM_JUMP);
        } else if !before && state.grounded {
            animator.trigger(ANIM_LAND);
        }
    }
}

#[cfg(feature = "avian3d")]
pub(crate) use physics::plugin;
#[cfg(feature = "avian3d")]
pub use physics::{CharacterSim, has_physics};

#[cfg(feature = "avian3d")]
mod physics {
    use std::time::Duration;

    use avian3d::prelude::*;
    use bevy::ecs::system::SystemParam;

    use super::*;

    /// How close ground has to be to stand on it.
    const TOUCH: f32 = 0.05;

    /// The capsule of a body: its shape for the casts and the entity
    /// that carries it for everything else.
    #[derive(Component)]
    pub(crate) struct Body {
        shape: Collider,
        holder: Entity,
        def: CharacterControllerDef,
    }

    /// Pushes that wait for the bodies they hit.
    #[derive(Resource, Default)]
    struct Pushes(Vec<(Entity, Vec3, Vec3)>);

    /// Whether the physics run in this app. A game may leave them out, then
    /// no character can be stepped.
    pub fn has_physics(trees: Option<Res<avian3d::collider_tree::ColliderTrees>>) -> bool {
        trees.is_some()
    }

    pub(crate) fn plugin(app: &mut App) {
        app.add_observer(|add: On<Add<Led>>, mut commands: Commands| {
            commands.entity(add.entity).insert(NoTransformEasing);
        })
        .add_observer(|remove: On<Remove<Led>>, mut commands: Commands| {
            commands
                .entity(remove.entity)
                .try_remove::<NoTransformEasing>();
        });
        app.init_resource::<Pushes>()
            // a game may leave the physics out, then nothing walks
            .add_systems(
                FixedUpdate,
                (shape, tick, push)
                    .chain()
                    .in_set(CharacterTick)
                    .run_if(resource_exists::<avian3d::collider_tree::ColliderTrees>),
            );
    }

    fn capsule(def: &CharacterControllerDef) -> (Collider, f32) {
        let height = def.capsule_height();
        let radius = def.radius.clamp(0.01, height * 0.5);
        (
            Collider::capsule(radius, (height - radius * 2.0).max(0.0)),
            height,
        )
    }

    fn layers(def: &CharacterControllerDef) -> CollisionLayers {
        CollisionLayers::from_bits(def.layers.memberships, def.layers.filters)
    }

    /// Gives new controllers their capsule and follows changes of it.
    fn shape(
        mut commands: Commands,
        mut bodies: Query<
            (Entity, &CharacterController, &Transform, Option<&mut Body>),
            Changed<CharacterController>,
        >,
    ) {
        for (entity, controller, transform, body) in &mut bodies {
            let def = controller.def;
            let (shape, height) = capsule(&def);
            let pose = Transform::from_xyz(0.0, height * 0.5, 0.0);
            match body {
                Some(mut body) => {
                    if body.def == def {
                        continue;
                    }
                    commands
                        .entity(body.holder)
                        .insert((shape.clone(), pose, layers(&def)));
                    body.shape = shape;
                    body.def = def;
                }
                None => {
                    let holder = commands
                        .spawn((shape.clone(), pose, layers(&def), ChildOf(entity)))
                        .id();
                    let yaw = transform.rotation.to_euler(EulerRot::YXZ).0;
                    commands.entity(entity).insert((
                        Body { shape, holder, def },
                        Motion { yaw, ..default() },
                        RigidBody::Kinematic,
                        CustomPositionIntegration,
                        TransformInterpolation,
                    ));
                }
            }
        }
    }

    fn ignored(entity: Entity, holder: Entity, ignore: &[Entity]) -> Vec<Entity> {
        let mut all = vec![entity, holder];
        all.extend_from_slice(ignore);
        all
    }

    /// The normal of the face a point the capsule touches belongs to.
    /// The capsule itself meets the edge of a ledge at a slant, the face
    /// lies on the far side of the edge.
    fn face_normal(
        slide: &MoveAndSlide,
        point: Vec3,
        centre: Vec3,
        filter: &SpatialQueryFilter,
    ) -> Option<Vec3> {
        let outward = Vec3::new(point.x - centre.x, 0.0, point.z - centre.z).normalize_or_zero();
        let from = point + outward * 0.02 + Vec3::Y * 0.1;
        let solid = |entity| slide.colliders.contains(entity);
        let hit = (slide.spatial_query).cast_ray_predicate(
            from,
            Dir3::NEG_Y,
            0.3,
            true,
            filter,
            &solid,
        )?;
        Some(hit.normal)
    }

    /// Steps bodies by hand. The controller itself goes through this for
    /// every body that is no [`Puppet`].
    #[derive(SystemParam)]
    pub struct CharacterSim<'w, 's> {
        gravity: Res<'w, Gravity>,
        slide: MoveAndSlide<'w, 's>,
        bodies: Query<
            'w,
            's,
            (
                &'static Body,
                &'static mut CharacterState,
                &'static mut Motion,
                &'static mut Transform,
                Option<&'static Fling>,
            ),
        >,
        holders: Query<'w, 's, &'static ColliderOf>,
        platforms: Query<
            'w,
            's,
            (
                &'static Position,
                &'static LinearVelocity,
                &'static AngularVelocity,
            ),
        >,
        poses: Query<'w, 's, (&'static Position, &'static Rotation)>,
        pushes: ResMut<'w, Pushes>,
        commands: Commands<'w, 's>,
    }

    fn tick(
        time: Res<Time>,
        mut sim: CharacterSim,
        mut bodies: Query<(Entity, &mut MoveIntent), (With<Body>, Without<Puppet>)>,
    ) {
        let dt = time.delta_secs();
        for (entity, mut intent) in &mut bodies {
            let wanted = *intent;
            if intent.jump {
                intent.jump = false;
            }
            sim.step_with(entity, wanted, dt, false);
        }
    }

    impl CharacterSim<'_, '_> {
        /// What the next step of the body depends on, none before it has a
        /// capsule.
        pub fn snapshot(&self, entity: Entity) -> Option<CharacterSnapshot> {
            let (_, state, motion, transform, _) = self.bodies.get(entity).ok()?;
            Some(CharacterSnapshot {
                position: transform.translation,
                yaw: motion.yaw,
                velocity: state.velocity,
                grounded: state.grounded,
                ground_normal: state.ground_normal,
                air_time: state.air_time,
                legs: motion.horizontal,
                rise: motion.vertical,
                wish: motion.wish.left,
                pause: motion.pause,
                platform: motion.platform,
            })
        }

        /// Puts the body where a snapshot was taken. False before it has a
        /// capsule. Only inside the fixed steps: between them the body is
        /// eased and what is written then is lost, use
        /// [`CharacterController::teleport`] there.
        pub fn restore(&mut self, entity: Entity, snapshot: &CharacterSnapshot) -> bool {
            let Ok((_, mut state, mut motion, mut transform, _)) = self.bodies.get_mut(entity)
            else {
                return false;
            };
            let (_, pitch, roll) = transform.rotation.to_euler(EulerRot::YXZ);
            transform.translation = snapshot.position;
            transform.rotation = Quat::from_euler(EulerRot::YXZ, snapshot.yaw, pitch, roll);
            state.velocity = snapshot.velocity;
            state.grounded = snapshot.grounded;
            state.ground_normal = snapshot.ground_normal;
            state.air_time = snapshot.air_time;
            state.yaw = snapshot.yaw;
            if !snapshot.grounded {
                state.ground_entity = None;
            }
            motion.horizontal = snapshot.legs;
            motion.vertical = snapshot.rise;
            motion.wish.left = snapshot.wish;
            motion.pause = snapshot.pause;
            motion.platform = snapshot.platform;
            motion.yaw = snapshot.yaw;
            true
        }

        /// Moves the body by one step of `dt` seconds with this intent, the
        /// one on the entity is not looked at. A quiet step tells nobody: no
        /// [`Jumped`], no [`Landed`], nothing is pushed and a [`Fling`]
        /// waits. False when the body has no capsule yet.
        pub fn step_with(
            &mut self,
            entity: Entity,
            intent: MoveIntent,
            dt: f32,
            quiet: bool,
        ) -> bool {
            self.step_among(entity, intent, dt, quiet, &[])
        }

        /// The collider of a body, the entity its capsule is on.
        pub fn collider(&self, entity: Entity) -> Option<Entity> {
            self.bodies.get(entity).ok().map(|(body, ..)| body.holder)
        }

        /// Moves the body by `by` as far as it gets without going into
        /// something, and takes from its walk what went against `by`. The
        /// colliders in `ignore` are not in the way. False without a capsule.
        pub fn shove(&mut self, entity: Entity, by: Vec3, ignore: &[Entity]) -> bool {
            let Ok((body, _, mut motion, mut transform, _)) = self.bodies.get_mut(entity) else {
                return false;
            };
            let Ok(direction) = Dir3::new(by) else {
                return true;
            };
            let config = MoveAndSlideConfig::default();
            let filter = SpatialQueryFilter::from_mask(body.def.layers.filters)
                .with_excluded_entities(ignored(entity, body.holder, ignore));
            let centre = transform.translation + Vec3::Y * body.def.capsule_height() * 0.5;
            let free = (self.slide)
                .cast_move(
                    &body.shape,
                    centre,
                    Quat::IDENTITY,
                    by,
                    config.skin_width,
                    &filter,
                )
                .map_or(by.length(), |hit| hit.distance);
            transform.translation += *direction * free.min(by.length());
            let flat = Vec3::new(direction.x, 0.0, direction.z).normalize_or_zero();
            let into = motion.horizontal.dot(flat);
            if into < 0.0 {
                motion.horizontal -= flat * into;
            }
            true
        }

        /// [`step_with`](Self::step_with), going through the colliders in
        /// `ignore`: what is somewhere else for who predicts it is pushed
        /// away by hand, see `mge_net`.
        pub fn step_among(
            &mut self,
            entity: Entity,
            intent: MoveIntent,
            dt: f32,
            quiet: bool,
            ignore: &[Entity],
        ) -> bool {
            self.step_carried(entity, intent, dt, quiet, ignore, None)
        }

        /// The body the feet stand on, none in the air.
        pub fn ground(&self, entity: Entity) -> Option<Entity> {
            let (_, state, ..) = self.bodies.get(entity).ok()?;
            let ground = state.ground_entity.filter(|_| state.grounded)?;
            Some(
                self.holders
                    .get(ground)
                    .map_or(ground, |holder| holder.body),
            )
        }

        /// Where the physics has a body and how it is turned.
        pub fn pose(&self, body: Entity) -> Option<(Vec3, Quat)> {
            let (place, rotation) = self.poses.get(body).ok()?;
            Some((place.0, rotation.0))
        }

        /// [`step_among`](Self::step_among) where what the ground does to
        /// the feet is given, not read from its velocities: for who sees the
        /// ground somewhere else than the physics does, see `mge_net`.
        pub fn step_carried(
            &mut self,
            entity: Entity,
            intent: MoveIntent,
            dt: f32,
            quiet: bool,
            ignore: &[Entity],
            carry: Option<Carry>,
        ) -> bool {
            let Self {
                gravity,
                slide,
                bodies,
                holders,
                platforms,
                poses: _,
                pushes,
                commands,
            } = self;
            let slide = &*slide;
            let Ok((body, mut state, mut motion, mut transform, fling)) = bodies.get_mut(entity)
            else {
                return false;
            };
            if dt <= 0.0 {
                return false;
            }
            let fling = fling.filter(|_| !quiet);
            let pull = gravity.0.length();
            let config = MoveAndSlideConfig::default();
            let skin = config.skin_width;
            let def = &body.def;
            let half = Vec3::Y * def.capsule_height() * 0.5;
            let filter = SpatialQueryFilter::from_mask(def.layers.filters)
                .with_excluded_entities(ignored(entity, body.holder, ignore));
            let start = transform.translation + half;
            let mut grounded = state.grounded;
            let was_grounded = grounded;

            motion.pause = (motion.pause - dt).max(0.0);
            motion.wish.tick(dt);
            if intent.jump {
                motion.wish.press();
            }

            // what the ground under the feet does
            let mut carried = Vec3::ZERO;
            if grounded && let Some(carry) = carry {
                carried = carry.velocity;
                motion.yaw += carry.turn * dt;
            } else if grounded && let Some(ground) = state.ground_entity {
                let ground = holders.get(ground).map_or(ground, |holder| holder.body);
                if let Ok((place, linear, angular)) = platforms.get(ground) {
                    let feet = transform.translation;
                    carried = linear.0 + angular.0.cross(feet - place.0);
                    motion.yaw += angular.0.y * dt;
                }
            }

            if let Some(fling) = fling {
                motion.horizontal += Vec3::new(fling.0.x, 0.0, fling.0.z);
                motion.vertical = motion.vertical.max(0.0) + fling.0.y;
                if grounded {
                    motion.horizontal += Vec3::new(carried.x, 0.0, carried.z);
                    carried = Vec3::ZERO;
                }
                grounded = false;
                motion.pause = PROBE_PAUSE;
                commands.entity(entity).remove::<Fling>();
            }

            motion.horizontal = horizontal(
                def,
                motion.horizontal,
                intent.direction,
                intent.sprint,
                grounded,
                dt,
            );

            let mut jumped = false;
            if def.jump_height > 0.0 && motion.wish.take(grounded, state.air_time) {
                motion.vertical = jump_velocity(def, pull) + carried.y.max(0.0);
                motion.horizontal += Vec3::new(carried.x, 0.0, carried.z);
                carried = Vec3::ZERO;
                grounded = false;
                jumped = true;
                motion.pause = PROBE_PAUSE;
                // no second jump out of the time a late one is allowed in
                state.air_time = COYOTE_TIME;
                if !quiet {
                    commands.trigger(Jumped { entity });
                }
            }

            let velocity = if grounded {
                motion.vertical = 0.0;
                along_ground(motion.horizontal, state.ground_normal) + carried
            } else {
                let (next, mean) = vertical(def, motion.vertical, pull, dt);
                motion.vertical = next;
                motion.horizontal + Vec3::Y * mean
            };
            let fall = motion.vertical;

            // the move itself: steep ground is a wall that can be slid down
            let wish = motion.horizontal;
            let mut legs = motion.horizontal;
            let mut rise = motion.vertical;
            let mut steep = false;
            let step = Duration::from_secs_f32(dt);
            let out = slide.move_and_slide(
                &body.shape,
                start,
                Quat::IDENTITY,
                velocity,
                step,
                &config,
                &filter,
                |hit| {
                    let normal = **hit.normal;
                    if def.push_force > 0.0 && !quiet {
                        let push = velocity.normalize_or_zero() * def.push_force * dt;
                        pushes.0.push((hit.entity, push, hit.point));
                    }
                    if normal.y < -0.1 {
                        rise = rise.min(0.0);
                    }
                    if !walkable(normal, def.max_slope) {
                        let flat = Vec3::new(normal.x, 0.0, normal.z).normalize_or_zero();
                        if normal.y > 0.0 {
                            steep = true;
                            let into = hit.velocity.dot(flat);
                            if into < 0.0 {
                                *hit.velocity -= flat * into;
                            }
                        }
                        let into = legs.dot(flat);
                        if into < 0.0 {
                            legs -= flat * into;
                        }
                    }
                    MoveAndSlideHitResponse::Accept
                },
            );
            motion.horizontal = legs;
            motion.vertical = rise;
            if steep && !grounded && motion.vertical < 0.0 {
                motion.vertical = out.projected_velocity.y.min(0.0);
            }
            let mut centre = out.position;

            // a ledge in the way that is low enough is walked onto
            let ahead = Vec3::new(wish.x, 0.0, wish.z);
            let wanted = ahead.length() * dt;
            let heading = ahead.normalize_or_zero();
            let made = (centre - start - carried * dt).dot(heading);
            if was_grounded && grounded && def.step_height > 0.0 && should_step(wanted, made) {
                let up = Vec3::Y * def.step_height;
                let free = slide
                    .cast_move(&body.shape, start, Quat::IDENTITY, up, skin, &filter)
                    .map_or(def.step_height, |hit| hit.distance);
                if free > 0.02 {
                    let raised = start + Vec3::Y * free;
                    let over = slide.move_and_slide(
                        &body.shape,
                        raised,
                        Quat::IDENTITY,
                        ahead + carried,
                        step,
                        &config,
                        &filter,
                        |_| MoveAndSlideHitResponse::Accept,
                    );
                    let down = Vec3::NEG_Y * (free + skin);
                    let landing = slide.cast_move(
                        &body.shape,
                        over.position,
                        Quat::IDENTITY,
                        down,
                        skin,
                        &filter,
                    );
                    if let Some(hit) = landing {
                        let stepped = over.position - Vec3::Y * hit.distance;
                        let ground = face_normal(slide, hit.point1, stepped, &filter);
                        let further = (stepped - start - carried * dt).dot(heading) > made + 1e-3;
                        if further && ground.is_some_and(|normal| walkable(normal, def.max_slope)) {
                            centre = stepped;
                            motion.horizontal = wish;
                        }
                    }
                }
            }

            // look for the ground and stay on it going down
            let mut found = None;
            if motion.pause <= 0.0 && motion.vertical <= 0.0 {
                let reach = if was_grounded && !jumped {
                    def.step_height + TOUCH
                } else {
                    TOUCH
                };
                let down = Vec3::NEG_Y * reach;
                if let Some(hit) =
                    slide.cast_move(&body.shape, centre, Quat::IDENTITY, down, skin, &filter)
                {
                    let near = hit.distance <= TOUCH || (was_grounded && grounded);
                    let normal = if walkable(hit.normal1, def.max_slope) {
                        Some(hit.normal1)
                    } else {
                        face_normal(slide, hit.point1, centre, &filter)
                            .filter(|normal| walkable(*normal, def.max_slope))
                    };
                    if let Some(normal) = normal.filter(|_| near) {
                        centre.y -= hit.distance;
                        found = Some((normal, hit.entity));
                    }
                }
            }
            match found {
                Some((normal, ground)) => {
                    if !was_grounded {
                        if !quiet {
                            commands.trigger(Landed {
                                entity,
                                speed: -fall.min(0.0),
                            });
                        }
                        // what it lands on carries it from now on
                        motion.platform = Vec3::ZERO;
                    }
                    grounded = true;
                    state.ground_normal = normal;
                    state.ground_entity = Some(ground);
                    state.air_time = 0.0;
                    motion.vertical = 0.0;
                    motion.platform = carried;
                }
                None => {
                    if was_grounded && grounded {
                        // walked off: what carried it gives it a last push
                        motion.horizontal += Vec3::new(carried.x, 0.0, carried.z);
                        motion.vertical = carried.y.max(0.0);
                    }
                    grounded = false;
                    state.ground_normal = Vec3::Y;
                    state.ground_entity = None;
                    if !jumped {
                        state.air_time += dt;
                    }
                }
            }
            state.grounded = grounded;

            // facing
            let owned = def.turn_speed > 0.0 || intent.face.is_some();
            if !owned {
                let (yaw, pitch, roll) = transform.rotation.to_euler(EulerRot::YXZ);
                let turned = motion.yaw - state.yaw;
                motion.yaw = yaw + turned;
                if turned != 0.0 {
                    transform.rotation = Quat::from_euler(EulerRot::YXZ, motion.yaw, pitch, roll);
                }
            } else {
                let towards = match intent.face {
                    Some(face) => yaw_towards(face),
                    None => (motion.horizontal.length() > 0.1)
                        .then(|| yaw_towards(motion.horizontal))
                        .flatten(),
                };
                if let Some(target) = towards {
                    let step = match def.turn_speed {
                        speed if speed > 0.0 => speed.to_radians() * dt,
                        _ => std::f32::consts::TAU,
                    };
                    motion.yaw = turn(motion.yaw, target, step);
                }
                transform.rotation = Quat::from_rotation_y(motion.yaw);
            }
            state.yaw = motion.yaw;

            let feet = centre - half;
            state.velocity = (feet - transform.translation) / dt;
            transform.translation = feet;
            true
        }
    }

    /// Hands the pushes of the tick to the dynamic bodies that were hit.
    fn push(
        mut pushes: ResMut<Pushes>,
        holders: Query<&ColliderOf>,
        mut bodies: Query<(&RigidBody, Forces)>,
    ) {
        for (entity, impulse, point) in pushes.0.drain(..) {
            let body = holders.get(entity).map_or(entity, |holder| holder.body);
            if let Ok((kind, mut forces)) = bodies.get_mut(body)
                && kind.is_dynamic()
            {
                forces.apply_linear_impulse_at_point(impulse, point);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAVITY: f32 = 9.81;

    fn def() -> CharacterControllerDef {
        CharacterControllerDef::default()
    }

    /// The highest point of a jump at this frame rate.
    fn peak(def: &CharacterControllerDef, rate: f32) -> f32 {
        let dt = 1.0 / rate;
        let (mut speed, mut height, mut top) = (jump_velocity(def, GRAVITY), 0.0, 0.0_f32);
        while height >= 0.0 {
            let (next, mean) = vertical(def, speed, GRAVITY, dt);
            height += mean * dt;
            speed = next;
            top = top.max(height);
        }
        top
    }

    #[test]
    fn speed_approaches_the_target() {
        let def = def();
        let mut speed = Vec3::ZERO;
        let mut before = 0.0;
        // half the time to full speed is half the speed
        for _ in 0..4 {
            speed = horizontal(&def, speed, Vec3::X, false, true, 0.01);
            assert!(speed.x > before);
            before = speed.x;
        }
        assert!((speed.x - def.speed * 0.5).abs() < 1e-3);
        for _ in 0..20 {
            speed = horizontal(&def, speed, Vec3::X, false, true, 0.01);
        }
        assert_eq!(speed, Vec3::X * def.speed);
        // a direction longer than one is no faster, sprinting is
        assert_eq!(
            horizontal(&def, speed, Vec3::X * 3.0, false, true, 1.0).x,
            def.speed
        );
        assert_eq!(
            horizontal(&def, speed, Vec3::X, true, true, 1.0).x,
            def.sprint_speed
        );
        // and letting go stops it
        assert_eq!(
            horizontal(&def, speed, Vec3::ZERO, false, true, 1.0),
            Vec3::ZERO
        );
    }

    #[test]
    fn air_control_is_weaker() {
        let def = def();
        let ground = horizontal(&def, Vec3::ZERO, Vec3::X, false, true, 0.01).x;
        let air = horizontal(&def, Vec3::ZERO, Vec3::X, false, false, 0.01).x;
        assert!((air - ground * def.air_control).abs() < 1e-4);
    }

    #[test]
    fn jump_velocity_reaches_the_height() {
        for height in [0.5, 1.2, 3.0] {
            let def = CharacterControllerDef {
                jump_height: height,
                ..def()
            };
            for rate in [30.0, 60.0, 144.0] {
                let top = peak(&def, rate);
                assert!(
                    (top - height).abs() < height * 0.02,
                    "{height} at {rate}: {top}"
                );
            }
        }
        assert_eq!(
            jump_velocity(
                &CharacterControllerDef {
                    jump_height: 0.0,
                    ..def()
                },
                GRAVITY
            ),
            0.0
        );
    }

    #[test]
    fn coyote_time_allows_a_late_jump() {
        assert!(may_jump(true, 0.0));
        assert!(may_jump(false, COYOTE_TIME * 0.5));
        assert!(!may_jump(false, COYOTE_TIME));
        let mut wish = JumpWish::default();
        wish.press();
        assert!(wish.take(false, 0.05));
        // the wish is spent
        assert!(!wish.take(true, 0.0));
    }

    #[test]
    fn a_buffered_jump_fires_on_landing() {
        let mut wish = JumpWish::default();
        wish.press();
        wish.tick(JUMP_BUFFER * 0.5);
        assert!(!wish.take(false, 1.0));
        assert!(wish.take(true, 0.0));
        // one asked for too early is forgotten
        wish.press();
        wish.tick(JUMP_BUFFER + 0.01);
        assert!(!wish.take(true, 0.0));
    }

    #[test]
    fn falling_is_faster_than_rising() {
        let def = def();
        let (rising, _) = vertical(&def, 5.0, GRAVITY, 0.1);
        let (falling, _) = vertical(&def, -5.0, GRAVITY, 0.1);
        assert!(((-5.0 - falling) / (5.0 - rising) - FALL_FACTOR).abs() < 1e-4);
        assert_eq!(vertical(&def, -MAX_FALL, GRAVITY, 1.0).0, -MAX_FALL);
    }

    #[test]
    fn steep_ground_is_not_walkable() {
        let slope = |degrees: f32| Quat::from_rotation_z(degrees.to_radians()) * Vec3::Y;
        assert!(walkable(Vec3::Y, 45.0));
        assert!(walkable(slope(30.0), 45.0));
        assert!(walkable(slope(45.0), 45.0));
        assert!(!walkable(slope(50.0), 45.0));
        assert!(!walkable(Vec3::X, 45.0));
        assert!(!walkable(Vec3::NEG_Y, 45.0));
    }

    #[test]
    fn a_blocked_move_tries_a_step() {
        assert!(should_step(0.1, 0.0));
        assert!(should_step(0.1, 0.05));
        assert!(!should_step(0.1, 0.09));
        assert!(!should_step(0.0, 0.0));
    }

    #[test]
    fn walking_follows_the_ground() {
        let normal = Quat::from_rotation_z(30f32.to_radians()) * Vec3::Y;
        let speed = along_ground(Vec3::X * 4.0, normal);
        assert!(speed.dot(normal).abs() < 1e-4);
        assert!((speed.length() - 4.0).abs() < 1e-4);
        assert!(speed.y > 0.0);
        assert_eq!(along_ground(Vec3::X, Vec3::Y), Vec3::X);
    }

    #[test]
    fn turning_takes_the_short_way() {
        let forward = yaw_towards(Vec3::NEG_Z).unwrap();
        assert!(forward.abs() < 1e-6);
        assert!((yaw_towards(Vec3::NEG_X).unwrap() - 90f32.to_radians()).abs() < 1e-5);
        assert_eq!(yaw_towards(Vec3::Y), None);
        let turned = turn(170f32.to_radians(), -170f32.to_radians(), 0.1);
        assert!((turned - (170f32.to_radians() + 0.1)).abs() < 1e-5);
        assert!((turn(0.0, 0.05, 0.1) - 0.05).abs() < 1e-6);
    }
}
