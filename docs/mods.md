# Mods and plugins

There are two ways to extend a game: **mods** change its data and need no
compiler, **plugins** add code and are compiled into the game.

## Mods

A mod is a folder of files that lie over the data of the game. A file of a mod
takes the place of the file of the game with the same path, a file the game
does not have is added. Maps, prefabs, materials, tables, texts and textures
can all be replaced this way.

A game lets mods in with one field:

```rust
app.add_plugins(LaunchPlugin { mods: true, ..default() })
```

It finds them in `mods` next to `data`, for a macOS bundle next to the bundle.
Each mod is a folder with a `mod.ron`:

```ron
(
    name: "More generators",
    version: "1.0.0",
    description: "Three more generators and a cheaper first one.",
    order: 0,
)
```

Mods with a larger `order` lie over those with a smaller one; the same order
goes by the name of the folder. A mod whose `mod.ron` cannot be read is left
out with a warning. The resource `Mods` lists what was found, the active ones
from bottom to top and the broken ones with why, so a game can show them in
its menu.

While developing, `MGE_MODS` names mod folders directly, separated like `PATH`.

### Making a mod

A modder opens a copy of the project in the editor, changes what the mod is
about and exports only what differs from the game:

```sh
mge_editor project export-mod --path mods/more_generators \
    --base <game>/data --name "More generators" --version 1.0.0
```

`--base` is the `data` folder of the build the mod is for; files that are the
same there are left out, so the mod stays small and two mods only clash where
they really change the same file. Without `--base` the whole export is the
mod. The folder is replaced, unless it holds files and no `mod.ron`.

Pages do not load mods: a page cannot look into folders on the computer of
the player.

## Plugins

Code goes into a game as Bevy plugins. A plugin crate depends on `mge_runtime`
and uses the same types as the game. Components it registers as game
components show up in the inspector of the editor once the game crate was
built, and can be put on entities and prefabs like those of the engine:

```rust
use bevy::prelude::*;
use mge_runtime::prelude::*;

/// Turns what it is on.
#[derive(Component, Reflect, Default)]
#[reflect(Component, Default)]
pub struct Spin {
    /// Turns per second.
    #[reflect(@0.0..=10.0_f32)]
    pub turns: f32,
}

pub struct SpinPlugin;

impl Plugin for SpinPlugin {
    fn build(&self, app: &mut App) {
        app.register_game_component::<Spin>()
            .add_systems(Update, spin);
    }
}

fn spin(time: Res<Time>, mut spinning: Query<(&Spin, &mut Transform)>) {
    for (spin, mut transform) in &mut spinning {
        transform.rotate_y(spin.turns * std::f32::consts::TAU * time.delta_secs());
    }
}
```

The game adds it after `MgePlugin`:
`app.add_plugins((MgePlugin::default(), SpinPlugin))`. The editor learns the
fields from the schema the game writes when it is started with `MGE_SCHEMA`;
which field types work is listed in the documentation of `mge_runtime::game`.

Rust has no stable way to load compiled code at runtime, so plugins are not
loaded from files: a game that wants plugins from others takes them as
dependencies. Data mods are the way for players.
