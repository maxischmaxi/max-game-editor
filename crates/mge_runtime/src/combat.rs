//! Health, damage and weapons.
//!
//! A game puts [`Health`] on what can be hurt and writes [`Damage`], or lets a
//! [`Weapon`] do it: the game fills the [`WeaponIntent`] of the weapon with
//! where it aims and whether the trigger is held, the same way it fills a
//! `MoveIntent` to walk. Everything runs in the fixed step.
//!
//! A holder with several weapons has a [`Loadout`] and one intent for all of
//! them. A weapon that names an item reloads from the [`Inventory`] of its
//! holder.
//!
//! With [`HitZones`] a hit counts by the bone its collider follows. Colliders
//! of a model that follow a bone are the hit boxes, make them sensors so
//! nothing bumps into them.

use avian3d::prelude::Gravity;
use bevy::prelude::*;

use crate::bones::MgeBoneFollow;
use crate::cast::{CastFilter, Casts, Hit};
use crate::controller::CharacterTick;
use serde::{Deserialize, Serialize};

/// What can be hurt. At zero it is dead and takes no more damage.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default)]
pub struct Health {
    pub max: f32,
    pub current: f32,
}

impl Default for Health {
    fn default() -> Self {
        Self::new(100.0)
    }
}

impl Health {
    pub fn new(max: f32) -> Self {
        Self { max, current: max }
    }

    pub fn dead(&self) -> bool {
        self.current <= 0.0
    }
}

/// A bone and what a hit on it counts.
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(Default)]
pub struct HitZone {
    /// The bone the colliders of the zone follow.
    pub bone: String,
    /// What the damage is multiplied with, 2 for a head.
    pub factor: f32,
}

impl Default for HitZone {
    fn default() -> Self {
        Self {
            bone: String::new(),
            factor: 1.0,
        }
    }
}

/// Makes shots count by where they land. Goes next to the [`Health`].
///
/// With zones a shot only hits the colliders that follow a bone, the rest of
/// the entity is shot through. A bone that is not listed counts once.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(Component, Default)]
pub struct HitZones {
    pub zones: Vec<HitZone>,
}

impl HitZones {
    pub fn factor(&self, bone: &str) -> f32 {
        let zone = self.zones.iter().find(|zone| zone.bone == bone);
        zone.map_or(1.0, |zone| zone.factor)
    }
}

/// Takes `amount` from the [`Health`] of `target`. Less than zero heals.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct Damage {
    pub target: Entity,
    pub amount: f32,
    /// Who did it.
    pub source: Option<Entity>,
    /// Where it landed.
    pub point: Vec3,
}

/// The health of the entity changed by a [`Damage`].
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct Damaged {
    pub entity: Entity,
    pub amount: f32,
    pub source: Option<Entity>,
    pub point: Vec3,
    /// The health that is left.
    pub left: f32,
}

/// The health of the entity reached zero.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct Died {
    pub entity: Entity,
    pub source: Option<Entity>,
}

/// Where targets were when the shot was aimed, for a shot that is decided
/// later: a server puts it on the shooter, or on the weapon, with what the
/// client saw. A target in it is hit where it was. A projectile takes it
/// along when it is fired, the offsets shrink while it flies and are gone
/// after [`REWIND_FADES`]: from then on it hits the targets where they are,
/// a slow one cannot hit somewhere a target left long ago.
#[derive(Component, Debug, Clone, PartialEq, Default)]
pub struct Rewind {
    /// A target and where it was, as the way from where it is now.
    pub offsets: Vec<(Entity, Vec3)>,
}

/// Seconds a projectile still looks at the targets where they were aimed at.
pub const REWIND_FADES: f32 = 0.5;

/// How long a projectile with a [`Rewind`] flew.
#[derive(Component, Debug, Clone, Copy, Default)]
struct Rewound(f32);

impl Rewind {
    /// The offsets made smaller by `share`, 1 keeps them.
    fn scaled(&self, share: f32) -> Self {
        Self {
            offsets: (self.offsets.iter())
                .map(|(target, offset)| (*target, *offset * share))
                .collect(),
        }
    }

