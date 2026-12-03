//! Fog, hdr, bloom and tonemapping a sky asks of the cameras showing it.

use bevy::camera::Hdr;
use bevy::camera::visibility::RenderLayers;
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::post_process::bloom::{Bloom, BloomPrefilter};
use bevy::prelude::*;
use bevy::render::view::Tonemapping;
use mge_format::{FogState, SkyBloomDef, SkyTonemapping};

use super::{MapSky, SkyConfig, SkyStatus};
use crate::assets::color_of;

/// Which camera effects of a sky the runtime sets up, graphics options.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyCameraSettings {
    pub fog: bool,
    pub hdr: bool,
    pub bloom: bool,
    pub tonemapping: bool,
    /// Every 3d camera follows the sky, off only those with a [`SkyCamera`].
    pub all_cameras: bool,
}

impl Default for SkyCameraSettings {
    fn default() -> Self {
        Self {
            fog: true,
            hdr: true,
            bloom: true,
            tonemapping: true,
            all_cameras: true,
        }
    }
}

/// What one camera takes from the sky. Needed on a camera only to leave
/// parts out, or if [`SkyCameraSettings::all_cameras`] is off.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct SkyCamera {
    pub fog: bool,
    pub hdr: bool,
    pub bloom: bool,
    pub tonemapping: bool,
}

impl Default for SkyCamera {
    fn default() -> Self {
        Self {
            fog: true,
            hdr: true,
            bloom: true,
            tonemapping: true,
        }
    }
}

/// Keeps the sky from touching a camera, wins over [`SkyCamera`].
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct NoSkyCamera;

/// What the sky put on a camera, only that is changed and taken off again.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct SkyCameraOwned {
    fog: bool,
    hdr: bool,
    bloom: bool,
    /// What the camera had before.
    tonemapping: Option<Tonemapping>,
}

/// What a sky asks for right now.
#[derive(Default)]
struct Wanted {
    fog: Option<FogState>,
    hdr: bool,
    bloom: Option<SkyBloomDef>,
    tonemapping: Option<Tonemapping>,
}

fn fog_of(state: &FogState) -> DistanceFog {
    let glow = state.sun_glow > 0.0;
    DistanceFog {
        color: color_of(state.color),
        directional_light_color: match glow {
            true => color_of(state.light_color),
            false => Color::NONE,
        },
        directional_light_exponent: state.sun_glow.max(1.0),
        falloff: FogFalloff::from_visibility(state.visibility.max(1.0)),
    }
}

fn bloom_of(def: &SkyBloomDef) -> Bloom {
    Bloom {
        intensity: def.intensity.clamp(0.0, 1.0),
        prefilter: BloomPrefilter {
            threshold: def.threshold.max(0.0),
            ..Bloom::NATURAL.prefilter
        },
        ..Bloom::NATURAL
    }
}

type Cameras<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static SkyCamera>,
        Has<NoSkyCamera>,
        Option<&'static SkyCameraOwned>,
        Option<&'static mut DistanceFog>,
        Has<Hdr>,
        Option<&'static mut Bloom>,
        Option<&'static mut Tonemapping>,
        Option<&'static RenderLayers>,
    ),
    With<Camera3d>,
>;

