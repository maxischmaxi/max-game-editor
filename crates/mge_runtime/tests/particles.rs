use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::format::*;
use mge_runtime::particles::{EffectState, ParticleMesh};
use mge_runtime::prelude::*;

fn write(root: &Path, file: &str, text: String) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn emitter() -> EmitterDef {
    EmitterDef {
        rate: 100.0,
        lifetime: FloatRange::fixed(0.2),
        ..Default::default()
    }
}

/// A world with a looping effect placed in its map and a one-shot.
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
        documents: vec![
            named("smoke", "vfx/smoke.vfx.ron"),
            named("pop", "vfx/pop.vfx.ron"),
            named("firework", "vfx/firework.vfx.ron"),
        ],
        default_map: Some("level".into()),
        ..Default::default()
    };
    write(&root, "test.world.ron", world.to_ron().unwrap());

    let mut chimney = EntityDef::new(EntityId(1), "chimney");
    chimney.components = vec![ComponentDef::ParticleEmitter(ParticleEmitterDef {
        effect: Some(AssetRef::new("vfx/smoke.vfx.ron")),
        ..Default::default()
    })];
    let map = MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: vec![chimney],
        terrain: None,
        sky: None,
        nav: Default::default(),
        sea: None,
    };
    write(&root, "maps/level.map.ron", map.to_ron().unwrap());

    let smoke = EffectDef {
        emitters: vec![emitter(), emitter()],
    };
    write(&root, "vfx/smoke.vfx.ron", smoke.to_ron().unwrap());
    let pop = EffectDef {
        emitters: vec![EmitterDef {
            rate: 0.0,
            bursts: vec![BurstDef {
                time: 0.0,
                count: FloatRange::fixed(5.0),
            }],
            duration: 0.1,
            looping: false,
            ..emitter()
        }],
    };
    write(&root, "vfx/pop.vfx.ron", pop.to_ron().unwrap());
    // two rockets that burst into sparks where they die
    let firework = EffectDef {
        emitters: vec![
            EmitterDef {
                name: "rocket".into(),
                rate: 0.0,
                bursts: vec![BurstDef {
                    time: 0.0,
                    count: FloatRange::fixed(2.0),
                }],
                duration: 0.1,
                looping: false,
                speed: FloatRange::fixed(10.0),
                shape: EmitShape::Box { size: Vec3::ZERO },
                lifetime: FloatRange::fixed(0.2),
                trail: Some(TrailDef::default()),
                sub_emitters: vec![SubEmitterDef {
                    emitter: "sparks".into(),
                    on: SubEvent::Death,
                    count: FloatRange::fixed(6.0),
                    inherit: 0.0,
                }],
                ..emitter()
            },
            EmitterDef {
                name: "sparks".into(),
                rate: 0.0,
                duration: 0.0,
                looping: false,
                lifetime: FloatRange::fixed(0.3),
                ..emitter()
            },
        ],
    };
    write(&root, "vfx/firework.vfx.ron", firework.to_ron().unwrap());
    root
}

#[derive(Resource, Default)]
struct Seen {
    maps: u32,
    finished: Vec<Entity>,
}

fn app(name: &str) -> App {
    let root = write_world(name);
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: root.to_string_lossy().into_owned(),
            ..default()
        },
        MgePlugin::default(),
        // hidden effects stand still, so somebody has to say they are not
        bevy::camera::visibility::VisibilityPlugin,
    ))
    .init_asset::<Mesh>()
    .init_asset::<StandardMaterial>()
    .init_asset::<Image>()
    .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        20,
    )))
    .init_resource::<Seen>()
    .add_observer(|_: On<MapReady>, mut seen: ResMut<Seen>| seen.maps += 1)
    .add_observer(|event: On<EffectFinished>, mut seen: ResMut<Seen>| {
        seen.finished.push(event.entity);
    });
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app
}