    fn of(&self, target: Entity) -> Option<Vec3> {
        let found = self.offsets.iter().find(|(entity, _)| *entity == target);
        found.map(|(_, offset)| *offset)
    }
}

/// While this is there no [`Damage`] is taken: somebody else decides who is
/// hurt, like the server of a client.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct DamageElsewhere;

/// Shoots where its [`WeaponIntent`] aims.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component, Default)]
#[require(WeaponState, WeaponIntent, Transform)]
pub struct Weapon {
    /// Of one pellet, before the factor of a hit zone.
    pub damage: f32,
    /// How far a shot reaches, for a projectile how far it flies.
    pub range: f32,
    /// Shots a second, 0 shoots every step.
    pub rate: f32,
    /// Shots before it reloads, 0 never runs out.
    pub magazine: u32,
    /// Seconds a reload takes.
    pub reload: f32,
    /// Degrees a shot may leave the aim by.
    pub spread: f32,
    /// What leaves with one shot, a shotgun has many.
    pub pellets: u32,
    /// Metres a second of a projectile, 0 hits at once.
    pub speed: f32,
    /// How much of the gravity of the map pulls at a projectile.
    pub gravity: f32,
    /// Shoots for as long as the trigger is held.
    pub automatic: bool,
    /// The collision layers a shot can hit, a bit each.
    pub layers: u32,
    /// The item a reload takes its shots from, out of the nearest
    /// [`Inventory`] from the weapon up. Empty reloads for nothing.
    pub ammo: String,
    /// Who shoots: never hit, and named as the source of the damage. Without
    /// one it is the nearest entity above the weapon that has [`Health`].
    pub owner: Option<Entity>,
}

impl Default for Weapon {
    fn default() -> Self {
        Self {
            damage: 10.0,
            range: 200.0,
            rate: 8.0,
            magazine: 30,
            reload: 1.5,
            spread: 0.0,
            pellets: 1,
            speed: 0.0,
            gravity: 1.0,
            automatic: true,
            layers: u32::MAX,
            ammo: String::new(),
            owner: None,
        }
    }
}

/// A number of one kind of thing.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(Default)]
pub struct ItemStack {
    pub item: String,
    pub count: u32,
}

/// What somebody carries, counted by name.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(Component, Default)]
pub struct Inventory {
    pub items: Vec<ItemStack>,
}

impl Inventory {
    pub fn count(&self, item: &str) -> u32 {
        let stack = self.items.iter().find(|stack| stack.item == item);
        stack.map_or(0, |stack| stack.count)
    }

    pub fn add(&mut self, item: &str, count: u32) {
        match self.items.iter_mut().find(|stack| stack.item == item) {
            Some(stack) => stack.count = stack.count.saturating_add(count),
            None => self.items.push(ItemStack {
                item: item.to_owned(),
                count,
            }),
        }
    }

    /// Takes up to `count` and says how many it were.
    pub fn take(&mut self, item: &str, count: u32) -> u32 {
        let Some(stack) = self.items.iter_mut().find(|stack| stack.item == item) else {
            return 0;
        };
        let taken = stack.count.min(count);
        stack.count -= taken;
        taken
    }
}

/// The weapons somebody carries. The [`WeaponIntent`] next to it goes to the
/// one in the hand, the others hold still.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(Component, Default)]
#[require(WeaponIntent)]
pub struct Loadout {
    pub weapons: Vec<Entity>,
    /// Which of them is in the hand.
    pub active: u32,
}

impl Loadout {
    pub fn weapon(&self) -> Option<Entity> {
        self.weapons.get(self.active as usize).copied()
    }

    /// Takes the weapon `steps` further, around the ends.
    pub fn cycle(&mut self, steps: i32) {
        let count = self.weapons.len() as i32;
        if count > 0 {
            self.active = (self.active as i32 + steps).rem_euclid(count) as u32;
        }
    }

    pub fn select(&mut self, index: u32) {
        if (index as usize) < self.weapons.len() {
            self.active = index;
        }
    }
}

