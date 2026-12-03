//! The material drawing the sky behind everything.

use std::sync::{LazyLock, RwLock};

use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    light::{NotShadowCaster, NotShadowReceiver},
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
    BodyStyle, DayStyle, MAX_SKY_BODIES, MAX_SKY_PARAMS, NightStyle, SkyBodyKind, SkyDef, SkyState,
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
    pub stars_a: Vec4,
    pub stars_b: Vec4,
    pub clouds_a: Vec4,
    pub clouds_b: Vec4,
    pub clouds_c: Vec4,
    pub aurora_a: Vec4,
    pub aurora_b: Vec4,
    pub aurora_c: Vec4,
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

impl SkyUniform {
    /// `seconds` drives what moves on its own, `drift` is how far the clouds went.
    pub fn new(sky: &SkyDef, state: &SkyState, seconds: f32, drift: Vec2) -> Self {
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
        let clouds = sky.clouds.unwrap_or_default();
        let aurora = sky.aurora.unwrap_or_default();
        let meteors = sky.meteors.unwrap_or_default();
        Self {
            time: Vec4::new(seconds, state.hour, state.day_factor, state.twilight),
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
            clouds_a: Vec4::new(
                clouds.coverage,
                clouds.softness,
                clouds.scale,
                if sky.clouds.is_some() { 1.0 } else { 0.0 },
            ),
            clouds_b: rgb(clouds.color, 0.0),
            clouds_c: drift.extend(0.0).extend(0.0),
            aurora_a: rgb(
                aurora.color_a,
                if sky.aurora.is_some() {
                    aurora.intensity.max(0.0)
                } else {
                    0.0
                },
            ),
            aurora_b: rgb(aurora.color_b, aurora.height),
            aurora_c: Vec4::new(aurora.speed, aurora.scale, 0.0, 0.0),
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
        }
    }
}

/// True if the sky changes without the clock moving.
fn animated(sky: &SkyDef, state: &SkyState) -> bool {
    sky.shader.is_some()
        || sky.clouds.is_some()
        || (state.day_factor < 1.0
            && (sky.aurora.is_some() || sky.meteors.is_some() || sky.stars.twinkle > 0.0))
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
    seconds: f64,
    drift: Vec2,
}

#[derive(Component)]
struct SkyDome;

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

    let step = time.delta_secs();
    // wraps long before the precision of the shader gets visible
    draw.seconds = (draw.seconds + f64::from(step)) % 36_000.0;
    if let Some(clouds) = sky.0.clouds {
        let heading = Vec2::new(clouds.direction.cos(), clouds.direction.sin());
        draw.drift += heading * clouds.speed * step / 60.0;
    }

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
        && !animated(&sky.0, &status.state)
    {
        return;
    }
    let Some(mut material) = materials.get_mut(&draw.material) else {
        return;
    };
    material.sky = SkyUniform::new(&sky.0, &status.state, draw.seconds as f32, draw.drift);
    if shader_changed {
        material.set_shader(shader.as_deref());
    }
}

#[cfg(test)]
mod tests {
    use mge_format::{CloudsDef, SkyBodyDef};

    use super::*;

    #[test]
    fn the_uniform_follows_the_sky() {
        let mut sky = SkyDef::default();
        sky.bodies.push(SkyBodyDef::moon());
        let state = sky.sample(12.0, 0.0);
        let uniform = SkyUniform::new(&sky, &state, 3.0, Vec2::ZERO);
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
        let uniform = SkyUniform::new(&sky, &state, 3.0, Vec2::new(1.0, 2.0));
        assert_eq!(uniform.clouds_a.w, 1.0);
        assert_eq!(uniform.clouds_c.truncate().truncate(), Vec2::new(1.0, 2.0));
    }

    #[test]
    fn more_bodies_than_slots_are_cut() {
        let sky = SkyDef {
            bodies: vec![SkyBodyDef::sun(); MAX_SKY_BODIES + 3],
            ..default()
        };
        let state = sky.sample(12.0, 0.0);
        let uniform = SkyUniform::new(&sky, &state, 0.0, Vec2::ZERO);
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
    }
}
