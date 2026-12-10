//! Characters that move at once for who steers them.
//!
//! The server puts [`NetCharacter`] on a body with a `CharacterController`.
//! The client that owns it steps its copy right away from its `MoveIntent`
//! and `WeaponIntent`, sends what it did, and the server does the same steps
//! in the same order. When the server ends up somewhere else the client goes
//! there and does again what the server has not seen yet.
//!
//! Everybody else is shown a little in the past, see `replicate_smooth`. A
//! shot is decided by the server with the targets where the shooter saw them.
//!
//! Two characters bump into each other the same way: each one steps through
//! the others and is then pushed out of them where its owner saw them. The
//! server does the same with the places it had at that moment, so the
//! prediction holds when players walk into each other. One with a larger
//! `push_force` is not stopped by the others: it walks on and they are
//! pushed out of it in their own steps, where their owners saw it.
//!
//! Who stands on something that moves and has a [`NetId`] is predicted where
//! it stands on it: the client sees the floor a little in the past, so it
//! carries its player along with the floor it shows, and the server says
//! where on the floor the player is. Both agree as long as the floor keeps
//! its speed.

use std::collections::VecDeque;

use avian3d::interpolation::{NoTranslationEasing, TransformEasingSystems};
use avian3d::prelude::{AngularVelocity, LinearVelocity};
use bevy::prelude::*;
use mge_runtime::combat::{DamageElsewhere, Loadout, Rewind, WeaponIntent, WeaponState};
use mge_runtime::controller::{
    Carry, CharacterController, CharacterSim, CharacterSnapshot, CharacterState, CharacterTick,
    Led, MoveIntent, Puppet, has_physics,
};
use mge_runtime::format::CharacterControllerDef;
use serde::{Deserialize, Serialize};

use crate::messages::{Delivery, FromClient, NetMessageExt, ToServer};
use crate::replicate::ReplicateExt;
use crate::{
    Clock, HOST, NetClient, NetConfig, NetEntities, NetId, NetOwner, NetServer, NetSet, NetTick,
    NetView, Predicted,
};

/// Inputs sent again with every new one, a lost packet costs nothing then.
const RESENT: usize = 4;
/// Inputs a server keeps for one character.
const QUEUE: usize = 16;
/// Fixed steps without an input after which a character goes on by itself.
const IDLE: u32 = 16;
/// Steps a character may catch up after its inputs came late.
const CREDIT: u32 = 8;
/// How far a prediction may be off before it is corrected.
const TOLERANCE: f32 = 0.02;
/// Steps a client remembers, 4 seconds.
const TRAIL: usize = 256;
/// Seconds in which most of a correction is worked off on the screen.
const EASE: f32 = 0.1;
/// A correction further than this is shown at once, it is no slip then.
const SNAP: f32 = 2.0;

/// How far from its body a client may say it shoots from.
const ARM: f32 = 4.0;
/// Seconds a client may say it saw the others ago: enough for a slow
/// connection, further back it could choose a moment that suits it.
const LOOK_BACK: f32 = 1.0;

/// Makes the server step this character from what its owner sends, and the
/// owner predict it. Without a [`NetOwner`], or owned by the host, it is
/// stepped from its own `MoveIntent` like any other.
#[derive(Component, Debug, Clone, Copy, Default)]
#[require(CharacterSync, Puppet, Inbox, Rewind)]
pub struct NetCharacter;

/// What the server says about a character: where it is after which input.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CharacterSync {
    /// The number of the last input that is in the state, 0 for none.
    pub input: u32,
    pub state: CharacterSnapshot,
    /// What it stands on when that has a [`NetId`], and where on it.
    /// Everything a map places has one, a game spawns a moving floor with
    /// `NetSpawn`. A floor without one is predicted as the physics of the
    /// client has it, which holds only while it moves the same there.
    pub ground: Option<Footing>,
    /// The weapon in its hand after the input, none without one.
    pub rounds: Option<Rounds>,
}

/// Where the weapon in the hand of a character is in its cycle.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rounds {
    /// Shots left in the magazine.
    pub ammo: u32,
    /// Seconds until the reload is done.
    pub reloading: f32,
}

impl Rounds {
    fn of(state: &WeaponState) -> Self {
        Self {
            ammo: state.ammo,
            reloading: state.reloading,
        }
    }
}

