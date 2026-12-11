//! The entities of a map or prefab and their components.

use std::collections::{BTreeMap, HashMap};

use bevy::{
    camera::primitives::Aabb,
    math::{Affine3A, Vec3, Vec3A},
    prelude::{Children, Entity, GlobalTransform, World},
};
use mge_format::{ComponentDef, EntityDef, EntityId, PropertyValue, TransformDef};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Ctx, OpError, OpResult, OpSpec, Reply, doc_at, doc_property, done, label, merge_patch, object,
    open_for_edit, parse, patched, resolve,
};
use crate::{project::MapDoc, state::Editor};

/// How many rows a listing has unless asked otherwise.
const ROWS: usize = 400;

const COMPONENT: &str = "A component as the map files write it: one key, the name of the kind, \
                         with its fields, like {\"Light\": {…}}. doc_get on an entity that has \
                         one shows the fields.";

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: "hierarchy",
        group: "entity",
        verb: "tree",
        title: "Entity tree",
        description: "The entities of a document as rows in tree order: id, name, depth, \
                      parent, kinds of components, number of children. `filter` keeps the \
                      rows whose name contains it.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "root": {"type": "integer", "description": "Only this entity and what is below it."},
                    "depth": {"type": "integer", "minimum": 0, "description": "How deep below the roots to go, 0 lists only them."},
                    "filter": {"type": "string", "description": "Part of a name, case is ignored."},
                    "limit": {"type": "integer", "minimum": 1, "description": "Most rows to answer with, 400 unless given."},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(tree),
    },
    OpSpec {
        name: "entity_get",
        group: "entity",
        verb: "get",
        title: "Read an entity",
        description: "One entity with its transform, tags, properties and components, the \
                      way entity_update takes it, and the ids of its children.",
        input_schema: || {
            object(
                json!({"doc": doc_property(), "id": {"type": "integer"}}),
                &["id"],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(get),
    },
    OpSpec {
        name: "entity_find",
        group: "entity",
        verb: "find",
        title: "Find entities",
        description: "The entities that match everything given: part of the name, a tag, a \
                      kind of component like \"Light\", the name of a property, a place in the \
                      world. With `near` the nearest come first and say how far they are.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "name": {"type": "string", "description": "Part of the name, case is ignored."},
                    "tag": {"type": "string"},
                    "component": {"type": "string", "description": "Kind of a component, like \"Model\"."},
                    "property": {"type": "string", "description": "Name of a property the entity has."},
                    "near": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "A point [x, y, z] in the world, nearest first."},
                    "radius": {"type": "number", "description": "With near: only those this close."},
                    "box": {"type": "array", "items": {"type": "number"}, "minItems": 6, "maxItems": 6, "description": "Only those inside [min x, min y, min z, max x, max y, max z]."},
                    "limit": {"type": "integer", "minimum": 1},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(find),
    },
    OpSpec {
        name: "entity_bounds",
        group: "entity",
        verb: "bounds",
        title: "Where entities are in the world",
        description: "Position, rotation and scale of entities in the world, through their \
                      parents, and the box their children span. With an editor window on the \
                      document it also has `mesh`, the box of what is drawn.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "ids": {"type": "array", "items": {"type": "integer"}, "minItems": 1},
                }),
                &["ids"],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(bounds),
    },
    OpSpec {
        name: "entity_create",
        group: "entity",
        verb: "create",
        title: "Create an entity",
        description: "Adds an entity and selects it. The name is made unique. `transform` \
                      may name only some of translation [x,y,z], rotation [x,y,z,w] and \
                      scale [x,y,z]. `preset` starts from an entry of the add menu, like cube, \
                      point light or camera; an unknown one is answered with the list. Answers with the id.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "name": {"type": "string"},
                    "parent": {"type": "integer", "description": "Id of the entity it goes below."},
                    "transform": {"type": "object"},
                    "tags": {"type": "array", "items": {"type": "string"}},
                    "properties": {"type": "object", "description": "By name, each {\"Float\": 1.5}, {\"String\": \"x\"}, {\"Bool\": true}, {\"Int\": 3}, …"},
                    "preset": {"type": "string", "description": "An entry of the add menu, its components come first."},
                    "components": {"type": "array", "items": {"description": COMPONENT}},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(create),
    },
    OpSpec {
        name: "entity_update",
        group: "entity",
        verb: "update",
        title: "Change entities",
        description: "Applies a json merge patch (rfc 7386) to an entity as entity_get shows \
                      it: objects merge, null removes, lists are replaced as a whole. With \
                      `ids` instead of `id` the same patch goes into each of them as one step \
                      of undo. Use component_set to change one component and entity_move for \
                      the parent.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "id": {"type": "integer"},
                    "ids": ids_property(),
                    "patch": {"type": "object", "description": "Like {\"name\": \"door\", \"transform\": {\"translation\": [0, 1, 0]}}."},
                }),
                &["patch"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(update),
    },
    OpSpec {
        name: "entity_delete",
        group: "entity",
        verb: "delete",
        title: "Delete entities",
        description: "Removes entities with everything below them. Undo brings them back.",
        input_schema: || {
            object(
                json!({"doc": doc_property(), "ids": ids_property()}),
                &["ids"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: true,
        run: done!(delete),
    },
    OpSpec {
        name: "entity_duplicate",
        group: "entity",
        verb: "duplicate",
        title: "Duplicate entities",
        description: "Copies entities with everything below them, next to the originals, \
                      and selects the copies. Answers with the ids of the copies.",
        input_schema: || {
            object(
                json!({"doc": doc_property(), "ids": ids_property()}),
                &["ids"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(duplicate),
    },
    OpSpec {
        name: "entity_move",
        group: "entity",
        verb: "move",
        title: "Move entities in the tree",
        description: "Puts entities below another parent, or at the top without one, and \
                      before a sibling, or last without one. Where they are in the world \
                      stays the same.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "ids": ids_property(),
                    "parent": {"type": ["integer", "null"], "description": "The new parent, none for the top."},
                    "before": {"type": ["integer", "null"], "description": "The sibling they come before."},
                }),
                &["ids"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(move_),
    },
    OpSpec {
        name: "entity_group",
        group: "entity",
        verb: "group",
        title: "Group entities",
        description: "Puts entities below a new empty one and selects it. Answers with its id.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "ids": ids_property(),
                    "name": {"type": "string", "description": "Name of the group."},
                }),
                &["ids"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(group),
    },
    OpSpec {
        name: "component_set",
        group: "component",
        verb: "set",
        title: "Set a component",
        description: "Replaces the component of that kind on an entity, or adds it when \
                      there is none. With `merge` the fields given are patched into the one \
                      that is there. `index` picks among several of the same kind.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "id": {"type": "integer"},
                    "component": {"description": COMPONENT},
                    "merge": {"type": "boolean", "description": "Keep the fields that are not named."},
                    "index": {"type": "integer", "minimum": 0, "description": "Which one of that kind, the first unless given."},
                }),
                &["id", "component"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(component_set),
    },
    OpSpec {
        name: "component_remove",
        group: "component",
        verb: "remove",
        title: "Remove a component",
        description: "Takes the component of a kind off an entity.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "id": {"type": "integer"},
                    "kind": {"type": "string", "description": "Like \"Collider\"."},
                    "index": {"type": "integer", "minimum": 0, "description": "Which one of that kind, the first unless given."},
                }),
                &["id", "kind"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: true,
        run: done!(component_remove),
    },
    OpSpec {
        name: "prefab_apply",
        group: "prefab",
        verb: "apply",
        title: "Apply an instance to its prefab",
        description: "Writes what an instance of a prefab changes into the prefab itself, \
                      so every instance of it has the changes, and takes them off this \
                      instance. Other instances keep what they change themselves. It is one \
                      step of undo in the prefab and one in the document of the instance.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "id": {"type": "integer", "description": "The entity that is the instance."},
                }),
                &["id"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(prefab_apply),
    },
    OpSpec {
        name: "prefab_revert",
        group: "prefab",
        verb: "revert",
        title: "Revert an instance to its prefab",
        description: "Drops what an instance of a prefab changes, so it is like the prefab \
                      again. With `target` only the changes of that one entity of the \
                      prefab go.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "id": {"type": "integer", "description": "The entity that is the instance."},
                    "target": {"type": "integer", "description": "An entity inside of the prefab."},
                }),
                &["id"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: true,
        run: done!(prefab_revert),
    },
];

