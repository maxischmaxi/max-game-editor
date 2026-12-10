//! A client that walks ahead of the server, and what the others see of it.

use std::time::Duration;

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_net::prelude::*;
use mge_net::{NetCharacter, Predicted, Prediction, exchange};
use mge_runtime::prelude::*;

const TICK: f32 = 1.0 / 64.0;

fn body() -> impl Bundle {
    (
        CharacterController::new(CharacterControllerDef::default()),
        Health::new(100.0),
        Weapon {
            rate: 0.0,
            ..default()
        },
    )
}

/// A character that walks on through the others.
fn pusher() -> impl Bundle {
    let def = CharacterControllerDef {
        push_force: 1.0,
        ..default()
    };
    (
        CharacterController::new(def),
        Health::new(100.0),
        Weapon {
            rate: 0.0,
            ..default()
        },
    )
}

/// A floor that moves, on the server and on a client.
fn platform() -> impl Bundle {
    (RigidBody::Kinematic, Collider::cuboid(6.0, 1.0, 6.0))
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        TransformPlugin,
        bevy::world_serialization::WorldSerializationPlugin,
        bevy::gltf::GltfPlugin::default(),
        MgePlugin::default(),
        PhysicsPlugins::default(),
        NetPlugin {
            config: NetConfig {
                game: "test".into(),
                ..default()
            },
        },
    ))
    .init_asset::<Mesh>()
    .init_asset::<Image>()
    .init_asset::<StandardMaterial>()
    .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        TICK,
    )))
    .replicate_smooth::<Transform>()
    .replicate::<Health>()
    // what a prefab does in a game: a client builds the body itself
    .add_observer(
        |add: On<Add<NetSpawn>>,
         spawns: Query<&NetSpawn>,
         server: Option<Res<NetServer>>,
         mut commands: Commands| {
            if server.is_some() {
                return;
            }
            match spawns.get(add.entity).map(|spawn| spawn.prefab.as_str()) {
                Ok("platform") => commands.entity(add.entity).insert(platform()),
                Ok("pusher") => commands.entity(add.entity).insert(pusher()),
                _ => commands.entity(add.entity).insert(body()),
            };
        },
    );
    app.world_mut().spawn((
        RigidBody::Static,
        Collider::cuboid(200.0, 1.0, 200.0),
        Transform::from_xyz(0.0, -0.5, 0.0),
    ));
    app.finish();
    app.cleanup();
    app
}

fn server() -> App {
    let mut app = app();
    app.insert_resource(NetServer::local());
    app
}

fn client(server: &mut App, id: u64, ping: u64) -> App {
    let mut app = app();
    let mut link = server
        .world_mut()
        .resource_mut::<NetServer>()
        .local_client(id);
    link.simulate_ping(Duration::from_millis(ping));
    app.insert_resource(link);
    app
}

fn run(server: &mut App, clients: &mut [&mut App], frames: usize) {
    for _ in 0..frames {
        server.update();
        for client in clients.iter_mut() {
            exchange(server, client);
            client.update();
            exchange(server, client);
        }
    }
}

/// A character of the server, steered by `owner` or by the server itself.
fn character(server: &mut App, owner: Option<u64>, at: Vec3) -> Entity {
    let world = server.world_mut();
    let entity = world
        .spawn((
            NetSpawn::new(""),
            NetCharacter,
            body(),
            Transform::from_translation(at),
        ))
        .id();
    if let Some(owner) = owner {
        world.entity_mut(entity).insert(NetOwner(owner));
    }
    entity
}

fn spawned(app: &App, id: u32) -> Entity {
    let entities = app.world().resource::<NetEntities>();
    entities.get(NetId::Spawned(id)).expect("it was spawned")
}

fn place(app: &App, entity: Entity) -> Vec3 {
    app.world().get::<Transform>(entity).unwrap().translation
}