/// The weapon a character holds: itself, or the active one of its loadout.
fn held(entity: Entity, loadouts: &Query<&Loadout>) -> Entity {
    (loadouts.get(entity).ok())
        .and_then(Loadout::weapon)
        .unwrap_or(entity)
}

/// Where on a floor of the network a character stands.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Footing {
    pub floor: NetId,
    /// The feet, in the space of the floor.
    pub at: Vec3,
    /// The turn about up against the floor's.
    pub yaw: f32,
}

/// Where a floor is and how it is turned.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pose {
    at: Vec3,
    turn: Quat,
}

impl Pose {
    fn inside(&self, world: Vec3) -> Vec3 {
        self.turn.inverse() * (world - self.at)
    }

    fn outside(&self, local: Vec3) -> Vec3 {
        self.at + self.turn * local
    }

    fn yaw(&self) -> f32 {
        self.turn.to_euler(EulerRot::YXZ).0
    }

    /// Where the snapshot is on this floor.
    fn footing(&self, floor: NetId, state: &CharacterSnapshot) -> Footing {
        Footing {
            floor,
            at: self.inside(state.position),
            yaw: state.yaw - self.yaw(),
        }
    }

    /// The snapshot put where the footing says on this floor.
    fn place(&self, footing: &Footing, mut state: CharacterSnapshot) -> CharacterSnapshot {
        state.position = self.outside(footing.at);
        state.yaw = footing.yaw + self.yaw();
        state
    }

    /// What going from `self` to `now` does to feet at `feet` in `dt`.
    fn carry(&self, now: &Pose, feet: Vec3, dt: f32) -> Carry {
        let moved = now.outside(self.inside(feet));
        let turned = (now.yaw() - self.yaw() + std::f32::consts::PI)
            .rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        Carry {
            velocity: (moved - feet) / dt,
            turn: turned / dt,
        }
    }
}

/// One fixed step of what a player wants.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CharacterInput {
    pub direction: Vec3,
    pub sprint: bool,
    pub jump: bool,
    pub face: Option<Vec3>,
    pub fire: bool,
    pub reload: bool,
    /// Where a shot starts.
    pub origin: Vec3,
    /// Where it goes.
    pub aim: Vec3,
    /// The server tick the client showed everybody else at.
    pub view: f32,
}

impl CharacterInput {
    fn of(walk: &MoveIntent, weapon: Option<&WeaponIntent>) -> Self {
        let weapon = weapon.copied().unwrap_or_default();
        Self {
            direction: walk.direction,
            sprint: walk.sprint,
            jump: walk.jump,
            face: walk.face,
            fire: weapon.fire,
            reload: weapon.reload,
            origin: weapon.origin,
            aim: weapon.direction,
            view: 0.0,
        }
    }

    fn walk(&self) -> MoveIntent {
        MoveIntent {
            direction: self.direction,
            sprint: self.sprint,
            jump: self.jump,
            face: self.face,
        }
    }

    /// Without numbers a body cannot be moved by.
    fn checked(mut self) -> Self {
        let sound = |value: Vec3| if value.is_finite() { value } else { Vec3::ZERO };
        self.direction = sound(self.direction).clamp_length_max(1.0);
        self.face = self.face.filter(|face| face.is_finite());
        self.origin = sound(self.origin);
        self.aim = sound(self.aim);
        self.view = if self.view.is_finite() {
            self.view.max(0.0)
        } else {
            0.0
        };
        self
    }
}

/// The newest inputs of a client.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct InputPacket {
    /// The number of the first input.
    first: u32,
    inputs: Vec<CharacterInput>,
}

/// What a server still has to do for a character.
#[derive(Component, Debug, Default)]
pub(crate) struct Inbox {
    queue: VecDeque<(u32, CharacterInput, f32)>,
    /// The newest number that was put in the queue.
    taken: u32,
    /// The newest number the body was stepped with.
    applied: u32,
    idle: u32,
    credit: u32,
}

/// How the prediction of this client does.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct Prediction {
    /// How often the server put the character somewhere else.
    pub corrections: u32,
    /// How far off the last correction was, in metres.
    pub error: f32,
    /// Inputs the server has not answered yet.
    pub pending: u32,
    /// How often the server counted the shots of the weapon otherwise.
    pub rounds: u32,
}

