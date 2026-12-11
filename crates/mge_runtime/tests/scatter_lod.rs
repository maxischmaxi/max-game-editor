use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::asset::LoadContext;
use bevy::camera::visibility::VisibilityRange;
use bevy::gltf::extensions::{
    ErasedGltfExtensionHandler, GltfExtensionHandler, GltfExtensionHandlers,
};
use bevy::gltf::gltf;
use bevy::prelude::*;
use mge_runtime::format::*;
use mge_runtime::prelude::*;
use mge_runtime::terrain::sync::TerrainScatter;

const MODEL: &str = "models/quad.gltf";
const LOD: &str = "models/quad.lod.ron";
const CELLS: u32 = 8;
const TILE_SIZE: f32 = 16.0;
/// Where the scattered quads switch to their coarse level.
const SWITCH: f32 = 100.0;
const PREFAB: &str = "prefabs/quad.prefab.ron";
const PREFAB_LOD: &str = "prefabs/quad.prefab.lod.ron";
/// Where a scattered prefab switches to the picture of itself.
const PICTURE: f32 = 300.0;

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

/// What the scattered quads are placed through.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Model,
    /// The model without detail levels.
    PlainModel,
    Prefab,
    /// A prefab that is drawn as a picture of itself from afar.
    PicturedPrefab,
    /// A prefab that has to be spawned as it is.
    TaggedPrefab,
    /// The same with a picture of itself from afar.
    TaggedPicturedPrefab,
}

/// A world with two scattered quads.
fn write_world(name: &str, source: Source) -> PathBuf {
    let prefab = matches!(
        source,
        Source::Prefab
            | Source::PicturedPrefab
            | Source::TaggedPrefab
            | Source::TaggedPicturedPrefab
    );
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);

    let mut tile = TerrainTile::flat(CELLS, 0.0);
    tile.instances = [(3.0, 3.0), (12.0, 12.0)]
        .map(|(x, z)| ScatterInstance {
            kind: 0,
            x,
            z,
            yaw: 0.0,
            scale: 1.0,
        })
        .to_vec();
    write(
        &root,
        "terrain/level.0_0.tile.bin",
        tile.to_bytes().unwrap(),
    );

    write_quad(&root);
    let mut lod = LodAssetDef::new(MODEL.into(), 0);
    lod.levels = vec![LodLevelDef {
        distance: SWITCH,
        source: LodSource::Auto(SimplifyDef::default()),
    }];
    write(&root, LOD, lod.to_ron().unwrap());
    let meshes = LodMeshesDef {
        source_stamp: SourceStamp::default(),
        levels: vec![vec![LodPartMesh {
            mesh: 0,
            primitive: 0,
            source_vertices: 4,
            keep: vec![0, 1, 2],
            indices: vec![0, 1, 2],
        }]],
    };
    write(&root, "models/quad.lodmesh.bin", meshes.to_bytes().unwrap());

    let mut quad = EntityDef::new(EntityId(1), "quad");
    quad.components = vec![
        ComponentDef::Model(ModelDef {
            source: MODEL.into(),
            scene: 0,
        }),
        ComponentDef::Lod(LodDef { asset: LOD.into() }),
    ];
    if matches!(source, Source::TaggedPrefab | Source::TaggedPicturedPrefab) {
        quad.tags = vec!["tree".into()];
    }
    let prefab_def = PrefabDef {
        entities: vec![quad],
        ..Default::default()
    };
    write(&root, PREFAB, prefab_def.to_ron().unwrap());
    // the quad stands in for the picture, it has a vertex more than the coarse level
    let mut pictures = LodAssetDef::new(PREFAB.into(), 0);
    pictures.levels = vec![LodLevelDef {
        distance: PICTURE,
        source: LodSource::Model {
            source: MODEL.into(),
            scene: 0,
        },
    }];
    write(&root, PREFAB_LOD, pictures.to_ron().unwrap());

    let map = MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: Vec::new(),
        terrain: Some(TerrainDef {
            tile_size: TILE_SIZE,
            cells: CELLS,
            tiles: vec![TerrainTileRef {
                coord: IVec2::ZERO,
                path: TerrainDef::tile_path("level", IVec2::ZERO),
            }],
            scatter: vec![ScatterKindDef {
                name: "quad".into(),
                source: Some(match prefab {
                    true => PREFAB.into(),
                    false => MODEL.into(),
                }),
                lod: match source {
                    Source::Model => Some(LOD.into()),
                    Source::PicturedPrefab | Source::TaggedPicturedPrefab => {
                        Some(PREFAB_LOD.into())
                    }
                    _ => None,
                },
                cull_distance: 0.0,
                ..Default::default()
            }],
            ..Default::default()
        }),
        sky: None,
        nav: Default::default(),
        sea: None,
    };
    write(&root, "maps/level.map.ron", map.to_ron().unwrap());
    let world = WorldDef {
        name: "test".into(),
        maps: vec![NamedRef {
            name: "level".into(),
            path: AssetRef::new("maps/level.map.ron"),
        }],
        prefabs: Vec::new(),
        materials: Vec::new(),
        documents: Vec::new(),
        default_map: Some("level".into()),
        collision_layers: vec!["default".into()],
        languages: vec!["en".into()],
        fallback_fonts: Vec::new(),
        compress_textures: true,
        audio: Default::default(),
        imports: Default::default(),
    };
    write(&root, "test.world.ron", world.to_ron().unwrap());
    root
}

