//! Benchmark runs of the editor, `mge_editor <project> [map] --bench <file>`.
//!
//! The options are those of `BenchConfig::from_args`. On top of the toggles
//! of the runtime there are `no_grid`, `no_colliders`, `no_sky_effects` and
//! `no_ui`. Nothing of a run is written to the settings.

use bevy::prelude::*;
use bevy::winit::WinitSettings;
use mge_runtime::bench::{BenchConfig, BenchPlugin};

use crate::camera::{OrbitCamera, ViewportCamera};
use crate::state::Editor;

/// Applies what a run changes in the state of the editor.
pub fn prepare(editor: &mut Editor, config: &BenchConfig) {
    editor.settings.vsync = config.vsync;
    if config.has("msaa_off") {
        editor.settings.msaa = 1;
    } else if config.has("msaa_2") {
        editor.settings.msaa = 2;
    }
    editor.settings.show_grid &= !config.has("no_grid");
    editor.show_colliders &= !config.has("no_colliders");
    editor.sky_effects &= !config.has("no_sky_effects");
    if let Some(hour) = config.hour {
        editor.sky_hour = hour.rem_euclid(24.0);
    }
}

pub fn plugin(app: &mut App, config: BenchConfig) {
    // keeps measuring while another window has the focus
    app.insert_resource(WinitSettings::continuous())
        .add_plugins(BenchPlugin(config))
        .add_systems(PreUpdate, hold_view);
}

/// Whether the panels are drawn in this run.
pub fn ui_shown(config: Option<Res<BenchConfig>>) -> bool {
    !config.is_some_and(|config| config.has("no_ui"))
}

fn hold_view(
    config: Res<BenchConfig>,
    mut editor: ResMut<Editor>,
    mut cameras: Query<&mut OrbitCamera, With<ViewportCamera>>,
) {
    // opening a map puts the clock back to where its day starts
    if let Some(hour) = config.hour.map(|hour| hour.rem_euclid(24.0))
        && editor.sky_hour != hour
    {
        editor.sky_hour = hour;
    }
    let Some(view) = config.view else {
        return;
    };
    for mut orbit in &mut cameras {
        let same = orbit.focus == view.focus
            && orbit.yaw == view.yaw
            && orbit.pitch == view.pitch
            && orbit.distance == view.distance;
        if !same {
            orbit.focus = view.focus;
            orbit.yaw = view.yaw;
            orbit.pitch = view.pitch;
            orbit.distance = view.distance;
        }
    }
}
