# 24 – Web target (wasm)

## Goal

The game runs in a browser (itch.io HTML5 upload, own site): a build target "web" that
produces a folder with `index.html`, wasm, JS glue and data, with saves in browser
storage and graceful degradation of unsupported graphics features.

## Scope

- `mge_runtime`, `mge_save`, `mge_num` compile for `wasm32-unknown-unknown`.
- Asset loading over HTTP from an export, with a manifest.
- Save backend for the browser.
- Build target in the build window (plan 14) + a local test server command.
- A capability report: which runtime features are off on the web.

Not in scope: the editor in the browser, WebGPU as the default, threads
(`SharedArrayBuffer`), mobile browser tuning, streaming/partial downloads, PWA/offline
install, Steam features.

## Current state

- No wasm mention anywhere in `crates/` (grep `wasm`, `target_arch` → nothing).
- The runtime uses the file system directly in places: `GraphicsSettings::load_or_default`
  / `save`, plan 10's save files, plan 14's `Launch::detect` (`current_exe`), panic log.
- Features that do not exist on WebGL2: compute shaders, storage buffers in some
  paths, depth of field (`DofSettings`), SSAO, auto exposure, depth texture reads in
  forward materials with MSAA (water plan 21, decals plan 22), possibly the GPU paths
  of LOD crossfade/impostors (verify).
- Plans 12 (audio via seedling/cpal) and 13 (CPU particles) were chosen with the web
  in mind.

## Decisions

