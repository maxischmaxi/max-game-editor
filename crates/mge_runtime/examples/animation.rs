//! Runs an animator on a small arm made of three bones and lets it reach for a ball.
//!
//! Animators and clips usually come from files made in the editor, a model with
//! an animator spawns with its `MgeAnimator`. This example builds them in code
//! to run without any assets.
//!
//! 1: wave or rest, 2: nod once, 3: reach for the ball, space: pause
//!
//! `cargo run -p mge_runtime --example animation`

use bevy::prelude::*;
use mge_runtime::format::{
    AnimClipDef, AnimatorDef, AssetRef, ConditionDef, ConditionTest, IkChainDef, NamedRef,
    ParamDef, ParamKind, RotChannel, TransitionDef, TransitionFrom,
};
use mge_runtime::prelude::*;

const BONES: [&str; 3] = ["shoulder", "elbow", "wrist"];

fn main() {
    App::new()
        .add_plugins((
            DefaultPlugins.set(mge_runtime::render_plugin()),
            MgePlugin::default(),
        ))
        .add_systems(Startup, setup)
        .add_systems(Update, (switch, circle))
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

/// Rests until `waving` is set, and nods once whenever `nod` is triggered.
fn animator() -> AnimatorDef {
    let clip = |name: &str| NamedRef {
        name: name.into(),
        path: AssetRef::new(""),
    };
    let when = |param: &str, test| ConditionDef {
        param: param.into(),
        test,
    };
    let mut def = AnimatorDef::of_clips(vec![clip("rest"), clip("wave"), clip("nod")]);
    def.params = vec![
        ParamDef {
            name: "waving".into(),
            kind: ParamKind::Bool(false),
        },
        ParamDef {
            name: "nod".into(),
            kind: ParamKind::Trigger,
        },
    ];
    let mut start = TransitionDef::new(TransitionFrom::State(0), 1);
    start.conditions = vec![when("waving", ConditionTest::Is(true))];
    let mut stop = TransitionDef::new(TransitionFrom::State(1), 0);
    stop.conditions = vec![when("waving", ConditionTest::Is(false))];
    let mut nod = TransitionDef::new(TransitionFrom::Any, 2);
    nod.conditions = vec![when("nod", ConditionTest::Trigger)];
    // back to rest once the nod has played to its end
    let mut done = TransitionDef::new(TransitionFrom::State(2), 0);
    done.exit_time = Some(1.0);
    def.layers[0].transitions = vec![start, stop, nod, done];
    def
}

/// The ball the arm reaches for.
#[derive(Component)]
struct Ball;

fn setup(
    mut commands: Commands,
    mut clips: ResMut<Assets<MgeClip>>,
    mut animators: ResMut<Assets<MgeAnimatorAsset>>,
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
            MgeAnimator::new(animators.add(MgeAnimatorAsset {
                def: animator().into(),
                clips: vec![
                    clips.add(swing(Vec3::Z, 0.0, true)),
                    clips.add(swing(Vec3::Z, 0.6, true)),
                    clips.add(swing(Vec3::X, 0.4, false)),
                ],
            }))
            // chains come with the rig of a model, this arm has none
            .with_ik_chain(IkChainDef::new("arm", "wrist", 2)),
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
        Ball,
        Mesh3d(meshes.add(Sphere::new(0.15))),
        MeshMaterial3d(materials.add(Color::srgb(0.3, 0.6, 0.9))),
        Transform::default(),
    ));
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 1.5, 7.0).looking_at(Vec3::Y * 1.5, Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight::default(),
        Transform::from_xyz(2.0, 4.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

fn circle(time: Res<Time>, mut ball: Single<&mut Transform, With<Ball>>) {
    let (sin, cos) = time.elapsed_secs().sin_cos();
    ball.translation = Vec3::new(1.2 + cos * 0.4, 1.6 + sin * 0.6, 0.5);
}

fn switch(
    keys: Res<ButtonInput<KeyCode>>,
    mut animators: Query<&mut MgeAnimator>,
    ball: Single<&Transform, With<Ball>>,
    mut waving: Local<bool>,
    mut reaching: Local<bool>,
) {
    for mut animator in &mut animators {
        if keys.just_pressed(KeyCode::Digit1) {
            *waving = !*waving;
            animator.set_bool("waving", *waving);
        }
        if keys.just_pressed(KeyCode::Digit2) {
            animator.trigger("nod");
        }
        if keys.just_pressed(KeyCode::Digit3) {
            *reaching = !*reaching;
            if !*reaching {
                animator.clear_ik("arm");
            }
        }
        // a target that moves is set again every frame
        if *reaching {
            animator.set_ik("arm", ball.translation);
        }
        if keys.just_pressed(KeyCode::Space) {
            animator.paused = !animator.paused;
        }
    }
}