/// Where the own character is shown: between its last two steps, and off by
/// what a correction moved it, which melts away.
#[derive(Component, Debug, Default)]
pub(crate) struct Shown {
    from: Vec3,
    to: Vec3,
    off: Vec3,
    ready: bool,
}

/// What a client did since the server last answered.
#[derive(Component, Debug, Default)]
pub(crate) struct Trail {
    next: u32,
    steps: VecDeque<Step>,
    seen: Option<CharacterSync>,
    /// The answer whose weapon was compared last.
    counted: Option<u32>,
}

#[derive(Debug, Clone)]
struct Step {
    number: u32,
    input: CharacterInput,
    after: CharacterSnapshot,
    /// The floor of the network it stood on after the step, where it was shown.
    floor: Option<(Entity, Pose)>,
    /// How the floor it stood on moved in the step, from where to where.
    carried: Option<(Pose, Pose)>,
    /// Where the others were shown in this step.
    others: Vec<(Vec3, CharacterControllerDef)>,
    /// The weapon after the step.
    rounds: Option<Rounds>,
    /// The shots of the weapon after the step.
    shots: u32,
}

/// How far `me` at `at` has to go to be out of `other` at `there`, none when
/// they do not touch or do not collide.
pub fn apart(
    me: &CharacterControllerDef,
    at: Vec3,
    other: &CharacterControllerDef,
    there: Vec3,
) -> Option<Vec3> {
    if me.layers.filters & other.layers.memberships == 0 {
        return None;
    }
    let overlap = at.y < there.y + other.capsule_height() && there.y < at.y + me.capsule_height();
    let flat = Vec3::new(at.x - there.x, 0.0, at.z - there.z);
    let (distance, least) = (flat.length(), me.radius + other.radius);
    if !overlap || distance >= least {
        return None;
    }
    // right on top of each other: any way out, but the same everywhere
    let away = if distance > 1e-4 {
        flat / distance
    } else {
        Vec3::X
    };
    Some(away * (least - distance))
}

/// The floor of the network under a character and where the physics has it.
fn floor_of(sim: &CharacterSim, ids: &Query<&NetId>, entity: Entity) -> Option<(Entity, Pose)> {
    let floor = sim.ground(entity).filter(|floor| ids.contains(*floor))?;
    let (at, turn) = sim.pose(floor)?;
    Some((floor, Pose { at, turn }))
}

/// One step of a character among others, which it goes through and is then
/// pushed out of.
fn step_among(
    sim: &mut CharacterSim,
    entity: Entity,
    me: &CharacterControllerDef,
    intent: MoveIntent,
    dt: f32,
    quiet: bool,
    ignore: &[Entity],
    others: &[(Vec3, CharacterControllerDef)],
) {
    step_on(sim, entity, me, intent, dt, quiet, ignore, others, None);
}

/// [`step_among`] where what the floor does to the feet is given.
#[allow(clippy::too_many_arguments)]
fn step_on(
    sim: &mut CharacterSim,
    entity: Entity,
    me: &CharacterControllerDef,
    intent: MoveIntent,
    dt: f32,
    quiet: bool,
    ignore: &[Entity],
    others: &[(Vec3, CharacterControllerDef)],
    carried: Option<(Pose, Pose)>,
) {
    let carry = carried.and_then(|(from, to)| {
        let feet = sim.snapshot(entity)?.position;
        Some(from.carry(&to, feet, dt))
    });
    sim.step_carried(entity, intent, dt, quiet, ignore, carry);
    for (there, other) in others {
        // who pushes harder walks on, the other one gives way in its own step
        if me.push_force > other.push_force {
            continue;
        }
        let Some(at) = sim.snapshot(entity).map(|now| now.position) else {
            return;
        };
        if let Some(by) = apart(me, at, other, *there) {
            // never further than both run in a step: who is deep inside the
            // other comes out over a few steps and gains no speed by it
            let most = (me.sprint_speed + other.sprint_speed) * dt;
            sim.shove(entity, by.clamp_length_max(most), ignore);
        }
    }
}

/// Where the characters were at the last ticks of the server.
#[derive(Resource, Debug, Default)]
pub(crate) struct Past {
    ticks: VecDeque<(u32, Vec<(Entity, Vec3)>)>,
}

