//! Shooter Testbed: a few players walk and shoot at each other. It is what
//! the networking of the engine is tried with.
//!
//! The server decides where everybody is and who is hurt. A client moves its
//! own player at once and is put right when the server saw it differently,
//! everybody else is shown a little in the past:
//!
//! - `cargo run -p shooter_testbed` hosts a game and plays in it
//! - `cargo run -p shooter_testbed -- --connect 127.0.0.1:5000` joins a game
//! - `cargo run -p shooter_testbed -- --server` runs a server without a window
//!
//! `--port 5001` hosts on another port, `--ping 100` makes a client as slow
//! as a connection with that many milliseconds. `--bot` plays by itself,
//! `--no-window` shows nothing and `--seconds 20` ends after that time and
//! says how the prediction did: together they measure without anybody at the
//! keys. `--peace` keeps a bot from shooting, `--apart` from walking into the
//! others.
//!
//! W A S D walks, Shift runs, Space jumps, the mouse aims once the window was
//! clicked, the left button shoots, R reloads, V changes the view, Escape
//! lets the mouse go.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::time::Duration;

use avian3d::prelude::*;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use mge_net::prelude::*;
use mge_net::{NetCharacter, Predicted, Prediction};
use mge_runtime::format::{
    CameraDef, CharacterControllerDef, CollisionLayersDef, FollowCameraDef, FollowMode,
};
use mge_runtime::prelude::*;
use mge_runtime::server::{self, HeadlessPlugins};
use serde::{Deserialize, Serialize};

/// Servers and clients of another game do not talk to this one.
const GAME: &str = "shooter_testbed";
/// The map a start without the editor opens.
const MAP: &str = "main";
/// The prefab every player looks like.
const PLAYER: &str = "player";
const PORT: u16 = 5000;
const MAX_CLIENTS: usize = 16;
/// How far above its feet a player looks and shoots from.
const EYE: f32 = 1.6;
/// Radians a count of the mouse turns the view by.
const MOUSE: f32 = 0.003;
/// Seconds the line of a shot is drawn for.
const TRACE: f32 = 0.08;
/// The collision layer of the players, shots hit it and players do not.
const PLAYERS: u32 = 1 << 1;
/// Seconds somebody new is not measured for, it is still put in its place.
const SETTLE: f32 = 1.0;
/// Seconds somebody who died is not measured for, the same way.
const RESPAWN: f32 = 0.5;
/// Metres a second nobody runs faster than.
const RUN: f32 = 9.0;

/// A shot of somebody, for the clients that did not fire it.
#[derive(Serialize, Deserialize, Clone, Copy)]
struct Tracer {
    from: Vec3,
    to: Vec3,
    by: u64,
}

/// How this process takes part.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// Serves the game and plays in it.
    Host,
    /// Serves the game without a window.
    Server,
    Client(SocketAddr),
}

/// What the command line asked for.
#[derive(Resource, Clone, Copy)]
struct Flags {
    role: Role,
    /// Milliseconds the connection of this client is made slow by.
    ping: Option<u64>,
    /// Nobody is at the keys.
    bot: bool,
    /// Ends by itself after this many seconds.
    seconds: Option<f32>,
    /// A bot does not shoot.
    peace: bool,
    /// The bots do not walk into each other.
    apart: bool,
}

/// The player of this process.
#[derive(Component)]
struct Mine;

#[derive(Component)]
struct Hud;

/// The mouse belongs to the game.
#[derive(Resource, Default)]
struct Grabbed(bool);

/// The shots that are drawn right now, with the seconds they have left.
#[derive(Resource, Default)]
struct Tracers(Vec<(Vec3, Vec3, f32)>);

/// What `--seconds` reports at the end.
#[derive(Resource, Default)]
struct Measured {
    last: HashMap<Entity, Seen>,
    frames: u32,
    /// The most the own player was moved further in one frame than it can
    /// run in that time, in metres.
    own: f32,
    /// The same for everybody else.
    others: f32,
    respawns: u32,
    shots: u32,
    /// The least distance between the own player and another, across.
    closest: Option<f32>,
}

