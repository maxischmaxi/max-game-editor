//! A camera that follows an entity: around it, from above or from a
//! fixed angle.
//!
//! The editor puts a follow camera next to a camera and names what it
//! follows. The game turns and zooms it through [`CameraInput`]:
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use mge_runtime::prelude::*;
//! fn look(actions: Res<Actions>, mut camera: Single<&mut CameraInput>) {
//!     camera.rotate += actions.stick("look") * 0.003;
//!     camera.zoom += actions.axis("zoom");
//! }
//! ```
//!
//! With the `avian3d` feature the camera comes closer instead of
//! looking through a wall.

use bevy::prelude::*;
use mge_format::EntityId;
pub use mge_format::{FollowCameraDef, FollowMode};

use crate::game::MgeIndex;

/// The closest the camera gets, as a share of its distance.
pub const NEAREST: f32 = 0.25;
/// The farthest the camera gets, as a share of its distance.
pub const FARTHEST: f32 = 2.0;
/// How thick the camera is when it looks for walls.
pub const CAMERA_RADIUS: f32 = 0.2;

/// Makes the entity follow another one. Changing `def` takes effect at
/// once, an angle or the distance start over when their setting changed.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(CameraInput, Transform)]
pub struct FollowCamera {
    pub def: FollowCameraDef,
    /// What is followed. Found from `def.target`, or set by the game.
    pub target: Option<Entity>,
    /// Radians around the up axis.
    pub yaw: f32,
    /// Radians, looking down is positive.
    pub pitch: f32,
    pub distance: f32,
    /// The point looked at, behind the target by the smoothing.
    pivot: Option<Vec3>,
    applied: Option<FollowCameraDef>,
    linked: Option<EntityId>,
}

impl FollowCamera {
    /// Takes `by` from the place it looks at, the origin of the scene moved.
    pub(crate) fn shift(&mut self, by: Vec3) {
        self.pivot = self.pivot.map(|pivot| pivot - by);
    }

    pub fn new(def: FollowCameraDef) -> Self {
        Self {
            def,
            target: None,
            yaw: def.yaw.to_radians(),
            pitch: def.pitch.to_radians(),
            distance: def.distance,
            pivot: None,
            applied: None,
            linked: None,
        }
    }

    pub fn with_target(mut self, target: Entity) -> Self {
        self.target = Some(target);
        self
    }

    /// Jumps to the target instead of gliding there.
    pub fn snap(&mut self) {
        self.pivot = None;
    }

    /// Takes over settings that changed since the last look.
    fn settle(&mut self) {
        let def = self.def;
        let before = self.applied.replace(def);
        if before.is_none_or(|before| before.yaw != def.yaw || before.mode != def.mode) {
            self.yaw = def.yaw.to_radians();
        }
        if before.is_none_or(|before| before.pitch != def.pitch || before.mode != def.mode) {
            self.pitch = def.pitch.to_radians();
        }
        if before.is_none_or(|before| before.distance != def.distance) {
            self.distance = def.distance;
        }
    }

    /// Turns and zooms by what the game asked for.
    fn steer(&mut self, input: CameraInput) {
        let def = &self.def;
        if def.mode.turns() {
            self.yaw -= input.rotate.x;
            let (low, high) = (
                def.min_pitch.min(def.max_pitch),
                def.max_pitch.max(def.min_pitch),
            );
            self.pitch = (self.pitch + input.rotate.y)
                .clamp(low.max(-89.0).to_radians(), high.min(89.0).to_radians());
        }
        if !matches!(def.mode, FollowMode::Fixed | FollowMode::FirstPerson) {
            let base = def.distance.max(0.01);
            self.distance = (self.distance - input.zoom).clamp(base * NEAREST, base * FARTHEST);
        }
    }

    /// Where the camera looks from.
    pub fn rotation(&self) -> Quat {
        Quat::from_euler(EulerRot::YXZ, self.yaw, -self.pitch, 0.0)
    }
}

