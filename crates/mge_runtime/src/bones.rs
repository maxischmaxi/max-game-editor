//! Keeps entities on the bones of a model, like the colliders of its limbs.

use bevy::math::Affine3A;
use bevy::prelude::*;

use crate::anim::MgeAnimSystems;

/// Puts the entity on a bone of the model its parent carries.
///
/// The baked colliders of a model that follow a bone carry this, so a hit
/// can be told apart by the bone it landed on.
#[derive(Component, Debug, Clone)]
pub struct MgeBoneFollow {
    /// Name of the bone inside the model.
    pub bone: String,
    /// Pose of the entity seen from the bone.
    pub(crate) local: Affine3A,
    /// Moves the result inside the parent, the offset of a collider.
    pub(crate) offset: Affine3A,
    target: Option<Entity>,
}

impl MgeBoneFollow {
    /// `pose` is where the entity sits while the bone is at `rest`, both seen
    /// from the parent.
    pub fn new(bone: impl Into<String>, rest: Affine3A, pose: Affine3A) -> Self {
        Self {
            bone: bone.into(),
            local: rest.inverse() * pose,
            offset: Affine3A::IDENTITY,
            target: None,
        }
    }

    pub fn with_offset(mut self, offset: Affine3A) -> Self {
        self.offset = offset;
        self
    }

    /// Entity of the bone, once the model is there.
    pub fn target(&self) -> Option<Entity> {
        self.target
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        follow_bones
            .after(MgeAnimSystems::Ik)
            .before(TransformSystems::Propagate),
    );
}

fn follow_bones(
    mut followers: Query<(&mut MgeBoneFollow, &ChildOf, &mut Transform)>,
    children: Query<&Children>,
    names: Query<&Name>,
    bones: Query<(&Transform, &ChildOf), Without<MgeBoneFollow>>,
) {
    for (mut follow, parent, mut transform) in &mut followers {
        let root = parent.parent();
        if follow.target.is_none_or(|bone| !bones.contains(bone)) {
            let found = children.iter_descendants(root).find(|entity| {
                names
                    .get(*entity)
                    .is_ok_and(|name| name.as_str() == follow.bone)
            });
            if found != follow.target {
                follow.target = found;
            }
        }
        let Some(bone) = follow.target else {
            continue;
        };
        let Some(pose) = pose_below(bone, root, &bones) else {
            follow.target = None;
            continue;
        };
        let pose = Transform::from_matrix(Mat4::from(follow.offset * pose * follow.local));
        if *transform != pose {
            *transform = pose;
        }
    }
}

/// Pose of `bone` seen from `root`, none when it is not below it.
fn pose_below(
    bone: Entity,
    root: Entity,
    bones: &Query<(&Transform, &ChildOf), Without<MgeBoneFollow>>,
) -> Option<Affine3A> {
    let mut pose = Affine3A::IDENTITY;
    let mut entity = bone;
    while entity != root {
        let (transform, parent) = bones.get(entity).ok()?;
        pose = transform.compute_affine() * pose;
        entity = parent.parent();
    }
    Some(pose)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((TransformPlugin, crate::anim::plugin_sets, plugin));
        app
    }

    #[test]
    fn a_follower_moves_with_its_bone() {
        let mut app = app();
        let world = app.world_mut();
        let root = world.spawn(Transform::from_xyz(10.0, 0.0, 0.0)).id();
        let armature = world
            .spawn((Transform::from_scale(Vec3::splat(0.5)), ChildOf(root)))
            .id();
        let rest = Transform::from_xyz(0.0, 2.0, 0.0);
        let bone = world
            .spawn((Name::new("arm"), rest, ChildOf(armature)))
            .id();
        // the bone rests at y 1 seen from the root, the shape a bit above it
        let rest =
            Affine3A::from_scale_rotation_translation(Vec3::splat(0.5), Quat::IDENTITY, Vec3::Y);
        let pose = Affine3A::from_translation(Vec3::new(0.0, 1.5, 0.0));
        let follower = world
            .spawn((
                Transform::from_xyz(0.0, 1.5, 0.0),
                MgeBoneFollow::new("arm", rest, pose),
                ChildOf(root),
            ))
            .id();
        app.update();
        let at = |app: &App| *app.world().get::<Transform>(follower).unwrap();
        assert!(
            at(&app)
                .translation
                .abs_diff_eq(Vec3::new(0.0, 1.5, 0.0), 1e-5)
        );
        assert!(at(&app).scale.abs_diff_eq(Vec3::ONE, 1e-5));

        // a quarter turn around z swings what was above the bone to its left
        let turned = Transform::from_xyz(0.0, 4.0, 0.0)
            .with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
        *app.world_mut().get_mut::<Transform>(bone).unwrap() = turned;
        app.update();
        let moved = at(&app);
        assert!(
            moved
                .translation
                .abs_diff_eq(Vec3::new(-0.5, 2.0, 0.0), 1e-5),
            "{moved:?}"
        );
        let global = app.world().get::<GlobalTransform>(follower).unwrap();
        assert!(
            global
                .translation()
                .abs_diff_eq(Vec3::new(9.5, 2.0, 0.0), 1e-5)
        );
    }

    #[test]
    fn a_follower_waits_for_its_bone_and_finds_a_new_one() {
        let mut app = app();
        let world = app.world_mut();
        let root = world.spawn(Transform::default()).id();
        let follow = MgeBoneFollow::new("arm", Affine3A::IDENTITY, Affine3A::IDENTITY);
        let follower = world
            .spawn((Transform::default(), follow, ChildOf(root)))
            .id();
        app.update();
        let target = |app: &App| app.world().get::<MgeBoneFollow>(follower).unwrap().target();
        assert_eq!(target(&app), None);

        let spawn = |app: &mut App, x| {
            let bone = (
                Name::new("arm"),
                Transform::from_xyz(x, 0.0, 0.0),
                ChildOf(root),
            );
            app.world_mut().spawn(bone).id()
        };
        let first = spawn(&mut app, 1.0);
        app.update();
        assert_eq!(target(&app), Some(first));

        // the model was loaded again
        app.world_mut().entity_mut(first).despawn();
        let second = spawn(&mut app, 2.0);
        app.update();
        assert_eq!(target(&app), Some(second));
        let at = app.world().get::<Transform>(follower).unwrap().translation;
        assert!(at.abs_diff_eq(Vec3::new(2.0, 0.0, 0.0), 1e-5));
    }
}
