//! The entities of a map or prefab and their components.

use std::collections::{BTreeMap, HashMap};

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
                      kind of component like \"Light\", the name of a property.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "name": {"type": "string", "description": "Part of the name, case is ignored."},
                    "tag": {"type": "string"},
                    "component": {"type": "string", "description": "Kind of a component, like \"Model\"."},
                    "property": {"type": "string", "description": "Name of a property the entity has."},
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
        title: "Change an entity",
        description: "Applies a json merge patch (rfc 7386) to an entity as entity_get shows \
                      it: objects merge, null removes, lists are replaced as a whole. Use \
                      component_set to change one component and entity_move for the parent.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "id": {"type": "integer"},
                    "patch": {"type": "object", "description": "Like {\"name\": \"door\", \"transform\": {\"translation\": [0, 1, 0]}}."},
                }),
                &["id", "patch"],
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
struct Find {
    doc: Option<String>,
    name: Option<String>,
    tag: Option<String>,
    component: Option<String>,
    property: Option<String>,
    limit: Option<usize>,
}

fn find(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Find = parse(args)?;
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
    let found: Vec<&EntityDef> = doc.def.entities.iter().filter(matches).collect();
    let rows: Vec<Value> = found
        .iter()
        .take(limit)
        .map(|entity| {
            let below = children.get(&Some(entity.id)).map_or(0, Vec::len);
            Value::Object(row(entity, below))
        })
        .collect();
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
    id: u64,
    patch: Value,
}

fn update(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Update = parse(args)?;
    if !args.patch.is_object() {
        return Err(OpError::invalid(
            "the patch is an object with the fields to change",
        ));
    }
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let before = entity(ctx.editor.map(), args.id)?;
    let after: EntityDef = patched(before, &args.patch, "entity")?;
    if after.id != before.id {
        return Err(OpError::invalid("the id of an entity does not change"));
    }
    if after.parent != before.parent {
        return Err(OpError::invalid(
            "use entity_move to put it below another parent",
        ));
    }
    let changed = after != *before;
    let value = json!(after);
    ctx.editor.set_entity(after, false);
    Ok(Reply::said(
        match changed {
            true => format!("changed entity {} in {doc}", args.id),
            false => format!("entity {} already is like that", args.id),
        },
        json!({"doc": doc, "changed": changed, "entity": value}),
    ))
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
}
