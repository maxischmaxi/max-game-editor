use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

/// One fixed step.
const TICK: f32 = 1.0 / 64.0;

fn app_at(root: Option<&Path>) -> App {
    let mut app = App::new();
    let assets = match root {
        Some(root) => AssetPlugin {
            file_path: root.to_string_lossy().into_owned(),
            ..default()
        },
        None => AssetPlugin::default(),
    };
    app.add_plugins((
        MinimalPlugins,
        assets,
        TransformPlugin,
        bevy::world_serialization::WorldSerializationPlugin,
        bevy::gltf::GltfPlugin::default(),
        MgePlugin::default(),
    ))
    .init_asset::<Mesh>()
    .init_asset::<Image>()
    .init_asset::<StandardMaterial>()
    .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        TICK,
    )));
    #[cfg(feature = "avian3d")]
    app.add_plugins(avian3d::prelude::PhysicsPlugins::default());
    app.finish();
    app.cleanup();
    app
}

fn app() -> App {
    app_at(None)
}

/// A square floor from the origin.
fn ground(app: &mut App, size: f32) {
    let def = NavMeshDef {
        vertices: vec![
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, size),
            Vec3::new(size, 0.0, size),
            Vec3::new(size, 0.0, 0.0),
        ],
        polygons: vec![vec![0, 1, 2, 3]],
        neighbours: vec![vec![NO_NEIGHBOUR; 4]],
        areas: vec![0],
        costs: vec![1.0],
    };
    assert_eq!(def.problem(), None);
    app.world_mut().spawn(NavMesh::new(def));
}

fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds / TICK).round() as usize {
        app.update();
    }
}

fn place(app: &App, entity: Entity) -> Vec3 {
    app.world().get::<Transform>(entity).unwrap().translation
}

fn mind(app: &App, entity: Entity) -> &MgeBehavior {
    app.world().get::<MgeBehavior>(entity).unwrap()
}

fn node(kind: BehaviorKind, children: &[u32]) -> BehaviorNodeDef {
    BehaviorNodeDef {
        children: children.to_vec(),
        ..BehaviorNodeDef::new(kind)
    }
}

fn tree(nodes: Vec<BehaviorNodeDef>) -> BehaviorDef {
    BehaviorDef {
        keys: Vec::new(),
        nodes,
        root: 0,
    }
}

fn sequence() -> BehaviorKind {
    BehaviorKind::Sequence { reactive: false }
}

fn wait(seconds: f32) -> BehaviorKind {
    BehaviorKind::Wait {
        seconds,
        spread: 0.0,
    }
}

fn set(key: &str, value: SetValue) -> BehaviorKind {
    BehaviorKind::Set {
        key: key.to_owned(),
        value,
    }
}

fn check(key: &str, test: KeyTest) -> BehaviorKind {
    BehaviorKind::Check {
        key: key.to_owned(),
        test,
    }
}

fn move_to(key: &str, reach: f32) -> BehaviorKind {
    BehaviorKind::MoveTo {
        key: key.to_owned(),
        reach,
    }
}

fn action(name: &str) -> BehaviorKind {
    BehaviorKind::Action {
        name: name.to_owned(),
        argument: String::new(),
    }
}

fn walker(app: &mut App, at: Vec3, behavior: MgeBehavior) -> Entity {
    let agent = NavAgent::new(NavAgentDef {
        speed: 3.0,
        ..default()
    });
    app.world_mut()
        .spawn((agent, Transform::from_translation(at), behavior))
        .id()
}

type Names = Arc<Mutex<Vec<String>>>;

/// The actions that started and the ones the tree turned away from.
fn watch(app: &mut App) -> (Names, Names) {
    let (started, stopped) = (Names::default(), Names::default());
    let seen = started.clone();
    app.world_mut()
        .add_observer(move |event: On<BehaviorAction>| {
            seen.lock().unwrap().push(event.name.clone());
        });
    let seen = stopped.clone();
    app.world_mut()
        .add_observer(move |event: On<BehaviorActionStopped>| {
            seen.lock().unwrap().push(event.name.clone());
        });
    (started, stopped)
}