fn walk(app: &mut App, entity: Entity, direction: Vec3) {
    let mut intent = app.world_mut().get_mut::<MoveIntent>(entity).unwrap();
    intent.direction = direction;
}

fn stats(app: &App) -> Prediction {
    *app.world().resource::<Prediction>()
}

#[test]
fn a_client_walks_at_once_and_ends_where_the_server_does() {
    let mut server = server();
    let mut one = client(&mut server, 1, 200);
    let there = character(&mut server, Some(1), Vec3::new(2.0, 0.0, 3.0));
    run(&mut server, &mut [&mut one], 90);
    let here = spawned(&one, 1);
    assert!(one.world().get::<Predicted>(here).is_some());
    assert!(place(&one, here).distance(place(&server, there)) < 0.01);

    // the server hears of it a tenth of a second later
    let start = place(&server, there);
    walk(&mut one, here, Vec3::X);
    run(&mut server, &mut [&mut one], 4);
    assert!(
        place(&one, here).x > start.x + 0.01,
        "{}",
        place(&one, here)
    );
    assert_eq!(place(&server, there), start);

    run(&mut server, &mut [&mut one], 40);
    one.world_mut().get_mut::<MoveIntent>(here).unwrap().jump = true;
    run(&mut server, &mut [&mut one], 12);
    assert!(
        place(&one, here).y > 0.1,
        "it jumped: {}",
        place(&one, here)
    );
    run(&mut server, &mut [&mut one], 60);
    walk(&mut one, here, Vec3::ZERO);
    run(&mut server, &mut [&mut one], 90);

    let (ours, theirs) = (place(&one, here), place(&server, there));
    assert!(theirs.x > start.x + 3.0, "{theirs}");
    assert!(ours.distance(theirs) < 0.01, "{ours} and {theirs}");
    assert_eq!(stats(&one).corrections, 0, "{:?}", stats(&one));
}

#[test]
fn the_server_has_the_last_word() {
    let mut server = server();
    let mut one = client(&mut server, 1, 100);
    let there = character(&mut server, Some(1), Vec3::ZERO);
    run(&mut server, &mut [&mut one], 90);
    let here = spawned(&one, 1);
    walk(&mut one, here, Vec3::X);
    run(&mut server, &mut [&mut one], 30);
    assert_eq!(stats(&one).corrections, 0);

    // something only the server knows of moved it
    let mut to = place(&server, there);
    to.z = 5.0;
    CharacterController::teleport(&mut server.world_mut().commands(), there, to);
    server.world_mut().flush();
    run(&mut server, &mut [&mut one], 30);
    walk(&mut one, here, Vec3::ZERO);
    run(&mut server, &mut [&mut one], 60);

    let (ours, theirs) = (place(&one, here), place(&server, there));
    assert!((theirs.z - 5.0).abs() < 0.01, "{theirs}");
    assert!(ours.distance(theirs) < 0.01, "{ours} and {theirs}");
    let stats = stats(&one);
    assert_eq!(stats.corrections, 1, "{stats:?}");
    assert!((stats.error - 5.0).abs() < 0.1, "{stats:?}");
}

#[test]
fn somebody_else_moves_evenly_and_a_little_late() {
    let mut server = server();
    let mut one = client(&mut server, 1, 100);
    let mut two = client(&mut server, 2, 100);
    let there = character(&mut server, Some(1), Vec3::ZERO);
    run(&mut server, &mut [&mut one, &mut two], 90);
    let (here, seen) = (spawned(&one, 1), spawned(&two, 1));
    assert!(two.world().get::<Predicted>(seen).is_none());
    assert!(two.world().get::<Puppet>(seen).is_some());

    walk(&mut one, here, Vec3::X);
    run(&mut server, &mut [&mut one, &mut two], 60);
    let speed = CharacterControllerDef::default().speed;
    let mut last = place(&two, seen).x;
    let mut moved = 0;
    for _ in 0..64 {
        run(&mut server, &mut [&mut one, &mut two], 1);
        let now = place(&two, seen).x;
        let step = now - last;
        // the server sends every third frame, yet it moves in every one
        assert!(
            step > -1e-4 && step < speed * TICK * 2.5,
            "a step of {step}"
        );
        moved += usize::from(step > speed * TICK * 0.3);
        last = now;
    }
    assert!(moved > 56, "it moved in {moved} of 64 frames");
    let behind = place(&server, there).x - last;
    assert!(behind > 0.2 && behind < speed * 0.5, "{behind} behind");
    // for who animates it
    let state = two.world().get::<CharacterState>(seen).unwrap();
    assert!(
        state.velocity.x > speed * 0.9 && state.grounded,
        "{state:?}"
    );
}

