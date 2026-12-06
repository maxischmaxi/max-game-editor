# 02 – Typed game components, entity references, enums, lists

## Goal

A level designer attaches the game's own components (`Generator`, `Door`, `Shop`, …) to
entities in the editor and fills their fields in the inspector with proper widgets,
including references to other entities, enums and lists. The game receives real Bevy
components, not strings to parse.

## Scope

- The game registers components; the editor learns them from a schema file the game writes.
- A new `ComponentDef::Game` that stores field values.
- The runtime inserts the real component through reflection when the map spawns.
- New value kinds for all properties: vec2, entity reference, enum, list, struct.
- A lookup from `EntityId` to `Entity` at runtime.

Not in scope: editing component *types* in the editor (types are Rust code), systems or
scripts in the editor, references across maps, references into prefab instances.

## Current state

- `EntityDef` has `tags: Vec<String>` and `properties: BTreeMap<String, PropertyValue>`
  (`crates/mge_format/src/entity.rs`). `PropertyValue` has `Bool, Int, Float, String,
  Vec3, Color, Asset` (`crates/mge_format/src/common.rs`).
- The runtime copies them into `Tags` and `Properties` components
  (`crates/mge_runtime/src/components.rs`, `spawn.rs::spawn_entities`).
- The inspector edits them in `properties_ui` (`crates/mge_editor/src/ui/inspector.rs`,
  `PROPERTY_TYPES` table).
- `spawn_entities` builds `ids: HashMap<EntityId, Entity>` for one document before it
  inserts components. That map is thrown away afterwards.
- `Editor::paste` (`state.rs`) remaps `id` and `parent` of copies with a
  `HashMap<EntityId, EntityId>`.

## Decisions

1. **The Rust type is the single source of truth.** The game derives `Reflect` and
   registers the component. The editor never defines types. Rejected: hand-written schema
   files in the editor (drifts from the code).
2. **Schema through a file, not a live connection.** The game binary, started with the
   environment variable `MGE_SCHEMA=<file>`, writes the schema and exits. The editor runs
   that (it knows the binary from plan 01's `GameConfig`) and reads the file. The file is
   `game.schema.ron` in the project root and is committed with the project, so the editor
   also works when the game is not built.
3. **Values are stored by field name** (`BTreeMap<String, PropertyValue>`), not by
   position, so adding/removing/reordering fields in Rust does not break maps.
4. **Insertion uses `ReflectCommandExt::insert_reflect`** with a partial `DynamicStruct`.
   Bevy builds the component from `Default` and applies the given fields
   (`from_reflect_with_fallback`). Therefore every game component must have
   `#[reflect(Component, Default)]`. Missing fields keep their default; unknown fields are
   dropped with a warning.
5. **`PropertyValue` grows instead of adding a second value type**, so free properties
   gain entity references and lists too. Variants are appended (postcard-safe).

## Data format (`mge_format`)

### `common.rs` – append to `PropertyValue` (order matters, append only)

```rust
pub enum PropertyValue {
    Bool(bool), Int(i64), Float(f64), String(String), Vec3(Vec3), Color(Rgba), Asset(AssetRef),
    // new, appended:
    Vec2(Vec2),
    /// Another entity of the same map or prefab. `None` = not set.
    Entity(Option<EntityId>),
    /// Name of an enum variant.
    Enum(String),
    List(Vec<PropertyValue>),
    Struct(BTreeMap<String, PropertyValue>),
}
```

`refs.rs::visit_property` must recurse into `List` and `Struct`.

Add helpers on `PropertyValue`:

```rust
/// Calls `visit` for every entity reference inside the value.
pub fn visit_entities(&mut self, visit: &mut dyn FnMut(&mut Option<EntityId>));
```

### `entity.rs` – append to `ComponentDef`

```rust
    /// A component of the game, see `game.schema.ron`.
    Game(GameComponentDef),
```

```rust
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GameComponentDef {
    /// Short type name, e.g. "Generator". Matches `ComponentSchema::name`.
    pub name: String,
    pub fields: BTreeMap<String, PropertyValue>,
}
```

Add `EntityDef::visit_entities(&mut self, visit)` covering `properties` and every
`ComponentDef::Game`.

### `schema.rs` (new) – not a `Document`, never exported

```rust
/// What the game told the editor about its components. File: `game.schema.ron`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SchemaDef {
    pub components: Vec<ComponentSchema>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ComponentSchema {
    pub name: String,          // short name, unique
    pub path: String,          // full type path, for messages only
    pub doc: String,           // doc comment, may be empty
    pub fields: Vec<FieldSchema>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldSchema {
    pub name: String,
    #[serde(default)] pub doc: String,
    pub kind: FieldKind,
    pub default: PropertyValue,
    #[serde(default)] pub min: Option<f64>,
    #[serde(default)] pub max: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FieldKind {
    Bool, Int, Float, String, Vec2, Vec3, Color,
    Asset,
    Entity,
    Enum(Vec<String>),
    List(Box<FieldKind>),
    Struct(Vec<FieldSchema>),
}

impl FieldKind { pub fn default_value(&self) -> PropertyValue; }
impl SchemaDef {
    pub const FILE: &str = "game.schema.ron";
    pub fn component(&self, name: &str) -> Option<&ComponentSchema>;
    pub fn from_ron(text: &str) -> Result<Self, ron::error::SpannedError>;
    pub fn to_ron(&self) -> String;       // pretty, stable order
}
```

Later plans append `FieldKind` variants (`Big` in 07, `Text` key in 17, `Sound` in 12).

## Runtime: `crates/mge_runtime/src/game.rs` (new)

### Registration

```rust
pub trait GameComponentsExt {
    /// Makes a component placeable in the editor.
    /// `T` needs `#[derive(Component, Reflect, Default)]` and `#[reflect(Component, Default)]`.
    fn register_game_component<T>(&mut self) -> &mut Self
    where T: Component + Reflect + Default + GetTypeRegistration + Typed;
}
impl GameComponentsExt for App { .. }   // register_type::<T>() + push into GameComponents

