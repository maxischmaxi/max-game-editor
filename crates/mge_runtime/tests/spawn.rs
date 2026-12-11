use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::ecs::system::RunSystemOnce;
use bevy::math::{Vec2, Vec3};
use bevy::prelude::*;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

const GROUND: EntityId = EntityId(1);
const LAMP: EntityId = EntityId(2);
const CRATE_A: EntityId = EntityId(3);
const CRATE_B: EntityId = EntityId(4);
const SIGN: EntityId = EntityId(5);

fn write(root: &Path, file: &str, text: String) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Put on entities by the map, the tests that need it register it.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component, Default)]
struct Pointer {
    target: Option<Entity>,
    strength: f32,
    label: String,
}

fn pointer(target: EntityId, strength: f64) -> ComponentDef {
    ComponentDef::Game(GameComponentDef {
        name: "Pointer".into(),
        fields: [
            ("target".to_owned(), PropertyValue::Entity(Some(target))),
            ("strength".to_owned(), PropertyValue::Float(strength)),
        ]
        .into(),
    })
}

fn crate_prefab() -> PrefabDef {
    let mut body = EntityDef::new(EntityId(1), "body");
    body.components = vec![
        ComponentDef::Mesh(MeshDef {
            shape: MeshShape::Cuboid { size: Vec3::ONE },
            material: Some(AssetRef::new("materials/wood.mat.ron")),
            cast_shadows: true,
        }),
        ComponentDef::Collider(ColliderDef::new(ColliderShape::Box { size: Vec3::ONE })),
        ComponentDef::RigidBody(RigidBodyDef {
            mass: MassDef::Explicit(12.0),
            ..RigidBodyDef::dynamic()
        }),
    ];
    let mut label = EntityDef::new(EntityId(2), "label");
    label.parent = Some(EntityId(1));
    label.transform = TransformDef::from_translation(Vec3::Y);
    // ids of a prefab are its own, 1 is the body here and the ground in the map
    label.components = vec![pointer(EntityId(1), 1.0)];
    PrefabDef {
        entities: vec![body, label],
        ..Default::default()
    }
}

fn level() -> MapDef {
    let mut ground = EntityDef::new(GROUND, "ground");
    ground.tags = vec!["walkable".into()];
    ground.components = vec![
        ComponentDef::Mesh(MeshDef {
            shape: MeshShape::Plane {
                size: Vec2::splat(20.0),
            },
            material: Some(AssetRef::new("materials/wood.mat.ron")),
            cast_shadows: false,
        }),
        ComponentDef::Collider(ColliderDef::new(ColliderShape::Box {
            size: Vec3::new(20.0, 0.1, 20.0),
        })),
    ];
    let mut lamp = EntityDef::new(LAMP, "lamp");
    lamp.components = vec![ComponentDef::Light(LightDef {
        kind: LightKind::Point {
            intensity: 1000.0,
            range: 10.0,
        },
        color: Rgba::WHITE,
        shadows: true,
    })];
    let instance = |id, name: &str, overrides| {
        let mut entity = EntityDef::new(id, name);
        entity.components = vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
            prefab: AssetRef::new("prefabs/crate.prefab.ron"),
            overrides,
        })];
        entity
    };
    let crate_a = instance(CRATE_A, "crate a", Vec::new());
    let crate_b = instance(
        CRATE_B,
        "crate b",
        vec![PrefabOverride {
            path: Vec::new(),
            target: EntityId(2),
            patch: OverridePatch::Transform(TransformDef::from_translation(Vec3::splat(3.0))),
        }],
    );
    let mut sign = EntityDef::new(SIGN, "sign");
    sign.parent = Some(GROUND);
    sign.properties
        .insert("text".into(), PropertyValue::String("hello".into()));
    sign.components = vec![
        pointer(LAMP, 2.5),
        ComponentDef::Game(GameComponentDef {
            name: "Ghost".into(),
            fields: Default::default(),
        }),
        ComponentDef::Marker(MarkerDef {
            kind: "info".into(),
            shape: MarkerShape::Sphere { radius: 2.0 },
            ..Default::default()
        }),
    ];
    MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: vec![ground, lamp, crate_a, crate_b, sign],
        terrain: None,
        sky: None,
        nav: Default::default(),
        sea: None,
    }
}

