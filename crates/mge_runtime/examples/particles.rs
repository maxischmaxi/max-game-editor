//! A fountain, smoke and bursts on click. `S` turns on ten thousand particles.
//!
//! ```text
//! cargo run -p mge_runtime --example particles
//! ```

use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;
use mge_runtime::format::{
    BurstDef, Document, EffectBlend, EffectCurve, EffectDef, EffectGradient, EmitShape, EmitterDef,
    FloatRange, Rgba,
};
use mge_runtime::prelude::*;

fn fountain() -> EffectDef {
    EffectDef {
        emitters: vec![EmitterDef {
            name: "water".into(),
            blend: EffectBlend::Additive,
            max_particles: 600,
            rate: 200.0,
            shape: EmitShape::Cone {
                angle: 12.0,
                radius: 0.1,
            },
            lifetime: FloatRange::new(1.6, 2.2),
            speed: FloatRange::new(6.0, 7.5),
            size: FloatRange::new(0.08, 0.16),
            color: Rgba::rgb(0.3, 0.6, 1.0),
            gravity: Vec3::new(0.0, -9.81, 0.0),
            stretch: 0.04,
            ..default()
        }],
    }
}

fn smoke() -> EffectDef {
    EffectDef {
        emitters: vec![EmitterDef {
            name: "smoke".into(),
            max_particles: 200,
            rate: 25.0,
            shape: EmitShape::Cone {
                angle: 15.0,
                radius: 0.3,
            },
            lifetime: FloatRange::new(3.0, 4.0),
            speed: FloatRange::new(0.6, 1.0),
            size: FloatRange::new(0.6, 0.9),
            rotation: FloatRange::new(0.0, 360.0),
            spin: FloatRange::new(-30.0, 30.0),
            drag: 0.2,
            size_over_life: EffectCurve::line(0.5, 2.5),
            alpha_over_life: EffectCurve {
                keys: vec![(0.0, 0.0), (0.15, 0.5), (1.0, 0.0)],
            },
            color_over_life: EffectGradient {
                stops: vec![
                    (0.0, Rgba::rgb(0.9, 0.5, 0.2)),
                    (0.3, Rgba::rgb(0.3, 0.3, 0.3)),
                ],
            },
            ..default()
        }],
    }
}

fn burst() -> EffectDef {
    EffectDef {
        emitters: vec![EmitterDef {
            name: "sparks".into(),
            blend: EffectBlend::Additive,
            max_particles: 64,
            rate: 0.0,
            bursts: vec![BurstDef {
                time: 0.0,
                count: FloatRange::new(30.0, 40.0),
            }],
            duration: 0.1,
            looping: false,
            shape: EmitShape::Sphere {
                radius: 0.05,
                surface: true,
            },
            lifetime: FloatRange::new(0.5, 0.9),
            speed: FloatRange::new(2.0, 5.0),
            size: FloatRange::new(0.05, 0.1),
            color: Rgba::rgb(1.0, 0.8, 0.3),
            gravity: Vec3::new(0.0, -6.0, 0.0),
            drag: 1.5,
            stretch: 0.05,
            ..default()
        }],
    }
}

fn crowd() -> EffectDef {
    let emitter = EmitterDef {
        blend: EffectBlend::Additive,
        max_particles: 3400,
        rate: 1700.0,
        shape: EmitShape::Sphere {
            radius: 3.0,
            surface: false,
        },
        lifetime: FloatRange::fixed(2.0),
        speed: FloatRange::new(0.5, 2.0),
        size: FloatRange::new(0.04, 0.08),
        color: Rgba::rgb(0.6, 1.0, 0.5),
        ..default()
    };
    EffectDef {
        emitters: vec![emitter.clone(), emitter.clone(), emitter],
    }
}

#[derive(Component)]
struct Crowd;

fn main() {
    let folder = std::env::temp_dir().join("mge_particles_example");
    std::fs::create_dir_all(&folder).unwrap();
    for (name, effect) in [
        ("fountain", fountain()),
        ("smoke", smoke()),
        ("burst", burst()),
        ("crowd", crowd()),
    ] {
        let path = folder.join(format!("{name}.vfx.ron"));
        std::fs::write(path, effect.to_ron().unwrap()).unwrap();
    }

    App::new()
        .add_plugins((
            DefaultPlugins.set(AssetPlugin {
                file_path: folder.to_string_lossy().into_owned(),
                ..default()
            }),
            FrameTimeDiagnosticsPlugin::default(),
            MgePlugin::default(),
        ))
        .insert_resource(ClearColor(Color::srgb(0.03, 0.03, 0.05)))
        .add_systems(Startup, setup)
        .add_systems(Update, (click, stress, title))
        .run();
}

fn setup(mut commands: Commands, server: Res<AssetServer>) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 3.0, 12.0).looking_at(Vec3::new(0.0, 2.0, 0.0), Vec3::Y),
    ));
    commands.spawn((
        ParticleEffect::new(server.load("fountain.vfx.ron")),
        Transform::from_xyz(-3.0, 0.0, 0.0),
    ));
    commands.spawn((
        ParticleEffect::new(server.load("smoke.vfx.ron")),
        Transform::from_xyz(3.0, 0.0, 0.0),
    ));
}

/// A burst where the mouse points, on the plane through the origin.
fn click(
    buttons: Res<ButtonInput<MouseButton>>,
    window: Single<&Window>,
    camera: Single<(&Camera, &GlobalTransform)>,
    mut effects: Effects,
) {
    if !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    let (camera, place) = *camera;
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let Ok(ray) = camera.viewport_to_world(place, cursor) else {
        return;
    };
    let Some(distance) = ray.intersect_plane(Vec3::ZERO, InfinitePlane3d::new(Vec3::Z)) else {
        return;
    };
    effects.spawn("burst.vfx.ron", ray.get_point(distance));
}

fn stress(
    keys: Res<ButtonInput<KeyCode>>,
    crowd: Query<Entity, With<Crowd>>,
    server: Res<AssetServer>,
    mut commands: Commands,
) {
    if !keys.just_pressed(KeyCode::KeyS) {
        return;
    }
    if crowd.is_empty() {
        commands.spawn((
            Crowd,
            ParticleEffect::new(server.load("crowd.vfx.ron")),
            Transform::from_xyz(0.0, 3.0, 0.0),
        ));
    }
    for entity in &crowd {
        commands.entity(entity).despawn();
    }
}

fn title(
    count: Res<ParticleCount>,
    diagnostics: Res<DiagnosticsStore>,
    mut window: Single<&mut Window>,
) {
    let fps = diagnostics
        .get(&FrameTimeDiagnosticsPlugin::FPS)
        .and_then(|fps| fps.smoothed())
        .unwrap_or_default();
    window.title = format!("{} particles, {fps:.0} fps", count.0);
}
