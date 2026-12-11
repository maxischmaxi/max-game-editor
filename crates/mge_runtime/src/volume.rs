//! Light volumes: boxes filled with a grid of points that each take in the
//! light from all around them, also off walls and floors the sun shines on.
//! Matte surfaces in the box are lit by the points near them instead of by
//! the sky, so rooms are darker than the open and colored by what is in them.
//!
//! The light is taken in by the runtime itself, as the pictures of the
//! reflection probes: a few points at a time, six small cameras look out of
//! each. The first time round what they see is lit by lamps and the sun
//! only, each further time also by the volume itself, a bounce more each.
//! What is seen becomes bevy's irradiance volume.

#[cfg(feature = "avian3d")]
use avian3d::prelude::{ColliderOf, RigidBody, SpatialQuery, SpatialQueryFilter};
use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext, RenderAssetUsages};
use bevy::image::ImageSampler;
use bevy::light::{IrradianceVolume, LightProbe};
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::shader::Shader;
use mge_format::{LightBakeDef, LightVolumeDef};

use crate::assets::{MgeLoadError, read_document};
use crate::capture::{Capture, CaptureSystems, Rig, SETTLE, Seen, Shot, Taker};
use crate::cubemap::{half, matte};
use crate::origin::WorldOrigin;
use crate::probe::{DAY_STEP, TWILIGHT_STEP};
use crate::sky::SkyStatus;
use crate::terrain::Terrain;

/// Points taken in at once, six cameras each. Measured in the room of the
/// example without vsync: 2 took 9.4 s at 4.4 ms a frame, 4 took 8.0 s at
/// 6.8 ms, 6 and 8 took 14 to 16 s at more than 20 ms a frame.
const BATCH: usize = 4;
/// Side of the faces a point sees.
const SIDE: u32 = 16;
/// Frames the cameras of a batch draw before they are read, once warm.
/// One is enough: what they see is lit the same as the frame before, and
/// the room of the example took 7.9 s instead of 11.3 s with three, the
/// picture the same.
const FRAMES: u32 = 1;
/// How much brighter than the mean a spot may be, see the probes.
const SPARKLE: f32 = 8.0;
/// The six sides of an ambient cube, in the order they are kept.
const AXES: [Vec3; 6] = [
    Vec3::X,
    Vec3::NEG_X,
    Vec3::Y,
    Vec3::NEG_Y,
    Vec3::Z,
    Vec3::NEG_Z,
];

/// Whether the light volumes of the maps light, a graphics option.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct LightVolumeSettings {
    pub enabled: bool,
    /// Points a frame live volumes take in anew, 0 keeps them as they are.
    pub live: u32,
}

impl Default for LightVolumeSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            live: 1,
        }
    }
}

/// The light of the six sides of a point, `+x -x +y -y +z -z`, in the axes
/// of the world.
pub type AmbientCube = [Vec3; 6];

/// A box of points that light matte surfaces by what is around them.
#[derive(Component, Debug, Clone)]
#[require(Transform, Visibility)]
pub struct LightVolume {
    pub def: LightVolumeDef,
    /// Asked for by [`LightVolume::rebake`].
    stale: bool,
    /// The light that lights, if it was taken in.
    baked: Option<Baked>,
    /// The child that lights.
    lit: Option<Entity>,
    /// The light is being taken in.
    taking: bool,
    /// The light kept in a file, used instead of taking it in while it fits.
    stored: Option<Handle<MgeLightBake>>,
    /// The file was looked at: it lit, or did not fit and the light is
    /// taken in.
    tried: bool,
    /// Lit by the file right now.
    from_file: bool,
    /// Lit by the file while the map is still coming: models that arrive
    /// then were there when it was taken in.
    settling: bool,
    /// Taken in by the runtime and not yet asked for by [`LightVolume::take_fresh`].
    fresh: bool,
    /// The texture that lights, changed in place while live.
    voxels: Option<Handle<Image>>,
    /// Per point whether something changed near it since it was last taken
    /// in, for live volumes.
    dirty: Vec<bool>,
    /// The point a live volume takes in next when none is dirty.
    next: usize,
    /// How often a live volume took points in anew, the one with the fewest
    /// goes next.
    turns: u64,
}

impl LightVolume {
    pub fn new(def: LightVolumeDef) -> Self {
        Self {
            def,
            stale: false,
            baked: None,
            lit: None,
            taking: false,
            stored: None,
            tried: false,
            from_file: false,
            settling: false,
            fresh: false,
            voxels: None,
            dirty: Vec::new(),
            next: 0,
            turns: 0,
        }
    }

    /// Lights with the light kept in a file while it fits the volume, its
    /// place and the time of day, instead of taking it in when it spawns.
    pub fn with_stored(mut self, stored: Option<Handle<MgeLightBake>>) -> Self {
        self.stored = stored;
        self
    }

    /// The light the runtime took in since it was last asked, to be kept in
    /// a file.
    pub fn take_fresh(&mut self) -> Option<LightBakeDef> {
        match std::mem::take(&mut self.fresh) {
            true => self.baked.clone(),
            false => None,
        }
    }

    /// Whether it lights with the light of a file it was spawned with.
    pub fn is_stored(&self) -> bool {
        self.from_file && self.baked.is_some()
    }

    /// Whether it waits for the file of its light or may take it in.
    fn waits_for_file(&self) -> bool {
        self.stored.is_some() && !self.tried
    }

    /// Takes the light in anew, after what is around the volume changed.
    pub fn rebake(&mut self) {
        self.stale = true;
    }

    /// Whether the volume lights with light of its own.
    pub fn is_baked(&self) -> bool {
        self.baked.is_some()
    }

    /// Whether the light is taken in right now, or is still to be.
    pub fn is_baking(&self) -> bool {
        self.taking || self.stale || self.baked.is_none()
    }

    /// The points as they were taken in: how many along each axis, which
    /// were inside something, and the light of each, `x` running fastest.
    pub fn grid(&self) -> Option<(UVec3, &[bool], &[AmbientCube])> {
        let baked = self.baked.as_ref()?;
        Some((UVec3::from(baked.cells), &baked.blocked, &baked.cubes))
    }
}

