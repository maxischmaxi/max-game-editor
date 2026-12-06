# 00 – Conventions and shared checklists

Everything here applies to every plan. Read it completely before starting any plan.

## 1. The crates and what belongs where

| Crate | Role | May depend on |
|-------|------|---------------|
| `crates/mge_format` | Pure data: every file type as serde structs. No Bevy, only `bevy_math`. | serde, ron, postcard |
| `crates/mge_runtime` | Bevy plugin a game adds. Loads documents, spawns entities. | mge_format, mge_anim, bevy |
| `crates/mge_editor` | The editor binary (egui). Shows the map through the runtime. | everything |
| `crates/mge_anim`, `mge_collider`, `mge_lod` | Bake helpers. | – |
| new: `crates/mge_num` (plan 06) | Big numbers. No Bevy. | serde |
| new: `crates/mge_save` (plan 10) | Save files. | serde, serde_json, bevy (ecs/app only) |

Rules:

- A type that is written to a file lives in `mge_format`. It never contains Bevy types
  (`Handle`, `Entity`, `Color`); use `AssetRef`, `EntityId`, `Rgba`.
- The editor never draws the map itself. It edits `MapDef` and the runtime spawns it
  ("the editor shows exactly what a game gets", `crates/mge_editor/src/preview.rs`).
  A new feature is therefore always: format type → runtime spawn → editor UI.
- Game-specific logic (economy rules, what an upgrade does) lives in the game repository
  (`/code/max-incremental`), never in this workspace. This workspace only gets generic parts.
- Optional heavy runtime features are cargo features of `mge_runtime`, like the existing
  `avian3d` / `avian2d` features. New features defined by these plans: `ui` (08),
  `audio` (12), `picking` (04).

## 2. Code style

- Comments in English, short and plain. No decorative comments, no German.
- Names in the UI are written lower case in code and passed through `theme::title(..)`
  where the existing code does so.
- Test names are sentences: `fn paste_adds_a_copy_with_new_ids()`.
- The repository is **not** rustfmt clean. Never run `cargo fmt --all`. Format only files
  you created: `rustfmt --edition 2024 path/to/new_file.rs`.
- Workspace lints allow `type_complexity` and `too_many_arguments`; everything else from
  `cargo clippy --workspace --all-targets` must stay clean.
- Moving or renaming files: `git mv`.
- Do not commit. Do not start browsers.
- Plugins inside the runtime and editor are plain functions `pub fn plugin(app: &mut App)`
  called from `MgePlugin::build` (`crates/mge_runtime/src/lib.rs`) or `main`
  (`crates/mge_editor/src/main.rs`). Follow that, do not introduce `struct XPlugin` for
  internal modules.

Commands that must pass after every step:

```sh
cargo check --workspace --all-targets
cargo test -p mge_format
cargo test -p mge_runtime --features avian3d
cargo test -p mge_editor
cargo clippy --workspace --all-targets
```

(Add the feature flags a plan introduces, e.g. `--features "avian3d ui"`.)

## 3. File format rules (`mge_format`)

Source: `crates/mge_format/src/io.rs`, `crates/mge_format/src/lib.rs`.

- Every file is a `Document`: RON while editing (`<name>.<kind>.ron`), postcard binary in
  an export (`<name>.<kind>.bin`). Header: magic `MGE\0`, one kind byte, `u32` version.
- `FORMAT_VERSION` is 6. RON files are wrapped as `(version: N, data: ...)`.
- Postcard is **not self describing**:
  - Never use `#[serde(skip_serializing_if)]`, `#[serde(skip)]`, `#[serde(flatten)]` or
    `#[serde(untagged)]` on format types.
  - Enum variants may only be **appended**. Never reorder or remove variants.
  - Adding a field to an existing struct breaks old binaries. If it cannot be avoided:
    give the field `#[serde(default)]` (old RON keeps loading), raise `FORMAT_VERSION`
    by one and set that document's `OLDEST_BINARY` to the new version. Binaries are only
    export output, so "re-export" is an acceptable migration.
  - Prefer new enum variants and new documents over new fields.
- Structs that are edited by hand or grow over time get `#[serde(default)]` on the struct
  plus a `Default` impl.
- Every format type derives `Debug, Clone, PartialEq, Serialize, Deserialize`.
  `PartialEq` is required: the inspector edits a clone and compares it (§6).
- References to other files are `AssetRef` (path relative to the project root, forward
  slashes). Every type that contains an `AssetRef` must report it in
  `References::visit_refs` (`crates/mge_format/src/refs.rs`), otherwise rename and export
  lose the file.