fn write_world(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    let named = |name: &str, path: &str| NamedRef {
        name: name.into(),
        path: AssetRef::new(path),
    };
    let world = WorldDef {
        name: "test".into(),
        maps: vec![named("level", "maps/level.map.ron")],
        prefabs: vec![named("crate", "prefabs/crate.prefab.ron")],
        materials: vec![named("wood", "materials/wood.mat.ron")],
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
    write(&root, "maps/level.map.ron", level().to_ron().unwrap());
    write(
        &root,
        "prefabs/crate.prefab.ron",
        crate_prefab().to_ron().unwrap(),
    );
    let wood = MaterialDef::Standard(StandardMaterialDef::default());
    write(&root, "materials/wood.mat.ron", wood.to_ron().unwrap());
    root
}

#[derive(Resource, Default)]
struct Ready {
    maps: u32,
    prefabs: u32,
}

fn app(root: PathBuf) -> App {
    app_with(root, MgePlugin::default())
}

fn app_with(root: PathBuf, plugin: MgePlugin) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: root.to_string_lossy().into_owned(),
            ..default()
        },
        plugin,
    ))
    .init_asset::<Mesh>()
    .init_asset::<StandardMaterial>()
    .init_resource::<Ready>()
    .add_observer(|_: On<MapReady>, mut ready: ResMut<Ready>| ready.maps += 1)
    .add_observer(|_: On<PrefabReady>, mut ready: ResMut<Ready>| ready.prefabs += 1);
    app
}

fn run_until(app: &mut App, done: impl Fn(&Ready) -> bool) {
    let start = Instant::now();
    while !done(app.world().resource::<Ready>()) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
    app.update();
}

fn find(app: &mut App, name: &str) -> Vec<Entity> {
    let mut query = app.world_mut().query::<(Entity, &Name)>();
    query
        .iter(app.world())
        .filter(|(_, own)| own.as_str() == name)
        .map(|(entity, _)| entity)
        .collect()
}

#[test]
fn spawns_map_by_name() {
    let mut app = app(write_world("spawns_map_by_name"));
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    let root = app.world_mut().commands().spawn_map("level").id();
    run_until(&mut app, |ready| ready.maps == 1);

    // 5 map entities + 2 entities for each of the 2 crate instances
    let mut entities = app.world_mut().query::<&MgeEntity>();
    assert_eq!(entities.iter(app.world()).count(), 9);
    assert!(app.world().get::<MgeSpawned>(root).is_some());
    assert_eq!(app.world().get::<MapInfo>(root).unwrap().kind, MapKind::D3);

    let ground = find(&mut app, "ground")[0];
    let sign = find(&mut app, "sign")[0];
    assert_eq!(app.world().get::<ChildOf>(ground).unwrap().parent(), root);
    assert_eq!(app.world().get::<ChildOf>(sign).unwrap().parent(), ground);
    assert!(app.world().get::<Tags>(ground).unwrap().has("walkable"));
    assert_eq!(app.world().get::<MgeColliders>(ground).unwrap().0.len(), 1);
    assert!(app.world().get::<MgeRigidBody>(ground).is_none());
    assert_eq!(
        app.world().get::<Properties>(sign).unwrap().get("text"),
        Some(&PropertyValue::String("hello".into()))
    );
    let lamp = find(&mut app, "lamp")[0];
    assert!(app.world().get::<PointLight>(lamp).is_some());

    // both instances share mesh and material so they can be batched
    let bodies = find(&mut app, "body");
    assert_eq!(bodies.len(), 2);
    let mesh = |entity| app.world().get::<Mesh3d>(entity).unwrap().0.id();
    let material = |entity| {
        app.world()
            .get::<MeshMaterial3d<StandardMaterial>>(entity)
            .unwrap()
            .0
            .id()
    };
    assert_eq!(mesh(bodies[0]), mesh(bodies[1]));
    assert_eq!(material(bodies[0]), material(bodies[1]));
    assert_eq!(material(bodies[0]), material(ground));
    let body = app.world().get::<MgeRigidBody>(bodies[0]).unwrap();
    assert_eq!(body.0.kind, BodyKind::Dynamic);
    assert_eq!(body.0.mass, MassDef::Explicit(12.0));

    // the override only moves the label of crate b
    let mut labels: Vec<f32> = find(&mut app, "label")
        .into_iter()
        .map(|entity| app.world().get::<Transform>(entity).unwrap().translation.x)
        .collect();
    labels.sort_by(f32::total_cmp);
    assert_eq!(labels, [0.0, 3.0]);

    // despawning the root unloads the map
    app.world_mut().entity_mut(root).despawn();
    assert_eq!(entities.iter(app.world()).count(), 0);
}