pub(crate) fn apply(
    mut commands: Commands,
    config: Res<SkyConfig>,
    status: Res<SkyStatus>,
    skies: Query<&MapSky>,
    mut cameras: Cameras,
) {
    let sky = status
        .map
        .filter(|_| config.enabled)
        .and_then(|map| skies.get(map).ok());
    let settings = &config.cameras;
    for (entity, own, excluded, owned, fog, hdr, bloom, tonemapping, layers) in &mut cameras {
        let before = owned.copied().unwrap_or_default();
        // the sky is drawn on the first layer only
        let seen = layers.is_none_or(|layers| layers.intersects(&RenderLayers::layer(0)));
        let follows = !excluded && seen && (settings.all_cameras || own.is_some());
        let own = own.copied().unwrap_or_default();
        let wanted = match sky.filter(|_| follows) {
            Some(sky) => {
                let def = &sky.0.camera;
                let bloom = def.bloom.filter(|_| settings.bloom && own.bloom);
                Wanted {
                    fog: status.state.fog.filter(|_| settings.fog && own.fog),
                    hdr: settings.hdr && own.hdr && (def.hdr || bloom.is_some()),
                    bloom,
                    tonemapping: match def.tonemapping {
                        _ if !settings.tonemapping || !own.tonemapping => None,
                        SkyTonemapping::Keep => None,
                        SkyTonemapping::AcesFitted => Some(Tonemapping::AcesFitted),
                        SkyTonemapping::AgX => Some(Tonemapping::AgX),
                        SkyTonemapping::TonyMcMapface => Some(Tonemapping::TonyMcMapface),
                    },
                }
            }
            None => Wanted::default(),
        };
        if before == SkyCameraOwned::default()
            && wanted.fog.is_none()
            && !wanted.hdr
            && wanted.bloom.is_none()
            && wanted.tonemapping.is_none()
        {
            continue;
        }
        let Ok(mut camera) = commands.get_entity(entity) else {
            continue;
        };
        let mut after = before;

        match (wanted.fog.as_ref().map(fog_of), fog) {
            (Some(new), Some(mut fog)) if before.fog => {
                let same = fog.color == new.color
                    && fog.directional_light_color == new.directional_light_color
                    && fog.directional_light_exponent == new.directional_light_exponent
                    && matches!(
                        (&fog.falloff, &new.falloff),
                        (
                            FogFalloff::Exponential { density: a },
                            FogFalloff::Exponential { density: b },
                        ) if a == b
                    );
                if !same {
                    *fog = new;
                }
            }
            // fog the game set up itself stays as it is
            (Some(_), Some(_)) => {}
            (Some(new), None) => {
                camera.try_insert(new);
                after.fog = true;
            }
            (None, _) if before.fog => {
                camera.try_remove::<DistanceFog>();
                after.fog = false;
            }
            (None, _) => {}
        }

        match (wanted.bloom.as_ref().map(bloom_of), bloom) {
            (Some(new), Some(mut bloom)) if before.bloom => {
                if bloom.intensity != new.intensity
                    || bloom.prefilter.threshold != new.prefilter.threshold
                {
                    *bloom = new;
                }
            }
            (Some(_), Some(_)) => {}
            // bloom needs hdr, a camera kept from it gets neither
            (Some(new), None) if wanted.hdr || hdr => {
                camera.try_insert(new);
                after.bloom = true;
            }
            (Some(_), None) => {}
            (None, _) if before.bloom => {
                camera.try_remove::<Bloom>();
                after.bloom = false;
            }
            (None, _) => {}
        }

        if wanted.hdr && !hdr {
            camera.try_insert(Hdr);
            after.hdr = true;
        } else if !wanted.hdr && before.hdr {
            camera.try_remove::<Hdr>();
            after.hdr = false;
        }

        if let Some(mut tonemapping) = tonemapping {
            match (wanted.tonemapping, before.tonemapping) {
                (Some(new), kept) => {
                    if kept.is_none() {
                        after.tonemapping = Some(*tonemapping);
                    }
                    if *tonemapping != new {
                        *tonemapping = new;
                    }
                }
                (None, Some(kept)) => {
                    *tonemapping = kept;
                    after.tonemapping = None;
                }
                (None, None) => {}
            }
        }

        if after == SkyCameraOwned::default() {
            camera.try_remove::<SkyCameraOwned>();
        } else if after != before {
            camera.try_insert(after);
        }
    }
}

#[cfg(test)]
mod tests {
    use mge_format::{SkyCameraDef, SkyDef, SkyFogDef};

