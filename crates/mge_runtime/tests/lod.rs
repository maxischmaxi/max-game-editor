use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::camera::visibility::VisibilityRange;
use bevy::prelude::*;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

const MODEL: &str = "models/quad.gltf";
const LOD: &str = "models/quad.lod.ron";

fn write(root: &Path, file: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A quad of four vertices and two triangles.
fn write_quad(root: &Path) {
    let positions = [
        [0.0f32, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let mut buffer = Vec::new();
    for value in positions.iter().flatten() {
        buffer.extend_from_slice(&value.to_le_bytes());
    }
    for _ in 0..4 {
        for value in [0.0f32, 0.0, 1.0] {
            buffer.extend_from_slice(&value.to_le_bytes());
        }
    }
    for index in [0u16, 1, 2, 0, 2, 3] {
        buffer.extend_from_slice(&index.to_le_bytes());
    }
    write(root, "models/quad.bin", &buffer);
    let gltf = r#"{
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "name": "quad"}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1}, "indices": 2}]}],
        "buffers": [{"uri": "quad.bin", "byteLength": 108}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": 48},
            {"buffer": 0, "byteOffset": 48, "byteLength": 48},
            {"buffer": 0, "byteOffset": 96, "byteLength": 12}
        ],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3",
             "min": [0, 0, 0], "max": [1, 1, 0]},
            {"bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC3"},
            {"bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR"}
        ]
    }"#;
    write(root, MODEL, gltf);
}

fn lod() -> LodAssetDef {
    let mut def = LodAssetDef::new(MODEL.into(), 0);
    def.levels = vec![LodLevelDef {
        distance: 10.0,
        source: LodSource::Auto(SimplifyDef::default()),
    }];
    def
}

fn meshes(source_vertices: u32) -> LodMeshesDef {
    LodMeshesDef {
        source_stamp: SourceStamp::default(),
        levels: vec![vec![LodPartMesh {
            mesh: 0,
            primitive: 0,
            source_vertices,
            keep: vec![0, 1, 2],
            indices: vec![0, 1, 2],
        }]],
    }
}

fn write_world(name: &str, lod: &LodAssetDef, meshes: &LodMeshesDef) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    let world = WorldDef {
        name: "test".into(),
        maps: vec![NamedRef {
            name: "level".into(),
            path: AssetRef::new("maps/level.map.ron"),
        }],
        prefabs: Vec::new(),
        materials: Vec::new(),
        default_map: Some("level".into()),
        collision_layers: vec!["default".into()],
    };
    write(&root, "test.world.ron", world.to_ron().unwrap());

    let mut tree = EntityDef::new(EntityId(1), "tree");
    tree.transform.scale = Vec3::splat(2.0);
    tree.components = vec![
        ComponentDef::Model(ModelDef {
            source: MODEL.into(),
            scene: 0,
        }),
        ComponentDef::Lod(LodDef { asset: LOD.into() }),
    ];
    let map = MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: vec![tree],
        terrain: None,
    };
    write(&root, "maps/level.map.ron", map.to_ron().unwrap());

    write_quad(&root);
    write(&root, LOD, lod.to_ron().unwrap());
    write(&root, "models/quad.lodmesh.bin", meshes.to_bytes().unwrap());
    root
}

fn app(root: PathBuf) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: root.to_string_lossy().into_owned(),
            ..default()
        },
        TransformPlugin,
        bevy::world_serialization::WorldSerializationPlugin,
        bevy::gltf::GltfPlugin::default(),
        MgePlugin::default(),
    ))
    .init_asset::<Mesh>()
    .init_asset::<Image>()
    .init_asset::<StandardMaterial>();
    app.finish();
    app.cleanup();
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app.world_mut().commands().spawn_map("level");
    app
}

/// Mesh entities of each level, in the order of the levels.
fn levels(app: &mut App) -> Vec<Vec<Entity>> {
    let mut query = app.world_mut().query::<(Entity, &LodLevel)>();
    let mut levels: Vec<Vec<Entity>> = Vec::new();
    for (entity, level) in query.iter(app.world()) {
        let level = level.0 as usize;
        if levels.len() <= level {
            levels.resize(level + 1, Vec::new());
        }
        levels[level].push(entity);
    }
    levels
}