#[test]
fn a_sequence_walks_then_waits() {
    let mut app = app();
    ground(&mut app, 20.0);
    let def = tree(vec![
        node(sequence(), &[1, 2, 3, 4]),
        node(move_to("goal", 0.0), &[]),
        node(set("there", SetValue::Bool(true)), &[]),
        node(wait(1.0), &[]),
        node(set("rested", SetValue::Bool(true)), &[]),
    ]);
    let goal = Vec3::new(10.0, 0.0, 4.0);
    let behavior = MgeBehavior::from_def(def).with("goal", goal);
    let entity = walker(&mut app, Vec3::new(2.0, 0.0, 4.0), behavior);

    run(&mut app, 1.0);
    assert!(
        !mind(&app, entity).flag("there"),
        "eight metres take longer"
    );
    assert!(place(&app, entity).x > 3.0, "it is on its way");
    run(&mut app, 2.5);
    assert!(mind(&app, entity).flag("there"));
    assert!(place(&app, entity).distance(goal) < 0.5);
    assert!(!mind(&app, entity).flag("rested"), "it still waits");
    run(&mut app, 1.0);
    assert!(mind(&app, entity).flag("rested"));
}

#[test]
fn a_reactive_selector_lets_the_first_child_take_over() {
    let mut app = app();
    ground(&mut app, 20.0);
    let def = tree(vec![
        node(BehaviorKind::Selector { reactive: true }, &[1, 4]),
        node(sequence(), &[2, 3]),
        node(check("alarm", KeyTest::Is(true)), &[]),
        node(move_to("home", 0.0), &[]),
        node(move_to("far", 0.0), &[]),
    ]);
    let (home, far) = (Vec3::new(1.0, 0.0, 10.0), Vec3::new(19.0, 0.0, 10.0));
    let behavior = MgeBehavior::from_def(def)
        .with("home", home)
        .with("far", far);
    let entity = walker(&mut app, Vec3::new(10.0, 0.0, 10.0), behavior);

    run(&mut app, 1.0);
    let before = place(&app, entity).x;
    assert!(before > 11.0, "it walks away: {before}");
    let asked: Vec<u32> = mind(&app, entity).trace().map(|(node, _)| node).collect();
    assert_eq!(asked, vec![0, 1, 2, 4]);

    app.world_mut()
        .get_mut::<MgeBehavior>(entity)
        .unwrap()
        .set("alarm", true);
    run(&mut app, 1.0);
    assert!(place(&app, entity).x < before, "it turned around");
    run(&mut app, 5.0);
    assert!(place(&app, entity).distance(home) < 0.5);
}

#[test]
fn it_follows_somebody_who_moves() {
    let mut app = app();
    ground(&mut app, 30.0);
    let prey = app
        .world_mut()
        .spawn(Transform::from_xyz(10.0, 0.0, 5.0))
        .id();
    let def = tree(vec![
        node(BehaviorKind::Repeat { times: 0 }, &[1]),
        node(move_to("prey", 1.5), &[]),
    ]);
    let behavior = MgeBehavior::from_def(def).with("prey", prey);
    let hunter = walker(&mut app, Vec3::new(2.0, 0.0, 5.0), behavior);

    run(&mut app, 3.0);
    let gap = place(&app, hunter).distance(place(&app, prey));
    assert!(gap < 1.6 && gap > 1.0, "it stops in reach: {gap}");

    app.world_mut()
        .get_mut::<Transform>(prey)
        .unwrap()
        .translation = Vec3::new(10.0, 0.0, 25.0);
    run(&mut app, 8.0);
    let gap = place(&app, hunter).distance(place(&app, prey));
    assert!(gap < 1.6, "it went after it: {gap}");

    // somebody who is gone is nobody
    app.world_mut().despawn(prey);
    run(&mut app, 0.5);
    let asked: Vec<_> = mind(&app, hunter).trace().collect();
    assert!(asked.contains(&(1, BehaviorStatus::Failed)), "{asked:?}");
}

