//! What a map asks of the cameras showing it: exposure that follows the
//! picture, color grading and fog the sun shines through.
//!
//! Like the sky does, only what the map put on a camera is changed and taken
//! off again. What the game set up itself stays.

use std::ops::RangeInclusive;

use bevy::{
    camera::{Hdr, visibility::RenderLayers},
    light::{FogVolume, VolumetricFog, VolumetricLight},
    pbr::{ExtractedDirectionalLight, prepare_lights},
    post_process::auto_exposure::AutoExposure,
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        view::{ColorGrading, ColorGradingGlobal, ColorGradingSection, ExtractedView},
    },
};
use mge_format::{AutoExposureDef, GradingDef, LookDef, MapKind, VolumetricFogDef};

use crate::{components::MapInfo, sky::SkySystems};

/// Which parts of the look of a map the cameras take. The graphics options
/// write it, a game that sets none can change it itself.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct LookSettings {
    pub enabled: bool,
    pub auto_exposure: bool,
    pub grading: bool,
    pub volumetric_fog: bool,
    /// Every 3d camera that sees the first layer takes the look. Off leaves
    /// it to the cameras with a [`MapLookCamera`].
    pub all_cameras: bool,
}

impl Default for LookSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_exposure: true,
            grading: true,
            volumetric_fog: true,
            all_cameras: true,
        }
    }
}

/// A camera that takes the look of the map while
/// [`LookSettings::all_cameras`] is off.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct MapLookCamera;

/// A camera the look of the map stays away from.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct NoMapLook;

/// When the look of the maps is put on the cameras, in `PostUpdate`.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LookSystems;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Graded {
    #[default]
    No,
    /// The camera had a grading that changed nothing, it gets that back.
    Changed,
    /// The camera had none.
    Added,
}

/// What the map put on a camera.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct LookOwned {
    exposure: bool,
    grading: Graded,
    fog: bool,
}

/// A light the map made shine through its fog.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct LookLight;

/// The fog of the map, it stays around the camera. Fog that thins going up
/// has the falloff and height of its profile.
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct LookFog {
    profile: Option<(f32, f32)>,
}

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<LookSettings>()
        .configure_sets(
            PostUpdate,
            LookSystems
                .after(SkySystems::Apply)
                .before(TransformSystems::Propagate),
        )
        .add_systems(PostUpdate, (apply, fog).chain().in_set(LookSystems));
}

/// What the look needs of the renderer, for apps that draw.
pub(crate) fn render_plugin(app: &mut App) {
    let Some(render) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render.add_systems(
        Render,
        scatter_past_plain_lights
            .in_set(RenderSystems::CreateViews)
            .before(prepare_lights),
    );
}

/// Lets fog be lit while there are directional lights without shadows.
///
/// What draws the fog walks the lights until the first that is not scattered,
/// and bevy 0.20 sorts those to the front, so one moon without shadows kept
/// the sun out of the fog. Such a light is handed on as scattered with
/// shadows of no cascades: it is in no shadow anywhere, costs no view and
/// adds nothing to the fog.
fn scatter_past_plain_lights(
    mut lights: Query<&mut ExtractedDirectionalLight>,
    views: Query<Entity, With<ExtractedView>>,
) {
    let scattered =
        |light: &ExtractedDirectionalLight| light.volumetric && light.shadow_maps_enabled;
    if !lights.iter().any(scattered) {
        return;
    }
    for mut light in &mut lights {
        if light.shadow_maps_enabled {
            continue;
        }
        light.volumetric = true;
        light.shadow_maps_enabled = true;
        light.cascade_shadow_config.bounds.clear();
        light.cascades.clear();
        light.frusta.clear();
        for view in &views {
            light.cascades.insert(view, Vec::new());
            light.frusta.insert(view, Vec::new());
        }
    }
}

fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

/// The stops the exposure stays in and how fast it gets brighter and darker.
fn exposure_of(def: &AutoExposureDef) -> (RangeInclusive<f32>, f32, f32) {
    let darkest = finite(def.darkest, -8.0).clamp(-16.0, 16.0);
    let brightest = finite(def.brightest, 8.0).clamp(darkest, 16.0);
    (
        darkest..=brightest,
        finite(def.brighten, 3.0).clamp(0.01, 100.0),
        finite(def.darken, 1.0).clamp(0.01, 100.0),
    )
}

