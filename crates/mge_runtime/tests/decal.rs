use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::prelude::*;
use mge_runtime::decal::{DecalMaterial, ORDER_LIFT};
use mge_runtime::format::{ComponentDef, EntityDef, EntityId};
use mge_runtime::patch_entity;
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

fn decal(app: &mut App, def: DecalDef) -> Entity {
    app.world_mut().spawn(Decal::new(def, None)).id()
}

/// The quad that draws a decal.
fn quad(app: &mut App, decal: Entity) -> Entity {
    let mut quads = app
        .world_mut()
        .query_filtered::<(Entity, &ChildOf), With<DecalQuad>>();
    let mut found = quads
        .iter(app.world())
        .filter(|(_, parent)| parent.parent() == decal);
    let (quad, _) = found.next().expect("the decal has a quad");
    assert!(found.next().is_none(), "the decal has one quad");
    quad
}

#[test]
fn a_decal_spawns_a_forward_decal_child() {
    let mut app = app();
    let size = Vec2::new(4.0, 1.0);
    let stain = decal(&mut app, DecalDef { size, ..default() });
    app.update();
    let quad = quad(&mut app, stain);
    let place = app.world().get::<Transform>(quad).unwrap();
    // the size is on the quad, the entity keeps its scale
    assert_eq!(place.scale, Vec3::new(4.0, 1.0, 1.0));
    assert_eq!(
        app.world().get::<Transform>(stain).unwrap().scale,
        Vec3::ONE
    );

    // gone with its decal
    app.world_mut().entity_mut(stain).remove::<Decal>();
    app.update();
    assert!(app.world().get_entity(quad).is_err());
}

#[test]
fn order_lifts_the_decal() {
    let mut app = app();
    let low = decal(
        &mut app,
        DecalDef {
            order: -1,
            ..default()
        },
    );
    let high = decal(
        &mut app,
        DecalDef {
            order: 5,
            ..default()
        },
    );
    app.update();
    let height = |app: &mut App, decal| {
        let quad = quad(app, decal);
        app.world().get::<Transform>(quad).unwrap().translation.y
    };
    assert_eq!(height(&mut app, low), -ORDER_LIFT);
    assert_eq!(height(&mut app, high), 5.0 * ORDER_LIFT);
}

#[test]
fn decals_ask_for_the_depth_prepass() {
    let mut app = app();
    let camera = app.world_mut().spawn(WantsDepthPrepass).id();
    app.update();
    assert!(!app.world().entity(camera).contains::<DepthPrepass>());
    let stain = decal(&mut app, DecalDef::default());
    app.update();
    app.update();
    assert!(app.world().entity(camera).contains::<DepthPrepass>());
    app.world_mut().entity_mut(stain).despawn();
    app.update();
    app.update();
    assert!(!app.world().entity(camera).contains::<DepthPrepass>());
}

#[test]
fn decals_hide_without_the_depth_read() {
    let mut app = app();
    let stain = decal(&mut app, DecalDef::default());
    app.update();
    let quad = quad(&mut app, stain);
    assert_eq!(
        app.world().get::<Visibility>(quad),
        Some(&Visibility::Inherited)
    );
    app.world_mut()
        .resource_mut::<GraphicsSettings>()
        .effects
        .water_depth = false;
    app.update();
    assert_eq!(
        app.world().get::<Visibility>(quad),
        Some(&Visibility::Hidden)
    );
}

#[test]
fn changing_the_size_does_not_respawn() {
    let mut app = app();
    let stain = decal(&mut app, DecalDef::default());
    app.update();
    let before = quad(&mut app, stain);

    let mut def = EntityDef::new(EntityId(1), "stain");
    let size = Vec2::new(6.0, 3.0);
    def.components
        .push(ComponentDef::Decal(DecalDef { size, ..default() }));
    let mut commands = app.world_mut().commands();
    patch_entity(&mut commands.entity(stain), &def);
    app.world_mut().flush();
    app.update();

    assert_eq!(quad(&mut app, stain), before);
    let place = app.world().get::<Transform>(before).unwrap();
    assert_eq!(place.scale, Vec3::new(6.0, 1.0, 3.0));
}

#[test]
fn equal_decals_share_a_material() {
    let mut app = app();
    // what an app that renders has
    app.init_asset::<DecalMaterial>();
    mge_runtime::decal::share_materials(&mut app);
    let first = decal(&mut app, DecalDef::default());
    let second = decal(&mut app, DecalDef::default());
    let other = decal(
        &mut app,
        DecalDef {
            emissive: 1.0,
            ..default()
        },
    );
    app.update();
    let material = |app: &mut App, decal| {
        let quad = quad(app, decal);
        app.world()
            .get::<MeshMaterial3d<DecalMaterial>>(quad)
            .unwrap()
            .id()
    };
    assert_eq!(material(&mut app, first), material(&mut app, second));
    assert_ne!(material(&mut app, first), material(&mut app, other));
}
