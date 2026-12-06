use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

/// A row of the generators table as the game reads it.
#[derive(Reflect, Default, Debug, Clone, PartialEq)]
struct GeneratorRow {
    id: String,
    name: String,
    cost: Growth,
    production: Big,
    /// The table has no such column.
    speed: f32,
}

/// Names of the tables that were announced.
#[derive(Resource, Default)]
struct Changed(Vec<String>);

fn write(root: &Path, file: &str, text: String) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn column(name: &str, kind: ColumnKind) -> ColumnDef {
    ColumnDef {
        name: name.into(),
        kind,
        doc: String::new(),
    }
}

fn generators(production: f64) -> TableDef {
    let cost = Growth::Exponential {
        base: Big::from(10.0),
        rate: 1.15,
    };
    TableDef {
        row_type: "GeneratorRow".into(),
        columns: vec![
            column("name", ColumnKind::String),
            column("cost", ColumnKind::Growth),
            column("production", ColumnKind::Big),
            column("unused", ColumnKind::Bool),
        ],
        rows: vec![
            RowDef {
                id: "farm".into(),
                cells: vec![
                    PropertyValue::String("Farm".into()),
                    PropertyValue::Growth(cost),
                    PropertyValue::Big(Big::from(production)),
                    PropertyValue::Bool(true),
                ],
            },
            RowDef {
                id: "mine".into(),
                // the last cell is missing, loading fills it in
                cells: vec![
                    PropertyValue::String("Mine".into()),
                    PropertyValue::Growth(cost),
                    PropertyValue::Int(8),
                ],
            },
        ],
    }
}

fn project(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("tables_{name}"));
    let _ = std::fs::remove_dir_all(&root);
    let world = WorldDef {
        name: "demo".into(),
        documents: vec![NamedRef {
            name: "generators".into(),
            path: "tables/generators.table.ron".into(),
        }],
        ..Default::default()
    };
    write(&root, "demo.world.ron", world.to_ron().unwrap());
    write(
        &root,
        "tables/generators.table.ron",
        generators(1.5).to_ron().unwrap(),
    );
    root
}

fn app(root: &Path) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: root.to_string_lossy().into_owned(),
            ..default()
        },
        MgePlugin::default(),
    ))
    .init_asset::<Mesh>()
    .init_asset::<StandardMaterial>()
    .init_resource::<Changed>()
    .register_table_row::<GeneratorRow>()
    .add_systems(
        Update,
        |mut changes: MessageReader<TableChanged>, mut changed: ResMut<Changed>| {
            changed
                .0
                .extend(changes.read().map(|change| change.table.clone()));
        },
    );
    let world = app.world().resource::<AssetServer>().load("demo.world.ron");
    app.insert_resource(ActiveWorld(world));
    app
}

/// Runs the app until the table was announced `count` times.
fn wait(app: &mut App, count: usize) {
    let start = Instant::now();
    while app.world().resource::<Changed>().0.len() < count {
        assert!(start.elapsed() < Duration::from_secs(10), "no table came");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn rows(app: &mut App) -> Vec<(String, GeneratorRow)> {
    app.world_mut()
        .run_system_once(|tables: Tables| tables.rows::<GeneratorRow>("generators"))
        .unwrap()
}

#[test]
fn a_listed_table_is_loaded() {
    let root = project("listed");
    let mut app = app(&root);
    wait(&mut app, 1);
    assert_eq!(app.world().resource::<Changed>().0, ["generators"]);
    let (ready, ids, production) = app
        .world_mut()
        .run_system_once(|tables: Tables| {
            let ids: Vec<String> = tables
                .all("generators")
                .iter()
                .map(|row| row.id().to_owned())
                .collect();
            let row = tables.row("generators", "mine").unwrap();
            (tables.ready(), ids, row.big("production"))
        })
        .unwrap();
    assert!(ready);
    assert_eq!(ids, ["farm", "mine"]);
    assert_eq!(production, Big::from(8.0));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn rows_become_structs() {
    let root = project("structs");
    let mut app = app(&root);
    wait(&mut app, 1);
    let rows = rows(&mut app);
    assert_eq!(rows.len(), 2);
    let (id, farm) = &rows[0];
    assert_eq!(id, "farm");
    assert_eq!(farm.name, "Farm");
    assert_eq!(farm.production, Big::from(1.5));
    assert_eq!(farm.cost.at(0), Big::from(10.0));
    // an int cell fills a big field
    assert_eq!(rows[1].1.production, Big::from(8.0));
    let mine = app
        .world_mut()
        .run_system_once(|tables: Tables| tables.typed::<GeneratorRow>("generators", "mine"))
        .unwrap();
    assert_eq!(mine.unwrap().name, "Mine");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_missing_column_keeps_the_default() {
    let root = project("missing");
    let mut app = app(&root);
    wait(&mut app, 1);
    let rows = rows(&mut app);
    assert_eq!(rows[0].1.speed, 0.0);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_id_field_is_filled() {
    let root = project("id");
    let mut app = app(&root);
    wait(&mut app, 1);
    let rows = rows(&mut app);
    assert_eq!(rows[0].1.id, "farm");
    assert_eq!(rows[1].1.id, "mine");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_changed_table_is_announced() {
    let root = project("changed");
    let mut app = app(&root);
    wait(&mut app, 1);
    // what the file watcher does once the editor saved
    write(
        &root,
        "tables/generators.table.ron",
        generators(99.0).to_ron().unwrap(),
    );
    app.world()
        .resource::<AssetServer>()
        .reload("tables/generators.table.ron");
    wait(&mut app, 2);
    assert_eq!(rows(&mut app)[0].1.production, Big::from(99.0));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_schema_lists_row_types() {
    let root = project("schema");
    let app = app(&root);
    let schema = mge_runtime::game::schema(app.world());
    let row = schema.row("GeneratorRow").unwrap();
    let names: Vec<&str> = row.fields.iter().map(|field| field.name.as_str()).collect();
    // the id is no column
    assert_eq!(names, ["name", "cost", "production", "speed"]);
    assert_eq!(row.fields[1].kind, FieldKind::Growth);
    assert_eq!(row.fields[2].kind, FieldKind::Big);
    let _ = std::fs::remove_dir_all(root);
}
