# 01 – Hot reload and launch

## Goal

The editor builds the world and everything visual; the game is its own Rust crate using
`mge_runtime` and is started by the developer (`cargo run` in a terminal). While the game
runs, a change in the editor shows up in the game without a restart. The game learns
which project and map to load from the outside instead of hard-coded constants, and the
editor knows where the game crate is so later plans can ask it things.

## Scope

- A small runtime module that tells the game what to load (`Launch`).
- Hot reload of maps, prefabs and materials in a running game, including `MapReady`
  after a reload.
- "Live save" in the editor: save shortly after every change, so the running game
  follows.
- A per-project game configuration (where the game crate and its binary are) and a
  helper to run a command of that crate with captured output. Plans 02 and 14 use both.
- An "Output" window showing the lines of the last command the editor ran.
- A top-level "Game" menu as the home for entries of later plans.

Not in scope (deliberately): a play/stop button, starting or stopping the game from the
editor, showing the running game's output in the editor, running the game inside the
editor window, pausing/stepping/inspecting the live game. The terminal does this job.
See "Later" for what a play button would add.

## Current state

- The game (`/code/max-incremental/src/main.rs`) mounts the project folder as asset source
  `project` and loads the RON files directly. It picks the folder from argument 1, then
  env `MAP_PROJECT`, then `$HOME/MapProjekte`, and hard-codes world file and map name.
- The runtime already reloads: `spawn::respawn_modified`
  (`crates/mge_runtime/src/spawn.rs`) respawns a map or prefab on `AssetEvent::Modified`.
  It only fires when Bevy watches files, which needs the cargo feature `file_watcher`.
  `AssetSourceBuilder::platform_default` adds a watcher automatically when that feature
  is on. The game does not enable it today.
- The editor has a timed autosave (`autosave_minutes` in
  `crates/mge_editor/src/settings.rs`, system `autosave`, settings entry in
  `Category::Saving` in `crates/mge_editor/src/ui/settings.rs`), nothing that saves right
  after a change.
- The editor runs no external commands except the launcher hand-off and template
  screenshots (`crates/mge_editor/src/main.rs`, `handoff.rs`).

## Decisions

1. **The editor does not start the game.** The game is code; the developer already has a
   terminal with `cargo run`, its output and its restart cycle. The editor's job ends at
   the files it writes.
2. **Hot reload = save.** The game reads the project's RON files; a save writes them; the
   file watcher reloads. No custom protocol, no connection between the two processes.
3. **Live save is an editor setting**, off by default, because the editor cannot know
   whether a game is running. When on, every change is saved after a short pause.
4. **What to load comes from environment variables**, read by a runtime module, so every
   game gets it for free and shipped builds (plan 14) can extend the same module.
5. **The game configuration is per user and per project**, stored in the editor's config
   folder next to `workspaces` (`Workspaces::file()` in `workspace.rs` shows the pattern),
   not in the world file: paths differ per machine.
6. **Commands the editor runs are short-lived** (build, schema dump): they run to
   completion inside a `Job`. No long-running child process, no process groups.

## Runtime: `crates/mge_runtime/src/launch.rs` (new)

```rust
/// What the process was asked to show. Filled from the environment; all fields are
/// empty in a normal start.
#[derive(Resource, Debug, Clone, Default)]
pub struct Launch {
    /// Project folder (holds the world file).
    pub project: Option<PathBuf>,
    /// World file name inside the project folder, e.g. "MapProjekte.world.ron".
    pub world: Option<String>,
    /// Map to show instead of the default map.
    pub map: Option<String>,
}

pub const ENV_PROJECT: &str = "MGE_PROJECT";
pub const ENV_WORLD: &str = "MGE_WORLD";
pub const ENV_MAP: &str = "MGE_MAP";

impl Launch {
    pub fn from_env() -> Self;                // never fails; missing vars → None
}
```

- Export from `lib.rs` (`pub mod launch;`) and the prelude.
- `MgePlugin::build` does `app.insert_resource(Launch::from_env())` unless the resource
  already exists.
- No behaviour is attached; the game decides. Document the intended use in the module
  docs with this example (it replaces `project_folder()` in the game):