/// What the holder of a [`Weapon`] wants, set by the game or by the network.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct WeaponIntent {
    /// The trigger is held.
    pub fire: bool,
    /// Asks for a reload, taken back once it started.
    pub reload: bool,
    /// Where the shot starts, the eye of the shooter.
    pub origin: Vec3,
    /// Where it goes. Zero aims along the weapon and starts at the weapon.
    pub direction: Vec3,
}

/// Where a [`Weapon`] is in its cycle.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct WeaponState {
    /// Shots left in the magazine.
    pub ammo: u32,
    /// Seconds until the next shot.
    pub cooldown: f32,
    /// Seconds until the reload is done, 0 when none runs.
    pub reloading: f32,
    /// Shots since it was spawned, the spread of a shot depends on it alone.
    pub shots: u32,
    loaded: bool,
    held: bool,
}

/// A pellet left the weapon `entity`.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct ShotFired {
    pub entity: Entity,
    pub origin: Vec3,
    /// Where it hit, or where its reach ended. For a projectile where it aims.
    pub end: Vec3,
    /// What a shot that hits at once hit.
    pub hit: Option<Entity>,
    /// The projectile that flies now.
    pub projectile: Option<Entity>,
}

/// Flies until it hits or its reach ends. Spawned by a [`Weapon`] with a
/// speed, a game gives it a look in an observer on [`ShotFired`].
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(Transform)]
pub struct Projectile {
    pub velocity: Vec3,
    /// Added to the velocity every second.
    pub gravity: Vec3,
    pub damage: f32,
    pub owner: Option<Entity>,
    /// Metres it still flies.
    pub reach: f32,
    pub layers: u32,
}

/// A [`Projectile`] hit something and is gone after this.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct ProjectileHit {
    pub entity: Entity,
    pub point: Vec3,
    pub normal: Vec3,
    pub collider: Entity,
}

pub(crate) fn plugin(app: &mut App) {
    use crate::game::register_engine_component as engine;
    engine::<Health>(app);
    engine::<HitZones>(app);
    engine::<Weapon>(app);
    engine::<Inventory>(app);
    engine::<Loadout>(app);
    app.add_message::<Damage>()
        .add_systems(
            FixedUpdate,
            (
                (hand, fire, fly)
                    .chain()
                    // a game may leave the physics out, then nothing shoots
                    .run_if(resource_exists::<avian3d::collider_tree::ColliderTrees>),
                hurt,
            )
                .chain()
                .after(CharacterTick),
        );
}

/// Who a collider belongs to and how much a hit on it counts.
#[derive(bevy::ecs::system::SystemParam)]
struct Targets<'w, 's> {
    parents: Query<'w, 's, &'static ChildOf>,
    health: Query<'w, 's, Option<&'static HitZones>, With<Health>>,
    bones: Query<'w, 's, &'static MgeBoneFollow>,
}

/// What a shot met.
enum Met {
    /// Something that stops it without being hurt.
    Wall,
    /// Looked through: a sensor, or a part of a target that is no hit zone.
    Nothing,
    Target(Entity, f32),
}

