//! Renderer setup: fast debug builds, shadow and draw call settings.

use bevy::light::{CascadeShadowConfigBuilder, DirectionalLightShadowMap, PointLightShadowMap};
use bevy::prelude::*;

use crate::graphics::NoGraphicsSettings;
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::render::{
    RenderPlugin,
    occlusion_culling::OcclusionCulling,
    settings::{InstanceFlags, RenderCreation, WgpuSettings},
    view::NoIndirectDrawing,
};

/// The render plugin without the validation of the graphics api.
///
/// Debug builds turn it on by default, with the vulkan validation layers
/// installed that costs most of the frame rate. Setting `WGPU_VALIDATION` or
/// `WGPU_DEBUG` brings it back for a run.
///
/// ```ignore
/// app.add_plugins(DefaultPlugins.set(mge_runtime::render_plugin()));
/// ```
pub fn render_plugin() -> RenderPlugin {
    let mut settings = WgpuSettings::default();
    for (name, flag) in [
        ("WGPU_VALIDATION", InstanceFlags::VALIDATION),
        ("WGPU_DEBUG", InstanceFlags::DEBUG),
    ] {
        if crate::platform::var(name).is_none() {
            settings.instance_flags.remove(flag);
        }
    }
    RenderPlugin {
        render_creation: RenderCreation::Automatic(Box::new(settings)),
        ..Default::default()
    }
}

/// What the renderer spends on shadows and draw calls.
///
/// Set through [`MgePlugin`](crate::MgePlugin), later changed as a resource.
/// Lights and cameras with [`NoGraphicsSettings`] are left alone. Every light with shadows draws the scene once more, a directional one once
/// per cascade, so these are the settings that move the frame rate most.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct RenderSettings {
    /// Off keeps every light from casting shadows.
    pub shadows: bool,
    /// Cascades of directional lights, 1 to 4.
    pub shadow_cascades: usize,
    /// How far from the camera directional lights still cast shadows.
    pub shadow_distance: f32,
    /// Edge of the shadow maps of directional and spot lights, a power of two.
    pub shadow_map_size: usize,
    /// Edge of the six shadow maps of a point light, a power of two.
    pub point_shadow_map_size: usize,
    /// How many spot and point lights cast shadows at once, the ones nearest
    /// to a camera win. `None` lets every light cast that wants to.
    pub local_shadows: Option<usize>,
    /// Draw meshes directly instead of through indirect draw calls built on
    /// the gpu. Measured faster from a handful up to 100 000 objects, every
    /// view saves the passes that build its draw calls. Occlusion culling
    /// needs it off.
    pub direct_drawing: bool,
    /// Leave out what was hidden behind other things a frame ago. The draw
    /// calls are built on the gpu for it and the depth is drawn first, so it
    /// only pays where much is hidden. Nothing while `direct_drawing` is on.
    pub occlusion_culling: bool,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            shadows: true,
            shadow_cascades: 4,
            shadow_distance: 150.0,
            shadow_map_size: 2048,
            point_shadow_map_size: 1024,
            local_shadows: None,
            direct_drawing: true,
            occlusion_culling: false,
        }
    }
}

/// Marks a light whose shadows the budget of [`RenderSettings`] turned off.
#[derive(Component)]
pub(crate) struct ShadowsOverBudget;

/// Marks a directional light whose shadows [`RenderSettings::shadows`] turned off.
#[derive(Component)]
struct ShadowsSwitchedOff;

/// Carries [`RenderSettings`] to lights and cameras, in `PostUpdate`.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RenderSettingsSystems;

pub(crate) fn plugin(app: &mut App, settings: RenderSettings) {
    app.insert_resource(settings).add_systems(
        PostUpdate,
        (
            shadow_maps,
            cascades,
            shadow_switch,
            shadow_budget,
            draw_mode,
        )
            .in_set(RenderSettingsSystems)
            .before(bevy::camera::visibility::VisibilitySystems::CheckVisibility),
    );
}

fn shadow_maps(
    settings: Res<RenderSettings>,
    mut directional: ResMut<DirectionalLightShadowMap>,
    mut point: ResMut<PointLightShadowMap>,
) {
    let size = settings
        .shadow_map_size
        .clamp(256, 8192)
        .next_power_of_two();
    if directional.size != size {
        directional.size = size;
    }
    let size = settings
        .point_shadow_map_size
        .clamp(256, 4096)
        .next_power_of_two();
    if point.size != size {
        point.size = size;
    }
}