/// Holds every follow camera still while it is on, an editor wants that.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FollowPaused(pub bool);

/// How the game moves a [`FollowCamera`]. Taken and cleared each frame.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct CameraInput {
    /// Radians: x turns right, y looks further down.
    pub rotate: Vec2,
    /// Metres closer.
    pub zoom: f32,
}

/// How much of the way to the target the pivot goes in `dt`.
pub fn catch_up(smoothing: f32, dt: f32) -> f32 {
    if smoothing <= 1e-4 {
        1.0
    } else {
        1.0 - (-dt / smoothing).exp()
    }
}

/// A stick as a direction in the world, seen from the camera: up on the
/// stick is away from it.
pub fn camera_relative(camera: &Transform, input: Vec2) -> Vec3 {
    let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z).normalize_or_zero();
    let mut forward = flat(*camera.forward());
    if forward == Vec3::ZERO {
        // looking straight down, the top of the picture is ahead
        forward = flat(*camera.up());
    }
    let right = flat(*camera.right());
    (right * input.x + forward * input.y).clamp_length_max(1.0)
}

/// The systems that put the cameras behind their targets.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FollowSystems;

pub(crate) fn plugin(app: &mut App) {
    let running = |paused: Res<FollowPaused>| !paused.0;
    let before = bevy::transform::TransformSystems::Propagate;
    app.init_resource::<FollowPaused>();
    #[cfg(feature = "avian3d")]
    {
        // a game may leave the physics out
        use avian3d::collider_tree::ColliderTrees;
        let physics = resource_exists::<ColliderTrees>;
        app.add_systems(
            PostUpdate,
            (
                link,
                follow_walls.run_if(physics),
                follow.run_if(not(physics)),
            )
                .chain()
                .run_if(running)
                .in_set(FollowSystems)
                .before(before),
        );
    }
    #[cfg(not(feature = "avian3d"))]
    app.add_systems(
        PostUpdate,
        (link, follow)
            .chain()
            .run_if(running)
            .in_set(FollowSystems)
            .before(before),
    );
}

/// Finds the entity the editor named as target.
fn link(
    mut cameras: Query<(Entity, &mut FollowCamera)>,
    parents: Query<&ChildOf>,
    indexes: Query<&MgeIndex>,
) {
    for (entity, mut camera) in &mut cameras {
        if camera.linked == camera.def.target {
            continue;
        }
        let Some(wanted) = camera.def.target else {
            camera.linked = None;
            camera.target = None;
            continue;
        };
        let found = parents
            .iter_ancestors(entity)
            .find_map(|parent| indexes.get(parent).ok()?.get(wanted));
        // not there yet while the map still spawns
        if let Some(found) = found {
            camera.linked = Some(wanted);
            camera.target = Some(found);
            camera.pivot = None;
        }
    }
}

#[cfg(feature = "avian3d")]
type Walls<'w, 's> = (
    avian3d::prelude::SpatialQuery<'w, 's>,
    Query<'w, 's, &'static avian3d::prelude::ColliderOf>,
    Query<'w, 's, (), With<avian3d::prelude::Sensor>>,
);

/// How far the camera can go back from the pivot before it hits a wall.
#[cfg(feature = "avian3d")]
fn clear(walls: &Walls, pivot: Vec3, back: Dir3, distance: f32, target: Entity) -> f32 {
    use avian3d::prelude::*;

    let (query, holders, sensors) = walls;
    let shape = Collider::sphere(CAMERA_RADIUS);
    let config = ShapeCastConfig::from_max_distance(distance);
    let solid = |entity: Entity| {
        let body = holders.get(entity).map_or(entity, |holder| holder.body);
        entity != target && body != target && !sensors.contains(entity)
    };
    let filter = SpatialQueryFilter::default();
    query
        .cast_shape_predicate(
            &shape,
            pivot,
            Quat::IDENTITY,
            back,
            &config,
            &filter,
            &solid,
        )
        .map_or(distance, |hit| hit.distance.min(distance))
}

