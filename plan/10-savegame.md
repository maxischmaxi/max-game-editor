# 10 – Savegame (`mge_save`)

## Goal

A game stores and restores its progress safely: no corrupted saves after a crash, old
saves keep loading after updates, autosave, several slots, and a place on disk that
Steam Cloud can sync. The game decides *what* is saved; the crate does everything else.

## Scope

- New crate `crates/mge_save` (Bevy plugin): file format, atomic writes, backups,
  versioning and migrations, slots, autosave, save-on-exit, export/import as text.
- Helpers to save state of map entities by their stable `EntityId`.

Not in scope: saving the whole ECS world by reflection, cloud APIs (plan 15 only points
Steam at the folder), encryption/anti-cheat, web storage (plan 24 adds the wasm backend
behind the same API).

## Current state

Nothing exists. Useful base: every map entity has a stable `EntityId`
(`MgeEntity { id }`) and plan 02 adds `MgeIndex` on map roots.
Third-party options were checked: `bevy_save` has no Bevy 0.20 release, `moonshine-save`
saves components by reflection (too implicit for versioned incremental saves).

## Decisions

1. **Explicit state structs with serde**, registered by the game as "sections".
   An incremental save is a handful of resources; explicit data is what makes migration
   and offline progress reliable. Rejected: reflection snapshots of the world.
2. **JSON** on disk (`serde_json`): readable, diffable, and migrations can work on
   `serde_json::Value` without the old Rust types. Optional zlib compression
   (`miniz_oxide`, already in the workspace) for export strings only.
3. **Atomic write + rotation**: write `name.tmp`, `sync_all`, rename over `name.json`,
   keep the previous two files as `.bak1`, `.bak2`. Load falls back to backups.
4. **Location**: `directories::ProjectDirs::data_dir()` (Linux `~/.local/share/<app>`,
   Windows `%APPDATA%\<org>\<app>\data`) – roots Steam Auto-Cloud supports.
5. **Saving runs on a thread**; the snapshot (serialisation to `Value`) happens on the
   main thread in one exclusive system, the disk write off-thread.

## File format

```json
{
  "magic": "mge-save",
  "game": "max-incremental",
  "version": 3,
  "saved_at": 1796560000,
  "play_time": 5231.4,
  "sections": {
    "economy": { "gold": "1.5e42", "generators": { "farm": 12 } },
    "settings": { ... }
  },
  "checksum": "9f2c…"
}
```

- `version`: the game's save version (`SavePlugin::version`), a plain counter.
- `saved_at`: unix seconds (UTC) – used by offline progress (plan 11).
- `checksum`: hex FNV-1a 64 of the compact JSON of `sections`. It detects truncation and
  disk errors, not cheating. A mismatch makes the file "damaged" → try backups.
