# max game editor

A game engine and editor on top of [Bevy](https://bevyengine.org) 0.20. Worlds,
maps, prefabs, materials, interfaces and tables are made in the editor and
stored as RON files; a game is a plain Rust crate that loads them through the
runtime. Builds for Linux, Windows and the web.

Where this is heading: [ROADMAP.md](ROADMAP.md).

## Start

Rust stable (edition 2024) and on Linux the usual Bevy libraries: alsa, udev,
wayland and xkbcommon.

```sh
cargo run -p mge_editor                       # the launcher: open or create a project
cargo run -p mge_editor -- <project> [map]    # straight into a project
cargo run -p mge_editor -- <project> --export <folder>   # bake a project without a window
```

The runtime alone, without the editor:

```sh
cargo run -p mge_runtime --example write_demo_world          # once, writes assets/demo_world
cargo run -p mge_runtime --example basic_3d --features avian3d
```

More examples are in `crates/mge_runtime/examples`, each says in its first
lines what it shows and which features it needs.

## Documentation

The pages in `docs/` and a reference of every operation:

```sh
cargo run -p mge_editor -- docs-site target/docs   # then open target/docs/index.html
```

## Commands and agents

Everything the editor does to a project is also an operation with a name: one
command on the command line, and one tool of the model context protocol.

```sh
mge_editor help                                  # the groups and their commands
mge_editor entity create --name crate --preset cube --project <project>
mge_editor entity tree --json
mge_editor history batch --args @steps.json      # several operations, one step of undo
```

Without `--project` the project is the one the current folder is in. A command
saves what it changed unless `--no-save` is given. Exit codes: 0 fine, 1 the
operation failed, 2 wrong usage, 3 no project, 4 needs a window, 5 timed out.

For an agent, `mge_editor mcp` serves the same operations over stdin and
stdout:

```json
{ "mcpServers": { "mge": { "command": "mge_editor", "args": ["mcp", "--project", "<project>"] } } }
```

When an editor has the project open and "Let agents in" is on (Settings >
Agents, off by default), commands and agents work in that editor: changes show
up at once, every operation is one step of undo, and the tools that need a
window work too (screenshot, camera, selection, generating colliders and
detail levels). Otherwise the project is opened without a window. The server
of the editor listens on this computer only and wants a token.

## Crates

| crate          | what it is                                                                                  |
| -------------- | ------------------------------------------------------------------------------------------- |
| `mge_editor`   | the editor: viewport, inspector, terrain, animation, interfaces, tables, export and builds  |
| `mge_runtime`  | loads and spawns what the editor made: maps, prefabs, terrain, sky, audio, interfaces, input |
| `mge_format`   | the data types of every file, as RON while editing and as binary in an export               |
| `mge_anim`     | evaluates animation clips into poses, shared by editor and runtime                          |
| `mge_collider` | turns the meshes of a model into collision shapes, editor only                              |
| `mge_lod`      | generates the detail levels of a model, editor only                                         |
| `mge_num`      | numbers beyond `f64` and the price and production curves of incremental games               |
| `mge_save`     | save slots that survive crashes, migrations, autosave, offline progress                     |
| `mge_steam`    | achievements, stats and rich presence; does nothing when Steam is not there                 |

Features of `mge_runtime` a game picks from: `avian3d`, `avian2d`, `picking`,
`ui`, `audio`, `window`, `gamepad`, `bench`.

## A game on the engine

A game depends on the runtime and adds two plugins. `LaunchPlugin` goes in
front of the default plugins, it mounts the project folder as the asset source
`project`.

```toml
[dependencies]
bevy = { version = "0.20", default-features = false, features = ["2d", "3d", "ui"] }
avian3d = "0.8"
mge_runtime = { path = "../max-game-editor/crates/mge_runtime", features = ["audio", "avian3d", "ui", "window"] }
mge_save = { path = "../max-game-editor/crates/mge_save" }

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

While developing the game finds its data through the environment:

```sh
MGE_PROJECT=~/projects/my_world MGE_MAP=map_1 cargo run
```

A build made by the editor keeps the exported project in the `data` folder
next to the executable and needs none of these variables.

The editor does all of this by itself. "Create a game crate" in the new project
window writes such a crate next to the project, the template "Incremental"
writes a small idle game. The play button of the toolbar (F5) builds the crate
and starts the game on the map that is open, its output shows in the output
window. What the game is built from is kept in `game.config.ron` in the
project, so it travels with it.

## Checks

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Do not run `cargo fmt --all`, the repository is not rustfmt-clean. Format only
the files you add.

## Performance

`tools/bench.sh <name> [suite...]` measures frame times of the runtime, the
game and the editor, every run opens a window for a few seconds.
`tools/bench-baseline.jsonl` holds the medians of the reference run.

```sh
tools/bench.sh after-my-change stress
tools/bench-report.py target/bench/after-my-change              # the medians
tools/bench-report.py target/bench/after-my-change --baseline   # against the baseline
tools/bench-report.py target/bench/after-my-change --save       # a new baseline, after a wanted change
```

The numbers only compare on the machine named in the first line of the
baseline. `tools/bench-trace.sh` times every system with tracy.

## License

MIT OR Apache-2.0
