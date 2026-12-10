//! The material drawing the sky behind everything.

use std::sync::{LazyLock, RwLock};

use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    light::{NotShadowCaster, NotShadowReceiver},
    math::{DVec2, DVec3},
    mesh::{MeshVertexBufferLayoutRef, PrimitiveTopology},
    pbr::{Material, MaterialPipeline, MaterialPipelineKey, MaterialPlugin},
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    },
    shader::{Shader, ShaderRef},
};
use mge_format::{
    BodyStyle, CloudsDef, DayStyle, MAX_SKY_BODIES, MAX_SKY_PARAMS, NightStyle, SkyBodyKind,
    SkyDef, SkyState,
};

use super::sync::SkyChild;
use super::{MapSky, MapSkyShader, SkyConfig, SkyStatus, SkySystems};
use crate::assets::linear_of;

const SHADER: &str = "embedded://mge_runtime/sky/sky.wesl";

/// The start for a sky shader of your own, see its header.
pub const SKY_TEMPLATE_SHADER: &str = include_str!("sky_template.wesl");

// the render world only gets the key, this maps it back to the shader
static SHADERS: LazyLock<RwLock<HashMap<AssetId<Shader>, Handle<Shader>>>> = LazyLock::new(default);

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub struct SkyBodyUniform {
    /// xyz towards the body, w angular radius.
    pub direction: Vec4,
    /// rgb color, w brightness of the disc.
    pub color: Vec4,
    /// x style, y phase, z glow, w index.
    pub shape: Vec4,
}

/// What a sky shader gets, the same layout as `Sky` in the template.
#[derive(ShaderType, Clone, Debug, Default, PartialEq)]
pub struct SkyUniform {
    pub time: Vec4,
    pub sun: Vec4,
    pub styles: Vec4,
    pub day_zenith: Vec4,
    pub day_horizon: Vec4,
    pub day_ground: Vec4,
    pub sunset_tint: Vec4,
    pub night_zenith: Vec4,
    pub night_horizon: Vec4,
    pub night_tint_a: Vec4,
    pub night_tint_b: Vec4,
    pub night: Vec4,
    pub night_drift_a: Vec4,
    pub night_drift_b: Vec4,
    pub stars_a: Vec4,
    pub stars_b: Vec4,
    pub clouds_a: Vec4,
    pub clouds_b: Vec4,
    pub clouds_c: Vec4,
    /// Darkness, stretch, detail and 1 when the sky draws the clouds.
    pub clouds_d: Vec4,
    pub aurora_a: Vec4,
    pub aurora_b: Vec4,
    pub aurora_c: Vec4,
    pub aurora_d: Vec4,
    pub meteors: Vec4,
    pub celestial: Mat4,
    pub bodies: [SkyBodyUniform; MAX_SKY_BODIES],
    pub params: [Vec4; MAX_SKY_PARAMS],
}

fn body_style(style: BodyStyle) -> f32 {
    match style {
        BodyStyle::SunDisc => 0.0,
        BodyStyle::SunSoft => 1.0,
        BodyStyle::SunStylized => 2.0,
        BodyStyle::SunGiantRed => 3.0,
        BodyStyle::SunBlueDwarf => 4.0,
        BodyStyle::MoonRealistic => 5.0,
        BodyStyle::MoonCratered => 6.0,
        BodyStyle::MoonIce => 7.0,
        BodyStyle::MoonBlood => 8.0,
        BodyStyle::MoonRinged => 9.0,
        BodyStyle::MoonStylized => 10.0,
    }
}

/// How far everything that moves on its own has come.
///
/// Summed up step by step, so a changed speed never makes anything jump.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkyMotion {
    pub seconds: f64,
    pub clouds: DVec2,
    pub clouds_morph: f64,
    pub gas_far: DVec3,
    pub gas_near: DVec3,
    pub gas_churn: f64,
    pub aurora: DVec2,
    pub aurora_wave: f64,
}