- Unknown sections are kept on load and written back unchanged (a mod or a newer
  version's data survives a round trip through an older build).

## API

```rust
pub struct SavePlugin {
    /// Folder name and "game" field, e.g. "max-incremental".
    pub game: String,
    /// Organisation for the data folder, may be empty.
    pub organisation: String,
    /// Current save version.
    pub version: u32,
    /// Seconds between autosaves, 0 = off. Default 30.
    pub autosave: f32,
    /// Save when the app exits. Default true.
    pub save_on_exit: bool,
    /// Overrides the folder (tests, portable builds).
    pub folder: Option<PathBuf>,
}

/// A piece of game state that is saved. Usually a `Resource`.
pub trait SaveSection: Serialize + DeserializeOwned + Default + Send + Sync + 'static {
    /// Key inside "sections". Never change it after release.
    const KEY: &'static str;
}

pub trait SaveAppExt {
    /// Saves and restores the resource `T`. On load the resource is replaced;
    /// with no save it is `T::default()`.
    fn save_resource<T: Resource + SaveSection>(&mut self) -> &mut Self;
    /// Upgrades saves of `from` to `from + 1`. Runs on the raw json of all sections.
    fn save_migration(&mut self, from: u32, migrate: fn(&mut serde_json::Map<String, Value>)) -> &mut Self;
}

#[derive(SystemParam)]
pub struct Saves<'w, 's> { .. }
impl Saves<'_, '_> {
    pub fn save(&mut self);                       // current slot, async
    pub fn save_to(&mut self, slot: &str);
    pub fn load(&mut self, slot: &str);           // async; result arrives as SaveLoaded / SaveFailed
    pub fn new_game(&mut self, slot: &str);       // resets all sections to default, sets the slot
    pub fn delete(&mut self, slot: &str);         // also backups
    pub fn slots(&self) -> Vec<SlotInfo>;         // name, saved_at, play_time, version, damaged
    pub fn current(&self) -> Option<&str>;
    pub fn busy(&self) -> bool;
    /// The save as one line of text (base64 of zlib of the json) for sharing.
    pub fn export_text(&mut self) -> String;
    pub fn import_text(&mut self, text: &str) -> Result<(), SaveError>;
}

#[derive(Message, Debug, Clone)] pub struct SaveLoaded { pub slot: String, pub saved_at: u64, pub from_backup: bool, pub migrated_from: Option<u32> }
#[derive(Message, Debug, Clone)] pub struct SaveWritten { pub slot: String }
#[derive(Message, Debug, Clone)] pub struct SaveFailed { pub slot: String, pub error: String }

/// Seconds played in this save, counted by the plugin while `SaveClock` is not paused.
#[derive(Resource, Default)] pub struct PlayTime(pub f64);

#[derive(Debug, thiserror::Error)]
pub enum SaveError { Io(..), Damaged, Newer { found: u32, supported: u32 }, Foreign /* other game */, Format(String) }
```

Slots are file names: `<data dir>/saves/<slot>.json`; slot names are restricted to
`[a-z0-9_-]{1,32}` (reject others with `SaveError::Format`).

### Behaviour

- **Snapshot**: an exclusive system walks registered sections (stored as type-erased
  closures `fn(&World) -> Value` / `fn(&mut World, Value) -> Result<(), String>` created
  in `save_resource`), builds the document, hands the bytes to a thread
  (`std::thread::spawn`, result through an mpsc channel polled in `Update`). Only one
  write at a time; a request during a write sets a `pending` flag and runs after it.
- **Write** (`fn write_atomic(path, bytes) -> io::Result<()>`): create dir; write
  `path.tmp`; `File::sync_all`; if `path` exists: rename `.bak1` → `.bak2`, `path` →
  `.bak1`; rename `.tmp` → `path`; on Unix also `sync_all` the directory.
- **Load**: read `path`; parse; check magic, game, checksum. Failure → try `.bak1`, then
  `.bak2` (`from_backup = true`). `version > current` → `SaveError::Newer` (never load,
  never overwrite: the next save for that slot goes to `<slot>-recovered` – document it).
  `version < current` → run migrations `version..current` in order; a missing migration
  step is an error at startup (`panic!` in `finish()` if the chain has gaps between the
  lowest registered `from` and `version`).
  Then apply each section; a section that fails to deserialise falls back to default and
  is reported in the log, the load still succeeds (`SaveLoaded`) – losing one section is
  better than losing the save. Before applying a migrated save, copy the original file
  to `<slot>.v<old>.json` once.
- **Autosave**: timer on real time (`Time<Real>`), skipped while `busy()` or while
  `SaveClock::paused`. **Save on exit**: on `AppExit` (system in `Last` reading the
  message) write **synchronously** (the thread would be killed).
  Also save when the window loses focus for more than 5 s (players alt-tab and kill).
- **Play time**: `PlayTime` is itself a built-in section (`"play_time"` field at the top
  level).

### Map entity state (optional helper module `entities.rs`, feature `mge`)

For state that belongs to placed entities (a generator placed in the map with a level):

```rust
/// Saved per map entity under its stable id. `C` is a normal component.
fn save_component<C: Component<Mutability = Mutable> + Serialize + DeserializeOwned + Clone>(&mut self, key: &'static str) -> &mut Self;
```

Section layout: `{ "<map name>": { "<entity id>": { .. } } }`. On save: query
`(&MgeEntity, &C)` under each map root (`MapInfo` + name). On load and on every
`MapReady`: look up `MgeIndex` and insert `C` on the matching entities; ids that no
longer exist are kept in memory and written back (the designer may have removed the
entity by mistake; data is not dropped silently). Depends on `mge_runtime` → feature
`mge` so the crate stays usable without it.

## Editor

No editor UI in this plan. One addition for testing: "Game > Open Save Folder" (menu from
plan 01) opens the data dir of the configured game in the file manager
(`opener`-style: `xdg-open` / `explorer` via `Command`). The game name comes from a new
optional field `game_name` in `GameConfig` (plan 01), shown in Game Settings.

## Steps

1. Crate skeleton; `write_atomic`, checksum, document struct, `read_with_backups` as
   plain functions with tests on temp dirs (`std::env::temp_dir()` + unique names; no new
   dev dependency).
2. Plugin, `save_resource`, snapshot/apply, `Saves::save/load/new_game`, messages.
3. Migrations. 4. Autosave, exit save, focus save, play time. 5. Slots listing/deleting.
6. Export/import text (base64: write the 30 lines by hand or use the `base64` crate –
   check it is already in `Cargo.lock`; if so add it as a dependency, else write it).
7. `entities.rs`. 8. Game integration: economy resource as a section, autosave 30 s.
9. Editor menu entry.

## Tests

`cargo test -p mge_save`:

- `a_written_file_can_be_read`, `an_interrupted_write_leaves_the_old_file` (create a
  `.tmp` by hand, then load), `a_damaged_file_falls_back_to_the_backup`,
  `backups_rotate`, `the_checksum_detects_a_changed_section`,
  `a_save_of_another_game_is_refused`, `a_newer_save_is_not_loaded`,
  `migrations_run_in_order`, `a_gap_in_migrations_panics`,
  `unknown_sections_survive_a_round_trip`, `a_broken_section_becomes_default`,
  `resources_are_restored` (headless `App`, save → mutate → load → compare),
  `new_game_resets_sections`, `slot_names_are_checked`,
  `exported_text_imports_again`, `entity_state_returns_to_the_same_id` (feature `mge`).

## Done when

- Killing the game process during a save never leaves an unloadable slot (test by
  `kill -9` in a loop while autosave is set to 0.2 s; manual).
- A save from version 1 loads in version 2 through a migration and a `.v1.json` copy exists.
- `Saves::slots()` lists saves with time and play time.

## Pitfalls

- `rename` over an existing file is atomic on Unix and on Windows (std uses
  `MoveFileExW` with replace) only within the same volume: the temp file must be in the
  same directory.
- Do not serialise `Big` as a float anywhere; plan 06 makes JSON use strings.
- JSON object keys must be strings: maps keyed by ids serialise ids as strings.
- `f64` NaN/inf do not exist in JSON; `serde_json` writes `null`. Sanitise in the game's
  sections or use `Big`.
- Never autosave while a load is pending (it would write defaults over the save).
- The exit save must not be skipped when the autosave thread is mid-write: wait for the
  thread (join) then write.
