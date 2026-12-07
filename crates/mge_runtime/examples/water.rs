//! A pond in a hollow, a round pool and the sea around them.
//!
//! ```text
//! cargo run -p mge_runtime --example water
//! ```
//!
//! With `MGE_SHOT=<file.png>` it draws into an image instead of the window,
//! saves it after a moment and quits.

use bevy::{
    camera::RenderTarget,
    prelude::*,
    render::view::screenshot::{Screenshot, save_to_disk},
};
use mge_runtime::prelude::*;

fn main() {
    App::new()
        .add_plugins((DefaultPlugins, MgePlugin::default()))
        .add_systems(Startup, setup)
        .add_systems(Update, shoot)
        .run();
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let place = Transform::from_xyz(-14.0, 9.0, 20.0).looking_at(Vec3::new(2.0, 0.0, 0.0), Vec3::Y);
    // the mark lets the water read how deep it is
    let mut camera = commands.spawn((Camera3d::default(), place, WantsDepthPrepass));
    if std::env::var_os("MGE_SHOT").is_some() {
        let format = bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb;
        let mut image = Image::new_target_texture(1280, 720, format, None);
        // the screenshot copies out of it
        image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
        let image = images.add(image);
        camera.insert((RenderTarget::from(image.clone()), Shot(image)));
    }
    commands.spawn((
        DirectionalLight {
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(6.0, 10.0, -8.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    let sand = materials.add(Color::srgb(0.76, 0.68, 0.5));
    let stone = materials.add(Color::srgb(0.45, 0.45, 0.48));
    // an island that slopes into the sea
    commands.spawn((
        Mesh3d(meshes.add(Cone::new(30.0, 6.0))),
        MeshMaterial3d(sand.clone()),
        Transform::from_xyz(0.0, -2.2, 0.0),
    ));
    for (x, z, height) in [(-3.0, 2.0, 3.0), (7.0, -4.0, 2.0), (2.0, 7.0, 1.4)] {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(1.5, height, 1.5))),
            MeshMaterial3d(stone.clone()),
            Transform::from_xyz(x, height * 0.5 - 0.6, z),
        ));
    }

    commands.spawn(Sea::new(&SeaDef::default(), None));
    // a pool above the sea, with a rim
    let pool = WaterDef {
        shape: WaterShape::Circle { radius: 3.0 },
        look: WaterLook {
            depth_range: 1.5,
            ..default()
        },
    };
    commands.spawn((
        Mesh3d(meshes.add(Cylinder::new(3.3, 1.0))),
        MeshMaterial3d(stone),
        Transform::from_xyz(-6.0, 1.6, -3.0),
    ));
    commands.spawn((Water::new(pool, None), Transform::from_xyz(-6.0, 2.3, -3.0)));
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
