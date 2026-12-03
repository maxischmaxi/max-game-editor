//! Turns the neutral physics components into avian2d components.

use avian2d::prelude::*;
use bevy::prelude::*;
use mge_format::{BodyKind, ColliderDef, ColliderShape, MapKind, MassDef, RigidBodyDef};

use crate::components::{MapInfo, MapReady, MgeColliders, MgeRigidBody};
use crate::spawn::transform_of;
use crate::{MgeSettings, MgeSystems};

pub(crate) fn plugin(app: &mut App) {
    app.add_observer(add_rigid_body)
        .add_observer(add_colliders)
        .add_observer(apply_gravity)
        .add_systems(PreUpdate, rest_colliders.after(MgeSystems::Spawn));
}

fn add_rigid_body(
    add: On<Add<MgeRigidBody>>,
    bodies: Query<(&MgeRigidBody, Option<&MgeColliders>)>,
    mut commands: Commands,
) {
    let Ok((MgeRigidBody(def), colliders)) = bodies.get(add.entity) else {
        return;
    };
    // with both physics features only bodies with 2d colliders belong to avian2d
    if cfg!(feature = "avian3d") && !colliders.is_some_and(MgeColliders::is_2d) {
        return;
    }
    let mut entity = commands.entity(add.entity);
    entity.insert((
        match def.kind {
            BodyKind::Static => RigidBody::Static,
            BodyKind::Dynamic => RigidBody::Dynamic,
            BodyKind::Kinematic => RigidBody::Kinematic,
        },
        LinearDamping(def.linear_damping),
        AngularDamping(def.angular_damping),
        GravityScale(def.gravity_scale),
        locked_axes(def),
        LinearVelocity(def.initial_linear_velocity.truncate()),
        // 2d bodies rotate around z
        AngularVelocity(def.initial_angular_velocity.z),
    ));
    if !matches!(def.kind, BodyKind::Static) {
        // physics runs in fixed steps, drawn in between it would stutter
        entity.insert(TransformInterpolation);
    }
    if let MassDef::Explicit(mass) = def.mass {
        // without NoAutoMass the collider masses would be added on top
        entity.insert((Mass(mass), NoAutoMass));
    }
    if def.ccd {
        entity.insert(SweptCcd::new());
    }
}

/// Colliders without a body of their own, or of an entity above them, stand
/// still: avian only lets things collide with colliders that have a body.
fn rest_colliders(
    added: Query<(Entity, &MgeColliders), (Added<MgeColliders>, Without<MgeRigidBody>)>,
    parents: Query<&ChildOf>,
    bodies: Query<(), Or<(With<MgeRigidBody>, With<RigidBody>)>>,
    mut commands: Commands,
) {
    for (entity, colliders) in &added {
        // with both physics features only 2d colliders belong to avian2d
        if cfg!(feature = "avian3d") && !colliders.is_2d() {
            continue;
        }
        if bodies.contains(entity)
            || parents
                .iter_ancestors(entity)
                .any(|above| bodies.contains(above))
        {
            continue;
        }
        commands.entity(entity).insert(RigidBody::Static);
    }
}

fn locked_axes(def: &RigidBodyDef) -> LockedAxes {
    let [tx, ty, _] = def.locked_axes.translation;
    let mut axes = LockedAxes::new();
    if tx {
        axes = axes.lock_translation_x();
    }
    if ty {
        axes = axes.lock_translation_y();
    }
    if def.locked_axes.rotation[2] {
        axes = axes.lock_rotation();
    }
    axes
}

fn add_colliders(
    add: On<Add<MgeColliders>>,
    colliders: Query<&MgeColliders>,
    mut commands: Commands,
) {
    let Ok(MgeColliders(defs)) = colliders.get(add.entity) else {
        return;
    };
    let built: Vec<(&ColliderDef, Collider)> = defs
        .iter()
        .filter_map(|def| Some((def, build(def)?)))
        .collect();

    // a single centered collider lives on the entity itself, anything else gets
    // child entities so every collider keeps its own offset and surface values
    let on_entity = built.len() == 1 && transform_of(&built[0].0.offset) == Transform::IDENTITY;
    for (def, collider) in built {
        let mut entity = if on_entity {
            commands.entity(add.entity)
        } else {
            let mut child = commands.spawn((transform_of(&def.offset), Visibility::default()));
            child.insert(ChildOf(add.entity));
            child
        };
        entity.insert((
            collider,
            CollisionLayers::from_bits(def.layers.memberships, def.layers.filters),
            ColliderDensity(def.density),
            Friction::new(def.friction),
            Restitution::new(def.restitution),
        ));
        if def.sensor {
            entity.insert(Sensor);
        }
    }
}

fn build(def: &ColliderDef) -> Option<Collider> {
    Some(match &def.shape {
        ColliderShape::Rect { size } => Collider::rectangle(size.x, size.y),
        ColliderShape::Circle { radius } => Collider::circle(*radius),
        // the format stores the full height, avian wants the straight part only
        ColliderShape::Capsule2d { radius, height } => {
            Collider::capsule(*radius, (height - 2.0 * radius).max(0.0))
        }
        ColliderShape::Polygon { points } => {
            let collider = Collider::convex_hull(points);
            if collider.is_none() {
                warn!("could not build a collider from a polygon");
            }
            collider?
        }
        // handled by the 3d bridge
        _ => return None,
    })
}

fn apply_gravity(
    ready: On<MapReady>,
    maps: Query<&MapInfo>,
    settings: Res<MgeSettings>,
    mut commands: Commands,
) {
    let Ok(map) = maps.get(ready.entity) else {
        return;
    };
    if settings.apply_map_settings && map.kind == MapKind::D2 {
        commands.insert_resource(Gravity(map.settings.gravity.truncate()));
    }
}