/// How far the box that lights reaches out over the box of a volume, on
/// each side. Bevy weighs the light of a volume by how far inside it a
/// surface is, 0 right on the edge; walls on the edge would flicker between
/// lit and unlit.
pub const EDGE: f32 = 0.25;

/// The box that lights and that the points are spread over, a little larger
/// than the box of the volume.
pub fn light_box(size: Vec3) -> Vec3 {
    size.max(Vec3::splat(0.01)) + Vec3::splat(2.0 * EDGE)
}

/// Where a point of a grid lies in the box, a cube of 1 around its middle.
pub fn cell_point(cells: [u32; 3], index: usize) -> Vec3 {
    let [nx, ny, nz] = cells.map(|n| n.max(1) as usize);
    let (x, y, z) = (index % nx, index / nx % ny, index / (nx * ny));
    Vec3::new(
        (x as f32 + 0.5) / nx as f32,
        (y as f32 + 0.5) / ny as f32,
        (z as f32 + 0.5) / nz as f32,
    ) - 0.5
}

/// What the light was taken in for, as it is kept in a file.
type Baked = LightBakeDef;

/// A light bake file as loaded.
#[derive(Asset, TypePath, Debug)]
pub struct MgeLightBake {
    pub def: LightBakeDef,
}

#[derive(TypePath, Default)]
pub struct MgeLightBakeLoader;

impl AssetLoader for MgeLightBakeLoader {
    type Asset = MgeLightBake;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _ctx: &mut LoadContext<'_>,
    ) -> Result<MgeLightBake, MgeLoadError> {
        let def: LightBakeDef = read_document(reader).await?;
        if let Some(problem) = def.problem() {
            warn!("a light bake is broken, the light is taken in anew: {problem}");
            return Ok(MgeLightBake {
                def: LightBakeDef::default(),
            });
        }
        Ok(MgeLightBake { def })
    }

    fn extensions(&self) -> &[&str] {
        &["light"]
    }
}

/// Whether light taken in fits the volume as it stands now.
fn fits(
    baked: &Baked,
    def: &LightVolumeDef,
    world: DVec3,
    rotation: Quat,
    (day, twilight): (f32, f32),
) -> bool {
    // files from before know no walls and light through them
    !baked.reach.is_empty()
        && baked.size == def.size
        && baked.cells == def.cells()
        && baked.bounces == def.passes()
        && baked.place.distance(world) <= 0.05
        && baked.rotation.angle_between(rotation) <= 0.01
        && (baked.day - day).abs() <= DAY_STEP
        && (baked.twilight - twilight).abs() <= TWILIGHT_STEP
}

/// The child of a volume that lights.
#[derive(Component, Debug, Clone, Copy)]
struct VolumeLight;

/// The volume whose light is taken in right now.
struct Bake {
    volume: Entity,
    of: Baked,
    /// 1 for the first time round, which sees no light from all around.
    pass: u32,
    passes: u32,
    /// The next point to take in.
    next: usize,
    /// The points the shot takes in.
    shot: Option<(Shot, Vec<usize>)>,
    /// The volume lit with what is taken in before, so each pass is seen.
    shown: bool,
    /// Per point how far its cameras stand off it, away from a wall right
    /// next to it, in metres along the axes of the volume.
    off: Vec<Vec3>,
    /// The first picture of a pass is still to be taken.
    new_pass: bool,
}

#[derive(Resource, Default)]
struct Baking {
    now: Option<Bake>,
}

/// When the light volumes are looked after, in `PostUpdate`.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VolumeSystems;

pub(crate) fn plugin(app: &mut App, rendered: bool) {
    app.init_resource::<LightVolumeSettings>()
        .init_asset::<MgeLightBake>()
        .init_asset_loader::<MgeLightBakeLoader>();
    if !rendered {
        return;
    }
    crate::capture::plugin(app);
    app.init_resource::<Baking>()
        .init_resource::<Refreshing>()
        .add_systems(
            PostUpdate,
            (light, restore, watch, stir, bake, refresh)
                .chain()
                .in_set(VolumeSystems)
                .in_set(CaptureSystems)
                .after(crate::probe::ProbeSystems)
                .after(TransformSystems::Propagate),
        );
}

/// Lights with the shader of this crate, which leaves out the points behind
/// a wall, for apps that draw.
pub(crate) fn render_plugin(app: &mut App) {
    if !app.world().contains_resource::<AssetServer>() {
        return;
    }
    let bevys = app.world().resource::<AssetServer>().load(BEVY_SHADER);
    app.insert_resource(BevyShader(Some(bevys)))
        .add_systems(Update, take_over_shader);
}

/// Where bevy_pbr keeps the shader of the irradiance volumes.
const BEVY_SHADER: &str = "embedded://bevy_pbr/light_probe/irradiance_volume.wesl";

/// The shader of bevy until this crate put its own in its place.
#[derive(Resource)]
struct BevyShader(Option<Handle<Shader>>);

/// Puts the shader of this crate in place of bevy's once that is loaded,
/// loaded later it would replace this one again.
fn take_over_shader(mut bevys: ResMut<BevyShader>, mut shaders: ResMut<Assets<Shader>>) {
    let Some(handle) = &bevys.0 else {
        return;
    };
    if !shaders.contains(handle) {
        return;
    }
    let ours = Shader::from_wesl(include_str!("irradiance_volume.wesl"), BEVY_SHADER);
    let _ = shaders.insert(handle, ours);
    bevys.0 = None;
}

type Lights<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        &'static mut LightProbe,
        Option<&'static mut IrradianceVolume>,
    ),
    With<VolumeLight>,
>;

