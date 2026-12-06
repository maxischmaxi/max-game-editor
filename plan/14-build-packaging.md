# 14 – Build and packaging

## Goal

One action in the editor ("Game > Build…", Ctrl+B) turns project + game crate into a
folder (and zip) a player can start: release binary, exported data, icon, no console
window, no development files. Targets: Linux x86_64 and Windows x86_64, both built
from the Linux development machine.

## Scope

- Runtime: a shipped game finds its data next to the executable (`data/` folder) without
  arguments; window icon; panic log file.
- Editor: build window, build job (export + cargo + assemble + zip), build settings per
  project.
- Game crate: release profile, `dev` feature removed from release, exe icon.

Not in scope: Steam upload (plan 15), web (plan 24), macOS, installers, code signing,
auto-update, asset archives/encryption (loose files are fine and patch better on Steam).

## Current state

- `crates/mge_editor/src/export.rs`: `Snapshot::of(project).run(target, progress)`
  writes binary documents + referenced raw files into a folder the user picks
  (button at `crates/mge_editor/src/ui/mod.rs:1072`). It runs as a `Job`.
- The game (`/code/max-incremental/src/main.rs`) mounts the *project* folder and loads
  RON; nothing loads an export in a real game yet. Plan 01 introduced
  `mge_runtime::launch::Launch` (env `MGE_PROJECT`, `MGE_WORLD`, `MGE_MAP`).
- Plan 01 stores `GameConfig { folder, build, program }` per project and provides
  `game_config::run` (command with captured lines) and the Output window.
- The workspace release profile already has `lto = "thin"`, `codegen-units = 1`; the
  game crate has its own `Cargo.toml` and needs the same.

## Decisions

1. **Layout of a build** (identical on both platforms):

   ```
   <game>-<target>/
     <game>[.exe]
     data/                 exported project (binary documents + raw files)
       <name>.world        the world document
       ...
     licenses.txt          optional, see step 8
   ```

   Loose files, no archive: simplest, Steam diffs per file, modders can look.
2. **The runtime decides where data is**, in this order (`Launch::detect`):
   env `MGE_PROJECT` (development) → `data/` next to the executable → error
   screen. No `assets/` folder, no `BEVY_ASSET_ROOT`.
3. **Windows builds use `cargo xwin`** (`cargo-xwin` 0.24, target
   `x86_64-pc-windows-msvc`). MSVC, not GNU: the Steamworks SDK (plan 15) ships MSVC
   import libraries. The editor only *runs* the commands; installing the tools is the
   user's job, the build window checks and says what is missing.
4. **Linux builds are plain `cargo build --release`** on the host. A note in the window
   says that an Arch-built binary needs a recent glibc; for Steam, plan 15 builds inside
   the Steam Runtime container. The build settings therefore allow a free
   **command prefix** per target (e.g. a `podman run …` wrapper) instead of us
   hard-coding containers.
5. **Commands are data, not code**: each target is a row
   `{ name, build command, binary path, enabled }` with good defaults, editable. The
   editor must never need a release to support another toolchain.
6. Build output goes to `<game crate>/dist/<name>-<target>/`; the zip next to it. `dist`
   must be in the game's `.gitignore` (the window offers to add it).

## Runtime

### `crates/mge_runtime/src/launch.rs` (extend plan 01)

```rust
pub struct Launch {
    /// Folder that holds the world document.
    pub project: PathBuf,
    /// World file name inside it; found by suffix when `None`.
    pub world: Option<String>,
    pub map: Option<String>,
    /// True when the data is an export (binary documents).
    pub shipped: bool,
}

impl Launch {
    /// Environment first, then `data/` next to the executable.
    pub fn detect() -> Result<Self, LaunchError>;
    /// `project://<world file>`.
    pub fn world_path(&self) -> String;
}