impl Past {
    fn place(&self, index: usize, entity: Entity) -> Option<Vec3> {
        let (_, places) = self.ticks.get(index)?;
        let found = places.iter().find(|(other, _)| *other == entity);
        found.map(|(_, place)| *place)
    }

    /// Where `entity` was at a tick, between two ticks in between.
    fn at(&self, entity: Entity, tick: f32) -> Option<Vec3> {
        let later = self.ticks.iter().position(|(at, _)| *at as f32 >= tick);
        let Some(later) = later else {
            return self.place(self.ticks.len().checked_sub(1)?, entity);
        };
        let to = self.place(later, entity)?;
        let Some(from) = later.checked_sub(1).and_then(|i| self.place(i, entity)) else {
            return Some(to);
        };
        let (before, after) = (self.ticks[later - 1].0 as f32, self.ticks[later].0 as f32);
        let share = (tick - before) / (after - before).max(f32::EPSILON);
        Some(from.lerp(to, share.clamp(0.0, 1.0)))
    }
}

pub(crate) fn plugin(app: &mut App) {
    let server = resource_exists::<NetServer>;
    let client = only_client;
    app.init_resource::<Prediction>()
        .init_resource::<Past>()
        .replicate::<CharacterSync>()
        .client_message::<InputPacket>(Delivery::Loose)
        .add_systems(
            PreUpdate,
            (
                intake.run_if(server),
                (adopt, mirror).chain().run_if(client),
                whose_damage,
            )
                .after(NetSet::Receive),
        )
        .add_systems(
            FixedUpdate,
            (drive.run_if(server), predict.run_if(client))
                .run_if(has_physics)
                .before(CharacterTick),
        )
        .add_systems(
            RunFixedMainLoop,
            (
                unshow.in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop),
                show.in_set(TransformEasingSystems::Ease),
            )
                .run_if(client),
        )
        .add_systems(
            FixedPostUpdate,
            (
                count_rounds.run_if(server),
                (note_rounds, correct_rounds).chain().run_if(client),
            )
                .run_if(has_physics),
        )
        .add_systems(
            PostUpdate,
            remember
                .in_set(NetSet::Collect)
                .run_if(server)
                .run_if(|clock: Res<Clock>| clock.due),
        );
}

/// Server: the weapons after they fired with the inputs of this step.
fn count_rounds(
    mut characters: Query<(Entity, &mut CharacterSync), With<NetCharacter>>,
    loadouts: Query<&Loadout>,
    weapons: Query<&WeaponState>,
) {
    for (entity, mut sync) in &mut characters {
        let rounds = weapons.get(held(entity, &loadouts)).ok().map(Rounds::of);
        if sync.rounds != rounds {
            sync.rounds = rounds;
        }
    }
}

/// Client: what its own weapon did in the step it just predicted.
fn note_rounds(
    mut own: Query<(Entity, &mut Trail), With<Predicted>>,
    loadouts: Query<&Loadout>,
    weapons: Query<&WeaponState>,
) {
    for (entity, mut trail) in &mut own {
        let state = weapons.get(held(entity, &loadouts)).ok();
        let next = trail.next;
        if let Some(step) = trail.steps.back_mut()
            && step.number == next
        {
            step.rounds = state.map(Rounds::of);
            step.shots = state.map_or(0, |state| state.shots);
        }
    }
}

/// Client: where the server counted otherwise its count is taken, less the
/// shots it has not seen yet. A reload the server runs goes on for the steps
/// it has not seen, one the client began in them stays.
fn correct_rounds(
    time: Res<Time<Fixed>>,
    mut own: Query<(Entity, &CharacterSync, &mut Trail), With<Predicted>>,
    loadouts: Query<&Loadout>,
    mut weapons: Query<&mut WeaponState>,
    mut stats: ResMut<Prediction>,
) {
    for (entity, sync, mut trail) in &mut own {
        let Some(said) = sync.rounds else {
            continue;
        };
        if trail.counted == Some(sync.input) {
            continue;
        }
        trail.counted = Some(sync.input);
        let Some(step) = (trail.steps.iter()).find(|step| step.number == sync.input) else {
            continue;
        };
        let Some(ours) = step.rounds else {
            continue;
        };
        // a step apart is not worth putting right
        let tick = time.timestep().as_secs_f32();
        if ours.ammo == said.ammo && (ours.reloading - said.reloading).abs() <= tick * 1.5 {
            continue;
        }
        let Ok(mut state) = weapons.get_mut(held(entity, &loadouts)) else {
            continue;
        };
        let unseen = state.shots.wrapping_sub(step.shots);
        let since = (trail.next - sync.input) as f32 * tick;
        state.ammo = said.ammo.saturating_sub(unseen);
        state.reloading = match said.reloading > 0.0 {
            true => (said.reloading - since).max(0.0),
            false if ours.reloading > 0.0 => 0.0,
            false => state.reloading,
        };
        // what the steps after it counted is not known any more, the steps
        // from now on are compared again
        for later in trail
            .steps
            .iter_mut()
            .filter(|later| later.number > sync.input)
        {
            later.rounds = None;
        }
        stats.rounds += 1;
    }
}