/// Keeps the children that light in step with their volumes.
fn light(
    mut commands: Commands,
    settings: Res<LightVolumeSettings>,
    mut volumes: Query<&mut LightVolume>,
    mut lights: Lights,
    orphans: Query<(Entity, &ChildOf), With<VolumeLight>>,
) {
    for (entity, parent) in &orphans {
        if !volumes.contains(parent.parent()) {
            commands.entity(entity).try_despawn();
        }
    }
    for mut volume in &mut volumes {
        let wanted = settings.enabled && volume.baked.is_some();
        let lit = volume.lit.filter(|lit| lights.contains(*lit));
        match (wanted, lit) {
            (false, None) => {}
            (false, Some(lit)) => {
                commands.entity(lit).try_despawn();
                let volume = volume.bypass_change_detection();
                volume.lit = None;
                volume.baked = None;
                // switched on again, the file may still fit
                volume.tried = false;
                volume.from_file = false;
            }
            (true, None) => {
                // the light went with the child, it is taken in anew
                let volume = volume.bypass_change_detection();
                volume.baked = None;
                volume.lit = None;
                volume.tried = false;
                volume.from_file = false;
            }
            (true, Some(lit)) => {
                let Ok((mut transform, mut falloff, voxels)) = lights.get_mut(lit) else {
                    continue;
                };
                let size = light_box(volume.def.size);
                if transform.scale != size {
                    transform.scale = size;
                }
                let fade = Vec3::splat(volume.def.falloff.clamp(0.0, 1.0));
                if falloff.falloff != fade {
                    falloff.falloff = fade;
                }
                let scale = volume.baked.as_ref().map_or(1.0, |baked| baked.scale);
                let intensity = volume.def.intensity.max(0.0) * scale;
                if let Some(mut voxels) = voxels
                    && voxels.intensity != intensity
                {
                    voxels.intensity = intensity;
                }
            }
        }
    }
}

/// Lights the volumes that were spawned with a file of their light by it,
/// while it fits them.
fn restore(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    settings: Res<LightVolumeSettings>,
    server: Res<AssetServer>,
    bakes: Res<Assets<MgeLightBake>>,
    origin: Option<Res<WorldOrigin>>,
    sky: Option<Res<SkyStatus>>,
    mut volumes: Query<(Entity, &mut LightVolume, &GlobalTransform)>,
) {
    if !settings.enabled {
        return;
    }
    let now = sky
        .as_ref()
        .map_or((1.0, 0.0), |sky| (sky.state.day_factor, sky.state.twilight));
    for (entity, mut volume, place) in &mut volumes {
        if !volume.waits_for_file() || volume.taking {
            continue;
        }
        let Some(stored) = volume.stored.clone() else {
            continue;
        };
        let bake = match bakes.get(&stored) {
            Some(bake) => &bake.def,
            None if server.load_state(&stored).is_loading() => continue,
            // added by hand it has no load state and is there or not
            None => {
                volume.bypass_change_detection().tried = true;
                continue;
            }
        };
        let (_, rotation, translation) = place.to_scale_rotation_translation();
        let world = match &origin {
            Some(origin) => origin.to_world(translation),
            None => translation.as_dvec3(),
        };
        let fit = bake.problem().is_none() && fits(bake, &volume.def, world, rotation, now);
        let bake = bake.clone();
        let inner = volume.bypass_change_detection();
        inner.tried = true;
        if !fit {
            debug!("the light kept for a volume does not fit it any more, it is taken in anew");
            continue;
        }
        inner.from_file = true;
        inner.settling = true;
        inner.stale = false;
        show(&mut commands, &mut images, entity, &mut volume, &bake);
    }
}

/// Finds the volumes whose light no longer fits.
fn watch(
    settings: Res<LightVolumeSettings>,
    origin: Option<Res<WorldOrigin>>,
    sky: Option<Res<SkyStatus>>,
    capture: Res<Capture>,
    mut volumes: Query<(&mut LightVolume, &GlobalTransform)>,
) {
    let (day, twilight) = sky
        .as_ref()
        .map_or((1.0, 0.0), |sky| (sky.state.day_factor, sky.state.twilight));
    for (mut volume, place) in &mut volumes {
        let Some(baked) = &volume.baked else {
            continue;
        };
        let (_, rotation, translation) = place.to_scale_rotation_translation();
        let world = match &origin {
            Some(origin) => origin.to_world(translation),
            None => translation.as_dvec3(),
        };
        let reach = volume.def.size.max_element() + 20.0;
        let arrived = (capture.arrived.iter()).any(|at| at.distance(translation) < reach);
        // a live volume follows the day and what arrives point by point
        let then = (baked.day, baked.twilight);
        if volume.def.live
            && settings.live > 0
            && !volume.taking
            && fits(baked, &volume.def, world, rotation, then)
        {
            let day_moved = !fits(baked, &volume.def, world, rotation, (day, twilight));
            if day_moved || arrived {
                let volume = volume.bypass_change_detection();
                volume.dirty.fill(true);
                if let Some(baked) = &mut volume.baked {
                    (baked.day, baked.twilight) = (day, twilight);
                }
            }
            continue;
        }
        let stale = !fits(baked, &volume.def, world, rotation, (day, twilight))
            || arrived && !volume.settling;
        if volume.settling && capture.quiet >= SETTLE {
            volume.bypass_change_detection().settling = false;
        }
        if stale && !volume.stale {
            volume.bypass_change_detection().stale = true;
        }
    }
}

/// Asks the physics and the terrain whether a point is inside something
/// that does not move.
#[derive(bevy::ecs::system::SystemParam)]
struct Solid<'w, 's> {
    #[cfg(feature = "avian3d")]
    query: Option<SpatialQuery<'w, 's>>,
    #[cfg(feature = "avian3d")]
    holders: Query<'w, 's, &'static ColliderOf>,
    #[cfg(feature = "avian3d")]
    bodies: Query<'w, 's, &'static RigidBody>,
    terrain: Option<Terrain<'w, 's>>,
}

impl Solid<'_, '_> {
    fn holds(&self, point: Vec3) -> bool {
        if let Some(terrain) = &self.terrain
            && terrain
                .height_at(point.x, point.z)
                .is_some_and(|ground| ground > point.y + 0.05)
        {
            return true;
        }
        #[cfg(feature = "avian3d")]
        if let Some(query) = &self.query {
            let still = |collider: Entity| {
                let body = (self.holders.get(collider)).map_or(collider, |holder| holder.body);
                // a collider without a body does not move
                self.bodies
                    .get(body)
                    .ok()
                    .is_none_or(|body| body.is_static())
            };
            let mut held = false;
            query.point_intersections_callback(point, &SpatialQueryFilter::default(), |collider| {
                held = still(collider);
                !held
            });
            return held;
        }
        false
    }

