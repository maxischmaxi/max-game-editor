//! Curves drawn into a map and entities that move along them.
//!
//! A [`Path`] is measured in its own space: distances are metres along
//! the curve as it was drawn. A [`PathFollower`] moves at its speed in
//! world metres, also along a path that is scaled.
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use mge_runtime::prelude::*;
//! fn done(event: On<PathEnded>) {
//!     info!("{} is at the end of its path", event.entity);
//! }
//! ```
//!
//! A follower sets its transform every frame, a dynamic body fights that.
//! A kinematic body without a parent is given velocities instead, which
//! bring it where the path is a frame later: the physics moves it, and what
//! stands on it is carried along.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
pub use mge_format::{PathAlign, PathCurve, PathDef, PathEnd, PathFollowerDef};

use crate::controller::yaw_towards;

/// Samples taken between two points of a smooth path.
pub const STEPS: usize = 16;

/// A spot on a measured path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub distance: f32,
    pub position: Vec3,
    /// Unit length, zero only on a path without length.
    pub tangent: Vec3,
}

/// A curve through the points of its definition.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(Transform)]
pub struct Path {
    def: PathDef,
    table: Vec<Sample>,
    /// The distance at which each point lies.
    marks: Vec<f32>,
    length: f32,
}

/// A point of a round curve through `b` and `c`.
fn catmull_rom(a: Vec3, b: Vec3, c: Vec3, d: Vec3, t: f32) -> Vec3 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * (2.0 * b
        + (c - a) * t
        + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
        + (3.0 * b - a - 3.0 * c + d) * t3)
}

impl Path {
    pub fn new(def: PathDef) -> Self {
        let points = &def.points;
        let count = points.len();
        let mut spots: Vec<Vec3> = Vec::new();
        // the sample at which each point lies
        let mut at = Vec::new();
        if count >= 2 {
            let segments = if def.closed { count } else { count - 1 };
            let point = |index: isize| match def.closed {
                true => points[index.rem_euclid(count as isize) as usize],
                false => points[index.clamp(0, count as isize - 1) as usize],
            };
            let steps = match def.curve {
                PathCurve::Smooth => STEPS,
                PathCurve::Straight => 1,
            };
            for segment in 0..segments as isize {
                at.push(spots.len());
                let (a, b, c, d) = (
                    point(segment - 1),
                    point(segment),
                    point(segment + 1),
                    point(segment + 2),
                );
                for step in 0..steps {
                    spots.push(catmull_rom(a, b, c, d, step as f32 / steps as f32));
                }
            }
            if !def.closed {
                at.push(spots.len());
            }
            spots.push(point(segments as isize));
        }
        let mut table: Vec<Sample> = Vec::with_capacity(spots.len());
        let mut length = 0.0;
        for (index, spot) in spots.iter().enumerate() {
            if index > 0 {
                length += spot.distance(spots[index - 1]);
            }
            table.push(Sample {
                distance: length,
                position: *spot,
                tangent: Vec3::ZERO,
            });
        }
        // a point of a smooth curve looks from the sample before to the one after
        let last = spots.len().saturating_sub(1);
        for index in 0..spots.len() {
            let (before, after) = match def.curve {
                PathCurve::Straight => (index, (index + 1).min(last)),
                PathCurve::Smooth if def.closed && (index == 0 || index == last) => (last - 1, 1),
                PathCurve::Smooth => (index.saturating_sub(1), (index + 1).min(last)),
            };
            let mut tangent = (spots[after] - spots[before]).normalize_or_zero();
            if tangent == Vec3::ZERO && index > 0 {
                tangent = table[index - 1].tangent;
            }
            table[index].tangent = tangent;
        }
        if length <= 0.0 {
            table.clear();
            at.clear();
        }
        let marks = at.iter().map(|index| table[*index].distance).collect();
        Self {
            def,
            table,
            marks,
            length,
        }
    }

    pub fn def(&self) -> &PathDef {
        &self.def
    }