#[derive(Resource, Default)]
pub struct GameComponents { by_name: HashMap<String, TypeId>, order: Vec<TypeId> }
```

The short name is `T::short_type_path()`. Two components with the same short name:
`panic!` at registration with both paths (a startup programming error).

### Supported field types

| Rust field type | `FieldKind` | `PropertyValue` |
|---|---|---|
| `bool` | Bool | Bool |
| `i8..i64, u8..u64, isize, usize` | Int | Int |
| `f32, f64` | Float | Float |
| `String` | String | String |
| `Vec2` / `Vec3` | Vec2 / Vec3 | Vec2 / Vec3 |
| `bevy::color::Color` | Color | Color (linear rgba) |
| `mge_runtime::FileRef` | Asset | Asset |
| `Entity`, `Option<Entity>` | Entity | Entity |
| enum with only unit variants | Enum(names) | Enum |
| `Vec<T>` of a supported `T` | List | List |
| struct of supported fields | Struct | Struct |

`FileRef` is a new runtime type: `#[derive(Reflect, Default, Clone, Debug, PartialEq)]
pub struct FileRef(pub String);` holding the project-relative path; the game loads it with
`asset_server.load(world_paths.asset(&file.0))` (see `paths.rs`).
`Entity` fields that are not set become `Entity::PLACEHOLDER`.
Any other field type: the field is left out of the schema and a warning is logged once
(`"Generator.curve: type X can not be edited"`). The component still works.

### Value ↔ reflection

```rust
/// Builds the reflected value for a field. `ids` resolves entity references.
fn to_reflect(value: &PropertyValue, info: &'static TypeInfo, registry: &TypeRegistry,
              ids: &HashMap<EntityId, Entity>) -> Option<Box<dyn PartialReflect>>;

/// Reads a reflected value, used for the defaults in the schema.
fn from_reflect(value: &dyn PartialReflect, registry: &TypeRegistry) -> Option<PropertyValue>;