    /// Metres from a point along a direction to the next wall that does not
    /// move or the ground, `max` without one.
    fn reach(&self, point: Vec3, direction: Dir3, max: f32) -> f32 {
        let mut reach = max;
        if let Some(terrain) = &self.terrain {
            let steps = (max / 0.1).ceil().clamp(1.0, 64.0) as u32;
            for step in 1..=steps {
                let distance = max * step as f32 / steps as f32;
                let at = point + direction * distance;
                if terrain
                    .height_at(at.x, at.z)
                    .is_some_and(|ground| ground > at.y)
                {
                    reach = distance;
                    break;
                }
            }
        }
        #[cfg(feature = "avian3d")]
        if let Some(query) = &self.query {
            let still = |collider: Entity| {
                let body = (self.holders.get(collider)).map_or(collider, |holder| holder.body);
                self.bodies
                    .get(body)
                    .ok()
                    .is_none_or(|body| body.is_static())
            };
            let filter = SpatialQueryFilter::default();
            if let Some(hit) =
                query.cast_ray_predicate(point, direction, reach, false, &filter, &still)
            {
                reach = reach.min(hit.distance);
            }
        }
        reach
    }

    /// The reach of a point of a volume along each of its axes, the middle
    /// of five rays a side so a thin post does not count as a wall.
    fn sides(&self, point: Vec3, rotation: Quat, cell: Vec3) -> [f32; 6] {
        std::array::from_fn(|side| {
            let axis = side / 2;
            let max = 2.0 * cell[axis];
            let direction = Dir3::new(rotation * AXES[side]).unwrap_or(Dir3::X);
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let offset = |i: usize, amount: f32| rotation * (Vec3::AXES[i] * amount);
            let mut found = [
                Vec3::ZERO,
                offset(u, 0.25 * cell[u]),
                offset(u, -0.25 * cell[u]),
                offset(v, 0.25 * cell[v]),
                offset(v, -0.25 * cell[v]),
            ]
            .map(|offset| self.reach(point + offset, direction, max));
            found.sort_by(f32::total_cmp);
            found[2]
        })
    }
}

/// Takes the light in, one volume at a time, a few points each frame.
#[allow(clippy::too_many_arguments)]
fn bake(
    mut commands: Commands,
    time: Res<Time>,
    settings: Res<LightVolumeSettings>,
    origin: Option<Res<WorldOrigin>>,
    sky: Option<Res<SkyStatus>>,
    solid: Solid,
    mut capture: ResMut<Capture>,
    mut baking: ResMut<Baking>,
    mut images: ResMut<Assets<Image>>,
    mut volumes: Query<(Entity, &mut LightVolume, &GlobalTransform)>,
) {
    let baking = &mut *baking;
    let ours = capture.taker == Some(Taker::Volume);

    if let Some(bake) = &mut baking.now {
        let alive = settings.enabled && volumes.contains(bake.volume);
        if !alive {
            let bake = baking.now.take().unwrap();
            if let Some((shot, _)) = bake.shot {
                shot.stop(&mut commands, &mut images);
            }
            // a volume that is still there waits for its light again
            if let Ok((_, mut volume, _)) = volumes.get_mut(bake.volume) {
                volume.bypass_change_detection().taking = false;
            }
            if ours {
                capture.taker = None;
            }
            return;
        }
        if let Some((shot, _)) = &mut bake.shot {
            if !shot.tick(&mut commands, time.delta_secs()) {
                return;
            }
            let (shot, points) = bake.shot.take().unwrap();
            capture.warm = true;
            let faces = shot.take(&mut commands, &mut images);
            for (point, faces) in points.into_iter().zip(faces) {
                if let Some(seen) = Seen::new(SIDE, &faces, SPARKLE) {
                    bake.of.cubes[point] =
                        AXES.map(|axis| matte(&|ray| seen.light(ray, 1.0), axis));
                }
            }
            // a probe that waits goes first, the volume goes on after it
            if capture.probe_waits {
                capture.taker = None;
            }
        }
        if bake.next >= bake.of.cubes.len() {
            // a pass is done, what was taken in lights the next
            fill(bake.of.cells, &mut bake.of.cubes, &bake.of.blocked);
            let last = bake.pass >= bake.passes;
            if (last || bake.shown)
                && let Ok((entity, mut volume, _)) = volumes.get_mut(bake.volume)
            {
                show(&mut commands, &mut images, entity, &mut volume, &bake.of);
            }
            if last {
                if let Ok((_, mut volume, _)) = volumes.get_mut(bake.volume) {
                    let volume = volume.bypass_change_detection();
                    volume.taking = false;
                    volume.from_file = false;
                    volume.fresh = true;
                }
                baking.now = None;
                capture.taker = None;
                return;
            }
            bake.pass += 1;
            bake.next = 0;
            bake.new_pass = true;
        }
        if capture.taker.is_none() && capture.may(Taker::Volume) {
            capture.taker = Some(Taker::Volume);
        }
        if capture.taker != Some(Taker::Volume) {
            return;
        }
        let Ok((_, _, place)) = volumes.get(bake.volume) else {
            return;
        };
        let mut points = Vec::with_capacity(BATCH);
        let mut places = Vec::with_capacity(BATCH);
        while points.len() < BATCH && bake.next < bake.of.cubes.len() {
            let point = bake.next;
            bake.next += 1;
            if bake.of.blocked[point] {
                continue;
            }
            let local =
                cell_point(bake.of.cells, point) * light_box(bake.of.size) + bake.off[point];
            // the cameras keep the axes of the world, as bevy reads the cubes
            places.push((place.transform_point(local), Quat::IDENTITY));
            points.push(point);
        }
        if points.is_empty() {
            return;
        }
        // the first time round only lamps and the sun light what is seen
        let light = bake.pass > 1;
        // a new pass waits as the first picture does: lit by the volume the
        // cameras draw with pipelines of their own, and the volume just shown
        // is not on the gpu yet
        let warm = !capture.warm || std::mem::take(&mut bake.new_pass);
        let shot = Shot::start(&mut commands, &mut images, &places, SIDE, light, warm);
        bake.shot = Some((shot.frames(FRAMES), points));
        return;
    }

    if !settings.enabled || !capture.may(Taker::Volume) {
        return;
    }
    let (day, twilight) = sky
        .as_ref()
        .map_or((1.0, 0.0), |sky| (sky.state.day_factor, sky.state.twilight));
    let waiting = (volumes.iter_mut()).find(|(_, volume, _)| {
        (volume.stale || volume.baked.is_none()) && !volume.waits_for_file()
    });
    let Some((entity, mut volume, place)) = waiting else {
        return;
    };
    let (_, rotation, translation) = place.to_scale_rotation_translation();
    let size = light_box(volume.def.size);
    let cells = volume.def.cells();
    let count = cells.iter().product::<u32>() as usize;
    let blocked: Vec<bool> = (0..count)
        .map(|point| solid.holds(place.transform_point(cell_point(cells, point) * size)))
        .collect();
    let cell = size / UVec3::from(cells).as_vec3();
    let reach: Vec<[f32; 6]> = (0..count)
        .map(|point| match blocked[point] {
            true => [0.0; 6],
            false => solid.sides(
                place.transform_point(cell_point(cells, point) * size),
                rotation,
                cell,
            ),
        })
        .collect();
    let off = reach.iter().map(clear).collect();
    let volume = volume.bypass_change_detection();
    volume.stale = false;
    volume.taking = true;
    capture.taker = Some(Taker::Volume);
    baking.now = Some(Bake {
        volume: entity,
        of: Baked {
            size: volume.def.size,
            cells,
            place: match &origin {
                Some(origin) => origin.to_world(translation),
                None => translation.as_dvec3(),
            },
            rotation,
            bounces: volume.def.passes(),
            day,
            twilight,
            scale: crate::capture::scale(),
            blocked,
            cubes: vec![[Vec3::ZERO; 6]; count],
            reach,
        },
        pass: 1,
        passes: volume.def.passes(),
        next: 0,
        shot: None,
        // without light of its own yet, each pass shows; else the old stays
        shown: volume.baked.is_none(),
        off,
        new_pass: false,
    });
}

