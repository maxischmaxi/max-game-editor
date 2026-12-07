//! Plays the open effect on the stage of the vfx workspace, as the game would.

use bevy::prelude::*;
use mge_format::{EmitShape, EmitterDef};
use mge_runtime::particles::{
    EffectAlive, EffectState, MgeEffect, ParticleEffect, ParticlesPaused,
};
use mge_runtime::paths::resolve;

use crate::{
    preview::project_root, project::EffectDoc, state::Editor, theme, vfx_edit::Backdrop,
    workspace::Workspace,
};

/// Seconds an effect that ended rests before it starts again.
const REST: f32 = 0.5;
/// Radius of the circle a moving emitter goes in.
const CIRCLE: f32 = 2.0;
pub const LIGHT_COLOR: Color = Color::srgb(0.78, 0.79, 0.81);

pub fn plugin(app: &mut App) {
    app.init_resource::<Stage>()
        .add_systems(Update, (stage, draw).chain());
}

/// The effect on the stage.
#[derive(Component)]
struct VfxStage;

#[derive(Resource, Default)]
struct Stage {
    handle: Option<Handle<MgeEffect>>,
    /// Name, revision and hidden emitters the asset was built from.
    built: Option<(String, u64, Vec<usize>)>,
    rest: f32,
    angle: f32,
}

/// The effect as the runtime wants it, with what is not saved yet.
fn asset(doc: &EffectDoc, hidden: &[usize], server: &AssetServer) -> MgeEffect {
    let mut def = doc.def.clone();
    for index in hidden {
        // silent instead of gone, the others keep their particles
        if let Some(emitter) = def.emitters.get_mut(*index) {
            emitter.rate = 0.0;
            emitter.bursts.clear();
        }
    }
    let root = project_root();
    let textures = (def.emitters.iter())
        .map(|emitter| {
            (emitter.texture.as_ref()).map(|texture| server.load(resolve(&root, texture)))
        })
        .collect();
    MgeEffect { def, textures }
}

#[allow(clippy::too_many_arguments)]
fn stage(
    time: Res<Time>,
    mut commands: Commands,
    mut editor: ResMut<Editor>,
    mut stage: ResMut<Stage>,
    mut paused: ResMut<ParticlesPaused>,
    mut assets: ResMut<Assets<MgeEffect>>,
    server: Res<AssetServer>,
    mut staged: Query<
        (
            Entity,
            &mut ParticleEffect,
            &mut Transform,
            &EffectState,
            Has<EffectAlive>,
        ),
        With<VfxStage>,
    >,
) {
    let editor = editor.bypass_change_detection();
    let open = editor.workspace == Workspace::Vfx;
    paused.set_if_neq(ParticlesPaused(!open && !editor.show_effects));
    let Some(doc) = editor.effect_doc().filter(|_| open) else {
        for (entity, ..) in &staged {
            commands.entity(entity).despawn();
        }
        *stage = Stage::default();
        return;
    };

    let mut hidden: Vec<usize> = editor.vfx.hidden.iter().copied().collect();
    hidden.sort_unstable();
    let wanted = (doc.name.clone(), doc.revision, hidden);
    if stage.built.as_ref() != Some(&wanted) {
        let asset = asset(doc, &wanted.2, &server);
        match &stage.handle {
            Some(handle) => {
                let _ = assets.insert(handle.id(), asset);
            }
            None => stage.handle = Some(assets.add(asset)),
        }
        // another effect starts from the beginning
        let other = (stage.built.as_ref()).is_none_or(|built| built.0 != wanted.0);
        editor.vfx.restart |= other;
        stage.built = Some(wanted);
    }
    let Some(handle) = stage.handle.clone() else {
        return;
    };
    let Ok((_, mut effect, mut transform, state, alive)) = staged.single_mut() else {
        commands.spawn((VfxStage, ParticleEffect::new(handle)));
        return;
    };

    let speed = if editor.vfx.slow { 0.25 } else { 1.0 };
    if effect.speed != speed {
        effect.speed = speed;
    }
    let step = time.delta_secs() * speed;
    if editor.vfx.moving {
        stage.angle = (stage.angle + step * 1.5) % std::f32::consts::TAU;
        transform.translation = Vec3::new(stage.angle.cos(), 0.0, stage.angle.sin()) * CIRCLE;
    } else if transform.translation != Vec3::ZERO {
        stage.angle = 0.0;
        transform.translation = Vec3::ZERO;
    }
    if alive {
        stage.rest = 0.0;
    } else {
        stage.rest += time.delta_secs();
    }
    let again = editor.vfx.repeat && !alive && stage.rest > REST;
    if std::mem::take(&mut editor.vfx.restart) || again {
        stage.rest = 0.0;
        effect.restart();
    }
    editor.vfx.particles = state.particles();
}

/// Lines of the shape particles start in.
fn shape(gizmos: &mut Gizmos, emitter: &EmitterDef, at: Vec3, color: Color) {
    let flat = Isometry3d::new(at, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
    match emitter.shape {
        EmitShape::Point => {
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                gizmos.line(at - axis * 0.1, at + axis * 0.1, color);
            }
        }
        EmitShape::Cone { angle, radius } => {
            let angle = angle.clamp(0.0, 180.0).to_radians();
            let (out, up) = angle.sin_cos();
            gizmos.circle(flat, radius.max(0.0), color);
            if angle < 3.1 {
                let top = Isometry3d::new(at + Vec3::Y * up, flat.rotation);
                gizmos.circle(top, radius.max(0.0) + out, color);
            }
            for side in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
                let from = at + side * radius.max(0.0);
                gizmos.line(from, from + side * out + Vec3::Y * up, color);
            }
        }
        EmitShape::Sphere { radius, .. } => {
            gizmos.primitive_3d(
                &Sphere::new(radius.max(0.0)),
                Isometry3d::from_translation(at),
                color,
            );
        }
        EmitShape::Box { size } => {
            gizmos.primitive_3d(
                &Cuboid::from_size(size.abs()),
                Isometry3d::from_translation(at),
                color,
            );
        }
        EmitShape::Circle { radius } => {
            gizmos.circle(flat, radius.max(0.0), color);
        }
    }
}

fn draw(editor: Res<Editor>, staged: Query<&Transform, With<VfxStage>>, mut gizmos: Gizmos) {
    if editor.workspace != Workspace::Vfx {
        return;
    }
    let (Some(doc), Ok(transform)) = (editor.effect_doc(), staged.single()) else {
        return;
    };
    let Some(emitter) = doc.def.emitters.get(editor.vfx.emitter) else {
        return;
    };
    let [r, g, b, _] = theme::ACCENT.to_array();
    shape(
        &mut gizmos,
        emitter,
        transform.translation,
        Color::srgb_u8(r, g, b),
    );
}

/// What the stage is cleared with.
pub fn backdrop(editor: &Editor) -> Option<Color> {
    (editor.workspace == Workspace::Vfx && editor.vfx.backdrop == Backdrop::Light)
        .then_some(LIGHT_COLOR)
}