fn ids_property() -> Value {
    json!({"type": "array", "items": {"type": "integer"}, "minItems": 1})
}

/// The kind of a component, the name of its variant.
pub fn kind_of(component: &ComponentDef) -> String {
    use std::fmt::Write;
    /// Takes the first word of what is written and stops there.
    struct Head(String);
    impl Write for Head {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            for letter in text.chars() {
                if !letter.is_alphanumeric() && letter != '_' {
                    return Err(std::fmt::Error);
                }
                self.0.push(letter);
            }
            Ok(())
        }
    }
    let mut head = Head(String::new());
    let _ = write!(head, "{component:?}");
    head.0
}

/// The kind a component in json names.
fn kind_in(component: &Value) -> Result<&str, OpError> {
    match component {
        Value::String(kind) => Ok(kind),
        Value::Object(fields) if fields.len() == 1 => Ok(fields.keys().next().unwrap()),
        _ => Err(OpError::invalid(
            "a component is an object with one key, the name of its kind",
        )),
    }
}

fn component(value: Value) -> Result<ComponentDef, OpError> {
    let kind = kind_in(&value)?.to_owned();
    serde_json::from_value(value)
        .map_err(|error| OpError::invalid(format!("component {kind}: {error}")))
}

fn entity(doc: &MapDoc, id: u64) -> Result<&EntityDef, OpError> {
    doc.entity(EntityId(id))
        .ok_or_else(|| OpError::not_found(format!("there is no entity {id} in {}", doc.name)))
}

fn all_exist(editor: &Editor, ids: &[u64]) -> Result<Vec<EntityId>, OpError> {
    if ids.is_empty() {
        return Err(OpError::invalid("name at least one entity"));
    }
    ids.iter()
        .map(|id| entity(editor.map(), *id).map(|entity| entity.id))
        .collect()
}

fn row(entity: &EntityDef, children: usize) -> serde_json::Map<String, Value> {
    let kinds: Vec<String> = entity.components.iter().map(kind_of).collect();
    let mut row = serde_json::Map::new();
    row.insert("id".into(), json!(entity.id));
    row.insert("name".into(), json!(entity.name));
    row.insert("parent".into(), json!(entity.parent));
    row.insert("components".into(), json!(kinds));
    row.insert("children".into(), json!(children));
    row
}

