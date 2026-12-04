//! Plays animation clips on a small arm made of three bones.
//!
//! Clips usually come from files, `server.load("anims/run.anim.ron")`. This
//! example builds them in code to run without any assets.
//!
//! 1: wave, 2: nod, space: pause
//!
//! `cargo run -p mge_runtime --example animation`

use bevy::prelude::*;
use mge_runtime::format::{AnimClipDef, RotChannel};
use mge_runtime::prelude::*;

const BONES: [&str; 3] = ["shoulder", "elbow", "wrist"];

fn main() {
    App::new()
        .add_plugins((
            DefaultPlugins.set(mge_runtime::render_plugin()),
            MgePlugin::default(),
        ))
        .add_systems(Startup, setup)
        .add_systems(Update, switch)
        .add_observer(|finished: On<AnimFinished>| info!("{} is over", finished.state))
        .run();
}

/// Swings every bone around an axis, each a bit later than the one before.
fn swing(axis: Vec3, angle: f32, looping: bool) -> AnimClipDef {
    let mut clip = AnimClipDef::new(2.0);
    clip.looping = looping;
    for (index, bone) in BONES.iter().enumerate() {
        let keys = (0..=20).map(|step| {
            let time = step as f32 * 0.1;
            let phase = time * std::f32::consts::PI - index as f32 * 0.6;
            (time, Quat::from_axis_angle(axis, phase.sin() * angle))
        });
        clip.track_mut(bone).rotation = RotChannel::Sampled(keys.collect());
    }
    clip
}

fn setup(
    mut commands: Commands,
    mut clips: ResMut<Assets<MgeClip>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mesh = meshes.add(Cuboid::new(0.3, 1.0, 0.3));
    let material = materials.add(Color::srgb(0.9, 0.6, 0.3));

    // the animator finds the bones below it by their name
    let arm = commands
        .spawn((
            Transform::default(),
            Visibility::default(),
            MgeAnimator::from_clips([
                ("wave", clips.add(swing(Vec3::Z, 0.6, true))),
                ("nod", clips.add(swing(Vec3::X, 0.4, false))),
            ]),
        ))
        .id();
    let mut parent = arm;
    for (index, bone) in BONES.iter().enumerate() {
        let height = if index == 0 { 0.0 } else { 1.0 };
        parent = commands
            .spawn((
                Name::new(*bone),
                Transform::from_xyz(0.0, height, 0.0),
                Visibility::default(),
                ChildOf(parent),
                children![(
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::from_xyz(0.0, 0.5, 0.0),
                )],
            ))
            .id();
    }

    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 1.5, 7.0).looking_at(Vec3::Y * 1.5, Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight::default(),
        Transform::from_xyz(2.0, 4.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

fn switch(keys: Res<ButtonInput<KeyCode>>, mut animators: Query<&mut MgeAnimator>) {
    for mut animator in &mut animators {
        if keys.just_pressed(KeyCode::Digit1) {
            animator.play("wave");
        }
        if keys.just_pressed(KeyCode::Digit2) {
            animator.replay("nod");
        }
        if keys.just_pressed(KeyCode::Space) {
            animator.paused = !animator.paused;
        }
    }
}
