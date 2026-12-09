#![cfg(feature = "avian3d")]

use std::time::Duration;

use avian3d::prelude::*;
use bevy::math::Affine3A;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::prelude::*;

const TICK: f32 = 1.0 / 64.0;

/// What the events said, in the order they came.
#[derive(Resource, Default)]
struct Seen {
    damaged: Vec<(Entity, f32, f32)>,
    died: Vec<(Entity, Option<Entity>)>,
    shots: Vec<ShotFired>,
    landed: Vec<ProjectileHit>,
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
    ))
    .init_asset::<Mesh>()
    .init_asset::<Image>()
    .init_asset::<StandardMaterial>()
    .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
    .init_resource::<Seen>()
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        TICK,
    )))
    .add_observer(|event: On<Damaged>, mut seen: ResMut<Seen>| {
        seen.damaged.push((event.entity, event.amount, event.left));
    })
    .add_observer(|event: On<Died>, mut seen: ResMut<Seen>| {
        seen.died.push((event.entity, event.source));
    })
    .add_observer(|event: On<ShotFired>, mut seen: ResMut<Seen>| {
        seen.shots.push(*event);
    })
    .add_observer(|event: On<ProjectileHit>, mut seen: ResMut<Seen>| {
        seen.landed.push(*event);
    });
    app.finish();
    app.cleanup();
    app
}

fn steps(app: &mut App, count: usize) {
    for _ in 0..count {
        app.update();
    }
}

/// A box of 1 m with health, its middle at `at`.
fn dummy(app: &mut App, at: Vec3, health: f32) -> Entity {
    let dummy = (
        RigidBody::Static,
        Collider::cuboid(1.0, 1.0, 1.0),
        Transform::from_translation(at),
        Health::new(health),
    );
    app.world_mut().spawn(dummy).id()
}

/// A weapon at 1 m height that aims along x.
fn weapon(app: &mut App, weapon: Weapon) -> Entity {
    let intent = WeaponIntent {
        origin: Vec3::Y,
        direction: Vec3::X,
        ..default()
    };
    app.world_mut().spawn((weapon, intent)).id()
}

fn pull(app: &mut App, weapon: Entity, fire: bool) {
    let mut intent = app.world_mut().get_mut::<WeaponIntent>(weapon).unwrap();
    intent.fire = fire;
}

fn health(app: &App, entity: Entity) -> f32 {
    app.world().get::<Health>(entity).unwrap().current
}

fn single() -> Weapon {
    Weapon {
        damage: 30.0,
        // every pull of the trigger shoots
        rate: 0.0,
        automatic: false,
        ..default()
    }
}

#[test]
fn a_shot_hurts_what_it_hits_and_kills_at_zero() {
    let mut app = app();
    let target = dummy(&mut app, Vec3::new(6.0, 1.0, 0.0), 50.0);
    let behind = dummy(&mut app, Vec3::new(9.0, 1.0, 0.0), 50.0);
    let gun = weapon(&mut app, single());
    steps(&mut app, 4);
    assert!(app.world().resource::<Seen>().shots.is_empty());

    pull(&mut app, gun, true);
    steps(&mut app, 30);
    // not automatic: one shot however long the trigger is held
    assert_eq!(health(&app, target), 20.0);
    assert_eq!(health(&app, behind), 50.0);
    {
        let seen = app.world().resource::<Seen>();
        assert_eq!(seen.shots.len(), 1);
        let shot = seen.shots[0];
        assert_eq!(shot.entity, gun);
        assert_eq!(shot.hit, Some(target));
        assert!(
            shot.end.abs_diff_eq(Vec3::new(5.5, 1.0, 0.0), 1e-3),
            "{shot:?}"
        );
        assert_eq!(seen.damaged, vec![(target, 30.0, 20.0)]);
        assert!(seen.died.is_empty());
    }

    pull(&mut app, gun, false);
    steps(&mut app, 2);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    assert_eq!(health(&app, target), 0.0);
    assert_eq!(app.world().resource::<Seen>().died, vec![(target, None)]);

    // the dead take no more
    pull(&mut app, gun, false);
    steps(&mut app, 2);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    let seen = app.world().resource::<Seen>();
    assert_eq!(seen.shots.len(), 3);
    assert_eq!(seen.damaged.len(), 2);
    assert_eq!(seen.died.len(), 1);
}