- Every new type gets a round trip in `crates/mge_format/tests/roundtrip.rs`
  (RON → value → binary → value, all equal).

## 4. Checklist: add a `ComponentDef` variant

`ComponentDef` is in `crates/mge_format/src/entity.rs`. Append the new variant at the end.
Then fix every exhaustive match; the compiler lists most of them:

1. `crates/mge_format/src/refs.rs` – `impl References for ComponentDef`: visit its `AssetRef`s.
2. `crates/mge_runtime/src/assets.rs` – `Deps::add`: load what must be ready before the
   spawn (or nothing). A new kind of dependency needs a field in `Deps` **and** an entry
   in `Deps::ids()`.
3. `crates/mge_runtime/src/spawn.rs` – `Spawner::insert_component`: insert the Bevy
   components. Keep it cheap; heavy work belongs in an observer or system reacting to a
   marker component (like `MgeColliders` → `physics3d::add_colliders`).
4. `crates/mge_editor/src/ui/inspector.rs`:
   - `component_ui`: a `fn x_ui(ui, def, catalog)` built from `row`, `drag`, `pick`, …
   - `component_name`: lower-case display name.
   - the options array in `entity()` for the "Add Component" menu.
5. `crates/mge_editor/src/ui/hierarchy.rs` – `entity_icon`: an icon if the component
   defines what the entity "is".
6. `crates/mge_editor/src/history.rs` – `Edit::patchable`: decide whether a change of this
   component can be patched in place (then `spawn::patch_entity` must handle it) or needs
   a rebuild. Default: rebuild. Only add patching when editing feels slow.
7. `crates/mge_editor/src/ui/mod.rs` – `add_menu` if the component deserves an entry in
   the "Add" menu.
8. `crates/mge_editor/src/preview.rs` – `draw_markers` if the entity would otherwise be
   invisible in the viewport.
9. Tests: round trip (format), spawn test in `crates/mge_runtime/tests/spawn.rs`, and the
   export test if it references files.

One component of a kind per entity, except `Collider`. The inspector enforces this with
`std::mem::discriminant` in `entity()`.

## 5. Checklist: add a document kind

Example used below: a table file `tables/prices.table.ron`.

1. `crates/mge_format/src/io.rs` – append to `DocumentKind` (next free number; 12 is the
   first free one today). Never renumber.
2. `crates/mge_format/src/refs.rs` – append the suffix to `DOCUMENT_KINDS` (array length
   changes) so `AssetRef::is_document()` / `to_binary()` know it.
3. New module in `crates/mge_format/src/` with the type, `impl Document` (`const KIND`),
   `impl References`, `pub use` in `lib.rs`.
4. `crates/mge_runtime/src/assets.rs` – asset type (`MgeX { def, .. }`), loader with
   `extensions() -> &["x.ron", "x.bin"]` following `MgeMapLoader`, `init_asset` and
   `init_asset_loader` in `MgePlugin::build`.
5. `crates/mge_runtime/src/paths.rs` – if the files live in a new top-level folder, add
   the folder to `DOCUMENT_DIRS`. Without this `world_root` resolves references against
   the wrong folder.
6. `crates/mge_editor/src/project.rs`:
   - an extension constant (`X_EXTENSION = ".x.ron"`) and `is_x(file)`;
   - a list in `AssetKinds` + `AssetKinds::of` if pickers need to offer the files;
   - a lazily opened doc type with its own undo stack, copied from `ClipDoc`
     (fields `path, def, dirty, revision, disk, stamp, undo, redo, edited`; methods
     `checkpoint(coalesce)`, `settle`, `touch`, `undo`, `redo`) and a getter on `Project`
     like `Project::clip(path)`;
   - saving: a new `save::Unit` / `save::Key` variant in `crates/mge_editor/src/save.rs`
     and its collection in `Project::start_save`;
   - `Project::rename_asset` and `usage_with` already work through `References`.
7. `crates/mge_editor/src/browse.rs` – `Kind` variant, `ALL`, `label()`, `of_file()`.
   `crates/mge_editor/src/ui/assets.rs` – `kind_icon`, `create_items` ("New X" entry),
   `run` (create action), `open` (double click opens the right workspace).
8. `crates/mge_editor/src/export.rs` – a field in `Snapshot`, collection in
   `Snapshot::of`, writing in `Snapshot::run` with `Exporter::document`. Documents that no
   map references must be exported explicitly (collect *all* files of the kind).
