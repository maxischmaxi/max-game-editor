//! Reflection probes: boxes in which surfaces mirror and are lit by what is
//! seen from the middle of the box, in place of the sky.
//!
//! The picture is taken by the runtime itself once the map is there: six
//! cameras look out of the probe for a moment, what they saw is read back
//! and blurred on the cpu as the light of the sky is. So a picture always
//! fits its map, and nothing is asked of the device but to draw.

use bevy::light::{EnvironmentMapLight, LightProbe};
use bevy::math::DVec3;
use bevy::prelude::*;
use mge_format::ReflectionProbeDef;

pub use crate::capture::ProbeCamera;
use crate::capture::{Capture, CaptureSystems, Seen, Shot, Taker};
use crate::cubemap::{filtered, image, levels};
use crate::origin::WorldOrigin;
use crate::sky::SkyStatus;

/// Side of the cube matte surfaces are lit by.
const DIFFUSE: u32 = 8;
/// How much brighter than the mean a spot of the picture may be: the disc of
/// a sun would else sparkle over everything that is rough.
const SPARKLE: f32 = 8.0;
/// How far the day of the sky moves before the pictures are taken anew.
pub(crate) const DAY_STEP: f32 = 0.1;
pub(crate) const TWILIGHT_STEP: f32 = 0.2;

/// Whether the probes of the maps light, a graphics option.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct ReflectionProbeSettings {
    pub enabled: bool,
}

impl Default for ReflectionProbeSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// A box in which surfaces mirror what is seen from its middle.
#[derive(Component, Debug, Clone)]
#[require(Transform, Visibility)]
pub struct ReflectionProbe {
    pub def: ReflectionProbeDef,
    /// Asked for by [`ReflectionProbe::rebake`].
    stale: bool,
    /// The picture that lights, if one was taken.
    baked: Option<Baked>,
    /// The child that lights.
    lit: Option<Entity>,
    /// The picture is being taken.
    taking: bool,
}

impl ReflectionProbe {
    pub fn new(def: ReflectionProbeDef) -> Self {
        Self {
            def,
            stale: false,
            baked: None,
            lit: None,
            taking: false,
        }
    }

    /// Takes the picture anew, after what is around the probe changed.
    pub fn rebake(&mut self) {
        self.stale = true;
    }

    /// Whether the probe lights with a picture of its own.
    pub fn is_baked(&self) -> bool {
        self.baked.is_some()
    }

    /// Whether the picture is taken right now, or is still to be.
    pub fn is_baking(&self) -> bool {
        self.taking || self.stale || self.baked.is_none()
    }
}

/// What a picture was taken of.
#[derive(Debug, Clone, PartialEq)]
struct Baked {
    size: Vec3,
    side: u32,
    place: DVec3,
    rotation: Quat,
    day: f32,
    twilight: f32,
    /// What the picture is multiplied by to be as bright as what was seen.
    scale: f32,
}

/// The child of a probe that lights.
#[derive(Component, Debug, Clone, Copy)]
struct ProbeLight;

/// The picture that is taken right now.
struct Bake {
    probe: Entity,
    shot: Shot,
    of: Baked,
}

#[derive(Resource, Default)]
struct Baking {
    now: Option<Bake>,
}

/// When the probes are looked after, in `PostUpdate`.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProbeSystems;

pub(crate) fn plugin(app: &mut App, rendered: bool) {
    app.init_resource::<ReflectionProbeSettings>();
    if !rendered {
        return;
    }
    crate::capture::plugin(app);
    app.init_resource::<Baking>().add_systems(
        PostUpdate,
        (light, watch, bake)
            .chain()
            .in_set(ProbeSystems)
            .in_set(CaptureSystems)
            .after(TransformSystems::Propagate),
    );
}

type Lights<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        &'static mut LightProbe,
        Option<&'static mut EnvironmentMapLight>,
    ),
    With<ProbeLight>,
>;

/// Keeps the children that light in step with their probes.
fn light(
    mut commands: Commands,
    settings: Res<ReflectionProbeSettings>,
    mut probes: Query<(Entity, &mut ReflectionProbe)>,
    mut lights: Lights,
    orphans: Query<(Entity, &ChildOf), With<ProbeLight>>,
) {
    for (entity, parent) in &orphans {
        if !probes.contains(parent.parent()) {
            commands.entity(entity).try_despawn();
        }
    }
    for (entity, mut probe) in &mut probes {
        let wanted = settings.enabled && probe.baked.is_some();
        let lit = probe.lit.filter(|lit| lights.contains(*lit));
        match (wanted, lit) {
            (false, None) => {}
            (false, Some(lit)) => {
                commands.entity(lit).try_despawn();
                probe.bypass_change_detection().lit = None;
            }
            (true, None) => {
                // the picture went with the child, it is taken anew
                let probe = probe.bypass_change_detection();
                probe.baked = None;
                probe.lit = None;
            }
            (true, Some(lit)) => {
                let Ok((mut transform, mut falloff, map)) = lights.get_mut(lit) else {
                    continue;
                };
                let size = probe.def.size.max(Vec3::splat(0.01));
                if transform.scale != size {
                    transform.scale = size;
                }
                let fade = Vec3::splat(probe.def.falloff.clamp(0.0, 1.0));
                if falloff.falloff != fade {
                    falloff.falloff = fade;
                }
                let scale = probe.baked.as_ref().map_or(1.0, |baked| baked.scale);
                let intensity = probe.def.intensity.max(0.0) * scale;
                if let Some(mut map) = map
                    && map.intensity != intensity
                {
                    map.intensity = intensity;
                }
            }
        }
        let _ = entity;
    }
}