/// How much of the light a live point takes in anew replaces the old, the
/// rest keeps it from flickering.
const BLEND: f32 = 0.6;

/// How far around a lamp that changed points are taken in anew, at most.
const LAMP_REACH: f32 = 8.0;

/// A live volume taking some of its points in anew.
struct Refresh {
    volume: Entity,
    shot: Shot,
    points: Vec<usize>,
}

#[derive(Resource, Default)]
struct Refreshing {
    now: Option<Refresh>,
    /// The cameras of the last pictures, moved to the next points.
    rig: Rig,
    /// Seconds since the last pictures of a volume where nothing changed.
    calm: f32,
}

/// Seconds between the pictures of live volumes where nothing changed: they
/// only catch what was not seen to change, as a material or a model that
/// came, and cost as much as those near what moved.
const CALM: f32 = 0.5;

/// Marks the points of live volumes near lamps that changed and models that
/// moved, to be taken in anew first.
#[allow(clippy::type_complexity)]
fn stir(
    settings: Res<LightVolumeSettings>,
    lamps: Query<
        (&GlobalTransform, Option<&PointLight>, Option<&SpotLight>),
        (
            Or<(With<PointLight>, With<SpotLight>)>,
            Or<(
                Changed<GlobalTransform>,
                Changed<PointLight>,
                Changed<SpotLight>,
            )>,
        ),
    >,
    moved: Query<&GlobalTransform, (With<Mesh3d>, Changed<GlobalTransform>)>,
    mut volumes: Query<(&mut LightVolume, &GlobalTransform)>,
) {
    if settings.live == 0 {
        return;
    }
    let mut near: Vec<(Vec3, f32)> = Vec::new();
    for (place, point, spot) in &lamps {
        let range = point
            .map(|light| light.range)
            .or(spot.map(|light| light.range));
        near.push((
            place.translation(),
            range.unwrap_or(LAMP_REACH).min(LAMP_REACH),
        ));
    }
    if near.is_empty() && moved.is_empty() {
        return;
    }
    for (mut volume, place) in &mut volumes {
        if !volume.def.live || volume.dirty.is_empty() {
            continue;
        }
        let size = light_box(volume.def.size);
        let cells = volume.def.cells();
        let cell = size / UVec3::from(cells).as_vec3();
        let into = place.affine().inverse();
        let volume = volume.bypass_change_detection();
        let things = moved
            .iter()
            .map(|place| (place.translation(), 2.0 * cell.max_element()));
        for (at, radius) in near.iter().copied().chain(things) {
            mark(
                cells,
                size,
                into.transform_point3(at),
                radius,
                &mut volume.dirty,
            );
        }
    }
}

/// Marks the points within `radius` of `local`, in the space of the volume
/// before its size, of a grid of `cells` in a box of `size`.
fn mark(cells: [u32; 3], size: Vec3, local: Vec3, radius: f32, dirty: &mut [bool]) {
    let half = size / 2.0;
    if (local.abs() - half).max_element() > radius {
        return;
    }
    for (point, dirty) in dirty.iter_mut().enumerate() {
        if !*dirty && (cell_point(cells, point) * size).distance(local) <= radius {
            *dirty = true;
        }
    }
}

/// The next `count` points a live volume takes in: those near something that
/// changed first, then one after the other; never those inside something.
fn pick(dirty: &mut [bool], next: &mut usize, blocked: &[bool], count: usize) -> Vec<usize> {
    let mut points = Vec::with_capacity(count);
    for (point, dirty) in dirty.iter_mut().enumerate() {
        if points.len() == count {
            break;
        }
        if std::mem::take(dirty) && !blocked.get(point).copied().unwrap_or(false) {
            points.push(point);
        }
    }
    let total = dirty.len();
    let mut looked = 0;
    while points.len() < count && looked < total {
        let point = *next % total;
        *next = (point + 1) % total;
        looked += 1;
        if !blocked.get(point).copied().unwrap_or(false) && !points.contains(&point) {
            points.push(point);
        }
    }
    points
}