/// Somebody as [`measure`] saw it a frame ago.
#[derive(Clone, Copy)]
struct Seen {
    at: Vec3,
    /// Not measured before this second.
    quiet: f32,
    health: f32,
}

/// What follows `name` on the command line.
fn argument(name: &str) -> Option<String> {
    let mut arguments = std::env::args().skip(1);
    arguments.find(|argument| argument == name)?;
    arguments.next()
}

fn flag(name: &str) -> bool {
    std::env::args().skip(1).any(|argument| argument == name)
}

fn role() -> Role {
    if let Some(server) = argument("--connect") {
        let found = (server.to_socket_addrs().ok()).and_then(|mut found| found.next());
        let Some(addr) = found else {
            eprintln!("{server} is no server, an address looks like 127.0.0.1:{PORT}");
            std::process::exit(2);
        };
        return Role::Client(addr);
    }
    match server::wanted() {
        true => Role::Server,
        false => Role::Host,
    }
}

fn main() {
    let flags = Flags {
        role: role(),
        ping: argument("--ping").and_then(|ping| ping.parse().ok()),
        bot: flag("--bot"),
        seconds: argument("--seconds").and_then(|seconds| seconds.parse().ok()),
        peace: flag("--peace"),
        apart: flag("--apart"),
    };
    let window = flags.role != Role::Server && !flag("--no-window");
    // the project while the game is developed, a build brings its own data
    let project = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../shooter_testbed"));
    let mut app = App::new();
    // finds the project before the asset plugin starts
    app.add_plugins(LaunchPlugin {
        fallback: cfg!(feature = "dev").then_some(project),
        ..default()
    });
    match window {
        false => app.add_plugins(HeadlessPlugins::default().set(LaunchPlugin::asset_plugin())),
        true => app.add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "Shooter Testbed".into(),
                        ..default()
                    }),
                    ..default()
                })
                .set(LaunchPlugin::asset_plugin()),
        ),
    };
    app.add_plugins((
        // physics runs in fixed steps, drawn in between it would stutter
        PhysicsPlugins::default().set(PhysicsInterpolationPlugin::interpolate_all()),
        MgePlugin::default(),
        NetPlugin {
            config: NetConfig {
                game: GAME.into(),
                // a client opens the maps the server has open
                follow_maps: true,
                ..default()
            },
        },
    ))
    .insert_resource(flags)
    .init_resource::<Grabbed>()
    .init_resource::<Tracers>()
    .init_resource::<Measured>()
    // the same list in the same order on the server and on every client
    .replicate_smooth::<Transform>()
    .replicate::<Health>()
    .server_message::<Tracer>(Delivery::Loose)
    .add_systems(Startup, setup.run_if(not(resource_exists::<LaunchFailed>)))
    .add_systems(
        Update,
        (
            players.run_if(resource_exists::<NetServer>),
            told_of_shots.run_if(not(resource_exists::<NetServer>)),
            (mine, measure, finish).chain(),
            status,
        ),
    )
    .add_observer(dress)
    .add_observer(respawn)
    .add_observer(shot);
    if flags.bot {
        app.add_systems(Update, bot.after(mine));
    }
    if window {
        app.add_plugins(WindowIconPlugin::default())
            .add_systems(Startup, hud)
            .add_systems(Update, (grab, follow, view, show, draw))
            .add_observer(use_editor_camera)
            .add_observer(need_a_camera);
        if !flags.bot {
            app.add_systems(Update, (look, steer).chain().after(grab));
        }
    }
    app.run();
}

