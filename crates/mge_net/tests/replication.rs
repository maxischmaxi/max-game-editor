use std::time::Duration;

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_net::exchange;
use mge_net::prelude::*;
use mge_runtime::format::EntityId;
use mge_runtime::game::MgeIndex;
use mge_runtime::{MapByName, MapInfo, MapReady, MgeEntity};
use serde::{Deserialize, Serialize};

#[derive(Component, Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
struct Position(f32, f32);

#[derive(Component, Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
struct Health(u32);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
struct Say(String);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
struct Told(u32);

/// What the server heard, and from whom.
#[derive(Resource, Default)]
struct Heard(Vec<(u64, String)>);

/// What a client was told.
#[derive(Resource, Default)]
struct Got(Vec<u32>);

#[derive(Resource, Default)]
struct Joined(Vec<u64>);

#[derive(Resource, Default)]
struct Left(Vec<u64>);

fn app(game: &str, follow_maps: bool) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        NetPlugin {
            config: NetConfig {
                game: game.into(),
                follow_maps,
                ..default()
            },
        },
    ))
    // one frame is one tick of the server
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        50,
    )))
    .init_resource::<Heard>()
    .init_resource::<Got>()
    .init_resource::<Joined>()
    .init_resource::<Left>()
    .replicate::<Position>()
    .replicate::<Health>()
    .client_message::<Say>(Delivery::Reliable)
    .server_message::<Told>(Delivery::Reliable)
    .add_systems(
        Update,
        (
            |mut said: MessageReader<FromClient<Say>>, mut heard: ResMut<Heard>| {
                for said in said.read() {
                    heard.0.push((said.client, said.message.0.clone()));
                }
            },
            |mut told: MessageReader<FromServer<Told>>, mut got: ResMut<Got>| {
                got.0.extend(told.read().map(|told| told.0.0));
            },
            |mut new: MessageReader<ClientJoined>, mut joined: ResMut<Joined>| {
                joined.0.extend(new.read().map(|new| new.0));
            },
            |mut gone: MessageReader<ClientLeft>, mut left: ResMut<Left>| {
                left.0.extend(gone.read().map(|gone| gone.client));
            },
        ),
    );
    app
}

fn server() -> App {
    let mut app = app("test", false);
    app.insert_resource(NetServer::local());
    app
}

fn join(server: &mut App, client: &mut App, id: u64) {
    let link = server
        .world_mut()
        .resource_mut::<NetServer>()
        .local_client(id);
    client.insert_resource(link);
}

