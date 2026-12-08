//! Values of the server shown a little late, so that there is always a next
//! one to move towards.

use std::collections::VecDeque;

use bevy::ecs::component::Mutable;
use bevy::prelude::*;
use serde::de::DeserializeOwned;

use crate::protocol::decode;
use crate::replicate::Arriving;
use crate::{NetConfig, NetTick, Predicted};

/// How many values of the past are kept at most.
const KEPT: usize = 32;
/// Further off than this many ticks the shown tick jumps instead of drifting.
const JUMP: f32 = 4.0;

/// Metres nothing moves between two values of the server: it was put there.
const LEAP: f32 = 4.0;

/// A value that has values between itself and another.
pub trait Blend: Sized {
    /// The value at `share` of the way from `self` to `to`, 0 to 1.
    fn blend(&self, to: &Self, share: f32) -> Self;

    /// `to` is too far off to have been moved there: it is shown as a jump
    /// and not as a ride between the two.
    fn apart(&self, _to: &Self) -> bool {
        false
    }
}

impl Blend for Transform {
    fn apart(&self, to: &Self) -> bool {
        self.translation.distance_squared(to.translation) > LEAP * LEAP
    }

    fn blend(&self, to: &Self, share: f32) -> Self {
        Transform {
            translation: self.translation.lerp(to.translation, share),
            rotation: self.rotation.slerp(to.rotation, share),
            scale: self.scale.lerp(to.scale, share),
        }
    }
}

/// Which moment of the server a client shows smooth values at.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct NetView {
    /// Ticks the shown values are behind the newest that came. With less
    /// than one there is often no next value to move towards.
    pub delay: f32,
    /// The tick that is shown, mostly between two of the server.
    pub shown: f32,
}

impl Default for NetView {
    fn default() -> Self {
        Self {
            delay: 2.0,
            shown: 0.0,
        }
    }
}

/// The values of a smooth component that came, the oldest first.
#[derive(Component, Debug, Clone)]
pub struct Smooth<C> {
    values: VecDeque<(u32, C)>,
}

impl<C: Blend + Clone> Smooth<C> {
    fn push(&mut self, tick: u32, value: C) {
        match self.values.back_mut() {
            Some((last, held)) if *last == tick => {
                *held = value;
                return;
            }
            Some((last, _)) if *last > tick => return,
            // the server only sends what changed: it stood still until now
            Some((last, held)) if *last + 1 < tick => {
                let stood = (tick - 1, held.clone());
                self.values.push_back(stood);
            }
            _ => {}
        }
        self.values.push_back((tick, value));
        while self.values.len() > KEPT {
            self.values.pop_front();
        }
    }

    /// The value at a tick. Forgets what is older than that.
    fn at(&mut self, tick: f32) -> Option<C> {
        while self.values.len() > 1 && self.values[1].0 as f32 <= tick {
            self.values.pop_front();
        }
        let (from, first) = self.values.front()?;
        let Some((to, second)) = self.values.get(1) else {
            return Some(first.clone());
        };
        let share = (tick - *from as f32) / (*to - *from) as f32;
        let share = match first.apart(second) {
            true => share.floor(),
            false => share,
        };
        Some(first.blend(second, share.clamp(0.0, 1.0)))
    }
}

pub(crate) fn apply<C>(world: &mut World, entity: Entity, bytes: &[u8])
where
    C: Component<Mutability = Mutable> + DeserializeOwned + Clone + Blend,
{
    let Some(value) = decode::<C>(bytes) else {
        return;
    };
    let tick = world.resource::<Arriving>().0;
    let Ok(mut entity) = world.get_entity_mut(entity) else {
        return;
    };
    if !entity.contains::<C>() {
        entity.insert(value.clone());
    }
    if entity.contains::<Predicted>() {
        return;
    }
    match entity.get_mut::<Smooth<C>>() {
        Some(mut smooth) => smooth.push(tick, value),
        None => {
            let values = VecDeque::from([(tick, value)]);
            entity.insert(Smooth { values });
        }
    }
}

/// Lets the shown tick run on with the clock and keeps it behind the newest.
pub(crate) fn advance(
    time: Res<Time<Real>>,
    config: Res<NetConfig>,
    tick: Res<NetTick>,
    mut view: ResMut<NetView>,
) {
    let newest = tick.0 as f32;
    let wanted = newest - view.delay;
    let dt = time.delta_secs();
    let mut shown = view.shown + dt * config.rate;
    let off = wanted - shown;
    if off.abs() > JUMP {
        shown = wanted;
    } else {
        // the newest tick comes in steps, so follow it gently
        shown += off * (1.0 - (-dt * 2.0).exp());
    }
    view.shown = shown.min(newest).max(0.0);
}

pub(crate) fn show<C>(
    view: Res<NetView>,
    mut values: Query<(&mut Smooth<C>, &mut C), Without<Predicted>>,
) where
    C: Component<Mutability = Mutable> + PartialEq + Clone + Blend,
{
    for (mut smooth, mut value) in &mut values {
        let smooth = smooth.bypass_change_detection();
        if let Some(next) = smooth.at(view.shown)
            && *value != next
        {
            *value = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Blend for f32 {
        fn blend(&self, to: &Self, share: f32) -> Self {
            self + (to - self) * share
        }
    }

    fn smooth(values: &[(u32, f32)]) -> Smooth<f32> {
        let mut smooth = Smooth {
            values: VecDeque::new(),
        };
        for (tick, value) in values {
            smooth.push(*tick, *value);
        }
        smooth
    }

    #[test]
    fn a_value_lies_between_the_two_around_its_tick() {
        let mut smooth = smooth(&[(10, 1.0), (11, 2.0), (12, 4.0)]);
        assert_eq!(smooth.at(9.0), Some(1.0));
        assert_eq!(smooth.at(10.5), Some(1.5));
        assert_eq!(smooth.at(11.25), Some(2.5));
        // nothing is made up beyond the newest
        assert_eq!(smooth.at(14.0), Some(4.0));
        assert_eq!(smooth.values.len(), 1);
    }

    #[test]
    fn what_stood_still_does_not_start_to_move_early() {
        // nothing came from tick 10 to 20: it stood, and moves in the last tick
        let mut smooth = smooth(&[(10, 1.0), (20, 3.0)]);
        assert_eq!(smooth.at(15.0), Some(1.0));
        assert_eq!(smooth.at(19.0), Some(1.0));
        assert_eq!(smooth.at(19.5), Some(2.0));
    }

    #[test]
    fn old_values_are_not_taken() {
        let mut smooth = smooth(&[(10, 1.0), (11, 2.0), (10, 9.0), (11, 3.0)]);
        assert_eq!(smooth.at(11.0), Some(3.0));
    }
}
