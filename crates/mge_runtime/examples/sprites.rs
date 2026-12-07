//! Sprite sheets: one image cut into frames, animations that flip through
//! them, a nine-slice panel and flipbooks that go away by themselves.
//!
//! ```sh
//! cargo run -p mge_runtime --example sprites
//! ```
//!
//! With `MGE_SHOT=<file.png>` it draws into an image instead of the window,
//! saves it after a moment and quits.

use bevy::{
    asset::RenderAssetUsages,
    camera::RenderTarget,
    image::ImageSampler,
    prelude::*,
    render::{
        render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
        view::screenshot::{Screenshot, save_to_disk},
    },
};
use mge_runtime::{
    format::{
        FrameDef, SpriteAnimDef, SpriteAnimMode, SpriteAnimatorDef, SpriteDraw, SpriteSheetDef,
    },
    prelude::*,
    sprite_anim::layout_of,
};

/// Pixels along a side of a frame.
const CELL: u32 = 16;
/// Frames in the sheet: four of a hopping blob, three of a puff, one panel.
const FRAMES: u32 = 8;

fn main() {
    App::new()
        .add_plugins((DefaultPlugins, MgePlugin::default()))
        .add_systems(Startup, setup)
        .add_systems(Update, (puff, shoot))
        .run();
}

/// The colour of a pixel of a frame, `at` is 0..1 from the top left.
fn pixel(frame: u32, at: Vec2) -> [u8; 4] {
    let centred = at * 2.0 - 1.0;
    match frame {
        // a blob that squashes and stretches
        0..=3 => {
            let squash = [1.0, 0.8, 0.6, 0.8][frame as usize];
            let body = Vec2::new(centred.x * squash, (centred.y - 1.0 + squash) / squash);
            let eye = (centred - Vec2::new(0.3, 0.2 - squash * 0.3)).length() < 0.16;
            match (body.length() < 0.8, eye) {
                (true, true) => [30, 30, 50, 255],
                (true, false) => [90, 200, 120, 255],
                _ => [0; 4],
            }
        }
        // a ring that grows and thins
        4..=6 => {
            let grown = (frame - 3) as f32 / 3.0;
            let ring = (centred.length() - grown * 0.8).abs() < 0.3 - grown * 0.2;
            if ring { [255, 255, 255, 255] } else { [0; 4] }
        }
        // a panel with a frame around it
        _ => {
            let edge = centred.abs().max_element() > 0.7;
            if edge {
                [240, 200, 90, 255]
            } else {
                [40, 44, 60, 255]
            }
        }
    }
}