/// Finds the probes whose picture no longer fits.
fn watch(
    origin: Option<Res<WorldOrigin>>,
    sky: Option<Res<SkyStatus>>,
    capture: Res<Capture>,
    mut probes: Query<(&mut ReflectionProbe, &GlobalTransform)>,
) {
    let arrived = &capture.arrived;
    let (day, twilight) = sky
        .as_ref()
        .map_or((1.0, 0.0), |sky| (sky.state.day_factor, sky.state.twilight));
    for (mut probe, place) in &mut probes {
        let Some(baked) = &probe.baked else {
            continue;
        };
        let (_, rotation, translation) = place.to_scale_rotation_translation();
        let world = match &origin {
            Some(origin) => origin.to_world(translation),
            None => translation.as_dvec3(),
        };
        let reach = probe.def.size.max_element() + 20.0;
        let stale = baked.size != probe.def.size
            || baked.side != probe.def.side()
            || baked.place.distance(world) > 0.05
            || baked.rotation.angle_between(rotation) > 0.01
            || (baked.day - day).abs() > DAY_STEP
            || (baked.twilight - twilight).abs() > TWILIGHT_STEP
            || arrived.iter().any(|at| at.distance(translation) < reach);
        if stale && !probe.stale {
            probe.bypass_change_detection().stale = true;
        }
    }
}

/// Takes the pictures, one probe at a time.
#[allow(clippy::too_many_arguments)]
fn bake(
    mut commands: Commands,
    time: Res<Time>,
    settings: Res<ReflectionProbeSettings>,
    origin: Option<Res<WorldOrigin>>,
    sky: Option<Res<SkyStatus>>,
    mut capture: ResMut<Capture>,
    mut baking: ResMut<Baking>,
    mut images: ResMut<Assets<Image>>,
    mut probes: Query<(Entity, &mut ReflectionProbe, &GlobalTransform)>,
) {
    let baking = &mut *baking;
    capture.probe_waits = settings.enabled
        && (probes.iter()).any(|(_, probe, _)| probe.stale || probe.baked.is_none());

    if let Some(bake) = &mut baking.now {
        let alive = settings.enabled && probes.contains(bake.probe);
        if !alive {
            let bake = baking.now.take().unwrap();
            bake.shot.stop(&mut commands, &mut images);
            capture.taker = None;
            return;
        }
        if !bake.shot.tick(&mut commands, time.delta_secs()) {
            return;
        }
        let bake = baking.now.take().unwrap();
        capture.taker = None;
        capture.warm = true;
        if let Ok((_, mut probe, _)) = probes.get_mut(bake.probe) {
            probe.bypass_change_detection().taking = false;
        }
        let faces = bake
            .shot
            .take(&mut commands, &mut images)
            .pop()
            .unwrap_or_default();
        let side = bake.of.side;
        if let Some(seen) = Seen::new(side, &faces, SPARKLE)
            && let Ok((entity, mut probe, _)) = probes.get_mut(bake.probe)
        {
            let size = bake.of.size.max(Vec3::splat(0.01));
            let (diffuse, specular) = filtered(DIFFUSE, side, size, &|ray, roughness| {
                seen.light(ray, roughness)
            });
            let map = EnvironmentMapLight {
                diffuse_map: images.add(image(DIFFUSE, 1, &diffuse)),
                specular_map: images.add(image(side, levels(side), &specular)),
                intensity: probe.def.intensity.max(0.0) * bake.of.scale,
                ..default()
            };
            let probe = probe.bypass_change_detection();
            match probe.lit {
                Some(lit) => {
                    commands.entity(lit).try_insert(map);
                }
                None => {
                    let lit = commands
                        .spawn((
                            ProbeLight,
                            ChildOf(entity),
                            Transform::from_scale(size),
                            LightProbe {
                                falloff: Vec3::splat(probe.def.falloff.clamp(0.0, 1.0)),
                            },
                            map,
                        ))
                        .id();
                    probe.lit = Some(lit);
                }
            }
            probe.baked = Some(bake.of.clone());
        }
        return;
    }

    if !settings.enabled || !capture.may(Taker::Probe) {
        return;
    }
    let (day, twilight) = sky
        .as_ref()
        .map_or((1.0, 0.0), |sky| (sky.state.day_factor, sky.state.twilight));
    let waiting = (probes.iter_mut()).find(|(_, probe, _)| probe.stale || probe.baked.is_none());
    let Some((entity, mut probe, place)) = waiting else {
        return;
    };
    let (_, rotation, translation) = place.to_scale_rotation_translation();
    let side = probe.def.side();
    let shot = Shot::start(
        &mut commands,
        &mut images,
        &[(translation, rotation)],
        side,
        true,
        !capture.warm,
    );
    let probe = probe.bypass_change_detection();
    probe.stale = false;
    probe.taking = true;
    capture.taker = Some(Taker::Probe);
    baking.now = Some(Bake {
        probe: entity,
        shot,
        of: Baked {
            size: probe.def.size,
            side,
            place: match &origin {
                Some(origin) => origin.to_world(translation),
                None => translation.as_dvec3(),
            },
            rotation,
            day,
            twilight,
            scale: crate::capture::scale(),
        },
    });
}
