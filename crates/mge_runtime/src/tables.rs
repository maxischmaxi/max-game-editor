//! Tables of the project: rows of balance data the game reads at runtime.
//!
//! The editor lists every table in the world, so they load with it and
//! reload when their file changes:
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use mge_runtime::prelude::*;
//! #[derive(Reflect, Default, Clone)]
//! struct GeneratorRow {
//!     /// Filled with the id of the row.
//!     id: String,
//!     name: String,
//!     base_cost: Growth,
//!     production: Big,
//! }
//!
//! #[derive(Resource, Default)]
//! struct Generators(Vec<GeneratorRow>);
//!
//! fn read(tables: Tables, mut generators: ResMut<Generators>) {
//!     generators.0 = tables
//!         .rows::<GeneratorRow>("generators")
//!         .into_iter()
//!         .map(|(_, row)| row)
//!         .collect();
//! }
//!
//! # let mut app = App::new();
//! app.register_table_row::<GeneratorRow>()
//!     .init_resource::<Generators>()
//!     .add_systems(Update, read.run_if(on_message::<TableChanged>));
//! ```
//!
//! Columns are matched to fields by name. A column the struct does not have
//! is ignored, a field without a column keeps its default.
//!
//! A string cell is handed over as written. One that names a text of the
//! game (`#shop.title`) is turned into the language of the player where it
//! is shown: interfaces do that on their own, code asks
//! [`Texts::resolve`](crate::text::Texts::resolve).

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext};
use bevy::ecs::system::SystemParam;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::reflect::{ReflectMut, Typed};
use mge_format::{PropertyValue, TableDef};
use mge_num::{Big, Growth, Modifier};

use crate::ActiveWorld;
use crate::assets::{MgeLoadError, MgeWorld, read_document};
use crate::paths::{resolve, world_root};

/// A loaded table.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct MgeTable {
    pub def: TableDef,
}

#[derive(TypePath, Default)]
pub struct MgeTableLoader;

impl AssetLoader for MgeTableLoader {
    type Asset = MgeTable;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _ctx: &mut LoadContext<'_>,
    ) -> Result<MgeTable, MgeLoadError> {
        let mut def: TableDef = read_document(reader).await?;
        def.repair();
        Ok(MgeTable { def })
    }

    fn extensions(&self) -> &[&str] {
        &["table.ron", "table.bin"]
    }
}

/// The tables of the active world by name. They stay loaded with it.
#[derive(Resource, Debug, Default)]
pub struct TableHandles(pub HashMap<String, Handle<MgeTable>>);

/// A table was loaded or its file changed.
#[derive(Message, Debug, Clone)]
pub struct TableChanged {
    pub table: String,
}

/// Loads the tables of the world. Part of [`crate::MgePlugin`].
pub struct TablePlugin;

impl Plugin for TablePlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<MgeTable>()
            .init_asset_loader::<MgeTableLoader>()
            .init_resource::<TableHandles>()
            .add_message::<TableChanged>()
            .add_systems(PreUpdate, (collect, announce).chain());
    }
}

/// Loads what the world lists, again whenever the world changes.
fn collect(
    active: Option<Res<ActiveWorld>>,
    worlds: Res<Assets<MgeWorld>>,
    mut changes: MessageReader<AssetEvent<MgeWorld>>,
    mut handles: ResMut<TableHandles>,
    mut loaded: Local<Option<AssetId<MgeWorld>>>,
    server: Res<AssetServer>,
) {
    let Some(active) = active else {
        return;
    };
    let id = active.0.id();
    let changed = changes.read().any(|change| match change {
        AssetEvent::Modified { id: changed } => *changed == id,
        _ => false,
    });
    if *loaded == Some(id) && !changed {
        return;
    }
    let Some(world) = worlds.get(id) else {
        return;
    };
    *loaded = Some(id);
    let old = std::mem::take(&mut handles.0);
    let root = world_root(active.0.path().unwrap_or(&world.root));
    for document in &world.def.documents {
        if document.path.document_kind() != Some("table") {
            continue;
        }
        // a handle that is kept does not reload its table
        let handle = match old.get(&document.name) {
            Some(handle) if handle.path() == Some(&resolve(&root, &document.path)) => {
                handle.clone()
            }
            _ => server.load(resolve(&root, &document.path)),
        };
        handles.0.insert(document.name.clone(), handle);
    }
}

fn announce(
    mut events: MessageReader<AssetEvent<MgeTable>>,
    handles: Res<TableHandles>,
    mut changes: MessageWriter<TableChanged>,
) {
    for event in events.read() {
        let (AssetEvent::LoadedWithDependencies { id } | AssetEvent::Modified { id }) = event
        else {
            continue;
        };
        let name = handles.0.iter().find(|(_, handle)| handle.id() == *id);
        if let Some((name, _)) = name {
            changes.write(TableChanged {
                table: name.clone(),
            });
        }
    }
}