/// Client: the own character between its last two steps, the rest of a
/// correction on top. After the fixed steps of a frame, like the easing of
/// the physics.
fn show(time: Res<Time<Fixed>>, mut own: Query<(&Shown, &mut Transform), With<Predicted>>) {
    let between = time.overstep_fraction();
    for (shown, mut transform) in &mut own {
        if shown.ready {
            transform.translation = shown.from.lerp(shown.to, between) + shown.off;
        }
    }
}

/// Client: the fixed steps start from where the character is, not from where
/// it was shown.
fn unshow(mut own: Query<(&Shown, &mut Transform), With<Predicted>>) {
    for (shown, mut transform) in &mut own {
        if shown.ready && transform.translation != shown.to {
            transform.translation = shown.to;
        }
    }
}

/// This app is a client and not also the server.
fn only_client(client: Option<Res<NetClient>>, server: Option<Res<NetServer>>) -> bool {
    client.is_some() && server.is_none()
}

/// A client leaves it to the server who is hurt.
fn whose_damage(
    client: Option<Res<NetClient>>,
    server: Option<Res<NetServer>>,
    mut ours: Local<bool>,
    mut commands: Commands,
) {
    let wanted = client.is_some() && server.is_none();
    if wanted && !*ours {
        commands.insert_resource(DamageElsewhere);
    } else if !wanted && *ours {
        commands.remove_resource::<DamageElsewhere>();
    }
    *ours = wanted;
}

fn intake(
    mut packets: MessageReader<FromClient<InputPacket>>,
    mut inboxes: Query<(&NetOwner, &mut Inbox)>,
) {
    for packet in packets.read() {
        let InputPacket { first, inputs } = &packet.message;
        for (owner, mut inbox) in &mut inboxes {
            if owner.0 != packet.client {
                continue;
            }
            for (index, input) in inputs.iter().take(RESENT * 2).enumerate() {
                let number = first.wrapping_add(index as u32);
                if number > inbox.taken {
                    inbox.taken = number;
                    let input = input.checked();
                    inbox.queue.push_back((number, input, input.view));
                }
            }
            // somebody sends faster than time passes, or was away for long
            if inbox.queue.len() > QUEUE {
                let over = inbox.queue.len() - QUEUE / 2;
                inbox.queue.drain(..over);
            }
        }
    }
}

type Driven<'a> = (
    Entity,
    Option<&'a NetOwner>,
    &'a mut Inbox,
    &'a mut CharacterSync,
    &'a mut MoveIntent,
    Option<&'a mut WeaponIntent>,
    &'a mut Rewind,
    &'a CharacterController,
);