#[test]
fn a_wall_stops_a_shot_and_a_sensor_does_not() {
    let mut app = app();
    let target = dummy(&mut app, Vec3::new(6.0, 1.0, 0.0), 50.0);
    let trigger = (
        Sensor,
        Collider::sphere(0.5),
        Transform::from_xyz(2.0, 1.0, 0.0),
    );
    app.world_mut().spawn(trigger);
    let gun = weapon(&mut app, single());
    steps(&mut app, 4);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    assert_eq!(health(&app, target), 20.0);

    let wall = (
        RigidBody::Static,
        Collider::cuboid(0.2, 4.0, 4.0),
        Transform::from_xyz(4.0, 1.0, 0.0),
    );
    let wall = app.world_mut().spawn(wall).id();
    pull(&mut app, gun, false);
    steps(&mut app, 4);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    assert_eq!(health(&app, target), 20.0);
    let shot = *app.world().resource::<Seen>().shots.last().unwrap();
    assert_eq!(shot.hit, Some(wall));
    assert!((shot.end.x - 3.9).abs() < 1e-3, "{shot:?}");
}

#[test]
fn a_hit_counts_by_the_bone_it_lands_on() {
    let mut app = app();
    let zones = HitZones {
        zones: vec![HitZone {
            bone: "head".into(),
            factor: 2.5,
        }],
    };
    let zone = |bone: &str, height: f32| {
        (
            Sensor,
            Collider::sphere(0.3),
            Transform::from_xyz(0.0, height, 0.0),
            MgeBoneFollow::new(
                bone,
                Affine3A::IDENTITY,
                Affine3A::from_translation(Vec3::Y * height),
            ),
        )
    };
    // the capsule it walks with is not what a shot hits
    let body = (
        RigidBody::Kinematic,
        Collider::capsule(0.6, 1.0),
        Transform::from_xyz(6.0, 1.0, 0.0),
        Health::new(100.0),
        zones,
        children![zone("head", 0.8), zone("spine", 0.0)],
    );
    let target = app.world_mut().spawn(body).id();
    let behind = dummy(&mut app, Vec3::new(9.0, 1.0, 0.0), 50.0);
    let gun = weapon(&mut app, single());
    steps(&mut app, 4);

    let aim = |app: &mut App, height: f32| {
        let mut intent = app.world_mut().get_mut::<WeaponIntent>(gun).unwrap();
        intent.origin = Vec3::new(0.0, height, 0.0);
        intent.fire = false;
        steps(app, 2);
        pull(app, gun, true);
        steps(app, 2);
    };
    aim(&mut app, 1.8);
    assert_eq!(health(&app, target), 25.0);
    aim(&mut app, 1.0);
    // a bone that is not listed counts once, 25 were left
    assert_eq!(health(&app, target), 0.0);
    assert_eq!(
        app.world().resource::<Seen>().damaged[0],
        (target, 75.0, 25.0)
    );

    // between the zones the shot passes the capsule
    app.world_mut().get_mut::<Health>(target).unwrap().current = 100.0;
    aim(&mut app, 1.4);
    assert_eq!(health(&app, target), 100.0);
    assert_eq!(health(&app, behind), 20.0);
}

