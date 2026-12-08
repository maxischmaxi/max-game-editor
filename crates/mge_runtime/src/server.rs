//! A game without a window: the server of a game that is played over a network.
//!
//! The server is the same program as the game, started with `--server` or
//! with `MGE_SERVER` set. It spawns the same maps and runs the same systems,
//! it only shows and plays nothing:
//!
//! ```ignore
//! let mut app = App::new();
//! app.add_plugins(LaunchPlugin::default());
//! match mge_runtime::server::wanted() {
//!     true => app.add_plugins(HeadlessPlugins::default().set(LaunchPlugin::asset_plugin())),
//!     false => app.add_plugins(DefaultPlugins.set(LaunchPlugin::asset_plugin())),
//! };
//! ```

use std::time::Duration;

use bevy::app::{PluginGroup, PluginGroupBuilder, ScheduleRunnerPlugin};
use bevy::prelude::*;
use bevy::render::RenderPlugin;
use bevy::render::settings::WgpuSettings;
use bevy::window::ExitCondition;

/// The argument that makes a game its own server.
pub const ARGUMENT: &str = "--server";
/// The variable that does the same, set to anything but nothing and `0`.
pub const ENV_SERVER: &str = "MGE_SERVER";

/// Whether this process was started as a server.
pub fn wanted() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    let argument = std::env::args()
        .skip(1)
        .any(|argument| argument == ARGUMENT);
    #[cfg(target_arch = "wasm32")]
    let argument = false;
    argument || is_set(crate::platform::var(ENV_SERVER).as_deref())
}

fn is_set(value: Option<&str>) -> bool {
    value.is_some_and(|value| !matches!(value.trim(), "" | "0"))
}

/// The default plugins of bevy for a game that runs as a server: no window,
/// nothing is drawn, and the frames come at a fixed rate instead of with the
/// screen. Assets still load, so maps spawn with their meshes and colliders.
///
/// Needs the `window` feature when the game is built with a window, as the
/// games the editor creates are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeadlessPlugins {
    /// Frames a second.
    pub rate: f64,
}

impl Default for HeadlessPlugins {
    fn default() -> Self {
        Self { rate: 60.0 }
    }
}

impl PluginGroup for HeadlessPlugins {
    fn build(self) -> PluginGroupBuilder {
        let frame = Duration::from_secs_f64(1.0 / self.rate.clamp(1.0, 1000.0));
        let group = DefaultPlugins
            .build()
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                close_when_requested: false,
                ..default()
            })
            .set(RenderPlugin {
                render_creation: WgpuSettings {
                    backends: None,
                    ..default()
                }
                .into(),
                ..default()
            })
            .add(ScheduleRunnerPlugin::run_loop(frame));
        // without it nothing asks for a display
        #[cfg(feature = "window")]
        let group = group.disable::<bevy::winit::WinitPlugin>();
        group
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_counts_when_it_says_something() {
        assert!(!is_set(None));
        assert!(!is_set(Some("")));
        assert!(!is_set(Some(" 0 ")));
        assert!(is_set(Some("1")));
        assert!(is_set(Some("yes")));
    }
}