    /// Metres from the first point to the last, or once around.
    pub fn length(&self) -> f32 {
        self.length
    }

    pub fn closed(&self) -> bool {
        self.def.closed
    }

    /// The points the path was drawn through.
    pub fn points(&self) -> &[Vec3] {
        &self.def.points
    }

    /// The measured curve, to draw it.
    pub fn samples(&self) -> &[Sample] {
        &self.table
    }

    /// The distance at which a point lies, nothing on an empty path.
    pub fn point_distance(&self, point: usize) -> Option<f32> {
        self.marks.get(point).copied()
    }

    /// A distance brought onto the path: around a closed one, to the
    /// ends of an open one.
    pub fn wrap(&self, distance: f32) -> f32 {
        match self.def.closed && self.length > 0.0 {
            true => distance.rem_euclid(self.length),
            false => distance.clamp(0.0, self.length),
        }
    }

    /// The samples around a distance and how far between them it lies.
    fn around(&self, distance: f32) -> Option<(&Sample, &Sample, f32)> {
        let distance = self.wrap(distance);
        let after = self
            .table
            .partition_point(|sample| sample.distance < distance)
            .clamp(1, self.table.len().checked_sub(1)?);
        let (a, b) = (&self.table[after - 1], &self.table[after]);
        let span = b.distance - a.distance;
        let share = if span > 0.0 {
            (distance - a.distance) / span
        } else {
            0.0
        };
        Some((a, b, share))
    }

    /// Where the path is after `distance` metres, zero on an empty path.
    pub fn position(&self, distance: f32) -> Vec3 {
        (self.around(distance)).map_or(Vec3::ZERO, |(a, b, share)| {
            a.position.lerp(b.position, share)
        })
    }

    /// Where the path heads after `distance` metres, unit length.
    pub fn tangent(&self, distance: f32) -> Vec3 {
        let Some((a, b, share)) = self.around(distance) else {
            return Vec3::ZERO;
        };
        match self.def.curve {
            PathCurve::Straight => a.tangent,
            PathCurve::Smooth => a
                .tangent
                .lerp(b.tangent, share)
                .try_normalize()
                .unwrap_or(a.tangent),
        }
    }

    /// The distance at which the path comes closest to a point.
    pub fn nearest(&self, point: Vec3) -> f32 {
        let mut best = (f32::INFINITY, 0.0);
        for pair in self.table.windows(2) {
            let along = pair[1].position - pair[0].position;
            let share = ((point - pair[0].position).dot(along) / along.length_squared().max(1e-12))
                .clamp(0.0, 1.0);
            let off = (pair[0].position + along * share).distance_squared(point);
            if off < best.0 {
                best = (
                    off,
                    pair[0].distance + (pair[1].distance - pair[0].distance) * share,
                );
            }
        }
        best.1
    }

    /// Moves on from `from` by `by` metres, backwards when negative.
    pub fn advance(&self, from: f32, by: f32, end: PathEnd) -> Advance {
        let length = self.length;
        let mut out = Advance {
            distance: from,
            passed: Vec::new(),
            ended: false,
            turned: false,
        };
        if length <= 0.0 || by == 0.0 {
            return out;
        }
        let forward = by > 0.0;
        // the points between two distances, in the order they are met
        let mut pass = |low: f32, high: f32, open_low: bool, open_high: bool, forward: bool| {
            let inside = |mark: f32| {
                (if open_low { mark > low } else { mark >= low })
                    && (if open_high { mark < high } else { mark <= high })
            };
            let found = self
                .marks
                .iter()
                .enumerate()
                .filter(|(_, mark)| inside(**mark))
                .map(|(point, _)| point);
            match forward {
                true => out.passed.extend(found),
                false => out.passed.extend(found.rev()),
            }
        };
        let by = by.clamp(-length, length);
        let target = from + by;
        let inside = (0.0..=length).contains(&target);
        let around = self.def.closed || end == PathEnd::Loop;
        let distance = if inside {
            match forward {
                true => pass(from, target, true, false, true),
                false => pass(target, from, false, true, false),
            }
            target
        } else if around {
            match forward {
                true => {
                    pass(from, length, true, false, true);
                    pass(0.0, target - length, false, false, true);
                    target - length
                }
                false => {
                    pass(0.0, from, false, true, false);
                    pass(target + length, length, false, false, false);
                    target + length
                }
            }
        } else if end == PathEnd::PingPong {
            out.turned = true;
            match forward {
                true => {
                    pass(from, length, true, false, true);
                    pass(2.0 * length - target, length, false, true, false);
                    2.0 * length - target
                }
                false => {
                    pass(0.0, from, false, true, false);
                    pass(0.0, -target, true, false, true);
                    -target
                }
            }
        } else {
            out.ended = true;
            match forward {
                true => pass(from, length, true, false, true),
                false => pass(0.0, from, false, true, false),
            }
            if forward { length } else { 0.0 }
        };
        out.distance = distance;
        out
    }
}