```rust
let launch = Launch::from_env();
let folder = launch.project.clone().unwrap_or_else(default_project_folder);
app.register_asset_source("project", AssetSourceBuilder::platform_default(folder.to_str().unwrap(), None));
// later:
let world = launch.world.as_deref().unwrap_or("MapProjekte.world.ron");
let map = launch.map.as_deref().unwrap_or("map_1");
```

  Typical use while developing: `MGE_MAP=test_map cargo run`.

Hot reload needs no new runtime code. Add to the `lib.rs` header docs: "enable Bevy's
`file_watcher` feature in development builds to reload maps, prefabs and materials when
the editor saves".

One runtime fix belongs here: after a respawn caused by a reload the runtime must trigger
`MapReady` again (check `spawn_maps`; it triggers when `MgeSpawned` is inserted — verify
that this also happens for the respawn path and add a test). Games re-place their player
on `MapReady`.

## Editor

### Live save

- `Settings` gets `pub live_save: bool` (default false, `#[serde(default)]`).
- Settings entry in `Category::Saving`, below "Autosave": label "Live save", help "Saves
  shortly after every change, so a running game shows it at once.", keywords
  "hot reload game".
- System `live_save` next to `autosave` in `settings.rs`: when the setting is on and
  `editor.project.is_dirty()` and nothing changed for 400 ms (a `Local` holding the last
  seen dirty revision and the time it changed; find how `autosave` detects changes and
  reuse it) → `editor.save()`, with `editor.autosaved = true` so the status line says
  "saved automatically". Never while a save is still running, never while a drag is in
  progress (gizmo drag, terrain stroke: check how `autosave` or the undo coalescing
  detects an ongoing edit; if nothing exists, the 400 ms pause is the only guard).
- The status bar shows a small `theme::icon::LIGHTNING` with hover text "Live save is
  on" while the setting is on (click toggles it).

### Game configuration: `crates/mge_editor/src/game_config.rs` (new)

```rust
/// Where the game of one project lives and how it is built.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GameConfig {
    /// The game crate; commands run in it.
    pub folder: PathBuf,
    /// Build command; empty = no build step.
    pub build: String,        // default "cargo build"
    /// Program the build produces, relative to `folder` or absolute.
    pub program: String,      // e.g. "target/debug/max-incremental"
}

/// All configs, keyed by project root. File: `<config dir>/game`, RON.
pub struct GameConfigs { .. }   // file(), read(file), write(file), get(project), set(project, config)

pub struct Line { pub text: String, pub error: bool }   // error = came from stderr

/// Lines of the last command the editor ran.
#[derive(Resource, Default)]
pub struct Output { pub title: String, pub lines: VecDeque<Line> }   // cap 5000 lines

/// Runs a command of the game crate to its end. Blocking: call it inside a `Job`.
/// Splits `command` on whitespace with double quotes, no shell.
pub fn run(folder: &Path, command: &str, env: &[(&str, &str)], line: impl FnMut(Line) + Send)
    -> std::io::Result<std::process::ExitStatus>;
```

- Store format: RON (`ron` is already a dependency) with a
  `BTreeMap<PathBuf, GameConfig>`; small and hand-editable. Later plans append fields
  (`#[serde(default)]`).
- `run` pipes stdout and stderr, reads both on two threads into one channel and calls
  `line` on the calling thread until both pipes close, then waits. It removes
  `CARGO_MANIFEST_DIR` and `BEVY_ASSET_ROOT` from the child's environment (the editor's
  own values must not leak).
- A job using `run` sends its lines to `Output` through the job's channel (see how
  `Job`/`Progress` in `jobs.rs` report back); `Output.title` is the command text. A new
  command clears the old lines.

### UI

- **Menu**: new top-level menu "Game" between "Map" and "Add": "Game Settings…",
  "Output", and a checkable "Live Save". Later plans add entries here (Refresh
  Components, Build, …).