fn setup(mut commands: Commands, assets: Res<AssetServer>, launch: Res<Launch>, flags: Res<Flags>) {
    let Some(world) = launch.world_path() else {
        error!("the project folder holds no world, or more than one: set MGE_WORLD");
        return;
    };
    commands.insert_resource(ActiveWorld(assets.load(world)));
    if let Role::Client(server) = flags.role {
        match NetClient::connect(server) {
            Ok(mut client) => {
                if let Some(ping) = flags.ping {
                    client.simulate_ping(Duration::from_millis(ping));
                }
                commands.insert_resource(client);
            }
            Err(error) => error!("could not reach {server}: {error}"),
        }
        return;
    }
    let port = argument("--port")
        .and_then(|port| port.parse().ok())
        .unwrap_or(PORT);
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
    let server = match NetServer::listen(addr, addr, MAX_CLIENTS) {
        Ok(server) => server,
        Err(error) => {
            error!("could not serve on the port {port}: {error}");
            return;
        }
    };
    info!("serving on the port {port}");
    match flags.role {
        Role::Host => {
            commands.insert_resource(server.with_host());
            commands.spawn(player(HOST));
        }
        _ => commands.insert_resource(server),
    }
    commands.spawn_map(launch.map.as_deref().unwrap_or(MAP));
}

/// Where the `number`th player starts, everybody somewhere else on a circle.
fn start(number: u64) -> Vec3 {
    let angle = (number % 360) as f32 * 2.4;
    Vec3::new(angle.cos() * 8.0, 0.2, angle.sin() * 8.0)
}

/// A player as the server spawns it. The clients follow with the same prefab,
/// what it can do is put on it by [`dress`] on every side.
fn player(client: u64) -> impl Bundle {
    (
        NetSpawn::new(PLAYER),
        NetOwner(client),
        // stepped from what its client sends, which walks ahead of it
        NetCharacter,
        Transform::from_translation(start(client)),
    )
}

/// The body, the health and the weapon of a player: the same on the server
/// and on the clients, both step it.
fn dress(added: On<Add<NetSpawn>>, mut commands: Commands) {
    let body = CharacterControllerDef {
        radius: 0.5,
        height: 2.0,
        // players bump into each other where whoever walks saw the others,
        // mge_net pushes them apart the same way on the server
        layers: CollisionLayersDef {
            memberships: PLAYERS,
            filters: u32::MAX,
        },
        ..default()
    };
    commands.entity(added.entity).insert((
        CharacterController::new(body),
        Health::new(100.0),
        Weapon {
            damage: 10.0,
            rate: 6.0,
            ..default()
        },
    ));
}

/// Server: a player for everybody who joins, and none for who left.
fn players(
    mut joined: MessageReader<ClientJoined>,
    mut left: MessageReader<ClientLeft>,
    owned: Query<(Entity, &NetOwner)>,
    mut commands: Commands,
) {
    for joined in joined.read() {
        info!("the client {} joined", joined.0);
        commands.spawn(player(joined.0));
    }
    for left in left.read() {
        info!("the client {} left", left.client);
        for (entity, owner) in &owned {
            if owner.0 == left.client {
                commands.entity(entity).despawn();
            }
        }
    }
}

/// Server: who died is whole again, somewhere else.
fn respawn(
    died: On<Died>,
    server: Option<Res<NetServer>>,
    mut health: Query<&mut Health>,
    mut count: Local<u64>,
    mut commands: Commands,
) {
    if server.is_none() {
        return;
    }
    if let Ok(mut health) = health.get_mut(died.entity) {
        health.current = health.max;
    }
    *count += 7;
    CharacterController::teleport(&mut commands, died.entity, start(*count));
}

/// A shot was fired here: it is drawn, and a server tells the clients.
fn shot(
    shot: On<ShotFired>,
    server: Option<Res<NetServer>>,
    owners: Query<&NetOwner>,
    mut tracers: ResMut<Tracers>,
    mut measured: ResMut<Measured>,
    mut out: MessageWriter<ToClients<Tracer>>,
) {
    measured.shots += 1;
    tracers.0.push((shot.origin, shot.end, TRACE));
    if server.is_some() {
        out.write(ToClients::all(Tracer {
            from: shot.origin,
            to: shot.end,
            by: owners.get(shot.entity).map_or(HOST, |owner| owner.0),
        }));
    }
}

/// Client: the shots of the others, its own it fired itself.
fn told_of_shots(
    client: Option<Res<NetClient>>,
    mut told: MessageReader<FromServer<Tracer>>,
    mut tracers: ResMut<Tracers>,
) {
    let Some(client) = client else {
        return;
    };
    for FromServer(tracer) in told.read() {
        if tracer.by != client.id() {
            tracers.0.push((tracer.from, tracer.to, TRACE));
        }
    }
}