#[test]
fn a_reloaded_map_reports_ready_again() {
    let mut app = app(write_world("a_reloaded_map_reports_ready_again"));
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    let root = app.world_mut().commands().spawn_map("level").id();
    run_until(&mut app, |ready| ready.maps == 1);

    // a change of the asset is what the file watcher causes after a save
    let handle = app.world().get::<MapRoot>(root).unwrap().0.clone();
    {
        let mut maps = app.world_mut().resource_mut::<Assets<MgeMap>>();
        let mut map = maps.get_mut(&handle).unwrap();
        let lamp = map
            .def
            .entities
            .iter_mut()
            .find(|entity| entity.name == "lamp");
        lamp.unwrap().name = "lantern".to_owned();
    }
    run_until(&mut app, |ready| ready.maps == 2);

    assert!(find(&mut app, "lamp").is_empty());
    assert_eq!(find(&mut app, "lantern").len(), 1);
    // nothing of the first spawn is left behind
    let mut entities = app.world_mut().query::<&MgeEntity>();
    assert_eq!(entities.iter(app.world()).count(), 9);
}

fn spawn_level(name: &str) -> (App, Entity) {
    let mut app = app(write_world(name));
    app.register_game_component::<Pointer>();
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    let root = app.world_mut().commands().spawn_map("level").id();
    run_until(&mut app, |ready| ready.maps == 1);
    (app, root)
}

#[test]
fn a_marker_is_spawned_without_a_mesh() {
    let (mut app, _) = spawn_level("a_marker_is_spawned_without_a_mesh");
    let sign = find(&mut app, "sign")[0];
    let marker = app.world().get::<Marker>(sign).unwrap();
    assert_eq!(marker.kind, "info");
    assert_eq!(marker.shape, MarkerShape::Sphere { radius: 2.0 });
    assert!(app.world().get::<Mesh3d>(sign).is_none());
    assert!(app.world().get::<Children>(sign).is_none());

    // one more frame so the transforms reached the marker
    app.update();
    let found = app
        .world_mut()
        .run_system_once(|markers: Markers| {
            let (entity, transform) = markers.first("info")?;
            let inside = markers.contains(entity, transform.translation() + Vec3::X);
            let outside = markers.contains(entity, transform.translation() + Vec3::X * 3.0);
            Some((entity, inside, outside, markers.all("nothing").count()))
        })
        .unwrap();
    assert_eq!(found, Some((sign, true, false, 0)));
}

#[test]
fn a_game_component_is_inserted() {
    let (mut app, _) = spawn_level("a_game_component_is_inserted");
    let sign = find(&mut app, "sign")[0];
    let pointer = app.world().get::<Pointer>(sign).unwrap();
    assert_eq!(pointer.strength, 2.5);
    // not in the map, so the default stays
    assert_eq!(pointer.label, "");
}

#[test]
fn an_entity_reference_points_at_the_spawned_entity() {
    let (mut app, _) = spawn_level("an_entity_reference_points_at_the_spawned_entity");
    let sign = find(&mut app, "sign")[0];
    let lamp = find(&mut app, "lamp")[0];
    assert_eq!(app.world().get::<Pointer>(sign).unwrap().target, Some(lamp));

    // inside a prefab the ids mean the entities of that instance
    let labels = find(&mut app, "label");
    assert_eq!(labels.len(), 2);
    for label in labels {
        let body = app.world().get::<ChildOf>(label).unwrap().parent();
        assert_eq!(app.world().get::<Name>(body).unwrap().as_str(), "body");
        assert_eq!(
            app.world().get::<Pointer>(label).unwrap().target,
            Some(body)
        );
    }
}