/// Reads the tables of the active world.
#[derive(SystemParam)]
pub struct Tables<'w> {
    handles: Res<'w, TableHandles>,
    tables: Res<'w, Assets<MgeTable>>,
    registry: Res<'w, AppTypeRegistry>,
}

impl Tables<'_> {
    /// Whether the world is there and all of its tables are loaded.
    pub fn ready(&self) -> bool {
        self.handles
            .0
            .values()
            .all(|handle| self.tables.contains(handle))
    }

    pub fn get(&self, table: &str) -> Option<&TableDef> {
        let handle = self.handles.0.get(table)?;
        Some(&self.tables.get(handle)?.def)
    }

    pub fn row(&self, table: &str, id: &str) -> Option<Row<'_>> {
        let def = self.get(table)?;
        let index = def.rows.iter().position(|row| row.id == id)?;
        Some(Row { def, index })
    }

    /// All rows of a table in their order. Empty while it is not loaded.
    pub fn all(&self, table: &str) -> Vec<Row<'_>> {
        let Some(def) = self.get(table) else {
            return Vec::new();
        };
        (0..def.rows.len())
            .map(|index| Row { def, index })
            .collect()
    }

    /// All rows as `T` with their id, in the order of the table.
    pub fn rows<T: Reflect + Default + Typed>(&self, table: &str) -> Vec<(String, T)> {
        self.all(table)
            .iter()
            .map(|row| (row.id().to_owned(), self.read(row)))
            .collect()
    }

    /// One row as `T`.
    pub fn typed<T: Reflect + Default + Typed>(&self, table: &str, id: &str) -> Option<T> {
        Some(self.read(&self.row(table, id)?))
    }

    fn read<T: Reflect + Default + Typed>(&self, row: &Row) -> T {
        let registry = self.registry.read();
        let ids = HashMap::default();
        let mut value = T::default();
        let ReflectMut::Struct(target) = value.reflect_mut() else {
            return value;
        };
        for (column, cell) in row.def.columns.iter().zip(&row.def.rows[row.index].cells) {
            let Some(field) = target.field_mut(&column.name) else {
                continue;
            };
            if !crate::game::apply(field, cell, &registry, &ids) {
                warn_once!(
                    "the column {} does not fit the field of {}",
                    column.name,
                    T::short_type_path()
                );
            }
        }
        let id = target
            .field_mut("id")
            .and_then(|field| field.try_downcast_mut::<String>());
        if let Some(id) = id {
            *id = row.id().to_owned();
        }
        value
    }
}

/// One row of a table.
#[derive(Clone, Copy)]
pub struct Row<'a> {
    def: &'a TableDef,
    index: usize,
}

impl<'a> Row<'a> {
    pub fn id(&self) -> &'a str {
        &self.def.rows[self.index].id
    }

    /// The cell of a column, `None` when the table has no such column.
    pub fn get(&self, column: &str) -> Option<&'a PropertyValue> {
        let index = self.def.column(column)?;
        self.def.rows[self.index].cells.get(index)
    }

    fn miss<T: Default>(&self, column: &str) -> T {
        warn_once!("a table has no column {column} of the kind that was asked for");
        T::default()
    }

    pub fn bool(&self, column: &str) -> bool {
        match self.get(column) {
            Some(PropertyValue::Bool(value)) => *value,
            _ => self.miss(column),
        }
    }

    pub fn int(&self, column: &str) -> i64 {
        match self.get(column) {
            Some(PropertyValue::Int(value)) => *value,
            _ => self.miss(column),
        }
    }

    /// Int columns are read as well.
    pub fn float(&self, column: &str) -> f64 {
        match self.get(column) {
            Some(PropertyValue::Float(value)) => *value,
            Some(PropertyValue::Int(value)) => *value as f64,
            _ => self.miss(column),
        }
    }

    /// Int and float columns are read as well.
    pub fn big(&self, column: &str) -> Big {
        match self.get(column) {
            Some(PropertyValue::Big(value)) => *value,
            Some(PropertyValue::Float(value)) => Big::from(*value),
            Some(PropertyValue::Int(value)) => Big::from(*value),
            _ => self.miss(column),
        }
    }

    /// Text of a string, enum or row column.
    pub fn text(&self, column: &str) -> &'a str {
        match self.get(column) {
            Some(PropertyValue::String(value) | PropertyValue::Enum(value)) => value,
            _ => self.miss(column),
        }
    }

    /// A constant of zero when the column is missing.
    pub fn growth(&self, column: &str) -> Growth {
        match self.get(column) {
            Some(PropertyValue::Growth(value)) => *value,
            _ => self.miss(column),
        }
    }

    /// The modifiers of a modifier column or a list of them.
    pub fn modifiers(&self, column: &str) -> Vec<Modifier> {
        let modifier = |value: &PropertyValue| match value {
            PropertyValue::Modifier(value) => Some(value.clone()),
            _ => None,
        };
        match self.get(column) {
            Some(PropertyValue::Modifier(value)) => vec![value.clone()],
            Some(PropertyValue::List(items)) => items.iter().filter_map(modifier).collect(),
            _ => self.miss(column),
        }
    }
}