#[test]
fn an_action_waits_for_the_game() {
    let mut app = app();
    let (started, stopped) = watch(&mut app);
    let def = tree(vec![
        node(BehaviorKind::Selector { reactive: true }, &[1, 3]),
        node(sequence(), &[2]),
        node(check("stop", KeyTest::Is(true)), &[]),
        node(sequence(), &[4, 5]),
        node(action("bark"), &[]),
        node(set("barked", SetValue::Bool(true)), &[]),
    ]);
    let entity = app.world_mut().spawn(MgeBehavior::from_def(def)).id();

    run(&mut app, 0.5);
    assert_eq!(*started.lock().unwrap(), vec!["bark"]);
    assert!(mind(&app, entity).acting("bark"));
    assert!(!mind(&app, entity).flag("barked"));

    let mut behavior = app.world_mut().get_mut::<MgeBehavior>(entity).unwrap();
    behavior.finish("bark", true);
    run(&mut app, 0.1);
    assert!(mind(&app, entity).flag("barked"));
    // the tree was through and started over
    assert_eq!(started.lock().unwrap().len(), 2);
    assert!(stopped.lock().unwrap().is_empty());

    let mut behavior = app.world_mut().get_mut::<MgeBehavior>(entity).unwrap();
    behavior.set("stop", true);
    run(&mut app, 0.1);
    assert_eq!(*stopped.lock().unwrap(), vec!["bark"]);
    assert!(!mind(&app, entity).acting("bark"));
}

/// Counts how often the action `count` started, each one is done at once.
fn counted(app: &mut App) -> Arc<Mutex<u32>> {
    let count = Arc::new(Mutex::new(0));
    let seen = count.clone();
    app.world_mut().add_observer(
        move |event: On<BehaviorAction>, mut minds: Query<&mut MgeBehavior>| {
            if event.name == "count" {
                *seen.lock().unwrap() += 1;
                minds.get_mut(event.entity).unwrap().finish("count", true);
            }
        },
    );
    count
}

#[test]
fn repeat_and_cooldown_count() {
    let mut app = app();
    let count = counted(&mut app);
    // three times, then a second of rest before the next three
    let def = tree(vec![
        node(BehaviorKind::Cooldown { seconds: 1.0 }, &[1]),
        node(BehaviorKind::Repeat { times: 3 }, &[2]),
        node(action("count"), &[]),
    ]);
    app.world_mut().spawn(MgeBehavior::from_def(def));
    run(&mut app, 0.5);
    assert_eq!(*count.lock().unwrap(), 3);
    run(&mut app, 0.3);
    assert_eq!(*count.lock().unwrap(), 3, "it cools down");
    run(&mut app, 0.7);
    assert_eq!(*count.lock().unwrap(), 6);
}

#[test]
fn a_time_limit_ends_what_takes_too_long() {
    let mut app = app();
    let (started, stopped) = watch(&mut app);
    let def = tree(vec![
        node(sequence(), &[1, 4]),
        node(BehaviorKind::Succeed, &[2]),
        node(BehaviorKind::TimeLimit { seconds: 0.5 }, &[3]),
        node(action("forever"), &[]),
        node(set("after", SetValue::Bool(true)), &[]),
    ]);
    let entity = app.world_mut().spawn(MgeBehavior::from_def(def)).id();
    run(&mut app, 0.3);
    assert!(stopped.lock().unwrap().is_empty());
    assert!(!mind(&app, entity).flag("after"));
    run(&mut app, 0.3);
    assert_eq!(stopped.lock().unwrap().len(), 1);
    assert!(mind(&app, entity).flag("after"));
    assert!(started.lock().unwrap().len() >= 2, "it starts over");
}