fn cascades(
    settings: Res<RenderSettings>,
    mut commands: Commands,
    all: Query<Entity, (With<DirectionalLight>, Without<NoGraphicsSettings>)>,
    added: Query<Entity, (Added<DirectionalLight>, Without<NoGraphicsSettings>)>,
) {
    let config = || {
        let distance = settings.shadow_distance.max(1.0);
        CascadeShadowConfigBuilder {
            num_cascades: settings.shadow_cascades.clamp(1, 4),
            maximum_distance: distance,
            first_cascade_far_bound: distance.min(40.0) * 0.25,
            ..default()
        }
        .build()
    };
    if settings.is_changed() {
        for entity in &all {
            commands.entity(entity).try_insert(config());
        }
    } else {
        for entity in &added {
            commands.entity(entity).try_insert(config());
        }
    }
}

fn shadow_switch(
    settings: Res<RenderSettings>,
    mut commands: Commands,
    mut lights: Query<
        (Entity, &mut DirectionalLight, Has<ShadowsSwitchedOff>),
        Without<NoGraphicsSettings>,
    >,
) {
    for (entity, mut light, off) in &mut lights {
        if !settings.shadows && light.shadow_maps_enabled {
            light.shadow_maps_enabled = false;
            commands.entity(entity).try_insert(ShadowsSwitchedOff);
        } else if settings.shadows && off {
            light.shadow_maps_enabled = true;
            commands.entity(entity).try_remove::<ShadowsSwitchedOff>();
        }
    }
}