fn run_until(app: &mut App, done: impl Fn(&mut App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
    app.update();
}

fn range(app: &App, entity: Entity) -> Option<(std::ops::Range<f32>, std::ops::Range<f32>)> {
    app.world()
        .get::<VisibilityRange>(entity)
        .map(|range| (range.start_margin.clone(), range.end_margin.clone()))
}

fn visibility(app: &App, entity: Entity) -> Visibility {
    *app.world().get::<Visibility>(entity).unwrap()
}

#[test]
fn a_model_gets_a_mesh_for_every_level() {
    let root = write_world("a_model_gets_a_mesh_for_every_level", &lod(), &meshes(4));
    let mut app = app(root);
    run_until(&mut app, |app| levels(app).len() == 2);

    let levels = levels(&mut app);
    let (original, coarse) = (levels[0][0], levels[1][0]);
    let tree = app.world().get::<LodOf>(original).unwrap().0;
    assert_eq!(app.world().get::<LodOf>(coarse).unwrap().0, tree);
    assert_eq!(app.world().get::<LodCopyOf>(coarse).unwrap().0, original);
    let name = app.world().get::<Name>(coarse).unwrap();
    assert_eq!(name.as_str(), mge_runtime::LOD_MESH_NAME);

    // the copy sits next to the original and draws the kept triangle
    let parent = |entity| app.world().get::<ChildOf>(entity).unwrap().parent();
    assert_eq!(parent(coarse), parent(original));
    let mesh = app.world().get::<Mesh3d>(coarse).unwrap();
    let mesh = app
        .world()
        .resource::<Assets<Mesh>>()
        .get(mesh.id())
        .unwrap();
    assert_eq!(mesh.count_vertices(), 3);
    assert_eq!(mesh.indices().unwrap().len(), 3);

    // the model is scaled by two, so the switch at 10 happens at 20
    let (start, end) = range(&app, original).unwrap();
    assert_eq!((start, end.clone()), (0.0..0.0, 20.0..22.0));
    assert_eq!(range(&app, coarse).unwrap().0, end);
    assert_eq!(visibility(&app, coarse), Visibility::Inherited);

    // a bias pushes the switch out
    app.world_mut().resource_mut::<LodSettings>().bias = 2.0;
    app.update();
    app.update();
    assert_eq!(range(&app, original).unwrap().1, 40.0..44.0);

    // switched off only the original is left
    app.world_mut().resource_mut::<LodSettings>().enabled = false;
    app.update();
    app.update();
    assert!(range(&app, original).is_none());
    assert_eq!(visibility(&app, original), Visibility::Inherited);
    assert_eq!(visibility(&app, coarse), Visibility::Hidden);

    // a single model can be pinned to a level
    app.world_mut()
        .entity_mut(tree)
        .insert(LodOverride::Force(1));
    app.update();
    app.update();
    assert_eq!(visibility(&app, original), Visibility::Hidden);
    assert_eq!(visibility(&app, coarse), Visibility::Inherited);

    // without the lod the model is back to how it was loaded
    app.world_mut().entity_mut(tree).remove::<ModelLod>();
    app.update();
    app.update();
    assert!(app.world().get_entity(coarse).is_err());
    assert!(app.world().get::<LodLevel>(original).is_none());
    assert_eq!(visibility(&app, original), Visibility::Inherited);
}

#[test]
fn levels_of_a_changed_model_are_left_out() {
    let root = write_world("levels_of_a_changed_model_are_left_out", &lod(), &meshes(9));
    let mut app = app(root);
    run_until(&mut app, |app| !levels(app).is_empty());
    for _ in 0..5 {
        app.update();
    }
    let levels = levels(&mut app);
    assert_eq!(levels.len(), 1);
    // nothing takes over, so the original stays at every distance
    assert!(range(&app, levels[0][0]).is_none());
    assert_eq!(visibility(&app, levels[0][0]), Visibility::Inherited);
}
