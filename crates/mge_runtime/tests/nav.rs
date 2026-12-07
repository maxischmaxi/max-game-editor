use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_format::NO_NEIGHBOUR;
use mge_runtime::prelude::*;

/// One fixed step.
const TICK: f32 = 1.0 / 64.0;

fn app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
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

/// A floor of unit squares from the origin, without the ones named.
fn ground(app: &mut App, width: u32, depth: u32, holes: &[(u32, u32)]) {
    let mut def = NavMeshDef {
        costs: vec![1.0],
        ..default()
    };
    for z in 0..=depth {
        for x in 0..=width {
            def.vertices.push(Vec3::new(x as f32, 0.0, z as f32));
        }
    }
    let there = |x: u32, z: u32| x < width && z < depth && !holes.contains(&(x, z));
    let number = |x: u32, z: u32| {
        let before = (0..z * width + x)
            .filter(|i| there(i % width, i / width))
            .count();
        if there(x, z) {
            before as u32
        } else {
            NO_NEIGHBOUR
        }
    };
    let corner = |x: u32, z: u32| z * (width + 1) + x;
    for z in 0..depth {
        for x in 0..width {
            if !there(x, z) {
                continue;
            }
            def.polygons.push(vec![
                corner(x, z),
                corner(x, z + 1),
                corner(x + 1, z + 1),
                corner(x + 1, z),
            ]);
            def.neighbours.push(vec![
                if x > 0 {
                    number(x - 1, z)
                } else {
                    NO_NEIGHBOUR
                },
                number(x, z + 1),
                number(x + 1, z),
                if z > 0 {
                    number(x, z - 1)
                } else {
                    NO_NEIGHBOUR
                },
            ]);
            def.areas.push(0);
        }
    }
    assert_eq!(def.problem(), None);
    app.world_mut().spawn(NavMesh::new(def));
}

fn agent(app: &mut App, at: Vec3) -> Entity {
    let agent = NavAgent::new(NavAgentDef {
        speed: 3.0,
        ..default()
    });
    app.world_mut()
        .spawn((agent, Transform::from_translation(at)))
        .id()
}

fn send(app: &mut App, entity: Entity, to: Vec3) {
    app.world_mut()
        .get_mut::<NavAgent>(entity)
        .unwrap()
        .go_to(to);
}

fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds / TICK).round() as usize {
        app.update();
    }
}

fn place(app: &App, entity: Entity) -> Vec3 {
    app.world().get::<Transform>(entity).unwrap().translation
}

type Seen = Arc<Mutex<Vec<Entity>>>;

/// Who arrived and who found no way.
fn watch(app: &mut App) -> (Seen, Seen) {
    let (arrived, failed) = (Seen::default(), Seen::default());
    let seen = arrived.clone();
    app.world_mut()
        .add_observer(move |event: On<Arrived>| seen.lock().unwrap().push(event.entity));
    let seen = failed.clone();
    app.world_mut()
        .add_observer(move |event: On<PathFailed>| seen.lock().unwrap().push(event.entity));
    (arrived, failed)
}

#[test]
fn an_agent_arrives() {
    let mut app = app();
    // a wall of holes with the only gap at the far side
    ground(&mut app, 8, 6, &[(4, 0), (4, 1), (4, 2), (4, 3), (4, 4)]);
    let (arrived, failed) = watch(&mut app);
    let walker = agent(&mut app, Vec3::new(0.5, 0.0, 0.5));
    let goal = Vec3::new(7.5, 0.0, 0.5);
    send(&mut app, walker, goal);

    run(&mut app, 1.0);
    let agent = app.world().get::<NavAgent>(walker).unwrap();
    assert!(agent.moving());
    assert!(agent.remaining() > 5.0, "{}", agent.remaining());
    assert_eq!(arrived.lock().unwrap().len(), 0);

    run(&mut app, 9.0);
    let at = place(&app, walker);
    assert!(at.distance(goal) < 0.25, "stands at {at}");
    assert_eq!(*arrived.lock().unwrap(), vec![walker]);
    assert!(failed.lock().unwrap().is_empty());
    let agent = app.world().get::<NavAgent>(walker).unwrap();
    assert!(!agent.moving());
    assert_eq!(agent.remaining(), 0.0);
}

