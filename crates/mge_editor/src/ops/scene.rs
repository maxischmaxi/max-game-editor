//! Rays into the scene as it is drawn, and setting entities down on what lies below them.

use bevy::{
    ecs::system::SystemState,
    picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings},
    prelude::*,
};
use mge_format::EntityId;
use mge_runtime::MgeEntity;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Ctx, Mode, OpError, OpResult, OpSpec, Reply, doc_property, done, entity::world_of, object,
    open_for_edit, parse,
};
use crate::{camera::ViewportCamera, decal_edit::Unreal, preview::LiveIndex, state::Editor};

/// Metres above an entity its way down starts, so one sunk a little still finds its ground.
const ABOVE: f32 = 0.5;

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: "scene_raycast",
        group: "view",
        verb: "raycast",
        title: "Cast a ray into the scene",
        description: "What a ray hits in the viewport's scene, nearest first: the point, the \
                      normal, the distance and the entity. The ray starts at `from` and goes \
                      `direction` (default straight down), or goes through a `pixel` of the \
                      viewport like a click. Sees models, terrain and everything else drawn.",
        input_schema: || {
            let three =
                json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
            object(
                json!({
                    "from": three,
                    "direction": three,
                    "pixel": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2, "description": "[x, y] from the top left of the viewport, in points."},
                    "hits": {"type": "integer", "minimum": 1, "description": "How many to answer, default 1."},
                }),
                &[],
            )
        },
        live_only: true,
        read_only: true,
        destructive: false,
        run: done!(raycast),
    },
    OpSpec {
        name: "entity_drop",
        group: "entity",
        verb: "drop",
        title: "Set entities down",
        description: "Moves entities straight down (or up) onto what lies below them, as if they \
                      fell: their lowest drawn point touches it. `align` tilts them like the \
                      surface. With a window they land on models too, without one on the \
                      terrain, by their origin. One step of undo.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "ids": {"type": "array", "items": {"type": "integer"}, "minItems": 1},
                    "align": {"type": "boolean"},
                    "sink": {"type": "number", "description": "How far they go into the ground, negative lifts them."},
                }),
                &["ids"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(drop),
    },
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raycast {
    from: Option<[f32; 3]>,
    direction: Option<[f32; 3]>,
    pixel: Option<[f32; 2]>,
    hits: Option<usize>,
}

type Cast<'w, 's> = (
    MeshRayCast<'w, 's>,
    Query<'w, 's, (), Unreal>,
    Query<'w, 's, (Option<&'static MgeEntity>, Option<&'static ChildOf>)>,
);

/// The editor entity a drawn entity belongs to.
fn owner(
    owners: &Query<(Option<&MgeEntity>, Option<&ChildOf>)>,
    mut at: Entity,
) -> Option<EntityId> {
    loop {
        let (mge, parent) = owners.get(at).ok()?;
        if let Some(mge) = mge {
            return Some(mge.id);
        }
        at = parent?.parent();
    }
}

/// Hits of a ray, nearest first, without those of `skip`.
fn cast(world: &mut World, ray: Ray3d, skip: &[EntityId], most: usize) -> Vec<Value> {
    let mut state = SystemState::<Cast>::new(world);
    // a world without meshes to cast against has nothing to hit
    let Ok((mut ray_cast, unreal, owners)) = state.get_mut(world) else {
        return Vec::new();
    };
    let solid = |entity: Entity| {
        !unreal.contains(entity) && owner(&owners, entity).is_none_or(|id| !skip.contains(&id))
    };
    let settings = MeshRayCastSettings::default().with_filter(&solid);
    let hits = ray_cast.cast_ray(ray, &settings);
    (hits.iter().take(most))
        .map(|(entity, hit)| {
            json!({
                "point": hit.point.to_array(),
                "normal": hit.normal.normalize_or_zero().to_array(),
                "distance": hit.distance,
                "id": owner(&owners, *entity).map(|id| id.0),
            })
        })
        .collect()
}

