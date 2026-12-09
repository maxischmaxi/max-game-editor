//! Reflection probes: boxes in which surfaces mirror and are lit by what is
//! seen from the middle of the box, in place of the sky.
//!
//! The picture is taken by the runtime itself once the map is there: six
//! cameras look out of the probe for a moment, what they saw is read back
//! and blurred on the cpu as the light of the sky is. So a picture always
//! fits its map, and nothing is asked of the device but to draw.

use std::f32::consts::FRAC_PI_2;

use bevy::camera::{Exposure, Hdr, ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::tonemapping::DebandDither;
use bevy::light::{EnvironmentMapLight, LightProbe};
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::render::gpu_readback::{ReadbackComplete, ReadbackOnce};
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::{NoIndirectDrawing, Tonemapping};
use bevy::world_serialization::WorldInstanceReady;
use mge_format::ReflectionProbeDef;

use crate::cubemap::{filtered, image, levels, luminance, unhalf};
use crate::graphics::NoGraphicsSettings;
use crate::look::NoMapLook;
use crate::origin::WorldOrigin;
use crate::sky::{SkyCamera, SkyStatus};

/// Side of the cube matte surfaces are lit by.
const DIFFUSE: u32 = 8;
/// Frames and seconds the cameras of the first picture draw before it is
/// read: what they see is drawn only once its pipelines are there.
const WARM_FRAMES: u32 = 30;
const WARM_SECONDS: f32 = 0.75;
/// Frames the cameras of a later picture draw before it is read.
const FRAMES: u32 = 6;
/// Seconds without a new model before a probe that waits takes its picture.
const SETTLE: f32 = 0.5;
/// How much brighter than the mean a spot of the picture may be: the disc of
/// a sun would else sparkle over everything that is rough.
const SPARKLE: f32 = 8.0;
/// How far the day of the sky moves before the pictures are taken anew.
const DAY_STEP: f32 = 0.1;
const TWILIGHT_STEP: f32 = 0.2;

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
}