/// The server steps every character, with what its owner sent.
fn drive(
    time: Res<Time>,
    server: Res<NetServer>,
    tick: Res<NetTick>,
    config: Res<NetConfig>,
    past: Res<Past>,
    mut sim: CharacterSim,
    mut characters: Query<Driven, With<NetCharacter>>,
    ids: Query<&NetId>,
    speeds: Query<(&LinearVelocity, &AngularVelocity)>,
) {
    let dt = time.delta_secs();
    let mut shooters = Vec::new();
    // everybody steps through the others and is pushed out of them after
    let bodies: Vec<(Entity, Entity, CharacterControllerDef)> = (characters.iter())
        .filter_map(|(entity, .., controller)| {
            Some((entity, sim.collider(entity)?, controller.def))
        })
        .collect();
    let colliders: Vec<Entity> = bodies.iter().map(|(_, collider, _)| *collider).collect();
    let now = tick.0 as f32;
    let oldest = now - LOOK_BACK / config.step();
    for (entity, owner, mut inbox, mut sync, mut walk, mut weapon, mut rewind, controller) in
        &mut characters
    {
        let me = controller.def;
        let others = |view: f32, sim: &CharacterSim| -> Vec<(Vec3, CharacterControllerDef)> {
            (bodies.iter())
                .filter(|(other, ..)| *other != entity)
                .filter_map(|(other, _, def)| {
                    let there = match view >= now {
                        true => sim.snapshot(*other)?.position,
                        false => past.at(*other, view)?,
                    };
                    Some((there, *def))
                })
                .collect()
        };
        let Some(before) = sim.snapshot(entity) else {
            continue;
        };
        if !rewind.offsets.is_empty() {
            rewind.offsets.clear();
        }
        let own = owner.is_none_or(|owner| owner.0 == HOST && server.has_host());
        if own {
            let intent = *walk;
            if walk.jump {
                walk.jump = false;
            }
            let around = others(now, &sim);
            step_among(
                &mut sim, entity, &me, intent, dt, false, &colliders, &around,
            );
        } else {
            inbox.credit = (inbox.credit + 1).min(CREDIT);
            let mut stepped = false;
            // one a step, a second one to catch up when they pile up
            for _ in 0..2 {
                if inbox.credit == 0 || (stepped && inbox.queue.len() < 2) {
                    break;
                }
                let Some((number, input, view)) = inbox.queue.pop_front() else {
                    break;
                };
                inbox.credit -= 1;
                inbox.applied = number;
                stepped = true;
                let intent = input.walk();
                let around = others(view.clamp(oldest, now), &sim);
                step_among(
                    &mut sim, entity, &me, intent, dt, false, &colliders, &around,
                );
                let shown = MoveIntent {
                    jump: false,
                    ..intent
                };
                if *walk != shown {
                    *walk = shown;
                }
                if let Some(weapon) = weapon.as_mut() {
                    let reach = (input.origin - before.position).clamp_length_max(ARM);
                    let next = WeaponIntent {
                        fire: input.fire,
                        // asked once, it stays until the weapon took it
                        reload: input.reload || weapon.reload,
                        origin: before.position + reach,
                        direction: input.aim,
                    };
                    if **weapon != next {
                        **weapon = next;
                    }
                }
                if input.fire {
                    shooters.push((entity, view));
                }
            }
            if stepped {
                inbox.idle = 0;
            } else {
                inbox.idle += 1;
                // nothing comes any more: it must not hang in the air
                if inbox.idle > IDLE {
                    inbox.credit = inbox.credit.saturating_sub(1);
                    let still = MoveIntent::default();
                    let around = others(now, &sim);
                    step_among(&mut sim, entity, &me, still, dt, false, &colliders, &around);
                    if *walk != still {
                        *walk = still;
                    }
                    if let Some(weapon) = weapon.as_mut()
                        && weapon.fire
                    {
                        weapon.fire = false;
                    }
                }
            }
        }
        let state = sim.snapshot(entity).unwrap_or(before);
        // on a floor where it is after the physics moved the floor too
        let ground = floor_of(&sim, &ids, entity).and_then(|(floor, pose)| {
            let (linear, angular) = speeds.get(floor).ok()?;
            let next = Pose {
                at: pose.at + linear.0 * dt,
                turn: Quat::from_scaled_axis(angular.0 * dt) * pose.turn,
            };
            Some(next.footing(*ids.get(floor).ok()?, &state))
        });
        let next = CharacterSync {
            input: inbox.applied,
            state,
            ground,
            rounds: sync.rounds,
        };
        if *sync != next {
            *sync = next;
        }
    }
    if shooters.is_empty() {
        return;
    }
    // who shoots hits the others where it saw them
    let places: Vec<(Entity, Vec3)> = (characters.iter())
        .filter_map(|(entity, ..)| Some((entity, sim.snapshot(entity)?.position)))
        .collect();
    for (shooter, view) in shooters {
        let Ok((.., mut rewind, _)) = characters.get_mut(shooter) else {
            continue;
        };
        let view = view.clamp(oldest, now);
        for (target, place) in &places {
            if *target == shooter {
                continue;
            }
            let Some(was) = past.at(*target, view) else {
                continue;
            };
            let offset = was - *place;
            if offset.length_squared() > 1e-6 {
                rewind.offsets.push((*target, offset));
            }
        }
    }
}

