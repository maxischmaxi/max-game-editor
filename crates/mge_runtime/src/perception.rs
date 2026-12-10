//! What an entity sees and hears of the others around it.
//!
//! A [`Perception`] looks for entities with its tags a few times a second:
//! within its reach, inside the cone it looks along, and with nothing
//! between its eyes and them. A [`Noise`] is heard by everyone it carries to.
//! Both can be written into keys of the [`MgeBehavior`] of the entity.

use bevy::prelude::*;
use mge_format::PerceptionDef;

use crate::behavior::{BehaviorTick, MgeBehavior};
use crate::components::Tags;

/// Seconds between two looks of one entity.
const LOOK: f32 = 0.2;
/// Over how many steps the looks of all entities are spread.
const TURNS: u32 = 8;
/// How high above its origin a target is looked at.
const CHEST: f32 = 1.0;
/// A ray that ends this close to the target has reached it.
const TOUCH: f32 = 0.3;

/// Something that can be heard: everyone with a [`Perception`] within
/// `loudness` metres, times its hearing, hears it.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct Noise {
    pub point: Vec3,
    /// Metres it carries to ears that are neither good nor bad.
    pub loudness: f32,
    /// Who made it. It does not hear itself, nor does what it hangs on.
    pub source: Option<Entity>,
}

/// How far a shot of a weapon is heard, 0 makes shots silent.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct ShotLoudness(pub f32);

impl Default for ShotLoudness {
    fn default() -> Self {
        Self(40.0)
    }
}

/// `entity` sees `target` that it did not know of.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct Spotted {
    pub entity: Entity,
    pub target: Entity,
}

/// `entity` forgot `target`: it has not seen it for as long as it remembers, or it is gone.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct Lost {
    pub entity: Entity,
    pub target: Entity,
}

/// `entity` heard a [`Noise`].
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct Heard {
    pub entity: Entity,
    pub point: Vec3,
    pub source: Option<Entity>,
}

/// One that is seen, or was a moment ago.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Known {
    pub entity: Entity,
    /// Where it was when it was last seen.
    pub point: Vec3,
    /// Seen at the last look.
    pub seen: bool,
    /// Seconds since it was last seen.
    pub since: f32,
}

/// Lets the entity see entities with certain tags and hear noises.
#[derive(Component, Debug, Clone)]
#[require(Transform)]
pub struct Perception {
    pub def: PerceptionDef,
    known: Vec<Known>,
    /// Seconds to the next look.
    wait: f32,
    started: bool,
}

impl Perception {
    pub fn new(def: PerceptionDef) -> Self {
        Self {
            def,
            known: Vec::new(),
            wait: 0.0,
            started: false,
        }
    }

    /// Everyone it sees or still remembers.
    pub fn known(&self) -> &[Known] {
        &self.known
    }

    /// Whether it saw `entity` at its last look.
    pub fn sees(&self, entity: Entity) -> bool {
        (self.known.iter()).any(|known| known.entity == entity && known.seen)
    }

    /// The one it cares about most: the nearest it sees, else the one it saw last.
    pub fn target(&self, from: Vec3) -> Option<&Known> {
        let near = |known: &&Known| known.point.distance_squared(from);
        (self.known.iter().filter(|known| known.seen))
            .min_by(|a, b| near(a).total_cmp(&near(b)))
            .or_else(|| (self.known.iter()).min_by(|a, b| a.since.total_cmp(&b.since)))
    }

    /// Moves what it remembers along with a world that was moved.
    pub(crate) fn shift(&mut self, by: Vec3) {
        for known in &mut self.known {
            known.point += by;
        }
    }
}

#[cfg(feature = "avian3d")]
type Eyes<'w, 's> = Option<crate::cast::Casts<'w, 's>>;
#[cfg(not(feature = "avian3d"))]
type Eyes<'w, 's> = Query<'w, 's, (), With<Perception>>;

/// Whether nothing stands between `from` and `to`. Without physics nothing ever does.
#[cfg(feature = "avian3d")]
fn clear(eyes: &Eyes, me: Entity, target: Entity, from: Vec3, to: Vec3) -> bool {
    // a game may leave the physics out, then nothing is in the way
    let Some(eyes) = eyes else {
        return true;
    };
    let Ok(direction) = Dir3::new(to - from) else {
        return true;
    };
    let reach = from.distance(to);
    let filter = crate::cast::CastFilter::ignoring(me);
    match eyes.raycast(from, direction, reach, &filter) {
        Some(hit) => hit.body == target || hit.collider == target || hit.distance > reach - TOUCH,
        None => true,
    }
}

#[cfg(not(feature = "avian3d"))]
fn clear(_: &Eyes, _: Entity, _: Entity, _: Vec3, _: Vec3) -> bool {
    let _ = TOUCH;
    true
}

/// Whether `to` is in what `def` sees from `from` when it looks along `forward`.
fn in_view(def: &PerceptionDef, from: Vec3, forward: Vec3, to: Vec3) -> bool {
    let offset = to - from;
    let distance = offset.length();
    if distance > def.sight {
        return false;
    }
    if distance <= def.near || def.angle >= 360.0 {
        return true;
    }
    let half = (def.angle.max(0.0) * 0.5).to_radians();
    forward.angle_between(offset) <= half
}