#[test]
fn a_shot_hits_what_the_shooter_saw() {
    let mut server = server();
    let mut one = client(&mut server, 1, 200);
    let shooter = character(&mut server, Some(1), Vec3::ZERO);
    // the numbers are given in no order to what is spawned in one frame
    run(&mut server, &mut [&mut one], 1);
    let target = character(&mut server, None, Vec3::new(12.0, 0.0, -30.0));
    walk(&mut server, target, Vec3::Z);
    run(&mut server, &mut [&mut one], 120);
    let (here, seen) = (spawned(&one, 1), spawned(&one, 2));

    let mut lead = 0.0;
    for _ in 0..40 {
        let origin = place(&one, here) + Vec3::Y;
        let aim = place(&one, seen) + Vec3::Y * 0.9 - origin;
        lead = place(&server, target).distance(place(&one, seen));
        let mut intent = one.world_mut().get_mut::<WeaponIntent>(here).unwrap();
        *intent = WeaponIntent {
            fire: true,
            reload: false,
            origin,
            direction: aim.normalize(),
        };
        run(&mut server, &mut [&mut one], 1);
    }
    // it aimed where the target is no more
    let radius = CharacterControllerDef::default().radius;
    assert!(lead > radius * 2.0, "the target is {lead} ahead");
    let health = |app: &App, entity| *app.world().get::<Health>(entity).unwrap();
    assert!(health(&server, target).current < 100.0, "the shots missed");
    assert_eq!(health(&server, shooter).current, 100.0);
    // the client did not decide it, it was told
    run(&mut server, &mut [&mut one], 30);
    assert_eq!(health(&one, seen), health(&server, target));
}

#[test]
fn players_bump_into_each_other_without_being_put_right() {
    let mut server = server();
    let mut one = client(&mut server, 1, 100);
    let mut two = client(&mut server, 2, 200);
    let a = character(&mut server, Some(1), Vec3::new(-3.0, 0.0, 0.0));
    let b = character(&mut server, Some(2), Vec3::new(3.0, 0.0, 0.1));
    run(&mut server, &mut [&mut one, &mut two], 90);
    let (here_a, here_b) = (spawned(&one, 1), spawned(&two, 2));
    let radius = CharacterControllerDef::default().radius;

    // head on: they meet in the middle and stand against each other
    walk(&mut one, here_a, Vec3::X);
    walk(&mut two, here_b, Vec3::NEG_X);
    run(&mut server, &mut [&mut one, &mut two], 180);
    let gap = place(&server, a).distance(place(&server, b));
    assert!(
        gap > radius * 2.0 - 0.05,
        "they went into each other: {gap}"
    );

    // the same way, one behind the other: the testbed lost 1.4 m here
    walk(&mut one, here_a, Vec3::Z);
    walk(&mut two, here_b, Vec3::Z);
    run(&mut server, &mut [&mut one, &mut two], 120);
    walk(&mut one, here_a, Vec3::ZERO);
    walk(&mut two, here_b, Vec3::ZERO);
    run(&mut server, &mut [&mut one, &mut two], 90);

    for (app, here, there) in [(&one, here_a, a), (&two, here_b, b)] {
        let (ours, theirs) = (place(app, here), place(&server, there));
        assert!(ours.distance(theirs) < 0.01, "{ours} and {theirs}");
        let stats = stats(app);
        assert_eq!(stats.corrections, 0, "{stats:?}");
    }
}