    use super::*;
    use crate::sky::TimeOfDay;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        crate::sky::plugin(&mut app, SkyConfig::default());
        app
    }

    fn fancy() -> SkyDef {
        let mut sky = SkyDef::default();
        sky.cycle.day_minutes = 0.0;
        sky.fog = Some(SkyFogDef::default());
        sky.camera = SkyCameraDef {
            hdr: true,
            bloom: Some(SkyBloomDef::default()),
            tonemapping: SkyTonemapping::AgX,
        };
        sky
    }

    #[test]
    fn cameras_get_what_the_sky_asks_for_and_lose_it_again() {
        let mut app = app();
        let root = app.world_mut().spawn(MapSky(fancy())).id();
        let camera = app
            .world_mut()
            .spawn((Camera3d::default(), Tonemapping::Reinhard))
            .id();
        app.update();
        app.update();
        let world = app.world();
        assert!(world.get::<Hdr>(camera).is_some());
        assert!(world.get::<Bloom>(camera).is_some());
        assert_eq!(world.get::<Tonemapping>(camera), Some(&Tonemapping::AgX));
        let day = world.get::<DistanceFog>(camera).unwrap().color;

        // the fog follows the time
        app.world_mut().resource_mut::<TimeOfDay>().hour = 0.0;
        app.update();
        assert_ne!(app.world().get::<DistanceFog>(camera).unwrap().color, day);

        app.world_mut().entity_mut(root).remove::<MapSky>();
        app.update();
        app.update();
        let world = app.world();
        assert!(world.get::<DistanceFog>(camera).is_none());
        assert!(world.get::<Hdr>(camera).is_none());
        assert!(world.get::<Bloom>(camera).is_none());
        assert!(world.get::<SkyCameraOwned>(camera).is_none());
        assert_eq!(
            world.get::<Tonemapping>(camera),
            Some(&Tonemapping::Reinhard)
        );
    }

    #[test]
    fn what_a_camera_already_has_is_left_alone() {
        let mut app = app();
        let own = DistanceFog {
            color: Color::srgb(1.0, 0.0, 1.0),
            ..default()
        };
        let camera = app
            .world_mut()
            .spawn((Camera3d::default(), own.clone(), Hdr))
            .id();
        let root = app.world_mut().spawn(MapSky(fancy())).id();
        app.update();
        app.update();
        assert_eq!(
            app.world().get::<DistanceFog>(camera).unwrap().color,
            own.color
        );
        assert!(app.world().get::<Bloom>(camera).is_some());

        app.world_mut().entity_mut(root).remove::<MapSky>();
        app.update();
        app.update();
        let world = app.world();
        assert!(world.get::<DistanceFog>(camera).is_some());
        assert!(world.get::<Hdr>(camera).is_some());
        assert!(world.get::<Bloom>(camera).is_none());
    }

    #[test]
    fn cameras_can_stay_out_or_opt_in() {
        let mut app = app();
        app.world_mut().spawn(MapSky(fancy()));
        let out = app
            .world_mut()
            .spawn((Camera3d::default(), NoSkyCamera))
            .id();
        let other_layer = app
            .world_mut()
            .spawn((Camera3d::default(), RenderLayers::layer(3)))
            .id();
        let no_fog = app
            .world_mut()
            .spawn((
                Camera3d::default(),
                SkyCamera {
                    fog: false,
                    ..default()
                },
            ))
            .id();
        app.update();
        app.update();
        let world = app.world();
        for camera in [out, other_layer] {
            assert!(world.get::<DistanceFog>(camera).is_none());
            assert!(world.get::<Hdr>(camera).is_none());
        }
        assert!(world.get::<DistanceFog>(no_fog).is_none());
        assert!(world.get::<Bloom>(no_fog).is_some());

        // only cameras that ask for it
        let plain = app.world_mut().spawn(Camera3d::default()).id();
        app.world_mut()
            .resource_mut::<SkyConfig>()
            .cameras
            .all_cameras = false;
        app.update();
        app.update();
        assert!(app.world().get::<Hdr>(plain).is_none());
        assert!(app.world().get::<Bloom>(no_fog).is_some());

        app.world_mut().resource_mut::<SkyConfig>().cameras.bloom = false;
        app.update();
        app.update();
        assert!(app.world().get::<Bloom>(no_fog).is_none());
        // the map still asks for hdr
        assert!(app.world().get::<Hdr>(no_fog).is_some());
    }
}