#[test]
fn the_root_indexes_its_entities() {
    let (mut app, root) = spawn_level("the_root_indexes_its_entities");
    let lamp = find(&mut app, "lamp")[0];
    let index = app.world().get::<MgeIndex>(root).unwrap();
    assert_eq!(index.0.len(), 5);
    assert_eq!(index.get(LAMP), Some(lamp));
    assert_eq!(index.get(EntityId(99)), None);

    // an instance has an index of its own
    let crate_a = index.get(CRATE_A).unwrap();
    let inner = app.world().get::<MgeIndex>(crate_a).unwrap();
    assert_eq!(inner.0.len(), 2);
    let body = inner.get(EntityId(1)).unwrap();
    assert_eq!(app.world().get::<Name>(body).unwrap().as_str(), "body");
}

#[test]
fn single_entities_are_spawned_again() {
    let (mut app, root) = spawn_level("single_entities_are_spawned_again");
    let ground = find(&mut app, "ground")[0];
    let lamp = find(&mut app, "lamp")[0];
    let sign = find(&mut app, "sign")[0];
    let crate_a = app
        .world()
        .get::<MgeIndex>(root)
        .unwrap()
        .get(CRATE_A)
        .unwrap();

    // changed without an event, so the map as a whole stays as it is
    let handle = app.world().get::<MapRoot>(root).unwrap().0.clone();
    let rename = |app: &mut App, change: &dyn Fn(&mut MapDef)| {
        let mut maps = app.world_mut().resource_mut::<Assets<MgeMap>>();
        change(&mut maps.get_mut_untracked(&handle).unwrap().def);
    };
    rename(&mut app, &|def| {
        let lamp = def.entities.iter_mut().find(|entity| entity.id == LAMP);
        lamp.unwrap().name = "lantern".to_owned();
    });
    Respawn::request(&mut app.world_mut().commands().entity(root), vec![LAMP]);
    for _ in 0..5 {
        app.update();
    }

    assert_eq!(app.world().resource::<Ready>().maps, 1);
    assert!(find(&mut app, "lamp").is_empty());
    let lantern = find(&mut app, "lantern")[0];
    assert_ne!(lantern, lamp);
    // what refers to it came again as well and points at the new one
    let again = find(&mut app, "sign")[0];
    assert_ne!(again, sign);
    assert_eq!(
        app.world().get::<Pointer>(again).unwrap().target,
        Some(lantern)
    );
    assert_eq!(app.world().get::<ChildOf>(again).unwrap().parent(), ground);
    // the rest was not touched
    assert_eq!(find(&mut app, "ground"), vec![ground]);
    let index = app.world().get::<MgeIndex>(root).unwrap();
    assert_eq!(index.0.len(), 5);
    assert_eq!(index.get(LAMP), Some(lantern));
    assert_eq!(index.get(CRATE_A), Some(crate_a));
    assert!(app.world().get::<Respawn>(root).is_none());
    let mut entities = app.world_mut().query::<&MgeEntity>();
    assert_eq!(entities.iter(app.world()).count(), 9);

    // an entity the map no longer has goes away
    rename(&mut app, &|def| {
        def.entities.retain(|entity| entity.id != SIGN)
    });
    Respawn::request(&mut app.world_mut().commands().entity(root), vec![SIGN]);
    for _ in 0..5 {
        app.update();
    }
    assert!(find(&mut app, "sign").is_empty());
    assert_eq!(find(&mut app, "lantern"), vec![lantern]);
    let index = app.world().get::<MgeIndex>(root).unwrap();
    assert_eq!(index.0.len(), 4);
    assert_eq!(index.get(SIGN), None);
    assert_eq!(entities.iter(app.world()).count(), 8);
}

