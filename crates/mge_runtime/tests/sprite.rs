use std::time::Duration;

use bevy::prelude::*;
use bevy::sprite::Anchor;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::format::{
    FrameDef, SpriteAnimDef, SpriteAnimMode, SpriteAnimatorDef, SpriteDraw, SpriteSheetDef,
};
use mge_runtime::prelude::*;
use mge_runtime::sprite_anim::layout_of;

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
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.finish();
    app.cleanup();
    app
}

/// Four frames of 16 by 32 pixels in a row, with a walk and a puff.
fn sheet(app: &mut App) -> Handle<MgeSpriteSheet> {
    let frames = (0..4).map(|at| FrameDef {
        name: format!("frame_{at}"),
        rect: [at * 16, 0, 16, 32],
        pivot: Vec2::new(0.5, 0.0),
        border: [2, 2, 4, 4],
    });
    let def = SpriteSheetDef {
        image_size: UVec2::new(64, 32),
        frames: frames.collect(),
        animations: vec![
            SpriteAnimDef {
                name: "walk".into(),
                frames: vec![0, 1, 2, 3],
                fps: 10.0,
                events: vec![(2, "step".into())],
                ..default()
            },
            SpriteAnimDef {
                name: "puff".into(),
                frames: vec![3, 2],
                fps: 10.0,
                mode: SpriteAnimMode::Once,
                ..default()
            },
        ],
        pixels_per_unit: 16.0,
        ..default()
    };
    let layout = layout_of(&def);
    let layout = app
        .world_mut()
        .resource_mut::<Assets<TextureAtlasLayout>>()
        .add(layout);
    let image = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(Image::default());
    app.world_mut()
        .resource_mut::<Assets<MgeSpriteSheet>>()
        .add(MgeSpriteSheet { def, image, layout })
}

fn frame(name: &str) -> SheetSprite {
    SheetSprite {
        frame: name.into(),
        ..default()
    }
}

fn animator(animation: &str) -> SpriteAnimator {
    SpriteAnimator::new(&SpriteAnimatorDef {
        animation: animation.into(),
        ..default()
    })
}

fn index(app: &App, entity: Entity) -> usize {
    let sprite = app.world().get::<Sprite>(entity).unwrap();
    sprite.texture_atlas.as_ref().unwrap().index
}

#[derive(Resource, Default)]
struct Heard(Vec<String>);

#[test]
fn a_sheet_sprite_gets_an_atlas() {
    let mut app = app();
    let sheet = sheet(&mut app);
    let entity = app
        .world_mut()
        .spawn((Sprite::default(), SpriteSheet(sheet), frame("frame_2")))
        .id();
    app.update();
    assert_eq!(index(&app, entity), 2);
    let sprite = app.world().get::<Sprite>(entity).unwrap();
    // 16 by 32 pixels at 16 pixels a unit
    assert_eq!(sprite.custom_size, Some(Vec2::new(1.0, 2.0)));
    assert_eq!(
        *app.world().get::<Anchor>(entity).unwrap(),
        Anchor::BOTTOM_CENTER
    );
}

#[test]
fn size_anchor_and_slicing_can_be_set() {
    let mut app = app();
    let sheet = sheet(&mut app);
    let wanted = SheetSprite {
        frame: "frame_1".into(),
        size: Some(Vec2::new(5.0, 3.0)),
        anchor: Some(Vec2::ZERO),
        draw: SpriteDraw::Sliced,
    };
    let entity = app
        .world_mut()
        .spawn((Sprite::default(), SpriteSheet(sheet), wanted))
        .id();
    app.update();
    let sprite = app.world().get::<Sprite>(entity).unwrap();
    assert_eq!(sprite.custom_size, Some(Vec2::new(5.0, 3.0)));
    assert!(matches!(sprite.image_mode, SpriteImageMode::Sliced(_)));
    assert_eq!(
        *app.world().get::<Anchor>(entity).unwrap(),
        Anchor::BOTTOM_LEFT
    );
}

#[test]
fn an_animator_flips_the_frames_and_sends_events() {
    let mut app = app();
    app.init_resource::<Heard>();
    let sheet = sheet(&mut app);
    let entity = app
        .world_mut()
        .spawn((
            Sprite::default(),
            SpriteSheet(sheet),
            frame(""),
            animator("walk"),
        ))
        .observe(|event: On<SpriteAnimEvent>, mut heard: ResMut<Heard>| {
            heard.0.push(event.name.clone());
        })
        .id();
    // the first update has no time yet
    app.update();
    assert_eq!(index(&app, entity), 0);
    app.update();
    assert_eq!(index(&app, entity), 1);
    app.update();
    assert_eq!(index(&app, entity), 2);
    assert_eq!(app.world().resource::<Heard>().0, ["step"]);

    // stopped, it stays where it is
    app.world_mut()
        .get_mut::<SpriteAnimator>(entity)
        .unwrap()
        .stop();
    app.update();
    assert_eq!(index(&app, entity), 2);
}

#[test]
fn finished_is_reported_once() {
    let mut app = app();
    app.init_resource::<Heard>();
    let sheet = sheet(&mut app);
    let entity = app
        .world_mut()
        .spawn((
            Sprite::default(),
            SpriteSheet(sheet),
            frame(""),
            animator("puff"),
        ))
        .observe(|event: On<SpriteAnimFinished>, mut heard: ResMut<Heard>| {
            heard.0.push(event.animation.clone());
        })
        .id();
    for _ in 0..8 {
        app.update();
    }
    assert_eq!(app.world().resource::<Heard>().0, ["puff"]);
    assert!(
        app.world()
            .get::<SpriteAnimator>(entity)
            .unwrap()
            .finished()
    );
    // it rests on its last frame
    assert_eq!(index(&app, entity), 2);
}

#[test]
fn a_flipbook_goes_away_when_it_ends() {
    let mut app = app();
    let sheet = sheet(&mut app);
    let entity = app
        .world_mut()
        .spawn((
            Sprite::default(),
            SpriteSheet(sheet),
            frame(""),
            animator("puff"),
            Flipbook,
        ))
        .id();
    app.update();
    assert!(app.world().get_entity(entity).is_ok());
    for _ in 0..4 {
        app.update();
    }
    assert!(app.world().get_entity(entity).is_err());
}
