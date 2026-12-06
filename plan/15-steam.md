# 15 – Steam

## Goal

The game can be shipped on Steam: starts through Steam, unlocks achievements, syncs
saves with Steam Cloud, shows the overlay, and a build can be uploaded with one action.

## Scope

- New crate `crates/mge_steam`: a thin plugin over the `steamworks` crate with our own
  API (achievements, stats, rich presence, language, server time).
- Build integration (plan 14): ship the Steam library, build Linux inside the Steam
  Runtime container, write the upload scripts.
- Save integration (plan 10/11): cloud-friendly location, Steam time for offline
  progress.

Not in scope: leaderboards, workshop, inventory/microtransactions, multiplayer,
Steam Input (plan 16 uses plain gamepad input), DRM wrapping, store page assets.

## Current state

Nothing. `bevy_steamworks` 0.17.0 only supports Bevy 0.19, so it is not usable;
`steamworks` 0.13.1 (Steamworks SDK 1.64) is engine independent.

## Decisions

1. **Use `steamworks` directly** with our ~150-line plugin. No dependency on a Bevy
   wrapper that lags behind.
2. **Steam is optional at run time**: without Steam running (or outside Steam) the game
   still starts; every API call becomes a no-op. A cargo feature `steam` in the game
   decides whether the crate is linked at all (the itch/DRM-free build has it off).
3. **Steam Auto-Cloud, not the Remote Storage API**: configured on the Steamworks site,
   zero code, works with the atomic save files of plan 10. Requires saves under a root
   Steam knows (`LinuxXdgDataHome`, `WinAppDataRoaming`) – plan 10 already saves under
   `ProjectDirs::data_dir`.
4. **Achievements are a data table** (plan 07) `achievements` with columns
   `id` (Steam API name), `condition`… owned by the game; `mge_steam` only offers
   `unlock(id)`. Without Steam the game can still show them in its own UI.
5. Uploads use `steamcmd` scripts generated into the game crate; the editor only runs
   them. Credentials are never stored by the editor.

## Crate `crates/mge_steam`

`Cargo.toml`: `steamworks = "0.13"`, `bevy` (workspace, minimal features), `tracing`.

```rust
pub struct SteamPlugin {
    pub app_id: u32,
    /// Restart through Steam when started directly. Off while developing.
    pub relaunch: bool,
}

/// Present always; `active()` is false when Steam could not be reached.
#[derive(Resource)]
pub struct Steam { client: Option<steamworks::Client>, /* pending stats flag, cache */ }

impl Steam {
    pub fn active(&self) -> bool;
    /// Unlocks once; repeated calls are cheap. Stored at the next flush.
    pub fn unlock(&mut self, achievement: &str);
    pub fn is_unlocked(&self, achievement: &str) -> bool;
    /// Removes all achievements and stats. Development only.
    pub fn reset_all(&mut self);
    pub fn set_stat(&mut self, name: &str, value: i32);
    pub fn set_stat_f32(&mut self, name: &str, value: f32);
    /// Text under the player's name in the friends list ("Prestige 3 – 1.2 Qa gold").
    pub fn set_presence(&mut self, text: &str);
    /// Two letter code from Steam's language ("german" → "de"), None without Steam.
    pub fn language(&self) -> Option<&'static str>;
    /// Unix seconds from Steam's servers, None without Steam.
    pub fn server_time(&self) -> Option<u64>;
    pub fn user_name(&self) -> Option<String>;
    pub fn overlay_active(&self) -> bool;
}

#[derive(Message, Debug, Clone, Copy)] pub struct OverlayToggled { pub open: bool }
```

Implementation notes (read `steamworks-0.13.1/src/` for exact signatures; the calls
named here are from its docs):

- `build`: if `relaunch` and `steamworks::restart_app_if_necessary(AppId(id))` → exit(0).
  `Client::init_app(id)`: `Ok` → store; `Err` → `warn!` once and continue inactive.
  Must run **before** the window/renderer is created so the overlay can hook in: the
  plugin is added before `DefaultPlugins` and initialises in `build`, not in a system.
- A `First` system calls `client.run_callbacks()` every frame.
- `unlock`: `client.user_stats().achievement(name).set()`, mark dirty. A system in
  `Last` calls `user_stats().store_stats()` when dirty, at most once per 5 s
  (Steam rate-limits) and at `AppExit`.