/// Finds the player of this process: the one a client predicts, or the one
/// of the host.
fn mine(
    flags: Res<Flags>,
    predicted: Query<Entity, (With<Predicted>, Without<Mine>)>,
    hosted: Query<(Entity, &NetOwner), (With<NetCharacter>, Without<Mine>)>,
    mut commands: Commands,
) {
    for entity in &predicted {
        commands.entity(entity).insert(Mine);
    }
    if flags.role == Role::Host {
        for (entity, owner) in &hosted {
            if owner.0 == HOST {
                commands.entity(entity).insert(Mine);
            }
        }
    }
}

/// The camera of the map follows the own player.
fn follow(
    mine: Query<Entity, With<Mine>>,
    cameras: Query<Entity, (With<Camera3d>, Without<FollowCamera>)>,
    mut commands: Commands,
) {
    let (Some(mine), Some(camera)) = (mine.iter().next(), cameras.iter().next()) else {
        return;
    };
    let def = FollowCameraDef {
        mode: FollowMode::Shoulder,
        distance: 4.0,
        ..default()
    };
    commands
        .entity(camera)
        .insert(FollowCamera::new(def).with_target(mine));
}

/// V looks through the eyes of the player, and over its shoulder again.
fn view(keys: Res<ButtonInput<KeyCode>>, mut cameras: Query<&mut FollowCamera>) {
    if !keys.just_pressed(KeyCode::KeyV) {
        return;
    }
    for mut camera in &mut cameras {
        camera.def.mode = match camera.def.mode {
            FollowMode::FirstPerson => FollowMode::Shoulder,
            _ => FollowMode::FirstPerson,
        };
    }
}

/// A click takes the mouse, Escape gives it back.
fn grab(
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut grabbed: ResMut<Grabbed>,
    mut cursors: Query<&mut CursorOptions, With<PrimaryWindow>>,
) {
    let wanted = if keys.just_pressed(KeyCode::Escape) {
        false
    } else if buttons.just_pressed(MouseButton::Left) {
        true
    } else {
        return;
    };
    if grabbed.0 == wanted {
        return;
    }
    grabbed.0 = wanted;
    for mut cursor in &mut cursors {
        cursor.grab_mode = match wanted {
            true => CursorGrabMode::Locked,
            false => CursorGrabMode::None,
        };
        cursor.visible = !wanted;
    }
}

fn look(
    grabbed: Res<Grabbed>,
    motion: Res<AccumulatedMouseMotion>,
    mut cameras: Query<&mut CameraInput>,
) {
    if !grabbed.0 || motion.delta == Vec2::ZERO {
        return;
    }
    for mut input in &mut cameras {
        input.rotate += motion.delta * MOUSE;
    }
}

/// The keys and the mouse as what the own player wants. The engine sends it
/// to the server and steps the player with it right away.
fn steer(
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    grabbed: Res<Grabbed>,
    cameras: Query<&Transform, With<FollowCamera>>,
    mut mine: Query<(&Transform, &mut MoveIntent, &mut WeaponIntent), With<Mine>>,
) {
    let Some(camera) = cameras.iter().next() else {
        return;
    };
    let held = |keys_of: [KeyCode; 2]| keys.any_pressed(keys_of) as u8 as f32;
    let stick = Vec2::new(
        held([KeyCode::KeyD, KeyCode::ArrowRight]) - held([KeyCode::KeyA, KeyCode::ArrowLeft]),
        held([KeyCode::KeyW, KeyCode::ArrowUp]) - held([KeyCode::KeyS, KeyCode::ArrowDown]),
    );
    let ahead = camera_relative(camera, Vec2::Y);
    for (transform, mut walk, mut weapon) in &mut mine {
        walk.direction = camera_relative(camera, stick);
        walk.sprint = keys.pressed(KeyCode::ShiftLeft);
        // it stays until a step took it
        walk.jump |= keys.just_pressed(KeyCode::Space);
        walk.face = (ahead != Vec3::ZERO).then_some(ahead);
        weapon.fire = grabbed.0 && buttons.pressed(MouseButton::Left);
        weapon.reload |= keys.just_pressed(KeyCode::KeyR);
        weapon.origin = transform.translation + Vec3::Y * EYE;
        weapon.direction = *camera.forward();
    }
}