fn children_of(doc: &MapDoc) -> HashMap<Option<EntityId>, Vec<&EntityDef>> {
    let mut children: HashMap<Option<EntityId>, Vec<&EntityDef>> = HashMap::new();
    for entity in &doc.def.entities {
        // one whose parent is gone still shows, at the top
        let parent = entity.parent.filter(|parent| doc.entity(*parent).is_some());
        children.entry(parent).or_default().push(entity);
    }
    children
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tree {
    doc: Option<String>,
    root: Option<u64>,
    depth: Option<usize>,
    filter: Option<String>,
    limit: Option<usize>,
}

fn tree(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Tree = parse(args)?;
    let editor = &*ctx.editor;
    let addr = resolve(editor, args.doc.as_deref())?;
    let doc = doc_at(editor, addr);
    let children = children_of(doc);
    let filter = args.filter.as_deref().map(str::to_lowercase);
    let limit = args.limit.unwrap_or(ROWS);
    let none = Vec::new();
    // what is still to visit, the next one last
    let mut open: Vec<(&EntityDef, usize)> = match args.root {
        Some(root) => vec![(entity(doc, root)?, 0)],
        None => {
            let tops = children.get(&None).unwrap_or(&none);
            tops.iter().rev().map(|entity| (*entity, 0)).collect()
        }
    };
    let mut rows = Vec::new();
    let mut lines = Vec::new();
    let mut matched = 0;
    while let Some((entity, depth)) = open.pop() {
        let below = children.get(&Some(entity.id)).unwrap_or(&none);
        if args.depth.is_none_or(|most| depth < most) {
            open.extend(below.iter().rev().map(|entity| (*entity, depth + 1)));
        }
        if filter
            .as_ref()
            .is_some_and(|part| !entity.name.to_lowercase().contains(part))
        {
            continue;
        }
        matched += 1;
        if rows.len() >= limit {
            continue;
        }
        let mut row = row(entity, below.len());
        row.insert("depth".into(), json!(depth));
        let kinds: Vec<String> = entity.components.iter().map(kind_of).collect();
        lines.push(format!(
            "{}{} {} [{}]",
            "  ".repeat(depth),
            entity.id.0,
            entity.name,
            kinds.join(", ")
        ));
        rows.push(Value::Object(row));
    }
    let cut = matched > rows.len();
    if cut {
        lines.push(format!(
            "… {} more, narrow it with root, depth or filter",
            matched - rows.len()
        ));
    }
    if rows.is_empty() {
        lines.push("no entities".to_owned());
    }
    Ok(Reply::said(
        super::capped(lines.join("\n")),
        json!({"doc": label(editor, addr), "entities": rows, "total": matched, "truncated": cut}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Get {
    doc: Option<String>,
    id: u64,
}

fn get(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Get = parse(args)?;
    let editor = &*ctx.editor;
    let addr = resolve(editor, args.doc.as_deref())?;
    let doc = doc_at(editor, addr);
    let entity = entity(doc, args.id)?;
    let children: Vec<EntityId> = doc
        .def
        .entities
        .iter()
        .filter(|other| other.parent == Some(entity.id))
        .map(|other| other.id)
        .collect();
    Ok(Reply::data(json!({
        "doc": label(editor, addr),
        "entity": entity,
        "children": children,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bounds {
    doc: Option<String>,
    ids: Vec<u64>,
}

fn bounds(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Bounds = parse(args)?;
    let editor = &*ctx.editor;
    let addr = resolve(editor, args.doc.as_deref())?;
    let doc = doc_at(editor, addr);
    let shown = resolve(editor, None).ok() == Some(addr);
    let index = (ctx.world)
        .get_resource::<crate::preview::LiveIndex>()
        .filter(|_| shown)
        .map(|index| index.0.clone());
    let children = children_of(doc);
    let mut rows = Vec::new();
    let mut lines = Vec::new();
    for &id in &args.ids {
        let entity = entity(doc, id)?;
        let world = world_of(doc, entity.id).unwrap_or_default();
        let (scale, rotation, position) = world.to_scale_rotation_translation();
        // the origins of it and everything below it
        let (mut low, mut high) = (position, position);
        let mut below = vec![entity.id];
        while let Some(parent) = below.pop() {
            for child in children.get(&Some(parent)).into_iter().flatten() {
                let at: Vec3 = world_of(doc, child.id)
                    .unwrap_or_default()
                    .translation
                    .into();
                (low, high) = (low.min(at), high.max(at));
                below.push(child.id);
            }
        }
        let mesh = (index.as_ref())
            .and_then(|index| index.get(&entity.id).copied())
            .and_then(|live| mesh_box(ctx.world, live));
        let (yaw, pitch, roll) = rotation.to_euler(bevy::math::EulerRot::YXZ);
        lines.push(match mesh {
            Some((low, high)) => format!(
                "{id} {} at {position}, drawn from {low} to {high}",
                entity.name
            ),
            None => format!("{id} {} at {position}", entity.name),
        });
        rows.push(json!({
            "id": id,
            "name": entity.name,
            "position": position.to_array(),
            "rotation": rotation.to_array(),
            "degrees": [pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees()],
            "scale": scale.to_array(),
            "origins": {"min": low.to_array(), "max": high.to_array()},
            "mesh": mesh.map(|(low, high)| json!({
                "min": low.to_array(),
                "max": high.to_array(),
                "size": (high - low).to_array(),
            })),
        }));
    }
    Ok(Reply::said(
        lines.join("\n"),
        json!({"doc": label(editor, addr), "entities": rows}),
    ))
}

/// The box of all that is drawn of an entity and below it, in the world.
pub(super) fn mesh_box(world: &World, root: Entity) -> Option<(Vec3, Vec3)> {
    let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    let mut next = vec![root];
    while let Some(at) = next.pop() {
        if let (Some(global), Some(aabb)) =
            (world.get::<GlobalTransform>(at), world.get::<Aabb>(at))
        {
            let affine = global.affine();
            for corner in 0..8 {
                let sign = Vec3A::new(
                    if corner & 1 == 0 { -1.0 } else { 1.0 },
                    if corner & 2 == 0 { -1.0 } else { 1.0 },
                    if corner & 4 == 0 { -1.0 } else { 1.0 },
                );
                let point: Vec3 = affine
                    .transform_point3a(aabb.center + aabb.half_extents * sign)
                    .into();
                (low, high) = (low.min(point), high.max(point));
            }
        }
        if let Some(children) = world.get::<Children>(at) {
            next.extend(children.iter());
        }
    }
    low.cmple(high).all().then_some((low, high))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Find {
    doc: Option<String>,
    name: Option<String>,
    tag: Option<String>,
    component: Option<String>,
    property: Option<String>,
    near: Option<[f32; 3]>,
    radius: Option<f32>,
    #[serde(rename = "box")]
    area: Option<[f32; 6]>,
    limit: Option<usize>,
}

/// Where an entity is in the world of its document, through its parents.
pub fn world_of(doc: &MapDoc, id: EntityId) -> Option<Affine3A> {
    let mut at = doc.entity(id)?;
    let mut world = affine(&at.transform);
    // a loop of parents ends at the size of the document
    for _ in 0..doc.def.entities.len() {
        let Some(parent) = at.parent.and_then(|parent| doc.entity(parent)) else {
            break;
        };
        world = affine(&parent.transform) * world;
        at = parent;
    }
    Some(world)
}

fn affine(transform: &TransformDef) -> Affine3A {
    Affine3A::from_scale_rotation_translation(
        transform.scale,
        transform.rotation,
        transform.translation,
    )
}

fn find(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Find = parse(args)?;
    let numbers = args.near.iter().flatten().chain(args.area.iter().flatten());
    if !numbers.chain(&args.radius).all(|number| number.is_finite()) {
        return Err(OpError::invalid("the numbers are finite"));
    }
    if args.radius.is_some() && args.near.is_none() {
        return Err(OpError::invalid("radius goes with near"));
    }
    let editor = &*ctx.editor;
    let addr = resolve(editor, args.doc.as_deref())?;
    let doc = doc_at(editor, addr);
    let children = children_of(doc);
    let name = args.name.as_deref().map(str::to_lowercase);
    let limit = args.limit.unwrap_or(ROWS);
    let matches = |entity: &&EntityDef| {
        name.as_ref()
            .is_none_or(|part| entity.name.to_lowercase().contains(part))
            && args
                .tag
                .as_ref()
                .is_none_or(|tag| entity.tags.contains(tag))
            && args
                .property
                .as_ref()
                .is_none_or(|key| entity.properties.contains_key(key))
            && args.component.as_ref().is_none_or(|kind| {
                entity
                    .components
                    .iter()
                    .any(|component| kind_of(component).eq_ignore_ascii_case(kind))
            })
    };
    let spatial = args.near.is_some() || args.area.is_some();
    let place = |entity: &EntityDef| {
        world_of(doc, entity.id).map_or(Vec3::ZERO, |world| world.translation.into())
    };
    let mut found: Vec<(&EntityDef, Vec3)> = (doc.def.entities.iter())
        .filter(matches)
        .map(|entity| (entity, if spatial { place(entity) } else { Vec3::ZERO }))
        .filter(|(_, at)| {
            args.area.is_none_or(|[x0, y0, z0, x1, y1, z1]| {
                let (low, high) = (Vec3::new(x0, y0, z0), Vec3::new(x1, y1, z1));
                at.cmpge(low.min(high)).all() && at.cmple(low.max(high)).all()
            })
        })
        .collect();
    if let Some(near) = args.near.map(Vec3::from) {
        found.retain(|(_, at)| args.radius.is_none_or(|radius| at.distance(near) <= radius));
        found.sort_by(|(_, a), (_, b)| a.distance(near).total_cmp(&b.distance(near)));
    }
    let rows: Vec<Value> = found
        .iter()
        .take(limit)
        .map(|(entity, at)| {
            let below = children.get(&Some(entity.id)).map_or(0, Vec::len);
            let mut row = row(entity, below);
            if spatial {
                row.insert("position".into(), json!(at.to_array()));
            }
            if let Some(near) = args.near {
                row.insert("distance".into(), json!(at.distance(near.into())));
            }
            Value::Object(row)
        })
        .collect();
    let found: Vec<&EntityDef> = found.into_iter().map(|(entity, _)| entity).collect();
    let mut lines: Vec<String> = found
        .iter()
        .take(limit)
        .map(|entity| format!("{} {}", entity.id.0, entity.name))
        .collect();
    if found.is_empty() {
        lines.push("nothing matches".to_owned());
    }
    Ok(Reply::said(
        lines.join("\n"),
        json!({
            "doc": label(editor, addr),
            "entities": rows,
            "total": found.len(),
            "truncated": found.len() > limit,
        }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    doc: Option<String>,
    name: Option<String>,
    parent: Option<u64>,
    transform: Option<Value>,
    tags: Option<Vec<String>>,
    properties: Option<BTreeMap<String, PropertyValue>>,
    preset: Option<String>,
    components: Option<Vec<Value>>,
}

fn create(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Create = parse(args)?;
    let extra = args
        .components
        .unwrap_or_default()
        .into_iter()
        .map(component)
        .collect::<Result<Vec<_>, _>>()?;
    let transform = match &args.transform {
        Some(patch) => Some(patched(&TransformDef::IDENTITY, patch, "transform")?),
        None => None,
    };
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let parent = match args.parent {
        Some(parent) => Some(entity(ctx.editor.map(), parent)?.id),
        None => None,
    };
    // the presets depend on the kind of the document, so it is open by now
    let mut label = "entity";
    let mut components = Vec::new();
    if let Some(wanted) = &args.preset {
        let presets = crate::ui::presets(ctx.editor);
        let key = wanted.trim().to_lowercase().replace(['_', '-'], " ");
        match presets
            .iter()
            .position(|(name, _)| name.to_lowercase() == key)
        {
            Some(index) => {
                let (name, preset) = presets
                    .into_iter()
                    .nth(index)
                    .expect("the index was just found");
                label = name;
                components = preset;
            }
            None => {
                let known: Vec<&str> = presets.iter().map(|(name, _)| *name).collect();
                return Err(OpError::invalid(format!(
                    "no preset {wanted:?} here, there is: {}",
                    known.join(", ")
                )));
            }
        }
    }
    components.extend(extra);
    let name = args.name.as_deref().unwrap_or(label);
    let id = ctx.grouped(|editor| {
        let id = editor.add_entity(name, parent, components);
        let Some(mut after) = editor.entity(id).cloned() else {
            return id;
        };
        if let Some(transform) = transform {
            after.transform = transform;
        }
        after.tags = args.tags.unwrap_or_default();
        after.properties = args.properties.unwrap_or_default();
        editor.set_entity(after, false);
        id
    });
    let name = ctx
        .editor
        .entity(id)
        .map(|entity| entity.name.clone())
        .unwrap_or_default();
    Ok(Reply::said(
        format!("created entity {} {name:?} in {doc}", id.0),
        json!({"doc": doc, "id": id, "name": name}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    doc: Option<String>,
    id: Option<u64>,
    #[serde(default)]
    ids: Vec<u64>,
    patch: Value,
}

fn update(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Update = parse(args)?;
    if !args.patch.is_object() {
        return Err(OpError::invalid(
            "the patch is an object with the fields to change",
        ));
    }
    let ids: Vec<u64> = args.id.into_iter().chain(args.ids).collect();
    if ids.is_empty() {
        return Err(OpError::invalid(
            "name the entity with id, or several with ids",
        ));
    }
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let mut afters = Vec::new();
    for id in &ids {
        let before = entity(ctx.editor.map(), *id)?;
        let after: EntityDef = patched(before, &args.patch, "entity")?;
        if after.id != before.id {
            return Err(OpError::invalid("the id of an entity does not change"));
        }
        if after.parent != before.parent {
            return Err(OpError::invalid(
                "use entity_move to put it below another parent",
            ));
        }
        if after != *before {
            afters.push(after);
        }
    }
    let changed = afters.len();
    let shown: Vec<Value> = afters.iter().map(|after| json!(after)).collect();
    ctx.editor.set_entities(afters, false);
    let what = match ids.as_slice() {
        [id] => format!("entity {id}"),
        ids => format!("{} entities", ids.len()),
    };
    let text = match changed {
        0 => format!("{what} already like that"),
        _ if ids.len() == 1 => format!("changed {what} in {doc}"),
        changed => format!("changed {changed} of {what} in {doc}"),
    };
    let data = match ids.len() {
        1 => {
            json!({"doc": doc, "changed": changed > 0, "entity": ctx.editor.entity(EntityId(ids[0]))})
        }
        _ => json!({"doc": doc, "changed": changed, "entities": shown}),
    };
    Ok(Reply::said(text, data))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ids {
    doc: Option<String>,
    ids: Vec<u64>,
}

fn delete(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Ids = parse(args)?;
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let ids = all_exist(ctx.editor, &args.ids)?;
    let before = ctx.editor.map().def.entities.len();
    ctx.editor.delete_all(&ids);
    let removed = before - ctx.editor.map().def.entities.len();
    Ok(Reply::said(
        format!("deleted {removed} entities from {doc}"),
        json!({"doc": doc, "removed": removed}),
    ))
}

fn duplicate(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Ids = parse(args)?;
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let ids = all_exist(ctx.editor, &args.ids)?;
    let before = ctx.editor.map().def.entities.len();
    ctx.editor.duplicate_all(&ids);
    let added = ctx.editor.map().def.entities.len() - before;
    if added == 0 {
        return Err(OpError::failed("nothing was copied"));
    }
    // the copies are what is selected now
    let copies: Vec<EntityId> = ctx.editor.picked.iter().copied().collect();
    Ok(Reply::said(
        format!("copied {added} entities in {doc}, the new tops are {copies:?}"),
        json!({"doc": doc, "ids": copies, "id": copies.first(), "added": added}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Move {
    doc: Option<String>,
    ids: Vec<u64>,
    #[serde(default)]
    parent: Option<u64>,
    #[serde(default)]
    before: Option<u64>,
}

/// The tree as a list, to see whether it changed.
fn shape(editor: &Editor) -> Vec<(EntityId, Option<EntityId>)> {
    let entities = &editor.map().def.entities;
    entities
        .iter()
        .map(|entity| (entity.id, entity.parent))
        .collect()
}

fn move_(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Move = parse(args)?;
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let ids = all_exist(ctx.editor, &args.ids)?;
    let parent = match args.parent {
        Some(parent) => Some(entity(ctx.editor.map(), parent)?.id),
        None => None,
    };
    let before = match args.before {
        Some(before) => {
            let sibling = entity(ctx.editor.map(), before)?;
            if sibling.parent != parent {
                return Err(OpError::invalid(format!(
                    "entity {before} is not a child of the new parent"
                )));
            }
            Some(sibling.id)
        }
        None => None,
    };
    let was = shape(ctx.editor);
    ctx.editor.move_entities(&ids, parent, before);
    let moved = shape(ctx.editor) != was;
    if !moved && ids.iter().any(|id| parent == Some(*id)) {
        return Err(OpError::invalid("an entity cannot go below itself"));
    }
    Ok(Reply::said(
        match moved {
            true => format!("moved {} entities in {doc}", ids.len()),
            false => "they already are there, or would go below themselves".to_owned(),
        },
        json!({"doc": doc, "moved": moved}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    doc: Option<String>,
    ids: Vec<u64>,
    name: Option<String>,
}

fn group(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Group = parse(args)?;
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let ids = all_exist(ctx.editor, &args.ids)?;
    let before = ctx.editor.map().def.entities.len();
    let id = ctx.grouped(|editor| {
        editor.group(&ids);
        if editor.map().def.entities.len() == before {
            return None;
        }
        let id = editor.selection?;
        if let (Some(name), Some(mut after)) = (&args.name, editor.entity(id).cloned()) {
            after.name = editor.unique_name(name);
            editor.set_entity(after, false);
        }
        Some(id)
    });
    let Some(id) = id else {
        return Err(OpError::failed("could not group them"));
    };
    Ok(Reply::said(
        format!("grouped {} entities below {} in {doc}", ids.len(), id.0),
        json!({"doc": doc, "id": id}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ComponentSet {
    doc: Option<String>,
    id: u64,
    component: Value,
    #[serde(default)]
    merge: bool,
    index: Option<usize>,
}

/// Where the nth component of a kind is among the components of an entity.
fn nth_of(entity: &EntityDef, kind: &str, index: usize) -> Option<usize> {
    let same = |(_, component): &(usize, &ComponentDef)| kind_of(component) == kind;
    entity
        .components
        .iter()
        .enumerate()
        .filter(same)
        .nth(index)
        .map(|(at, _)| at)
}

fn component_set(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: ComponentSet = parse(args)?;
    let kind = kind_in(&args.component)?.to_owned();
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let mut after = entity(ctx.editor.map(), args.id)?.clone();
    let at = nth_of(&after, &kind, args.index.unwrap_or(0));
    if at.is_none() && args.index.is_some_and(|index| index > 0) {
        return Err(OpError::not_found(format!(
            "entity {} has no {kind} number {}",
            args.id,
            args.index.unwrap_or(0)
        )));
    }
    let value = match (at, args.merge) {
        (Some(at), true) => {
            let mut value = json!(after.components[at]);
            merge_patch(&mut value, &args.component);
            value
        }
        _ => args.component,
    };
    let new = component(value)?;
    // a name written in another case would add a second one
    if kind_of(&new) != kind {
        return Err(OpError::invalid(format!(
            "{kind:?} is no kind of component"
        )));
    }
    let added = at.is_none();
    match at {
        Some(at) => after.components[at] = new,
        None => after.components.push(new),
    }
    ctx.editor.set_entity(after, false);
    Ok(Reply::said(
        match added {
            true => format!("added {kind} to entity {} in {doc}", args.id),
            false => format!("set {kind} of entity {} in {doc}", args.id),
        },
        json!({"doc": doc, "id": args.id, "kind": kind, "added": added}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ComponentRemove {
    doc: Option<String>,
    id: u64,
    kind: String,
    index: Option<usize>,
}

fn component_remove(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: ComponentRemove = parse(args)?;
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let mut after = entity(ctx.editor.map(), args.id)?.clone();
    let Some(at) = nth_of(&after, &args.kind, args.index.unwrap_or(0)) else {
        return Err(OpError::not_found(format!(
            "entity {} has no such {}",
            args.id, args.kind
        )));
    };
    after.components.remove(at);
    ctx.editor.set_entity(after, false);
    Ok(Reply::said(
        format!("removed {} from entity {} in {doc}", args.kind, args.id),
        json!({"doc": doc, "id": args.id, "kind": args.kind}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrefabApply {
    doc: Option<String>,
    id: u64,
}

fn prefab_apply(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: PrefabApply = parse(args)?;
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    entity(ctx.editor.map(), args.id)?;
    let (prefab, changed) = (ctx.editor)
        .apply_instance(EntityId(args.id))
        .map_err(OpError::invalid)?;
    Ok(Reply::said(
        format!(
            "wrote the changes of entity {} in {doc} into prefab:{prefab}, {changed} of its entities changed",
            args.id
        ),
        json!({"doc": doc, "id": args.id, "prefab": prefab, "changed": changed}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrefabRevert {
    doc: Option<String>,
    id: u64,
    target: Option<u64>,
}

fn prefab_revert(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: PrefabRevert = parse(args)?;
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    entity(ctx.editor.map(), args.id)?;
    let dropped = (ctx.editor)
        .revert_instance(EntityId(args.id), args.target.map(EntityId))
        .map_err(OpError::invalid)?;
    Ok(Reply::said(
        format!("dropped {dropped} changes of entity {} in {doc}", args.id),
        json!({"doc": doc, "id": args.id, "dropped": dropped}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::{editor, run};

    fn created(editor: &mut Editor, args: Value) -> u64 {
        run(editor, "entity_create", args).unwrap().structured["id"]
            .as_u64()
            .unwrap()
    }

    #[test]
    fn a_preset_brings_its_components() {
        let (mut editor, root) = editor("preset");
        let id = created(&mut editor, json!({"preset": "point_light"}));
        let entity = editor.entity(EntityId(id)).unwrap().clone();
        assert!(
            entity.name.to_lowercase().starts_with("point light"),
            "{}",
            entity.name
        );
        assert_eq!(entity.components.len(), 1);
        assert_eq!(kind_of(&entity.components[0]), "Light");

        let unknown = run(&mut editor, "entity_create", json!({"preset": "dragon"}))
            .err()
            .unwrap();
        assert_eq!(unknown.code, OpError::INVALID);
        assert!(unknown.message.contains("cube"), "{}", unknown.message);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn create_is_one_step_and_comes_back() {
        let (mut editor, root) = editor("create");
        let before = editor.map().def.entities.len();
        let id = created(
            &mut editor,
            json!({
                "name": "lamp",
                "transform": {"translation": [1.0, 2.0, 3.0]},
                "tags": ["lit"],
                "properties": {"power": {"Float": 2.5}},
            }),
        );
        let entity = editor.entity(EntityId(id)).unwrap().clone();
        assert_eq!(entity.name, "lamp");
        assert_eq!(entity.transform.translation.to_array(), [1.0, 2.0, 3.0]);
        // what the patch did not name stays what it was
        assert_eq!(entity.transform.scale, TransformDef::IDENTITY.scale);
        assert_eq!(entity.tags, ["lit"]);
        assert_eq!(entity.properties["power"], PropertyValue::Float(2.5));

        // name, transform and tags are one step
        assert!(editor.undo_scene());
        assert_eq!(editor.map().def.entities.len(), before);
        assert!(editor.redo_scene());
        assert_eq!(editor.entity(EntityId(id)), Some(&entity));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_patch_leaves_the_rest_alone() {
        let (mut editor, root) = editor("patch");
        let id = created(&mut editor, json!({"name": "door", "tags": ["a", "b"]}));
        let reply = run(
            &mut editor,
            "entity_update",
            json!({"id": id, "patch": {"transform": {"scale": [2.0, 2.0, 2.0]}}}),
        )
        .unwrap();
        assert_eq!(reply.structured["changed"], true);
        let entity = editor.entity(EntityId(id)).unwrap();
        assert_eq!(entity.transform.scale.to_array(), [2.0; 3]);
        assert_eq!((entity.name.as_str(), entity.tags.len()), ("door", 2));

        let same = run(
            &mut editor,
            "entity_update",
            json!({"id": id, "patch": {"name": "door"}}),
        );
        assert_eq!(same.unwrap().structured["changed"], false);
        for patch in [
            json!({"id": 99}),
            json!({"parent": 1}),
            json!({"transform": {"scale": "big"}}),
        ] {
            let error = run(
                &mut editor,
                "entity_update",
                json!({"id": id, "patch": patch}),
            );
            assert_eq!(error.err().unwrap().code, OpError::INVALID);
        }
        let missing = run(
            &mut editor,
            "entity_update",
            json!({"id": 9999, "patch": {}}),
        );
        assert_eq!(missing.err().unwrap().code, OpError::NOT_FOUND);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn components_are_set_merged_and_removed() {
        let (mut editor, root) = editor("components");
        let id = created(&mut editor, json!({"name": "eye"}));
        let camera = json!({"Camera": {"Perspective": {"fov_y": 1.0}}});
        let reply = run(
            &mut editor,
            "component_set",
            json!({"id": id, "component": camera}),
        );
        assert_eq!(reply.unwrap().structured["added"], true);
        let other = json!({"Camera": {"Perspective": {"fov_y": 0.5}}});
        let reply = run(
            &mut editor,
            "component_set",
            json!({"id": id, "component": other, "merge": true}),
        );
        assert_eq!(reply.unwrap().structured["added"], false);
        let entity = editor.entity(EntityId(id)).unwrap();
        assert_eq!(entity.components.len(), 1);
        assert_eq!(kind_of(&entity.components[0]), "Camera");
        assert_eq!(
            json!(entity.components[0])["Camera"]["Perspective"]["fov_y"],
            0.5
        );

        let wrong = run(
            &mut editor,
            "component_set",
            json!({"id": id, "component": {"Nope": {}}}),
        );
        assert_eq!(wrong.err().unwrap().code, OpError::INVALID);
        run(
            &mut editor,
            "component_remove",
            json!({"id": id, "kind": "Camera"}),
        )
        .unwrap();
        assert!(editor.entity(EntityId(id)).unwrap().components.is_empty());
        let gone = run(
            &mut editor,
            "component_remove",
            json!({"id": id, "kind": "Camera"}),
        );
        assert_eq!(gone.err().unwrap().code, OpError::NOT_FOUND);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn entities_are_found_where_they_are_in_the_world() {
        let (mut editor, root) = editor("world_place");
        let moved = |x: f32, y: f32| json!({"translation": [x, y, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [2.0, 2.0, 2.0]});
        let house = created(
            &mut editor,
            json!({"name": "house", "transform": moved(10.0, 0.0)}),
        );
        let door = created(
            &mut editor,
            json!({"name": "door", "parent": house, "transform": moved(0.0, 5.0)}),
        );
        created(
            &mut editor,
            json!({"name": "far", "transform": moved(500.0, 0.0)}),
        );

        let bounds = run(&mut editor, "entity_bounds", json!({"ids": [door, house]}))
            .unwrap()
            .structured;
        assert_eq!(bounds["entities"][0]["position"], json!([10.0, 10.0, 0.0]));
        assert_eq!(bounds["entities"][0]["scale"], json!([4.0, 4.0, 4.0]));
        assert_eq!(
            bounds["entities"][1]["origins"]["max"],
            json!([10.0, 10.0, 0.0])
        );

        let near = run(
            &mut editor,
            "entity_find",
            json!({"near": [10, 9, 0], "radius": 12}),
        )
        .unwrap()
        .structured;
        assert_eq!(near["total"], 2);
        assert_eq!(near["entities"][0]["id"], door);
        assert_eq!(near["entities"][0]["distance"], 1.0);
        let inside = run(
            &mut editor,
            "entity_find",
            json!({"box": [400, -1, -1, 600, 1, 1]}),
        )
        .unwrap()
        .structured;
        assert_eq!(inside["entities"][0]["name"], "far");
        assert_eq!(inside["total"], 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_tree_is_listed_moved_and_grouped() {
        let (mut editor, root) = editor("tree");
        let house = created(&mut editor, json!({"name": "house"}));
        let door = created(&mut editor, json!({"name": "door", "parent": house}));
        let tree = created(&mut editor, json!({"name": "Tree"}));

        let rows = run(&mut editor, "hierarchy", json!({"root": house}))
            .unwrap()
            .structured;
        assert_eq!(rows["total"], 2);
        assert_eq!(rows["entities"][1]["depth"], 1);
        assert_eq!(rows["entities"][0]["children"], 1);
        let flat = run(&mut editor, "hierarchy", json!({"root": house, "depth": 0})).unwrap();
        assert_eq!(flat.structured["total"], 1);
        let found = run(&mut editor, "entity_find", json!({"name": "tree"}))
            .unwrap()
            .structured;
        assert_eq!(found["entities"][0]["id"], tree);

        run(
            &mut editor,
            "entity_move",
            json!({"ids": [tree], "parent": house, "before": door}),
        )
        .unwrap();
        assert_eq!(
            editor.entity(EntityId(tree)).unwrap().parent,
            Some(EntityId(house))
        );
        let below = run(
            &mut editor,
            "entity_move",
            json!({"ids": [house], "parent": house}),
        );
        assert_eq!(below.err().unwrap().code, OpError::INVALID);

        let group = run(
            &mut editor,
            "entity_group",
            json!({"ids": [tree, door], "name": "stuff"}),
        )
        .unwrap()
        .structured["id"]
            .as_u64()
            .unwrap();
        let entity = editor.entity(EntityId(group)).unwrap();
        assert_eq!(
            (entity.name.as_str(), entity.parent),
            ("stuff", Some(EntityId(house)))
        );
        // grouping and naming are one step
        assert!(editor.undo_scene());
        assert!(editor.entity(EntityId(group)).is_none());
        assert!(editor.redo_scene());

        let copies = run(&mut editor, "entity_duplicate", json!({"ids": [house]})).unwrap();
        assert_eq!(copies.structured["added"], 4);
        let removed = run(&mut editor, "entity_delete", json!({"ids": [house]})).unwrap();
        assert_eq!(removed.structured["removed"], 4);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A prefab made of one entity and the instance left in the map, with a
    /// moved root and a property on it.
    fn changed_instance(editor: &mut Editor) -> (u64, EntityId) {
        use mge_format::{OverridePatch, PrefabOverride};

        let id = created(editor, json!({"name": "crate"}));
        editor.make_prefab(EntityId(id));
        let prefab = editor.project.prefabs.last().unwrap();
        let target = prefab.def.entities[0].id;
        let mut instance = (editor.map().def.entities.iter())
            .find(|entity| {
                (entity.components.iter()).any(|c| matches!(c, ComponentDef::PrefabInstance(_)))
            })
            .unwrap()
            .clone();
        for component in &mut instance.components {
            if let ComponentDef::PrefabInstance(instance) = component {
                instance.overrides = vec![
                    PrefabOverride {
                        path: Vec::new(),
                        target,
                        patch: OverridePatch::Transform(TransformDef {
                            translation: bevy::math::Vec3::new(1.0, 2.0, 3.0),
                            ..Default::default()
                        }),
                    },
                    PrefabOverride {
                        path: Vec::new(),
                        target,
                        patch: OverridePatch::Property("worth".into(), PropertyValue::Int(7)),
                    },
                ];
            }
        }
        let id = instance.id.0;
        editor.set_entity(instance, false);
        (id, target)
    }

    fn overrides(editor: &Editor, id: u64) -> usize {
        let entity = editor.entity(EntityId(id)).unwrap();
        (entity.components.iter())
            .find_map(|component| match component {
                ComponentDef::PrefabInstance(instance) => Some(instance.overrides.len()),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn an_instance_is_written_into_its_prefab() {
        let (mut editor, root) = editor("prefab_apply");
        let (id, target) = changed_instance(&mut editor);
        let map = editor.active_map;

        let reply = run(&mut editor, "prefab_apply", json!({"id": id})).unwrap();
        assert_eq!(reply.structured["changed"], 1);
        // back where it was, and the instance says nothing of its own anymore
        assert_eq!(editor.active_prefab, None);
        assert_eq!(editor.active_map, map);
        assert_eq!(overrides(&editor, id), 0);
        let wrote = |project: &crate::project::Project| {
            let prefab = project.prefabs.last().unwrap();
            let entity = (prefab.def.entities.iter())
                .find(|entity| entity.id == target)
                .unwrap();
            assert_eq!(
                entity.transform.translation,
                bevy::math::Vec3::new(1.0, 2.0, 3.0)
            );
            assert_eq!(entity.properties.get("worth"), Some(&PropertyValue::Int(7)));
        };
        wrote(&editor.project);
        // the file too, the maps of a running game read it
        wrote(&crate::project::Project::open(&root).unwrap());

        // nothing left to write
        let again = run(&mut editor, "prefab_apply", json!({"id": id})).unwrap();
        assert_eq!(again.structured["changed"], 0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_instance_is_like_its_prefab_again() {
        let (mut editor, root) = editor("prefab_revert");
        let (id, target) = changed_instance(&mut editor);

        let other = json!({"id": id, "target": target.0 + 100});
        let none = run(&mut editor, "prefab_revert", other).unwrap();
        assert_eq!(none.structured["dropped"], 0);
        assert_eq!(overrides(&editor, id), 2);

        let one = json!({"id": id, "target": target.0});
        let dropped = run(&mut editor, "prefab_revert", one).unwrap();
        assert_eq!(dropped.structured["dropped"], 2);
        assert_eq!(overrides(&editor, id), 0);
        let prefab = editor.project.prefabs.last().unwrap();
        assert_eq!(
            prefab.def.entities[0].properties.get("worth"),
            None,
            "the prefab is not touched"
        );

        let plain = created(&mut editor, json!({"name": "plain"}));
        for op in ["prefab_apply", "prefab_revert"] {
            let error = run(&mut editor, op, json!({"id": plain})).err().unwrap();
            assert_eq!(error.code, OpError::INVALID, "{op}");
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