/// What happened on a step along a path.
#[derive(Debug, Clone, PartialEq)]
pub struct Advance {
    pub distance: f32,
    /// The points passed, in the order they were met.
    pub passed: Vec<usize>,
    /// It reached an end it stops at.
    pub ended: bool,
    /// It turned around at an end.
    pub turned: bool,
}

/// Moves the entity along a path.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(Transform)]
pub struct PathFollower {
    pub path: Entity,
    /// World metres a second, backwards when negative.
    pub speed: f32,
    /// Where it sets off, as a share of the path. Read when it is
    /// spawned and while paths stand still.
    pub start: f32,
    /// Metres along the path, in the path's own space.
    pub distance: f32,
    pub end: PathEnd,
    pub align: PathAlign,
    /// Off the path: x to the right, y up, z ahead.
    pub offset: Vec3,
    pub playing: bool,
    placed: bool,
}

impl PathFollower {
    pub fn new(path: Entity, def: PathFollowerDef) -> Self {
        Self {
            path,
            speed: def.speed,
            start: def.start,
            distance: 0.0,
            end: def.end,
            align: def.align,
            offset: def.offset,
            playing: def.autoplay,
            placed: false,
        }
    }

    /// Takes the settings of a definition, where it is stays.
    pub fn set(&mut self, def: PathFollowerDef) {
        self.speed = def.speed;
        self.start = def.start;
        self.end = def.end;
        self.align = def.align;
        self.offset = def.offset;
    }
}

/// The follower reached the end of its path and stands there.
/// Also sent just before one that despawns at the end is gone.
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq)]
pub struct PathEnded {
    pub entity: Entity,
}

/// The follower passed a point of its path.
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq)]
pub struct PathPointPassed {
    pub entity: Entity,
    pub point: usize,
}

/// Whether followers move. While they do not they stand at their start.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct PathsRunning(pub bool);

impl Default for PathsRunning {
    fn default() -> Self {
        Self(true)
    }
}

/// Asks the paths of the map, in world space.
#[derive(SystemParam)]
pub struct Paths<'w, 's> {
    paths: Query<'w, 's, (&'static Path, &'static GlobalTransform)>,
}

impl Paths<'_, '_> {
    /// Where a path is after `distance` metres of its own measure.
    pub fn position(&self, path: Entity, distance: f32) -> Option<Vec3> {
        let (path, place) = self.paths.get(path).ok()?;
        (path.length() > 0.0).then(|| place.transform_point(path.position(distance)))
    }

    /// How long a path is in the world.
    pub fn length(&self, path: Entity) -> Option<f32> {
        let (path, place) = self.paths.get(path).ok()?;
        let spots = path.samples().windows(2);
        Some(
            spots
                .map(|pair| {
                    place
                        .affine()
                        .transform_vector3(pair[1].position - pair[0].position)
                        .length()
                })
                .sum(),
        )
    }