impl Targets<'_, '_> {
    /// `entity` and what it hangs under, nearest first.
    fn up(&self, entity: Entity) -> impl Iterator<Item = Entity> + '_ {
        std::iter::once(entity).chain(self.parents.iter_ancestors(entity))
    }

    /// The nearest entity from `entity` up that has health.
    fn owner(&self, entity: Entity) -> Option<Entity> {
        self.up(entity).find(|entity| self.health.contains(*entity))
    }

    fn meet(&self, hit: &Hit, sensor: bool) -> Met {
        let Some(target) = self.owner(hit.collider).or_else(|| self.owner(hit.body)) else {
            return if sensor { Met::Nothing } else { Met::Wall };
        };
        let bone = self.bones.get(hit.collider).ok();
        match (self.health.get(target).ok().flatten(), bone) {
            (Some(zones), Some(bone)) => Met::Target(target, zones.factor(&bone.bone)),
            (Some(_), None) => Met::Nothing,
            (None, _) => Met::Target(target, 1.0),
        }
    }

    /// The first thing a ray stops at that is not `owner`.
    fn first(
        &self,
        casts: &Casts,
        sensors: &Query<(), With<avian3d::prelude::Sensor>>,
        (origin, direction, reach): (Vec3, Dir3, f32),
        layers: u32,
        owner: Option<Entity>,
        rewind: Option<&Rewind>,
    ) -> Option<(Hit, Option<(Entity, f32)>)> {
        let filter = CastFilter {
            layers,
            ignore: owner.into_iter().collect(),
            sensors: true,
        };
        let was = |target: Entity| rewind.and_then(|rewind| rewind.of(target));
        let mut first = None;
        for hit in casts.raycast_all(origin, direction, reach, &filter) {
            match self.meet(&hit, sensors.contains(hit.collider)) {
                Met::Nothing => {}
                Met::Wall => {
                    first = Some((hit, None));
                    break;
                }
                Met::Target(target, _) if Some(target) == owner => {}
                // looked for where it was
                Met::Target(target, _) if was(target).is_some() => {}
                Met::Target(target, factor) => {
                    first = Some((hit, Some((target, factor))));
                    break;
                }
            }
        }
        let offsets = rewind.map_or(&[][..], |rewind| &rewind.offsets);
        for (target, offset) in offsets {
            if Some(*target) == owner {
                continue;
            }
            // moving the ray the other way is the same as moving the target
            for mut hit in casts.raycast_all(origin - *offset, direction, reach, &filter) {
                let Met::Target(met, factor) = self.meet(&hit, sensors.contains(hit.collider))
                else {
                    continue;
                };
                if met != *target {
                    continue;
                }
                let nearer = (first.as_ref()).is_none_or(|(old, _)| hit.distance < old.distance);
                if nearer {
                    hit.point += *offset;
                    first = Some((hit, Some((met, factor))));
                }
                break;
            }
        }
        first
    }
}

/// A number from 0 to 1 that depends on `seed` alone.
fn noise(seed: u32) -> f32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

/// `aim` turned by up to `spread` degrees. The same shot and pellet give
/// the same turn, on every machine.
pub fn spread(aim: Dir3, spread: f32, shot: u32, pellet: u32) -> Dir3 {
    if spread <= 0.0 {
        return aim;
    }
    let seed = shot
        .wrapping_mul(747_796_405)
        .wrapping_add(pellet.wrapping_mul(2_891_336_453));
    // even over the area of the cone's cap
    let angle = spread.to_radians() * noise(seed).sqrt();
    let around = std::f32::consts::TAU * noise(seed ^ 0x5bd1_e995);
    let side = aim.any_orthonormal_vector();
    let turned = Quat::from_axis_angle(*aim, around) * Quat::from_axis_angle(side, angle) * *aim;
    Dir3::new(turned).unwrap_or(aim)
}

/// Gives the intent of a holder to the weapon in the hand.
fn hand(
    mut holders: Query<(&Loadout, &mut WeaponIntent), Without<Weapon>>,
    mut weapons: Query<&mut WeaponIntent, With<Weapon>>,
) {
    for (loadout, mut wanted) in &mut holders {
        let active = loadout.weapon();
        for weapon in &loadout.weapons {
            let Ok(mut intent) = weapons.get_mut(*weapon) else {
                continue;
            };
            let next = match Some(*weapon) == active {
                true => *wanted,
                false => WeaponIntent::default(),
            };
            if *intent != next {
                *intent = next;
            }
        }
        // asked once, like on the weapon itself
        if wanted.reload {
            wanted.reload = false;
        }
    }
}

/// Fills the magazine, from the reserve when the weapon names one.
fn refill(weapon: &Weapon, state: &mut WeaponState, reserve: Option<&mut Inventory>) {
    let missing = weapon.magazine.saturating_sub(state.ammo);
    state.ammo += match (weapon.ammo.is_empty(), reserve) {
        (true, _) => missing,
        (false, Some(reserve)) => reserve.take(&weapon.ammo, missing),
        (false, None) => 0,
    };
}

