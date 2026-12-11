# The game and its code

A project can have a game crate: Rust code with Bevy that adds components and
systems on top of what the editor places.

- `game config` shows where the crate is and how it is built and run,
  `game configure --config '{...}'` changes that.
- `game build` runs the build and waits, the answer has the end of the output,
  `game output` all of it. A failed build is fixed in the code of the game.
- `game refresh` reads the components of the built game again, so that
  `schema components` and `entity create --components` know them.
  `schema describe --type <component>` explains one.
- `game run` saves, builds and starts the game on the open map, `game stop`
  ends it. `game output` shows what it printed.
- `game release` builds a release for a target platform.
- `project export` writes the project as the game loads it,
  `project export-mod` only what differs from the game.

A component of the game is set on an entity like any other:

```sh
{{exe}} component set --id 12 --component '{"Health": {"max": 100}}'
```
