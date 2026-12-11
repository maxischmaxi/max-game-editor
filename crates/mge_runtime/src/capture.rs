//! Pictures of what is around a place: six cameras look out of it for a
//! moment and what they saw is read back to the cpu. Reflection probes and
//! light volumes both take theirs here, one after the other.

use std::f32::consts::FRAC_PI_2;
use std::sync::{Arc, Mutex};

use bevy::camera::{Exposure, Hdr, ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::tonemapping::DebandDither;
use bevy::prelude::*;
use bevy::render::gpu_readback::{ReadbackComplete, ReadbackOnce};
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::{NoIndirectDrawing, Tonemapping};
use bevy::world_serialization::WorldInstanceReady;

use crate::cubemap::{luminance, unhalf};
use crate::graphics::NoGraphicsSettings;
use crate::look::NoMapLook;
use crate::sky::SkyCamera;

/// Frames and seconds the cameras of the first picture draw before it is
/// read: what they see is drawn only once its pipelines are there.
const WARM_FRAMES: u32 = 30;
const WARM_SECONDS: f32 = 0.75;
/// Frames the cameras of a later picture draw before it is read.
const FRAMES: u32 = 6;
/// Seconds without a new model before pictures are taken.
pub(crate) const SETTLE: f32 = 0.5;

/// Who takes pictures right now; one at a time, as each costs a lot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Taker {
    Probe,
    Volume,
}

/// What the takers of pictures share.
#[derive(Resource, Default)]
pub(crate) struct Capture {
    /// Who takes pictures right now.
    pub(crate) taker: Option<Taker>,
    /// A probe waits for its picture, it goes first.
    pub(crate) probe_waits: bool,
    /// Whether a picture was taken yet: the first waits for the pipelines.
    pub(crate) warm: bool,
    /// Seconds since a model was last there.
    pub(crate) quiet: f32,
    /// Where models came to be in the last frame.
    pub(crate) arrived: Vec<Vec3>,
    /// Where models came to be since then.
    coming: Vec<Vec3>,
}

impl Capture {
    /// Whether `taker` may start pictures now.
    pub(crate) fn may(&self, taker: Taker) -> bool {
        self.quiet >= SETTLE && self.taker.is_none() && (taker == Taker::Probe || !self.probe_waits)
    }
}

/// When pictures are taken and looked after, in `PostUpdate`.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct CaptureSystems;

pub(crate) fn plugin(app: &mut App) {
    if app.world().contains_resource::<Capture>() {
        return;
    }
    app.init_resource::<Capture>()
        .add_observer(arrived)
        .add_systems(
            PostUpdate,
            settle
                .before(CaptureSystems)
                .after(TransformSystems::Propagate),
        );
}

fn arrived(
    ready: On<WorldInstanceReady>,
    places: Query<&GlobalTransform>,
    mut capture: ResMut<Capture>,
) {
    capture.quiet = 0.0;
    if let Ok(place) = places.get(ready.event_target()) {
        capture.coming.push(place.translation());
    }
}

fn settle(time: Res<Time>, mut capture: ResMut<Capture>) {
    capture.quiet += time.delta_secs();
    capture.arrived = std::mem::take(&mut capture.coming);
}

/// Cameras of shots kept to take the next pictures with, for who takes
/// pictures again and again: new cameras would build their views and
/// pictures anew each time. They stand still and do not draw meanwhile.
#[derive(Default)]
pub(crate) struct Rig {
    sets: Vec<([Entity; 6], [Handle<Image>; 6])>,
    side: u32,
    light: bool,
}

impl Rig {
    /// Takes the cameras and their pictures away.
    pub(crate) fn clear(&mut self, commands: &mut Commands, images: &mut Assets<Image>) {
        for (cameras, targets) in self.sets.drain(..) {
            for camera in cameras {
                commands.entity(camera).try_despawn();
            }
            for target in &targets {
                images.remove(target);
            }
        }
    }
}