fn raycast(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Raycast = parse(args)?;
    let ray = match (args.pixel, args.from) {
        (Some(pixel), None) => {
            let rect = (ctx.editor.viewport)
                .ok_or_else(|| OpError::failed("this workspace has no viewport"))?;
            let at = rect.min + Vec2::from_array(pixel);
            let mut cameras =
                (ctx.world).query_filtered::<(&Camera, &GlobalTransform), With<ViewportCamera>>();
            let (camera, place) = (cameras.iter(ctx.world).next())
                .ok_or_else(|| OpError::failed("the editor has no viewport camera yet"))?;
            (camera.viewport_to_world(place, at))
                .map_err(|_| OpError::invalid("that pixel is not in the viewport"))?
        }
        (None, Some(from)) => {
            let direction = args.direction.map_or(-Vec3::Y, Vec3::from_array);
            let direction = Dir3::new(direction)
                .map_err(|_| OpError::invalid("the direction has no length"))?;
            Ray3d::new(Vec3::from_array(from), direction)
        }
        _ => return Err(OpError::invalid("give from or pixel, one of them")),
    };
    let hits = cast(ctx.world, ray, &[], args.hits.unwrap_or(1).min(100));
    let text = match hits.first() {
        Some(hit) => format!("hit {} at {}", hit["id"], hit["point"]),
        None => "the ray hits nothing".to_string(),
    };
    Ok(Reply::said(
        text,
        json!({
            "origin": ray.origin.to_array(),
            "direction": ray.direction.as_vec3().to_array(),
            "hits": hits,
        }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Drop {
    doc: Option<String>,
    ids: Vec<u64>,
    #[serde(default)]
    align: bool,
    #[serde(default)]
    sink: f32,
}

/// Where an entity lands: the point below its lowest drawn point and the normal there.
fn landing(ctx: &mut Ctx, id: EntityId, origin: Vec3) -> Option<(f32, Vec3, f32)> {
    let live = (ctx.mode == Mode::Live)
        .then(|| ctx.world.get_resource::<LiveIndex>())
        .flatten()
        .and_then(|index| index.0.get(&id).copied());
    if let Some(live) = live {
        // how far its lowest drawn point is below its origin, both as last drawn
        let drawn = (ctx.world.get::<GlobalTransform>(live)).map(|place| place.translation().y);
        let below = (super::entity::mesh_box(ctx.world, live).zip(drawn))
            .map_or(0.0, |((low, _), drawn)| (drawn - low.y).max(0.0));
        let start = Vec3::new(origin.x, origin.y - below + ABOVE, origin.z);
        let hits = cast(ctx.world, Ray3d::new(start, Dir3::NEG_Y), &[id], 1);
        if let Some(hit) = hits.first() {
            let point = &hit["point"];
            let normal = &hit["normal"];
            let read = |value: &Value| -> Option<Vec3> {
                let n = |i: usize| value[i].as_f64().map(|n| n as f32);
                Some(Vec3::new(n(0)?, n(1)?, n(2)?))
            };
            return Some((read(point)?.y, read(normal)?, below));
        }
        // nothing drawn below it, maybe the terrain is not drawn yet
        let field = ctx.editor.field();
        let at = Vec2::new(origin.x, origin.z);
        return Some((field.height_at(at)?, field.normal_at(at)?, below));
    }
    let field = ctx.editor.field();
    let at = Vec2::new(origin.x, origin.z);
    if field.is_hole_at(at) {
        return None;
    }
    Some((field.height_at(at)?, field.normal_at(at)?, 0.0))
}

fn drop(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Drop = parse(args)?;
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let mut moved = Vec::new();
    let mut missed = Vec::new();
    let mut after = Vec::new();
    for &id in &args.ids {
        let editor: &Editor = ctx.editor;
        let entity = (editor.entity(EntityId(id)))
            .ok_or_else(|| OpError::not_found(format!("there is no entity {id} in {doc}")))?
            .clone();
        let world = world_of(editor.map(), entity.id).unwrap_or_default();
        let parent = (entity.parent)
            .and_then(|parent| world_of(editor.map(), parent))
            .unwrap_or_default();
        let (scale, turned, origin) = world.to_scale_rotation_translation();
        let origin: Vec3 = origin;
        let Some((ground, normal, below)) = landing(ctx, entity.id, origin) else {
            missed.push(id);
            continue;
        };
        let mut rotation = turned;
        if args.align {
            let up = turned * Vec3::Y;
            rotation = Quat::from_rotation_arc(up, normal.normalize_or(Vec3::Y)) * turned;
        }
        let landed = Vec3::new(origin.x, ground + below - args.sink, origin.z);
        let local = parent.inverse()
            * bevy::math::Affine3A::from_scale_rotation_translation(scale, rotation, landed);
        let (_, rotation, translation) = local.to_scale_rotation_translation();
        let mut entity = entity;
        entity.transform.translation = translation;
        entity.transform.rotation = rotation.normalize();
        moved.push(json!({"id": id, "position": landed.to_array()}));
        after.push(entity);
    }
    if after.is_empty() {
        return Err(OpError::failed("nothing lies below them"));
    }
    ctx.grouped(|editor| {
        for entity in after {
            editor.set_entity(entity, false);
        }
    });
    let mut text = format!("set down {} in {doc}", moved.len());
    if !missed.is_empty() {
        text.push_str(&format!(", nothing below {missed:?}"));
    }
    Ok(Reply::said(
        text,
        json!({"doc": doc, "moved": moved, "missed": missed}),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::ops::tests::{editor, run};

    #[test]
    fn entities_land_on_the_terrain() {
        let (mut editor, root) = editor("drop");
        run(&mut editor, "terrain_create", json!({"cells": 16})).unwrap();
        run(
            &mut editor,
            "terrain_edit",
            json!({"tool": "raise", "points": [[3, 3]], "radius": 6, "strength": 1, "seconds": 0.5}),
        )
        .unwrap();
        let id = run(
            &mut editor,
            "entity_create",
            json!({"name": "crate", "transform": {"translation": [3, 40, 3], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]}}),
        )
        .unwrap()
        .structured["id"]
            .clone();
        run(
            &mut editor,
            "entity_drop",
            json!({"ids": [id], "align": true}),
        )
        .unwrap();
        let id = mge_format::EntityId(id.as_u64().unwrap());
        let at = editor.entity(id).unwrap().transform.translation;
        let ground = editor
            .field()
            .height_at(bevy::math::Vec2::new(3.0, 3.0))
            .unwrap();
        assert!(
            ground > 0.0 && (at.y - ground).abs() < 0.01,
            "{at} {ground}"
        );
        run(&mut editor, "undo", json!({})).unwrap();
        assert_eq!(editor.entity(id).unwrap().transform.translation.y, 40.0);
        let _ = std::fs::remove_dir_all(root);
    }
}