/// Gives every glTF mesh a material, which the renderer does in a real app.
#[derive(Clone)]
struct Materials;

impl GltfExtensionHandler for Materials {
    fn dyn_clone(&self) -> Box<dyn ErasedGltfExtensionHandler> {
        Box::new(self.clone())
    }

    fn on_spawn_mesh_and_material(
        &mut self,
        _load_context: &mut LoadContext<'_>,
        _primitive: &gltf::Primitive,
        _mesh: &gltf::Mesh,
        _material: &gltf::Material,
        entity: &mut EntityWorldMut,
        _material_label: &str,
    ) {
        entity.insert(MeshMaterial3d(Handle::<StandardMaterial>::default()));
    }
}

/// The scattered meshes as vertex count and whether a range limits them.
fn drawn(app: &mut App) -> Vec<(Entity, usize, bool)> {
    let world = app.world_mut();
    let mut found: Vec<_> = world
        .query::<(Entity, &Mesh3d, Has<VisibilityRange>, &ChildOf)>()
        .iter(world)
        .filter(|(.., parent)| {
            // levels that wait for the camera to come back are kept hidden
            if world.get::<Visibility>(parent.parent()) == Some(&Visibility::Hidden) {
                return false;
            }
            let above = world.get::<ChildOf>(parent.parent()).map(ChildOf::parent);
            [Some(parent.parent()), above]
                .into_iter()
                .flatten()
                .any(|entity| world.get::<TerrainScatter>(entity).is_some())
        })
        .map(|(entity, mesh, ranged, _)| (entity, mesh.0.clone(), ranged))
        .collect();
    found.sort_by_key(|(entity, ..)| *entity);
    let meshes = world.resource::<Assets<Mesh>>();
    found
        .into_iter()
        .map(|(entity, mesh, ranged)| (entity, meshes.get(&mesh).unwrap().count_vertices(), ranged))
        .collect()
}

fn shape(app: &mut App) -> Vec<(usize, bool)> {
    let mut shape: Vec<_> = drawn(app)
        .into_iter()
        .map(|(_, vertices, ranged)| (vertices, ranged))
        .collect();
    shape.sort();
    shape
}