fn grading_of(def: &GradingDef) -> ColorGrading {
    let section = ColorGradingSection {
        contrast: finite(def.contrast, 1.0).clamp(0.0, 4.0),
        gamma: finite(def.gamma, 1.0).clamp(0.05, 8.0),
        ..default()
    };
    ColorGrading {
        global: ColorGradingGlobal {
            exposure: finite(def.exposure, 0.0).clamp(-16.0, 16.0),
            temperature: finite(def.temperature, 0.0).clamp(-1.0, 1.0),
            tint: finite(def.tint, 0.0).clamp(-1.0, 1.0),
            hue: finite(def.hue, 0.0).to_radians(),
            post_saturation: finite(def.saturation, 1.0).clamp(0.0, 4.0),
            ..default()
        },
        shadows: section,
        midtones: section,
        highlights: section,
    }
}

fn color(color: mge_format::Rgba) -> Color {
    let [red, green, blue, _] = color.0;
    Color::linear_rgb(red, green, blue)
}

fn fog_of(def: &VolumetricFogDef) -> VolumetricFog {
    VolumetricFog {
        // the color of each box of fog is taken on top
        ambient_color: Color::WHITE,
        ambient_intensity: finite(def.ambient, 0.1).clamp(0.0, 100.0),
        step_count: def.steps.clamp(1, 256),
        ..default()
    }
}

/// The look of the map that is shown. Of several maps the first that asks
/// for anything is taken.
fn shown(settings: &LookSettings, maps: &Query<&MapInfo>) -> LookDef {
    if !settings.enabled {
        return LookDef::default();
    }
    (maps.iter())
        .filter(|map| map.kind == MapKind::D3)
        .map(|map| map.settings.look)
        .find(|look| *look != LookDef::default())
        .unwrap_or_default()
}

type Cameras<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Has<MapLookCamera>,
        Has<NoMapLook>,
        Option<&'static LookOwned>,
        Has<Hdr>,
        Option<&'static mut AutoExposure>,
        Option<&'static mut ColorGrading>,
        Option<&'static mut VolumetricFog>,
        Option<&'static RenderLayers>,
    ),
    With<Camera3d>,
>;

fn apply(
    mut commands: Commands,
    settings: Res<LookSettings>,
    maps: Query<&MapInfo>,
    mut cameras: Cameras,
    locals: Query<(), With<crate::fog::MgeFogVolume>>,
) {
    let look = shown(&settings, &maps);
    // boxes of fog are drawn through the fog of the camera, of the map or
    // one of its own
    let fog_def = (look.volumetric_fog)
        .or_else(|| (settings.enabled && !locals.is_empty()).then(VolumetricFogDef::default));
    for (entity, own, excluded, owned, hdr, exposure, grading, fog, layers) in &mut cameras {
        let before = owned.copied().unwrap_or_default();
        let mut after = before;
        // maps are drawn on the first layer only
        let seen = layers.is_none_or(|layers| layers.intersects(&RenderLayers::layer(0)));
        let follows = !excluded && seen && (settings.all_cameras || own);
        let Ok(mut camera) = commands.get_entity(entity) else {
            continue;
        };

        // the exposure follows the picture only where there is hdr, and
        // whether there is is up to the sky and the game
        let wanted = (look.auto_exposure)
            .filter(|_| follows && settings.auto_exposure && hdr)
            .map(|def| exposure_of(&def));
        match (wanted, exposure) {
            (Some((range, brighten, darken)), Some(mut exposure)) if before.exposure => {
                if exposure.range != range
                    || exposure.speed_brighten != brighten
                    || exposure.speed_darken != darken
                {
                    exposure.range = range;
                    exposure.speed_brighten = brighten;
                    exposure.speed_darken = darken;
                }
            }
            // what the game set up itself stays
            (Some(_), Some(_)) => {}
            (Some((range, speed_brighten, speed_darken)), None) => {
                camera.try_insert(AutoExposure {
                    range,
                    speed_brighten,
                    speed_darken,
                    ..default()
                });
                after.exposure = true;
            }
            (None, exposure) => {
                if before.exposure && exposure.is_some() {
                    camera.try_remove::<AutoExposure>();
                }
                after.exposure = false;
            }
        }

        let wanted = Some(look.grading)
            .filter(|grading| follows && settings.grading && !grading.is_plain())
            .map(|def| grading_of(&def));
        match (wanted, grading) {
            (Some(wanted), Some(mut grading)) => {
                if before.grading == Graded::No && *grading == ColorGrading::default() {
                    after.grading = Graded::Changed;
                }
                if after.grading != Graded::No && *grading != wanted {
                    *grading = wanted;
                }
            }
            (Some(wanted), None) => {
                camera.try_insert(wanted);
                after.grading = Graded::Added;
            }
            (None, grading) => {
                match (before.grading, grading) {
                    (Graded::Changed, Some(mut grading)) => *grading = ColorGrading::default(),
                    (Graded::Added, Some(_)) => {
                        camera.try_remove::<ColorGrading>();
                    }
                    _ => {}
                }
                after.grading = Graded::No;
            }
        }

        let wanted = fog_def
            .filter(|_| follows && settings.volumetric_fog)
            .map(|def| fog_of(&def));
        match (wanted, fog) {
            (Some(wanted), Some(mut fog)) if before.fog => {
                if fog.ambient_color != wanted.ambient_color
                    || fog.ambient_intensity != wanted.ambient_intensity
                    || fog.step_count != wanted.step_count
                {
                    *fog = wanted;
                }
            }
            (Some(_), Some(_)) => {}
            (Some(wanted), None) => {
                camera.try_insert(wanted);
                after.fog = true;
            }
            (None, fog) => {
                if before.fog && fog.is_some() {
                    camera.try_remove::<VolumetricFog>();
                }
                after.fog = false;
            }
        }

        if after == LookOwned::default() {
            if owned.is_some() {
                camera.try_remove::<LookOwned>();
            }
        } else if after != before || owned.is_none() {
            camera.try_insert(after);
        }
    }
}