/// Drift of the far gas of the night in rays per second.
const GAS_DRIFT: f64 = 0.002;
const GAS_CHURN: f64 = 0.004;
const CLOUD_MORPH: f64 = 0.012;
const AURORA_DRIFT: f64 = 0.05;
/// After this many seconds everything `sky.time.x` draws repeats,
/// `TIME_PERIOD` in sky.wesl.
const TIME_PERIOD: f64 = 51_200.0;

/// A drift or phase handed to the shader: its hundredths within the 256 cells
/// after which the noise repeats, as the bits of a fixed point number with 22
/// bits behind the point. The shader multiplies the bits as integers
/// (`shifted` in sky.wesl), wrapping exactly where the noise repeats, so the
/// sum never jumps however long it grew. The top bits stay clear, the bits
/// are never those of a NaN the GPU could rewrite.
fn fixed(value: f64) -> f32 {
    let within = (value * 0.01).rem_euclid(256.0);
    f32::from_bits(((within * 4_194_304.0).round() as u64 & 0x3FFF_FFFF) as u32)
}

fn heading(direction: f32) -> DVec2 {
    let (sin, cos) = f64::from(direction).sin_cos();
    DVec2::new(cos, sin)
}

impl SkyMotion {
    pub fn advance(&mut self, sky: &SkyDef, step: f32) {
        let step = f64::from(step);
        // the sums are never wrapped, `SkyUniform` hands over one period
        self.seconds += step;
        if let Some(clouds) = sky.clouds {
            let by = heading(clouds.direction) * f64::from(clouds.speed) * step / 60.0;
            // never wrapped here, `set_clouds` hands the shader one period
            self.clouds += by;
            self.clouds_morph += f64::from(clouds.morph) * CLOUD_MORPH * step;
        }
        let night = &sky.night;
        let towards = heading(night.direction);
        let by = DVec3::new(towards.x, 0.0, towards.y) * f64::from(night.speed) * GAS_DRIFT * step;
        let parallax = f64::from(night.parallax.clamp(0.0, 1.0));
        self.gas_far += by;
        self.gas_near += by * (1.0 + 2.0 * parallax);
        self.gas_churn += f64::from(night.turbulence) * GAS_CHURN * step;
        if let Some(aurora) = sky.aurora {
            let by = heading(aurora.direction) * f64::from(aurora.drift) * AURORA_DRIFT * step;
            self.aurora += by;
            self.aurora_wave += f64::from(aurora.speed) * step;
        }
    }
}