#[allow(clippy::too_many_arguments)]
fn fire(
    time: Res<Time>,
    gravity: Option<Res<Gravity>>,
    casts: Casts,
    targets: Targets,
    sensors: Query<(), With<avian3d::prelude::Sensor>>,
    mut weapons: Query<(
        Entity,
        &Weapon,
        &mut WeaponState,
        &mut WeaponIntent,
        &GlobalTransform,
    )>,
    mut inventories: Query<&mut Inventory>,
    rewinds: Query<&Rewind>,
    mut damage: MessageWriter<Damage>,
    mut commands: Commands,
) {
    let dt = time.delta_secs();
    for (entity, weapon, mut state, mut intent, place) in &mut weapons {
        let holder = targets
            .up(entity)
            .find(|above| inventories.contains(*above));
        let mut reserve = holder.and_then(|holder| inventories.get_mut(holder).ok());
        let stocked = weapon.ammo.is_empty()
            || reserve
                .as_ref()
                .is_some_and(|reserve| reserve.count(&weapon.ammo) > 0);
        if !state.loaded {
            state.loaded = true;
            state.ammo = weapon.magazine;
        }
        let pressed = intent.fire && !state.held;
        if state.held != intent.fire {
            state.held = intent.fire;
        }
        if state.cooldown > 0.0 {
            state.cooldown = (state.cooldown - dt).max(0.0);
        }
        if state.reloading > 0.0 {
            state.reloading = (state.reloading - dt).max(0.0);
            if state.reloading > 0.0 {
                continue;
            }
            refill(weapon, &mut state, reserve.as_deref_mut());
        }
        let limited = weapon.magazine > 0;
        let wants = intent.fire && (weapon.automatic || pressed);
        let empty = limited && state.ammo == 0;
        let asked = intent.reload || (empty && wants);
        if limited && stocked && state.ammo < weapon.magazine && asked {
            intent.reload = false;
            state.reloading = weapon.reload.max(0.0);
            if state.reloading > 0.0 {
                continue;
            }
            refill(weapon, &mut state, reserve.as_deref_mut());
        }
        if intent.reload {
            intent.reload = false;
        }
        // nothing left to load either
        if !wants || state.cooldown > 0.0 || (limited && state.ammo == 0) {
            continue;
        }
        let (origin, aim) = match Dir3::new(intent.direction) {
            Ok(aim) => (intent.origin, aim),
            Err(_) => (place.translation(), place.forward()),
        };
        let owner = weapon.owner.or_else(|| targets.owner(entity));
        let rewind = (targets.up(entity).chain(owner)).find_map(|above| rewinds.get(above).ok());
        if limited {
            state.ammo -= 1;
        }
        if weapon.rate > 0.0 {
            state.cooldown = 1.0 / weapon.rate;
        }
        let shot = state.shots;
        state.shots = shot.wrapping_add(1);
        for pellet in 0..weapon.pellets.max(1) {
            let direction = spread(aim, weapon.spread, shot, pellet);
            let reach = weapon.range.max(0.0);
            let mut fired = ShotFired {
                entity,
                origin,
                end: origin + direction * reach,
                hit: None,
                projectile: None,
            };
            if weapon.speed > 0.0 {
                let pull = gravity.as_ref().map_or(Vec3::ZERO, |gravity| gravity.0);
                let projectile = Projectile {
                    velocity: direction * weapon.speed,
                    gravity: pull * weapon.gravity,
                    damage: weapon.damage,
                    owner,
                    reach,
                    layers: weapon.layers,
                };
                let mut flying = commands.spawn((projectile, Transform::from_translation(origin)));
                if let Some(rewind) = rewind.filter(|rewind| !rewind.offsets.is_empty()) {
                    flying.insert((rewind.clone(), Rewound(0.0)));
                }
                fired.projectile = Some(flying.id());
            } else {
                let ray = (origin, direction, reach);
                if let Some((hit, target)) =
                    targets.first(&casts, &sensors, ray, weapon.layers, owner, rewind)
                {
                    fired.end = hit.point;
                    fired.hit = Some(target.map_or(hit.body, |(target, _)| target));
                    if let Some((target, factor)) = target {
                        damage.write(Damage {
                            target,
                            amount: weapon.damage * factor,
                            source: owner,
                            point: hit.point,
                        });
                    }
                }
            }
            commands.trigger(fired);
        }
    }
}