/// Pictures taken from some places at once, each of six faces.
pub(crate) struct Shot {
    cameras: Vec<Entity>,
    images: Vec<Handle<Image>>,
    read: Vec<Arc<Mutex<Option<Vec<u8>>>>>,
    /// The read-backs still on their way, gone with the shot.
    readers: Vec<Entity>,
    frames: u32,
    seconds: f32,
    reading: bool,
    /// The cameras stopped drawing.
    idle: bool,
    /// All cameras were kept from pictures before, their pictures are there.
    kept: bool,
    /// The cameras wait for the pipelines.
    warm: bool,
    /// Frames drawn before reading when not warming.
    wanted: u32,
}

impl Shot {
    /// Cameras at each place, turned by `rotation`, each face `side` texels.
    /// Without `light` what they see is not lit by the sky.
    pub(crate) fn start(
        commands: &mut Commands,
        images: &mut Assets<Image>,
        places: &[(Vec3, Quat)],
        side: u32,
        light: bool,
        warm: bool,
    ) -> Self {
        let mut shot = Shot {
            cameras: Vec::with_capacity(places.len() * 6),
            images: Vec::with_capacity(places.len() * 6),
            read: Vec::new(),
            readers: Vec::new(),
            frames: 0,
            seconds: 0.0,
            reading: false,
            idle: false,
            kept: false,
            warm,
            wanted: FRAMES,
        };
        for (index, (place, rotation)) in places.iter().enumerate() {
            let first = -64 - 6 * index as isize;
            let (spawned, targets) =
                cameras(commands, images, *place, *rotation, side, first, light);
            shot.cameras.extend(spawned);
            shot.images.extend(targets);
        }
        shot.read = (0..shot.images.len()).map(|_| default()).collect();
        shot
    }

    /// Like [`Shot::start`], with the cameras kept in `rig` where it has
    /// them, moved to the places and drawing again.
    pub(crate) fn start_in(
        rig: &mut Rig,
        commands: &mut Commands,
        images: &mut Assets<Image>,
        places: &[(Vec3, Quat)],
        side: u32,
        light: bool,
        warm: bool,
    ) -> Self {
        if rig.side != side || rig.light != light {
            rig.clear(commands, images);
            (rig.side, rig.light) = (side, light);
        }
        let mut shot = Self::start(commands, images, &[], side, light, warm);
        shot.kept = true;
        for (index, (place, rotation)) in places.iter().enumerate() {
            let first = -64 - 6 * index as isize;
            let (spawned, targets) = match rig.sets.pop() {
                Some((kept, targets)) => {
                    for (face, (forward, up)) in FACES.into_iter().enumerate() {
                        let look = Transform::IDENTITY.looking_to(forward, up).rotation;
                        let mut camera = commands.entity(kept[face]);
                        let moved =
                            Transform::from_translation(*place).with_rotation(*rotation * look);
                        // pictures are taken after the transforms were
                        // passed on this frame, the global one goes along
                        camera.insert((moved, GlobalTransform::from(moved)));
                        camera.entry::<Camera>().and_modify(move |mut camera| {
                            camera.is_active = true;
                            camera.order = first - face as isize;
                        });
                    }
                    (kept, targets)
                }
                None => {
                    shot.kept = false;
                    cameras(commands, images, *place, *rotation, side, first, light)
                }
            };
            shot.cameras.extend(spawned);
            shot.images.extend(targets);
        }
        shot.read = (0..shot.images.len()).map(|_| default()).collect();
        shot
    }

    /// Reads after `frames` frames instead, once warm.
    pub(crate) fn frames(mut self, frames: u32) -> Self {
        self.wanted = frames.max(1);
        self
    }

    /// Reads the pictures back as soon as they are drawn, in the frame the
    /// cameras start: for cameras of a [`Rig`] whose pipelines are there.
    pub(crate) fn at_once(mut self, commands: &mut Commands) -> Self {
        if !self.warm && self.kept {
            self.request(commands);
        }
        self
    }

