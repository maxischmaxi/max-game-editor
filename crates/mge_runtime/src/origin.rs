//! Keeps the coordinates of a big world small: when the one the world is shown
//! to gets far from the origin, everything is moved back towards it.

use bevy::math::DVec3;
use bevy::prelude::*;

use crate::components::MapInfo;
use crate::follow::FollowCamera;
use crate::nav::{NavAgent, NavCuts, NavMesh};
use crate::particles::{EffectState, MgeEffect};
use crate::stream::StreamAnchor;

/// The shift is a multiple of this, so what repeats over the ground at a
/// whole number of metres stays where it is.
const STEP: f32 = 64.0;

/// Where the origin of the scene lies in the world the maps describe. It only
/// moves for a map whose settings give an origin distance.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct WorldOrigin {
    offset: DVec3,
}

impl WorldOrigin {
    /// What was taken from every place so far.
    pub fn offset(&self) -> DVec3 {
        self.offset
    }

    /// A place of the scene as the map describes it, to keep or to send.
    pub fn to_world(&self, place: Vec3) -> DVec3 {
        place.as_dvec3() + self.offset
    }

    /// A place of the map where it is in the scene now.
    pub fn to_scene(&self, place: DVec3) -> Vec3 {
        (place - self.offset).as_vec3()
    }
}

/// While this is there the origin stays where it is, whatever the settings
/// of the maps say. Several apps that share places, like the server and the
/// clients of `mge_net`, put it in: each of them would shift on its own and
/// a place one of them sends would be wrong for the others.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct OriginHeld;

/// Everything was moved: `by` was taken from the place of every entity
/// without a parent. For what keeps places of the scene on its own.
#[derive(Event, Debug, Clone, Copy)]
pub struct OriginShifted {
    pub by: Vec3,
}

/// How far to move for an eye at `eye`, none while it is within `distance`.
fn shift_for(eye: Vec3, distance: f32) -> Option<Vec3> {
    let flat = Vec3::new(eye.x, 0.0, eye.z);
    if distance <= 0.0 || flat.length() <= distance {
        return None;
    }
    let by = (flat / STEP).round() * STEP;
    (by != Vec3::ZERO).then_some(by)
}

#[cfg(feature = "avian3d")]
type Bodies<'w, 's> = Query<'w, 's, &'static mut avian3d::prelude::Position>;
#[cfg(not(feature = "avian3d"))]
type Bodies<'w, 's> = ();

#[cfg(feature = "avian3d")]
fn shift_bodies(bodies: &mut Bodies, by: Vec3) {
    // physics keeps its own places and would put the bodies back. What it
    // draws between two steps takes the move as a teleport and starts anew.
    for mut position in bodies.iter_mut() {
        position.0 -= by;
    }
}
#[cfg(not(feature = "avian3d"))]
fn shift_bodies(_: &mut Bodies, _: Vec3) {}

#[allow(clippy::too_many_arguments)]
fn shift(
    held: Option<Res<OriginHeld>>,
    maps: Query<&MapInfo>,
    mut origin: ResMut<WorldOrigin>,
    mut roots: Query<&mut Transform, Without<ChildOf>>,
    mut globals: Query<(&mut GlobalTransform, Has<StreamAnchor>, Has<Camera3d>)>,
    mut bodies: Bodies,
    mut meshes: Query<&mut NavMesh>,
    mut agents: Query<&mut NavAgent>,
    mut cuts: Query<&mut NavCuts>,
    mut minds: Query<&mut crate::behavior::MgeBehavior>,
    mut senses: Query<&mut crate::perception::Perception>,
    mut follows: Query<&mut FollowCamera>,
    mut effects: Query<&mut EffectState>,
    effect_files: Option<Res<Assets<MgeEffect>>>,
    mut commands: Commands,
) {
    if held.is_some() {
        return;
    }
    let distance = (maps.iter())
        .map(|map| map.settings.origin_distance)
        .fold(0.0, f32::max);
    // as the streaming: anchors come before the cameras
    if distance <= 0.0 {
        return;
    }
    let place = |(global, ..): (&GlobalTransform, bool, bool)| global.translation();
    let eye = (globals.iter().find(|(_, anchor, _)| *anchor).map(place))
        .or_else(|| globals.iter().find(|(.., camera)| *camera).map(place));
    let Some(by) = eye.and_then(|eye| shift_for(eye, distance)) else {
        return;
    };
    origin.offset += by.as_dvec3();
    for mut transform in &mut roots {
        transform.translation -= by;
    }
    // what reads a place before the transforms are passed on sees the new one
    for (mut global, ..) in &mut globals {
        let mut affine = global.affine();
        affine.translation -= bevy::math::Vec3A::from(by);
        *global = GlobalTransform::from(affine);
    }
    shift_bodies(&mut bodies, by);
    for mut mesh in &mut meshes {
        mesh.shift(by);
    }
    for mut agent in &mut agents {
        agent.shift(by);
    }
    for mut cut in &mut cuts {
        cut.shift(by);
    }
    for mut mind in &mut minds {
        mind.shift(by);
    }
    for mut perception in &mut senses {
        perception.shift(by);
    }
    for mut follow in &mut follows {
        follow.shift(by);
    }
    if let Some(files) = &effect_files {
        for mut effect in &mut effects {
            effect.shift(by, files);
        }
    }
    commands.trigger(OriginShifted { by });
}

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<WorldOrigin>().add_systems(
        PostUpdate,
        shift
            .before(bevy::transform::TransformSystems::Propagate)
            .before(crate::follow::FollowSystems),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_the_origin_nothing_moves() {
        assert_eq!(shift_for(Vec3::new(900.0, 50.0, 0.0), 1000.0), None);
        assert_eq!(shift_for(Vec3::new(5000.0, 0.0, 0.0), 0.0), None);
        // height does not count
        assert_eq!(shift_for(Vec3::new(0.0, 9000.0, 0.0), 1000.0), None);
    }

    #[test]
    fn the_shift_is_flat_and_in_whole_steps() {
        let by = shift_for(Vec3::new(1030.0, 80.0, -2010.0), 1000.0).unwrap();
        assert_eq!(by, Vec3::new(1024.0, 0.0, -1984.0));
    }

    #[test]
    fn places_survive_a_shift() {
        let origin = WorldOrigin {
            offset: DVec3::new(1024.0, 0.0, -1984.0),
        };
        let world = origin.to_world(Vec3::new(6.0, 2.0, -26.0));
        assert_eq!(world, DVec3::new(1030.0, 2.0, -2010.0));
        assert_eq!(origin.to_scene(world), Vec3::new(6.0, 2.0, -26.0));
    }
}