9. `crates/mge_editor/src/state.rs` – undo/redo dispatch (`undo()` / `redo()`) when the
   document has its own workspace.
10. Tests: round trip, loader test, export test (`exports_binary_documents_and_only_referenced_files`
    in `export.rs` is the template).

## 6. How the editor changes data

Source: `crates/mge_editor/src/state.rs`, `history.rs`, `ui/inspector.rs`.

- Maps and prefabs: every change is an `Edit` passed to `Editor::apply(edit, coalesce)`.
  `apply` changes the `MapDef`, records undo, marks dirty and picks the cheapest preview
  sync (`Sync::{Transforms, Tiles, Entities, Rebuild}`). Never mutate `map.def` directly.
- Helpers: `editor.set_entity(after, coalesce)`, `editor.add_entity(name, parent, components)`,
  `editor.set_settings(..)`.
- Inspector pattern (**clone – edit – compare**):

  ```rust
  let before = entity.clone();
  let mut after = before.clone();
  entity_ui(ui, &mut after, &catalog);          // widgets edit the clone
  if after != before { editor.set_entity(after, true); }
  ```

  `coalesce = true` merges continuous changes (dragging a slider) into one undo step.
- Widgets cannot reach the `Editor`. Side effects (open another workspace, start a bake)
  are requested through `Catalog::wish` (`enum Wish`) and executed after the widgets ran.
- Documents with their own file (clips, colliders, materials, …): the doc type owns an undo
  stack; call `doc.checkpoint(coalesce)` **before** changing `doc.def`, then `doc.touch()`.
- Project-level changes (materials, default map): `ProjectEdit` + `record_project`.
- Messages to the user: `editor.status = format!(..)`. A message counts as an error when
  it contains "could not", "failed", "error" or "is not ". Phrase errors that way.
- Slow work: `crate::jobs::Job::start(label, |context| ..)` (thread, shown in the status
  bar), polled each frame; never block the UI thread.
- Deleting files is not undoable and goes through `editor.confirm = Some(Doomed::..)`.

## 7. Editor UI rules

Source: `crates/mge_editor/src/theme.rs`, `ui/mod.rs`, `ui/windows.rs`.

- Only use the theme: colours `theme::{BG, PANEL, SURFACE, SURFACE_HOVER, SURFACE_ACTIVE,
  BORDER, TEXT, TEXT_WEAK, TEXT_STRONG, ACCENT, ACCENT_SOFT, WARN, DANGER}`, row height
  `theme::CONTROL` (26), corner radius `theme::RADIUS` (6). No new colours without need.
- Use the existing widgets instead of raw egui ones:
  `theme::section`, `fold`, `icon_button`, `icon_toggle`, `primary_button`,
  `danger_button`, `segmented`, `tabs`, `list_row`, `rows` (virtualised lists),
  `rename_row`, `text_field`, `switch`, `Slider`, `menu_item`, `divider`, `progress_bar`;
  from `ui/inspector.rs` (`pub(super)`): `grid`, `row`, `fill`, `readout`, `drag`, `vec2`,
  `vec3`, `degrees`, `color`, `color_hdr`, `pick`, `pick_required`, `choice`;
  from `ui/tree.rs`: tree rows with search for anything hierarchical.
- Icons: `theme::icon::NAME` (Phosphor). Pick an existing constant; add a new constant
  next to the others when needed.
- **Nothing floats inside the main window.** Tools and dialogs are operating system
  windows (`ui/windows.rs`). No `egui::Window`.
- Every egui id must be unique per panel. The tests `no_panel_uses_an_id_twice` and
  friends in `ui/mod.rs` call every panel; add new panels to their `panels(ui, editor)`
  helper. Use `ui.push_id(..)` / salts for repeated rows.
- Keyboard shortcuts live in `shortcuts()` in `ui/mod.rs` and only run when
  `editor.keyboard_free`. Taken: Ctrl+Z/Y/S/C/V/D/A, Delete, Escape, 1/2/3, F, Space, K,
  arrows, Home/End, `[`/`]`. Reserved by these plans: Ctrl+B (build). F5 / Shift+F5 stay
  free for a possible play button (plan 01, "Later").

### Add a panel (dock tab)

1. `Tab` variant in `ui/mod.rs`.
2. `Tabs::title` – the panel name.
3. `Tabs::ui` – dispatch to `module::ui(ui, editor)`.
4. `Dock::default` – place it in the layout of its workspace.
5. `Tabs::scroll_bars` – return false if the panel scrolls parts of itself.
6. Add it to the id tests.