/// Takes the points of live volumes in anew, a few a frame, while nothing
/// else takes pictures.
#[allow(clippy::too_many_arguments)]
fn refresh(
    mut commands: Commands,
    time: Res<Time>,
    settings: Res<LightVolumeSettings>,
    baking: Res<Baking>,
    mut refreshing: ResMut<Refreshing>,
    mut capture: ResMut<Capture>,
    mut images: ResMut<Assets<Image>>,
    mut volumes: Query<(Entity, &mut LightVolume, &GlobalTransform)>,
) {
    if let Some(now) = &mut refreshing.now {
        let alive = settings.enabled
            && settings.live > 0
            && baking.now.is_none()
            && (volumes.get(now.volume)).is_ok_and(|(_, volume, _)| {
                volume.def.live && !volume.taking && volume.baked.is_some()
            });
        if !alive {
            let now = refreshing.now.take().unwrap();
            now.shot.stop(&mut commands, &mut images);
            refreshing.rig.clear(&mut commands, &mut images);
            if capture.taker == Some(Taker::Volume) {
                capture.taker = None;
            }
            return;
        }
        if !now.shot.tick(&mut commands, time.delta_secs()) {
            return;
        }
        let now = refreshing.now.take().unwrap();
        capture.warm = true;
        capture.taker = None;
        let faces = now.shot.keep(&mut refreshing.rig, &mut commands);
        let Ok((_, mut volume, _)) = volumes.get_mut(now.volume) else {
            return;
        };
        let volume = volume.bypass_change_detection();
        let Some(baked) = &mut volume.baked else {
            return;
        };
        for (point, faces) in now.points.into_iter().zip(faces) {
            if let Some(seen) = Seen::new(SIDE, &faces, SPARKLE) {
                let new = AXES.map(|axis| matte(&|ray| seen.light(ray, 1.0), axis));
                let old = &mut baked.cubes[point];
                *old = std::array::from_fn(|side| old[side].lerp(new[side], BLEND));
            }
        }
        fill(baked.cells, &mut baked.cubes, &baked.blocked);
        if let Some(handle) = &volume.voxels {
            let _ = images.insert(handle, voxels(baked.cells, &baked.cubes, &baked.reach));
        }
        return;
    }

    if !settings.enabled || settings.live == 0 || baking.now.is_some() {
        refreshing.rig.clear(&mut commands, &mut images);
        return;
    }
    refreshing.calm += time.delta_secs();
    if !capture.may(Taker::Volume) {
        return;
    }
    // a volume that waits for its whole light goes first
    let waits = volumes
        .iter()
        .any(|(_, volume, _)| (volume.stale || volume.baked.is_none()) && !volume.waits_for_file());
    if waits {
        return;
    }
    // the one with something changed in it, else each in turn
    let chosen = (volumes.iter())
        .filter(|(_, volume, _)| volume.def.live && !volume.taking && volume.baked.is_some())
        .map(|(entity, volume, place)| {
            let calm = !volume.dirty.iter().any(|dirty| *dirty);
            ((calm, volume.turns), entity, *place)
        })
        .min_by_key(|(order, _, _)| *order);
    let Some(((calm, _), entity, place)) = chosen else {
        return;
    };
    if calm && refreshing.calm < CALM {
        return;
    }
    refreshing.calm = 0.0;
    let Ok((_, mut volume, _)) = volumes.get_mut(entity) else {
        return;
    };
    let volume = volume.bypass_change_detection();
    volume.turns += 1;
    let Some(baked) = &volume.baked else {
        return;
    };
    let count = settings.live.min(BATCH as u32) as usize;
    let points = pick(&mut volume.dirty, &mut volume.next, &baked.blocked, count);
    if points.is_empty() {
        return;
    }
    let size = light_box(baked.size);
    let places: Vec<(Vec3, Quat)> = (points.iter())
        .map(|&point| {
            let off = baked.reach.get(point).map_or(Vec3::ZERO, clear);
            let local = cell_point(baked.cells, point) * size + off;
            (place.transform_point(local), Quat::IDENTITY)
        })
        .collect();
    capture.taker = Some(Taker::Volume);
    let warm = !capture.warm;
    let shot = Shot::start_in(
        &mut refreshing.rig,
        &mut commands,
        &mut images,
        &places,
        SIDE,
        true,
        warm,
    );
    // the cameras of the rig draw once and are read back in that frame
    let shot = shot.frames(FRAMES).at_once(&mut commands);
    refreshing.now = Some(Refresh {
        volume: entity,
        shot,
        points,
    });
}

/// Lights the volume with what was taken in.
fn show(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    entity: Entity,
    volume: &mut Mut<LightVolume>,
    of: &Baked,
) {
    let handle = images.add(voxels(of.cells, &of.cubes, &of.reach));
    let voxels = IrradianceVolume {
        voxels: handle.clone(),
        intensity: volume.def.intensity.max(0.0) * of.scale,
        affects_lightmapped_meshes: false,
    };
    let volume = volume.bypass_change_detection();
    volume.voxels = Some(handle);
    if volume.dirty.len() != of.cubes.len() {
        volume.dirty = vec![false; of.cubes.len()];
        volume.next = 0;
    }
    match volume.lit {
        Some(lit) => {
            commands.entity(lit).try_insert(voxels);
        }
        None => {
            let lit = commands
                .spawn((
                    VolumeLight,
                    ChildOf(entity),
                    Transform::from_scale(light_box(of.size)),
                    LightProbe {
                        falloff: Vec3::splat(volume.def.falloff.clamp(0.0, 1.0)),
                    },
                    voxels,
                ))
                .id();
            volume.lit = Some(lit);
        }
    }
    volume.baked = Some(of.clone());
}

/// How close the cameras of a point may come to a wall: nearer, their near
/// plane would cross it and they would see what is behind it.
const CLEAR: f32 = 0.15;