#[test]
fn parallel_ends_with_the_first_or_with_all() {
    let mut app = app();
    let (_, stopped) = watch(&mut app);
    let both = |until| {
        tree(vec![
            node(sequence(), &[1, 4]),
            node(BehaviorKind::Parallel { until }, &[2, 3]),
            node(wait(0.5), &[]),
            node(action("forever"), &[]),
            node(set("after", SetValue::Bool(true)), &[]),
        ])
    };
    let any = app
        .world_mut()
        .spawn(MgeBehavior::from_def(both(ParallelEnd::Any)))
        .id();
    let all = app
        .world_mut()
        .spawn(MgeBehavior::from_def(both(ParallelEnd::All)))
        .id();
    run(&mut app, 1.0);
    assert!(mind(&app, any).flag("after"), "the wait was enough");
    assert!(!mind(&app, all).flag("after"), "the action never ends");
    assert!(!stopped.lock().unwrap().is_empty(), "the other was ended");
    let held: Vec<_> = mind(&app, all).trace().collect();
    assert!(held.contains(&(1, BehaviorStatus::Running)), "{held:?}");
    assert!(
        !held.iter().any(|(node, _)| *node == 2),
        "done is not asked again: {held:?}"
    );
}

#[test]
fn checks_read_the_blackboard() {
    let mut app = app();
    let here = Vec3::new(1.0, 0.0, 1.0);
    let cases = [
        ("n", KeyTest::Greater(2.0), true),
        ("n", KeyTest::Less(2.0), false),
        ("i", KeyTest::Equals(7), true),
        ("i", KeyTest::Greater(6.5), true),
        ("t", KeyTest::Text("red".to_owned()), true),
        ("t", KeyTest::Text("blue".to_owned()), false),
        ("p", KeyTest::Nearer(5.0), true),
        ("p", KeyTest::Further(5.0), false),
        ("p", KeyTest::Set, true),
        ("nothing", KeyTest::Unset, true),
        ("nothing", KeyTest::Is(false), false),
        ("b", KeyTest::Is(false), true),
    ];
    let mut entities = Vec::new();
    for (key, test, _) in &cases {
        let def = BehaviorDef {
            keys: vec![
                KeyDef {
                    name: "n".to_owned(),
                    kind: KeyKind::Float(3.0),
                },
                KeyDef {
                    name: "i".to_owned(),
                    kind: KeyKind::Int(7),
                },
                KeyDef {
                    name: "t".to_owned(),
                    kind: KeyKind::Text("red".to_owned()),
                },
                KeyDef {
                    name: "p".to_owned(),
                    kind: KeyKind::Point(Some(Vec3::new(4.0, 0.0, 1.0))),
                },
                KeyDef {
                    name: "b".to_owned(),
                    kind: KeyKind::Bool(false),
                },
            ],
            nodes: vec![
                node(sequence(), &[1, 2]),
                node(check(key, test.clone()), &[]),
                node(set("passed", SetValue::Here), &[]),
            ],
            root: 0,
        };
        let behavior = MgeBehavior::from_def(def);
        entities.push(
            app.world_mut()
                .spawn((behavior, Transform::from_translation(here)))
                .id(),
        );
    }
    run(&mut app, 0.1);
    for (entity, (key, test, wanted)) in entities.iter().zip(&cases) {
        let passed = mind(&app, *entity).point("passed");
        assert_eq!(passed.is_some(), *wanted, "{key} {test:?}");
        if let Some(passed) = passed {
            assert!(passed.distance(here) < 0.01);
        }
    }
}

#[test]
fn it_picks_places_to_wander_to() {
    let mut app = app();
    ground(&mut app, 20.0);
    let def = tree(vec![
        node(BehaviorKind::Repeat { times: 0 }, &[1]),
        node(sequence(), &[2, 3]),
        node(
            BehaviorKind::PickPlace {
                key: "spot".to_owned(),
                radius: 6.0,
            },
            &[],
        ),
        node(move_to("spot", 0.0), &[]),
    ]);
    let start = Vec3::new(10.0, 0.0, 10.0);
    let entity = walker(&mut app, start, MgeBehavior::from_def(def));
    let mut spots = Vec::new();
    for _ in 0..12 {
        run(&mut app, 1.0);
        let spot = mind(&app, entity)
            .point("spot")
            .expect("a place was picked");
        if spots.last() != Some(&spot) {
            spots.push(spot);
        }
    }
    assert!(spots.len() >= 3, "it keeps going: {spots:?}");
    assert!(place(&app, entity).distance(start) > 0.5);
}