1. **WebGL2 is the target** (Bevy's default `webgl2` feature): works in every current
   browser. WebGPU can be tried later by flipping a feature; nothing here depends on
   it.
2. **Data is fetched over HTTP from `data/` next to `index.html`** through Bevy's
   `HttpWasmAssetReader`; because HTTP has no directory listing, the export writes
   `data/manifest.txt` and every "list a folder" code path uses it on wasm.
3. **Saves go to `localStorage`** (one key per slot, same JSON document as on disk),
   through a small storage trait in `mge_save`. IndexedDB is unnecessary below a few
   hundred KB.
4. **One code base, `cfg(target_arch = "wasm32")` only inside small platform
   modules** (`platform.rs` in each crate): storage, time, launch. No `cfg` scattered
   through gameplay systems.
5. Build with `cargo build --target wasm32-unknown-unknown` + `wasm-bindgen` CLI +
   optional `wasm-opt`; no trunk (one tool less, and the build window already runs
   commands).

## Work by crate

### `mge_num`
Pure math; must simply compile. Add to CI commands:
`cargo check -p mge_num --target wasm32-unknown-unknown`.

### `mge_save` – `platform.rs`

```rust
pub trait Storage: Send + Sync + 'static {
    fn read(&self, slot: &str) -> Result<Option<String>, SaveError>;
    /// Must be atomic: after a crash either the old or the new content is there.
    fn write(&self, slot: &str, content: &str) -> Result<(), SaveError>;
    fn backups(&self, slot: &str) -> Vec<String>;
    fn delete(&self, slot: &str) -> Result<(), SaveError>;
    fn describe(&self) -> String;       // folder path or "browser storage"
}
```

- Native: the existing file code moves behind `FileStorage`.
- Web: `LocalStorage` using `web-sys` (`window().local_storage()`), keys
  `<game>/<slot>` and `<game>/<slot>.bak1`; write = copy current to `.bak1`, then set.
  `QuotaExceededError` → `SaveError::Full`. `web-sys` features: `Window`, `Storage`.
- Time: `SystemTime::now()` panics on wasm → `web-time` crate (drop-in `SystemTime`,
  `Instant`) used through one function `platform::unix_now()`. Plan 11's clock uses it.
- Save on exit: browsers give no reliable exit event → on wasm autosave interval
  defaults to 10 s and a save is forced on `visibilitychange` → hidden (register a JS
  closure with `web-sys`; set a flag the next frame reads).
- "Open Save Folder" has no meaning; the game may offer **export/import save as text**
  (base64 of the JSON) – add `Saves::export_text()` / `import_text(&str)` on all
  platforms; on the web it is the only backup players have.

### `mge_runtime`

- `Cargo.toml`: target-specific Bevy features – add `webgl2` for
  `cfg(target_arch = "wasm32")`:

  ```toml
  [target.'cfg(target_arch = "wasm32")'.dependencies]
  bevy = { workspace = true, features = ["webgl2"] }
  ```

  Check which currently enabled features do not build on wasm (`file_watcher` is
  editor/dev only – good; `multi_threaded` must not be forced).
- `launch.rs`: on wasm `Launch::detect` returns `project = "data"`, `shipped = true`;
  `LaunchPlugin` registers the source with
  `AssetSourceBuilder::new(|| Box::new(HttpWasmAssetReader::new("data")))` (verify the
  constructor and module path in `bevy_asset-0.20.1/src/io/wasm.rs`) and sets
  `AssetPlugin { meta_check: AssetMetaCheck::Never, .. }` – document that the game must
  pass this in its `DefaultPlugins.set(..)`; offer `LaunchPlugin::asset_plugin()`
  returning the configured `AssetPlugin` for both platforms.
  World file name: read from `data/manifest.txt` (first line `world <file>`).
- Manifest: every place that scans a directory at run time must work from the
  manifest. Find them: `grep -rn "read_dir\|read_directory" crates/mge_runtime` –
  expected: finding the world file (plan 14), text languages (plan 17), possibly
  terrain tiles. Provide `pub struct Manifest { pub world: String, pub files:
  BTreeSet<String> }` loaded first (asset loader), with `exists(path)`, `list(prefix)`.
  Native shipped builds use it too (one code path), development runs from the project folder do not need it.
- Settings files: `GraphicsSettings::load_or_default(path)`/`save`, `AudioSettings`,
  `Bindings` (plans 12, 16) use `std::fs` → route through a tiny
  `platform::read_text(name) / write_text(name, text)`: native = file in the data dir,
  web = `localStorage` key `<game>/settings/<name>`.
- Graphics capability gate – `crates/mge_runtime/src/graphics.rs`:

  ```rust
  /// What this platform cannot do; the settings UI hides these options.
  pub struct Capabilities { pub depth_of_field: bool, pub ssao: bool, pub depth_reads: bool,
                            pub msaa: bool, pub auto_exposure: bool, pub shadows_filtering_high: bool }
  impl Capabilities { pub fn detect() -> Self; }   // cfg-based, all true on native
  ```

  `GraphicsSettings::apply` clamps settings to capabilities (DoF off, SSAO off, water
  depth effects off → plan 21's fallback def, decals hidden → plan 22) and a new
  preset `GraphicsPreset::Web` (medium shadows, no MSAA → FXAA, bloom on) is the
  default on wasm. Go through every field of `GraphicsSettings` and every render
  feature the runtime enables (`render.rs`, `dof.rs`, `sky/`, `lod.rs`) and classify:
  works / needs gate. Record the table in this file's "Findings" section when done.
- Shaders: WebGL2 has limits (no texture arrays of some formats, 16 texture units,
  uniform buffer size). Terrain layers (`terrain.wesl`, `surface.wesl`) are the likely
  problem: test the island template first. If the terrain material exceeds limits,
  reduce the layer count on web via a shader def rather than redesigning.
- Physics: Avian with `default-features = false` and without its `parallel` feature on
  wasm; check `avian3d`'s feature list and set target-specific features in the
  runtime's `Cargo.toml`.
- Audio (plan 12): needs a user gesture; show a "click to start" overlay – done by the
  HTML shell below, which starts the wasm only after a click, so audio just works.
- Input: pointer lock for mouse look requires a click; `CursorGrabMode::Locked` works
  after the canvas is focused. Gamepads work through the browser API (gilrs supports
  wasm).
- Time: `Time` works; do not use `std::time::Instant` directly anywhere (grep and
  replace with `bevy::platform::time::Instant`).
- Panic: `console_error_panic_hook`-style output: Bevy's `LogPlugin` already logs
  panics to the console on wasm; the panic log file (plan 14) is native only.

### Game crate

- `Cargo.toml`: `[profile.wasm-release] inherits = "release"`, `opt-level = "s"`,
  `strip = true`; steam feature off; `getrandom`/`uuid` wasm features only if the
  build complains (follow the error message's instructions).
- `web/index.html` (written by the build window on first web build, then owned by the
  game): full-window canvas `#game`, a centred "Play" button and loading bar; on
  click: `import init from './game.js'; await init();`. Shows an error text when
  WebGL2 is missing. Keep it under 60 lines, no framework. The game's `Window` uses
  `canvas: Some("#game".into())`, `fit_canvas_to_parent: true`,
  `prevent_default_event_handling: true`.

## Build integration (plan 14)

New default target row (disabled by default):

| name | command | binary |
|---|---|---|
| web | `cargo build --profile wasm-release --target wasm32-unknown-unknown` | `target/wasm32-unknown-unknown/wasm-release/<name>.wasm` |

`BuildTarget` gains `kind: TargetKind { Native, Web }` (`#[serde(default)]` = Native).
Assemble for `Web`:

1. run `wasm-bindgen --target web --no-typescript --out-dir <folder> --out-name game <binary>`;
2. if `wasm-opt` is on PATH: `wasm-opt -Os -o game_bg.wasm game_bg.wasm` (else Warn
   "install binaryen for smaller builds");
3. copy `web/index.html`; copy `.data` → `data/`; write `data/manifest.txt`
   (`world <file>` + one relative path per line, sorted) – the manifest is written for
   **all** targets;
4. zip the folder with `index.html` at the root (itch.io requirement).

Preflight: `wasm32-unknown-unknown` installed (`rustup target list --installed`),
`wasm-bindgen` on PATH **and** its version equal to the `wasm-bindgen` version in the
game's `Cargo.lock` (parse the lock for `name = "wasm-bindgen"`; mismatch → Fail with
the exact `cargo install wasm-bindgen-cli --version <v>` text), total data size > 200 MB
→ Warn (itch.io limits), single file > 50 MB → Warn.

"Game" menu: "Run Web Build" – serves the web build folder on `127.0.0.1:<free port>`
with a ~100-line static file server in `crates/mge_editor/src/serve.rs`
(`std::net::TcpListener`, GET only, correct `Content-Type` for `.html`, `.js`,
`.wasm` → `application/wasm`, everything else `application/octet-stream`; refuse paths
with `..`), and puts the URL into the status line and clipboard. It does **not** open a
browser itself. The server stops when the editor closes or the menu item is used again.

## Steps

1. `cargo check --target wasm32-unknown-unknown` for `mge_num`, `mge_format`,
   `mge_save`, then `mge_runtime`; fix compile errors with `platform.rs` modules.
   List every `std::fs`/`std::time`/`std::process` use in these crates first.
2. Storage trait + `LocalStorage` + `unix_now` + text export/import.
3. Manifest in the export; runtime reads through it.
4. `LaunchPlugin` on wasm + HTTP source; minimal game shows a map in the browser
   (hand-run commands).
5. Capabilities + Web preset; walk through render features; fill "Findings".
6. Build target, wasm-bindgen step, `index.html`, preflight.
7. `serve.rs` + menu item. 8. Audio/input/gamepad checks in the browser.
9. Size pass: check wasm size (expect 20–40 MB before `wasm-opt`, less after and
   gzipped), texture sizes (the export bakes textures – check the baked format
   `TEXTURE_EXTENSION` decodes on wasm; GPU-compressed formats may not be supported in
   WebGL2: if the bake produces BCn, the web target needs an uncompressed or
   ETC2/ASTC-free variant → add an export option `textures: Native | Portable`).

## Tests

- `mge_save`: storage trait tests run against an in-memory `Storage` on all platforms
  (`writes_are_read_back`, `a_backup_exists_after_the_second_write`,
  `export_text_round_trips`, `a_full_store_is_reported`).
- runtime: `the_manifest_lists_files_under_a_prefix`, `the_manifest_names_the_world`,
  `capabilities_clamp_settings`, `the_web_preset_passes_its_own_clamp`.
- editor: `the_manifest_is_sorted_and_relative`, `the_bindgen_version_is_read_from_the_lock`,
  `web_targets_get_an_index_page`, `the_server_refuses_parent_paths`,
  `wasm_is_served_with_its_mime_type`.
- CI/commands: `cargo check --target wasm32-unknown-unknown -p mge_runtime` added to
  the list in conventions §2.
- Manual browser checklist (Firefox and Chromium): loads, map visible, UI clickable,
  audio after click, save survives reload, tab hidden → saved, gamepad, 60 fps on the
  island template.

## Done when

- "Build" with the web target produces a zip that runs when uploaded to itch.io as an
  HTML game, and locally through "Run Web Build".
- Progress survives a page reload; offline progress is credited after closing the tab
  for a while.
- Unsupported graphics options are absent from the game's settings UI instead of
  failing.

## Findings (fill in during step 5)

| feature | web | note |
|---|---|---|
| … | | |

## Pitfalls

- `wasm-bindgen` CLI and crate versions must match exactly; the error otherwise is
  cryptic. The preflight check exists for this.
- Everything is single-threaded: asset decoding and the particle budget cost frame
  time; long synchronous loops (offline simulation, plan 11) must stay within their
  step limit.
- `localStorage` is per origin: itch.io serves games from a shared CDN origin per
  game page – fine – but a local file:// open shares nothing; always test through the
  local server.
- Browsers throttle hidden tabs (timers stop): an idle game earns nothing in a
  background tab unless offline progress is applied on `visibilitychange` → visible.
  Treat becoming visible after > `minimum` seconds like a load: plan 11's elapsed logic
  with the hidden timestamp.
- Case-sensitive URLs: the same asset path with different case works on Windows native
  and 404s on the web.
- Do not `std::process::exit` on wasm; "Quit" buttons are hidden
  (`cfg!(target_arch = "wasm32")` → interface value `can_quit`).
