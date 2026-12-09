# A game on the engine

A game depends on the runtime and adds two plugins. `LaunchPlugin` goes in
front of the default plugins, it mounts the project folder as the asset source
`project`.

```toml
[dependencies]
bevy = { version = "0.20", default-features = false, features = ["2d", "3d", "ui"] }
mge_runtime = { path = "../max-game-editor/crates/mge_runtime", features = ["audio", "avian3d", "ui", "window"] }

[features]
default = ["dev"]
# reloads maps, prefabs and materials when the editor saves
dev = ["bevy/file_watcher"]
```

```rust
use bevy::prelude::*;
use mge_runtime::prelude::*;

fn main() {
    App::new()
        .add_plugins(LaunchPlugin::default())
        .add_plugins((
            DefaultPlugins.set(LaunchPlugin::asset_plugin()),
            MgePlugin::default(),
        ))
        .add_systems(Startup, setup)
        .run();
}

fn setup(mut commands: Commands, server: Res<AssetServer>, launch: Res<Launch>) {
    let Some(world) = launch.world_path() else {
        error!("the project folder holds no world, or more than one: set MGE_WORLD");
        return;
    };
    commands.insert_resource(ActiveWorld(server.load(world)));
    commands.spawn_map(launch.map.as_deref().unwrap_or("map_1"));
}
```

Features of `mge_runtime` a game picks from: `avian3d`, `avian2d`, `picking`,
`ui`, `audio`, `window`, `gamepad`, `bench`.

## Where the data comes from

| variable      | what it names |
| ------------- | ------------- |
| `MGE_PROJECT` | the project folder |
| `MGE_WORLD`   | the world file, when the folder holds several |
| `MGE_MAP`     | the map to show first |
| `MGE_MODS`    | mod folders, separated like `PATH`, see [mods](mods.html) |

```sh
MGE_PROJECT=~/projects/my_world MGE_MAP=map_1 cargo run
```

A build keeps the exported project in the `data` folder next to the
executable (in a macOS bundle in `Contents/Resources/data`) and needs none of
these variables.

## From the editor

"Create a game crate" in the new project window writes such a crate next to
the project, the template "Incremental" writes a small idle game. The play
button of the toolbar (F5) builds the crate and starts the game on the map
that is open, its output shows in the output window.