/// Plays without anybody: walks in bends, jumps now and then and shoots at
/// whoever is nearest.
fn bot(
    time: Res<Time>,
    flags: Res<Flags>,
    client: Option<Res<NetClient>>,
    mut mine: Query<(&Transform, &mut MoveIntent, &mut WeaponIntent), With<Mine>>,
    others: Query<&Transform, (With<CharacterController>, Without<Mine>)>,
    mut jumped: Local<f32>,
) {
    let now = time.elapsed_secs();
    // with `--apart` every bot keeps to a patch of its own
    let (middle, leash) = match (flags.apart, &client) {
        (true, Some(client)) => (start(client.id()).with_y(0.0) * 0.75, 3.0),
        _ => (Vec3::ZERO, 10.0),
    };
    for (transform, mut walk, mut weapon) in &mut mine {
        let here = transform.translation;
        // back before it walks off the ground
        let away = (here - middle).with_y(0.0);
        let home = if away.length() > leash {
            -away.normalize()
        } else {
            Vec3::ZERO
        };
        let bend = Vec3::new((now * 0.9).cos(), 0.0, (now * 0.6).sin());
        walk.direction = (bend + home * 2.0).with_y(0.0).normalize_or_zero();
        walk.sprint = (now * 0.3).sin() > 0.5;
        if now - *jumped > 2.5 {
            *jumped = now;
            walk.jump = true;
        }
        let origin = here + Vec3::Y * EYE;
        let nearest = (others.iter())
            .map(|other| other.translation + Vec3::Y)
            .min_by(|a, b| a.distance(origin).total_cmp(&b.distance(origin)));
        weapon.origin = origin;
        match nearest.filter(|_| !flags.peace) {
            Some(target) => {
                let aim = (target - origin).normalize_or_zero();
                weapon.fire = true;
                weapon.direction = aim;
                walk.face =
                    Some(aim.with_y(0.0).normalize_or_zero()).filter(|face| *face != Vec3::ZERO);
            }
            None => weapon.fire = false,
        }
    }
}

fn hud(mut commands: Commands) {
    commands.spawn((
        Hud,
        Text::new(""),
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(12.0),
            top: Val::Px(10.0),
            ..default()
        },
    ));
    // where a shot goes
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        children![Text::new("+")],
    ));
}

fn show(
    status: Res<NetStatus>,
    prediction: Res<Prediction>,
    grabbed: Res<Grabbed>,
    mine: Query<(&Health, &WeaponState), With<Mine>>,
    mut texts: Query<&mut Text, With<Hud>>,
) {
    let mut lines = Vec::new();
    match mine.iter().next() {
        Some((health, weapon)) => {
            lines.push(format!(
                "health {:.0}   shots {}",
                health.current, weapon.ammo
            ));
        }
        None => lines.push(format!("{:?}", *status)),
    }
    lines.push(format!(
        "put right {} times, last by {:.2} m, {} inputs on the way",
        prediction.corrections, prediction.error, prediction.pending
    ));
    if !grabbed.0 {
        lines.push("click to aim with the mouse".to_owned());
    }
    let text = lines.join("\n");
    for mut shown in &mut texts {
        if shown.0 != text {
            shown.0 = text.clone();
        }
    }
}

fn draw(time: Res<Time>, mut tracers: ResMut<Tracers>, mut gizmos: Gizmos) {
    if tracers.0.is_empty() {
        return;
    }
    for (from, to, left) in &mut tracers.0 {
        // below the eye, a line from it is seen as a point
        gizmos.line(*from - Vec3::Y * 0.25, *to, Color::srgb(1.0, 0.9, 0.3));
        *left -= time.delta_secs();
    }
    tracers.0.retain(|(.., left)| *left > 0.0);
}