#[test]
fn a_map_is_spawned_over_several_frames() {
    let root = write_world("a_map_is_spawned_over_several_frames");
    let mut level = level();
    for id in 100..160 {
        let mut stone = EntityDef::new(EntityId(id), "stone");
        // the first ones hang on entities that come later
        stone.parent = (id < 110).then_some(EntityId(id + 40));
        level.entities.push(stone);
    }
    write(&root, "maps/level.map.ron", level.to_ron().unwrap());
    let mut app = app_with(
        root,
        MgePlugin {
            // nothing fits, so the parts shrink down to a single entity
            spawn_budget: Some(Duration::ZERO),
            ..default()
        },
    );
    app.register_game_component::<Pointer>();
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    let root = app.world_mut().commands().spawn_map("level").id();

    let start = Instant::now();
    let mut steps = Vec::new();
    while app.world().resource::<Ready>().maps == 0 {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        app.update();
        if let Some(spawning) = app.world().get::<MapSpawning>(root) {
            assert_eq!(spawning.total, 65);
            assert!(app.world().get::<MgeSpawned>(root).is_none());
            steps.push(spawning.done);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    app.update();

    assert!(steps.len() > 5, "{steps:?}");
    assert!(steps.is_sorted_by(|a, b| a < b), "{steps:?}");
    assert_eq!(app.world().resource::<Ready>().maps, 1);
    assert!(app.world().get::<MapSpawning>(root).is_none());
    assert!(app.world().get::<MgeSpawned>(root).is_some());
    let index = app.world().get::<MgeIndex>(root).unwrap().clone();
    assert_eq!(index.0.len(), 65);
    // 5 of the level, 2 in each of the 2 crates, 60 stones
    let mut entities = app.world_mut().query::<&MgeEntity>();
    assert_eq!(entities.iter(app.world()).count(), 69);
    // references and parents were known before their entities were filled
    let sign = find(&mut app, "sign")[0];
    let lamp = find(&mut app, "lamp")[0];
    assert_eq!(app.world().get::<Pointer>(sign).unwrap().target, Some(lamp));
    let stone = index.get(EntityId(100)).unwrap();
    let parent = app.world().get::<ChildOf>(stone).unwrap().parent();
    assert_eq!(Some(parent), index.get(EntityId(140)));
    // nothing empty is left under the root
    let children = app.world().get::<Children>(root).unwrap();
    assert!(
        children
            .iter()
            .all(|child| app.world().get::<MgeEntity>(child).is_some())
    );
}

#[test]
fn scenery_comes_and_goes_with_the_anchor() {
    let root = write_world("scenery_comes_and_goes_with_the_anchor");
    let mut level = level();
    level.settings.streaming = Some(StreamingDef {
        radius: 50.0,
        margin: 10.0,
        cell: 20.0,
    });
    let mut near = EntityDef::new(EntityId(100), "near stone");
    near.transform.translation = Vec3::new(5.0, 0.0, 5.0);
    let mut far = EntityDef::new(EntityId(101), "far stone");
    far.transform.translation = Vec3::new(500.0, 0.0, 0.0);
    let mut pebble = EntityDef::new(EntityId(102), "far pebble");
    pebble.parent = Some(far.id);
    level.entities.extend([near, far, pebble]);
    write(&root, "maps/level.map.ron", level.to_ron().unwrap());
    let mut app = app(root);
    app.register_game_component::<Pointer>();
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    let anchor = app
        .world_mut()
        .spawn((StreamAnchor, GlobalTransform::IDENTITY))
        .id();
    let map = app.world_mut().commands().spawn_map("level").id();
    run_until(&mut app, |ready| ready.maps == 1);
    app.update();

    // the tagged ground is no scenery, it is always there
    assert_eq!(find(&mut app, "ground").len(), 1);
    assert_eq!(find(&mut app, "near stone").len(), 1);
    assert!(find(&mut app, "far stone").is_empty());
    let index = app.world().get::<MgeIndex>(map).unwrap();
    assert!(index.0.contains_key(&EntityId(100)));
    assert!(!index.0.contains_key(&EntityId(101)));

    *app.world_mut().get_mut::<GlobalTransform>(anchor).unwrap() =
        GlobalTransform::from_translation(Vec3::new(500.0, 0.0, 0.0));
    app.update();
    app.update();
    assert!(find(&mut app, "near stone").is_empty());
    assert_eq!(find(&mut app, "far stone").len(), 1);
    let pebble = find(&mut app, "far pebble");
    assert_eq!(pebble.len(), 1);
    let stone = find(&mut app, "far stone")[0];
    assert_eq!(
        app.world().get::<ChildOf>(pebble[0]).unwrap().parent(),
        stone
    );
    let index = app.world().get::<MgeIndex>(map).unwrap();
    assert!(!index.0.contains_key(&EntityId(100)));
    assert_eq!(index.0.get(&EntityId(102)), Some(&pebble[0]));
    assert_eq!(find(&mut app, "ground").len(), 1);
}

#[test]
fn an_unregistered_component_is_skipped() {
    // nothing is registered here, the map still spawns whole
    let mut app = app(write_world("an_unregistered_component_is_skipped"));
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app.world_mut().commands().spawn_map("level");
    run_until(&mut app, |ready| ready.maps == 1);
    let sign = find(&mut app, "sign")[0];
    assert!(app.world().get::<Pointer>(sign).is_none());
    assert_eq!(find(&mut app, "label").len(), 2);
}

#[test]
fn spawns_prefab_by_name() {
    #[derive(Component)]
    struct Player;

    let mut app = app(write_world("spawns_prefab_by_name"));
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    let root = app
        .world_mut()
        .commands()
        .spawn_prefab("crate", Transform::from_xyz(1.0, 2.0, 3.0))
        .insert(Player)
        .id();
    let missing = app
        .world_mut()
        .commands()
        .spawn_prefab("nope", Transform::IDENTITY)
        .id();
    run_until(&mut app, |ready| ready.prefabs == 1);

    assert!(app.world().get::<Player>(root).is_some());
    assert_eq!(
        app.world().get::<Transform>(root).unwrap().translation,
        Vec3::new(1.0, 2.0, 3.0)
    );
    let body = find(&mut app, "body")[0];
    assert_eq!(app.world().get::<ChildOf>(body).unwrap().parent(), root);
    assert!(app.world().get::<MgeFailed>(missing).is_some());
}

#[cfg(feature = "avian3d")]
#[test]
fn bridges_to_avian() {
    use avian3d::prelude::*;

    let mut app = app(write_world("bridges_to_avian"));
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app.world_mut().commands().spawn_map("level");
    run_until(&mut app, |ready| ready.maps == 1);

    // a collider without a rigid body stands still
    let ground = find(&mut app, "ground")[0];
    assert!(app.world().get::<Collider>(ground).is_some());
    assert_eq!(
        app.world().get::<RigidBody>(ground),
        Some(&RigidBody::Static)
    );
    assert!(app.world().get::<TransformInterpolation>(ground).is_none());

    let body = find(&mut app, "body")[0];
    assert_eq!(
        app.world().get::<RigidBody>(body),
        Some(&RigidBody::Dynamic)
    );
    assert!(app.world().get::<TransformInterpolation>(body).is_some());
    assert_eq!(app.world().get::<Mass>(body).unwrap().0, 12.0);
    assert!(app.world().get::<NoAutoMass>(body).is_some());
    assert!(app.world().get::<Collider>(body).is_some());
    assert!(app.world().get::<LinearVelocity>(body).is_some());

    assert_eq!(
        app.world().resource::<Gravity>().0,
        Vec3::new(0.0, -9.81, 0.0)
    );
}

#[cfg(feature = "avian3d")]
#[test]
fn baked_colliders_become_avian_colliders() {
    use avian3d::prelude::*;
    use bevy::math::IVec3;

    let root = write_world("baked_colliders_become_avian_colliders");
    let shape = |geometry| BakedShape {
        origin: ShapeOrigin::Part(0),
        pose: TransformDef::IDENTITY,
        geometry,
        bone: None,
    };
    let mut collider = ColliderAssetDef::new("models/rock.glb".into(), 0);
    collider.baked = vec![
        shape(BakedGeometry::Box { size: Vec3::ONE }),
        shape(BakedGeometry::Hull {
            points: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z],
            indices: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        }),
        shape(BakedGeometry::Trimesh {
            vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Z],
            indices: vec![[0, 1, 2]],
        }),
        shape(BakedGeometry::Voxels {
            size: 0.5,
            origin: Vec3::ZERO,
            cells: vec![IVec3::ZERO, IVec3::X],
        }),
    ];
    write(
        &root,
        "models/rock.collider.ron",
        collider.to_ron().unwrap(),
    );

    let mut map = level();
    let mut rock = EntityDef::new(EntityId(50), "rock");
    rock.components = vec![ComponentDef::Collider(ColliderDef::new(
        ColliderShape::Baked {
            asset: AssetRef::new("models/rock.collider.ron"),
        },
    ))];
    map.entities.push(rock);
    write(&root, "maps/level.map.ron", map.to_ron().unwrap());

    let mut app = app(root);
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app.world_mut().commands().spawn_map("level");
    run_until(&mut app, |ready| ready.maps == 1);

    // the two convex shapes share a compound, the mesh and the voxels stand alone
    let rock = find(&mut app, "rock")[0];
    let mut pieces = app.world_mut().query::<(&ChildOf, &Collider)>();
    let pieces = pieces
        .iter(app.world())
        .filter(|(child, _)| child.parent() == rock)
        .count();
    assert_eq!(pieces, 3);
}