/// Registers the asset source and inserts `Launch`. Must be added before `DefaultPlugins`.
pub struct LaunchPlugin;
```

- `detect`: `std::env::current_exe()?.parent()/data`; accept it when it contains exactly
  one world document (binary suffix – use the constants in
  `crates/mge_runtime/src/paths.rs`, do not write the suffix as a literal). More than
  one or none → `LaunchError::NoData { looked_in }`.
- `LaunchPlugin::build`: `app.register_asset_source("project",
  AssetSourceBuilder::platform_default(&folder, None))` – the same call the game makes
  by hand today; then the game's `main` shrinks to
  `App::new().add_plugins(LaunchPlugin).add_plugins(DefaultPlugins…)`.
- When `detect` fails the plugin does **not** panic: it stores the error, and a startup
  system spawns a camera + centred text ("game data not found: <path>") so a broken
  install is visible instead of a silently closing window. With runtime feature `ui`
  off, log and exit with code 2.
- Watching for changes is only enabled when not `shipped` (file watcher is a dev
  feature anyway).

### Window icon and title: `crates/mge_runtime/src/window.rs` (new)

```rust
/// Sets the window icon from an image in the project (`icon.png`, RGBA, square).
pub struct WindowIconPlugin { pub path: &'static str }   // default "project://icon.png"
```

Bevy 0.20 has no icon field on `Window`. Load the image through the asset server; when
loaded, convert to RGBA8 and call winit's `set_window_icon` through
`bevy::winit::WINIT_WINDOWS` (thread-local; `WINIT_WINDOWS.with_borrow(|w| w.get_window(entity))`).
Read `bevy_winit-0.20.1/src/lib.rs` for the exact access path first – it changed in
0.17 and again later. Needs the system to run on the main thread
(`NonSendMarker` parameter). No-op on wasm.

### Panic log

`pub fn install_panic_log(game: &str)`: a panic hook that appends the message, location
and backtrace to `<data dir>/crash.log` (same directory rules as plan 10, via
`directories`), then calls the previous hook. Without it a Windows build with the
console hidden dies silently. Lives in `mge_save` if plan 10 is done (it owns the data
dir), otherwise in `launch.rs` with `std::env::temp_dir()`.

## Game crate changes (documented in the plan output and done for max-incremental)

```toml
[features]
dev = ["bevy/file_watcher", "bevy/dynamic_linking"]   # never in a build

[profile.release]
lto = "thin"
codegen-units = 1
strip = true
# opt-level stays 3; do not set panic = "abort" (the panic log needs unwinding)

[build-dependencies]
winresource = "0.1"
```

`src/main.rs` first line: `#![cfg_attr(not(feature = "dev"), windows_subsystem = "windows")]`.

`build.rs`:

```rust
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icon.ico");
        // cross compiling: winresource needs a resource compiler, see pitfalls
        if let Err(error) = res.compile() { println!("cargo:warning=no exe icon: {error}"); }
    }
}
```

The build must **not fail** when the icon step fails (warning only).

## Editor

### Settings: extend `GameConfig` (plan 01 file `crates/mge_editor/src/game_config.rs`)

```rust
pub struct BuildConfig {
    /// Shown name and file name of the executable; defaults to the cargo package name.
    pub name: String,
    pub version: String,                 // default "0.1.0", written to data/version.txt
    pub targets: Vec<BuildTarget>,
    pub zip: bool,                       // default true
    /// Folder for builds, relative to the game crate. Default "dist".
    pub output: String,
}

pub struct BuildTarget {
    pub name: String,                    // "linux", "windows"
    pub enabled: bool,
    /// Run in the game crate folder.
    pub command: String,
    /// Built executable, relative to the game crate.
    pub binary: String,
}
```

Defaults (name = cargo package `max-incremental`):

| name | command | binary |
|---|---|---|
| linux | `cargo build --release` | `target/release/max-incremental` |
| windows | `cargo xwin build --release --target x86_64-pc-windows-msvc` | `target/x86_64-pc-windows-msvc/release/max-incremental.exe` |

Stored in the same RON file as `GameConfig`, `#[serde(default)]` everywhere.
Commands run through plan 01's `game_config::run` (split on whitespace, double quotes;
no shell).

### `crates/mge_editor/src/build.rs` (new)

