# 07 – Data tables

## Goal

Game balance (generators, upgrades, costs, unlock conditions, achievements) is edited as
tables in the editor instead of constants in Rust. The game reads rows as typed structs.
Cost curves are previewed as a graph while editing. Tables reload in the running game
(plan 01), so balancing happens live.

## Scope

- Document kind `Table` (`tables/<name>.table.ron`).
- A generic list of loose documents in the world manifest so the runtime can load them.
- Runtime: `Tables` access, typed rows through reflection, reload event.
- Editor: workspace "Data" with a table list, a grid editor, a row inspector and a curve
  preview.
- New value kinds `Big` and `Growth` (from plan 06).

Not in scope: formulas between cells, spreadsheets import/export beyond CSV copy/paste,
relations with referential actions, per-row game logic.

## Current state

- Document kinds end at 11 (`crates/mge_format/src/io.rs`); the world manifest
  (`crates/mge_format/src/world.rs`) lists `maps`, `prefabs`, `materials` only.
  `FORMAT_VERSION` is 6; `WorldDef::OLDEST_BINARY` is 2.
- A curve view exists for animation (`crates/mge_editor/src/ui/curves.rs`); it is tied
  to clips. Only its drawing style is reused here, not its code.
- No table widget exists in the editor; `egui_extras` is not a dependency.

## Decisions

1. **Columns live in the table file**, rows hold cells by column position. The table is
   usable without any Rust type. A table may name a game row type; then the editor checks
   the columns against the schema (plan 02) and can create them.
2. **Typed rows by reflection**, reusing `game.rs::to_reflect` from plan 02: a row becomes
   a `PropertyValue::Struct` and is applied onto `T::default()`.
3. **One generic `documents` list in `WorldDef`** for tables and all later loose document
   kinds (UI 08, sound cues 12, effects 13, texts 17). One format version bump (6 → 7)
   instead of one per plan.
4. **Own grid widget** built on `theme::rows` (virtualised) instead of adding
   `egui_extras`: the cells need the inspector's widgets and theme anyway.
5. Row ids are strings chosen by the designer (`"farm"`), unique per table, used by the
   game and by saves. Renaming an id is a deliberate action with a warning.

## Data format

### `common.rs` – append to `PropertyValue`

```rust
    Big(mge_num::Big),
    Growth(mge_num::Growth),
```

`mge_format` gets the dependency `mge_num` (workspace path dep, no features).

### `schema.rs` – append to `FieldKind`: `Big`, `Growth`. Runtime `kind_of` maps
`mge_num::Big` and `mge_num::Growth` (feature `reflect`).

Add to `SchemaDef`: `pub rows: Vec<ComponentSchema>` – row types the game registered
(same shape as components).

### `world.rs`

```rust
pub struct WorldDef {
    ..,
    /// Tables, interfaces and other documents that no map references.
    pub documents: Vec<NamedRef>,
}
impl WorldDef { pub fn document(&self, name: &str, kind_suffix: &str) -> Option<&AssetRef>; }
```

`FORMAT_VERSION = 7`, `WorldDef::OLDEST_BINARY = 7`. Check `OLDEST_RON_VERSION` in
`lib.rs`: old RON must keep loading (the field has `#[serde(default)]` through the
struct attribute). Update the version test in `io.rs` if one pins the number.
`References for WorldDef` visits the new list.

### `table.rs` (new), `DocumentKind::Table = 12`, suffix `.table.ron` / `.table.bin`