impl SkyUniform {
    pub fn new(sky: &SkyDef, state: &SkyState, motion: &SkyMotion) -> Self {
        let rgb = |color: mge_format::Rgba, w: f32| {
            let color = linear_of(color);
            Vec4::new(color.red, color.green, color.blue, w)
        };
        let day_style = match sky.day.style {
            DayStyle::Gradient => 0.0,
            DayStyle::Scattering => 1.0,
            DayStyle::Stylized => 2.0,
            DayStyle::Alien => 3.0,
        };
        let night_style = match sky.night.style {
            NightStyle::Clear => 0.0,
            NightStyle::MilkyWay => 1.0,
            NightStyle::Universe => 2.0,
            NightStyle::Stylized => 3.0,
        };
        let count = sky.bodies.len().min(state.bodies.len()).min(MAX_SKY_BODIES);
        let sun = (0..count)
            .find(|index| sky.bodies[*index].kind() == SkyBodyKind::Sun)
            .map(|index| state.bodies[index].direction.extend(1.0))
            .unwrap_or(Vec4::new(0.0, -1.0, 0.0, 0.0));
        let mut bodies = [SkyBodyUniform::default(); MAX_SKY_BODIES];
        for (index, slot) in bodies.iter_mut().enumerate().take(count) {
            let body = &sky.bodies[index];
            let at = state.bodies[index];
            *slot = SkyBodyUniform {
                direction: at.direction.extend(body.size.max(0.0005)),
                color: rgb(body.color, body.intensity),
                shape: Vec4::new(body_style(body.style), at.phase, body.glow, index as f32),
            };
        }
        let mut params = [Vec4::ZERO; MAX_SKY_PARAMS];
        if let Some(shader) = &sky.shader {
            for (slot, param) in params.iter_mut().zip(&shader.params) {
                *slot = param.value;
            }
        }
        let aurora = sky.aurora.unwrap_or_default();
        let meteors = sky.meteors.unwrap_or_default();
        let mut uniform = Self {
            time: Vec4::new(
                motion.seconds.rem_euclid(TIME_PERIOD) as f32,
                state.hour,
                state.day_factor,
                state.twilight,
            ),
            sun,
            styles: Vec4::new(day_style, night_style, count as f32, sky.day.brightness),
            day_zenith: rgb(sky.day.zenith, sky.day.haze),
            day_horizon: rgb(sky.day.horizon, 0.0),
            day_ground: rgb(sky.day.ground, 0.0),
            sunset_tint: rgb(sky.day.sunset_tint, 0.0),
            night_zenith: rgb(sky.night.zenith, 0.0),
            night_horizon: rgb(sky.night.horizon, 0.0),
            night_tint_a: rgb(sky.night.tint_a, 0.0),
            night_tint_b: rgb(sky.night.tint_b, 0.0),
            night: Vec4::new(
                sky.night.intensity,
                sky.night.scale,
                sky.night.detail,
                (sky.night.seed % 1024) as f32,
            ),
            night_drift_a: {
                let scale = f64::from(sky.night.scale.max(0.05));
                let (far, near) = (motion.gas_far * scale, motion.gas_near * scale);
                Vec4::new(fixed(far.x), fixed(far.z), fixed(near.x), fixed(near.z))
            },
            night_drift_b: {
                let scale = f64::from(sky.night.scale.max(0.05));
                let between = (motion.gas_far + motion.gas_near) * 0.5 * scale;
                Vec4::new(
                    fixed(between.x),
                    fixed(between.z),
                    fixed(motion.gas_churn),
                    0.0,
                )
            },
            stars_a: Vec4::new(
                sky.stars.density,
                sky.stars.size,
                sky.stars.size_variation,
                sky.stars.brightness,
            ),
            stars_b: Vec4::new(
                sky.stars.twinkle,
                sky.stars.color_variation,
                (sky.stars.seed % 1024) as f32,
                0.0,
            ),
            clouds_a: Vec4::ZERO,
            clouds_b: Vec4::ZERO,
            clouds_c: Vec4::ZERO,
            clouds_d: Vec4::ZERO,
            aurora_a: rgb(
                aurora.color_a,
                if sky.aurora.is_some() {
                    aurora.intensity.max(0.0)
                } else {
                    0.0
                },
            ),
            aurora_b: rgb(aurora.color_b, aurora.height),
            aurora_c: Vec4::new(
                fixed(motion.aurora_wave),
                aurora.scale,
                aurora.shimmer.clamp(0.0, 1.0),
                aurora.pulse.clamp(0.0, 1.0),
            ),
            aurora_d: Vec4::new(fixed(motion.aurora.x), fixed(motion.aurora.y), 0.0, 0.0),
            meteors: Vec4::new(
                if sky.meteors.is_some() {
                    meteors.rate.max(0.0)
                } else {
                    0.0
                },
                meteors.length,
                meteors.speed,
                meteors.brightness,
            ),
            celestial: Mat4::from_quat(state.stars.inverse()),
            bodies,
            params,
        };
        uniform.set_clouds(sky.clouds.as_ref(), motion, true);
        uniform
    }

    /// Puts clouds into the uniform: `drawn` false leaves them out of the
    /// sky while the numbers stay, for clouds drawn by the game itself.
    pub fn set_clouds(&mut self, clouds: Option<&CloudsDef>, motion: &SkyMotion, drawn: bool) {
        let on = clouds.is_some();
        let clouds = clouds.copied().unwrap_or_default();
        self.clouds_a = Vec4::new(
            clouds.coverage,
            clouds.softness,
            clouds.scale,
            if on { 1.0 } else { 0.0 },
        );
        let color = linear_of(clouds.color);
        self.clouds_b = Vec4::new(color.red, color.green, color.blue, 0.0);
        // the drift in the plane of the clouds, within a period of their noise
        self.clouds_c = super::clouds::cloud_offset(&clouds, motion.clouds, motion.clouds_morph)
            .extend(clouds.direction);
        self.clouds_d = Vec4::new(
            clouds.darkness.clamp(0.0, 1.0),
            clouds.stretch.clamp(0.0, 1.0),
            clouds.detail.clamp(0.0, 1.0),
            if drawn { 1.0 } else { 0.0 },
        );
    }
}