```rust
pub enum Stage { Export, Compile, Assemble, Zip }
pub struct BuildReport { pub target: String, pub folder: PathBuf, pub zip: Option<PathBuf>, pub bytes: u64, pub warnings: Vec<String> }

/// Everything a build needs, copied so a thread can work.
pub struct BuildPlan { snapshot: export::Snapshot, crate_folder: PathBuf, config: BuildConfig }
impl BuildPlan {
    pub fn run(self, progress: &Progress, log: &Sender<String>) -> Result<Vec<BuildReport>>;
}
```

Steps per build (one `Job`, like `export::Running`; read that struct and copy its
shape, including how the result reaches the status line):

1. **Save check**: unsaved documents → the build button first saves (same call the Save
   action uses); a failed save aborts.
2. **Export once** into `<output>/.data` (delete the folder first; refuse when the path
   is outside the game crate or equals the project folder – reuse `same_file`).
   `ExportReport.missing` non-empty → warnings in the report, build continues.
3. Per enabled target: run the command (stdout/stderr lines → the Output window of
   plan 01 with a `[build windows]` prefix; non-zero exit → that target fails, others
   continue).
4. **Assemble**: delete and recreate `<output>/<name>-<target>/`; copy the binary
   (keep the executable bit on Linux: `fs::copy` keeps permissions); copy `.data` to
   `data/` (hard links are not worth the trouble; plain copy); write
   `data/version.txt`; copy extra files listed by later plans (plan 15 adds the Steam
   library through `BuildTarget`-independent `extra: Vec<(String, String)>` – add the
   field now, empty).
5. **Zip** (if enabled): `<name>-<target>-<version>.zip` with `miniz_oxide` (already a
   workspace dependency) – write a minimal zip writer (local headers + central
   directory, deflate, unix mode 0o755 for the binary in the external attributes) in
   `crates/mge_editor/src/zip.rs`, ~150 lines; do not add the `zip` crate just for this.
   Zip64 is not needed below 4 GB; return an error above.
6. Report: folder size, per target.

`.data` is kept between builds only as scratch; it is always rebuilt.

### Preflight checks (pure functions, shown in the window)

```rust
pub enum Check { Ok(String), Warn(String), Fail(String) }
pub fn preflight(config: &BuildConfig, crate_folder: &Path, project: &Project) -> Vec<Check>;
```

- game crate folder exists and has `Cargo.toml`;
- per enabled target: first word of the command is on `PATH` (`cargo`), and for
  commands starting with `cargo xwin`: `cargo-xwin` on `PATH`, else
  Fail("install with: cargo install cargo-xwin"); target installed
  (`rustup target list --installed` contains it; when `rustup` is missing → Warn);
- `icon.png` in the project (Warn when missing), `icon.ico` in the game crate (Warn);
- `[features] dev` appears in the command → Fail("builds must not use the dev feature");
- `dist` not in `.gitignore` → Warn with a button "add";
- world has a default map (`WorldDef::default_map`) → Fail when none.

### UI

Menu "Game" (plan 01): add "Build…" (Ctrl+B, `theme::icon::PACKAGE`) and
"Open Build Folder". Window `Kind::Build`, title "Build", 620×520 (conventions §7,
tool window checklist).

```
+----------------------------------------------------------+
| Name [max-incremental      ]   Version [0.1.0   ]        |
| Game crate  /code/max-incremental          [change]      |   (from Game Settings)
|----------------------------------------------------------|
| Targets                                                  |
| [x] linux    cargo build --release                  [..] |
| [x] windows  cargo xwin build --release --target …  [..] |
| [+ target]                                               |
|----------------------------------------------------------|
| Checks                                                   |
|  ✓ cargo found                                           |
|  ! icon.ico missing – the exe has no icon                |
|  ✗ cargo-xwin not installed  (cargo install cargo-xwin)  |
|----------------------------------------------------------|
| [x] zip        Output  dist/                             |
|                              [Open folder]   [ Build ]   |
+----------------------------------------------------------+
```