```rust
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TableDef {
    /// Name of a row type of the game, empty = free table.
    pub row_type: String,
    pub columns: Vec<ColumnDef>,
    pub rows: Vec<RowDef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnDef {
    pub name: String,            // snake_case, unique in the table
    pub kind: ColumnKind,
    #[serde(default)] pub doc: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ColumnKind {
    Bool, Int, Float, Big, String, Color, Asset,
    Growth,
    Enum(Vec<String>),
    /// Id of a row in another table (or the same one).
    Row { table: String },
    /// Several values of one kind.
    List(Box<ColumnKind>),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RowDef {
    pub id: String,
    /// One value per column, same order as `columns`.
    pub cells: Vec<PropertyValue>,
}

impl ColumnKind { pub fn default_value(&self) -> PropertyValue; pub fn fits(&self, value: &PropertyValue) -> bool; }
impl TableDef {
    pub fn column(&self, name: &str) -> Option<usize>;
    pub fn row(&self, id: &str) -> Option<&RowDef>;
    /// Makes every row as long as the column list and replaces cells of the wrong kind.
    pub fn repair(&mut self);
    /// Problems for the editor: duplicate ids, empty ids, unknown row references (needs
    /// the other tables), duplicate column names.
    pub fn problems(&self, others: &dyn Fn(&str) -> Option<&TableDef>) -> Vec<TableProblem>;
}
```

`Row { table }` cells are stored as `PropertyValue::String(id)`; `Enum` as `Enum(name)`.
Table name = the `NamedRef::name` in `WorldDef::documents` = file stem.

## Runtime: `crates/mge_runtime/src/tables.rs` (new)

- Asset `MgeTable { def: TableDef }` + loader (conventions §5.4), folder `tables` in
  `paths::DOCUMENT_DIRS`.
- When the world manifest is loaded (`ActiveWorld`), load every entry of
  `world.documents` whose path ends in `.table.ron`/`.table.bin` and keep the handles:

```rust
#[derive(Resource, Default)]
pub struct TableHandles(pub HashMap<String, Handle<MgeTable>>);

#[derive(SystemParam)]
pub struct Tables<'w> { handles: Res<'w, TableHandles>, assets: Res<'w, Assets<MgeTable>>, registry: Res<'w, AppTypeRegistry> }

impl Tables<'_> {
    pub fn ready(&self) -> bool;                          // all listed tables loaded
    pub fn get(&self, table: &str) -> Option<&TableDef>;
    pub fn row(&self, table: &str, id: &str) -> Option<Row<'_>>;
    /// Every row as `T`, in table order, with its id.
    pub fn rows<T: Reflect + Default + TypePath>(&self, table: &str) -> Vec<(String, T)>;
    pub fn typed<T: Reflect + Default + TypePath>(&self, table: &str, id: &str) -> Option<T>;
}

pub struct Row<'a> { table: &'a TableDef, row: &'a RowDef }
impl Row<'_> {
    pub fn id(&self) -> &str;
    pub fn get(&self, column: &str) -> Option<&PropertyValue>;
    pub fn bool(&self, column: &str) -> bool;      // missing or wrong kind → default + warn once
    pub fn int(&self, column: &str) -> i64;
    pub fn float(&self, column: &str) -> f64;
    pub fn big(&self, column: &str) -> Big;        // also accepts Int and Float cells
    pub fn text(&self, column: &str) -> &str;
    pub fn growth(&self, column: &str) -> Growth;
}

/// Sent when a table was loaded or changed on disk; rebuild derived game data on it.
#[derive(Message, Debug, Clone)]
pub struct TableChanged { pub table: String }
```

- `rows::<T>`: for each row build `PropertyValue::Struct { column name → cell }`,
  `to_reflect` against `T`'s `TypeInfo`, `let mut value = T::default(); value.apply(&dynamic)`.
  The row id is additionally written into a field named `id` when `T` has a `String`
  field `id`.
- `GameComponentsExt::register_table_row::<T>()` registers the type and lists it in
  `SchemaDef::rows`.
- `TableChanged` is written from `AssetEvent<MgeTable>::{LoadedWithDependencies, Modified}`.
- Game pattern (document in module docs): build a `Resource` from the tables in a system
  with run condition `on_message::<TableChanged>`; never read tables every frame.

## Editor

### Project (`project.rs`, conventions §5.6)

- `TABLE_EXTENSION = ".table.ron"`, `is_table`, `AssetKinds::tables`.
- `TableDoc` copied from `ClipDoc` (own undo stack), `Project::table(path)`,
  `Project::tables()` (names + paths from `world.documents`).
