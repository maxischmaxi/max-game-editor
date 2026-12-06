//! What the process was asked to show, read from the environment.
//!
//! A game keeps its own defaults and lets the variables win, so a single run can
//! point at another project or map without a code change:
//!
//! ```no_run
//! # use bevy::asset::io::AssetSourceBuilder;
//! # use bevy::prelude::*;
//! # use mge_runtime::prelude::*;
//! # fn default_project_folder() -> std::path::PathBuf { "project".into() }
//! # let mut app = App::new();
//! let launch = Launch::from_env();
//! let folder = launch.project.clone().unwrap_or_else(default_project_folder);
//! app.register_asset_source(
//!     "project",
//!     AssetSourceBuilder::platform_default(folder.to_str().unwrap(), None),
//! );
//! // later:
//! let world = launch.world.as_deref().unwrap_or("game.world.ron");
//! let map = launch.map.as_deref().unwrap_or("map_1");
//! ```
//!
//! While developing: `MGE_MAP=test_map cargo run`.

use std::path::PathBuf;

use bevy::prelude::*;

/// Variable naming the project folder.
pub const ENV_PROJECT: &str = "MGE_PROJECT";
/// Variable naming the world file inside the project folder.
pub const ENV_WORLD: &str = "MGE_WORLD";
/// Variable naming the map to show.
pub const ENV_MAP: &str = "MGE_MAP";
/// Variable naming the file the game writes its schema to before it exits.
pub const ENV_SCHEMA: &str = "MGE_SCHEMA";

/// What the process was asked to show. All fields are empty in a normal start.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Launch {
    /// Project folder, it holds the world file.
    pub project: Option<PathBuf>,
    /// World file name inside the project folder.
    pub world: Option<String>,
    /// Map to show instead of the default map.
    pub map: Option<String>,
    /// The game only writes what it registered to this file, for the editor.
    pub schema: Option<PathBuf>,
}

impl Launch {
    /// Reads the variables; a missing or empty one leaves its field empty.
    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    fn from_vars(var: impl Fn(&str) -> Option<String>) -> Self {
        let get = |name| var(name).filter(|value| !value.trim().is_empty());
        Self {
            project: get(ENV_PROJECT).map(PathBuf::from),
            world: get(ENV_WORLD),
            map: get(ENV_MAP),
            schema: get(ENV_SCHEMA).map(PathBuf::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_reads_the_variables() {
        let launch = Launch::from_vars(|name| match name {
            ENV_PROJECT => Some("/games/demo".to_owned()),
            ENV_WORLD => Some("demo.world.ron".to_owned()),
            ENV_MAP => Some("cave".to_owned()),
            ENV_SCHEMA => Some("/tmp/schema.ron".to_owned()),
            _ => None,
        });
        assert_eq!(launch.project, Some(PathBuf::from("/games/demo")));
        assert_eq!(launch.world.as_deref(), Some("demo.world.ron"));
        assert_eq!(launch.map.as_deref(), Some("cave"));
        assert_eq!(launch.schema, Some(PathBuf::from("/tmp/schema.ron")));
    }

    #[test]
    fn launch_is_empty_without_variables() {
        assert_eq!(Launch::from_vars(|_| None), Launch::default());
        // an empty variable counts as missing
        assert_eq!(
            Launch::from_vars(|_| Some(" ".to_owned())),
            Launch::default()
        );
    }
}