#[test]
fn a_client_cannot_choose_when_it_saw_the_others() {
    let mut server = server();
    let mut one = client(&mut server, 1, 100);
    let a = character(&mut server, Some(1), Vec3::new(-3.0, 0.0, 0.0));
    let b = character(&mut server, None, Vec3::ZERO);
    run(&mut server, &mut [&mut one], 60);
    // the other was far away a while ago: a cheat says it saw it then
    let mut to = place(&server, b);
    to.z = 20.0;
    CharacterController::teleport(&mut server.world_mut().commands(), b, to);
    server.world_mut().flush();
    run(&mut server, &mut [&mut one], 30);
    let tick = |app: &App| app.world().resource::<NetTick>().0 as f32;
    let away = tick(&server);
    run(&mut server, &mut [&mut one], 150);
    to.z = 0.0;
    CharacterController::teleport(&mut server.world_mut().commands(), b, to);
    server.world_mut().flush();
    run(&mut server, &mut [&mut one], 30);
    assert!(
        tick(&server) - away > 50.0,
        "{} ticks",
        tick(&server) - away
    );
    one.add_systems(FixedFirst, move |mut view: ResMut<NetView>| {
        view.shown = away;
    });
    let here = spawned(&one, 1);
    walk(&mut one, here, Vec3::X);
    let mut closest = f32::INFINITY;
    for _ in 0..120 {
        run(&mut server, &mut [&mut one], 1);
        closest = closest.min(place(&server, a).distance(place(&server, b)));
    }
    let radius = CharacterControllerDef::default().radius;
    assert!(
        closest > radius * 2.0 - 0.05,
        "it walked through: {closest}"
    );
}

#[test]
fn who_is_deep_inside_another_comes_out_no_faster_than_it_runs() {
    let mut server = server();
    let mut one = client(&mut server, 1, 100);
    let a = character(&mut server, Some(1), Vec3::new(-3.0, 0.0, 0.0));
    let b = character(&mut server, None, Vec3::new(3.0, 0.0, 0.0));
    run(&mut server, &mut [&mut one], 60);
    // put on top of each other, as an old view of a cheat would have it
    let to = place(&server, a) + Vec3::X * 0.05;
    CharacterController::teleport(&mut server.world_mut().commands(), b, to);
    server.world_mut().flush();
    let def = CharacterControllerDef::default();
    let most = def.sprint_speed * 2.0 * TICK;
    let mut last = place(&server, a);
    let mut widest = 0.0_f32;
    for _ in 0..60 {
        run(&mut server, &mut [&mut one], 1);
        let now = place(&server, a);
        widest = widest.max(now.with_y(0.0).distance(last.with_y(0.0)));
        last = now;
    }
    assert!(widest <= most + 1e-3, "a step of {widest}, at most {most}");
    let apart = place(&server, a).distance(place(&server, b));
    assert!(apart > def.radius * 2.0 - 0.05, "still inside: {apart}");
}