- `Project::add_table(name)`: writes `tables/<name>.table.ron` with one `String` column
  "name", pushes a `NamedRef` into `world.documents`, saves the world file (pattern:
  `add_material_named`). `remove_table`, rename via `rename_asset`.
- Save unit `save::Unit::Table`.

### Workspace "Data" (conventions §7 "Add a workspace")

`Workspace::Data`, label "Data", key "data". It does not show the map; the viewport tab
is not part of its dock. `Editor::staging()` returns true for it (so viewport tools,
picking and marker drawing stay off).

Dock layout:

```
+-----------+--------------------------------------+-------------+
| Tables    | Table                                | Row         |
| (list)    | (grid)                               | (inspector) |
|           +--------------------------------------+             |
|           | Curve                                |             |
+-----------+--------------------------------------+-------------+
   18 %                    57 % (grid 70 % of height)     25 %
```

New tabs: `Tab::DataTables`, `Tab::DataGrid`, `Tab::DataRow`, `Tab::DataCurve`.
Editor state: `pub data: DataState { table: Option<String /*path*/>, row: Option<usize>,
column: Option<usize>, filter: String, widths: HashMap<(String, String), f32> }`.

**Tables panel** (`ui/data.rs::tables`): header row with `theme::text_field` search and
`theme::icon_button(PLUS, "New table")`; below `theme::rows` of `theme::list_row`s
(icon `theme::icon::TABLE`, name, weak row count). Context menu: Rename (inline
`theme::rename_row`), Duplicate, Delete (`editor.confirm = Some(Doomed::Table(..))`).
A `theme::WARN` dot when the table has problems. Double-clicking a `.table.ron` file in
the asset browser switches to this workspace and selects the table.

**Table panel** (`ui/data.rs::grid`):

- Toolbar: `icon_button` "Add row" (Insert), "Add column", filter field, weak label
  "n rows", and if `row_type` is set and the columns differ from the schema a
  `theme::WARN` button "Match game type" (adds missing columns, converts kinds where
  `fits`, never deletes columns – extra columns are listed in the hover text).
- Header row (height `theme::CONTROL`, `theme::SURFACE`): fixed first column "id", then
  one cell per column: name + kind icon. Drag the right edge to resize (min 60 px, stored
  in `data.widths`, saved in the editor's `workspaces`-style config is not needed –
  session only). Click selects the column. Context menu: Rename, Change kind (submenu;
  cells are converted when `fits`, else reset to default after a confirm), Move left,
  Move right, Delete column. Header double click = rename.
- Body: `theme::rows(ui, filtered.len(), |ui, index| ..)`; each row a horizontal strip of
  cells with the stored widths; the whole grid sits in a horizontal `ScrollArea`
  (`Tabs::scroll_bars` false for this tab, it scrolls itself). Selected row background
  `theme::ACCENT_SOFT`, hovered `theme::SURFACE_HOVER`; problem cells get a
  `theme::DANGER` 1 px frame.
- Cells (edit in place, same widgets as the inspector): Bool → `theme::switch`;
  Int/Float → `drag`; Big → text field that parses `Big` on commit and shows
  `Big::short()` when not focused, red frame while unparsable; String → `text_field`;
  Color → `color`; Asset → `pick`; Enum → `choice`; Row → combo of the ids of the target
  table (red when the id is missing); Growth → a button showing a summary
  ("15 × 1.15ⁿ") that selects the cell (editing happens in the Row panel); List →
  button "n items" (edited in the Row panel).
- Id cell: text field; duplicate or empty ids are red. Changing an existing id shows
  the status "ids are used by saves and code, renamed farm to barn".
- Row drag handle (`theme::icon::DOTS_SIX_VERTICAL`) at the far left reorders rows
  (disabled while a filter is active).
- Keys while the panel is hovered and `keyboard_free`: Insert = add row below, Delete =
  delete selected row, Ctrl+D = duplicate row (id gets suffix `_copy`), Up/Down = move
  selection, Ctrl+C / Ctrl+V copy/paste the selected row as tab-separated text through
  `ui.ctx().copy_text(..)` (pasting several lines adds several rows; values are parsed
  per column kind) – this also allows round trips with spreadsheets.