#[test]
fn pausing_ends_what_runs() {
    let mut app = app();
    ground(&mut app, 20.0);
    let def = tree(vec![node(move_to("goal", 0.0), &[])]);
    let behavior = MgeBehavior::from_def(def).with("goal", Vec3::new(18.0, 0.0, 2.0));
    let entity = walker(&mut app, Vec3::new(2.0, 0.0, 2.0), behavior);
    run(&mut app, 1.0);
    app.world_mut()
        .get_mut::<MgeBehavior>(entity)
        .unwrap()
        .paused = true;
    run(&mut app, 0.2);
    let stood = place(&app, entity);
    run(&mut app, 1.0);
    assert!(place(&app, entity).distance(stood) < 0.01, "it stands");
    app.world_mut()
        .get_mut::<MgeBehavior>(entity)
        .unwrap()
        .paused = false;
    run(&mut app, 1.0);
    assert!(place(&app, entity).x > stood.x + 1.0, "it goes on");
}

fn write(root: &Path, file: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn a_map_gives_a_tree_to_an_entity() {
    const TREE: &str = "assets/ai/guard.behavior.ron";
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("behavior_map");
    let _ = std::fs::remove_dir_all(&root);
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

    let def = BehaviorDef {
        keys: vec![
            KeyDef {
                name: "friend".to_owned(),
                kind: KeyKind::Entity,
            },
            KeyDef {
                name: "calm".to_owned(),
                kind: KeyKind::Bool(false),
            },
            KeyDef {
                name: "tries".to_owned(),
                kind: KeyKind::Int(3),
            },
        ],
        nodes: vec![
            node(sequence(), &[1, 2]),
            node(check("friend", KeyTest::Nearer(10.0)), &[]),
            node(set("met", SetValue::Bool(true)), &[]),
        ],
        root: 0,
    };
    write(&root, TREE, def.to_ron().unwrap());

    let mut guard = EntityDef::new(EntityId(1), "guard");
    guard.components = vec![ComponentDef::Behavior(BehaviorRefDef {
        asset: TREE.into(),
        values: [
            (
                "friend".to_owned(),
                PropertyValue::Entity(Some(EntityId(2))),
            ),
            ("calm".to_owned(), PropertyValue::Bool(true)),
        ]
        .into(),
    })];
    let mut friend = EntityDef::new(EntityId(2), "friend");
    friend.transform.translation = Vec3::new(3.0, 0.0, 0.0);
    let map = MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: vec![guard, friend],
        terrain: None,
        sky: None,
        nav: Default::default(),
        sea: None,
    };
    write(&root, "maps/level.map.ron", map.to_ron().unwrap());

    let mut app = app_at(Some(&root));
    let world: Handle<MgeWorld> = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app.world_mut().commands().spawn_map("level");

    let find = |app: &mut App, id: u64| {
        let mut query = app.world_mut().query::<(Entity, &MgeEntity)>();
        (query.iter(app.world()))
            .find(|(_, entity)| entity.id == EntityId(id))
            .map(|(entity, _)| entity)
    };
    let start = Instant::now();
    let guard = loop {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
        let Some(guard) = find(&mut app, 1) else {
            continue;
        };
        let behavior = app.world().get::<MgeBehavior>(guard);
        if behavior.is_some_and(|behavior| behavior.flag("met")) {
            break guard;
        }
    };
    let friend = find(&mut app, 2).unwrap();
    let behavior = mind(&app, guard);
    assert_eq!(behavior.entity("friend"), Some(friend));
    assert!(behavior.flag("calm"), "the map wins over the tree");
    assert_eq!(
        behavior.number("tries"),
        Some(3.0),
        "the tree fills the rest"
    );
}
