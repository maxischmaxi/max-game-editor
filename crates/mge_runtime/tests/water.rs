use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use mge_runtime::prelude::*;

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
    .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.finish();
    app.cleanup();
    app
}

fn pond(app: &mut App, at: Vec3, shape: WaterShape) -> Entity {
    let def = WaterDef { shape, ..default() };
    let water = (Water::new(def, None), Transform::from_translation(at));
    app.world_mut().spawn(water).id()
}

fn sea(app: &mut App, level: f32) -> Entity {
    let def = SeaDef { level, ..default() };
    app.world_mut()
        .spawn((Sea::new(&def, None), Transform::default()))
        .id()
}

fn surface(app: &mut App, x: f32, z: f32) -> Option<f32> {
    let ask = move |waters: Waters| waters.surface_at(x, z);
    app.world_mut().run_system_once(ask).unwrap()
}

fn depth(app: &mut App, point: Vec3) -> f32 {
    let ask = move |waters: Waters| waters.depth_at(point);
    app.world_mut().run_system_once(ask).unwrap()
}

#[test]
fn the_sea_is_everywhere() {
    let mut app = app();
    sea(&mut app, 1.5);
    app.update();
    assert_eq!(surface(&mut app, 0.0, 0.0), Some(1.5));
    assert_eq!(surface(&mut app, -9000.0, 12345.0), Some(1.5));
    assert_eq!(depth(&mut app, Vec3::new(40.0, 0.5, 7.0)), 1.0);
    assert_eq!(depth(&mut app, Vec3::new(40.0, 2.0, 7.0)), 0.0);
}

#[test]
fn the_highest_surface_wins() {
    let mut app = app();
    sea(&mut app, 0.0);
    let size = Vec2::splat(10.0);
    pond(
        &mut app,
        Vec3::new(0.0, 3.0, 0.0),
        WaterShape::Rect { size },
    );
    pond(
        &mut app,
        Vec3::new(2.0, 2.0, 0.0),
        WaterShape::Circle { radius: 20.0 },
    );
    app.update();
    assert_eq!(surface(&mut app, 1.0, 1.0), Some(3.0));
    // beside the pond only the lake is left, further out the sea
    assert_eq!(surface(&mut app, 8.0, 0.0), Some(2.0));
    assert_eq!(surface(&mut app, 60.0, 0.0), Some(0.0));
}

#[test]
fn dry_land_has_no_surface() {
    let mut app = app();
    pond(&mut app, Vec3::ZERO, WaterShape::Circle { radius: 3.0 });
    app.update();
    assert_eq!(surface(&mut app, 5.0, 0.0), None);
    assert_eq!(depth(&mut app, Vec3::new(5.0, -1.0, 0.0)), 0.0);
}

#[test]
fn water_adds_the_depth_prepass() {
    let mut app = app();
    let camera = app
        .world_mut()
        .spawn((Transform::default(), WantsDepthPrepass))
        .id();
    let other = app.world_mut().spawn(Transform::default()).id();
    app.update();
    assert!(!app.world().entity(camera).contains::<DepthPrepass>());
    pond(&mut app, Vec3::ZERO, WaterShape::default());
    app.update();
    app.update();
    assert!(app.world().entity(camera).contains::<DepthPrepass>());
    assert!(!app.world().entity(other).contains::<DepthPrepass>());
}

#[test]
fn the_prepass_goes_away_with_the_last_water() {
    let mut app = app();
    let camera = app
        .world_mut()
        .spawn((Transform::default(), WantsDepthPrepass))
        .id();
    // this one asked for the prepass itself
    let own = (Transform::default(), WantsDepthPrepass, DepthPrepass);
    let own = app.world_mut().spawn(own).id();
    let first = pond(&mut app, Vec3::ZERO, WaterShape::default());
    let second = sea(&mut app, 0.0);
    app.update();
    app.update();
    app.world_mut().despawn(first);
    app.update();
    app.update();
    assert!(app.world().entity(camera).contains::<DepthPrepass>());
    app.world_mut().despawn(second);
    app.update();
    app.update();
    assert!(!app.world().entity(camera).contains::<DepthPrepass>());
    assert!(app.world().entity(own).contains::<DepthPrepass>());
}

#[test]
fn the_setting_turns_the_depth_read_off() {
    let mut app = app();
    let camera = app
        .world_mut()
        .spawn((Transform::default(), WantsDepthPrepass))
        .id();
    pond(&mut app, Vec3::ZERO, WaterShape::default());
    app.update();
    app.update();
    assert!(app.world().entity(camera).contains::<DepthPrepass>());
    app.world_mut()
        .resource_mut::<GraphicsSettings>()
        .effects
        .water_depth = false;
    app.update();
    app.update();
    assert!(!app.world().entity(camera).contains::<DepthPrepass>());
}