### Add a workspace

1. `Workspace` variant in `crates/mge_editor/src/workspace.rs` (+ `ALL`, `label`, `key`, `parse`).
2. A `DockState<Tab>` field in `struct Dock` and its layout in `Dock::default`; the
   `match editor.workspace` in `ui()` that selects the dock.
3. Toolbar tools: the `match` in `toolbar()` (`ui/mod.rs`).
4. If the workspace shows a single asset on an empty stage instead of the map (like
   Collider/LOD/Animation), extend `Editor::staging()` in `state.rs` and the preview's
   stage handling in `preview.rs`.
5. Undo/redo dispatch in `Editor::undo` / `redo`.
6. Opening an asset of that kind from the asset browser switches to the workspace
   (`ui/assets.rs::open`).

### Add a tool window

1. `windows::Kind` variant (+ `ALL`, `title`, `name`, `size`, `dialog`, `blocks`,
   `wanted`, `dismiss`).
2. A `show_x: bool` on `Editor` returned by `wanted`.
3. `app.add_systems(windows::Pass(windows::Kind::X), module::window)`; the system calls
   `windows::show(Kind::X, &mut canvases, margin, |ui| ..)`.

## 8. Third-party crates

- Before adding any dependency, check that the exact version supports Bevy 0.20
  (`https://crates.io/api/v1/crates/<name>/<version>/dependencies`). The versions named
  in the plans were checked on 2026-12-06.
- Every plan that adds a dependency starts with a **spike step**: add the dependency,
  write the smallest example that proves it compiles and runs with this workspace, and
  only then continue. If the spike fails, stop and report instead of working around it.
- Pin versions in the workspace `Cargo.toml` under `[workspace.dependencies]` like the
  existing ones.
- Wrap third-party APIs behind our own types so the backend can be replaced. Game code
  and file formats must never name a third-party type.

## 9. Bevy 0.20 facts that differ from older versions

- Observers: `On<E>`; component lifecycle `On<Add<C>>`, `On<Remove<C>>` (not `On<Add, C>`).
- Buffered events are **messages**: `MessageReader<T>`, `MessageWriter<T>`,
  `app.add_message::<T>()`, run condition `on_message::<T>`.
- Entity events: `#[derive(EntityEvent)] struct X { entity: Entity, .. }`, sent with
  `commands.trigger(X { entity, .. })`.
- Hierarchy: `ChildOf(parent)` component, `Children`.
- Scenes from glTF: `WorldAssetRoot(handle)` and `bevy::world_serialization::WorldAsset`.
  `bevy_scene` is now BSN (the `bsn!` macro); there are no `.bsn` files.
- Pointer events are flat structs: `On<PointerClick>`, `On<PointerOver>`, `On<PointerOut>`
  (not `On<Pointer<Click>>`). Fields: `entity`, `pointer.id`, `pointer.position`, `hit`, `button`.
- UI: `Interaction` and `bevy::ui::Button` are deprecated. Use `bevy::ui_widgets::Button`
  + `On<Activate>`, and the state components `Hovered`, `Pressed`, `InteractionDisabled`.
- Text: Parley. `TextFont { font: FontSource, font_size: FontSize, .. }`;
  `FontSize::Px(24.0)`; default size is `FontSize::Rem(1.0)` (20 px).
- `BorderRadius` is a field of `Node`.
- Splines moved to `bevy_curve` (`bevy::curve`, in the prelude).
- Shaders are WESL (`.wesl`, `import package::..`); `.wgsl` still loads.
- Feature groups of the `bevy` crate: `default = ["2d", "3d", "ui", "audio"]`.
- Single-entity queries: `Single<..>`; resources may be queried as before with `Res`.
- Asset hot reload needs the cargo feature `file_watcher`.

## 10. Project layout on disk

```
<project>/
  <Name>.world.ron      manifest (WorldDef): maps, prefabs, materials, default map
  maps/       *.map.ron
  prefabs/    *.prefab.ron
  materials/  *.mat.ron
  terrain/    tiles
  assets/     raw files: models, textures, shaders, clips, animators, colliders, lods
```

New folders introduced by the plans: `tables/` (07), `ui/` (08), `audio/` cue files (12),
`vfx/` (13), `text/` (17). Each must be added to `paths::DOCUMENT_DIRS` (§5.5).

An export (`File > Export…` or `mge_editor <project> --export <target>`) writes the same
layout with `.bin` documents and only the raw files that are referenced.