    /// Asks for the pictures; read back after the cameras drew this frame.
    fn request(&mut self, commands: &mut Commands) {
        self.reading = true;
        for (target, slot) in self.images.iter().zip(&self.read) {
            let slot = slot.clone();
            let reader = commands
                .spawn(ReadbackOnce::texture(target.clone()))
                .observe(move |read: On<ReadbackComplete>, mut commands: Commands| {
                    if let Ok(mut slot) = slot.lock() {
                        *slot = Some(read.data.clone());
                    }
                    commands.entity(read.entity).try_despawn();
                })
                .id();
            self.readers.push(reader);
        }
    }

    /// Counts a frame; true once every face was read back.
    pub(crate) fn tick(&mut self, commands: &mut Commands, seconds: f32) -> bool {
        self.frames += 1;
        self.seconds += seconds;
        let drawn = match self.warm {
            true => self.frames >= WARM_FRAMES && self.seconds >= WARM_SECONDS,
            false => self.frames >= self.wanted,
        };
        // the frame the read-backs went out draws once more and copies its
        // picture; the read-back takes a few frames more without the cameras
        if self.reading && !self.idle {
            self.idle = true;
            for camera in &self.cameras {
                commands
                    .entity(*camera)
                    .entry::<Camera>()
                    .and_modify(|mut camera| camera.is_active = false);
            }
        }
        if drawn && !self.reading {
            self.request(commands);
        }
        self.reading && (self.read.iter()).all(|slot| slot.lock().is_ok_and(|slot| slot.is_some()))
    }

    /// The six faces read back per place, and the cameras gone.
    pub(crate) fn take(
        self,
        commands: &mut Commands,
        images: &mut Assets<Image>,
    ) -> Vec<[Vec<u8>; 6]> {
        let read = self.read_all();
        self.stop(commands, images);
        read
    }

    /// The six faces read back per place, the cameras kept in `rig`.
    pub(crate) fn keep(self, rig: &mut Rig, commands: &mut Commands) -> Vec<[Vec<u8>; 6]> {
        for reader in &self.readers {
            commands.entity(*reader).try_despawn();
        }
        for camera in &self.cameras {
            commands
                .entity(*camera)
                .entry::<Camera>()
                .and_modify(|mut camera| camera.is_active = false);
        }
        let read = self.read_all();
        for (cameras, targets) in self
            .cameras
            .chunks_exact(6)
            .zip(self.images.chunks_exact(6))
        {
            rig.sets.push((
                std::array::from_fn(|face| cameras[face]),
                std::array::from_fn(|face| targets[face].clone()),
            ));
        }
        read
    }

    fn read_all(&self) -> Vec<[Vec<u8>; 6]> {
        let read: Vec<Vec<u8>> = (self.read.iter())
            .map(|slot| {
                slot.lock()
                    .ok()
                    .and_then(|mut slot| slot.take())
                    .unwrap_or_default()
            })
            .collect();
        read.chunks_exact(6)
            .map(|faces| std::array::from_fn(|face| faces[face].clone()))
            .collect()
    }

    /// Takes the cameras and their pictures away.
    /// A read-back still waiting goes too: its picture is gone, it would wait
    /// for it forever. One that arrives after is dropped with its entity.
    pub(crate) fn stop(self, commands: &mut Commands, images: &mut Assets<Image>) {
        for reader in self.readers {
            commands.entity(reader).try_despawn();
        }
        for camera in self.cameras {
            commands.entity(camera).try_despawn();
        }
        for target in &self.images {
            images.remove(target);
        }
    }
}

/// What a picture is multiplied by to be as bright as what was seen.
pub(crate) fn scale() -> f32 {
    1.0 / Exposure::default().exposure()
}

/// A camera that takes a picture for a probe, for systems that look for the
/// camera of the player.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct ProbeCamera;

