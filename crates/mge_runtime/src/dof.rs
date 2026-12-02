//! Depth of field of the cameras placed in the editor.

use bevy::post_process::dof::{DepthOfField, DepthOfFieldMode};
use bevy::prelude::*;
use mge_format::{DepthOfFieldDef, DofMode};

/// Depth of field for the whole game, a graphics option.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct DofSettings {
    /// Off removes the effect from every camera, it then costs nothing.
    pub enabled: bool,
    /// Draws every camera in this mode, gaussian is the cheap one.
    pub mode: Option<DofMode>,
    /// Caps the blur in pixels, smaller is cheaper.
    pub max_blur: Option<f32>,
}

impl Default for DofSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: None,
            max_blur: None,
        }
    }
}

/// Depth of field set up in the editor. Becomes bevy's [`DepthOfField`] as soon
/// as the entity also is a [`Camera3d`], only perspective cameras show it.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MgeDepthOfField(pub DepthOfFieldDef);

/// What a camera with this definition is drawn with.
pub fn depth_of_field(def: &DepthOfFieldDef, settings: &DofSettings) -> Option<DepthOfField> {
    if !settings.enabled {
        return None;
    }
    let blur = def.max_blur.min(settings.max_blur.unwrap_or(f32::MAX));
    if blur <= 0.0 {
        return None;
    }
    Some(DepthOfField {
        mode: match settings.mode.unwrap_or(def.mode) {
            DofMode::Gaussian => DepthOfFieldMode::Gaussian,
            DofMode::Bokeh => DepthOfFieldMode::Bokeh,
        },
        focal_distance: def.focal_distance.max(0.01),
        sensor_height: def.sensor_height.max(1e-4),
        aperture_f_stops: def.aperture_f_stops.max(0.01),
        max_circle_of_confusion_diameter: blur,
        max_depth: if def.max_depth > 0.0 {
            def.max_depth
        } else {
            f32::INFINITY
        },
    })
}

pub(crate) fn plugin(app: &mut App, settings: DofSettings) {
    app.insert_resource(settings)
        .add_observer(on_camera)
        .add_observer(on_change)
        .add_observer(on_remove)
        .add_systems(
            PostUpdate,
            follow_settings.run_if(resource_changed::<DofSettings>),
        );
}

fn set(commands: &mut Commands, entity: Entity, def: &DepthOfFieldDef, settings: &DofSettings) {
    let Ok(mut entity) = commands.get_entity(entity) else {
        return;
    };
    match depth_of_field(def, settings) {
        Some(dof) => entity.try_insert(dof),
        None => entity.try_remove::<DepthOfField>(),
    };
}

fn on_camera(
    add: On<Add<Camera3d>>,
    cameras: Query<&MgeDepthOfField>,
    settings: Res<DofSettings>,
    mut commands: Commands,
) {
    if let Ok(dof) = cameras.get(add.entity) {
        set(&mut commands, add.entity, &dof.0, &settings);
    }
}

fn on_change(
    insert: On<Insert<MgeDepthOfField>>,
    cameras: Query<&MgeDepthOfField, With<Camera3d>>,
    settings: Res<DofSettings>,
    mut commands: Commands,
) {
    if let Ok(dof) = cameras.get(insert.entity) {
        set(&mut commands, insert.entity, &dof.0, &settings);
    }
}

fn on_remove(remove: On<Remove<MgeDepthOfField>>, mut commands: Commands) {
    if let Ok(mut entity) = commands.get_entity(remove.entity) {
        entity.try_remove::<DepthOfField>();
    }
}

fn follow_settings(
    cameras: Query<(Entity, &MgeDepthOfField), With<Camera3d>>,
    settings: Res<DofSettings>,
    mut commands: Commands,
) {
    for (entity, dof) in &cameras {
        set(&mut commands, entity, &dof.0, &settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_overrule_the_camera() {
        let def = DepthOfFieldDef {
            mode: DofMode::Bokeh,
            max_blur: 40.0,
            ..DepthOfFieldDef::default()
        };
        let plain = depth_of_field(&def, &DofSettings::default()).unwrap();
        assert_eq!(plain.mode, DepthOfFieldMode::Bokeh);
        assert_eq!(plain.max_circle_of_confusion_diameter, 40.0);
        assert_eq!(plain.max_depth, f32::INFINITY);

        let cheap = DofSettings {
            mode: Some(DofMode::Gaussian),
            max_blur: Some(16.0),
            ..DofSettings::default()
        };
        let cheap = depth_of_field(&def, &cheap).unwrap();
        assert_eq!(cheap.mode, DepthOfFieldMode::Gaussian);
        assert_eq!(cheap.max_circle_of_confusion_diameter, 16.0);

        let off = DofSettings {
            enabled: false,
            ..DofSettings::default()
        };
        assert!(depth_of_field(&def, &off).is_none());
    }

    #[test]
    fn cameras_follow_their_definition_and_the_settings() {
        let mut app = App::new();
        plugin(&mut app, DofSettings::default());
        let camera = app
            .world_mut()
            .spawn(MgeDepthOfField(DepthOfFieldDef::default()))
            .id();
        app.update();
        assert!(app.world().get::<DepthOfField>(camera).is_none());

        app.world_mut()
            .entity_mut(camera)
            .insert(Camera3d::default());
        app.update();
        assert_eq!(
            app.world()
                .get::<DepthOfField>(camera)
                .unwrap()
                .focal_distance,
            10.0
        );

        app.world_mut()
            .entity_mut(camera)
            .insert(MgeDepthOfField(DepthOfFieldDef {
                focal_distance: 3.0,
                ..DepthOfFieldDef::default()
            }));
        app.update();
        assert_eq!(
            app.world()
                .get::<DepthOfField>(camera)
                .unwrap()
                .focal_distance,
            3.0
        );

        app.world_mut().resource_mut::<DofSettings>().enabled = false;
        app.update();
        assert!(app.world().get::<DepthOfField>(camera).is_none());
        app.world_mut().resource_mut::<DofSettings>().enabled = true;
        app.update();
        assert!(app.world().get::<DepthOfField>(camera).is_some());

        app.world_mut()
            .entity_mut(camera)
            .remove::<MgeDepthOfField>();
        app.update();
        assert!(app.world().get::<DepthOfField>(camera).is_none());
    }
}