- Every change: `doc.checkpoint(coalesce)` → mutate → `doc.touch()` (conventions §6).

**Row panel** (`ui/data.rs::row`): the selected row as a form (one `row` per column,
full-size widgets, `doc` as hover text). `Growth` editor: `theme::segmented` over the
variants and their parameters (`base` as Big text field, `rate`/`power` as `drag`
with 3 decimals), plus read-only rows "level 1 / 10 / 100" showing `at()` formatted.
List editor as in plan 02.

**Curve panel** (`ui/data.rs::curve`): plots every `Growth` (and numeric) column of the
selected row, or of all rows when the header of a Growth column is selected.
X = level 0..N (N from a `drag` in the panel, default 100), Y = `log10(value)`
(toggle `theme::segmented` "log | linear"; linear clamps to f64). Draw with
`ui.painter()` inside an allocated rect: `theme::BORDER` grid lines with weak labels,
one polyline per series in the palette used by `curves.rs`, legend with row ids.
Hovering shows a vertical line and the values at that level as formatted `Big`.
Pure helper `fn series(growth: &Growth, levels: u64, samples: usize) -> Vec<[f64; 2]>`
with tests.

### Schema integration

`Catalog`/`Project::schema.rows` offers row types in a combo "row type" at the top of
the Row panel when no row is selected (table settings: row type, description).

## Export

`Snapshot` collects **all** entries of `world.documents` (conventions §5.8) and writes
each with `Exporter::document`; the exported world lists them with `.bin` paths (the
exporter already converts `AssetRef`s through `to_binary` – verify for the new list).

## Steps

1. Format: `documents` list + version bump, `TableDef`, new value kinds, tests.
2. Runtime: loader, `TableHandles`, `Tables`, `Row`, `TableChanged`, tests.
3. Typed rows + `register_table_row` + schema rows.
4. Editor project plumbing (doc, save, add/remove, asset browser, export).
5. Workspace + Tables panel + basic grid (scalar cells).
6. Column operations, row operations, keys, copy/paste.
7. Row panel incl. Growth and lists. 8. Curve panel. 9. Problems display.
10. Game: `generators` table (id, name, base_cost: Growth, production: Big, unlock_at: Big)
    read into a resource; live reload verified with the game running (plan 01).

## Tests

- format: `tables_round_trip`, `repair_fills_missing_cells`, `repair_replaces_wrong_kinds`,
  `duplicate_ids_are_a_problem`, `a_missing_row_reference_is_a_problem`,
  `old_worlds_load_without_documents`.
- runtime `tests/tables.rs`: `a_listed_table_is_loaded`, `rows_become_structs`,
  `a_missing_column_keeps_the_default`, `the_id_field_is_filled`,
  `a_changed_table_is_announced`.
- editor: `adding_a_table_lists_it_in_the_world`, `changing_a_cell_can_be_undone`,
  `changing_a_column_kind_converts_what_fits`, `pasted_lines_become_rows`,
  `series_follow_the_growth`, export test `tables_are_exported_without_a_map_using_them`,
  id tests include the four new panels.

## Done when

- A table can be created, filled, saved, reloaded; undo/redo works per cell edit.
- The game reads `tables.rows::<GeneratorRow>("generators")`.
- Changing a cost rate in the editor changes prices in the running game within a second.
- The curve panel shows the cost curve of the selected row.

## Pitfalls

- Cells are positional: every column operation must touch every row in the same edit.
  Call `repair()` after loading and after column operations.
- `theme::rows` virtualises; never keep per-row egui state outside ids derived from the
  row id (not the index, it changes when filtering).
- A dock without a viewport tab: make sure the viewport camera does not keep rendering
  into a stale rect; follow what the launcher/empty states do, or keep the camera
  inactive while `workspace == Data`.
- `Big` in RON is a string; a user typing `1e400` in a Float column must get an error
  frame, not infinity.