/// How far the cameras of a point stand off it to keep [`CLEAR`] of the
/// walls around it, as far as the other side has room.
fn clear(reach: &[f32; 6]) -> Vec3 {
    Vec3::from_array(std::array::from_fn(|axis| {
        let (ahead, behind) = (reach[2 * axis], reach[2 * axis + 1]);
        if ahead < CLEAR {
            (ahead - CLEAR).max(-(behind - CLEAR).max(0.0))
        } else if behind < CLEAR {
            (CLEAR - behind).min((ahead - CLEAR).max(0.0))
        } else {
            0.0
        }
    }))
}

/// Gives the points inside something the light of the points next to them,
/// so walls do not darken what is near them. Without any point outside, all
/// stay dark.
fn fill(cells: [u32; 3], cubes: &mut [AmbientCube], blocked: &[bool]) {
    let [nx, ny, nz] = cells.map(|n| n as i32);
    let mut known: Vec<bool> = blocked.iter().map(|blocked| !blocked).collect();
    if !known.iter().any(|known| *known) {
        return;
    }
    let index = |x: i32, y: i32, z: i32| (x + nx * (y + ny * z)) as usize;
    while known.iter().any(|known| !known) {
        let mut found = Vec::new();
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    if known[index(x, y, z)] {
                        continue;
                    }
                    let mut sum = [Vec3::ZERO; 6];
                    let mut count = 0;
                    for (dx, dy, dz) in [
                        (1, 0, 0),
                        (-1, 0, 0),
                        (0, 1, 0),
                        (0, -1, 0),
                        (0, 0, 1),
                        (0, 0, -1),
                    ] {
                        let (x, y, z) = (x + dx, y + dy, z + dz);
                        if x < 0 || y < 0 || z < 0 || x >= nx || y >= ny || z >= nz {
                            continue;
                        }
                        if known[index(x, y, z)] {
                            for (sum, side) in sum.iter_mut().zip(cubes[index(x, y, z)]) {
                                *sum += side;
                            }
                            count += 1;
                        }
                    }
                    if count > 0 {
                        found.push((index(x, y, z), sum.map(|sum| sum / count as f32)));
                    }
                }
            }
        }
        for (at, cube) in found {
            cubes[at] = cube;
            known[at] = true;
        }
    }
}

/// The reach of a side that knows no wall, about the largest half float.
const FAR: f32 = 65000.0;

/// The ambient cubes as the 3d texture bevy reads: `(x, 2y, 3z)`, the
/// negative sides in the upper half of y, the x, y and z sides one after
/// the other along z. The alpha of a side is its reach, read by the shader
/// of this crate (`irradiance_volume.wesl`).
fn voxels(cells: [u32; 3], cubes: &[AmbientCube], reach: &[[f32; 6]]) -> Image {
    let [nx, ny, nz] = cells.map(|n| n as usize);
    let (width, height, depth) = (nx, ny * 2, nz * 3);
    let mut data = vec![0u8; width * height * depth * 8];
    for (point, cube) in cubes.iter().enumerate() {
        let (x, y, z) = (point % nx, point / nx % ny, point / (nx * ny));
        for (side, light) in cube.iter().enumerate() {
            let (axis, negative) = (side / 2, side % 2 == 1);
            let t = y + if negative { ny } else { 0 };
            let p = z + axis * nz;
            let at = ((p * height + t) * width + x) * 8;
            let far = reach.get(point).map_or(FAR, |reach| reach[side]);
            for (channel, value) in [light.x, light.y, light.z, far].into_iter().enumerate() {
                data[at + channel * 2..at + channel * 2 + 2]
                    .copy_from_slice(&half(value).to_le_bytes());
            }
        }
    }
    let mut image = Image {
        data: Some(data),
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        ..default()
    };
    image.texture_descriptor.size = Extent3d {
        width: width as u32,
        height: height as u32,
        depth_or_array_layers: depth as u32,
    };
    image.texture_descriptor.dimension = TextureDimension::D3;
    image.texture_descriptor.format = TextureFormat::Rgba16Float;
    image.sampler = ImageSampler::linear();
    image
}

#[cfg(test)]
mod tests {
    use crate::cubemap::unhalf;

    use super::*;

    #[test]
    fn the_points_lie_in_the_middle_of_their_cells() {
        let cells = [2, 4, 3];
        assert!(cell_point(cells, 0).abs_diff_eq(Vec3::new(-0.25, -0.375, -1.0 / 3.0), 1e-6));
        let last = cells.iter().product::<u32>() as usize - 1;
        assert!(cell_point(cells, last).abs_diff_eq(Vec3::new(0.25, 0.375, 1.0 / 3.0), 1e-6));
        // x runs fastest, then y
        assert_eq!(cell_point(cells, 1).x, 0.25);
        assert_eq!(cell_point(cells, 2).y, -0.125);
    }