/// Keeps where the characters are at this tick, for a second.
fn remember(
    config: Res<NetConfig>,
    tick: Res<NetTick>,
    mut past: ResMut<Past>,
    characters: Query<(Entity, &Transform), With<NetCharacter>>,
) {
    let places = (characters.iter())
        .map(|(entity, transform)| (entity, transform.translation))
        .collect();
    past.ticks.push_back((tick.0, places));
    let kept = (config.rate.clamp(1.0, 240.0).ceil() as usize).max(8);
    while past.ticks.len() > kept {
        past.ticks.pop_front();
    }
}

/// A client steps no character by itself: its own is predicted, the others
/// are put where the server had them.
fn adopt(
    client: Res<NetClient>,
    fresh: Query<(Entity, Option<&NetOwner>), (With<CharacterSync>, Without<Puppet>)>,
    led: Query<(Entity, &NetOwner), (With<Led>, Changed<NetOwner>)>,
    mut commands: Commands,
) {
    let own = || {
        (
            Puppet,
            Predicted,
            Trail::default(),
            Shown::default(),
            NoTranslationEasing,
        )
    };
    for (entity, owner) in &fresh {
        if owner.is_some_and(|owner| owner.0 == client.id()) {
            commands.entity(entity).insert(own());
        } else {
            commands.entity(entity).insert(Led);
        }
    }
    // who owns it was said later than that it exists
    for (entity, owner) in &led {
        if owner.0 == client.id() {
            commands.entity(entity).remove::<Led>().insert(own());
        }
    }
}

/// What the server says about the others, for who animates them.
fn mirror(
    mut others: Query<
        (&CharacterSync, &mut CharacterState),
        (Changed<CharacterSync>, Without<Predicted>),
    >,
) {
    for (sync, mut state) in &mut others {
        let said = sync.state;
        state.velocity = said.velocity;
        state.grounded = said.grounded;
        state.ground_normal = said.ground_normal;
        state.air_time = said.air_time;
        state.yaw = said.yaw;
    }
}

type Own<'a> = (
    Entity,
    &'a CharacterSync,
    &'a mut Trail,
    &'a mut MoveIntent,
    Option<&'a WeaponIntent>,
    &'a CharacterController,
    &'a mut Shown,
);