#[test]
fn the_shooter_is_not_hit_by_the_own_weapon() {
    let mut app = app();
    let shooter = dummy(&mut app, Vec3::new(0.0, 1.0, 0.0), 50.0);
    let target = dummy(&mut app, Vec3::new(6.0, 1.0, 0.0), 50.0);
    let gun = weapon(&mut app, single());
    app.world_mut().entity_mut(shooter).add_child(gun);
    steps(&mut app, 4);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    assert_eq!(health(&app, shooter), 50.0);
    assert_eq!(health(&app, target), 20.0);
    // nobody else is the source
    app.world_mut().get_mut::<Health>(target).unwrap().current = 10.0;
    pull(&mut app, gun, false);
    steps(&mut app, 2);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    let seen = app.world().resource::<Seen>();
    assert_eq!(seen.died, vec![(target, Some(shooter))]);
}

#[test]
fn a_magazine_runs_out_and_is_filled_again() {
    let mut app = app();
    let target = dummy(&mut app, Vec3::new(6.0, 1.0, 0.0), 1000.0);
    let rifle = Weapon {
        damage: 1.0,
        rate: 16.0,
        magazine: 3,
        reload: 0.5,
        ..default()
    };
    let gun = weapon(&mut app, rifle);
    steps(&mut app, 4);
    assert_eq!(app.world().get::<WeaponState>(gun).unwrap().ammo, 3);

    pull(&mut app, gun, true);
    // 16 a second are 4 steps apart: shots in steps 1, 5 and 9
    steps(&mut app, 6);
    assert_eq!(app.world().resource::<Seen>().shots.len(), 2);
    steps(&mut app, 6);
    assert_eq!(app.world().resource::<Seen>().shots.len(), 3);
    assert_eq!(health(&app, target), 997.0);
    let state = *app.world().get::<WeaponState>(gun).unwrap();
    assert_eq!(state.ammo, 0);
    // empty with the trigger held: it reloads by itself
    steps(&mut app, 4);
    let state = *app.world().get::<WeaponState>(gun).unwrap();
    assert!(state.reloading > 0.0, "{state:?}");
    assert_eq!(app.world().resource::<Seen>().shots.len(), 3);

    steps(&mut app, 40);
    assert!(app.world().resource::<Seen>().shots.len() > 3);

    // asked for with shots left
    pull(&mut app, gun, false);
    steps(&mut app, 60);
    let before = app.world().resource::<Seen>().shots.len();
    let mut state = app.world_mut().get_mut::<WeaponState>(gun).unwrap();
    state.ammo = 1;
    let mut intent = app.world_mut().get_mut::<WeaponIntent>(gun).unwrap();
    intent.reload = true;
    steps(&mut app, 2);
    let intent = *app.world().get::<WeaponIntent>(gun).unwrap();
    assert!(!intent.reload);
    let state = *app.world().get::<WeaponState>(gun).unwrap();
    assert!(state.reloading > 0.0, "{state:?}");
    steps(&mut app, 40);
    let state = *app.world().get::<WeaponState>(gun).unwrap();
    assert_eq!((state.ammo, state.reloading), (3, 0.0));
    assert_eq!(app.world().resource::<Seen>().shots.len(), before);
}

#[test]
fn a_shotgun_spreads_its_pellets() {
    let mut app = app();
    // a wall of health, wide enough for every pellet
    let wall = (
        RigidBody::Static,
        Collider::cuboid(1.0, 20.0, 20.0),
        Transform::from_xyz(6.0, 1.0, 0.0),
        Health::new(1000.0),
    );
    let wall = app.world_mut().spawn(wall).id();
    let shotgun = Weapon {
        damage: 5.0,
        pellets: 8,
        spread: 6.0,
        automatic: false,
        ..default()
    };
    let gun = weapon(&mut app, shotgun);
    steps(&mut app, 4);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    assert_eq!(health(&app, wall), 960.0);
    let seen = app.world().resource::<Seen>();
    assert_eq!(seen.shots.len(), 8);
    let ends: Vec<Vec3> = seen.shots.iter().map(|shot| shot.end).collect();
    for (index, end) in ends.iter().enumerate() {
        let angle = (*end - Vec3::Y).angle_between(Vec3::X).to_degrees();
        assert!(angle <= 6.001, "{angle}");
        assert!(
            ends[..index]
                .iter()
                .all(|other| !other.abs_diff_eq(*end, 1e-4))
        );
    }
}

