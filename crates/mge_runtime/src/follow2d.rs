//! The camera of a 2d map: it follows an entity with a dead zone, stays
//! inside bounds and can draw pixel art pixel perfect.
//!
//! The editor puts [`Follow2d`] next to an orthographic camera. With pixels
//! per unit set, the camera shows as much of the world as fits a whole
//! number of screen pixels for every pixel of the pictures, and moves only
//! by whole screen pixels. The game can change the target at any time:
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use mge_runtime::prelude::*;
//! fn follow_the_boss(boss: Single<Entity, With<Name>>, mut camera: Single<&mut Follow2d>) {
//!     camera.target = Some(*boss);
//! }
//! ```

use bevy::camera::{Projection, ScalingMode};
use bevy::prelude::*;
pub use mge_format::Follow2dDef;
use mge_format::{CameraDef, EntityId};

use crate::follow::FollowSystems;
use crate::{MgeCamera, game::MgeIndex};

/// Makes the camera follow `target`. The height of the view comes from the
/// orthographic camera the editor placed, 10 world units without one.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(Transform)]
pub struct Follow2d {
    pub def: Follow2dDef,
    /// What is followed. Found from `def.target`, or set by the game.
    pub target: Option<Entity>,
    /// The middle of the view without the snapping to pixels.
    centre: Option<Vec2>,
    linked: Option<EntityId>,
}

impl Follow2d {
    pub fn new(def: Follow2dDef) -> Self {
        Self {
            def,
            target: None,
            centre: None,
            linked: None,
        }
    }

    /// Jumps to the target instead of catching up with it.
    pub fn snap(&mut self) {
        self.centre = None;
    }
}

pub(crate) fn plugin(app: &mut App) {
    let running = |paused: Res<crate::follow::FollowPaused>| !paused.0;
    app.add_systems(
        PostUpdate,
        (link, follow)
            .chain()
            .run_if(running)
            .in_set(FollowSystems)
            .before(bevy::transform::TransformSystems::Propagate),
    );
}

/// Finds the entity the editor named as target.
fn link(
    mut cameras: Query<(Entity, &mut Follow2d)>,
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
        if let Some(found) = found {
            camera.linked = Some(wanted);
            camera.target = Some(found);
            camera.centre = None;
        }
    }
}

type Places<'w, 's> = ParamSet<
    'w,
    's,
    (
        bevy::transform::helper::TransformHelper<'static, 'static>,
        Query<'static, 'static, &'static mut Transform>,
    ),
>;

fn follow(
    time: Res<Time>,
    mut cameras: Query<(
        Entity,
        &mut Follow2d,
        &Camera,
        Option<&MgeCamera>,
        Option<&mut Projection>,
    )>,
    mut places: Places,
) {
    for (entity, mut camera, view, placed, projection) in &mut cameras {
        let screen = view
            .physical_viewport_size()
            .unwrap_or(UVec2::new(1280, 720))
            .as_vec2();
        let def = camera.def;
        let placed = match placed {
            Some(MgeCamera(CameraDef::Orthographic { height })) => *height,
            _ => 10.0,
        };
        // how much of the world shows, a whole zoom for pixel art
        let zoom = def.zoom(placed, screen.y);
        let height = if def.pixels_per_unit > 0.0 {
            screen.y / (zoom * def.pixels_per_unit)
        } else {
            placed
        };
        if let Some(mut projection) = projection
            && let Projection::Orthographic(ortho) = &mut *projection
        {
            let same = matches!(ortho.scaling_mode,
                ScalingMode::FixedVertical { viewport_height } if viewport_height == height);
            if !same {
                ortho.scaling_mode = ScalingMode::FixedVertical {
                    viewport_height: height,
                };
            }
        }
        let size = Vec2::new(height * screen.x / screen.y.max(1.0), height);
        let target = camera
            .target
            .filter(|target| *target != entity)
            .and_then(|target| places.p0().compute_global_transform(target).ok());
        let Some(target) = target else {
            continue;
        };
        let target = target.translation().truncate();
        let now = camera.centre.unwrap_or(target + def.offset);
        let aim = def.bound(def.aim(now, target), size);
        let share = crate::follow::catch_up(def.smoothing, time.delta_secs());
        let centre = def.bound(now.lerp(aim, share), size);
        camera.centre = Some(centre);
        let shown = def.snap(centre, zoom);
        if let Ok(mut transform) = places.p1().get_mut(entity) {
            transform.translation.x = shown.x;
            transform.translation.y = shown.y;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::transform::TransformPlugin));
        app.init_resource::<crate::follow::FollowPaused>();
        plugin(&mut app);
        app
    }

    #[test]
    fn the_camera_catches_up_and_snaps_to_pixels() {
        let mut app = app();
        let target = app
            .world_mut()
            .spawn(Transform::from_xyz(5.03, 0.2, 0.0))
            .id();
        let def = Follow2dDef {
            smoothing: 0.0,
            dead_zone: Vec2::ZERO,
            pixels_per_unit: 16.0,
            ..Follow2dDef::default()
        };
        let mut follow = Follow2d::new(def);
        follow.target = Some(target);
        let camera = app
            .world_mut()
            .spawn((
                follow,
                Camera::default(),
                MgeCamera(CameraDef::Orthographic { height: 10.0 }),
                Projection::Orthographic(OrthographicProjection::default_2d()),
                Transform::from_xyz(0.0, 0.0, 100.0),
            ))
            .id();
        app.update();
        let place = app.world().get::<Transform>(camera).unwrap().translation;
        // 720 screen pixels, 10 units of 16 pixels: 4 screen pixels to a pixel
        assert_eq!(place, Vec3::new(5.03125, 0.203125, 100.0));
        let Some(Projection::Orthographic(ortho)) = app.world().get::<Projection>(camera) else {
            panic!("orthographic");
        };
        assert!(matches!(
            ortho.scaling_mode,
            ScalingMode::FixedVertical { viewport_height } if viewport_height == 720.0 / 64.0
        ));
    }

    #[test]
    fn the_dead_zone_holds_the_camera() {
        let mut app = app();
        let target = app
            .world_mut()
            .spawn(Transform::from_xyz(0.0, 0.0, 0.0))
            .id();
        let mut follow = Follow2d::new(Follow2dDef {
            smoothing: 0.0,
            ..Follow2dDef::default()
        });
        follow.target = Some(target);
        let camera = app.world_mut().spawn((follow, Camera::default())).id();
        app.update();
        app.world_mut()
            .get_mut::<Transform>(target)
            .unwrap()
            .translation
            .x = 0.8;
        app.update();
        assert_eq!(
            app.world().get::<Transform>(camera).unwrap().translation.x,
            0.0
        );
        app.world_mut()
            .get_mut::<Transform>(target)
            .unwrap()
            .translation
            .x = 3.0;
        app.update();
        assert_eq!(
            app.world().get::<Transform>(camera).unwrap().translation.x,
            2.0
        );
    }
}