type Lights<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static DirectionalLight,
        Has<VolumetricLight>,
        Has<LookLight>,
    ),
>;

/// Keeps the fog around the camera and lets the directional lights shine
/// through it.
fn fog(
    mut commands: Commands,
    settings: Res<LookSettings>,
    maps: Query<&MapInfo>,
    cameras: Query<(&LookOwned, &GlobalTransform), With<Camera3d>>,
    lights: Lights,
    mut volumes: Query<(Entity, &mut FogVolume, &mut Transform, &mut LookFog)>,
    mut images: Option<ResMut<Assets<Image>>>,
) {
    let def = shown(&settings, &maps).volumetric_fog;
    let at = (cameras.iter())
        .find(|(owned, _)| owned.fog)
        .map(|(_, transform)| transform.translation());
    let wanted = def.zip(at);

    for (entity, light, shines, ours) in &lights {
        // only a light with shadows is scattered, and one without that asks
        // for it keeps the ones after it from being scattered at all
        let shine = at.is_some() && light.shadow_maps_enabled;
        if shine && !shines {
            commands
                .entity(entity)
                .try_insert((VolumetricLight, LookLight));
        } else if !shine && ours {
            commands
                .entity(entity)
                .try_remove::<(VolumetricLight, LookLight)>();
        }
    }

    let Some((def, at)) = wanted else {
        for (volume, ..) in &volumes {
            commands.entity(volume).try_despawn();
        }
        return;
    };
    let density = finite(def.density, 0.004).clamp(0.0, 10.0);
    let reach = finite(def.reach, 200.0).clamp(1.0, 100_000.0);
    let mut wanted = volume_of(color(def.color), density);
    let scale = Vec3::splat(reach * 2.0);
    // fog that thins going up: its profile reaches from the floor of the
    // fog up through the box, and moves along as the camera goes up
    let falloff = finite(def.falloff, 0.0).clamp(0.0, 10.0);
    let floor = finite(def.floor, 0.0);
    let span = reach * 2.0;
    let profile = (falloff > 0.0).then_some((falloff, span));
    if profile.is_some() {
        wanted.density_texture_offset.y = crate::fog::profile_offset(at.y - reach, floor, span);
    }
    let Some((_, mut volume, mut transform, mut fog)) = volumes.iter_mut().next() else {
        if let Some((falloff, span)) = profile {
            wanted.density_texture = (images.as_mut())
                .map(|images| images.add(crate::fog::profile_texture(falloff, span)));
        }
        commands.spawn((
            Name::new("Map Fog"),
            LookFog { profile },
            wanted,
            Transform::from_translation(at).with_scale(scale),
        ));
        return;
    };
    wanted.density_texture = volume.density_texture.clone();
    if fog.profile != profile {
        fog.profile = profile;
        wanted.density_texture = profile.and_then(|(falloff, span)| {
            (images.as_mut()).map(|images| images.add(crate::fog::profile_texture(falloff, span)))
        });
    }
    if volume.fog_color != wanted.fog_color
        || volume.density_factor != wanted.density_factor
        || volume.light_intensity != wanted.light_intensity
        || volume.density_texture != wanted.density_texture
        || volume.density_texture_offset != wanted.density_texture_offset
    {
        *volume = wanted;
    }
    if transform.translation != at || transform.scale != scale {
        transform.translation = at;
        transform.scale = scale;
    }
}