fn fly(
    time: Res<Time>,
    casts: Casts,
    targets: Targets,
    sensors: Query<(), With<avian3d::prelude::Sensor>>,
    mut projectiles: Query<(
        Entity,
        &mut Projectile,
        &mut Transform,
        Option<(&Rewind, &mut Rewound)>,
    )>,
    mut damage: MessageWriter<Damage>,
    mut commands: Commands,
) {
    let dt = time.delta_secs();
    for (entity, mut projectile, mut transform, rewind) in &mut projectiles {
        let rewind = rewind.and_then(|(rewind, mut flown)| {
            flown.0 += dt;
            let share = 1.0 - flown.0 / REWIND_FADES;
            if share <= 0.0 {
                commands.entity(entity).remove::<(Rewind, Rewound)>();
                return None;
            }
            Some(rewind.scaled(share))
        });
        let rewind = rewind.as_ref();
        let pull = projectile.gravity;
        projectile.velocity += pull * dt;
        let step = projectile.velocity * dt;
        let length = step.length().min(projectile.reach);
        let Ok(direction) = Dir3::new(step) else {
            continue;
        };
        let from = transform.translation;
        let ray = (from, direction, length);
        if let Some((hit, target)) = targets.first(
            &casts,
            &sensors,
            ray,
            projectile.layers,
            projectile.owner,
            rewind,
        ) {
            if let Some((target, factor)) = target {
                damage.write(Damage {
                    target,
                    amount: projectile.damage * factor,
                    source: projectile.owner,
                    point: hit.point,
                });
            }
            transform.translation = hit.point;
            commands.trigger(ProjectileHit {
                entity,
                point: hit.point,
                normal: hit.normal,
                collider: hit.collider,
            });
            commands.entity(entity).despawn();
            continue;
        }
        transform.translation = from + direction * length;
        projectile.reach -= length;
        if projectile.reach <= 0.0 {
            commands.entity(entity).despawn();
        }
    }
}

fn hurt(
    mut damage: MessageReader<Damage>,
    mut targets: Query<&mut Health>,
    elsewhere: Option<Res<DamageElsewhere>>,
    mut commands: Commands,
) {
    if elsewhere.is_some() {
        damage.clear();
        return;
    }
    for hit in damage.read() {
        let Ok(mut health) = targets.get_mut(hit.target) else {
            continue;
        };
        if health.dead() {
            continue;
        }
        let left = (health.current - hit.amount).clamp(0.0, health.max.max(0.0));
        if left == health.current {
            continue;
        }
        health.current = left;
        commands.trigger(Damaged {
            entity: hit.target,
            amount: hit.amount,
            source: hit.source,
            point: hit.point,
            left,
        });
        if left <= 0.0 {
            commands.trigger(Died {
                entity: hit.target,
                source: hit.source,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spread_stays_in_its_cone_and_repeats() {
        let aim = Dir3::NEG_Z;
        assert_eq!(spread(aim, 0.0, 3, 0), aim);
        let mut widest = 0.0_f32;
        for shot in 0..200 {
            let turned = spread(aim, 5.0, shot, 1);
            let angle = turned.angle_between(*aim).to_degrees();
            assert!(angle <= 5.001, "{angle}");
            widest = widest.max(angle);
            assert_eq!(turned, spread(aim, 5.0, shot, 1));
        }
        // and it does use the cone
        assert!(widest > 4.0, "{widest}");
        assert_ne!(spread(aim, 5.0, 0, 0), spread(aim, 5.0, 0, 1));
    }

    #[test]
    fn a_bone_without_a_zone_counts_once() {
        let zones = HitZones {
            zones: vec![HitZone {
                bone: "head".into(),
                factor: 2.5,
            }],
        };
        assert_eq!(zones.factor("head"), 2.5);
        assert_eq!(zones.factor("spine"), 1.0);
    }
}
