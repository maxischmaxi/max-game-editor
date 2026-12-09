# Getting started

Rust stable (edition 2024). On Linux the usual libraries of Bevy: alsa, udev,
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

## The crates

| crate          | what it is |
| -------------- | ---------- |
| `mge_editor`   | the editor: viewport, inspector, terrain, animation, interfaces, tables, export and builds |
| `mge_runtime`  | loads and spawns what the editor made: maps, prefabs, terrain, sky, audio, interfaces, input |
| `mge_format`   | the data types of every file, as RON while editing and as binary in an export |
| `mge_anim`     | evaluates animation clips into poses, shared by editor and runtime |
| `mge_collider` | turns the meshes of a model into collision shapes, editor only |
| `mge_lod`      | generates the detail levels of a model, editor only |
| `mge_num`      | numbers beyond `f64` and the curves of incremental games |
| `mge_save`     | save slots that survive crashes, migrations, autosave, offline progress |
| `mge_steam`    | achievements, stats and rich presence; does nothing when Steam is not there |

## A project

A project is a folder with one world file (`*.world.ron`), its maps, prefabs,
materials, tables, texts and the files they use. Everything is text and can be
kept in git. The editor writes `game.config.ron` next to it: how the game is
built and started, so it travels with the project.