    #[test]
    fn the_sides_land_where_the_shader_reads_them() {
        let cells = [2, 2, 2];
        let mut cubes = vec![[Vec3::ZERO; 6]; 8];
        // the point at x 1, y 0, z 1
        let colors = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0].map(Vec3::splat);
        cubes[1 + 2 * 2] = colors;
        let mut reach = vec![[2.0; 6]; 8];
        reach[1 + 2 * 2] = [0.5, 1.0, 1.5, 2.0, 2.5, 3.0];
        let image = voxels(cells, &cubes, &reach);
        let size = image.texture_descriptor.size;
        assert_eq!(
            (size.width, size.height, size.depth_or_array_layers),
            (2, 4, 6)
        );
        let data = image.data.as_ref().unwrap();
        let channel = |s: usize, t: usize, p: usize, c: usize| {
            let at = ((p * 4 + t) * 2 + s) * 8 + c * 2;
            unhalf(u16::from_le_bytes([data[at], data[at + 1]]))
        };
        let read = |s, t, p| channel(s, t, p, 0);
        // +x, -x, +y, -y, +z, -z: the negative half is up, the axes along p
        assert_eq!(read(1, 0, 1), 1.0);
        assert_eq!(read(1, 2, 1), 2.0);
        assert_eq!(read(1, 0, 3), 3.0);
        assert_eq!(read(1, 2, 3), 4.0);
        assert_eq!(read(1, 0, 5), 5.0);
        assert_eq!(read(1, 2, 5), 6.0);
        assert_eq!(read(0, 0, 1), 0.0);
        // the reach of each side in its alpha
        assert_eq!(channel(1, 0, 1, 3), 0.5);
        assert_eq!(channel(1, 2, 3, 3), 2.0);
        assert_eq!(channel(1, 2, 5, 3), 3.0);
        assert_eq!(channel(0, 0, 1, 3), 2.0);
        // without walls known the points see far
        let open = voxels(cells, &cubes, &[]);
        let data = open.data.as_ref().unwrap();
        assert!(unhalf(u16::from_le_bytes([data[6], data[7]])) > 60000.0);
    }

    #[test]
    fn the_shader_is_bevys_with_the_points_behind_a_wall_left_out() {
        let shader = include_str!("irradiance_volume.wesl");
        assert!(shader.contains("fn irradiance_volume_light("));
        assert!(shader.contains("smoothstep(edge"));
    }

    #[test]
    fn what_changes_marks_the_points_near_it() {
        let cells = [4, 1, 1];
        let size = Vec3::new(8.0, 2.0, 2.0);
        let mut dirty = vec![false; 4];
        // the points lie at x -3, -1, 1 and 3
        mark(cells, size, Vec3::new(-3.2, 0.0, 0.0), 1.0, &mut dirty);
        assert_eq!(dirty, [true, false, false, false]);
        mark(cells, size, Vec3::new(2.0, 0.0, 0.0), 1.5, &mut dirty);
        assert_eq!(dirty, [true, false, true, true]);
        // far outside the box nothing
        let mut far = vec![false; 4];
        mark(cells, size, Vec3::new(30.0, 0.0, 0.0), 2.0, &mut far);
        assert_eq!(far, [false; 4]);
    }

    #[test]
    fn marked_points_go_before_the_round() {
        let mut dirty = vec![false, false, true, false, true];
        let blocked = [false, true, false, false, false];
        let mut next = 0;
        assert_eq!(pick(&mut dirty, &mut next, &blocked, 3), [2, 4, 0]);
        assert!(dirty.iter().all(|dirty| !dirty));
        // the round goes on where it stopped and leaves out what is inside
        assert_eq!(pick(&mut dirty, &mut next, &blocked, 2), [2, 3]);
        assert_eq!(pick(&mut dirty, &mut next, &blocked, 2), [4, 0]);
        // never the same point twice
        let mut one = vec![true];
        assert_eq!(pick(&mut one, &mut 0, &[false], 4), [0]);
    }

    #[test]
    fn cameras_stand_off_a_wall_next_to_their_point() {
        assert_eq!(clear(&[1.0; 6]), Vec3::ZERO);
        // a wall 5 cm ahead along x: back off it to 15 cm
        let off = clear(&[0.05, 1.0, 1.0, 1.0, 1.0, 1.0]);
        assert!((off - Vec3::new(-0.1, 0.0, 0.0)).length() < 1e-6);
        // one behind along z: forward
        let off = clear(&[1.0, 1.0, 1.0, 1.0, 1.0, 0.0]);
        assert!((off - Vec3::new(0.0, 0.0, 0.15)).length() < 1e-6);
        // squeezed on both sides: no further than the other side allows
        let off = clear(&[0.0, 0.1, 1.0, 1.0, 1.0, 1.0]);
        assert_eq!(off.x, 0.0);
    }

    #[test]
    fn kept_light_fits_while_the_volume_and_the_day_stay() {
        let def = LightVolumeDef {
            size: Vec3::new(8.0, 4.0, 8.0),
            spacing: 1.0,
            ..default()
        };
        let place = DVec3::new(1.0e6, 2.0, -3.0);
        let baked = LightBakeDef {
            size: def.size,
            cells: def.cells(),
            place,
            rotation: Quat::IDENTITY,
            bounces: def.passes(),
            day: 1.0,
            reach: vec![[1.0; 6]; def.cells().iter().product::<u32>() as usize],
            ..default()
        };
        let now = (1.0, 0.0);
        assert!(fits(&baked, &def, place, Quat::IDENTITY, now));
        // kept before the walls were looked for
        let old = LightBakeDef {
            reach: vec![],
            ..baked.clone()
        };
        assert!(!fits(&old, &def, place, Quat::IDENTITY, now));
        // a little float noise of where it is does not count
        assert!(fits(
            &baked,
            &def,
            place + DVec3::splat(0.01),
            Quat::IDENTITY,
            now
        ));
        assert!(!fits(&baked, &def, place + DVec3::X, Quat::IDENTITY, now));
        assert!(!fits(&baked, &def, place, Quat::from_rotation_y(0.3), now));
        assert!(!fits(&baked, &def, place, Quat::IDENTITY, (0.2, 0.0)));
        let bigger = LightVolumeDef {
            size: Vec3::new(9.0, 4.0, 8.0),
            ..def.clone()
        };
        assert!(!fits(&baked, &bigger, place, Quat::IDENTITY, now));
        let more = LightVolumeDef {
            bounces: 3,
            ..def.clone()
        };
        assert!(!fits(&baked, &more, place, Quat::IDENTITY, now));
    }

    #[test]
    fn points_inside_take_the_light_of_their_neighbours() {
        let cells = [3, 1, 1];
        let mut cubes = vec![[Vec3::ONE; 6], [Vec3::ZERO; 6], [Vec3::splat(3.0); 6]];
        fill(cells, &mut cubes, &[false, true, false]);
        assert_eq!(cubes[1], [Vec3::splat(2.0); 6]);

        // a row inside takes the light over from the one point outside
        let cells = [4, 1, 1];
        let mut cubes = vec![[Vec3::ZERO; 6]; 4];
        cubes[0] = [Vec3::ONE; 6];
        fill(cells, &mut cubes, &[false, true, true, true]);
        assert!(cubes.iter().all(|cube| *cube == [Vec3::ONE; 6]));

        // with nothing outside it stays as it is
        let mut cubes = vec![[Vec3::ZERO; 6]; 2];
        fill([2, 1, 1], &mut cubes, &[true, true]);
        assert_eq!(cubes, vec![[Vec3::ZERO; 6]; 2]);
    }
}
