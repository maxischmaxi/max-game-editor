//! Rings, stains and a blob shadow projected onto a floor and a ramp.
//!
//! ```text
//! cargo run -p mge_runtime --example decals
//! ```
//!
//! With `MGE_SHOT=<file.png>` it draws into an image instead of the window,
//! saves it after a moment and quits.

use bevy::{
    asset::RenderAssetUsages,
    camera::RenderTarget,
    prelude::*,
    render::{
        render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
        view::screenshot::{Screenshot, save_to_disk},
    },
};
use mge_runtime::{format::Rgba, prelude::*};

fn main() {
    App::new()
        .add_plugins((DefaultPlugins, MgePlugin::default()))
        .add_systems(Startup, setup)
        .add_systems(Update, (pulse, shoot))
        .run();
}

/// A white image whose alpha is what `shade` says for a place in -1..1.
fn picture(shade: impl Fn(Vec2) -> f32) -> Image {
    const SIZE: u32 = 128;
    let mut data = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let place = (Vec2::new(x as f32, y as f32) + 0.5) / SIZE as f32 * 2.0 - 1.0;
            let alpha = (shade(place).clamp(0.0, 1.0) * 255.0) as u8;
            data.extend([255, 255, 255, alpha]);
        }
    }
    let size = Extent3d {
        width: SIZE,
        height: SIZE,
        depth_or_array_layers: 1,
    };
    let format = TextureFormat::Rgba8UnormSrgb;
    Image::new(
        size,
        TextureDimension::D2,
        data,
        format,
        RenderAssetUsages::default(),
    )
}

/// The ring that grows and shrinks.
#[derive(Component)]
struct Pulse;

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let place = Transform::from_xyz(-7.0, 8.0, 11.0).looking_at(Vec3::new(0.0, 0.5, 0.0), Vec3::Y);
    // decals read the depth of what lies under them
    let mut camera = commands.spawn((Camera3d::default(), place, WantsDepthPrepass));
    if std::env::var_os("MGE_SHOT").is_some() {
        let mut image = Image::new_target_texture(1280, 720, TextureFormat::Rgba8UnormSrgb, None);
        // the screenshot copies out of it
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let image = images.add(image);
        camera.insert((RenderTarget::from(image.clone()), Shot(image)));
    }
    commands.spawn((
        DirectionalLight {
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(6.0, 10.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    let ground = materials.add(Color::srgb(0.55, 0.6, 0.5));
    let stone = materials.add(Color::srgb(0.7, 0.7, 0.72));
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(30.0, 30.0))),
        MeshMaterial3d(ground),
    ));
    // a ramp the decals bend over
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(6.0, 0.4, 4.0))),
        MeshMaterial3d(stone.clone()),
        Transform::from_xyz(3.0, 0.6, -1.0).with_rotation(Quat::from_rotation_z(0.25)),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(1.0, 1.0, 1.0))),
        MeshMaterial3d(stone.clone()),
        Transform::from_xyz(-3.0, 0.5, 1.0),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(0.5))),
        MeshMaterial3d(stone),
        Transform::from_xyz(-0.5, 1.6, 3.0),
    ));

    // the pictures leave a clear border, so nothing smears at the edge
    let ring = images.add(picture(|place| {
        let radius = place.length();
        (1.0 - (radius - 0.8).abs() / 0.08).min(1.0) * 4.0
    }));
    let blob = images.add(picture(|place| {
        (1.0 - place.length() / 0.9).max(0.0).powi(2) * 0.8
    }));
    let stain = images.add(picture(|place| {
        let wobble = (place.x * 7.0).sin() * (place.y * 5.0).cos() * 0.15;
        (0.75 + wobble - place.length()) * 3.0
    }));

    // a ring under the selected box, three lines in a game
    let gold = Color::srgb(1.0, 0.8, 0.2);
    let at = Vec3::new(-3.0, 0.0, 1.0);
    commands
        .spawn_decal(ring.clone(), at, Vec2::splat(2.6), gold)
        .insert(Pulse);

    // a blob shadow: a soft dark circle that multiplies
    let shadow = DecalDef {
        size: Vec2::splat(1.6),
        blend: DecalBlend::Multiply,
        ..default()
    };
    commands.spawn((
        Decal::new(
            DecalDef {
                color: Rgba([0.2, 0.2, 0.2, 1.0]),
                ..shadow
            },
            Some(blob),
        ),
        Transform::from_xyz(-0.5, 0.0, 3.0),
    ));

    // dirt over the edge of the ramp, with a glowing ring on top of it
    let dirt = DecalDef {
        size: Vec2::new(5.0, 3.5),
        color: Rgba([0.25, 0.16, 0.08, 0.9]),
        ..default()
    };
    commands.spawn((
        Decal::new(dirt, Some(stain)),
        Transform::from_xyz(1.0, 0.8, -0.5),
    ));
    let glow = DecalDef {
        size: Vec2::splat(2.0),
        color: Rgba([0.2, 0.7, 1.0, 1.0]),
        emissive: 4.0,
        blend: DecalBlend::Additive,
        order: 1,
        ..default()
    };
    commands.spawn((
        Decal::new(glow, Some(ring)),
        Transform::from_xyz(1.5, 0.8, -0.5),
    ));
}

fn pulse(time: Res<Time>, mut rings: Query<&mut Decal, With<Pulse>>) {
    for mut ring in &mut rings {
        ring.def.size = Vec2::splat(2.6 + (time.elapsed_secs() * 3.0).sin() * 0.2);
    }
}

/// The image the camera draws into.
#[derive(Component)]
struct Shot(Handle<Image>);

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