- `set_presence`: `friends().set_rich_presence("steam_display", Some("#status"))` +
  `("text", Some(text))` – requires a rich presence localisation entry `#status`
  = `%text%` on the Steamworks site; documented in the checklist below.
- `language`: `apps().current_game_language()` mapped through a table (english → en,
  german → de, french → fr, spanish/latam → es, schinese → zh-CN, tchinese → zh-TW,
  japanese → ja, koreana → ko, russian → ru, brazilian → pt-BR, polish → pl,
  italian → it, turkish → tr; unknown → None). Used by plan 17 for the default language.
- `server_time`: `utils().get_server_real_time()`.
- Overlay: register the `GameOverlayActivated` callback → write `OverlayToggled`.
  Games should pause input (and a clicker's "hold to click") while open.
- All `Steam` methods return immediately when `client` is `None`.
- The client type is not `Sync` in every version: if the compiler complains, keep it in
  a `NonSend` resource and make `Steam` a `SystemParam` wrapper; game-facing method
  names stay as above.

### Hooks into other plans

- Plan 11: when `Steam::server_time()` is `Some`, the game installs it as `SaveClock.now`
  (one line in the game; `mge_save` does not depend on `mge_steam`). Show in the crate
  docs. This removes the easiest clock cheat for Steam players.
- Plan 10: nothing to change for Auto-Cloud. Add to the save crate docs: because
  the cloud may deliver an *older* file from another machine, on load prefer the file
  with the larger `play_time` when both a local backup and the main slot parse
  – only if that logic does not exist yet; otherwise leave plan 10 untouched.
- Plan 08: `OverlayToggled { open: true }` → the game sets `UiBlocksGame` (docs only).

## Build integration (extends plan 14)

1. **Library next to the executable**: `steamworks-sys` builds against the SDK
   redistributable it bundles; the shared library must ship beside the binary:
   `libsteam_api.so` (Linux), `steam_api64.dll` (Windows). After a build they are in
   `target/<…>/build/steamworks-sys-*/out/` – locate by file name search under the
   target's `target` folder and copy (plan 14's `extra` list is filled automatically
   when the game's `Cargo.toml` mentions `mge_steam`; search result missing → Fail).
   Linux: the binary needs to find the library in its own folder → add to the game's
   `.cargo/config.toml`:
   `[target.x86_64-unknown-linux-gnu] rustflags = ["-C", "link-arg=-Wl,-rpath,$ORIGIN"]`.
2. **`steam_appid.txt`** (contains the app id) is needed next to the binary to start
   *outside* Steam during development. The editor writes it into the game folder
   (plan 01's `GameConfig.folder`, where `cargo run` starts the binary) when Game Settings
   has a Steam app id, and the build step **must not**
   copy it into `dist` (preflight Fail when found in a build folder).
3. **Linux in the Steam Runtime**: a binary built on Arch links a glibc newer than many
   players have. Default Linux command for projects with Steam enabled:

   ```
   podman run --rm -v <crate>:/work -v <editor repo>:<editor repo> -v cargo-home:/root/.cargo \
     -w /work registry.gitlab.steamos.cloud/steamrt/sniper/sdk \
     cargo build --release --features steam
   ```

   Written by "Game > Build…" as a script `tools/build-linux-steam.sh` in the game crate
   (so it is visible and editable), and the target's command becomes
   `sh tools/build-linux-steam.sh`. The container needs rustup inside: the script
   installs it on first run into the mounted cargo volume. Use `sniper` (Steam Runtime
   3) unless the Steamworks docs at implementation time recommend a newer one; the
   path dependency on `mge_runtime` requires the editor repo to be mounted at the same
   absolute path. Preflight: `podman` or `docker` on PATH (Fail otherwise, with the
   alternative: "disable Steam for this target").
4. **Upload**: the build window gets a section "Steam" when the game uses `mge_steam`:
   fields app id, depot id Linux, depot id Windows, branch (default `beta`, never
   default to the public branch), Steam user name. Button "Write upload scripts"
   creates in `<crate>/steam/`:
   - `app_build.vdf`:

     ```
     "AppBuild"
     {
       "AppID" "<app>"
       "Desc" "<name> <version>"
       "ContentRoot" "../dist/"
       "BuildOutput" "output/"
       "SetLive" "<branch>"
       "Depots"
       {
         "<linux depot>" { "FileMapping" { "LocalPath" "<name>-linux/*" "DepotPath" "." "recursive" "1" } }
         "<windows depot>" { "FileMapping" { "LocalPath" "<name>-windows/*" "DepotPath" "." "recursive" "1" } }
       }
     }
     ```
   - `upload.sh`: `steamcmd +login "<user>" +run_app_build "$(pwd)/app_build.vdf" +quit`.

   Button "Upload" runs `upload.sh` **in a terminal the user sees** is not possible from
   the editor (Steam Guard prompt needs stdin) → the button only reveals the script in
   the file manager and copies its path; the status line says "run steam/upload.sh in a
   terminal". Do not try to pipe passwords.
   `steam/output/` goes into `.gitignore`.

## Editor UI

- Game Settings (plan 01): field "Steam app id" (0 = none; 480 is Valve's test app and
  fine for trying things out).
- Build window (plan 14): the Steam section above, visible only when the game crate
  depends on `mge_steam`; preflight rows for the library, container tool,
  `steam_appid.txt`.
- No achievement editor: achievements are rows of the game's `achievements` table
  (plan 07). Add a starter row type to the docs:
  `struct Achievement { id: String, name: String, description: String, hidden: bool }`.

## Steamworks site checklist (write into `mge_steam`'s crate docs)

1. Create depots (Linux, Windows), a launch option per OS with the executable name.
2. Achievements: API names identical to the table's `id` column.
3. Cloud: enable Auto-Cloud; root `WinAppDataRoaming` path `<organisation>/<game>/data`
   pattern `*.json`; root override for Linux `LinuxXdgDataHome` path `<game>` –
   compare with what `directories::ProjectDirs` really produces on both systems
   (print `Saves::folder()` on each) before saving the settings; quota 10 MB, 20 files.
4. Rich presence localisation: token `#status` = `%text%`.
5. Supported languages match plan 17's tables.

## Steps

1. Crate + plugin + inactive mode; run with app id 480 and Steam open: overlay
   (Shift+Tab) appears, `user_name` logs.
2. Achievements + stats + flush throttle. 3. Presence, language, server time, overlay
   message.
4. Game: `steam` feature, `achievements` table, unlock on conditions, clock hook.
5. Library copy + rpath + `steam_appid.txt` handling in play and build.
6. Container build script; build and run on a Steam Deck or a clean distro container.
7. Upload scripts + build window section.
8. Upload to a `beta` branch of the real app; install through Steam on both systems;
   verify cloud sync between two machines.

## Tests

- `mge_steam` (no Steam needed): `without_steam_every_call_is_a_no_op`,
  `languages_map_to_codes`, `stats_are_not_flushed_more_often_than_allowed` (pure
  throttle function with injected time), `unlocking_twice_marks_dirty_once`.
- editor: `the_vdf_lists_enabled_targets_only`, `the_app_id_file_never_enters_a_build`,
  `the_steam_library_is_found_in_the_target_folder` (fake tree in a temp dir).
- Everything touching the real client is a manual checklist (step 1, 6, 8).

## Done when

- Started from Steam the overlay works and an achievement pops.
- Started without Steam (feature on) the game runs and logs one warning.
- The Linux build from the container starts on a machine with an older glibc.
- Saves appear on a second machine after playing on the first.

## Pitfalls

- `Client::init_app` after the window exists → overlay missing on some drivers.
- Forgetting `run_callbacks` → achievements never store, callbacks never fire.
- `relaunch: true` while developing restarts the game through Steam and loses the
  `MGE_*` env vars: the game sets `relaunch: !cfg!(feature = "dev")`.
- Shipping `steam_appid.txt` lets the game run without ownership checks.
- Auto-Cloud syncs *files matching the pattern*: `.tmp` and `.bak` files from plan 10
  must not match (`*.json` only, backups are named `.bak1`).
- MSVC target required for Windows (plan 14 decision 3); the GNU target fails to link
  `steam_api64`.