/// True if the sky changes without the clock moving.
fn animated(sky: &SkyDef, state: &SkyState) -> bool {
    let gas = matches!(sky.night.style, NightStyle::MilkyWay | NightStyle::Universe)
        && (sky.night.speed != 0.0 || sky.night.turbulence != 0.0);
    sky.shader.is_some()
        || sky
            .clouds
            .is_some_and(|clouds| clouds.speed != 0.0 || clouds.morph != 0.0)
        || (state.day_factor < 1.0
            && (sky.aurora.is_some() || sky.meteors.is_some() || sky.stars.twinkle > 0.0))
        // the gas only shows deep in the night
        || (gas && state.day_factor < 0.45)
        || sky.bodies.iter().any(|body| {
            matches!(
                body.style,
                BodyStyle::SunStylized | BodyStyle::SunGiantRed | BodyStyle::SunBlueDwarf
            )
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SkyKey(Option<AssetId<Shader>>);

impl From<&MgeSkyMaterial> for SkyKey {
    fn from(material: &MgeSkyMaterial) -> Self {
        Self(material.shader.as_ref().map(|shader| shader.id()))
    }
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
#[bind_group_data(SkyKey)]
pub struct MgeSkyMaterial {
    #[uniform(0)]
    pub sky: SkyUniform,
    #[texture(1)]
    #[sampler(2)]
    pub texture_0: Option<Handle<Image>>,
    #[texture(3)]
    #[sampler(4)]
    pub texture_1: Option<Handle<Image>>,
    /// Drawn instead of the built in sky.
    shader: Option<Handle<Shader>>,
}

impl MgeSkyMaterial {
    fn set_shader(&mut self, shader: Option<&MapSkyShader>) {
        let handle = shader.map(|shader| shader.shader.clone());
        let texture = |index: usize| {
            shader
                .and_then(|shader| shader.textures.get(index))
                .cloned()
        };
        if let Some(handle) = &handle
            && let Ok(mut shaders) = SHADERS.write()
        {
            shaders.insert(handle.id(), handle.clone());
        }
        self.shader = handle;
        self.texture_0 = texture(0);
        self.texture_1 = texture(1);
    }
}

impl Material for MgeSkyMaterial {
    fn vertex_shader() -> ShaderRef {
        SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    // drawn after everything solid, so what is hidden is never shaded
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Mask(0.5)
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let vertices = layout
            .0
            .get_layout(&[Mesh::ATTRIBUTE_POSITION.at_shader_location(0)])?;
        descriptor.vertex.buffers = vec![vertices];
        descriptor.primitive.cull_mode = None;
        // sits on the far plane and leaves the depth alone
        if let Some(depth) = descriptor.depth_stencil.as_mut() {
            depth.depth_write_enabled = Some(false);
        }
        if let Some(id) = key.bind_group_data.0
            && let Some(fragment) = descriptor.fragment.as_mut()
            && let Ok(shaders) = SHADERS.read()
            && let Some(shader) = shaders.get(&id)
        {
            fragment.shader = shader.clone();
        }
        Ok(())
    }
}

/// The one mesh the sky is drawn on.
#[derive(Resource, Default)]
struct SkyDraw {
    mesh: Handle<Mesh>,
    material: Handle<MgeSkyMaterial>,
    entity: Option<Entity>,
    motion: SkyMotion,
}

#[derive(Component)]
pub(crate) struct SkyDome;

pub(crate) fn plugin(app: &mut App) {
    app.add_plugins(MaterialPlugin::<MgeSkyMaterial>::default())
        .add_systems(Startup, setup)
        .add_systems(PostUpdate, draw.after(SkySystems::Apply));
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<MgeSkyMaterial>>,
) {
    // one triangle over the whole screen, already in clip space
    let mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![[-1.0, -1.0, 0.0], [3.0, -1.0, 0.0], [-1.0, 3.0, 0.0]],
    );
    commands.insert_resource(SkyDraw {
        mesh: meshes.add(mesh),
        material: materials.add(MgeSkyMaterial::default()),
        ..default()
    });
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    time: Res<Time>,
    config: Res<SkyConfig>,
    status: Res<SkyStatus>,
    skies: Query<(Ref<MapSky>, Option<Ref<MapSkyShader>>)>,
    domes: Query<&ChildOf, With<SkyDome>>,
    mut removed: RemovedComponents<MapSkyShader>,
    mut draw: ResMut<SkyDraw>,
    mut materials: ResMut<Assets<MgeSkyMaterial>>,
    clouds: Res<super::clouds::SkyClouds>,
) {
    let removed = removed.read().count() > 0;
    let shown = status
        .map
        .filter(|_| config.enabled)
        .and_then(|map| Some((map, skies.get(map).ok()?)));
    let Some((map, (sky, shader))) = shown else {
        if let Some(entity) = draw.entity.take()
            && let Ok(mut entity) = commands.get_entity(entity)
        {
            entity.try_despawn();
        }
        return;
    };

    draw.motion.advance(&sky.0, time.delta_secs());
    // the clouds move with the weather, not with the map
    draw.motion.clouds = clouds.drift;
    draw.motion.clouds_morph = clouds.morph;

    let alive = draw
        .entity
        .filter(|entity| domes.get(*entity).is_ok_and(|parent| parent.0 == map));
    let fresh = alive.is_none();
    if fresh {
        if let Some(entity) = draw.entity.take()
            && let Ok(mut entity) = commands.get_entity(entity)
        {
            entity.try_despawn();
        }
        let entity = commands
            .spawn((
                Name::new("sky"),
                SkyDome,
                SkyChild,
                Mesh3d(draw.mesh.clone()),
                MeshMaterial3d(draw.material.clone()),
                NoFrustumCulling,
                NotShadowCaster,
                NotShadowReceiver,
                ChildOf(map),
            ))
            .id();
        draw.entity = Some(entity);
    }

    let shader_changed =
        fresh || removed || shader.as_ref().is_some_and(|shader| shader.is_changed());
    if !shader_changed
        && !sky.is_changed()
        && !status.is_changed()
        && !clouds.is_changed()
        && !animated(&sky.0, &status.state)
    {
        return;
    }
    let Some(mut material) = materials.get_mut(&draw.material) else {
        return;
    };
    material.sky = SkyUniform::new(&sky.0, &status.state, &draw.motion);
    material
        .sky
        .set_clouds(clouds.current.as_ref(), &draw.motion, clouds.draw_in_sky);
    if shader_changed {
        material.set_shader(shader.as_deref());
    }
}

#[cfg(test)]
mod tests {
    use mge_format::{AuroraDef, CloudsDef, SkyBodyDef};

    use super::*;

    /// `shifted` of sky.wesl.
    fn shifted(value: f32, n: u32) -> f64 {
        f64::from(value.to_bits().wrapping_mul(n) & 0x3FFF_FFFF) / 4_194_304.0
    }

    #[test]
    fn drifts_reach_the_shader_within_one_period_and_exactly() {
        for value in [0.0, 1.25, 77.5, -3.0, 1.0e7 + 0.37, 9.9e9] {
            let bits = fixed(value);
            assert!(!bits.is_nan(), "{value}");
            for n in [6u32, 35, 130, 700] {
                let wanted = (value * 0.01 * f64::from(n)).rem_euclid(256.0);
                let got = shifted(bits, n);
                let off = (wanted - got).abs();
                let off = off.min(256.0 - off);
                assert!(off < 1e-3 * f64::from(n), "{value} {n}: {wanted} {got}");
            }
        }
    }

    #[test]
    fn the_uniform_follows_the_sky() {
        let mut sky = SkyDef::default();
        sky.bodies.push(SkyBodyDef::moon());
        let state = sky.sample(12.0, 0.0);
        let mut motion = SkyMotion {
            seconds: 3.0,
            ..default()
        };
        let uniform = SkyUniform::new(&sky, &state, &motion);
        assert_eq!(uniform.time, Vec4::new(3.0, 12.0, 1.0, state.twilight));
        assert_eq!(uniform.styles.z, 3.0);
        // the first sun stands high at noon
        assert_eq!(uniform.sun.w, 1.0);
        assert!(uniform.sun.y > 0.5);
        assert_eq!(
            uniform.bodies[0].direction.truncate(),
            state.bodies[0].direction
        );
        assert_eq!(uniform.bodies[1].shape.x, 5.0);
        // off until the map asks for them
        assert_eq!(uniform.clouds_a.w, 0.0);
        assert_eq!(uniform.aurora_a.w, 0.0);
        assert_eq!(uniform.meteors.x, 0.0);

        sky.clouds = Some(CloudsDef::default());
        motion.clouds = DVec2::new(1.0, 2.0);
        motion.clouds_morph = 0.5;
        let uniform = SkyUniform::new(&sky, &state, &motion);
        assert_eq!(uniform.clouds_a.w, 1.0);
        let offset = crate::sky::clouds::cloud_offset(&CloudsDef::default(), motion.clouds, 0.5);
        assert_eq!(uniform.clouds_c, offset.extend(0.6));
        assert_eq!(uniform.clouds_c.z, 0.5);
        assert_eq!(uniform.clouds_d, Vec4::new(0.0, 0.0, 0.5, 1.0));
    }

    #[test]
    fn more_bodies_than_slots_are_cut() {
        let sky = SkyDef {
            bodies: vec![SkyBodyDef::sun(); MAX_SKY_BODIES + 3],
            ..default()
        };
        let state = sky.sample(12.0, 0.0);
        let uniform = SkyUniform::new(&sky, &state, &SkyMotion::default());
        assert_eq!(uniform.styles.z, MAX_SKY_BODIES as f32);
    }

    #[test]
    fn a_still_sky_is_left_alone() {
        let mut sky = SkyDef::default();
        sky.stars.twinkle = 0.0;
        assert!(!animated(&sky, &sky.sample(12.0, 0.0)));
        sky.stars.twinkle = 0.4;
        assert!(!animated(&sky, &sky.sample(12.0, 0.0)));
        assert!(animated(&sky, &sky.sample(0.0, 0.0)));
        sky.clouds = Some(CloudsDef::default());
        assert!(animated(&sky, &sky.sample(12.0, 0.0)));
        // clouds that stand still need nothing
        sky.clouds = Some(CloudsDef {
            speed: 0.0,
            morph: 0.0,
            ..default()
        });
        assert!(!animated(&sky, &sky.sample(12.0, 0.0)));
    }

    #[test]
    fn things_move_towards_their_heading() {
        let mut sky = SkyDef {
            clouds: Some(CloudsDef {
                direction: 0.0,
                ..default()
            }),
            aurora: Some(AuroraDef {
                direction: std::f32::consts::FRAC_PI_2,
                ..default()
            }),
            ..default()
        };
        sky.night.parallax = 0.5;
        let mut motion = SkyMotion::default();
        motion.advance(&sky, 10.0);
        assert!(motion.clouds.x > 0.0 && motion.clouds.y.abs() < 1e-9);
        assert!(motion.aurora.y > 0.0 && motion.aurora.x.abs() < 1e-6);
        // the near gas is ahead of the far
        assert!(motion.gas_far.x > 0.0);
        assert!((motion.gas_near.x - motion.gas_far.x * 2.0).abs() < 1e-9);
        assert!(motion.gas_churn > 0.0 && motion.clouds_morph > 0.0);
        assert_eq!(motion.aurora_wave, 10.0);

        // standing still when the speeds are zero
        sky.night.speed = 0.0;
        sky.night.turbulence = 0.0;
        let before = motion;
        motion.advance(&sky, 10.0);
        assert_eq!(motion.gas_far, before.gas_far);
        assert_eq!(motion.gas_churn, before.gas_churn);
    }
}