/// The client steps its own character and puts right what the server saw
/// differently.
fn predict(
    time: Res<Time>,
    view: Res<NetView>,
    mut sim: CharacterSim,
    mut own: Query<Own, With<Predicted>>,
    shown: Query<(Entity, &CharacterController), (With<CharacterSync>, Without<Predicted>)>,
    ids: Query<&NetId>,
    entities: Res<NetEntities>,
    mut stats: ResMut<Prediction>,
    mut out: MessageWriter<ToServer<InputPacket>>,
) {
    let dt = time.delta_secs();
    // the others where they are shown now, which is where the server looks
    let colliders: Vec<Entity> = (shown.iter())
        .filter_map(|(other, _)| sim.collider(other))
        .collect();
    let others: Vec<(Vec3, CharacterControllerDef)> = (shown.iter())
        .filter_map(|(other, controller)| Some((sim.snapshot(other)?.position, controller.def)))
        .collect();
    for (entity, sync, mut trail, mut walk, weapon, controller, mut shown) in &mut own {
        let Some(start) = sim.snapshot(entity) else {
            continue;
        };
        if !shown.ready {
            shown.ready = true;
            shown.to = start.position;
        }
        shown.off *= (-dt / EASE).exp();
        let me = controller.def;
        if trail.seen != Some(*sync) {
            trail.seen = Some(*sync);
            while (trail.steps.front()).is_some_and(|step| step.number < sync.input) {
                trail.steps.pop_front();
            }
            let known = (trail.steps.front()).filter(|step| step.number == sync.input);
            // on the same floor the server is believed where on it, the floor
            // is where it was shown then
            let said = match (sync.ground, known.and_then(|step| step.floor)) {
                (Some(footing), Some((floor, pose)))
                    if entities.get(footing.floor) == Some(floor) =>
                {
                    pose.place(&footing, sync.state)
                }
                _ => sync.state,
            };
            let known = known.map(|step| step.after);
            let error = known.map_or(f32::INFINITY, |after| after.distance(&said));
            if error > TOLERANCE {
                let wrong = sim.snapshot(entity).map(|now| now.position);
                sim.restore(entity, &said);
                for step in &mut trail.steps {
                    if step.number > sync.input {
                        let intent = step.input.walk();
                        let around = &step.others;
                        step_on(
                            &mut sim,
                            entity,
                            &me,
                            intent,
                            dt,
                            true,
                            &colliders,
                            around,
                            step.carried,
                        );
                    }
                    step.after = sim.snapshot(entity).unwrap_or(step.after);
                }
                // the screen goes there over a few frames
                let right = sim.snapshot(entity).map(|now| now.position);
                if let (Some(wrong), Some(right)) = (wrong, right) {
                    shown.off += wrong - right;
                    if shown.off.length() > SNAP {
                        shown.off = Vec3::ZERO;
                    }
                }
                // before the first answer there is nothing to be wrong about
                if known.is_some() {
                    stats.corrections += 1;
                    stats.error = error;
                }
            }
        }
        trail.next += 1;
        let number = trail.next;
        let input = CharacterInput {
            view: view.shown,
            ..CharacterInput::of(&walk, weapon)
        };
        if walk.jump {
            walk.jump = false;
        }
        let before_step = sim
            .snapshot(entity)
            .map_or(start.position, |now| now.position);
        // the floor it stood on, from where it was shown to where it is now
        let last = trail.steps.back().and_then(|step| step.floor);
        let carried = last.and_then(|(floor, from)| {
            let now = floor_of(&sim, &ids, entity).filter(|(now, _)| *now == floor)?;
            Some((from, now.1))
        });
        step_on(
            &mut sim,
            entity,
            &me,
            input.walk(),
            dt,
            false,
            &colliders,
            &others,
            carried,
        );
        let Some(after) = sim.snapshot(entity) else {
            continue;
        };
        shown.from = before_step;
        shown.to = after.position;
        trail.steps.push_back(Step {
            number,
            input,
            after,
            floor: floor_of(&sim, &ids, entity),
            carried,
            others: others.clone(),
            rounds: None,
            shots: 0,
        });
        if trail.steps.len() > TRAIL {
            trail.steps.pop_front();
        }
        let newest = trail.steps.len().saturating_sub(RESENT);
        let inputs: Vec<CharacterInput> = (trail.steps.iter().skip(newest))
            .map(|step| step.input)
            .collect();
        let pending = number.saturating_sub(sync.input);
        if stats.pending != pending {
            stats.pending = pending;
        }
        out.write(ToServer(InputPacket {
            first: number + 1 - inputs.len() as u32,
            inputs,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_past_is_read_between_its_ticks() {
        let mut world = World::new();
        let (a, b) = (world.spawn_empty().id(), world.spawn_empty().id());
        let mut past = Past::default();
        assert_eq!(past.at(a, 3.0), None);
        for tick in 10..=12 {
            let x = (tick - 10) as f32 * 2.0;
            past.ticks.push_back((tick, vec![(a, Vec3::X * x)]));
        }
        assert_eq!(past.at(a, 11.0), Some(Vec3::X * 2.0));
        assert_eq!(past.at(a, 11.25), Some(Vec3::X * 2.5));
        // not before what is kept and not after it
        assert_eq!(past.at(a, 2.0), Some(Vec3::ZERO));
        assert_eq!(past.at(a, 40.0), Some(Vec3::X * 4.0));
        assert_eq!(past.at(b, 11.0), None);
    }

    #[test]
    fn an_input_is_made_sound() {
        let input = CharacterInput {
            direction: Vec3::new(30.0, 0.0, 40.0),
            face: Some(Vec3::NAN),
            aim: Vec3::new(f32::INFINITY, 0.0, 0.0),
            ..default()
        };
        let checked = input.checked();
        assert!((checked.direction.length() - 1.0).abs() < 1e-5);
        assert_eq!(checked.face, None);
        assert_eq!(checked.aim, Vec3::ZERO);
    }
}
