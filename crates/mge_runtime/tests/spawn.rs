use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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
    PrefabDef {
        entities: vec![body, label],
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
            target: EntityId(2),
            patch: OverridePatch::Transform(TransformDef::from_translation(Vec3::splat(3.0))),
        }],
    );
    let mut sign = EntityDef::new(SIGN, "sign");
    sign.parent = Some(GROUND);
    sign.properties
        .insert("text".into(), PropertyValue::String("hello".into()));
    MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: vec![ground, lamp, crate_a, crate_b, sign],
        terrain: None,
        sky: None,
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
        default_map: Some("level".into()),
        collision_layers: vec!["default".into()],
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
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: root.to_string_lossy().into_owned(),
            ..default()
        },
        MgePlugin::default(),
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