/// The directions a camera of a face looks and holds its head, in the axes
/// of the probe.
pub(crate) const FACES: [(Vec3, Vec3); 6] = [
    (Vec3::X, Vec3::Y),
    (Vec3::NEG_X, Vec3::Y),
    (Vec3::Y, Vec3::NEG_Z),
    (Vec3::NEG_Y, Vec3::Z),
    (Vec3::Z, Vec3::Y),
    (Vec3::NEG_Z, Vec3::Y),
];

/// What six cameras saw, with smaller steps of it for what is rough.
pub(crate) struct Seen {
    /// Per step the side and the six faces, row after row from the top.
    pub(crate) steps: Vec<(u32, Vec<Vec3>)>,
}

impl Seen {
    /// Of the bytes read back per face, rows may be longer than the picture.
    /// No spot is brighter than `sparkle` times the mean.
    pub(crate) fn new(side: u32, faces: &[Vec<u8>; 6], sparkle: f32) -> Option<Self> {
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
                    let channel =
                        |at: usize| unhalf(u16::from_le_bytes([texel[at], texel[at + 1]]));
                    let color = Vec3::new(channel(0), channel(2), channel(4));
                    first.push(if color.is_finite() {
                        color.max(Vec3::ZERO)
                    } else {
                        Vec3::ZERO
                    });
                }
            }
        }
        let mean = first.iter().map(|color| luminance(*color)).sum::<f32>() / first.len() as f32;
        let most = mean * sparkle;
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
    pub(crate) fn light(&self, ray: Vec3, roughness: f32) -> Vec3 {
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
        at(x0, y0)
            .lerp(at(x1, y0), fx)
            .lerp(at(x0, y1).lerp(at(x1, y1), fx), fy)
    }
}

/// Six cameras that look out of a place, `first` is the order of the first
/// of them. Without `light` what they see is lit by lamps and the sun only.
#[allow(clippy::too_many_arguments)]
fn cameras(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    place: Vec3,
    rotation: Quat,
    side: u32,
    first: isize,
    light: bool,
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
                    order: first - face as isize,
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
                        light,
                    },
                ),
            ))
            .id();
        if !light {
            // the ambient light of the world would light it twice
            commands.entity(spawned[face]).insert(AmbientLight {
                brightness: 0.0,
                ..default()
            });
        }
        targets[face] = target;
    }
    (spawned, targets)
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
                    for (channel, value) in [color.x, color.y, color.z, 1.0].into_iter().enumerate()
                    {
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
        let seen = Seen::new(16, &faces(16, COLORS, 256), 8.0).unwrap();
        assert_eq!(seen.steps.len(), 5);
        for (face, (forward, _)) in FACES.into_iter().enumerate() {
            assert_eq!(seen.light(forward, 0.0), COLORS[face]);
            assert_eq!(seen.light(forward, 1.0), COLORS[face]);
        }
        let between = Vec3::new(1.0, 0.2, 0.3).normalize();
        assert_eq!(seen.light(between, 0.0), COLORS[0]);
        // too few bytes are no picture
        assert!(Seen::new(16, &faces(8, COLORS, 64), 8.0).is_none());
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
        let seen = Seen::new(16, &read, 8.0).unwrap();
        assert!(seen.light(Vec3::new(1.0, 0.93, 0.0).normalize(), 0.0).x > 0.9);
        assert_eq!(
            seen.light(Vec3::new(1.0, -0.93, 0.0).normalize(), 0.0).x,
            0.25
        );
    }

    #[test]
    fn a_spark_is_held_down() {
        let side = 16usize;
        let mut read = faces(16, [Vec3::splat(0.1); 6], 128);
        for channel in 0..3 {
            let bytes = half(5000.0).to_le_bytes();
            read[2][channel * 2..channel * 2 + 2].copy_from_slice(&bytes);
        }
        let seen = Seen::new(16, &read, 8.0).unwrap();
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