/// How much further than anybody can run a player was moved from one frame
/// to the next, over the ground: a player that is put right, or one that is
/// shown in jerks, is moved further than its legs take it.
fn measure(
    time: Res<Time>,
    mut measured: ResMut<Measured>,
    characters: Query<(Entity, &Transform, &Health, Has<Mine>), With<CharacterController>>,
) {
    let dt = time.delta_secs();
    if dt <= 0.0 {
        return;
    }
    measured.frames += 1;
    let elapsed = time.elapsed_secs();
    let mine = characters.iter().find(|(.., own)| *own);
    if let Some((_, me, ..)) = mine {
        for (_, other, _, own) in &characters {
            if !own {
                let apart = (other.translation - me.translation).with_y(0.0).length();
                measured.closest = Some(measured.closest.map_or(apart, |least| least.min(apart)));
            }
        }
    }
    for (entity, transform, health, own) in &characters {
        let now = transform.translation;
        let known = measured.last.get(&entity).copied();
        let mut quiet = known.map_or(elapsed + SETTLE, |known| known.quiet);
        // whole again: it died and is put somewhere else
        if known.is_some_and(|known| health.current > known.health) {
            measured.respawns += 1;
            quiet = elapsed + RESPAWN;
        }
        let seen = Seen {
            at: now,
            quiet,
            health: health.current,
        };
        measured.last.insert(entity, seen);
        let Some(known) = known.filter(|_| elapsed >= quiet) else {
            continue;
        };
        let ahead = (now - known.at).with_y(0.0).length() - RUN * dt;
        if own {
            measured.own = measured.own.max(ahead);
        } else {
            measured.others = measured.others.max(ahead);
        }
    }
}

/// `--seconds`: says how it went and ends.
fn finish(
    time: Res<Time>,
    flags: Res<Flags>,
    measured: Res<Measured>,
    prediction: Res<Prediction>,
    mine: Query<&Transform, With<Mine>>,
    mut exit: MessageWriter<AppExit>,
) {
    if flags
        .seconds
        .is_none_or(|seconds| time.elapsed_secs() < seconds)
    {
        return;
    }
    println!(
        "measured: {} frames, put right {} times (last by {:.3} m), the own player was at most \
         {:.3} m ahead of its legs in a frame, another {:.3} m, {} respawns seen, {} shots, at \
         least {:.3} m from another, the own player is at {:?}",
        measured.frames,
        prediction.corrections,
        prediction.error,
        measured.own,
        measured.others,
        measured.respawns,
        measured.shots,
        measured.closest.unwrap_or(f32::INFINITY),
        mine.iter().next().map(|transform| transform.translation),
    );
    exit.write(AppExit::Success);
}

/// Says how far a client is with the server.
fn status(status: Res<NetStatus>) {
    if status.is_changed() {
        info!("the server: {:?}", *status);
    }
}

/// Turns the camera placed in the editor into a real one.
fn use_editor_camera(
    added: On<Add<MgeCamera>>,
    cameras: Query<&MgeCamera>,
    mut commands: Commands,
) {
    let Ok(camera) = cameras.get(added.entity) else {
        return;
    };
    let projection = match camera.0 {
        CameraDef::Perspective { fov_y } => Projection::Perspective(PerspectiveProjection {
            fov: fov_y,
            ..default()
        }),
        CameraDef::Orthographic { height } => Projection::Orthographic(OrthographicProjection {
            scaling_mode: bevy::camera::ScalingMode::FixedVertical {
                viewport_height: height,
            },
            ..OrthographicProjection::default_3d()
        }),
    };
    commands
        .entity(added.entity)
        .insert((Camera3d::default(), projection));
}

/// A map without a camera still shows something.
fn need_a_camera(_: On<MapReady>, cameras: Query<(), With<MgeCamera>>, mut commands: Commands) {
    if cameras.is_empty() {
        commands.spawn((
            Camera3d::default(),
            Transform::from_xyz(8.0, 6.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
    }
}
