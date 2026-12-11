//! Entities set into the world: one asset, many at once, copies from elsewhere.

use std::collections::HashSet;

use bevy::math::{Affine3A, Quat, Vec2, Vec3};
use mge_format::{ComponentDef, EntityDef, EntityId, PrefabInstanceDef, TransformDef};
use mge_runtime::{spline::Path, terrain::noise::Rng};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Ctx, OpError, OpResult, OpSpec, Reply, doc_property, done, entity::world_of, object,
    open_for_edit, parse,
};
use crate::state::Editor;

/// Most entities one call places.
const MOST: usize = 5_000;
/// Most copies of an entity with what is below it.
const MOST_COPIES: usize = 1_000;
/// Tries per wanted point before an area counts as full.
const TRIES: usize = 30;

fn pair() -> Value {
    json!({"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2})
}

pub const OPS: &[OpSpec] = &[PLACE, SCATTER, SAMPLE, COPY];

const SAMPLE: OpSpec = OpSpec {
    name: "path_sample",
    group: "entity",
    verb: "path",
    title: "Points along a path",
    description: "Where a path entity runs in the world: its length and points at even \
                  distances with the direction there. For roads, fences and what follows them.",
    input_schema: || {
        object(
            json!({
                "doc": doc_property(),
                "id": {"type": "integer", "description": "Id of the entity with a Path."},
                "spacing": {"type": "number", "exclusiveMinimum": 0, "description": "Distance between two points, default: 20 points over the whole path."},
            }),
            &["id"],
        )
    },
    live_only: false,
    read_only: true,
    destructive: false,
    run: done!(path_sample),
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    doc: Option<String>,
    id: u64,
    spacing: Option<f32>,
}

/// A path entity and where it is in the world.
fn path_of(doc: &crate::project::MapDoc, id: u64) -> Result<(Path, Affine3A), OpError> {
    let entity = (doc.entity(EntityId(id))).ok_or_else(|| no_entity(id))?;
    let def = entity
        .components
        .iter()
        .find_map(|component| match component {
            ComponentDef::Path(def) => Some(def.clone()),
            _ => None,
        });
    let def = def.ok_or_else(|| OpError::invalid(format!("entity {id} has no Path")))?;
    let world = world_of(doc, entity.id).unwrap_or(Affine3A::IDENTITY);
    Ok((Path::new(def), world))
}

fn path_sample(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Sample = parse(args)?;
    let editor = &*ctx.editor;
    let addr = super::resolve(editor, args.doc.as_deref())?;
    let (path, world) = path_of(super::doc_at(editor, addr), args.id)?;
    let length = path.length();
    let spacing = args
        .spacing
        .unwrap_or(length / 19.0)
        .max(length / MOST as f32)
        .max(0.001);
    if !length.is_finite() {
        return Err(OpError::failed("the path has no finite length"));
    }
    let count = ((length + 1e-4) / spacing).floor() as usize;
    let mut points = Vec::new();
    for step in 0..=count.min(MOST) {
        let distance = step as f32 * spacing;
        let at = world.transform_point3(path.position(distance));
        let along = world
            .transform_vector3(path.tangent(distance))
            .normalize_or_zero();
        let round = |v: Vec3| [v.x, v.y, v.z].map(|n| (n * 1000.0).round() / 1000.0);
        points.push(json!({"distance": distance, "at": round(at), "along": round(along)}));
    }
    Ok(Reply::data(json!({
        "length": length,
        "closed": path.closed(),
        "corners": path.points().len(),
        "points": points,
    })))
}

const PLACE: OpSpec = OpSpec {
    name: "asset_place",
    group: "asset",
    verb: "place",
    title: "Place an asset in the map",
    description: "Makes an entity from a file, as dropping it from the asset browser does: a model, \
                  a sound or cue, an effect, a prefab, a sprite sheet in 2d, an image as a decal \
                  in 3d. At [x, z] it stands on the ground of the terrain, at [x, y, z] where \
                  given. A decal lies on the ground facing up unless rotation says otherwise. \
                  Answers with the id.",
    input_schema: || {
        object(
            json!({
                "doc": doc_property(),
                "path": {"type": "string", "description": "Project path of the file, as asset_list shows it."},
                "at": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 3, "description": "[x, z] on the ground or [x, y, z]. Default the origin."},
                "yaw": {"type": "number", "description": "Turn around up in degrees."},
                "scale": {"type": "number", "exclusiveMinimum": 0},
                "align": {"type": "boolean", "description": "Tilts it like the ground below."},
                "size": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2, "description": "Width and depth of a decal, default by its pixels."},
                "parent": {"type": "integer"},
                "name": {"type": "string", "description": "Default the name of the file."},
            }),
            &["path"],
        )
    },
    live_only: false,
    read_only: false,
    destructive: false,
    run: done!(place),
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Place {
    doc: Option<String>,
    path: String,
    #[serde(default)]
    at: Vec<f32>,
    #[serde(default)]
    yaw: f32,
    scale: Option<f32>,
    #[serde(default)]
    align: bool,
    size: Option<[f32; 2]>,
    parent: Option<u64>,
    name: Option<String>,
}

/// What an entity made from a file has: its name and its components, for the
/// files that become an entity of their own. Prefabs and images are apart.
pub fn components(editor: &Editor, path: &str) -> Option<(String, Vec<ComponentDef>)> {
    use mge_format::{AssetRef, AudioSourceDef, ModelDef, ParticleEmitterDef};
    let stem = std::path::Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("asset")
        .to_owned();
    let project = &editor.project;
    let components = match super::assets::kind_of(project, path) {
        "model" => vec![ComponentDef::Model(ModelDef {
            source: AssetRef::new(path),
            scene: 0,
        })],
        "sound" | "cue" => vec![ComponentDef::AudioSource(AudioSourceDef {
            sound: Some(AssetRef::new(path)),
            ..Default::default()
        })],
        "effect" => vec![ComponentDef::ParticleEmitter(ParticleEmitterDef {
            effect: Some(AssetRef::new(path)),
            ..Default::default()
        })],
        "sheet" if editor.view_kind() == mge_format::MapKind::D2 => {
            let doc = project
                .sheets
                .iter()
                .find(|doc| doc.path.as_str() == path)?;
            let frame = doc.def.frames.first().map(|frame| frame.name.clone());
            let animation = doc.def.animations.first().map(|anim| anim.name.clone());
            let mut components = vec![ComponentDef::Sprite(mge_format::SpriteDef {
                sheet: Some(AssetRef::new(path)),
                frame: frame.unwrap_or_default(),
                ..mge_format::SpriteDef::new("")
            })];
            if let Some(animation) = animation {
                components.push(ComponentDef::SpriteAnimator(
                    mge_format::SpriteAnimatorDef {
                        animation,
                        ..Default::default()
                    },
                ));
            }
            components
        }
        _ => return None,
    };
    Some((stem, components))
}

fn place(ctx: &mut Ctx, args: Value) -> OpResult {
    use mge_format::{AssetRef, DecalDef};
    let args: Place = parse(args)?;
    let editor = &mut *ctx.editor;
    let doc = open_for_edit(editor, args.doc.as_deref())?;
    let path = super::assets::known(&editor.project, &args.path)?;
    let kind = super::assets::kind_of(&editor.project, &path);
    let parent = args.parent.map(EntityId);
    if let Some(parent) = parent
        && editor.entity(parent).is_none()
    {
        return Err(no_entity(parent.0));
    }
    let three_d = editor.view_kind() == mge_format::MapKind::D3;
    let (name, components) = match kind {
        "prefab" => {
            let prefab = editor
                .project
                .prefabs
                .iter()
                .find(|p| p.path.as_str() == path);
            let prefab =
                prefab.ok_or_else(|| OpError::not_found(format!("{path} is not loaded")))?;
            if doc == format!("prefab:{}", prefab.name) {
                return Err(OpError::invalid("a prefab cannot hold itself"));
            }
            let instance = PrefabInstanceDef {
                prefab: prefab.path.clone(),
                overrides: Vec::new(),
            };
            (
                prefab.name.clone(),
                vec![ComponentDef::PrefabInstance(instance)],
            )
        }
        "texture" if three_d => {
            let size = match args.size {
                Some([width, depth]) => Vec2::new(width, depth),
                None => {
                    let pixels = image::image_dimensions(editor.project.root.join(&path))
                        .map_or(bevy::math::UVec2::ONE, |(w, h)| {
                            bevy::math::UVec2::new(w, h)
                        });
                    crate::decal_edit::drop_size(pixels)
                }
            };
            let decal = DecalDef {
                image: Some(AssetRef::new(&path)),
                size,
                ..Default::default()
            };
            let stem = std::path::Path::new(&path)
                .file_stem()
                .and_then(|stem| stem.to_str());
            (
                stem.unwrap_or("decal").to_owned(),
                vec![ComponentDef::Decal(decal)],
            )
        }
        kind => components(editor, &path)
            .ok_or_else(|| OpError::invalid(format!("a {kind} cannot be placed in {doc}")))?,
    };
    let decal = matches!(components.first(), Some(ComponentDef::Decal(_)));

    let field = editor.field();
    let (at, height) = match args.at[..] {
        [] => (Vec2::ZERO, None),
        [x, z] => (Vec2::new(x, z), None),
        [x, y, z] => (Vec2::new(x, z), Some(y)),
        _ => return Err(OpError::invalid("at is [x, z] or [x, y, z]")),
    };
    let ground = (height.is_none() && three_d)
        .then(|| {
            field
                .height_at(at)
                .map(|y| (y, field.normal_at(at).unwrap_or(Vec3::Y)))
        })
        .flatten();
    let y = height.or(ground.map(|(y, _)| y)).unwrap_or(0.0);
    let up = ground.map_or(Vec3::Y, |(_, up)| up);
    let mut rotation = Quat::from_rotation_y(args.yaw.to_radians());
    if args.align || decal {
        rotation = Quat::from_rotation_arc(Vec3::Y, up) * rotation;
    }
    let world = Affine3A::from_scale_rotation_translation(
        Vec3::splat(args.scale.unwrap_or(1.0)),
        rotation,
        Vec3::new(at.x, y, at.y),
    );
    let into_parent = (parent.and_then(|parent| world_of(editor.map(), parent)))
        .map_or(Affine3A::IDENTITY, |world| world.inverse());
    let (scale, rotation, translation) = (into_parent * world).to_scale_rotation_translation();

    let id = editor.map().def.next_entity_id();
    let mut entity = EntityDef::new(
        id,
        editor.unique_name(args.name.as_deref().unwrap_or(&name)),
    );
    entity.parent = parent;
    entity.components = components;
    entity.transform = TransformDef {
        translation,
        rotation,
        scale,
    };
    ctx.grouped(|editor| {
        editor.apply(crate::history::Edit::Add(vec![entity]), false);
        editor.selection = Some(id);
    });
    Ok(Reply::said(
        format!("placed {path} as entity {} in {doc}", id.0),
        json!({"doc": doc, "id": id.0, "kind": kind, "at": translation.to_array()}),
    ))
}

const COPY: OpSpec = OpSpec {
    name: "entity_copy",
    group: "entity",
    verb: "copy",
    title: "Copy entities to another document",
    description: "Copies entities with everything below them from one map or prefab into \
                  another, with new ids. References between the copies point at the copies. \
                  The copies keep their place unless translation moves the first one, the \
                  others keep their distance to it. Answers with the new ids.",
    input_schema: || {
        object(
            json!({
                "ids": {"type": "array", "items": {"type": "integer"}, "minItems": 1},
                "from": doc_property(),
                "to": doc_property(),
                "parent": {"type": "integer", "description": "Id in the target that the copies go below."},
                "translation": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "Where the first copy goes, in the world of the target."},
            }),
            &["ids", "to"],
        )
    },
    live_only: false,
    read_only: false,
    destructive: false,
    run: done!(copy),
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Copy {
    ids: Vec<u64>,
    from: Option<String>,
    to: String,
    parent: Option<u64>,
    translation: Option<[f32; 3]>,
}

fn copy(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Copy = parse(args)?;
    let editor = &mut *ctx.editor;
    let from = open_for_edit(editor, args.from.as_deref())?;
    let ids: Vec<EntityId> = args.ids.iter().copied().map(EntityId).collect();
    if let Some(id) = ids.iter().find(|id| editor.entity(**id).is_none()) {
        return Err(OpError::not_found(format!(
            "there is no entity {} in {from}",
            id.0
        )));
    }
    // the clipboard of the person stays as it was
    let kept = std::mem::take(&mut editor.clipboard);
    editor.copy_all(&ids);
    let copied = std::mem::replace(&mut editor.clipboard, kept);
    let to = open_for_edit(editor, Some(&args.to))?;
    if let Some(name) = to.strip_prefix("prefab:")
        && copied.iter().any(|entity| {
            entity.components.iter().any(|component| {
                matches!(component, ComponentDef::PrefabInstance(instance)
                    if editor.project.prefabs.iter().any(|p| p.name == name && p.path == instance.prefab))
            })
        })
    {
        return Err(OpError::invalid("a prefab cannot hold itself"));
    }
    let parent = args.parent.map(EntityId);
    if let Some(parent) = parent
        && editor.entity(parent).is_none()
    {
        return Err(OpError::not_found(format!(
            "there is no entity {} in {to}",
            parent.0
        )));
    }
    let into_parent = (parent.and_then(|parent| world_of(editor.map(), parent)))
        .map_or(Affine3A::IDENTITY, |world| world.inverse());
    let shift = args.translation.map(|at| {
        let first = copied
            .first()
            .map_or(Vec3::ZERO, |entity| entity.transform.translation);
        Vec3::from_array(at) - first
    });
    let made = ctx.grouped(|editor| {
        let before: HashSet<EntityId> = editor.map().def.entities.iter().map(|e| e.id).collect();
        let kept = std::mem::replace(&mut editor.clipboard, copied.clone());
        editor.paste();
        editor.clipboard = kept;
        let made: Vec<EntityId> = (editor.map().def.entities.iter())
            .map(|entity| entity.id)
            .filter(|id| !before.contains(id))
            .collect();
        for id in &made {
            let Some(mut entity) = editor.entity(*id).cloned() else {
                continue;
            };
            if entity.parent.is_some() {
                continue;
            }
            let world = Affine3A::from_scale_rotation_translation(
                entity.transform.scale,
                entity.transform.rotation,
                entity.transform.translation + shift.unwrap_or(Vec3::ZERO),
            );
            let (scale, rotation, translation) =
                (into_parent * world).to_scale_rotation_translation();
            entity.parent = parent;
            entity.transform = TransformDef {
                translation,
                rotation,
                scale,
            };
            editor.set_entity(entity, false);
        }
        made
    });
    let ids: Vec<u64> = made.iter().map(|id| id.0).collect();
    Ok(Reply::said(
        format!("copied {} entities from {from} to {to}", ids.len()),
        json!({"doc": to, "ids": ids}),
    ))
}

const SCATTER: OpSpec = OpSpec {
    name: "entity_scatter",
    group: "entity",
    verb: "scatter",
    title: "Scatter entities",
    description: "Places many instances of a prefab, or copies of an entity, in one step: random \
                  in an area, along a path entity, or at given points. On a map with terrain \
                  they stand on the ground, holes and slopes steeper than max_slope are left \
                  out. Rotation and scale vary in the given ranges, the seed makes it repeat. \
                  Answers with the ids. For grass, rocks and trees that are part of the ground \
                  terrain_cover is lighter, this is for entities of their own.",
    input_schema: || {
        object(
            json!({
                "doc": doc_property(),
                "prefab": {"type": "string", "description": "Name of the prefab to place."},
                "copy": {"type": "integer", "description": "Id of an entity to copy instead, with what is below it."},
                "area": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description": "min_x, min_z, max_x, max_z of a rectangle to fill."},
                "count": {"type": "integer", "minimum": 1, "description": "How many go in the area, fewer when spacing leaves no room."},
                "path": {"type": "integer", "description": "Id of an entity with a Path, they follow it."},
                "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 3}, "description": "[x, z] on the ground or [x, y, z]."},
                "spacing": {"type": "number", "exclusiveMinimum": 0, "description": "Along a path the distance between two, in an area the least distance."},
                "offset": {"type": "number", "description": "Along a path: to the side of it, right is positive."},
                "jitter": {"type": "number", "minimum": 0, "description": "Moves each by up to this far, at random."},
                "yaw": {"allOf": [pair()], "description": "Turn around up in degrees, from and to. Default [0, 360], along a path [0, 0] facing along it."},
                "scale": {"allOf": [pair()], "description": "Uniform scale from and to, default [1, 1]."},
                "ground": {"type": "boolean", "description": "Sets them on the terrain, default true where there is one."},
                "align": {"type": "boolean", "description": "Tilts them like the ground below."},
                "sink": {"type": "number", "description": "How far they go into the ground, negative lifts them."},
                "max_slope": {"type": "number", "description": "Leaves out ground steeper than this many degrees."},
                "parent": {"type": "integer", "description": "Id of the entity they go below."},
                "name": {"type": "string", "description": "Name of each, default the one of the prefab or entity."},
                "seed": {"type": "integer", "minimum": 0},
            }),
            &[],
        )
    },
    live_only: false,
    read_only: false,
    destructive: false,
    run: done!(scatter),
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scatter {
    doc: Option<String>,
    prefab: Option<String>,
    copy: Option<u64>,
    area: Option<[f32; 4]>,
    count: Option<usize>,
    path: Option<u64>,
    points: Option<Vec<Vec<f32>>>,
    spacing: Option<f32>,
    #[serde(default)]
    offset: f32,
    #[serde(default)]
    jitter: f32,
    yaw: Option<[f32; 2]>,
    scale: Option<[f32; 2]>,
    ground: Option<bool>,
    #[serde(default)]
    align: bool,
    #[serde(default)]
    sink: f32,
    max_slope: Option<f32>,
    parent: Option<u64>,
    name: Option<String>,
    #[serde(default)]
    seed: u64,
}

/// A spot before it is on the ground: where, the height if given, the way it faces.
struct Spot {
    at: Vec2,
    height: Option<f32>,
    facing: Option<f32>,
}

fn spots(editor: &Editor, args: &Scatter, rng: &mut Rng) -> Result<Vec<Spot>, OpError> {
    let given = [
        args.area.is_some(),
        args.path.is_some(),
        args.points.is_some(),
    ];
    if given.iter().filter(|given| **given).count() != 1 {
        return Err(OpError::invalid("give one of area, path or points"));
    }
    if let Some(points) = &args.points {
        if points.len() > MOST {
            return Err(OpError::invalid(format!("{MOST} points at most")));
        }
        return Ok(points
            .iter()
            .map(|point| match point[..] {
                [x, z] => Spot {
                    at: Vec2::new(x, z),
                    height: None,
                    facing: None,
                },
                [x, y, z] => Spot {
                    at: Vec2::new(x, z),
                    height: Some(y),
                    facing: None,
                },
                _ => unreachable!("the schema has two or three"),
            })
            .collect());
    }
    if let Some(id) = args.path {
        let (path, world) = path_of(editor.map(), id)?;
        let length = path.length();
        let spacing = args.spacing.unwrap_or(1.0).max(0.01);
        let count = if path.closed() {
            (length / spacing).floor() as usize
        } else {
            (length / spacing).floor() as usize + 1
        };
        if count > MOST {
            return Err(OpError::invalid(format!(
                "{count} along a path of {length:.1}, {MOST} at most: a larger spacing"
            )));
        }
        return Ok((0..count)
            .map(|index| {
                let distance = index as f32 * spacing;
                let at = world.transform_point3(path.position(distance));
                let along = world.transform_vector3(path.tangent(distance));
                let right = Vec3::new(-along.z, 0.0, along.x).normalize_or_zero();
                let at = at + right * args.offset;
                Spot {
                    at: Vec2::new(at.x, at.z),
                    height: Some(at.y),
                    facing: Some(f32::atan2(-along.x, -along.z)),
                }
            })
            .collect());
    }
    let [min_x, min_z, max_x, max_z] = args.area.unwrap_or_default();
    let (low, high) = (
        Vec2::new(min_x.min(max_x), min_z.min(max_z)),
        Vec2::new(min_x.max(max_x), min_z.max(max_z)),
    );
    let count = args.count.unwrap_or(10);
    if count > MOST {
        return Err(OpError::invalid(format!("{MOST} at most")));
    }
    let spacing = args.spacing.unwrap_or(0.0);
    let mut chosen: Vec<Vec2> = Vec::with_capacity(count);
    let mut tries = 0;
    while chosen.len() < count && tries < count * TRIES {
        tries += 1;
        let at = low + (high - low) * Vec2::new(rng.next_f32(), rng.next_f32());
        if spacing > 0.0 && chosen.iter().any(|other| other.distance(at) < spacing) {
            continue;
        }
        chosen.push(at);
    }
    Ok(chosen
        .into_iter()
        .map(|at| Spot {
            at,
            height: None,
            facing: None,
        })
        .collect())
}

fn no_entity(id: u64) -> OpError {
    OpError::not_found(format!("there is no entity {id}"))
}

fn between(rng: &mut Rng, [from, to]: [f32; 2]) -> f32 {
    from + (to - from) * rng.next_f32()
}

fn scatter(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Scatter = parse(args)?;
    let editor = &mut *ctx.editor;
    let doc = open_for_edit(editor, args.doc.as_deref())?;
    // what each one is
    let source = match (&args.prefab, args.copy) {
        (Some(prefab), None) => {
            let found = editor.project.prefabs.iter().find(|p| &p.name == prefab);
            let found = found
                .ok_or_else(|| OpError::not_found(format!("there is no prefab called {prefab}")))?;
            if doc == format!("prefab:{prefab}") {
                return Err(OpError::invalid("a prefab cannot hold itself"));
            }
            Err(found.path.clone())
        }
        (None, Some(id)) => {
            let entity = editor.entity(EntityId(id)).ok_or_else(|| no_entity(id))?;
            Ok(entity.id)
        }
        _ => return Err(OpError::invalid("give prefab or copy, one of them")),
    };
    let parent = args.parent.map(EntityId);
    if let Some(parent) = parent
        && editor.entity(parent).is_none()
    {
        return Err(no_entity(parent.0));
    }
    let mut rng = Rng(args.seed ^ 0x6d67_655f_7363_6174);
    let spots = spots(editor, &args, &mut rng)?;
    if source.is_ok() && spots.len() > MOST_COPIES {
        return Err(OpError::invalid(format!(
            "{MOST_COPIES} copies at most, a prefab can be placed more often"
        )));
    }

    let field = editor.field();
    let ground = args.ground.unwrap_or(editor.terrain().is_some());
    let steepest = args.max_slope.map(f32::to_radians);
    let yaw = args.yaw.unwrap_or(if args.path.is_some() {
        [0.0, 0.0]
    } else {
        [0.0, 360.0]
    });
    let scale = args.scale.unwrap_or([1.0, 1.0]);
    let into_parent = (parent.and_then(|parent| world_of(editor.map(), parent)))
        .map_or(Affine3A::IDENTITY, |world| world.inverse());
    let mut placed: Vec<TransformDef> = Vec::with_capacity(spots.len());
    let mut skipped = 0;
    for spot in spots {
        let angle = rng.next_f32() * std::f32::consts::TAU;
        let at = spot.at + Vec2::from_angle(angle) * args.jitter * rng.next_f32().sqrt();
        let mut up = Vec3::Y;
        let height = if ground && !field.is_hole_at(at) {
            match field.height_at(at) {
                Some(height) => {
                    up = field.normal_at(at).unwrap_or(Vec3::Y);
                    Some(height - args.sink)
                }
                None => None,
            }
        } else {
            None
        };
        if ground && height.is_none() && editor.terrain().is_some() {
            skipped += 1;
            continue;
        }
        if steepest.is_some_and(|steepest| up.angle_between(Vec3::Y) > steepest) {
            skipped += 1;
            continue;
        }
        let y = height.or(spot.height).unwrap_or(0.0);
        let turn = spot.facing.unwrap_or(0.0) + between(&mut rng, yaw).to_radians();
        let mut rotation = Quat::from_rotation_y(turn);
        if args.align {
            rotation = Quat::from_rotation_arc(Vec3::Y, up) * rotation;
        }
        let size = between(&mut rng, scale);
        let world = Affine3A::from_scale_rotation_translation(
            Vec3::splat(size),
            rotation,
            Vec3::new(at.x, y, at.y),
        );
        let (scale, rotation, translation) = (into_parent * world).to_scale_rotation_translation();
        placed.push(TransformDef {
            translation,
            rotation,
            scale,
        });
    }
    if placed.is_empty() {
        return Err(OpError::failed(format!(
            "no spot was left, {skipped} were off the ground or too steep"
        )));
    }

    let ids = ctx.grouped(|editor| match source {
        Err(prefab) => {
            let base = args
                .name
                .clone()
                .unwrap_or_else(|| args.prefab.clone().unwrap_or_default());
            let first = editor.map().def.next_entity_id().0;
            let mut given = HashSet::new();
            let entities: Vec<EntityDef> = (placed.iter().zip(first..))
                .map(|(transform, id)| {
                    let name = editor.unique_name_besides(&base, &given);
                    given.insert(name.clone());
                    let mut entity = EntityDef::new(EntityId(id), name);
                    entity.parent = parent;
                    entity.transform = *transform;
                    entity.components = vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
                        prefab: prefab.clone(),
                        overrides: Vec::new(),
                    })];
                    entity
                })
                .collect();
            let ids: Vec<u64> = entities.iter().map(|entity| entity.id.0).collect();
            editor.apply(crate::history::Edit::Add(entities), false);
            ids
        }
        Ok(original) => {
            let mut ids = Vec::with_capacity(placed.len());
            for transform in &placed {
                editor.duplicate_all(&[original]);
                let Some(copy) = editor.picked.iter().next().copied() else {
                    break;
                };
                if let Some(mut entity) = editor.entity(copy).cloned() {
                    entity.parent = parent;
                    entity.transform = *transform;
                    if let Some(name) = &args.name {
                        entity.name = editor.unique_name(name);
                    }
                    editor.set_entity(entity, false);
                }
                ids.push(copy.0);
            }
            ids
        }
    });
    let mut text = format!("placed {} in {doc}", ids.len());
    if skipped > 0 {
        text.push_str(&format!(", {skipped} spots were left out"));
    }
    Ok(Reply::said(
        text,
        json!({"doc": doc, "ids": ids, "placed": ids.len(), "skipped": skipped}),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::ops::tests::{editor, run};

    #[test]
    fn many_are_placed_on_the_ground_in_one_step() {
        let (mut editor, root) = editor("scatter");
        run(&mut editor, "terrain_create", json!({"cells": 16})).unwrap();
        run(
            &mut editor,
            "terrain_edit",
            json!({"tool": "raise", "points": [[4, 4]], "radius": 6, "strength": 1, "seconds": 0.5}),
        )
        .unwrap();
        let rock = run(&mut editor, "entity_create", json!({"name": "rock"}))
            .unwrap()
            .structured["id"]
            .clone();
        let before = editor.map().def.entities.len();
        let placed = run(
            &mut editor,
            "entity_scatter",
            json!({"copy": rock, "area": [0, 0, 8, 8], "count": 12, "spacing": 1, "scale": [1, 2], "seed": 3}),
        )
        .unwrap()
        .structured;
        let ids = placed["ids"].as_array().unwrap();
        assert_eq!(ids.len(), 12);
        assert_eq!(editor.map().def.entities.len(), before + 12);
        // each stands on the ground
        for id in ids {
            let id = mge_format::EntityId(id.as_u64().unwrap());
            let at = editor.entity(id).unwrap().transform.translation;
            let ground = editor.field().height_at(bevy::math::Vec2::new(at.x, at.z));
            assert!((at.y - ground.unwrap()).abs() < 0.01);
        }
        // points with a height of their own
        let again = run(
            &mut editor,
            "entity_scatter",
            json!({"copy": rock, "points": [[1, 1], [2, 9, 2]], "ground": false}),
        )
        .unwrap()
        .structured;
        let second = mge_format::EntityId(again["ids"][1].as_u64().unwrap());
        assert_eq!(editor.entity(second).unwrap().transform.translation.y, 9.0);
        run(&mut editor, "undo", json!({})).unwrap();
        run(&mut editor, "undo", json!({})).unwrap();
        assert_eq!(editor.map().def.entities.len(), before);

        assert!(run(&mut editor, "entity_scatter", json!({"copy": rock})).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn assets_become_entities() {
        let (mut editor, root) = editor("asset_place");
        run(&mut editor, "terrain_create", json!({"cells": 16})).unwrap();
        std::fs::write(root.join("assets/hit.ogg"), b"not really a sound").unwrap();
        run(&mut editor, "asset_rescan", json!({})).unwrap();
        let placed = run(
            &mut editor,
            "asset_place",
            json!({"path": "assets/hit.ogg", "at": [3, 4], "name": "bell"}),
        )
        .unwrap()
        .structured;
        let id = mge_format::EntityId(placed["id"].as_u64().unwrap());
        let entity = editor.entity(id).unwrap();
        assert_eq!(entity.name, "bell");
        assert!(matches!(
            entity.components[..],
            [mge_format::ComponentDef::AudioSource(_)]
        ));
        let ground = editor
            .field()
            .height_at(bevy::math::Vec2::new(3.0, 4.0))
            .unwrap();
        assert!((entity.transform.translation.y - ground).abs() < 0.001);
        let wrong = run(
            &mut editor,
            "asset_place",
            json!({"path": "assets/none.glb"}),
        );
        assert!(wrong.is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn they_follow_a_path() {
        let (mut editor, root) = editor("scatter_path");
        let path = json!({"Path": {"points": [[0, 0, 0], [10, 0, 0]], "closed": false, "curve": "Straight", "color": [1, 1, 1, 1]}});
        let path = run(
            &mut editor,
            "entity_create",
            json!({"name": "road", "components": [path], "transform": {"translation": [0, 0, 5], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]}}),
        );
        let path = path.unwrap().structured["id"].clone();
        let post = run(&mut editor, "entity_create", json!({"name": "post"}))
            .unwrap()
            .structured["id"]
            .clone();
        let placed = run(
            &mut editor,
            "entity_scatter",
            json!({"copy": post, "path": path, "spacing": 2.5, "offset": 1}),
        )
        .unwrap()
        .structured;
        let ids = placed["ids"].as_array().unwrap();
        assert_eq!(ids.len(), 5);
        let last = mge_format::EntityId(ids[4].as_u64().unwrap());
        let at = editor.entity(last).unwrap().transform.translation;
        assert!(
            (at.x - 10.0).abs() < 0.01 && (at.z - 6.0).abs() < 0.01,
            "{at}"
        );
        let sampled = run(
            &mut editor,
            "path_sample",
            json!({"id": path, "spacing": 5}),
        )
        .unwrap()
        .structured;
        assert_eq!(sampled["length"], 10.0);
        assert_eq!(sampled["points"][2]["at"], json!([10.0, 0.0, 5.0]));
        assert_eq!(sampled["points"][0]["along"], json!([1.0, 0.0, 0.0]));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn entities_go_from_one_map_to_another() {
        let (mut editor, root) = editor("copy_between");
        let first = editor.map().name.clone();
        let parent = run(&mut editor, "entity_create", json!({"name": "house"}))
            .unwrap()
            .structured["id"]
            .clone();
        run(
            &mut editor,
            "entity_create",
            json!({"name": "door", "parent": parent}),
        )
        .unwrap();
        run(&mut editor, "map_create", json!({"name": "second"})).unwrap();
        let copied = run(
            &mut editor,
            "entity_copy",
            json!({"ids": [parent], "from": format!("map:{first}"), "to": "map:second", "translation": [5, 0, 5]}),
        )
        .unwrap()
        .structured;
        assert_eq!(copied["doc"], "map:second");
        let ids = copied["ids"].as_array().unwrap();
        assert_eq!(ids.len(), 2);
        let house = editor
            .map()
            .def
            .entities
            .iter()
            .find(|entity| entity.name == "house")
            .unwrap();
        assert_eq!(
            house.transform.translation,
            bevy::math::Vec3::new(5.0, 0.0, 5.0)
        );
        let door = editor
            .map()
            .def
            .entities
            .iter()
            .find(|entity| entity.name == "door")
            .unwrap();
        assert_eq!(door.parent, Some(house.id));
        let _ = std::fs::remove_dir_all(root);
    }
}