type Budgeted = (Entity, &'static GlobalTransform, Has<ShadowsOverBudget>);

fn shadow_budget(
    settings: Res<RenderSettings>,
    mut commands: Commands,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    mut spots: Query<(Budgeted, &mut SpotLight), Without<NoGraphicsSettings>>,
    mut points: Query<(Budgeted, &mut PointLight), Without<NoGraphicsSettings>>,
    mut wanted: Local<Vec<(f32, Entity)>>,
) {
    wanted.clear();
    let distance = |light: &GlobalTransform| {
        cameras
            .iter()
            .map(|camera| camera.translation().distance_squared(light.translation()))
            .fold(f32::MAX, f32::min)
    };
    for ((entity, transform, over), light) in &spots {
        if light.shadow_maps_enabled || over {
            wanted.push((distance(transform), entity));
        }
    }
    for ((entity, transform, over), light) in &points {
        if light.shadow_maps_enabled || over {
            wanted.push((distance(transform), entity));
        }
    }
    let budget = match settings.shadows {
        true => settings.local_shadows.unwrap_or(usize::MAX),
        false => 0,
    };
    if wanted.len() > budget {
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    }
    for (index, (_, entity)) in wanted.iter().enumerate() {
        let casts = index < budget;
        let over = if let Ok(((_, _, over), mut light)) = spots.get_mut(*entity) {
            if light.shadow_maps_enabled != casts {
                light.shadow_maps_enabled = casts;
            }
            over
        } else if let Ok(((_, _, over), mut light)) = points.get_mut(*entity) {
            if light.shadow_maps_enabled != casts {
                light.shadow_maps_enabled = casts;
            }
            over
        } else {
            continue;
        };
        if over == casts {
            match casts {
                true => commands.entity(*entity).try_remove::<ShadowsOverBudget>(),
                false => commands.entity(*entity).try_insert(ShadowsOverBudget),
            };
        }
    }
}

/// Marks a camera whose depth prepass the occlusion culling brought.
#[derive(Component)]
struct CullingPrepass;

#[allow(clippy::type_complexity)]
fn draw_mode(
    settings: Res<RenderSettings>,
    mut commands: Commands,
    cameras: Query<
        (
            Entity,
            Has<NoIndirectDrawing>,
            Has<OcclusionCulling>,
            Has<DepthPrepass>,
            Has<CullingPrepass>,
        ),
        (With<Camera3d>, Without<NoGraphicsSettings>),
    >,
) {
    // no depth can be read back in a browser without webgpu
    let culls =
        settings.occlusion_culling && !settings.direct_drawing && !crate::platform::is_web();
    for (entity, direct, culled, depth, own) in &cameras {
        if direct != settings.direct_drawing {
            match settings.direct_drawing {
                true => commands.entity(entity).try_insert(NoIndirectDrawing),
                false => commands.entity(entity).try_remove::<NoIndirectDrawing>(),
            };
        }
        if culls && !culled {
            commands.entity(entity).try_insert(OcclusionCulling);
        } else if !culls && culled {
            commands.entity(entity).try_remove::<OcclusionCulling>();
        }
        // a prepass an effect or the game put there stays theirs
        if culls && !depth {
            commands
                .entity(entity)
                .try_insert((DepthPrepass, CullingPrepass));
        } else if !culls && own {
            commands
                .entity(entity)
                .try_remove::<(DepthPrepass, CullingPrepass)>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::light::CascadeShadowConfig;

    fn app(settings: RenderSettings) -> App {
        let mut app = App::new();
        app.init_resource::<DirectionalLightShadowMap>()
            .init_resource::<PointLightShadowMap>();
        plugin(&mut app, settings);
        app
    }

    #[test]
    fn nearest_lights_keep_their_shadows() {
        let mut app = app(RenderSettings {
            local_shadows: Some(1),
            ..default()
        });
        let world = app.world_mut();
        let camera = world
            .spawn((Camera3d::default(), GlobalTransform::default()))
            .id();
        let spot = |x: f32, shadows: bool| {
            (
                SpotLight {
                    shadow_maps_enabled: shadows,
                    ..default()
                },
                GlobalTransform::from_xyz(x, 0.0, 0.0),
            )
        };
        let near = world.spawn(spot(1.0, true)).id();
        let far = world.spawn(spot(9.0, true)).id();
        let never = world.spawn(spot(0.5, false)).id();
        app.update();
        let casts = |app: &App, entity| {
            app.world()
                .get::<SpotLight>(entity)
                .unwrap()
                .shadow_maps_enabled
        };
        assert!(casts(&app, near) && !casts(&app, far) && !casts(&app, never));

        // the camera moves to the other light
        *app.world_mut().get_mut::<GlobalTransform>(camera).unwrap() =
            GlobalTransform::from_xyz(10.0, 0.0, 0.0);
        app.update();
        assert!(!casts(&app, near) && casts(&app, far));

        // without a budget every light that wanted shadows has them again
        app.world_mut()
            .resource_mut::<RenderSettings>()
            .local_shadows = None;
        app.update();
        assert!(casts(&app, near) && casts(&app, far) && !casts(&app, never));
        assert!(app.world().get::<ShadowsOverBudget>(near).is_none());
    }

    #[test]
    fn settings_reach_cascades_maps_and_cameras() {
        let mut app = app(RenderSettings {
            shadow_cascades: 2,
            shadow_distance: 80.0,
            shadow_map_size: 1000,
            direct_drawing: true,
            ..default()
        });
        let world = app.world_mut();
        let light = world.spawn(DirectionalLight::default()).id();
        let camera = world.spawn(Camera3d::default()).id();
        app.update();
        let world = app.world();
        let config = world.get::<CascadeShadowConfig>(light).unwrap();
        assert_eq!(config.bounds.len(), 2);
        assert_eq!(config.bounds.last().copied(), Some(80.0));
        assert_eq!(world.resource::<DirectionalLightShadowMap>().size, 1024);
        assert!(world.get::<NoIndirectDrawing>(camera).is_some());

        app.world_mut()
            .resource_mut::<RenderSettings>()
            .direct_drawing = false;
        app.update();
        assert!(app.world().get::<NoIndirectDrawing>(camera).is_none());
        assert!(app.world().get::<OcclusionCulling>(camera).is_none());

        // culling brings the depth prepass and takes it along again
        app.world_mut()
            .resource_mut::<RenderSettings>()
            .occlusion_culling = true;
        app.update();
        assert!(app.world().get::<OcclusionCulling>(camera).is_some());
        assert!(app.world().get::<DepthPrepass>(camera).is_some());
        app.world_mut()
            .resource_mut::<RenderSettings>()
            .direct_drawing = true;
        app.update();
        assert!(app.world().get::<OcclusionCulling>(camera).is_none());
        assert!(app.world().get::<DepthPrepass>(camera).is_none());
    }
}
