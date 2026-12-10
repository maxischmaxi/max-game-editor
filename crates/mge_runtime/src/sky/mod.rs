//! Sky and day night cycle of a map.

mod camera;
mod clouds;
mod light;
pub(crate) mod material;
mod sync;

use bevy::prelude::*;
use bevy::shader::Shader;
use mge_format::{SkyDef, SkyState};

use crate::assets::color_of;
use crate::components::MapInfo;
use crate::{MgeSettings, MgeSystems};

pub use camera::{NoSkyCamera, SkyCamera, SkyCameraSettings};
pub use clouds::{CloudWeather, SkyClouds, blend as blend_clouds, ground_cover, sky_cover};
pub use light::SkyLight;
pub use material::{MgeSkyMaterial, SKY_TEMPLATE_SHADER, SkyBodyUniform, SkyMotion, SkyUniform};
pub(crate) use sync::SkyChild;

/// The sky of a spawned map, set on the map root. Change or remove it to
/// change the sky while the game runs.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(sync::SkyLights)]
pub struct MapSky(pub SkyDef);

/// A shader drawing the sky of a map instead of the built in one, next to
/// [`MapSky`] on the map root. Maps with a sky shader bring it along, insert
/// it yourself to use a shader of your own, see [`SKY_TEMPLATE_SHADER`].
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MapSkyShader {
    pub shader: Handle<Shader>,
    /// `texture_0` and `texture_1` of the shader.
    pub textures: Vec<Handle<Image>>,
}

/// The clock the sky follows. Set it to jump in time.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct TimeOfDay {
    /// 0 to 24.
    pub hour: f32,
    /// Whole days that passed, moves the moons and their phases.
    pub day: u32,
    /// Factor on the day length of the map.
    pub speed: f32,
    pub paused: bool,
}

impl Default for TimeOfDay {
    fn default() -> Self {
        Self {
            hour: 12.0,
            day: 0,
            speed: 1.0,
            paused: false,
        }
    }
}

impl TimeOfDay {
    /// Moves the clock, over midnight in both directions.
    pub fn advance(&mut self, hours: f32) {
        let total = self.hour + hours;
        let days = (total / 24.0).floor();
        self.hour = (total - days * 24.0).clamp(0.0, 24.0);
        self.day = (i64::from(self.day) + days as i64).max(0) as u32;
    }
}

/// How much of the sky the runtime takes care of.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct SkyConfig {
    /// Off ignores the sky of every map, it then costs nothing.
    pub enabled: bool,
    /// Let the clock run by the day length of the map.
    pub advance_time: bool,
    /// Move and dim the lights of suns and moons.
    pub drive_lights: bool,
    /// Set ambient light and clear color.
    pub drive_ambient: bool,
    /// Fog, hdr, bloom and tonemapping on the cameras.
    pub cameras: SkyCameraSettings,
}

impl Default for SkyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            advance_time: true,
            drive_lights: true,
            drive_ambient: true,
            cameras: SkyCameraSettings::default(),
        }
    }
}

/// The sky as it is drawn right now, for gameplay that follows the time.
#[derive(Resource, Debug, Clone, Default)]
pub struct SkyStatus {
    /// Root of the map whose sky is shown.
    pub map: Option<Entity>,
    pub state: SkyState,
}

/// The light of a sun, with its index in [`SkyDef::bodies`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkySun(pub usize);

/// The light of a moon, with its index in [`SkyDef::bodies`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkyMoon(pub usize);

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkySystems {
    /// Moves the clock, runs in `PreUpdate`.
    Advance,
    /// Brings lights and sky in line with the clock, runs in `PostUpdate`.
    Apply,
}

pub(crate) fn plugin(app: &mut App, config: SkyConfig) {
    clouds::plugin(app);
    app.insert_resource(config)
        .init_resource::<TimeOfDay>()
        .init_resource::<SkyStatus>()
        .init_resource::<SkyLight>()
        .add_observer(on_add)
        .add_observer(on_insert)
        .add_observer(on_remove)
        .configure_sets(PreUpdate, SkySystems::Advance.after(MgeSystems::Spawn))
        .configure_sets(
            PostUpdate,
            SkySystems::Apply.before(TransformSystems::Propagate),
        )
        .add_systems(PreUpdate, advance.in_set(SkySystems::Advance))
        .add_systems(
            PostUpdate,
            (clouds::update, sync::apply, light::update, camera::apply)
                .chain()
                .in_set(SkySystems::Apply),
        );
}

fn on_add(
    add: On<Add<MapSky>>,
    skies: Query<&MapSky>,
    config: Res<SkyConfig>,
    mut clock: ResMut<TimeOfDay>,
) {
    if let Ok(sky) = skies.get(add.entity)
        && config.enabled
    {
        clock.hour = sky.0.cycle.start_hour.rem_euclid(24.0);
    }
}