/// The kind of a type, `None` when it can not be edited.
fn kind_of(info: &'static TypeInfo, registry: &TypeRegistry) -> Option<FieldKind>;
```

Implementation notes (API in `bevy_reflect-0.20.1/src/`):

- Primitives: compare `info.type_id()` with `TypeId::of::<f32>()` etc. and box the
  concrete value (`Box::new(x as f32)`); clamp integers into the target range.
- Struct: `DynamicStruct::default()`, `set_represented_type(Some(info))`,
  `insert_boxed(name, value)` for every field that exists in **both** the data and
  `StructInfo`.
- Enum: `DynamicEnum::new(variant_name, DynamicVariant::Unit)` + `set_represented_type`.
  Unknown variant name → `None` (field keeps its default) + warning.
- `Option<Entity>`: `DynamicEnum::new("Some", DynamicVariant::Tuple(tuple_with(entity)))`
  or `DynamicEnum::new("None", DynamicVariant::Unit)`. Recognise the type by
  `info.type_path() == "core::option::Option<bevy_ecs::entity::Entity>"`.
- List: `DynamicList` with `push_box`.
- Color: build `Color::LinearRgba(..)` as a concrete value.
- Field element types come from `registry.get_type_info(field.type_id())`.

### Spawning

In `spawn.rs`:

- `Spawner::insert_component` gets access to `ids` (pass `&HashMap<EntityId, Entity>` down
  from `spawn_entities`) and handles `ComponentDef::Game`:
  look up `GameComponents.by_name[name]` → `TypeRegistration` → build the `DynamicStruct`
  → `self.commands.entity(entity).insert_reflect(Box::new(dynamic))`.
  Unknown name → `warn!("map uses the component {name} the game does not register")`, skip.
- The `Spawner` system param needs `Res<AppTypeRegistry>` and `Res<GameComponents>`.
- `Properties`: entity references inside free properties stay `EntityId`s; the game
  resolves them with the index below.

### Entity index

```rust
/// On a map or prefab root: finds the spawned entity of an editor id.
#[derive(Component, Debug, Default)]
pub struct MgeIndex(pub HashMap<EntityId, Entity>);
impl MgeIndex { pub fn get(&self, id: EntityId) -> Option<Entity>; }
```

Inserted on the root in `spawn_entities` when `depth == 0` (top-level document); prefab
instance roots get their own. Used by plans 05, 10 and 20.

### Schema export

- `Launch` (plan 01) gets `pub schema: Option<PathBuf>` from env `MGE_SCHEMA`.
- `pub fn schema(world: &World) -> SchemaDef` walks `GameComponents.order`, reads
  `TypeInfo`, creates the default through `ReflectDefault` and `from_reflect`.
- A `PreStartup` system added by `MgePlugin`: if `launch.schema` is set, write
  `schema(world).to_ron()` to that path and `std::process::exit(0)`.
  (All plugins have been built by then, so every registration is in.)
- Doc comments: use `info.docs()`; it is only filled when Bevy's `reflect_documentation`
  feature is on. Enable it in the game's `dev` feature. Without it `doc` stays empty.
- Ranges: `#[reflect(@0.0..=1.0_f64)]` on a field → read with
  `field.get_attribute::<core::ops::RangeInclusive<f64>>()` → `min`/`max`.
  **UNVERIFIED** attribute API name; if it differs, skip ranges (leave `None`).

## Editor

### Loading the schema

- `Project` gets `pub schema: SchemaDef` loaded from `<root>/game.schema.ron` when the
  project opens (missing file → empty). `Project::reload_schema()`.
- "Game > Refresh Components" (menu from plan 01): runs the game config's build command,
  then the program with `MGE_SCHEMA=<root>/game.schema.ron` as a `Job` (plan 01's
  `game_config::run`, lines go to the Output window), then
  `reload_schema()`; status "found N game components" / "could not read the game's
  components: …".
- `Catalog` (`ui/inspector.rs`) gets `schema: &SchemaDef` and
  `entities: &[(EntityId, String)]` (id and name of every entity in the document, from
  `editor.outline`).

### Inspector

- "Add Component" menu: after the built-in entries a `theme::divider`, the weak label
  "game", then one `theme::menu_item` per schema component (icon `theme::icon::PUZZLE_PIECE`),
  hover text = `doc`. Adding creates `GameComponentDef { name, fields }` with every field
  at its schema default. Already present components are disabled. The uniqueness check
  must compare `name` for `Game` (several different game components per entity are fine).
- `component_name` returns the schema name in lower case; section header icon as above.
- `game_ui(ui, def, catalog)`:
  - Schema found: a `grid`; one `row` per `FieldSchema` in schema order:

    | kind | widget |
    |---|---|
    | Bool | `theme::switch` |
    | Int | `drag` with speed 1, no decimals, clamped to min/max |
    | Float | `drag`; when both min and max exist use `theme::Slider` |
    | String | `theme::text_field` |
    | Vec2 / Vec3 | `vec2` / `vec3` |
    | Color | `color` |
    | Asset | `pick` over all project files (`catalog` lists) |
    | Enum | `choice` (combo of variant names) |
    | Entity | entity field, see below |
    | List | `theme::fold` titled "name (n)"; inside one row per element with index, the element widget, `icon_button` trash; footer `icon_button` plus. Drag handle reorders. |
    | Struct | `theme::fold` with a nested grid |

    Row label = field name with `_` → space; hover text = `doc`.
    A value whose stored variant does not fit the kind is replaced by the default when
    edited and shown with a `theme::WARN` dot until then.
  - Stored fields that the schema no longer has: listed below under the weak label
    "unknown fields" with a trash button each. Never drop them silently.
  - No schema for `name`: a `theme::WARN` line "not registered by the game", the stored
    fields as read-only `readout` rows.
- Free properties (`properties_ui`): add `vec2`, `entity`, `list` to `PROPERTY_TYPES`
  with the same widgets (list elements are created as `float`; the element type can be
  changed per element through the existing type combo).

### Entity field widget (`fn entity_field(ui, value: &mut Option<EntityId>, catalog)`)

- A button as wide as the row: icon + entity name, or "none" in `TEXT_WEAK`, or
  "missing (id)" in `theme::WARN` when the id no longer exists.
- Click opens a popup with a search field and `theme::rows` of all entities (reuse the
  list popup used by `pick`); first entry "none".
- It is a drop target for the hierarchy's drag payload (`payload::<Moved>` in
  `ui/hierarchy.rs`): dropping a single entity sets the reference. Highlight with
  `theme::ACCENT` while a payload hovers.