#[test]
fn agents_do_not_stack() {
    let mut app = app();
    ground(&mut app, 8, 8, &[]);
    let (arrived, _) = watch(&mut app);
    let first = agent(&mut app, Vec3::new(0.5, 0.0, 4.0));
    let second = agent(&mut app, Vec3::new(7.5, 0.0, 4.0));
    let goal = Vec3::new(4.0, 0.0, 4.0);
    send(&mut app, first, goal);
    send(&mut app, second, goal);
    run(&mut app, 5.0);

    let (a, b) = (place(&app, first), place(&app, second));
    assert!(a.distance(b) > 0.3, "{a} and {b}");
    assert!(a.distance(goal) < 1.0 && b.distance(goal) < 1.0);
    assert_eq!(arrived.lock().unwrap().len(), 2);
}

#[test]
fn a_failed_path_reports_once() {
    let mut app = app();
    ground(&mut app, 5, 2, &[(2, 0), (2, 1)]);
    let (arrived, failed) = watch(&mut app);
    let start = Vec3::new(0.5, 0.0, 0.5);
    let walker = agent(&mut app, start);
    send(&mut app, walker, Vec3::new(4.5, 0.0, 0.5));
    run(&mut app, 3.0);

    assert_eq!(*failed.lock().unwrap(), vec![walker]);
    assert!(arrived.lock().unwrap().is_empty());
    assert_eq!(place(&app, walker), start);
    assert!(!app.world().get::<NavAgent>(walker).unwrap().moving());

    // asked again it tells again
    send(&mut app, walker, Vec3::new(4.5, 0.0, 1.5));
    run(&mut app, 1.0);
    assert_eq!(failed.lock().unwrap().len(), 2);
}

#[test]
fn an_agent_waits_for_the_mesh() {
    let mut app = app();
    let (arrived, failed) = watch(&mut app);
    let walker = agent(&mut app, Vec3::new(0.5, 0.0, 0.5));
    send(&mut app, walker, Vec3::new(3.5, 0.0, 0.5));
    run(&mut app, 1.0);
    assert!(failed.lock().unwrap().is_empty());

    ground(&mut app, 4, 1, &[]);
    run(&mut app, 3.0);
    assert_eq!(*arrived.lock().unwrap(), vec![walker]);
}

#[test]
fn a_stopped_agent_stands() {
    let mut app = app();
    ground(&mut app, 8, 1, &[]);
    let (arrived, _) = watch(&mut app);
    let walker = agent(&mut app, Vec3::new(0.5, 0.0, 0.5));
    send(&mut app, walker, Vec3::new(7.5, 0.0, 0.5));
    run(&mut app, 1.0);
    app.world_mut().get_mut::<NavAgent>(walker).unwrap().stop();
    let at = place(&app, walker);
    run(&mut app, 2.0);
    assert_eq!(place(&app, walker), at);
    assert!(arrived.lock().unwrap().is_empty());
}

/// With a character controller the agent steers the body.
#[cfg(feature = "avian3d")]
#[test]
fn an_agent_with_a_body_walks() {
    use avian3d::prelude::*;

    let mut app = app();
    ground(&mut app, 8, 6, &[(4, 0), (4, 1), (4, 2), (4, 3), (4, 4)]);
    app.world_mut().spawn((
        RigidBody::Static,
        Collider::cuboid(40.0, 1.0, 40.0),
        Transform::from_xyz(0.0, -0.5, 0.0),
    ));
    let (arrived, failed) = watch(&mut app);
    let walker = app
        .world_mut()
        .spawn((
            NavAgent::default(),
            CharacterController::new(CharacterControllerDef::default()),
            Transform::from_xyz(0.5, 0.1, 0.5),
        ))
        .id();
    let goal = Vec3::new(7.5, 0.0, 0.5);
    send(&mut app, walker, goal);
    run(&mut app, 12.0);

    let at = place(&app, walker);
    assert!(failed.lock().unwrap().is_empty());
    assert_eq!(*arrived.lock().unwrap(), vec![walker], "stands at {at}");
    assert!(at.with_y(0.0).distance(goal) < 0.5, "stands at {at}");
    let intent = app.world().get::<MoveIntent>(walker).unwrap();
    assert_eq!(intent.direction, Vec3::ZERO);
}