fn run_until(app: &mut App, mut done: impl FnMut(&mut App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn steps(app: &mut App, count: usize) {
    for _ in 0..count {
        app.update();
    }
}

/// Starts the one-shot once its file is there.
fn pop(app: &mut App) -> Entity {
    run_until(app, |app| {
        app.world().resource::<Assets<MgeEffect>>().len() == 3
    });
    let spawn = |mut effects: Effects| effects.spawn("pop", Vec3::X);
    app.world_mut().run_system_once(spawn).unwrap()
}

#[test]
fn a_placed_emitter_spawns_its_mesh() {
    let mut app = app("a_placed_emitter_spawns_its_mesh");
    let root = app.world_mut().commands().spawn_map("level").id();
    run_until(&mut app, |app| app.world().resource::<Seen>().maps == 1);
    steps(&mut app, 10);

    let mut emitters = app.world_mut().query::<(&ParticleEffect, &EffectState)>();
    let (effect, state) = emitters.single(app.world()).unwrap();
    assert!(effect.playing);
    assert_eq!(state.emitters().count(), 2);
    assert!(state.particles() > 0);
    assert!(app.world().resource::<ParticleCount>().0 > 0);

    // one mesh for each emitter, rewritten in place
    let mut meshes = app.world_mut().query::<(&ParticleMesh, &Mesh3d)>();
    let before: Vec<_> = (meshes.iter(app.world()))
        .map(|(_, mesh)| mesh.0.id())
        .collect();
    assert_eq!(before.len(), 2);
    steps(&mut app, 10);
    let after: Vec<_> = (meshes.iter(app.world()))
        .map(|(_, mesh)| mesh.0.id())
        .collect();
    assert_eq!(before, after);
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 2);

    // they go with the map
    app.world_mut().entity_mut(root).despawn();
    app.update();
    assert_eq!(meshes.iter(app.world()).count(), 0);
}

#[test]
fn a_one_shot_reports_when_it_finished() {
    let mut app = app("a_one_shot_reports_when_it_finished");
    let effect = pop(&mut app);
    assert_ne!(effect, Entity::PLACEHOLDER);
    steps(&mut app, 3);
    assert!(app.world().get::<EffectAlive>(effect).is_some());
    assert_eq!(
        app.world().get::<EffectState>(effect).unwrap().particles(),
        5
    );
    assert!(app.world().resource::<Seen>().finished.is_empty());

    steps(&mut app, 30);
    assert_eq!(app.world().resource::<Seen>().finished, [effect]);
    assert!(app.world().get::<EffectAlive>(effect).is_none());
    // only once
    steps(&mut app, 30);
    assert_eq!(app.world().resource::<Seen>().finished.len(), 1);
}

#[test]
fn finished_effects_are_reused() {
    let mut app = app("finished_effects_are_reused");
    let first = pop(&mut app);
    // one that still plays is not taken
    let second = pop(&mut app);
    assert_ne!(first, second);
    steps(&mut app, 40);
    assert_eq!(app.world().resource::<Seen>().finished.len(), 2);

    let third = pop(&mut app);
    assert!(third == first || third == second);
    steps(&mut app, 3);
    let state = app.world().get::<EffectState>(third).unwrap();
    assert_eq!(state.particles(), 5);
    let place = app.world().get::<Transform>(third).unwrap();
    assert_eq!(place.translation, Vec3::X);
    steps(&mut app, 40);
    assert_eq!(app.world().resource::<Seen>().finished.len(), 3);
}

#[test]
fn an_unknown_effect_plays_nothing() {
    let mut app = app("an_unknown_effect_plays_nothing");
    pop(&mut app);
    let spawn = |mut effects: Effects| effects.spawn("nothing", Vec3::ZERO);
    let effect = app.world_mut().run_system_once(spawn).unwrap();
    assert_eq!(effect, Entity::PLACEHOLDER);
}

#[test]
fn the_budget_drops_new_one_shots() {
    let mut app = app("the_budget_drops_new_one_shots");
    pop(&mut app);
    steps(&mut app, 3);
    app.world_mut()
        .resource_mut::<ParticleBudget>()
        .max_particles = 5;
    let spawn = |mut effects: Effects| effects.spawn("pop", Vec3::ZERO);
    let effect = app.world_mut().run_system_once(spawn).unwrap();
    assert_eq!(effect, Entity::PLACEHOLDER);
}

#[test]
fn sub_emitters_burst_where_particles_die() {
    let mut app = app("sub_emitters_burst_where_particles_die");
    pop(&mut app);
    let spawn = |mut effects: Effects| effects.spawn("firework", Vec3::ZERO);
    let effect = app.world_mut().run_system_once(spawn).unwrap();
    steps(&mut app, 3);
    let counts = |app: &App| -> Vec<usize> {
        let state = app.world().get::<EffectState>(effect).unwrap();
        state
            .emitters()
            .map(|emitter| emitter.particles.len())
            .collect()
    };
    assert_eq!(counts(&app), [2, 0]);
    let trails = app.world().get::<EffectState>(effect).unwrap();
    assert_eq!(trails.emitters().next().unwrap().trails.len(), 2);

    // the rockets die after 0.2 seconds, twelve sparks are left at their end
    steps(&mut app, 10);
    assert_eq!(counts(&app), [0, 12]);
    let state = app.world().get::<EffectState>(effect).unwrap();
    let sparks = &state.emitters().nth(1).unwrap().particles;
    assert!(
        sparks.iter().all(|spark| spark.position.y > 1.0),
        "{sparks:?}"
    );
    assert!(app.world().get::<EffectAlive>(effect).is_some());

    steps(&mut app, 20);
    assert_eq!(counts(&app), [0, 0]);
    assert!(app.world().resource::<Seen>().finished.contains(&effect));
}