fn client(server: &mut App, id: u64) -> App {
    let mut app = app("test", false);
    join(server, &mut app, id);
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

/// A map as the runtime leaves it, with one entity per id.
fn map(app: &mut App, name: &str, ids: &[u64]) -> Vec<Entity> {
    let root = app
        .world_mut()
        .spawn((
            MapByName(name.to_owned()),
            MapInfo {
                kind: default(),
                settings: default(),
            },
        ))
        .id();
    let mut index = HashMap::default();
    let mut entities = Vec::new();
    for id in ids {
        let id = EntityId(*id);
        let entity = app
            .world_mut()
            .spawn((MgeEntity { id }, ChildOf(root)))
            .id();
        index.insert(id, entity);
        entities.push(entity);
    }
    app.world_mut().entity_mut(root).insert(MgeIndex(index));
    app.world_mut().trigger(MapReady { entity: root });
    app.world_mut().flush();
    entities
}

fn get<C: Component + Clone>(app: &App, entity: Entity) -> Option<C> {
    app.world().get::<C>(entity).cloned()
}

fn spawned(app: &App, id: u32) -> Option<Entity> {
    app.world()
        .resource::<NetEntities>()
        .get(NetId::Spawned(id))
}

#[test]
fn what_a_map_placed_is_the_same_on_two_clients() {
    let mut server = server();
    let placed = map(&mut server, "main", &[1, 2]);
    server
        .world_mut()
        .entity_mut(placed[0])
        .insert(Position(1.0, 2.0));
    server
        .world_mut()
        .entity_mut(placed[1])
        .insert((Position(3.0, 4.0), Health(5)));

    let mut one = client(&mut server, 1);
    let mut two = client(&mut server, 2);
    let at_one = map(&mut one, "main", &[1, 2]);
    // the ids are what counts, not the order things were made in
    let at_two = map(&mut two, "main", &[2, 1]);
    run(&mut server, &mut [&mut one, &mut two], 6);

    assert!(one.world().resource::<NetStatus>().is_connected());
    let mut joined = server.world().resource::<Joined>().0.clone();
    joined.sort();
    assert_eq!(joined, [1, 2]);
    assert_eq!(get(&one, at_one[0]), Some(Position(1.0, 2.0)));
    assert_eq!(get(&one, at_one[1]), Some(Position(3.0, 4.0)));
    assert_eq!(get(&two, at_two[1]), Some(Position(1.0, 2.0)));
    assert_eq!(get(&two, at_two[0]), Some(Health(5)));

    // what moves on the server moves everywhere
    for step in 1..=5 {
        let x = step as f32;
        server
            .world_mut()
            .entity_mut(placed[0])
            .insert(Position(x, 0.0));
        run(&mut server, &mut [&mut one, &mut two], 3);
        assert_eq!(get(&one, at_one[0]), Some(Position(x, 0.0)));
        assert_eq!(get(&two, at_two[1]), Some(Position(x, 0.0)));
    }
    // what did not change stays
    assert_eq!(get(&one, at_one[1]), Some(Position(3.0, 4.0)));

    server.world_mut().entity_mut(placed[1]).remove::<Health>();
    run(&mut server, &mut [&mut one, &mut two], 3);
    assert_eq!(get::<Health>(&one, at_one[1]), None);
    assert_eq!(get::<Health>(&two, at_two[0]), None);
    assert_eq!(get(&two, at_two[0]), Some(Position(3.0, 4.0)));

    server.world_mut().despawn(placed[0]);
    run(&mut server, &mut [&mut one, &mut two], 3);
    assert!(one.world().get_entity(at_one[0]).is_err());
    assert!(two.world().get_entity(at_two[1]).is_err());
    assert!(one.world().get_entity(at_one[1]).is_ok());
}

#[test]
fn a_map_that_opens_late_gets_what_was_sent_before() {
    let mut server = server();
    let placed = map(&mut server, "main", &[1, 2]);
    server
        .world_mut()
        .entity_mut(placed[0])
        .insert(Position(7.0, 8.0));
    let mut one = client(&mut server, 1);
    run(&mut server, &mut [&mut one], 4);
    // the entity with the id 2 is gone before the client has the map
    server.world_mut().despawn(placed[1]);
    run(&mut server, &mut [&mut one], 4);

    let at_one = map(&mut one, "main", &[1, 2]);
    run(&mut server, &mut [&mut one], 4);
    assert_eq!(get(&one, at_one[0]), Some(Position(7.0, 8.0)));
    assert!(one.world().get_entity(at_one[1]).is_err());
}

#[test]
fn what_the_server_spawns_exists_on_clients() {
    let mut server = server();
    let mut one = client(&mut server, 1);
    run(&mut server, &mut [&mut one], 4);

    let made = server
        .world_mut()
        .spawn((NetSpawn::new(""), Position(1.0, 1.0), NetOwner(1)))
        .id();
    run(&mut server, &mut [&mut one], 4);
    let at_one = spawned(&one, 1).expect("the client spawned it");
    assert_eq!(get(&one, at_one), Some(Position(1.0, 1.0)));
    assert_eq!(get(&one, at_one), Some(NetOwner(1)));

    // who joins later gets it as well
    let mut two = client(&mut server, 2);
    run(&mut server, &mut [&mut one, &mut two], 6);
    let at_two = spawned(&two, 1).expect("the late client spawned it");
    assert_eq!(get(&two, at_two), Some(Position(1.0, 1.0)));
    assert_eq!(get(&two, at_two), Some(NetOwner(1)));

    server.world_mut().despawn(made);
    run(&mut server, &mut [&mut one, &mut two], 4);
    assert!(spawned(&one, 1).is_none());
    assert!(spawned(&two, 1).is_none());
    assert!(one.world().get_entity(at_one).is_err());
}

#[test]
fn a_state_larger_than_a_packet_arrives() {
    let mut server = server();
    for index in 0..600 {
        (server.world_mut()).spawn((
            NetSpawn::new(""),
            Position(index as f32, 0.5),
            Health(index),
        ));
    }
    let mut one = client(&mut server, 1);
    run(&mut server, &mut [&mut one], 12);
    assert_eq!(one.world().resource::<NetEntities>().len(), 600);
    for id in 1..=600 {
        let entity = spawned(&one, id).expect("every entity is there");
        let health = get::<Health>(&one, entity).expect("with its values");
        assert_eq!(get(&one, entity), Some(Position(health.0 as f32, 0.5)));
    }

    // and a change of all of them at once
    let all: Vec<Entity> = (1..=600).filter_map(|id| spawned(&server, id)).collect();
    for entity in all {
        server
            .world_mut()
            .entity_mut(entity)
            .insert(Position(-1.0, -1.0));
    }
    run(&mut server, &mut [&mut one], 12);
    for id in 1..=600 {
        let entity = spawned(&one, id).unwrap();
        assert_eq!(get(&one, entity), Some(Position(-1.0, -1.0)));
    }
}

#[test]
fn messages_go_both_ways() {
    let mut server = server();
    let mut one = client(&mut server, 1);
    let mut two = client(&mut server, 2);
    run(&mut server, &mut [&mut one, &mut two], 4);

    one.world_mut().write_message(ToServer(Say("hello".into())));
    two.world_mut().write_message(ToServer(Say("you".into())));
    run(&mut server, &mut [&mut one, &mut two], 4);
    let mut heard = server.world().resource::<Heard>().0.clone();
    heard.sort();
    assert_eq!(heard, [(1, "hello".to_owned()), (2, "you".to_owned())]);

    server.world_mut().write_message(ToClients::all(Told(1)));
    server
        .world_mut()
        .write_message(ToClients::only(2, Told(2)));
    server.world_mut().write_message(ToClients {
        to: Target::Except(2),
        message: Told(3),
    });
    run(&mut server, &mut [&mut one, &mut two], 4);
    assert_eq!(one.world().resource::<Got>().0, [1, 3]);
    assert_eq!(two.world().resource::<Got>().0, [1, 2]);
}

#[test]
fn a_host_is_a_client_of_its_own_server() {
    let mut server = app("test", false);
    server.insert_resource(NetServer::local().with_host());
    let mut one = client(&mut server, 1);
    run(&mut server, &mut [&mut one], 4);

    server
        .world_mut()
        .write_message(ToServer(Say("mine".into())));
    server.world_mut().write_message(ToClients::all(Told(9)));
    run(&mut server, &mut [&mut one], 4);
    assert_eq!(
        server.world().resource::<Heard>().0,
        [(HOST, "mine".to_owned())]
    );
    assert_eq!(server.world().resource::<Got>().0, [9]);
    assert_eq!(one.world().resource::<Got>().0, [9]);
}

#[test]
fn another_game_is_refused() {
    let mut server = server();
    let mut other = app("another", false);
    join(&mut server, &mut other, 1);
    run(&mut server, &mut [&mut other], 6);
    assert!(matches!(
        other.world().resource::<NetStatus>(),
        NetStatus::Refused(_)
    ));
    assert_eq!(server.world().resource::<NetServer>().clients().count(), 0);
    assert!(server.world().resource::<Joined>().0.is_empty());
}

#[test]
fn a_client_that_leaves_is_told_to_the_game() {
    let mut server = server();
    let mut one = client(&mut server, 1);
    run(&mut server, &mut [&mut one], 4);
    assert_eq!(server.world().resource::<NetServer>().clients().count(), 1);

    one.world_mut().resource_mut::<NetClient>().disconnect();
    run(&mut server, &mut [&mut one], 4);
    assert_eq!(server.world().resource::<Left>().0, [1]);
    assert_eq!(server.world().resource::<NetServer>().clients().count(), 0);
    assert!(matches!(
        one.world().resource::<NetStatus>(),
        NetStatus::Disconnected(_)
    ));
}

#[test]
fn a_client_the_server_throws_out_notices() {
    let mut server = server();
    let mut one = client(&mut server, 1);
    run(&mut server, &mut [&mut one], 4);
    server.world_mut().resource_mut::<NetServer>().kick(1);
    run(&mut server, &mut [&mut one], 4);
    assert_eq!(server.world().resource::<Left>().0, [1]);
    assert!(matches!(
        one.world().resource::<NetStatus>(),
        NetStatus::Disconnected(_)
    ));
}

#[test]
fn a_client_opens_the_maps_of_the_server() {
    let mut server = server();
    map(&mut server, "main", &[1]);
    let mut one = app("test", true);
    join(&mut server, &mut one, 1);
    run(&mut server, &mut [&mut one], 4);
    let mut maps = one.world_mut().query::<&MapByName>();
    let maps: Vec<&str> = maps.iter(one.world()).map(|map| map.0.as_str()).collect();
    assert_eq!(maps, ["main"]);
}

#[cfg(feature = "udp")]
#[test]
fn a_client_connects_over_a_socket() {
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = free.local_addr().unwrap();
    drop(free);

    let mut server = app("test", false);
    server.insert_resource(NetServer::listen(addr, addr, 4).unwrap());
    server
        .world_mut()
        .spawn((NetSpawn::new(""), Position(4.0, 2.0)));
    let mut one = app("test", false);
    one.insert_resource(NetClient::connect(addr).unwrap());

    for _ in 0..400 {
        server.update();
        one.update();
        if spawned(&one, 1).is_some_and(|entity| get::<Position>(&one, entity).is_some()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let entity = spawned(&one, 1).expect("the state came over the socket");
    assert_eq!(get(&one, entity), Some(Position(4.0, 2.0)));
    assert!(one.world().resource::<NetClient>().rtt() >= 0.0);
}

/// How often the status of a client changed.
#[derive(Resource, Default)]
struct Changes(Vec<NetStatus>);

#[test]
fn the_status_only_changes_when_it_is_another() {
    let mut server = server();
    let mut one = client(&mut server, 1);
    one.init_resource::<Changes>().add_systems(
        Update,
        |status: Res<NetStatus>, mut changes: ResMut<Changes>| {
            if status.is_changed() {
                changes.0.push(status.clone());
            }
        },
    );
    run(&mut server, &mut [&mut one], 8);
    let changes = &one.world().resource::<Changes>().0;
    assert!(
        matches!(changes.last(), Some(NetStatus::Connected { client: 1 })),
        "{changes:?}"
    );
    let connecting = (changes.iter()).filter(|status| **status == NetStatus::Connecting);
    assert!(connecting.count() <= 1, "{changes:?}");
}