    /// The distance at which a path comes closest to a point.
    pub fn nearest(&self, path: Entity, point: Vec3) -> Option<f32> {
        let (path, place) = self.paths.get(path).ok()?;
        Some(path.nearest(place.affine().inverse().transform_point3(point)))
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<PathsRunning>().add_systems(
        PostUpdate,
        follow.before(bevy::transform::TransformSystems::Propagate),
    );
}

fn follow(
    time: Res<Time>,
    running: Res<PathsRunning>,
    paths: Query<(&Path, &GlobalTransform)>,
    parents: Query<&GlobalTransform>,
    mut followers: Query<(Entity, &mut PathFollower, &mut Transform, Option<&ChildOf>)>,
    #[cfg(feature = "avian3d")] mut driven: Query<Driven>,
    mut commands: Commands,
) {
    for (entity, mut follower, mut transform, parent) in &mut followers {
        #[cfg(feature = "avian3d")]
        let jumped = !follower.placed;
        let Ok((path, place)) = paths.get(follower.path) else {
            continue;
        };
        if path.length() <= 0.0 {
            continue;
        }
        let place = place.affine();
        if !running.0 || !follower.placed {
            let start = follower.start.clamp(0.0, 1.0) * path.length();
            if follower.distance != start || !follower.placed {
                follower.distance = start;
                follower.placed = true;
            }
        }
        if running.0 && follower.playing && follower.speed != 0.0 {
            // a scaled path is longer in the world than in its own space
            let stretch = place
                .transform_vector3(path.tangent(follower.distance))
                .length()
                .max(1e-6);
            let step = path.advance(
                follower.distance,
                follower.speed * time.delta_secs() / stretch,
                follower.end,
            );
            follower.distance = step.distance;
            if step.turned {
                follower.speed = -follower.speed;
            }
            for point in step.passed {
                commands.trigger(PathPointPassed { entity, point });
            }
            if step.ended {
                follower.playing = false;
                commands.trigger(PathEnded { entity });
                if follower.end == PathEnd::Despawn {
                    commands.entity(entity).despawn();
                    continue;
                }
            }
        }

        let ahead = path.tangent(follower.distance);
        let right = ahead.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
        let up = right.cross(ahead);
        let offset = follower.offset;
        let local =
            path.position(follower.distance) + right * offset.x + up * offset.y + ahead * offset.z;
        let world = place.transform_point3(local);
        let heading = place.transform_vector3(ahead).normalize_or_zero();
        let turned = match follower.align {
            PathAlign::None => None,
            PathAlign::Yaw => yaw_towards(heading).map(Quat::from_rotation_y),
            PathAlign::Full => {
                let up = place
                    .transform_vector3(Vec3::Y)
                    .try_normalize()
                    .unwrap_or(Vec3::Y);
                (heading != Vec3::ZERO)
                    .then(|| Transform::IDENTITY.looking_to(heading, up).rotation)
            }
        };
        // the pose is in the world, the transform in the parent's space
        let parent = parent.and_then(|parent| parents.get(parent.parent()).ok());
        let (translation, rotation) = match parent {
            Some(parent) => {
                let (_, turn, _) = parent.to_scale_rotation_translation();
                (
                    parent.affine().inverse().transform_point3(world),
                    turned.map(|turned| turn.inverse() * turned),
                )
            }
            None => (world, turned),
        };
        #[cfg(feature = "avian3d")]
        if parent.is_none()
            && running.0
            && !jumped
            && let Ok(body) = driven.get_mut(entity)
            && drive(body, translation, rotation, time.delta_secs())
        {
            continue;
        }
        if transform.translation != translation {
            transform.translation = translation;
        }
        if let Some(rotation) = rotation
            && transform.rotation != rotation
        {
            transform.rotation = rotation;
        }
    }
}

#[cfg(feature = "avian3d")]
type Driven<'a> = (
    &'a avian3d::prelude::RigidBody,
    &'a avian3d::prelude::Position,
    &'a avian3d::prelude::Rotation,
    &'a mut avian3d::prelude::LinearVelocity,
    &'a mut avian3d::prelude::AngularVelocity,
);