- **Game Settings window**: `windows::Kind::GameSettings`, a dialog-sized tool window
  (520, 260). A `grid` with rows: "game folder" (readout + "Choose…" button using
  `rfd::FileDialog::pick_folder` on a thread like `export_dialog` in `export.rs`),
  "build command" (`theme::text_field`), "program" (text field + "Detect").
  "Detect" reads `<folder>/Cargo.toml`, takes `[package] name` and fills
  `target/debug/<name>` (append `.exe` on Windows). Footer: `theme::primary_button`
  "Save". An entry of a later plan that needs the config and finds none opens this
  window instead of failing.
- **Output window**: `windows::Kind::Output`, title "Output", name `mge-output`, size
  (760, 420), not a dialog, does not block. Content: a header row (the command as
  `theme` weak text, `theme::icon_button` trash = clear, a `theme::text_field` filter),
  then `theme::rows(ui, count, |ui, index| ..)` (virtualised) with monospace lines;
  stderr lines in `theme::WARN`, lines containing "error" in `theme::DANGER`. Right
  click → `theme::copy_item`. Opens automatically when a command fails.

## Game changes (`/code/max-incremental`)

- `Cargo.toml`: add a dev feature:

  ```toml
  [features]
  default = ["dev"]
  dev = ["bevy/file_watcher"]
  ```
  (Release builds use `--no-default-features`; plan 14 relies on this.)
- `src/main.rs`: replace `project_folder()` and the `WORLD` / `MAP` constants with
  `Launch::from_env()` as shown above; keep the old fallbacks.
- Make `place_player` safe to run more than once (despawn the old player or move it).

## Steps

1. Runtime `launch.rs` + tests. Game uses it. Manual check: `MGE_MAP=other cargo run`.
2. `file_watcher` in the game; verify that saving in the editor updates the running game.
   Fix `MapReady` on respawn if needed, with a test.
3. Live save: setting, system, status bar icon.
4. `game_config.rs`: `GameConfig`, `GameConfigs` read/write, `run` + tests.
5. "Game" menu, Game Settings window, Output window. Until plan 02 exists, check `run`
   with a temporary menu entry that runs the build command.

## Tests

- `launch.rs`: `launch_reads_the_variables`, `launch_is_empty_without_variables`
  (through a private `from_vars(impl Fn(&str) -> Option<String>)` that `from_env` wraps,
  so tests do not touch the real environment).
- `game_config.rs`: `game_configs_survive_a_round_trip`, `detect_finds_the_binary_name`,
  `a_missing_config_is_none`, `quoted_arguments_stay_together`; Unix only with
  `sh -c "echo hi; echo err 1>&2; exit 3"`: `lines_arrive_with_their_stream`,
  `the_exit_code_is_reported`.
- settings: `live_save_is_off_by_default`, `old_settings_load_without_live_save`.
- Runtime `tests/spawn.rs`: `a_reloaded_map_reports_ready_again`.
- Add both new windows to the id tests in `ui/mod.rs`.

## Done when

- The game started with `cargo run` shows the map named in `MGE_MAP`.
- With live save on, moving an entity in the editor moves it in the running game within
  about a second, and the player is placed again after the reload.
- The game folder can be set in Game Settings and survives an editor restart.
- A failing build command run by the editor shows its error lines in the Output window.

## Later

A play button (F5) that builds and starts the game on the open map, stops it, and
streams its output into the Output window. It would add: a long-running child process
(`process_group(0)` on Unix, kill the group on stop, never `cargo run` as the run
command because killing it leaves the game alive), reader threads that keep draining
both pipes, `MGE_PROJECT`/`MGE_WORLD`/`MGE_MAP` set from the open project, and live
save tied to "a game is running" instead of a setting. Nothing in the other plans
depends on it; F5 / Shift+F5 stay free for it.

## Pitfalls

- A full pipe blocks the child: `run` must drain both pipes until they close.
- Never call `run` on the UI thread.
- Saving while a save is still running: use the existing `editor.save()` which settles
  that; do not call `save_now()`.
- Live save writes half-finished states (an entity mid-edit). That is the point; the
  undo history is not affected by saving.
- A reload respawns all entities of the map. Game state stored on map entities is lost;
  that is accepted for development. Do not try to preserve it.
- The file watcher reacts to every file the editor writes; a save that rewrites
  unchanged documents causes needless respawns. Check that the save only writes dirty
  documents (`save::Unit`); if it rewrites everything, fix that here.