impl ReflectionProbe {
    pub fn new(def: ReflectionProbeDef) -> Self {
        Self {
            def,
            stale: false,
            baked: None,
            lit: None,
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

/// A camera that takes a picture for a probe, for systems that look for the
/// camera of the player.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct ProbeCamera;

/// The picture that is taken right now.
struct Bake {
    id: u32,
    probe: Entity,
    cameras: [Entity; 6],
    images: [Handle<Image>; 6],
    faces: [Option<Vec<u8>>; 6],
    frames: u32,
    seconds: f32,
    reading: bool,
    of: Baked,
}

#[derive(Resource, Default)]
struct Baking {
    now: Option<Bake>,
    count: u32,
    /// Seconds since a model was last there.
    quiet: f32,
    /// Where models came to be since the last frame.
    arrived: Vec<Vec3>,
}

/// When the probes are looked after, in `PostUpdate`.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProbeSystems;

pub(crate) fn plugin(app: &mut App, rendered: bool) {
    app.init_resource::<ReflectionProbeSettings>();
    if !rendered {
        return;
    }
    app.init_resource::<Baking>()
        .add_observer(arrived)
        .add_systems(
            PostUpdate,
            (light, watch, bake)
                .chain()
                .in_set(ProbeSystems)
                .after(TransformSystems::Propagate),
        );
}

fn arrived(
    ready: On<WorldInstanceReady>,
    places: Query<&GlobalTransform>,
    mut baking: ResMut<Baking>,
) {
    baking.quiet = 0.0;
    if let Ok(place) = places.get(ready.event_target()) {
        baking.arrived.push(place.translation());
    }
}

/// The directions a camera of a face looks and holds its head, in the axes
/// of the probe.
const FACES: [(Vec3, Vec3); 6] = [
    (Vec3::X, Vec3::Y),
    (Vec3::NEG_X, Vec3::Y),
    (Vec3::Y, Vec3::NEG_Z),
    (Vec3::NEG_Y, Vec3::Z),
    (Vec3::Z, Vec3::Y),
    (Vec3::NEG_Z, Vec3::Y),
];

/// What six cameras saw, with smaller steps of it for what is rough.
struct Seen {
    /// Per step the side and the six faces, row after row from the top.
    steps: Vec<(u32, Vec<Vec3>)>,
}

impl Seen {
    /// Of the bytes read back per face, rows may be longer than the picture.
    fn new(side: u32, faces: &[Vec<u8>; 6]) -> Option<Self> {
        let texels = (side * side) as usize;
        let mut first = Vec::with_capacity(texels * 6);
        for face in faces {
            let stride = face.len() / side as usize;
            if stride < side as usize * 8 {
                return None;
            }
            for y in 0..side as usize {
                let row = &face[y * stride..y * stride + side as usize * 8];
                for texel in row.chunks_exact(8) {
                    let channel = |at: usize| unhalf(u16::from_le_bytes([texel[at], texel[at + 1]]));
                    let color = Vec3::new(channel(0), channel(2), channel(4));
                    first.push(if color.is_finite() { color.max(Vec3::ZERO) } else { Vec3::ZERO });
                }
            }
        }
        let mean = first.iter().map(|color| luminance(*color)).sum::<f32>() / first.len() as f32;
        let most = mean * SPARKLE;
        for color in &mut first {
            let bright = luminance(*color);
            if bright > most && bright > 0.0 {
                *color *= most / bright;
            }
        }
        let mut steps = vec![(side, first)];
        while let Some((side, last)) = steps.last().filter(|(side, _)| *side > 1) {
            let (side, half) = (*side as usize, *side as usize / 2);
            let mut next = Vec::with_capacity(half * half * 6);
            for face in 0..6 {
                let at = |x: usize, y: usize| last[face * side * side + y * side + x];
                for y in 0..half {
                    for x in 0..half {
                        let sum = at(2 * x, 2 * y)
                            + at(2 * x + 1, 2 * y)
                            + at(2 * x, 2 * y + 1)
                            + at(2 * x + 1, 2 * y + 1);
                        next.push(sum / 4.0);
                    }
                }
            }
            steps.push((half as u32, next));
        }
        Some(Self { steps })
    }

    /// The light from a direction, in the axes of the probe, as blurred as a
    /// surface of a roughness is served by.
    fn light(&self, ray: Vec3, roughness: f32) -> Vec3 {
        // at least four texels a face, a face is not blurred into the next
        let last = self.steps.len().saturating_sub(3);
        let step = ((roughness * 0.6 * (self.steps.len() - 1) as f32).round() as usize).min(last);
        let (side, texels) = &self.steps[step];
        let side = *side as usize;
        let (face, (forward, up)) = (FACES.iter().copied().enumerate())
            .max_by(|(_, a), (_, b)| ray.dot(a.0).total_cmp(&ray.dot(b.0)))
            .unwrap();
        let depth = ray.dot(forward).max(1e-6);
        let x = ray.dot(forward.cross(up)) / depth;
        let y = ray.dot(up) / depth;
        let u = ((x + 1.0) * 0.5 * side as f32 - 0.5).clamp(0.0, side as f32 - 1.0);
        let v = ((1.0 - y) * 0.5 * side as f32 - 0.5).clamp(0.0, side as f32 - 1.0);
        let (x0, y0) = (u.floor() as usize, v.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(side - 1), (y0 + 1).min(side - 1));
        let (fx, fy) = (u - x0 as f32, v - y0 as f32);
        let at = |x: usize, y: usize| texels[face * side * side + y * side + x];
        at(x0, y0).lerp(at(x1, y0), fx).lerp(at(x0, y1).lerp(at(x1, y1), fx), fy)
    }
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
    time: Res<Time>,
    origin: Option<Res<WorldOrigin>>,
    sky: Option<Res<SkyStatus>>,
    mut baking: ResMut<Baking>,
    mut probes: Query<(&mut ReflectionProbe, &GlobalTransform)>,
) {
    baking.quiet += time.delta_secs();
    let arrived = std::mem::take(&mut baking.arrived);
    let (day, twilight) = sky.as_ref().map_or((1.0, 0.0), |sky| {
        (sky.state.day_factor, sky.state.twilight)
    });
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

/// The cameras of a picture, where the probe is.
fn cameras(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    place: Vec3,
    rotation: Quat,
    side: u32,
) -> ([Entity; 6], [Handle<Image>; 6]) {
    let mut spawned = [Entity::PLACEHOLDER; 6];
    let mut targets: [Handle<Image>; 6] = default();
    for (face, (forward, up)) in FACES.into_iter().enumerate() {
        let mut target = Image::new_target_texture(side, side, TextureFormat::Rgba16Float, None);
        target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = images.add(target);
        let look = Transform::IDENTITY.looking_to(forward, up).rotation;
        spawned[face] = commands
            .spawn((
                ProbeCamera,
                Camera3d::default(),
                Camera {
                    order: -64 - face as isize,
                    ..default()
                },
                RenderTarget::Image(ImageRenderTarget {
                    handle: target.clone(),
                    scale_factor: 1.0,
                }),
                Projection::Perspective(PerspectiveProjection {
                    fov: FRAC_PI_2,
                    aspect_ratio: 1.0,
                    near: 0.05,
                    ..default()
                }),
                Transform::from_translation(place).with_rotation(rotation * look),
                Hdr,
                Msaa::Off,
                Tonemapping::None,
                DebandDither::Disabled,
                Exposure::default(),
                (
                    NoMapLook,
                    NoGraphicsSettings,
                    // six views for a moment are not worth the passes that
                    // build draw calls, and culled on the gpu the tiles of
                    // a terrain went missing from the pictures
                    NoIndirectDrawing,
                    SkyCamera {
                        fog: false,
                        hdr: false,
                        bloom: false,
                        tonemapping: false,
                        light: true,
                    },
                ),
            ))
            .id();
        targets[face] = target;
    }
    (spawned, targets)
}

/// Takes the pictures, one probe at a time.
#[allow(clippy::too_many_arguments)]
fn bake(
    mut commands: Commands,
    time: Res<Time>,
    settings: Res<ReflectionProbeSettings>,
    origin: Option<Res<WorldOrigin>>,
    sky: Option<Res<SkyStatus>>,
    mut baking: ResMut<Baking>,
    mut images: ResMut<Assets<Image>>,
    mut probes: Query<(Entity, &mut ReflectionProbe, &GlobalTransform)>,
) {
    let baking = &mut *baking;
    let drop_bake = |commands: &mut Commands, images: &mut Assets<Image>, bake: Bake| {
        for camera in bake.cameras {
            commands.entity(camera).try_despawn();
        }
        for target in &bake.images {
            images.remove(target);
        }
    };

    if let Some(bake) = &mut baking.now {
        let alive = settings.enabled && probes.contains(bake.probe);
        if !alive {
            let bake = baking.now.take().unwrap();
            drop_bake(&mut commands, &mut images, bake);
            return;
        }
        bake.frames += 1;
        bake.seconds += time.delta_secs();
        let first = baking.count == 0;
        let drawn = match first {
            true => bake.frames >= WARM_FRAMES && bake.seconds >= WARM_SECONDS,
            false => bake.frames >= FRAMES,
        };
        if drawn && !bake.reading {
            bake.reading = true;
            let id = bake.id;
            for (face, target) in bake.images.iter().enumerate() {
                commands.spawn(ReadbackOnce::texture(target.clone())).observe(
                    move |read: On<ReadbackComplete>,
                          mut baking: ResMut<Baking>,
                          mut commands: Commands| {
                        if let Some(bake) = baking.now.as_mut().filter(|bake| bake.id == id) {
                            bake.faces[face] = Some(read.data.clone());
                        }
                        commands.entity(read.entity).try_despawn();
                    },
                );
            }
        }
        if !bake.faces.iter().all(Option::is_some) {
            return;
        }
        let mut bake = baking.now.take().unwrap();
        baking.count += 1;
        let faces = std::mem::take(&mut bake.faces).map(Option::unwrap_or_default);
        let side = bake.of.side;
        if let Some(seen) = Seen::new(side, &faces)
            && let Ok((entity, mut probe, _)) = probes.get_mut(bake.probe)
        {
            let size = bake.of.size.max(Vec3::splat(0.01));
            let (diffuse, specular) =
                filtered(DIFFUSE, side, size, &|ray, roughness| seen.light(ray, roughness));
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
        drop_bake(&mut commands, &mut images, bake);
        return;
    }

    if !settings.enabled || baking.quiet < SETTLE {
        return;
    }
    let (day, twilight) = sky.as_ref().map_or((1.0, 0.0), |sky| {
        (sky.state.day_factor, sky.state.twilight)
    });
    let waiting = (probes.iter_mut()).find(|(_, probe, _)| probe.stale || probe.baked.is_none());
    let Some((entity, mut probe, place)) = waiting else {
        return;
    };
    let (_, rotation, translation) = place.to_scale_rotation_translation();
    let side = probe.def.side();
    let (spawned, targets) = cameras(&mut commands, &mut images, translation, rotation, side);
    probe.bypass_change_detection().stale = false;
    baking.now = Some(Bake {
        id: baking.count,
        probe: entity,
        cameras: spawned,
        images: targets,
        faces: default(),
        frames: 0,
        seconds: 0.0,
        reading: false,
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
            scale: 1.0 / Exposure::default().exposure(),
        },
    });
}

#[cfg(test)]
mod tests {
    use crate::cubemap::half;

    use super::*;

    /// Six faces of a side, each of one color.
    fn faces(side: u32, colors: [Vec3; 6], stride: usize) -> [Vec<u8>; 6] {
        colors.map(|color| {
            let mut face = vec![0; stride * side as usize];
            for y in 0..side as usize {
                for x in 0..side as usize {
                    let at = y * stride + x * 8;
                    for (channel, value) in [color.x, color.y, color.z, 1.0].into_iter().enumerate() {
                        let bytes = half(value).to_le_bytes();
                        face[at + channel * 2..at + channel * 2 + 2].copy_from_slice(&bytes);
                    }
                }
            }
            face
        })
    }

    const COLORS: [Vec3; 6] = [
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 1.0, 0.0),
        Vec3::new(0.0, 1.0, 1.0),
        Vec3::new(1.0, 0.0, 1.0),
    ];

    #[test]
    fn a_direction_is_seen_by_the_camera_that_looked_there() {
        // rows of 16 texels are read back padded to 256 bytes
        let seen = Seen::new(16, &faces(16, COLORS, 256)).unwrap();
        assert_eq!(seen.steps.len(), 5);
        for (face, (forward, _)) in FACES.into_iter().enumerate() {
            assert_eq!(seen.light(forward, 0.0), COLORS[face]);
            assert_eq!(seen.light(forward, 1.0), COLORS[face]);
        }
        let between = Vec3::new(1.0, 0.2, 0.3).normalize();
        assert_eq!(seen.light(between, 0.0), COLORS[0]);
        // too few bytes are no picture
        assert!(Seen::new(16, &faces(8, COLORS, 64)).is_none());
    }

    #[test]
    fn the_top_of_a_face_is_up() {
        let side = 16usize;
        // dim all around: a lone bright row would be held down as a spark
        let mut read = faces(16, [Vec3::splat(0.25); 6], 128);
        // the first row of the face that looks along +x is lit
        for x in 0..side {
            let bytes = half(1.0).to_le_bytes();
            read[0][x * 8..x * 8 + 2].copy_from_slice(&bytes);
        }
        let seen = Seen::new(16, &read).unwrap();
        assert!(seen.light(Vec3::new(1.0, 0.93, 0.0).normalize(), 0.0).x > 0.9);
        assert_eq!(seen.light(Vec3::new(1.0, -0.93, 0.0).normalize(), 0.0).x, 0.25);
    }

    #[test]
    fn a_spark_is_held_down() {
        let side = 16usize;
        let mut read = faces(16, [Vec3::splat(0.1); 6], 128);
        for channel in 0..3 {
            let bytes = half(5000.0).to_le_bytes();
            read[2][channel * 2..channel * 2 + 2].copy_from_slice(&bytes);
        }
        let seen = Seen::new(16, &read).unwrap();
        let spark = seen.steps[0].1[2 * side * side];
        assert!(spark.x > 0.1 && spark.x < 30.0, "{spark}");
    }

    #[test]
    fn the_cameras_look_along_the_faces() {
        for (forward, up) in FACES {
            let look = Transform::IDENTITY.looking_to(forward, up);
            assert!(look.forward().dot(forward) > 0.999);
            assert!(look.up().dot(up) > 0.999);
            assert!(look.right().dot(forward.cross(up)) > 0.999);
        }
    }
}