#[test]
fn a_projectile_flies_falls_and_lands() {
    let mut app = app();
    let floor = (
        RigidBody::Static,
        Collider::cuboid(200.0, 1.0, 40.0),
        Transform::from_xyz(0.0, -0.5, 0.0),
    );
    let floor = app.world_mut().spawn(floor).id();
    let target = dummy(&mut app, Vec3::new(8.0, 1.0, 0.0), 50.0);
    let launcher = Weapon {
        damage: 40.0,
        speed: 32.0,
        gravity: 0.0,
        automatic: false,
        ..default()
    };
    let gun = weapon(&mut app, launcher);
    steps(&mut app, 4);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    {
        let seen = app.world().resource::<Seen>();
        assert_eq!(seen.shots.len(), 1);
        assert!(seen.shots[0].hit.is_none());
        assert!(seen.shots[0].projectile.is_some());
        assert!(seen.landed.is_empty());
    }
    assert_eq!(health(&app, target), 50.0);
    // 7.5 m at half a metre a step
    steps(&mut app, 16);
    assert_eq!(health(&app, target), 10.0);
    let world = app.world_mut();
    assert_eq!(world.query::<&Projectile>().iter(world).count(), 0);
    let landed = world.resource::<Seen>().landed.clone();
    assert_eq!(landed.len(), 1);
    assert!(
        landed[0].point.abs_diff_eq(Vec3::new(7.5, 1.0, 0.0), 1e-3),
        "{landed:?}"
    );
    assert!(
        landed[0].normal.abs_diff_eq(Vec3::NEG_X, 1e-3),
        "{landed:?}"
    );

    // with gravity it comes down before the target
    world.get_mut::<Weapon>(gun).unwrap().gravity = 1.0;
    world.get_mut::<Weapon>(gun).unwrap().speed = 8.0;
    world.get_mut::<WeaponIntent>(gun).unwrap().fire = false;
    steps(&mut app, 2);
    pull(&mut app, gun, true);
    steps(&mut app, 80);
    assert_eq!(health(&app, target), 10.0);
    let landed = app.world().resource::<Seen>().landed.clone();
    assert_eq!(landed.len(), 2);
    assert_eq!(landed[1].collider, floor);
    assert!(landed[1].point.y.abs() < 1e-3, "{landed:?}");
    // a fall of 1 m takes 0.45 s, at 8 m/s that is 3.6 m
    assert!((landed[1].point.x - 3.6).abs() < 0.3, "{landed:?}");

    // and without anything in the way it is gone at the end of its reach
    world_reach(&mut app, gun);
}

fn world_reach(app: &mut App, gun: Entity) {
    let world = app.world_mut();
    let mut weapon = world.get_mut::<Weapon>(gun).unwrap();
    weapon.gravity = 0.0;
    weapon.speed = 64.0;
    weapon.range = 10.0;
    let mut intent = world.get_mut::<WeaponIntent>(gun).unwrap();
    intent.fire = false;
    intent.direction = Vec3::NEG_X;
    steps(app, 2);
    pull(app, gun, true);
    steps(app, 2);
    let world = app.world_mut();
    assert_eq!(world.query::<&Projectile>().iter(world).count(), 1);
    steps(app, 12);
    let world = app.world_mut();
    assert_eq!(world.query::<&Projectile>().iter(world).count(), 0);
    assert_eq!(world.resource::<Seen>().landed.len(), 2);
}