#[test]
fn a_platform_carries_who_stands_on_it_without_corrections() {
    let mut server = server();
    let mut one = client(&mut server, 1, 150);
    let floor = server
        .world_mut()
        .spawn((
            NetSpawn::new("platform"),
            platform(),
            Transform::from_xyz(0.0, 2.0, 0.0),
        ))
        .id();
    let there = character(&mut server, Some(1), Vec3::new(1.0, 2.6, 0.0));
    run(&mut server, &mut [&mut one], 90);
    let mut predicted = one.world_mut().query_filtered::<Entity, With<Predicted>>();
    let here = predicted.single(one.world()).expect("the own character");

    // it moves, then turns back, and the player walks on it
    let speed = Vec3::new(2.0, 0.0, 1.0);
    for (velocity, frames, direction) in [
        (speed, 120, Vec3::ZERO),
        (speed, 20, Vec3::Z),
        (-speed, 25, Vec3::NEG_X),
        (-speed, 60, Vec3::ZERO),
        (Vec3::ZERO, 90, Vec3::ZERO),
    ] {
        server
            .world_mut()
            .entity_mut(floor)
            .insert(LinearVelocity(velocity));
        walk(&mut one, here, direction);
        run(&mut server, &mut [&mut one], frames);
    }
    let (ours, theirs) = (place(&one, here), place(&server, there));
    let on = place(&server, floor);
    assert!(
        theirs.y > on.y + 0.4,
        "it fell off: {theirs}, the floor at {on}"
    );
    assert!(ours.distance(theirs) < 0.01, "{ours} and {theirs}");
    let stats = stats(&one);
    assert!(stats.corrections <= 2, "{stats:?}");
}

#[test]
fn the_magazine_is_counted_like_the_server_counts_it() {
    let mut server = server();
    let mut one = client(&mut server, 1, 150);
    let there = character(&mut server, Some(1), Vec3::ZERO);
    run(&mut server, &mut [&mut one], 90);
    let here = spawned(&one, 1);
    let ammo = |app: &App, entity| app.world().get::<WeaponState>(entity).unwrap().ammo;
    let aim = |app: &mut App, fire| {
        *app.world_mut().get_mut::<WeaponIntent>(here).unwrap() = WeaponIntent {
            fire,
            reload: false,
            origin: Vec3::Y,
            direction: Vec3::X,
        };
    };

    // it shoots and sees it at once, the server agrees later
    aim(&mut one, true);
    run(&mut server, &mut [&mut one], 3);
    assert!(ammo(&one, here) < ammo(&server, there), "not at once");
    run(&mut server, &mut [&mut one], 20);
    aim(&mut one, false);
    run(&mut server, &mut [&mut one], 40);
    assert_eq!(ammo(&one, here), ammo(&server, there));
    assert!(ammo(&one, here) < 30, "{}", ammo(&one, here));
    assert_eq!(stats(&one).rounds, 0, "{:?}", stats(&one));

    // the server takes some, while the client goes on shooting
    aim(&mut one, true);
    run(&mut server, &mut [&mut one], 4);
    server
        .world_mut()
        .get_mut::<WeaponState>(there)
        .unwrap()
        .ammo -= 5;
    run(&mut server, &mut [&mut one], 6);
    aim(&mut one, false);
    run(&mut server, &mut [&mut one], 40);
    // the client is ahead by what the server has not seen: the same reload
    // ends there a little earlier, after it both have a full magazine
    run(&mut server, &mut [&mut one], 120);
    let state = |app: &App, entity| *app.world().get::<WeaponState>(entity).unwrap();
    let (ours, theirs) = (state(&one, here), state(&server, there));
    assert_eq!((ours.ammo, theirs.ammo), (30, 30), "{ours:?} {theirs:?}");
    assert_eq!(ours.reloading, theirs.reloading);
    // the second when the server began the reload earlier, it was empty earlier
    let stats = stats(&one);
    assert!((1..=2).contains(&stats.rounds), "{stats:?}");
}

#[test]
fn a_small_correction_is_worked_off_over_a_few_frames() {
    let mut server = server();
    let mut one = client(&mut server, 1, 100);
    let there = character(&mut server, Some(1), Vec3::ZERO);
    run(&mut server, &mut [&mut one], 90);
    let here = spawned(&one, 1);

    // the server moves it a little, a slip the client could not know of
    let to = place(&server, there) + Vec3::Z * 0.6;
    CharacterController::teleport(&mut server.world_mut().commands(), there, to);
    server.world_mut().flush();
    let mut widest = 0.0_f32;
    let mut last = place(&one, here);
    for _ in 0..60 {
        run(&mut server, &mut [&mut one], 1);
        let now = place(&one, here);
        widest = widest.max(now.distance(last));
        last = now;
    }
    assert_eq!(stats(&one).corrections, 1, "{:?}", stats(&one));
    assert!(widest < 0.2, "it jumped {widest} in a frame");
    let (ours, theirs) = (place(&one, here), place(&server, there));
    assert!(ours.distance(theirs) < 0.01, "{ours} and {theirs}");
}