type Places<'w, 's> = ParamSet<
    'w,
    's,
    (
        bevy::transform::helper::TransformHelper<'static, 'static>,
        Query<'static, 'static, &'static mut Transform>,
    ),
>;
type Cameras<'w, 's> = Query<'w, 's, (Entity, &'static mut FollowCamera, &'static mut CameraInput)>;

/// Follows where nothing can be in the way.
fn follow(time: Res<Time>, cameras: Cameras, transforms: Places) {
    advance(
        time.delta_secs(),
        cameras,
        transforms,
        |_, _, distance, _| distance,
    );
}

/// Follows and comes closer in front of walls.
#[cfg(feature = "avian3d")]
fn follow_walls(time: Res<Time>, cameras: Cameras, transforms: Places, walls: Walls) {
    advance(
        time.delta_secs(),
        cameras,
        transforms,
        |pivot, back, distance, target| clear(&walls, pivot, back, distance, target),
    );
}

fn advance(
    dt: f32,
    mut cameras: Cameras,
    mut transforms: Places,
    clear: impl Fn(Vec3, Dir3, f32, Entity) -> f32,
) {
    for (entity, mut camera, mut input) in &mut cameras {
        let input = std::mem::take(&mut *input);
        if camera.applied != Some(camera.def) {
            camera.settle();
        }
        if input != CameraInput::default() {
            camera.steer(input);
        }
        let Some(target) = camera.target.filter(|target| *target != entity) else {
            continue;
        };
        let Ok(place) = transforms.p0().compute_global_transform(target) else {
            continue;
        };
        let aim = place.translation() + Vec3::Y * camera.def.height;
        let eyes = camera.def.mode == FollowMode::FirstPerson;
        let pivot = match camera.pivot {
            // eyes that lag behind their head make the picture swim
            Some(pivot) if !eyes => pivot.lerp(aim, catch_up(camera.def.smoothing, dt)),
            _ => aim,
        };
        if camera.pivot != Some(pivot) {
            camera.pivot = Some(pivot);
        }
        let rotation = camera.rotation();
        let back = rotation * Vec3::Z;
        let mut from = pivot;
        let mut distance = if eyes { 0.0 } else { camera.distance };
        let side = camera.def.side;
        if camera.def.mode == FollowMode::Shoulder && side != 0.0 {
            let out = rotation * Vec3::X * side.signum();
            let mut reach = side.abs();
            if camera.def.collide
                && let Ok(out) = Dir3::new(out)
            {
                reach = clear(pivot, out, reach, target);
            }
            from += out * reach;
        }
        if camera.def.collide
            && distance > 0.0
            && let Ok(back) = Dir3::new(back)
        {
            distance = clear(from, back, distance, target);
        }
        let next = Transform::from_translation(from + back * distance).with_rotation(rotation);
        if let Ok(mut transform) = transforms.p1().get_mut(entity)
            && *transform != next
        {
            *transform = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(mode: FollowMode) -> FollowCamera {
        let mut camera = FollowCamera::new(FollowCameraDef { mode, ..default() });
        camera.settle();
        camera
    }

    #[test]
    fn the_camera_looks_at_its_pivot() {
        let camera = camera(FollowMode::Orbit);
        let back = camera.rotation() * Vec3::Z;
        let placed =
            Transform::from_translation(back * camera.distance).with_rotation(camera.rotation());
        assert!((placed.forward().as_vec3() + back).length() < 1e-5);
        // a positive pitch looks down from above
        assert!(placed.translation.y > 0.0);
    }

    #[test]
    fn pitch_and_zoom_stay_in_range() {
        let mut camera = camera(FollowMode::Orbit);
        let far = CameraInput {
            rotate: Vec2::new(0.0, 10.0),
            zoom: -1000.0,
        };
        camera.steer(far);
        assert!((camera.pitch - camera.def.max_pitch.to_radians()).abs() < 1e-5);
        assert_eq!(camera.distance, camera.def.distance * FARTHEST);
        camera.steer(CameraInput {
            rotate: Vec2::new(0.0, -10.0),
            zoom: 1000.0,
        });
        assert!((camera.pitch - camera.def.min_pitch.to_radians()).abs() < 1e-5);
        assert_eq!(camera.distance, camera.def.distance * NEAREST);
    }

    #[test]
    fn only_an_orbit_turns() {
        let turn = CameraInput {
            rotate: Vec2::new(0.5, 0.2),
            zoom: 1.0,
        };
        let mut above = camera(FollowMode::TopDown);
        let before = above.clone();
        above.steer(turn);
        assert_eq!((above.yaw, above.pitch), (before.yaw, before.pitch));
        assert!(above.distance < before.distance);
        let mut fixed = camera(FollowMode::Fixed);
        let before = fixed.clone();
        fixed.steer(turn);
        assert_eq!(fixed, before);
    }

    #[test]
    fn eyes_and_a_shoulder_turn_like_an_orbit() {
        let turn = CameraInput {
            rotate: Vec2::new(0.5, 0.2),
            zoom: 1.0,
        };
        let mut eyes = camera(FollowMode::FirstPerson);
        let before = eyes.clone();
        eyes.steer(turn);
        assert_eq!(eyes.yaw, before.yaw - 0.5);
        assert_eq!(eyes.pitch, before.pitch + 0.2);
        // nothing to zoom at no distance
        assert_eq!(eyes.distance, before.distance);
        let mut shoulder = camera(FollowMode::Shoulder);
        let before = shoulder.clone();
        shoulder.steer(turn);
        assert_eq!(shoulder.yaw, before.yaw - 0.5);
        assert!(shoulder.distance < before.distance);
    }

    #[test]
    fn a_changed_setting_starts_over() {
        let mut camera = camera(FollowMode::Orbit);
        camera.steer(CameraInput {
            rotate: Vec2::new(1.0, 0.1),
            zoom: 2.0,
        });
        let (yaw, pitch) = (camera.yaw, camera.pitch);
        // the distance changes, where the player looked stays
        camera.def.distance = 10.0;
        camera.settle();
        assert_eq!(camera.distance, 10.0);
        assert_eq!((camera.yaw, camera.pitch), (yaw, pitch));
        camera.def.yaw = 90.0;
        camera.settle();
        assert_eq!(camera.yaw, 90f32.to_radians());
        assert_eq!(camera.pitch, pitch);
    }

    #[test]
    fn smoothing_does_not_depend_on_the_frame_rate() {
        let whole = catch_up(0.12, 0.1);
        let halves = 1.0 - (1.0 - catch_up(0.12, 0.05)).powi(2);
        assert!((whole - halves).abs() < 1e-5);
        assert_eq!(catch_up(0.0, 0.016), 1.0);
    }

    #[test]
    fn a_stick_moves_away_from_the_camera() {
        let behind = Transform::from_xyz(0.0, 3.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y);
        assert!((camera_relative(&behind, Vec2::Y) - Vec3::NEG_Z).length() < 1e-5);
        assert!((camera_relative(&behind, Vec2::X) - Vec3::X).length() < 1e-5);
        let side = Transform::from_xyz(5.0, 3.0, 0.0).looking_at(Vec3::ZERO, Vec3::Y);
        assert!((camera_relative(&side, Vec2::Y) - Vec3::NEG_X).length() < 1e-5);
        // straight down the top of the picture is ahead
        let above = Transform::from_xyz(0.0, 9.0, 0.0).looking_at(Vec3::ZERO, Vec3::NEG_Z);
        assert!((camera_relative(&above, Vec2::Y) - Vec3::NEG_Z).length() < 1e-5);
        assert!(camera_relative(&behind, Vec2::new(3.0, 3.0)).length() <= 1.0 + 1e-5);
    }
}