#[test]
fn damage_heals_below_zero_and_stays_in_its_bounds() {
    let mut app = app();
    let target = dummy(&mut app, Vec3::new(6.0, 1.0, 0.0), 50.0);
    steps(&mut app, 2);
    let mut hit = Damage {
        target,
        amount: 20.0,
        source: None,
        point: Vec3::ZERO,
    };
    app.world_mut().write_message(hit);
    steps(&mut app, 2);
    assert_eq!(health(&app, target), 30.0);
    hit.amount = -500.0;
    app.world_mut().write_message(hit);
    steps(&mut app, 2);
    assert_eq!(health(&app, target), 50.0);
    // nothing changed, nothing is said
    app.world_mut().write_message(hit);
    steps(&mut app, 2);
    let seen = app.world().resource::<Seen>();
    assert_eq!(
        seen.damaged,
        vec![(target, 20.0, 30.0), (target, -500.0, 50.0)]
    );
}

#[test]
fn a_reload_takes_its_shots_from_the_inventory() {
    let mut app = app();
    let target = dummy(&mut app, Vec3::new(6.0, 1.0, 0.0), 1000.0);
    let mut carried = Inventory::default();
    carried.add("bullets", 4);
    let holder = app.world_mut().spawn((Transform::default(), carried)).id();
    let pistol = Weapon {
        damage: 1.0,
        rate: 0.0,
        magazine: 3,
        reload: 0.1,
        ammo: "bullets".into(),
        ..default()
    };
    let gun = weapon(&mut app, pistol);
    app.world_mut().entity_mut(holder).add_child(gun);
    steps(&mut app, 4);
    let left = |app: &App| {
        app.world()
            .get::<Inventory>(holder)
            .unwrap()
            .count("bullets")
    };
    // it comes loaded
    assert_eq!(left(&app), 4);

    pull(&mut app, gun, true);
    steps(&mut app, 3);
    assert_eq!(health(&app, target), 997.0);
    // the reload of 0.1 s, then three of the four
    steps(&mut app, 12);
    assert_eq!(left(&app), 1);
    assert_eq!(health(&app, target), 994.0);
    // the last one, and then nothing: no reload starts without a reserve
    steps(&mut app, 40);
    assert_eq!(left(&app), 0);
    assert_eq!(health(&app, target), 993.0);
    let state = *app.world().get::<WeaponState>(gun).unwrap();
    assert_eq!((state.ammo, state.reloading), (0, 0.0));

    app.world_mut()
        .get_mut::<Inventory>(holder)
        .unwrap()
        .add("bullets", 2);
    steps(&mut app, 20);
    assert_eq!(health(&app, target), 991.0);
}

#[test]
fn only_the_weapon_in_the_hand_shoots() {
    let mut app = app();
    let target = dummy(&mut app, Vec3::new(6.0, 1.0, 0.0), 1000.0);
    let light = Weapon {
        damage: 1.0,
        rate: 0.0,
        magazine: 0,
        ..default()
    };
    let heavy = Weapon {
        damage: 100.0,
        ..light.clone()
    };
    let (light, heavy) = (weapon(&mut app, light), weapon(&mut app, heavy));
    let loadout = Loadout {
        weapons: vec![light, heavy],
        active: 0,
    };
    let aim = WeaponIntent {
        fire: true,
        origin: Vec3::Y,
        direction: Vec3::X,
        ..default()
    };
    let holder = app.world_mut().spawn((loadout, aim)).id();
    steps(&mut app, 4);
    // a step may be missed or doubled by the clock, the kind of shot is not
    let lost = 1000.0 - health(&app, target);
    assert!((3.0..=5.0).contains(&lost), "{lost}");

    let mut loadout = app.world_mut().get_mut::<Loadout>(holder).unwrap();
    loadout.cycle(1);
    assert_eq!(loadout.weapon(), Some(heavy));
    let before = health(&app, target);
    steps(&mut app, 2);
    let lost = before - health(&app, target);
    assert!(lost >= 100.0 && lost % 100.0 == 0.0, "{lost}");
    // around the end, and not past it
    let mut loadout = app.world_mut().get_mut::<Loadout>(holder).unwrap();
    loadout.cycle(1);
    assert_eq!(loadout.weapon(), Some(light));
    loadout.cycle(-1);
    assert_eq!(loadout.weapon(), Some(heavy));
    loadout.select(7);
    assert_eq!(loadout.active, 1);
}