#[test]
fn a_projectile_hits_what_the_shooter_saw() {
    let mut server = server();
    let mut one = client(&mut server, 1, 200);
    let shooter = character(&mut server, Some(1), Vec3::ZERO);
    run(&mut server, &mut [&mut one], 1);
    let target = character(&mut server, None, Vec3::new(12.0, 0.0, -30.0));
    walk(&mut server, target, Vec3::Z);
    run(&mut server, &mut [&mut one], 120);
    let (here, seen) = (spawned(&one, 1), spawned(&one, 2));
    for (app, entity) in [(&mut server, shooter), (&mut one, here)] {
        let mut weapon = app.world_mut().get_mut::<Weapon>(entity).unwrap();
        weapon.speed = 400.0;
        weapon.gravity = 0.0;
    }

    for _ in 0..20 {
        let origin = place(&one, here) + Vec3::Y;
        let aim = place(&one, seen) + Vec3::Y * 0.9 - origin;
        let mut intent = one.world_mut().get_mut::<WeaponIntent>(here).unwrap();
        *intent = WeaponIntent {
            fire: true,
            reload: false,
            origin,
            direction: aim.normalize(),
        };
        run(&mut server, &mut [&mut one], 1);
    }
    one.world_mut().get_mut::<WeaponIntent>(here).unwrap().fire = false;
    run(&mut server, &mut [&mut one], 60);
    let health = |app: &App, entity| *app.world().get::<Health>(entity).unwrap();
    assert!(
        health(&server, target).current < 100.0,
        "the projectiles missed"
    );
    assert_eq!(health(&server, shooter).current, 100.0);
}

#[test]
fn a_stronger_player_pushes_another_one_away() {
    let mut server = server();
    let mut one = client(&mut server, 1, 100);
    let mut two = client(&mut server, 2, 200);
    let a = (server.world_mut())
        .spawn((
            NetSpawn::new("pusher"),
            NetCharacter,
            pusher(),
            Transform::from_xyz(-3.0, 0.0, 0.0),
            NetOwner(1),
        ))
        .id();
    let b = character(&mut server, Some(2), Vec3::new(1.0, 0.0, 0.1));
    run(&mut server, &mut [&mut one, &mut two], 90);
    let (here_a, here_b) = (spawned(&one, 1), spawned(&two, 2));
    let start = place(&server, b);

    // the pusher walks through where the other one stands
    walk(&mut one, here_a, Vec3::X);
    run(&mut server, &mut [&mut one, &mut two], 150);
    walk(&mut one, here_a, Vec3::ZERO);
    run(&mut server, &mut [&mut one, &mut two], 90);
    let (pushed, pusher) = (place(&server, b), place(&server, a));
    assert!(pusher.x > start.x + 1.0, "it was stopped at {pusher}");
    assert!(
        pushed.distance(start) > 0.5,
        "it was not pushed: {start} {pushed}"
    );
    let radius = CharacterControllerDef::default().radius;
    let gap = pushed.distance(pusher);
    assert!(
        gap > radius * 2.0 - 0.05,
        "they are inside each other: {gap}"
    );

    // the pusher was never put right, the pushed one is where the server has it
    assert_eq!(stats(&one).corrections, 0, "{:?}", stats(&one));
    let ours = place(&two, here_b);
    assert!(ours.distance(pushed) < 0.01, "{ours} and {pushed}");
}