#[cfg(feature = "avian3d")]
#[test]
fn baked_colliders_follow_their_bones() {
    use avian3d::prelude::*;

    let root = write_world("baked_colliders_follow_their_bones");
    let shape = |bone: Option<&str>, y| BakedShape {
        origin: ShapeOrigin::Part(0),
        pose: TransformDef::from_translation(Vec3::new(0.0, y, 0.0)),
        geometry: BakedGeometry::Sphere { radius: 0.25 },
        bone: bone.map(str::to_owned),
    };
    let mut collider = ColliderAssetDef::new("models/hero.glb".into(), 0);
    collider.bones = vec![BoneRestDef {
        name: "arm".into(),
        pose: TransformDef::from_translation(Vec3::Y),
    }];
    collider.baked = vec![
        shape(None, 0.0),
        shape(None, 0.5),
        shape(Some("arm"), 1.5),
        // the file knows no rest of this bone, the shape stands still
        shape(Some("tail"), 3.0),
    ];
    write(
        &root,
        "models/hero.collider.ron",
        collider.to_ron().unwrap(),
    );

    let mut map = level();
    let mut hero = EntityDef::new(EntityId(51), "hero");
    hero.components = vec![ComponentDef::Collider(ColliderDef::new(
        ColliderShape::Baked {
            asset: AssetRef::new("models/hero.collider.ron"),
        },
    ))];
    map.entities.push(hero);
    write(&root, "maps/level.map.ron", map.to_ron().unwrap());

    let mut app = app(root);
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app.world_mut().commands().spawn_map("level");
    run_until(&mut app, |ready| ready.maps == 1);

    // one compound of everything that stands still, and one collider per bone
    let hero = find(&mut app, "hero")[0];
    let mut pieces = app
        .world_mut()
        .query::<(Entity, &ChildOf, &Collider, Option<&MgeBoneFollow>)>();
    let pieces: Vec<_> = pieces
        .iter(app.world())
        .filter(|(_, child, ..)| child.parent() == hero)
        .map(|(entity, _, _, follow)| (entity, follow.map(|follow| follow.bone.clone())))
        .collect();
    assert_eq!(pieces.len(), 2);
    let following: Vec<_> = pieces.iter().filter(|(_, bone)| bone.is_some()).collect();
    assert_eq!(following.len(), 1);
    let (arm, bone) = following[0];
    assert_eq!(bone.as_deref(), Some("arm"));

    // the model arrives with the bone lifted and turned
    let turn = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    let pose = Transform::from_xyz(0.0, 2.0, 0.0).with_rotation(turn);
    app.world_mut()
        .spawn((Name::new("arm"), pose, ChildOf(hero)));
    app.update();
    let at = app.world().get::<Transform>(*arm).unwrap().translation;
    assert!(at.abs_diff_eq(Vec3::new(-0.5, 2.0, 0.0), 1e-5), "{at}");
}