- Rows use `theme::row`/`theme::text_field`; the `[..]` button expands a target to edit
  command and binary path (`theme::text_field`, full width) plus a trash button.
- Checks: `theme::icon::CHECK` in `theme::OK` colour, `WARNING` in `theme::WARN`,
  `X` in `theme::ERROR` (use the theme's existing status colours; do not add colours).
  Recomputed when the window opens and when a field changes, not every frame
  (they spawn processes): cache in the window state, button "recheck".
- "Build" is `theme::primary_button`, disabled with a tooltip while a Fail exists or a
  build runs. While building: a progress row (stage text + `theme::progress`) and
  "Cancel" (kills the running command: start it with `process_group(0)` on Unix and
  kill the group, `taskkill /T /F` on Windows – extend `game_config::run` with a cancel
  flag for this).
- When done: status line "built linux (212 MB), windows (198 MB)" and the report rows in
  the window with "Open folder" per target. Failures use the status error words
  (conventions §6) and open the Output window.

## Steps

1. Runtime `Launch::detect` + `LaunchPlugin` + error screen; change the game to use it.
   Test by exporting by hand into `target/release/data` and starting the binary.
2. Game crate: profile, `windows_subsystem`, `build.rs`, `icon.ico`/`icon.png`.
3. `WindowIconPlugin`, `install_panic_log`.
4. `BuildConfig` + persistence + defaults from `Cargo.toml` (package name: parse the
   `[package] name` line with a small function; no toml dependency).
5. `preflight` + tests. 6. `zip.rs` + tests.
7. `build.rs` job: export → compile → assemble → zip, output to the Output window.
8. Build window + menu + shortcut.
9. `licenses.txt`: optional preflight Warn "no licenses.txt"; document
   `cargo about generate` as the way to create it; copied when present in the game
   crate. Do not automate.
10. Build both targets, start the Linux build from a file manager (not a terminal) and
    the Windows build under Proton/Wine or a Windows machine.

## Tests

- runtime `launch`: `the_environment_wins`, `data_next_to_the_executable_is_found`
  (pass the exe dir as a parameter to a pure inner function), `two_worlds_are_an_error`,
  `a_missing_folder_is_an_error`.
- editor `build`: `defaults_come_from_the_package_name`, `the_dev_feature_fails_the_check`,
  `a_missing_tool_fails_the_check` (inject the PATH lookup as a closure),
  `commands_split_like_play_commands`, `assembling_copies_binary_and_data` (temp dirs,
  fake binary file), `the_output_must_be_inside_the_crate`,
  `a_failed_target_does_not_stop_the_others`.
- `zip`: `a_written_archive_reads_back` (own tiny reader in the test or shell `unzip -t`
  when available), `executables_keep_their_mode`, `names_use_forward_slashes`.
- config: `old_play_files_still_load` (a file without build fields).

## Done when

- Ctrl+B → Build produces `dist/max-incremental-linux/` and `…-windows/` plus zips.
- The Linux folder, moved somewhere else, starts by double click and shows the default
  map; no project folder, no env vars, no terminal.
- The Windows exe has an icon, opens no console, and the window has the icon.
- Deleting `data/` shows the "game data not found" screen instead of crashing.

## Pitfalls

- `winresource` needs `rc.exe` or `llvm-rc`/`windres` when cross compiling; with
  cargo-xwin, `llvm-rc` from the `llvm` package usually works when `RC` is unset –
  verify, and keep the warning-only fallback.
- `strip = true` removes symbols: the panic log then has addresses only. Acceptable;
  mention `strip = "debuginfo"` as the alternative.
- `current_exe()` resolves symlinks on Linux; Steam starts the real file, fine.
- Never copy `game.schema.ron`, `.git`, or editor config into `data/`: the export
  already copies only referenced files – do not "helpfully" add a recursive copy.
- The first release build takes many minutes; the progress row must show the cargo
  output's last line so it does not look frozen.
- File names in `data/` are case-sensitive on Linux and not on Windows; the export
  already reports `missing`. Treat a non-empty `missing` as a visible warning, since a
  path that works on Windows by accident fails on Linux.