fn run_until(app: &mut App, mut done: impl FnMut(&mut App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Spawns the map with a camera `distance` away from the scattered tile.
fn spawn(name: &str, distance: f32) -> (App, Entity, Vec3) {
    spawn_world(name, distance, Source::Model)
}

fn spawn_world(name: &str, distance: f32, source: Source) -> (App, Entity, Vec3) {
    let root = write_world(name, source);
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
    .init_asset::<StandardMaterial>()
    .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
    // spawned scenes carry the materials the handler above put on them
    .register_type::<MeshMaterial3d<StandardMaterial>>();
    app.finish();
    app.cleanup();
    app.world_mut()
        .resource_mut::<GltfExtensionHandlers>()
        .0
        .write_blocking()
        .push(Box::new(Materials));
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app.world_mut().commands().spawn_map("level");

    run_until(&mut app, |app| {
        let world = app.world_mut();
        world
            .query::<&TerrainScatter>()
            .iter(world)
            .next()
            .is_some()
    });
    app.update();
    let world = app.world_mut();
    let holder = world
        .query_filtered::<&GlobalTransform, With<TerrainScatter>>()
        .single(world)
        .unwrap()
        .translation();
    let camera = world
        .spawn((
            Camera3d::default(),
            Transform::from_translation(holder + Vec3::X * distance),
        ))
        .id();
    // a prefab that is spawned as it is has its meshes further down
    if !matches!(source, Source::TaggedPrefab | Source::TaggedPicturedPrefab) {
        run_until(&mut app, |app| !drawn(app).is_empty());
    }
    for _ in 0..3 {
        app.update();
    }
    (app, camera, holder)
}

fn move_to(app: &mut App, camera: Entity, position: Vec3) {
    app.world_mut()
        .entity_mut(camera)
        .insert(Transform::from_translation(position));
    for _ in 0..4 {
        app.update();
    }
}

#[test]
fn a_tile_close_by_draws_full_detail_without_ranges() {
    let (mut app, ..) = spawn("scatter_lod_near", 0.0);
    assert_eq!(shape(&mut app), [(4, false), (4, false)]);
}

#[test]
fn a_tile_far_away_is_one_mesh_of_coarse_objects() {
    let (mut app, ..) = spawn("scatter_lod_far", 500.0);
    assert_eq!(shape(&mut app), [(6, false)]);
}

#[test]
fn without_merging_a_tile_far_away_draws_its_coarse_objects() {
    let (mut app, ..) = spawn("scatter_lod_unmerged", 500.0);
    app.world_mut().resource_mut::<LodSettings>().merge_scatter = false;
    for _ in 0..6 {
        app.update();
    }
    assert_eq!(shape(&mut app), [(3, false), (3, false)]);
}

#[test]
fn a_level_out_of_reach_waits_for_the_camera_to_come_back() {
    let (mut app, camera, holder) = spawn("scatter_lod_pool", SWITCH);
    let before = drawn(&mut app);
    assert_eq!(before.len(), 4);
    // a little further only the coarse level can be seen
    move_to(&mut app, camera, holder + Vec3::X * 129.0);
    assert_eq!(shape(&mut app), [(3, false), (3, false)]);
    move_to(&mut app, camera, holder + Vec3::X * SWITCH);
    assert_eq!(drawn(&mut app), before);
}

#[test]
fn a_scattered_prefab_uses_the_lod_of_its_model() {
    let (mut app, camera, holder) = spawn_world("scatter_lod_prefab", SWITCH, Source::Prefab);
    assert_eq!(
        shape(&mut app),
        [(3, true), (3, true), (4, true), (4, true)]
    );
    move_to(&mut app, camera, holder + Vec3::X * 500.0);
    assert_eq!(shape(&mut app), [(6, false)]);
    move_to(&mut app, camera, holder);
    assert_eq!(shape(&mut app), [(4, false), (4, false)]);
}

#[test]
fn a_tile_at_the_switch_fades_between_two_levels() {
    let (mut app, camera, holder) = spawn("scatter_lod_switch", SWITCH);
    assert_eq!(
        shape(&mut app),
        [(3, true), (3, true), (4, true), (4, true)]
    );
    let entities: Vec<Entity> = drawn(&mut app)
        .into_iter()
        .map(|(entity, ..)| entity)
        .collect();
    let world = app.world();
    let mut ranges = Vec::new();
    for entity in entities {
        let range = world.get::<VisibilityRange>(entity).unwrap();
        let range = (range.start_margin.clone(), range.end_margin.clone());
        if !ranges.contains(&range) {
            ranges.push(range);
        }
    }
    // both objects share the two ranges, which meet at the switch
    assert_eq!(ranges.len(), 2);
    assert!(ranges.contains(&(0.0..0.0, 100.0..110.0)));
    assert!(ranges.iter().any(|(start, _)| *start == (100.0..110.0)));

    // walking away leaves the coarse level behind, coming back the fine one
    move_to(&mut app, camera, holder + Vec3::X * 500.0);
    assert_eq!(shape(&mut app), [(6, false)]);
    move_to(&mut app, camera, holder);
    assert_eq!(shape(&mut app), [(4, false), (4, false)]);
}

#[test]
fn small_steps_leave_the_objects_alone() {
    let (mut app, camera, holder) = spawn("scatter_lod_steps", 80.0);
    let before = drawn(&mut app);
    assert_eq!(shape(&mut app), [(4, false), (4, false)]);
    for step in 1..=3 {
        move_to(
            &mut app,
            camera,
            holder + Vec3::X * (80.0 + step as f32 * 0.6),
        );
    }
    assert_eq!(drawn(&mut app), before);
}

#[test]
fn switched_off_every_object_keeps_full_detail() {
    let (mut app, ..) = spawn("scatter_lod_off", 500.0);
    app.world_mut().resource_mut::<LodSettings>().enabled = false;
    for _ in 0..4 {
        app.update();
    }
    // far away the objects are merged, with all of their vertices
    assert_eq!(shape(&mut app), [(8, false)]);
    app.world_mut().resource_mut::<LodSettings>().merge_scatter = false;
    for _ in 0..4 {
        app.update();
    }
    assert_eq!(shape(&mut app), [(4, false), (4, false)]);
}

#[test]
fn a_scattered_prefab_that_is_spawned_as_it_is_keeps_its_lod() {
    let (mut app, ..) = spawn_world("scatter_lod_whole", SWITCH, Source::TaggedPrefab);
    run_until(&mut app, |app| {
        let world = app.world_mut();
        world.query::<&LodLevel>().iter(world).count() >= 4
    });
    let world = app.world_mut();
    assert_eq!(world.query::<&ModelLod>().iter(world).count(), 2);
    let mut levels: Vec<u8> = world
        .query::<&LodLevel>()
        .iter(world)
        .map(|level| level.0)
        .collect();
    levels.sort();
    assert_eq!(levels, [0, 0, 1, 1]);
}

#[test]
fn objects_without_levels_are_one_mesh_from_a_distance_on() {
    let (mut app, camera, holder) = spawn_world("scatter_lod_plain", 0.0, Source::PlainModel);
    assert_eq!(shape(&mut app), [(4, false), (4, false)]);
    move_to(&mut app, camera, holder + Vec3::X * 500.0);
    assert_eq!(shape(&mut app), [(8, false)]);
    move_to(&mut app, camera, holder);
    assert_eq!(shape(&mut app), [(4, false), (4, false)]);

    app.world_mut().resource_mut::<LodSettings>().merge_distance = 0.0;
    move_to(&mut app, camera, holder + Vec3::X * 500.0);
    assert_eq!(shape(&mut app), [(4, false), (4, false)]);
}

#[test]
fn a_scattered_prefab_is_a_picture_of_itself_from_afar() {
    let (mut app, camera, holder) = spawn_world("scatter_lod_picture", 0.0, Source::PicturedPrefab);
    app.world_mut().resource_mut::<LodSettings>().merge_scatter = false;
    assert_eq!(shape(&mut app), [(4, false), (4, false)]);
    // up to the picture the model in the prefab switches its own levels
    move_to(&mut app, camera, holder + Vec3::X * SWITCH);
    assert_eq!(
        shape(&mut app),
        [(3, true), (3, true), (4, true), (4, true)]
    );
    move_to(&mut app, camera, holder + Vec3::X * 200.0);
    assert_eq!(shape(&mut app), [(3, false), (3, false)]);
    move_to(&mut app, camera, holder + Vec3::X * 1000.0);
    assert_eq!(shape(&mut app), [(4, false), (4, false)]);

    app.world_mut().resource_mut::<LodSettings>().merge_scatter = true;
    move_to(&mut app, camera, holder + Vec3::X * 1001.0);
    assert_eq!(shape(&mut app), [(8, false)]);
}

/// Vertices of every mesh with the distances it starts and stops to be drawn at.
fn ranges(app: &mut App) -> Vec<(usize, i32, i32)> {
    let world = app.world_mut();
    let found: Vec<(Handle<Mesh>, VisibilityRange)> = world
        .query::<(&Mesh3d, &VisibilityRange)>()
        .iter(world)
        .map(|(mesh, range)| (mesh.0.clone(), range.clone()))
        .collect();
    let meshes = world.resource::<Assets<Mesh>>();
    let round = |distance: f32| distance.min(9999.0).round() as i32;
    let mut ranges: Vec<_> = found
        .into_iter()
        .map(|(mesh, range)| {
            let vertices = meshes.get(&mesh).map_or(0, Mesh::count_vertices);
            (
                vertices,
                round(range.start_margin.start),
                round(range.end_margin.end),
            )
        })
        .collect();
    ranges.sort();
    ranges
}

#[test]
fn a_prefab_that_is_spawned_as_it_is_gives_way_to_its_picture() {
    let (mut app, ..) = spawn_world(
        "scatter_lod_whole_picture",
        SWITCH,
        Source::TaggedPicturedPrefab,
    );
    run_until(&mut app, |app| ranges(app).len() >= 6);
    for _ in 0..4 {
        app.update();
    }
    // the terrain has ranges of its own
    let objects: Vec<_> = ranges(&mut app)
        .into_iter()
        .filter(|(vertices, ..)| *vertices <= 4)
        .collect();
    // the model keeps its levels up to where the picture of the prefab takes over
    assert_eq!(
        objects,
        [
            (3, 100, 330),
            (3, 100, 330),
            (4, 0, 110),
            (4, 0, 110),
            (4, 300, 9999),
            (4, 300, 9999)
        ]
    );
}