/// Gives a kinematic body the velocities that bring it to a pose in `dt`.
/// False for any other body, its transform is set then.
#[cfg(feature = "avian3d")]
fn drive(
    (body, place, turn, mut linear, mut angular): (
        &avian3d::prelude::RigidBody,
        &avian3d::prelude::Position,
        &avian3d::prelude::Rotation,
        Mut<avian3d::prelude::LinearVelocity>,
        Mut<avian3d::prelude::AngularVelocity>,
    ),
    to: Vec3,
    rotation: Option<Quat>,
    dt: f32,
) -> bool {
    if !body.is_kinematic() || dt <= 0.0 {
        return false;
    }
    let speed = (to - place.0) / dt;
    if linear.0 != speed {
        linear.0 = speed;
    }
    let spin = rotation.map_or(Vec3::ZERO, |rotation| {
        let mut change = rotation * turn.0.inverse();
        // the short way round
        if change.w < 0.0 {
            change = -change;
        }
        change.to_scaled_axis() / dt
    });
    if angular.0 != spin {
        angular.0 = spin;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(points: &[Vec3], closed: bool, curve: PathCurve) -> Path {
        Path::new(PathDef {
            points: points.to_vec(),
            closed,
            curve,
            ..default()
        })
    }

    const CORNER: [Vec3; 3] = [
        Vec3::ZERO,
        Vec3::new(4.0, 0.0, 0.0),
        Vec3::new(4.0, 0.0, 3.0),
    ];
    const SQUARE: [Vec3; 4] = [
        Vec3::ZERO,
        Vec3::new(4.0, 0.0, 0.0),
        Vec3::new(4.0, 0.0, 4.0),
        Vec3::new(0.0, 0.0, 4.0),
    ];

    fn near(found: Vec3, wanted: Vec3) {
        assert!(found.distance(wanted) < 1e-3, "{found} is not {wanted}");
    }

    #[test]
    fn a_straight_path_measures_its_length() {
        let path = path(&CORNER, false, PathCurve::Straight);
        assert_eq!(path.length(), 7.0);
        near(path.position(2.0), Vec3::new(2.0, 0.0, 0.0));
        near(path.position(5.0), Vec3::new(4.0, 0.0, 1.0));
        near(path.tangent(2.0), Vec3::X);
        near(path.tangent(5.0), Vec3::Z);
        assert_eq!(path.point_distance(1), Some(4.0));
        assert_eq!(path.point_distance(2), Some(7.0));
    }

    #[test]
    fn a_smooth_path_passes_its_points() {
        let points = [
            Vec3::ZERO,
            Vec3::new(3.0, 1.0, 0.0),
            Vec3::new(5.0, 0.0, 4.0),
            Vec3::new(9.0, 2.0, 3.0),
        ];
        for closed in [false, true] {
            let path = path(&points, closed, PathCurve::Smooth);
            for (index, point) in points.iter().enumerate() {
                near(path.position(path.point_distance(index).unwrap()), *point);
            }
            assert!(
                path.length()
                    > points
                        .windows(2)
                        .map(|pair| pair[0].distance(pair[1]))
                        .sum()
            );
        }
    }

    #[test]
    fn distance_sampling_is_uniform() {
        // unevenly spaced points, the curve runs fast and slow in t
        let points = [
            Vec3::ZERO,
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(8.0, 0.0, 2.0),
            Vec3::new(10.0, 0.0, 8.0),
        ];
        let path = path(&points, false, PathCurve::Smooth);
        let step = path.length() / 200.0;
        for index in 0..200 {
            let (a, b) = (
                path.position(index as f32 * step),
                path.position((index + 1) as f32 * step),
            );
            let moved = a.distance(b);
            assert!(
                (moved / step - 1.0).abs() < 0.03,
                "step {index} moved {moved} of {step}"
            );
            assert!((path.tangent(index as f32 * step).length() - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn a_closed_path_wraps() {
        let path = path(&SQUARE, true, PathCurve::Straight);
        assert_eq!(path.length(), 16.0);
        near(path.position(17.0), Vec3::new(1.0, 0.0, 0.0));
        near(path.position(-1.0), Vec3::new(0.0, 0.0, 1.0));
        near(path.position(16.0), Vec3::ZERO);
        let smooth = Path::new(PathDef {
            curve: PathCurve::Smooth,
            ..path.def().clone()
        });
        near(smooth.position(smooth.length() + 0.5), smooth.position(0.5));
        // the curve does not kink where it closes
        assert!(
            smooth
                .tangent(0.0)
                .dot(smooth.tangent(smooth.length() - 0.01))
                > 0.99
        );
    }

    #[test]
    fn an_open_path_clamps() {
        let path = path(&CORNER, false, PathCurve::Straight);
        near(path.position(-3.0), Vec3::ZERO);
        near(path.position(99.0), CORNER[2]);
        near(path.tangent(99.0), Vec3::Z);
    }

    #[test]
    fn nearest_finds_the_distance() {
        let path = path(&CORNER, false, PathCurve::Straight);
        assert!((path.nearest(Vec3::new(1.5, 2.0, -1.0)) - 1.5).abs() < 1e-4);
        assert!((path.nearest(Vec3::new(6.0, 0.0, 2.0)) - 6.0).abs() < 1e-4);
        assert_eq!(path.nearest(Vec3::new(-5.0, 0.0, 0.0)), 0.0);
    }

    #[test]
    fn fewer_than_two_points_is_empty() {
        for points in [&[][..], &[Vec3::ONE][..], &[Vec3::ONE, Vec3::ONE][..]] {
            let path = path(points, false, PathCurve::Smooth);
            assert_eq!(path.length(), 0.0);
            assert_eq!(path.position(1.0), Vec3::ZERO);
            assert_eq!(path.tangent(1.0), Vec3::ZERO);
            assert_eq!(path.nearest(Vec3::X), 0.0);
            assert_eq!(path.advance(0.0, 1.0, PathEnd::Loop).distance, 0.0);
        }
    }

    #[test]
    fn a_step_tells_what_it_passed() {
        let open = path(&CORNER, false, PathCurve::Straight);
        let step = open.advance(3.5, 1.0, PathEnd::Stop);
        assert_eq!(
            (step.distance, step.passed.as_slice(), step.ended),
            (4.5, &[1][..], false)
        );
        let step = open.advance(6.5, 1.0, PathEnd::Stop);
        assert_eq!(
            (step.distance, step.passed.as_slice(), step.ended),
            (7.0, &[2][..], true)
        );
        let step = open.advance(6.5, 1.0, PathEnd::Loop);
        assert_eq!(
            (step.distance, step.passed.as_slice(), step.ended),
            (0.5, &[2, 0][..], false)
        );
        let step = open.advance(6.5, 4.0, PathEnd::PingPong);
        assert_eq!(
            (step.distance, step.passed.as_slice(), step.turned),
            (3.5, &[2, 1][..], true)
        );
        let step = open.advance(0.5, -1.0, PathEnd::PingPong);
        assert_eq!(
            (step.distance, step.passed.as_slice(), step.turned),
            (0.5, &[0][..], true)
        );
        let step = open.advance(4.5, -1.0, PathEnd::Stop);
        assert_eq!((step.distance, step.passed.as_slice()), (3.5, &[1][..]));

        let closed = path(&SQUARE, true, PathCurve::Straight);
        let step = closed.advance(15.5, 1.0, PathEnd::Stop);
        assert_eq!(
            (step.distance, step.passed.as_slice(), step.ended),
            (0.5, &[0][..], false)
        );
        let step = closed.advance(0.5, -5.0, PathEnd::Stop);
        assert_eq!((step.distance, step.passed.as_slice()), (11.5, &[0, 3][..]));
    }
}