fn on_insert(insert: On<Insert<MapSky>>, mut status: ResMut<SkyStatus>) {
    if let Some(other) = status.map
        && other != insert.entity
    {
        warn!("several maps have a sky, the one spawned last is shown");
    }
    status.map = Some(insert.entity);
}

fn on_remove(
    remove: On<Remove<MapSky>>,
    others: Query<Entity, With<MapSky>>,
    infos: Query<&MapInfo>,
    config: Res<SkyConfig>,
    settings: Option<Res<MgeSettings>>,
    mut status: ResMut<SkyStatus>,
    mut commands: Commands,
) {
    if status.map != Some(remove.entity) {
        return;
    }
    status.map = others.iter().find(|other| *other != remove.entity);
    // back to what the map looks like without a sky
    if let Ok(info) = infos.get(remove.entity)
        && status.map.is_none()
        && config.enabled
        && config.drive_ambient
        && settings.is_some_and(|settings| settings.apply_map_settings)
    {
        commands.insert_resource(ClearColor(color_of(info.settings.clear_color)));
        commands.insert_resource(GlobalAmbientLight {
            color: color_of(info.settings.ambient_color),
            brightness: info.settings.ambient_brightness,
            ..default()
        });
    }
}

fn advance(
    time: Res<Time>,
    config: Res<SkyConfig>,
    status: Res<SkyStatus>,
    skies: Query<&MapSky>,
    mut clock: ResMut<TimeOfDay>,
) {
    if !config.enabled || !config.advance_time || clock.paused || clock.speed == 0.0 {
        return;
    }
    let Some(sky) = status.map.and_then(|map| skies.get(map).ok()) else {
        return;
    };
    let minutes = sky.0.cycle.day_minutes;
    if minutes <= 0.0 {
        return;
    }
    let hours = time.delta_secs() * clock.speed * 24.0 / (minutes * 60.0);
    if hours != 0.0 {
        clock.advance(hours);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use mge_format::{BodyLight, EntityId, SkyBodyDef};

    use super::*;
    use crate::components::MgeEntity;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )));
        plugin(&mut app, SkyConfig::default());
        app
    }

    fn stopped() -> SkyDef {
        let mut sky = SkyDef::default();
        sky.cycle.day_minutes = 0.0;
        sky
    }

    fn sun(app: &mut App) -> (Entity, DirectionalLight, Visibility) {
        let mut query = app
            .world_mut()
            .query_filtered::<(Entity, &DirectionalLight, &Visibility), With<SkySun>>();
        let (entity, light, visibility) = query.single(app.world()).unwrap();
        (entity, *light, *visibility)
    }

    fn moon(app: &mut App) -> (Entity, DirectionalLight, Visibility) {
        let mut query = app
            .world_mut()
            .query_filtered::<(Entity, &DirectionalLight, &Visibility), With<SkyMoon>>();
        let (entity, light, visibility) = query.single(app.world()).unwrap();
        (entity, *light, *visibility)
    }

    #[test]
    fn the_clock_wraps_over_midnight() {
        let mut clock = TimeOfDay {
            hour: 23.0,
            ..default()
        };
        clock.advance(2.5);
        assert_eq!((clock.hour, clock.day), (1.5, 1));
        clock.advance(-2.0);
        assert_eq!((clock.hour, clock.day), (23.5, 0));
        clock.advance(48.0);
        assert_eq!((clock.hour, clock.day), (23.5, 2));
    }

    #[test]
    fn the_clock_runs_by_the_day_length() {
        let mut app = app();
        let mut sky = SkyDef::default();
        // one hour a frame
        sky.cycle.day_minutes = 0.04;
        sky.cycle.start_hour = 22.0;
        app.world_mut().spawn(MapSky(sky));
        app.update();
        let start = app.world().resource::<TimeOfDay>().clone();
        assert!((22.0..=23.0).contains(&start.hour));

        app.update();
        let clock = app.world().resource::<TimeOfDay>().clone();
        assert!((clock.hour - start.hour - 1.0).abs() < 1e-3);

        app.world_mut().resource_mut::<TimeOfDay>().speed = 3.0;
        app.update();
        let fast = app.world().resource::<TimeOfDay>().clone();
        assert_eq!(fast.day, 1);
        assert!((fast.hour - (clock.hour + 3.0 - 24.0)).abs() < 1e-3);

        app.world_mut().resource_mut::<TimeOfDay>().paused = true;
        app.update();
        assert_eq!(app.world().resource::<TimeOfDay>().hour, fast.hour);

        app.world_mut().resource_mut::<TimeOfDay>().paused = false;
        app.world_mut().resource_mut::<SkyConfig>().advance_time = false;
        app.update();
        assert_eq!(app.world().resource::<TimeOfDay>().hour, fast.hour);
    }

    #[test]
    fn suns_and_moons_light_the_map() {
        let mut app = app();
        let root = app.world_mut().spawn(MapSky(stopped())).id();
        app.update();
        assert_eq!(app.world().resource::<TimeOfDay>().hour, 10.0);
        assert_eq!(app.world().resource::<SkyStatus>().map, Some(root));

        let (sun_entity, light, visibility) = sun(&mut app);
        assert_eq!(light.illuminance, 10_000.0);
        assert!(light.shadow_maps_enabled);
        assert_eq!(visibility, Visibility::Inherited);
        assert_eq!(app.world().get::<ChildOf>(sun_entity).unwrap().0, root);
        // shines down, away from the sun
        let forward = app.world().get::<Transform>(sun_entity).unwrap().forward();
        assert!(forward.y < -0.5);
        assert_eq!(moon(&mut app).2, Visibility::Hidden);
        let day = app.world().resource::<GlobalAmbientLight>().brightness;

        app.world_mut().resource_mut::<TimeOfDay>().hour = 0.0;
        app.update();
        let (_, light, visibility) = sun(&mut app);
        assert_eq!(light.illuminance, 0.0);
        assert_eq!(visibility, Visibility::Hidden);
        let (_, light, visibility) = moon(&mut app);
        assert!(light.illuminance > 100.0);
        assert!(light.shadow_maps_enabled);
        assert_eq!(visibility, Visibility::Inherited);
        assert!(app.world().resource::<GlobalAmbientLight>().brightness < day);
        assert!(app.world().resource::<SkyStatus>().state.is_night());

        // the same lights are kept while the sky changes
        let mut changed = stopped();
        changed.bodies[0].name = "sol".into();
        app.world_mut().entity_mut(root).insert(MapSky(changed));
        app.update();
        assert_eq!(sun(&mut app).0, sun_entity);
        assert_eq!(app.world().get::<Name>(sun_entity).unwrap().as_str(), "sol");
        // a running map keeps its time
        assert_eq!(app.world().resource::<TimeOfDay>().hour, 0.0);

        app.world_mut().entity_mut(root).remove::<MapSky>();
        app.update();
        assert!(app.world().get_entity(sun_entity).is_err());
        assert_eq!(app.world().resource::<SkyStatus>().map, None);
    }

    #[test]
    fn a_light_of_the_map_follows_its_sun() {
        let mut app = app();
        let mut sky = stopped();
        sky.bodies = vec![SkyBodyDef {
            light: BodyLight::Linked {
                entity: EntityId(7),
                dim: true,
                tint: false,
            },
            ..SkyBodyDef::sun()
        }];
        let root = app.world_mut().spawn(MapSky(sky.clone())).id();
        let light = app
            .world_mut()
            .spawn((
                MgeEntity { id: EntityId(7) },
                DirectionalLight {
                    illuminance: 4000.0,
                    ..default()
                },
                ChildOf(root),
            ))
            .id();
        app.update();
        app.update();
        let illuminance = |app: &App| {
            app.world()
                .get::<DirectionalLight>(light)
                .unwrap()
                .illuminance
        };
        assert_eq!(illuminance(&app), 4000.0);
        assert!(app.world().get::<SkySun>(light).is_some());
        assert!(app.world().get::<Transform>(light).unwrap().forward().y < -0.5);

        app.world_mut().resource_mut::<TimeOfDay>().hour = 0.0;
        app.update();
        assert_eq!(illuminance(&app), 0.0);

        // a new value from outside is the new brightness at noon
        app.world_mut()
            .get_mut::<DirectionalLight>(light)
            .unwrap()
            .illuminance = 6000.0;
        app.update();
        assert_eq!(illuminance(&app), 0.0);
        app.world_mut().resource_mut::<TimeOfDay>().hour = 12.0;
        app.update();
        assert_eq!(illuminance(&app), 6000.0);

        // released lights get their own values back
        app.world_mut().resource_mut::<TimeOfDay>().hour = 0.0;
        app.update();
        sky.bodies[0].light = BodyLight::None;
        app.world_mut().entity_mut(root).insert(MapSky(sky));
        app.update();
        assert_eq!(illuminance(&app), 6000.0);
        assert!(app.world().get::<SkySun>(light).is_none());
    }

    #[test]
    fn a_disabled_sky_does_nothing() {
        let mut app = app();
        app.world_mut().resource_mut::<SkyConfig>().enabled = false;
        app.world_mut().spawn(MapSky(stopped()));
        app.update();
        assert_eq!(app.world().resource::<TimeOfDay>().hour, 12.0);
        let mut lights = app.world_mut().query::<&DirectionalLight>();
        assert_eq!(lights.iter(app.world()).count(), 0);
        assert!(app.world().get_resource::<GlobalAmbientLight>().is_none());

        app.world_mut().resource_mut::<SkyConfig>().enabled = true;
        app.update();
        assert_eq!(lights.iter(app.world()).count(), 2);
    }
}