#[test]
fn a_late_shot_hits_a_target_where_it_was() {
    let mut app = app();
    // it stood in the line of fire and has walked 3 m to the side since
    let target = dummy(&mut app, Vec3::new(6.0, 1.0, 3.0), 50.0);
    let behind = dummy(&mut app, Vec3::new(9.0, 1.0, 0.0), 50.0);
    let gun = weapon(&mut app, single());
    steps(&mut app, 4);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    assert_eq!(health(&app, target), 50.0);
    assert_eq!(health(&app, behind), 20.0);

    let was = Rewind {
        offsets: vec![(target, Vec3::new(0.0, 0.0, -3.0))],
    };
    app.world_mut().entity_mut(gun).insert(was);
    pull(&mut app, gun, false);
    steps(&mut app, 2);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    assert_eq!(health(&app, target), 20.0);
    assert_eq!(health(&app, behind), 20.0);
    let shot = *app.world().resource::<Seen>().shots.last().unwrap();
    assert_eq!(shot.hit, Some(target));
    // where the shooter saw it land
    assert!(
        shot.end.abs_diff_eq(Vec3::new(5.5, 1.0, 0.0), 1e-3),
        "{shot:?}"
    );

    // aimed at where it is now, it is no longer there for this shooter
    let mut intent = app.world_mut().get_mut::<WeaponIntent>(gun).unwrap();
    intent.fire = false;
    intent.direction = Vec3::new(6.0, 0.0, 3.0);
    steps(&mut app, 2);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    assert_eq!(health(&app, target), 20.0);

    // a wall in front of where it was still stops the shot
    let wall = (
        RigidBody::Static,
        Collider::cuboid(0.2, 4.0, 1.0),
        Transform::from_xyz(4.0, 1.0, 0.0),
    );
    app.world_mut().spawn(wall);
    let mut intent = app.world_mut().get_mut::<WeaponIntent>(gun).unwrap();
    intent.fire = false;
    intent.direction = Vec3::X;
    steps(&mut app, 4);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    assert_eq!(health(&app, target), 20.0);
}

#[test]
fn damage_is_left_to_somebody_else() {
    let mut app = app();
    let target = dummy(&mut app, Vec3::new(6.0, 1.0, 0.0), 50.0);
    let gun = weapon(&mut app, single());
    app.insert_resource(DamageElsewhere);
    steps(&mut app, 4);
    pull(&mut app, gun, true);
    steps(&mut app, 2);
    // the shot is seen, nobody is hurt
    assert_eq!(app.world().resource::<Seen>().shots.len(), 1);
    assert_eq!(health(&app, target), 50.0);
    app.world_mut().remove_resource::<DamageElsewhere>();
    steps(&mut app, 4);
    assert_eq!(health(&app, target), 50.0);
}

#[test]
fn a_slow_projectile_forgets_where_its_target_was() {
    let mut app = app();
    // the shooter saw it 50 m closer, a long time ago for a slow projectile
    let target = dummy(&mut app, Vec3::new(60.0, 1.0, 0.0), 50.0);
    let gun = weapon(
        &mut app,
        Weapon {
            speed: 10.0,
            gravity: 0.0,
            ..single()
        },
    );
    let was = Rewind {
        offsets: vec![(target, Vec3::new(-50.0, 0.0, 0.0))],
    };
    app.world_mut().entity_mut(gun).insert(was);
    steps(&mut app, 4);
    pull(&mut app, gun, true);
    // where it was is reached after a second, the rewind faded before
    steps(&mut app, 128);
    assert_eq!(health(&app, target), 50.0);
    assert!(app.world().resource::<Seen>().landed.is_empty());
}