fn picture() -> Image {
    let mut data = Vec::with_capacity((CELL * CELL * FRAMES * 4) as usize);
    for y in 0..CELL {
        for x in 0..CELL * FRAMES {
            let at = (Vec2::new((x % CELL) as f32, y as f32) + 0.5) / CELL as f32;
            data.extend(pixel(x / CELL, at));
        }
    }
    let size = Extent3d {
        width: CELL * FRAMES,
        height: CELL,
        depth_or_array_layers: 1,
    };
    let mut image = Image::new(
        size,
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::nearest();
    image
}

fn sheet() -> SpriteSheetDef {
    let frames = (0..FRAMES).map(|at| FrameDef {
        name: format!("frame_{at}"),
        rect: [at * CELL, 0, CELL, CELL],
        // the blob stands on its feet
        pivot: Vec2::new(0.5, if at < 4 { 0.0 } else { 0.5 }),
        border: if at == 7 { [3; 4] } else { [0; 4] },
    });
    SpriteSheetDef {
        image_size: UVec2::new(CELL * FRAMES, CELL),
        frames: frames.collect(),
        animations: vec![
            SpriteAnimDef {
                name: "hop".into(),
                frames: vec![0, 1, 2, 3],
                fps: 8.0,
                ..default()
            },
            SpriteAnimDef {
                name: "puff".into(),
                frames: vec![4, 5, 6],
                fps: 10.0,
                mode: SpriteAnimMode::Once,
                ..default()
            },
        ],
        pixels_per_unit: 0.25,
        pixelated: true,
        ..default()
    }
}

/// The sheet the puffs come out of.
#[derive(Resource)]
struct Sheet(Handle<MgeSpriteSheet>);

/// The image the scene is drawn into for a screenshot.
#[derive(Component)]
struct Shot(Handle<Image>);

fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut layouts: ResMut<Assets<TextureAtlasLayout>>,
    mut sheets: ResMut<Assets<MgeSpriteSheet>>,
) {
    let mut camera = commands.spawn(Camera2d);
    if std::env::var_os("MGE_SHOT").is_some() {
        let mut image = Image::new_target_texture(1280, 720, TextureFormat::Rgba8UnormSrgb, None);
        // the screenshot copies out of it
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let image = images.add(image);
        camera.insert((RenderTarget::from(image.clone()), Shot(image)));
    }

    let def = sheet();
    let layout = layouts.add(layout_of(&def));
    let image = images.add(picture());
    let sheet = sheets.add(MgeSpriteSheet { def, image, layout });

    // a row of blobs, each a little further into its hop
    for at in 0..5 {
        let animator = SpriteAnimatorDef {
            animation: "hop".into(),
            speed: 0.6 + at as f32 * 0.2,
            ..default()
        };
        commands.spawn((
            Sprite::default(),
            SpriteSheet(sheet.clone()),
            SheetSprite::default(),
            SpriteAnimator::new(&animator),
            Transform::from_xyz(-320.0 + at as f32 * 110.0, 40.0, 0.0),
        ));
    }
    // the panel stretched without smearing its frame
    commands.spawn((
        Sprite::default(),
        SpriteSheet(sheet.clone()),
        SheetSprite {
            frame: "frame_7".into(),
            size: Some(Vec2::new(620.0, 120.0)),
            draw: SpriteDraw::Sliced,
            ..default()
        },
        Transform::from_xyz(-100.0, -140.0, 0.0),
    ));
    // the same stretched plainly, for comparison
    commands.spawn((
        Sprite::default(),
        SpriteSheet(sheet.clone()),
        SheetSprite {
            frame: "frame_7".into(),
            size: Some(Vec2::new(200.0, 120.0)),
            ..default()
        },
        Transform::from_xyz(380.0, -140.0, 0.0),
    ));
    commands.insert_resource(Sheet(sheet));
}

/// A puff now and then, each goes away when it ends.
fn puff(
    mut commands: Commands,
    sheet: Res<Sheet>,
    time: Res<Time>,
    mut next: Local<f32>,
    mut count: Local<u32>,
) {
    if time.elapsed_secs() < *next {
        return;
    }
    *next = time.elapsed_secs() + 0.25;
    *count += 1;
    let place = Vec3::new(
        300.0 + (*count % 3) as f32 * 90.0,
        60.0 + (*count % 2) as f32 * 60.0,
        1.0,
    );
    let animator = SpriteAnimatorDef {
        animation: "puff".into(),
        speed: 0.4,
        ..default()
    };
    commands.spawn((
        Sprite::default(),
        SpriteSheet(sheet.0.clone()),
        SheetSprite::default(),
        SpriteAnimator::new(&animator),
        Flipbook,
        Transform::from_translation(place),
    ));
}

fn shoot(
    mut commands: Commands,
    shots: Query<&Shot>,
    time: Res<Time>,
    mut taken: Local<bool>,
    mut exit: MessageWriter<AppExit>,
) {
    let Ok(shot) = shots.single() else {
        return;
    };
    let file = std::env::var("MGE_SHOT").unwrap();
    // frames come fast without a window, the shaders take their time
    if !*taken && time.elapsed_secs() > 4.0 {
        *taken = true;
        commands
            .spawn(Screenshot::image(shot.0.clone()))
            .observe(save_to_disk(file));
    } else if *taken && (std::path::Path::new(&file).exists() || time.elapsed_secs() > 20.0) {
        exit.write(AppExit::Success);
    }
}