#[allow(clippy::type_complexity)]
fn sense(
    time: Res<Time>,
    mut noises: MessageReader<Noise>,
    mut minds: Query<(
        Entity,
        &GlobalTransform,
        &mut Perception,
        Option<&mut MgeBehavior>,
    )>,
    targets: Query<(Entity, &GlobalTransform, &Tags)>,
    parents: Query<&ChildOf>,
    eyes: Eyes,
    mut commands: Commands,
) {
    let step = time.delta_secs();
    let noises: Vec<Noise> = noises.read().copied().collect();
    for (entity, place, mut perception, mut mind) in &mut minds {
        let perception = &mut *perception;
        let origin = place.translation();
        if !perception.started {
            // not everyone looks in the same step
            perception.started = true;
            perception.wait = (entity.index_u32() % TURNS) as f32 / TURNS as f32 * LOOK;
        }
        for known in &mut perception.known {
            known.since += step;
        }
        perception.wait -= step;
        if perception.wait <= 0.0 {
            perception.wait += LOOK;
            let def = &perception.def;
            let eye = origin + place.up() * def.eye;
            let forward = place.forward().as_vec3();
            for known in &mut perception.known {
                known.seen = false;
            }
            if def.sight > 0.0 {
                for (target, there, tags) in &targets {
                    if target == entity || !def.tags.iter().any(|tag| tags.has(tag)) {
                        continue;
                    }
                    let point = there.translation();
                    let aim = point + Vec3::Y * CHEST;
                    // how far and where to is measured on the ground, the look goes from the eyes
                    if !in_view(def, origin, forward, point)
                        || !clear(&eyes, entity, target, eye, aim)
                    {
                        continue;
                    }
                    match (perception.known.iter_mut()).find(|known| known.entity == target) {
                        Some(known) => {
                            known.point = point;
                            known.seen = true;
                            known.since = 0.0;
                        }
                        None => {
                            perception.known.push(Known {
                                entity: target,
                                point,
                                seen: true,
                                since: 0.0,
                            });
                            commands.trigger(Spotted { entity, target });
                        }
                    }
                }
            }
        }
        let memory = perception.def.memory.max(0.0);
        perception.known.retain(|known| {
            // one that is gone is not remembered
            let stays = targets.contains(known.entity) && (known.seen || known.since <= memory);
            if !stays {
                commands.trigger(Lost {
                    entity,
                    target: known.entity,
                });
            }
            stays
        });

        let mut heard = None;
        if perception.def.hearing > 0.0 {
            for noise in &noises {
                let own = noise.source.is_some_and(|source| {
                    source == entity || parents.iter_ancestors(source).any(|above| above == entity)
                });
                let carries = noise.loudness * perception.def.hearing;
                if own || noise.point.distance_squared(origin) > carries * carries {
                    continue;
                }
                heard = Some(noise.point);
                commands.trigger(Heard {
                    entity,
                    point: noise.point,
                    source: noise.source,
                });
            }
        }

        let Some(mind) = mind.as_mut() else {
            continue;
        };
        let def = &perception.def;
        let target = perception.target(origin);
        if !def.target_key.is_empty() {
            match target {
                Some(known) => mind.set(&def.target_key, known.entity),
                None => mind.clear(&def.target_key),
            }
        }
        if !def.place_key.is_empty() {
            // what it sees counts for more than what it hears
            match (target.filter(|known| known.seen), heard) {
                (Some(known), _) => mind.set(&def.place_key, known.point),
                (None, Some(point)) => mind.set(&def.place_key, point),
                (None, None) => {}
            }
        }
    }
}

/// A shot is heard.
#[cfg(feature = "avian3d")]
fn shot(
    fired: On<crate::combat::ShotFired>,
    loudness: Res<ShotLoudness>,
    mut noises: MessageWriter<Noise>,
) {
    if loudness.0 > 0.0 {
        noises.write(Noise {
            point: fired.origin,
            loudness: loudness.0,
            source: Some(fired.entity),
        });
    }
}

/// When the entities look and listen, before their behavior trees think.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PerceptionTick;

pub(crate) fn plugin(app: &mut App) {
    app.add_message::<Noise>()
        .init_resource::<ShotLoudness>()
        .add_systems(
            FixedUpdate,
            sense.in_set(PerceptionTick).before(BehaviorTick),
        );
    #[cfg(feature = "avian3d")]
    app.add_observer(shot);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cone_ends_at_its_edge_and_its_reach() {
        let def = PerceptionDef {
            sight: 10.0,
            angle: 90.0,
            near: 1.0,
            ..default()
        };
        let forward = Vec3::NEG_Z;
        assert!(in_view(
            &def,
            Vec3::ZERO,
            forward,
            Vec3::new(0.0, 0.0, -9.0)
        ));
        assert!(!in_view(
            &def,
            Vec3::ZERO,
            forward,
            Vec3::new(0.0, 0.0, -11.0)
        ));
        // 40 degrees to the side is inside a cone of 90, 50 is not
        let side = |degrees: f32| {
            let turn = degrees.to_radians();
            Vec3::new(turn.sin(), 0.0, -turn.cos()) * 5.0
        };
        assert!(in_view(&def, Vec3::ZERO, forward, side(40.0)));
        assert!(!in_view(&def, Vec3::ZERO, forward, side(50.0)));
        // right behind it, but close enough to be noticed
        assert!(in_view(&def, Vec3::ZERO, forward, Vec3::new(0.0, 0.0, 0.8)));
        assert!(!in_view(
            &def,
            Vec3::ZERO,
            forward,
            Vec3::new(0.0, 0.0, 2.0)
        ));
        let around = PerceptionDef {
            angle: 360.0,
            ..def
        };
        assert!(in_view(
            &around,
            Vec3::ZERO,
            forward,
            Vec3::new(0.0, 0.0, 5.0)
        ));
    }
}