use crate::fog::FOG_LIGHT;

/// The fog around a camera. It only scatters, so a metre of it holds back
/// `density` of the light and gives it back as haze. The light is dimmed by
/// the fog between it and each point, see `volumetric_fog.wesl`.
fn volume_of(fog_color: Color, density: f32) -> FogVolume {
    FogVolume {
        fog_color,
        density_factor: density,
        absorption: 0.0,
        scattering: 1.0,
        light_intensity: FOG_LIGHT,
        ..default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::MapSettings;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin));
        plugin(&mut app);
        app
    }

    fn map(app: &mut App, look: LookDef) -> Entity {
        let settings = MapSettings { look, ..default() };
        let kind = MapKind::D3;
        app.world_mut().spawn(MapInfo { kind, settings }).id()
    }

    fn look(app: &mut App, map: Entity, look: LookDef) {
        let mut info = app.world_mut().get_mut::<MapInfo>(map).unwrap();
        info.settings.look = look;
    }

    fn full() -> LookDef {
        LookDef {
            auto_exposure: Some(AutoExposureDef {
                darkest: -4.0,
                brightest: 2.0,
                ..default()
            }),
            grading: GradingDef {
                saturation: 0.5,
                hue: 180.0,
                contrast: 1.2,
                ..default()
            },
            volumetric_fog: Some(VolumetricFogDef {
                reach: 50.0,
                density: 0.05,
                ..default()
            }),
        }
    }

    fn steps(app: &mut App) {
        app.update();
        app.update();
    }

    #[test]
    fn a_camera_takes_the_look_of_the_map_and_gives_it_back() {
        let mut app = app();
        let root = map(&mut app, full());
        let place = Transform::from_xyz(10.0, 2.0, -3.0);
        let camera = app
            .world_mut()
            .spawn((Camera3d::default(), Hdr, place))
            .id();
        let shadows = DirectionalLight {
            shadow_maps_enabled: true,
            ..default()
        };
        let sun = app.world_mut().spawn(shadows).id();
        // a light without shadows is not scattered and is left alone
        let moon = app.world_mut().spawn(DirectionalLight::default()).id();
        steps(&mut app);
        assert!(app.world().get::<VolumetricLight>(moon).is_none());

        let world = app.world_mut();
        let exposure = world.get::<AutoExposure>(camera).unwrap();
        assert_eq!(exposure.range, -4.0..=2.0);
        let grading = world.get::<ColorGrading>(camera).unwrap();
        assert_eq!(grading.global.post_saturation, 0.5);
        assert!((grading.global.hue - std::f32::consts::PI).abs() < 1e-6);
        assert_eq!(grading.midtones.contrast, 1.2);
        assert!(world.get::<VolumetricFog>(camera).is_some());
        assert!(world.get::<VolumetricLight>(sun).is_some());
        let mut volumes = world.query_filtered::<(&FogVolume, &Transform), With<LookFog>>();
        let (volume, at) = volumes.single(world).unwrap();
        assert_eq!(volume.density_factor, 0.05);
        // the light is dimmed by the shader as far as it goes through fog
        assert_eq!(volume.light_intensity, FOG_LIGHT);
        // fog as thick everywhere needs no profile
        assert!(volume.density_texture.is_none());
        assert_eq!(at.translation, place.translation);
        assert_eq!(at.scale, Vec3::splat(100.0));

        // the map changes, the camera follows
        look(
            &mut app,
            root,
            LookDef {
                grading: GradingDef {
                    saturation: 0.25,
                    ..default()
                },
                ..full()
            },
        );
        steps(&mut app);
        let grading = app.world().get::<ColorGrading>(camera).unwrap();
        assert_eq!(grading.global.post_saturation, 0.25);

        // and without the map nothing of it is left
        app.world_mut().entity_mut(root).despawn();
        steps(&mut app);
        let world = app.world_mut();
        assert!(world.get::<AutoExposure>(camera).is_none());
        assert!(world.get::<ColorGrading>(camera).is_none());
        assert!(world.get::<VolumetricFog>(camera).is_none());
        assert!(world.get::<LookOwned>(camera).is_none());
        assert!(world.get::<VolumetricLight>(sun).is_none());
        assert!(world.get::<Hdr>(camera).is_some());
        let mut volumes = world.query_filtered::<Entity, With<LookFog>>();
        assert_eq!(volumes.iter(world).count(), 0);
    }

    #[test]
    fn what_the_game_set_up_itself_stays() {
        let mut app = app();
        let root = map(&mut app, full());
        let own_grading = ColorGrading {
            global: ColorGradingGlobal {
                exposure: 1.0,
                ..default()
            },
            ..default()
        };
        let own_fog = VolumetricFog {
            step_count: 7,
            ..default()
        };
        let own_exposure = AutoExposure {
            speed_darken: 9.0,
            ..default()
        };
        let camera = app
            .world_mut()
            .spawn((
                Camera3d::default(),
                own_grading.clone(),
                own_fog,
                own_exposure,
            ))
            .id();
        let sun = app
            .world_mut()
            .spawn((DirectionalLight::default(), VolumetricLight))
            .id();
        // a grading that changes nothing is what a rendered camera starts with
        let plain = app
            .world_mut()
            .spawn((Camera3d::default(), ColorGrading::default()))
            .id();
        steps(&mut app);
        let world = app.world();
        assert_eq!(world.get::<ColorGrading>(camera), Some(&own_grading));
        assert_eq!(world.get::<VolumetricFog>(camera).unwrap().step_count, 7);
        assert_eq!(world.get::<AutoExposure>(camera).unwrap().speed_darken, 9.0);
        assert!(world.get::<LookOwned>(camera).is_none());
        let graded = world.get::<ColorGrading>(plain).unwrap();
        assert_eq!(graded.global.post_saturation, 0.5);
        // without hdr the exposure does not follow the picture
        assert!(world.get::<AutoExposure>(plain).is_none());

        app.world_mut().entity_mut(root).despawn();
        steps(&mut app);
        let world = app.world();
        assert_eq!(world.get::<ColorGrading>(camera), Some(&own_grading));
        assert!(world.get::<VolumetricFog>(camera).is_some());
        assert!(world.get::<AutoExposure>(camera).is_some());
        assert!(world.get::<VolumetricLight>(sun).is_some());
        assert_eq!(
            world.get::<ColorGrading>(plain),
            Some(&ColorGrading::default())
        );
    }

    #[test]
    fn cameras_can_stay_out_and_the_settings_take_parts_away() {
        let mut app = app();
        map(&mut app, full());
        let world = app.world_mut();
        let out = world.spawn((Camera3d::default(), Hdr, NoMapLook)).id();
        let other_layer = world
            .spawn((Camera3d::default(), Hdr, RenderLayers::layer(3)))
            .id();
        let camera = world.spawn((Camera3d::default(), Hdr)).id();
        steps(&mut app);
        let world = app.world();
        for camera in [out, other_layer] {
            assert!(world.get::<LookOwned>(camera).is_none());
            assert!(world.get::<ColorGrading>(camera).is_none());
        }
        assert!(world.get::<VolumetricFog>(camera).is_some());

        let mut settings = app.world_mut().resource_mut::<LookSettings>();
        settings.volumetric_fog = false;
        settings.auto_exposure = false;
        steps(&mut app);
        let world = app.world_mut();
        assert!(world.get::<VolumetricFog>(camera).is_none());
        assert!(world.get::<AutoExposure>(camera).is_none());
        assert!(world.get::<ColorGrading>(camera).is_some());
        let mut volumes = world.query_filtered::<Entity, With<LookFog>>();
        assert_eq!(volumes.iter(world).count(), 0);

        // only the cameras that ask for it
        world.resource_mut::<LookSettings>().all_cameras = false;
        steps(&mut app);
        assert!(app.world().get::<ColorGrading>(camera).is_none());
        app.world_mut().entity_mut(camera).insert(MapLookCamera);
        steps(&mut app);
        assert!(app.world().get::<ColorGrading>(camera).is_some());

        app.world_mut().resource_mut::<LookSettings>().enabled = false;
        steps(&mut app);
        assert!(app.world().get::<LookOwned>(camera).is_none());
    }

    #[test]
    fn odd_numbers_of_a_map_stay_in_bounds() {
        let (range, brighten, darken) = exposure_of(&AutoExposureDef {
            darkest: 5.0,
            brightest: -5.0,
            brighten: f32::NAN,
            darken: -1.0,
        });
        assert_eq!(range, 5.0..=5.0);
        assert_eq!((brighten, darken), (3.0, 0.01));
        let grading = grading_of(&GradingDef {
            saturation: -2.0,
            gamma: 0.0,
            temperature: f32::INFINITY,
            ..default()
        });
        assert_eq!(grading.global.post_saturation, 0.0);
        assert_eq!(grading.shadows.gamma, 0.05);
        assert_eq!(grading.global.temperature, 0.0);
        assert_eq!(
            fog_of(&VolumetricFogDef {
                steps: 0,
                ..default()
            })
            .step_count,
            1
        );
    }

    #[test]
    fn fog_that_thins_going_up_follows_the_camera_with_its_profile() {
        let mut app = app();
        app.init_resource::<Assets<Image>>();
        let mut def = full();
        let fog = def.volumetric_fog.as_mut().unwrap();
        fog.falloff = 0.1;
        fog.floor = 5.0;
        let root = map(&mut app, def);
        let camera = (app.world_mut())
            .spawn((Camera3d::default(), Transform::from_xyz(0.0, 30.0, 0.0)))
            .id();
        steps(&mut app);
        let world = app.world_mut();
        let mut volumes = world.query_filtered::<&FogVolume, With<LookFog>>();
        let volume = volumes.single(world).unwrap();
        let profile = volume.density_texture.clone().expect("a profile");
        // the box reaches 50 metres down from the camera, 25 below the floor
        let offset = volume.density_texture_offset.y;
        assert!((offset - (-25.0 / 100.0)).abs() < 1e-5, "{offset}");

        // the camera goes up, the profile stays and moves along
        app.world_mut()
            .get_mut::<Transform>(camera)
            .unwrap()
            .translation
            .y = 80.0;
        steps(&mut app);
        let world = app.world_mut();
        let volume = volumes.single(world).unwrap();
        assert_eq!(volume.density_texture.as_ref(), Some(&profile));
        assert!((volume.density_texture_offset.y - 0.25).abs() < 1e-5);

        // fog as thick everywhere again lets the profile go
        def.volumetric_fog.as_mut().unwrap().falloff = 0.0;
        look(&mut app, root, def);
        steps(&mut app);
        let world = app.world_mut();
        assert!(volumes.single(world).unwrap().density_texture.is_none());
    }

    #[test]
    fn a_box_of_fog_brings_fog_to_the_camera_and_light_into_it() {
        let mut app = app();
        crate::fog::plugin(&mut app);
        // a map without fog of its own
        map(&mut app, LookDef::default());
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        let sun = (app.world_mut())
            .spawn(DirectionalLight {
                shadow_maps_enabled: true,
                ..default()
            })
            .id();
        let def = mge_format::FogVolumeDef::default();
        let volume = (app.world_mut())
            .spawn((crate::fog::MgeFogVolume::new(def), Transform::default()))
            .id();
        steps(&mut app);
        let world = app.world_mut();
        assert!(world.get::<VolumetricFog>(camera).is_some());
        assert!(world.get::<VolumetricLight>(sun).is_some());
        let mut parts = world
            .query_filtered::<(&FogVolume, &Transform, &ChildOf), With<crate::fog::FogVolumePart>>(
            );
        let (fog, at, parent) = parts.single(world).unwrap();
        assert_eq!(parent.parent(), volume);
        assert_eq!(at.scale, def.size);
        assert_eq!(fog.density_factor, def.density);
        // no map fog is spawned for it
        let mut map_fog = world.query_filtered::<Entity, With<LookFog>>();
        assert_eq!(map_fog.iter(world).count(), 0);

        // a change makes it anew, taking it away takes the fog of the camera
        let thick = mge_format::FogVolumeDef {
            density: 1.0,
            ..def
        };
        app.world_mut()
            .get_mut::<crate::fog::MgeFogVolume>(volume)
            .unwrap()
            .def = thick;
        steps(&mut app);
        let world = app.world_mut();
        let densities: Vec<f32> = parts
            .iter(world)
            .map(|(fog, ..)| fog.density_factor)
            .collect();
        assert_eq!(densities, vec![1.0]);
        app.world_mut().entity_mut(volume).despawn();
        steps(&mut app);
        let world = app.world_mut();
        assert!(world.get::<VolumetricFog>(camera).is_none());
        assert!(world.get::<VolumetricLight>(sun).is_none());
    }
}