- A small `icon_button` (`theme::icon::CROSSHAIR`) "select the referenced entity" →
  `Catalog::wish(Wish::Select(id))` (new `Wish` variant).

### Keeping references valid

- `Editor::paste`, `duplicate`, `duplicate_all`: after remapping `id`/`parent`, call
  `copy.visit_entities(..)` and replace ids found in the `ids` map; ids outside the
  copied set stay as they are.
- Deleting an entity does **not** clear references to it (undo must restore them); the
  inspector shows them as "missing".
- Converting entities into a prefab keeps internal references; references to entities
  outside become "missing".

### Viewport

`preview.rs::draw_markers`: for the selected entity draw a `gizmos.arrow` in
`theme::ACCENT` to every referenced entity (collect with `visit_entities`).

## Export

Nothing new: `ComponentDef::Game` is part of the map. `game.schema.ron` is not exported.
Asset references inside game components are found through `References`.

## Steps

1. Format: new `PropertyValue` variants, `GameComponentDef`, `ComponentDef::Game`,
   `schema.rs`, refs recursion, `visit_entities`. Follow conventions §4 so everything
   compiles (inspector shows a placeholder).
2. Runtime `game.rs`: registration, `kind_of`, `to_reflect`, `from_reflect` + unit tests.
3. Spawn integration + `MgeIndex` + spawn tests.
4. Schema export (`MGE_SCHEMA`) + test with a headless `App`.
5. Editor: load schema, add menu, `game_ui` for scalar kinds.
6. Entity field widget, remapping in paste/duplicate, viewport arrows.
7. List and struct widgets; free property types.
8. "Refresh Components" job.
9. Game: register one real component (`Generator { rate: f64, target: Option<Entity> }`)
   and use it.

## Tests

- format: `game_components_round_trip`, `nested_values_report_their_assets`,
  `visit_entities_reaches_lists_and_structs`.
- runtime `game.rs`: `kinds_match_the_field_types`, `a_struct_becomes_the_component`,
  `missing_fields_keep_their_default`, `unknown_fields_are_ignored`,
  `an_unknown_variant_keeps_the_default`, `the_schema_lists_defaults`.
- runtime `tests/spawn.rs`: `a_game_component_is_inserted`,
  `an_entity_reference_points_at_the_spawned_entity`, `the_root_indexes_its_entities`,
  `an_unregistered_component_is_skipped`.
- editor: `paste_keeps_references_inside_the_copy`,
  `paste_keeps_references_to_the_outside`, `adding_a_game_component_fills_defaults`,
  panel id tests still pass with a game component selected.

## Done when

- The game registers `Generator`; after "Refresh Components" it appears in "Add
  Component"; its fields are editable; the running game shows the component with those values.
- A reference set by drag and drop from the hierarchy arrives as the right `Entity`.
- Renaming a Rust field keeps the map loadable (old value appears under "unknown fields").

## Pitfalls

- `insert_reflect` panics when the type has neither `FromReflect` success nor
  `ReflectDefault`. Check `registration.data::<ReflectDefault>()` and
  `data::<ReflectComponent>()` in `register_game_component` and panic there with a clear
  message instead.
- Never store Bevy `Entity` values in files.
- `BTreeMap` iteration order is by name; always iterate the **schema** for display order.
- The type registry lock: take `registry.read()` once per spawn call, not per field.
- Enum variants are append-only in `PropertyValue` and `FieldKind` (postcard).
