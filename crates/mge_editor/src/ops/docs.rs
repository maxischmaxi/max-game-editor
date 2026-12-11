//! The documents of a project: listing, reading and opening them.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Ctx, OpError, OpResult, OpSpec, Reply, done, object, parse};
use crate::project::Project;

/// Every kind of document, by the word that names it.
pub const KINDS: &[&str] = &[
    "world",
    "map",
    "prefab",
    "material",
    "table",
    "text",
    "cue",
    "effect",
    "sheet",
    "interface",
    "animator",
    "behavior",
    "clip",
    "collider",
    "lod",
    "rig",
];

pub const SCHEMA: &str = "doc_schema";

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: SCHEMA,
        group: "doc",
        verb: "schema",
        title: "Shape of a kind of document",
        description: "The json schema of a kind of document: what doc_get shows and doc_update \
                      and doc_create take. Fields with a default may be left out. For materials \
                      also the nodes of a graph with their inputs and outputs.",
        input_schema: || {
            object(
                json!({"kind": {"type": "string", "enum": KINDS}}),
                &["kind"],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: |_, args| super::Outcome::Done(schema(args)),
    },
    OpSpec {
        name: "doc_list",
        group: "doc",
        verb: "list",
        title: "List documents",
        description: "The names of the documents of the project by kind: world, map, prefab, \
                      material, table, text, cue, effect, sheet, interface, animator, behavior, clip, \
                      collider, lod, rig. Kinds without a name of their own are listed by path.",
        input_schema: || {
            object(
                json!({
                    "kind": {"type": "string", "enum": KINDS, "description": "Only this kind."},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(list),
    },
    OpSpec {
        name: "doc_get",
        group: "doc",
        verb: "get",
        title: "Read a document",
        description: "A document as json, the way doc_update takes it. `pointer` (rfc 6901, \
                      like \"/settings\" or \"/entities/0\") reads only a part. Maps are big: \
                      read their entities with hierarchy and entity_get instead.",
        input_schema: || {
            object(
                json!({
                    "kind": {"type": "string", "enum": KINDS},
                    "name": {"type": "string", "description": "As doc_list writes it. Not needed for the world."},
                    "pointer": {"type": "string", "description": "Json pointer to the part to read."},
                }),
                &["kind"],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(get),
    },
    OpSpec {
        name: "doc_open",
        group: "doc",
        verb: "open",
        title: "Open a document",
        description: "Makes a map or a prefab the open document, the one edits without `doc` \
                      go to and the window shows. An animator, a behavior tree or a clip, named \
                      by its path, is shown in its workspace, an effect in the vfx workspace \
                      (from its start), an interface in the ui workspace, a sheet in the sprites \
                      workspace, a cue in the inspector. `time` moves a clip to that second. \
                      Take a screenshot afterwards to see it.",
        input_schema: || {
            object(
                json!({
                    "kind": {"type": "string", "enum": ["map", "prefab", "animator", "behavior", "clip", "effect", "interface", "sheet", "cue"]},
                    "name": {"type": "string"},
                    "time": {"type": "number", "minimum": 0, "description": "Clip only: the second it shows."},
                }),
                &["kind", "name"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(open),
    },
];

/// The names of the documents of a kind, none for a word that is no kind.
pub fn names(project: &Project, kind: &str) -> Option<Vec<String>> {
    let path = |path: &mge_format::AssetRef| path.as_str().to_owned();
    Some(match kind {
        "world" => vec![project.world.name.clone()],
        "map" => project.maps.iter().map(|doc| doc.name.clone()).collect(),
        "prefab" => project.prefabs.iter().map(|doc| doc.name.clone()).collect(),
        "material" => project
            .materials
            .iter()
            .map(|doc| doc.name.clone())
            .collect(),
        "table" => project.tables.iter().map(|doc| doc.name.clone()).collect(),
        "text" => project.texts.iter().map(|doc| doc.name.clone()).collect(),
        "cue" => project.cues.iter().map(|doc| doc.name.clone()).collect(),
        "effect" => project.effects.iter().map(|doc| doc.name.clone()).collect(),
        "sheet" => project.sheets.iter().map(|doc| doc.name.clone()).collect(),
        "interface" => project
            .interfaces
            .iter()
            .map(|doc| doc.name.clone())
            .collect(),
        // these are read when they are first needed, the files say what there is
        "animator" => known(
            (project.animators.iter().filter(|doc| !doc.gone)).map(|doc| path(&doc.path)),
            &project.kinds.animators,
        ),
        "behavior" => known(
            (project.behaviors.iter().filter(|doc| !doc.gone)).map(|doc| path(&doc.path)),
            &project.kinds.behaviors,
        ),
        "clip" => known(
            project.clips.iter().map(|doc| path(&doc.path)),
            &project.kinds.clips,
        ),
        "collider" => project
            .colliders
            .iter()
            .map(|doc| path(&doc.path))
            .collect(),
        "lod" => project.lods.iter().map(|doc| path(&doc.path)).collect(),
        "rig" => project.rigs.iter().map(|doc| path(&doc.path)).collect(),
        _ => return None,
    })
}

/// What is open and what is a file, each once.
fn known(open: impl Iterator<Item = String>, files: &[String]) -> Vec<String> {
    let mut all: Vec<String> = open.collect();
    for file in files {
        if !all.contains(file) {
            all.push(file.clone());
        }
    }
    all.sort();
    all
}

/// Reads a document that is only read when it is needed, so that it can be answered.
pub fn load(project: &mut Project, kind: &str, name: &str) {
    let path = mge_format::AssetRef::new(name);
    // one that cannot be read is reported as not there
    match kind {
        "animator" if project.kinds.animators.iter().any(|file| file == name) => {
            let _ = project.animator(&path);
        }
        "behavior" if project.kinds.behaviors.iter().any(|file| file == name) => {
            let _ = project.behavior(&path);
        }
        "clip" if project.kinds.clips.iter().any(|file| file == name) => {
            let _ = project.clip(&path);
        }
        _ => {}
    }
}

/// A document as json.
pub fn read(project: &Project, kind: &str, name: &str) -> Result<Value, OpError> {
    fn value<T: serde::Serialize>(def: Option<&T>) -> Option<serde_json::Result<Value>> {
        def.map(serde_json::to_value)
    }
    let found = match kind {
        "world" => value(Some(&project.world)),
        "map" => value(
            project
                .maps
                .iter()
                .find(|doc| doc.name == name)
                .map(|doc| &doc.def),
        ),
        "prefab" => value(
            project
                .prefabs
                .iter()
                .find(|doc| doc.name == name)
                .map(|doc| &doc.def),
        ),
        "material" => value(
            project
                .materials
                .iter()
                .find(|doc| doc.name == name)
                .map(|doc| &doc.def),
        ),
        "table" => value(
            project
                .tables
                .iter()
                .find(|doc| doc.name == name)
                .map(|doc| &doc.def),
        ),
        "text" => value(
            project
                .texts
                .iter()
                .find(|doc| doc.name == name)
                .map(|doc| &doc.def),
        ),
        "cue" => value(
            project
                .cues
                .iter()
                .find(|doc| doc.name == name)
                .map(|doc| &doc.def),
        ),
        "effect" => value(
            project
                .effects
                .iter()
                .find(|doc| doc.name == name)
                .map(|doc| &doc.def),
        ),
        "sheet" => value(
            project
                .sheets
                .iter()
                .find(|doc| doc.name == name)
                .map(|doc| &doc.def),
        ),
        "interface" => value(
            project
                .interfaces
                .iter()
                .find(|doc| doc.name == name)
                .map(|doc| &doc.def),
        ),
        "animator" => value(
            project
                .animators
                .iter()
                .find(|doc| doc.is(name))
                .map(|doc| &doc.def),
        ),
        "behavior" => value(
            project
                .behaviors
                .iter()
                .find(|doc| doc.is(name))
                .map(|doc| &doc.def),
        ),
        "clip" => value(
            project
                .clips
                .iter()
                .find(|doc| doc.path.as_str() == name)
                .map(|doc| &doc.def),
        ),
        "collider" => value(
            project
                .colliders
                .iter()
                .find(|doc| doc.path.as_str() == name)
                .map(|doc| &doc.def),
        ),
        "lod" => value(
            project
                .lods
                .iter()
                .find(|doc| doc.path.as_str() == name)
                .map(|doc| &doc.def),
        ),
        "rig" => value(
            project
                .rigs
                .iter()
                .find(|doc| doc.path.as_str() == name)
                .map(|doc| &doc.def),
        ),
        _ => return Err(unknown_kind(kind)),
    };
    match found {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => Err(OpError::failed(format!(
            "{kind} {name:?} is no json: {error}"
        ))),
        None => Err(OpError::not_found(format!(
            "the project has no {kind} named {name:?}"
        ))),
    }
}

/// Needs no project.
pub fn schema(args: Value) -> OpResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Args {
        kind: String,
    }
    let Args { kind } = parse(args)?;
    let schema = crate::doc_schema::of(&kind)
        .ok_or_else(|| unknown_kind(&kind))?
        .map_err(OpError::failed)?;
    let mut data = json!({"kind": kind, "schema": schema});
    if let Some(vocabulary) = crate::doc_schema::vocabulary(&kind) {
        data["vocabulary"] = vocabulary;
    }
    // compact, a schema is long
    Ok(Reply::said(data.to_string(), data))
}

pub fn unknown_kind(kind: &str) -> OpError {
    OpError::invalid(format!(
        "{kind:?} is no kind of document, there are: {}",
        KINDS.join(", ")
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    kind: Option<String>,
}

fn list(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: List = parse(args)?;
    let project = &ctx.editor.project;
    let mut found = serde_json::Map::new();
    match &args.kind {
        Some(kind) => {
            let names = names(project, kind).ok_or_else(|| unknown_kind(kind))?;
            found.insert(kind.clone(), json!(names));
        }
        None => {
            for kind in KINDS {
                let names = names(project, kind).unwrap_or_default();
                if !names.is_empty() {
                    found.insert((*kind).to_owned(), json!(names));
                }
            }
        }
    }
    Ok(Reply::data(Value::Object(found)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Get {
    kind: String,
    #[serde(default)]
    name: String,
    pointer: Option<String>,
}

fn get(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Get = parse(args)?;
    load(&mut ctx.editor.project, &args.kind, &args.name);
    let value = read(&ctx.editor.project, &args.kind, &args.name)?;
    let value = match args.pointer.as_deref() {
        None | Some("") => value,
        Some(pointer) => value.pointer(pointer).cloned().ok_or_else(|| {
            OpError::not_found(format!(
                "{} {:?} has nothing at {pointer:?}",
                args.kind, args.name
            ))
        })?,
    };
    Ok(Reply::data(value))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    kind: String,
    name: String,
    time: Option<f32>,
}

fn open(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Open = parse(args)?;
    if args.kind == "animator" || args.kind == "behavior" {
        let path = mge_format::AssetRef::new(args.name.as_str());
        let shown = match args.kind.as_str() {
            "animator" => {
                ctx.editor.open_animator(&path);
                ctx.editor
                    .animator_doc()
                    .is_some_and(|doc| doc.path == path)
            }
            _ => {
                ctx.editor.open_behavior(&path);
                ctx.editor
                    .behavior_doc()
                    .is_some_and(|doc| doc.path == path)
            }
        };
        if !shown {
            return Err(OpError::not_found(format!(
                "there is no {} {} that can be read",
                args.kind, args.name
            )));
        }
        return Ok(Reply::said(
            format!("{} is open", args.name),
            json!({"doc": format!("{}:{}", args.kind, args.name)}),
        ));
    }
    if args.time.is_some() && args.kind != "clip" {
        return Err(OpError::invalid("time is for a clip"));
    }
    if args.kind == "clip" {
        if !ctx.editor.project.kinds.clips.contains(&args.name) {
            return Err(OpError::not_found(format!(
                "there is no clip {:?}",
                args.name
            )));
        }
        let path = mge_format::AssetRef::new(args.name.as_str());
        let index = (ctx.editor.project.clip(&path)).map_err(|error| {
            OpError::not_found(format!(
                "there is no clip {} that can be read: {error}",
                args.name
            ))
        })?;
        ctx.editor.open_clip(&path);
        if let Some(time) = args.time {
            ctx.editor.seek_clip(time);
        }
        let clip = &ctx.editor.project.clips[index].def;
        return Ok(Reply::said(
            format!(
                "{} is open at {:.2} s of {:.2} s",
                args.name, ctx.editor.anim.time, clip.duration
            ),
            json!({
                "doc": format!("clip:{}", args.name),
                "time": ctx.editor.anim.time,
                "duration": clip.duration,
                "model": clip.model.as_ref().map(|model| model.as_str()),
            }),
        ));
    }
    if args.kind == "interface" || args.kind == "sheet" {
        load(&mut ctx.editor.project, &args.kind, &args.name);
        let project = &ctx.editor.project;
        let index = match args.kind.as_str() {
            "interface" => project
                .interfaces
                .iter()
                .position(|doc| doc.name == args.name),
            _ => project.sheets.iter().position(|doc| doc.name == args.name),
        };
        let index = index.ok_or_else(|| {
            OpError::not_found(format!("there is no {} {}", args.kind, args.name))
        })?;
        match args.kind.as_str() {
            "interface" => ctx.editor.open_interface(index),
            _ => ctx.editor.open_sheet(index),
        }
        return Ok(Reply::said(
            format!("{} is open", args.name),
            json!({"doc": format!("{}:{}", args.kind, args.name)}),
        ));
    }
    if args.kind == "effect" {
        load(&mut ctx.editor.project, &args.kind, &args.name);
        let index = (ctx.editor.project.effects.iter())
            .position(|doc| doc.name == args.name)
            .ok_or_else(|| OpError::not_found(format!("there is no effect {}", args.name)))?;
        ctx.editor.open_effect(index);
        return Ok(Reply::said(
            format!("{} is open", args.name),
            json!({"doc": format!("effect:{}", args.name)}),
        ));
    }
    if args.kind == "cue" {
        // a cue has no workspace of its own, it is shown where the selection is
        if ctx.editor.project.cue(&args.name).is_none() {
            return Err(OpError::not_found(format!("there is no cue {}", args.name)));
        }
        ctx.editor.selected_cue = Some(args.name.clone());
        ctx.editor.selected_material = None;
        return Ok(Reply::said(
            format!("{} is shown", args.name),
            json!({"doc": format!("cue:{}", args.name)}),
        ));
    }
    if args.kind != "map" && args.kind != "prefab" {
        return Err(OpError::invalid(
            "only a map, a prefab, an animator, a behavior tree, a clip, an effect, an interface, \
             a sheet or a cue can be opened",
        ));
    }
    let doc = format!("{}:{}", args.kind, args.name);
    let doc = super::open_for_edit(ctx.editor, Some(&doc))?;
    let entities = ctx.editor.map().def.entities.len();
    Ok(Reply::said(
        format!("{doc} is open, it has {entities} entities"),
        json!({"doc": doc, "entities": entities}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::{editor, run};

    #[test]
    fn documents_are_listed_and_read() {
        let (mut editor, root) = editor("docs");
        let listed = run(&mut editor, "doc_list", json!({})).unwrap().structured;
        let map = listed["map"][0].as_str().unwrap().to_owned();
        assert!(listed["world"].is_array());

        let whole = run(&mut editor, "doc_get", json!({"kind": "map", "name": map})).unwrap();
        assert!(whole.structured["entities"].is_array());
        let part = run(
            &mut editor,
            "doc_get",
            json!({"kind": "map", "name": map, "pointer": "/kind"}),
        )
        .unwrap();
        assert_eq!(part.structured, whole.structured["kind"]);

        let missing = run(
            &mut editor,
            "doc_get",
            json!({"kind": "map", "name": "nope"}),
        );
        assert_eq!(missing.err().unwrap().code, OpError::NOT_FOUND);
        let kind = run(&mut editor, "doc_list", json!({"kind": "song"}));
        assert_eq!(kind.err().unwrap().code, OpError::INVALID);
        let world = run(&mut editor, "doc_get", json!({"kind": "world"})).unwrap();
        assert!(world.structured["name"].is_string());
        let _ = std::fs::remove_dir_all(root);
    }
}
