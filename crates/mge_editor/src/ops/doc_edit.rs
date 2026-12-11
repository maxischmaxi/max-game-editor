//! The documents of a project: making, changing, renaming and deleting them.

use mge_format::{AssetRef, MapKind, MaterialDef, TableDef};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{Ctx, OpError, OpResult, OpSpec, Reply, docs, done, merge_patch, object, parse};
use crate::state::{Doomed, Editor, Rename, RenameTarget};

/// Kinds that can be made from nothing.
const MADE: &[&str] = &[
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
];

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: "doc_create",
        group: "doc",
        verb: "create",
        title: "Create a document",
        description: "Makes a new document: map, prefab, material, table, text, cue, effect, \
                      sheet, interface, animator, behavior or clip. Without `name` it gets a free one. \
                      `value` is a merge patch on what a new one starts as, in the form doc_get \
                      shows. Animators and clips are named by their path, `model` is the model \
                      they are for. An effect can start from a `starter`. A prefab with `base` is \
                      a variant of that prefab: it follows the base, what it changes stays its own. \
                      Answers with the name to use from then on.",
        input_schema: || {
            object(
                json!({
                    "kind": {"type": "string", "enum": MADE},
                    "name": {"type": "string"},
                    "value": {"type": "object", "description": "Merge patch on the new document."},
                    "map_kind": {"type": "string", "enum": ["D3", "D2"], "description": "For a map, default D3."},
                    "model": {"type": "string", "description": "For an animator or clip: path of the model."},
                    "starter": {"type": "string", "enum": crate::vfx_edit::STARTERS, "description": "For an effect: what it starts as."},
                    "base": {"type": "string", "description": "For a prefab: name of the prefab it is a variant of."},
                }),
                &["kind"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(create),
    },
    OpSpec {
        name: "doc_update",
        group: "doc",
        verb: "update",
        title: "Change a document",
        description: "Changes a document with a json merge patch (rfc 7386) on what doc_get \
                      shows: objects merge, null removes a key, arrays are replaced whole. \
                      Works for world, material, table, text, cue, effect, sheet, interface, \
                      animator, behavior, clip, collider and lod. Maps and prefabs are changed with the \
                      entity and map tools. In the world only the settings change, its lists of \
                      documents follow doc_create, doc_rename and doc_delete.",
        input_schema: || {
            object(
                json!({
                    "kind": {"type": "string", "enum": docs::KINDS},
                    "name": {"type": "string", "description": "As doc_list writes it. Not needed for the world."},
                    "patch": {"type": "object", "description": "Merge patch on the document."},
                }),
                &["kind", "patch"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(update),
    },
    OpSpec {
        name: "doc_rename",
        group: "doc",
        verb: "rename",
        title: "Rename a document",
        description: "Gives a document another name, its file moves along and what refers to \
                      it follows. Kinds named by path (animator, behavior, clip, collider, lod) take the \
                      new file name without folder and ending.",
        input_schema: || {
            object(
                json!({
                    "kind": {"type": "string", "enum": docs::KINDS},
                    "name": {"type": "string"},
                    "to": {"type": "string", "description": "The new name."},
                }),
                &["kind", "name", "to"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(rename),
    },
    OpSpec {
        name: "doc_delete",
        group: "doc",
        verb: "delete",
        title: "Delete a document",
        description: "Deletes a document together with its file. The file goes into the trash of the project, undo brings it back.",
        input_schema: || {
            object(
                json!({
                    "kind": {"type": "string", "enum": docs::KINDS},
                    "name": {"type": "string"},
                }),
                &["kind", "name"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: true,
        run: done!(delete),
    },
];

/// Runs something that reports through the status line, and answers with what it said.
pub fn reported(editor: &mut Editor, run: impl FnOnce(&mut Editor)) -> Result<String, OpError> {
    editor.collect_status();
    run(editor);
    let said = editor.status.clone();
    let lower = said.to_lowercase();
    match lower.starts_with("could not") || lower.contains("failed") {
        true => Err(OpError::failed(said)),
        false => Ok(said),
    }
}

fn failed(what: &str) -> impl Fn(Box<dyn std::error::Error + Send + Sync>) -> OpError + '_ {
    move |error| OpError::failed(format!("could not {what}: {error}"))
}

fn missing(kind: &str, name: &str) -> OpError {
    OpError::not_found(format!("the project has no {kind} named {name:?}"))
}

fn of<T: DeserializeOwned>(value: Value, kind: &str) -> Result<T, OpError> {
    serde_json::from_value(value)
        .map_err(|error| OpError::invalid(format!("that is no {kind}: {error}")))
}

fn same<T: Serialize>(one: &T, other: &T) -> bool {
    serde_json::to_value(one).ok() == serde_json::to_value(other).ok()
}

/// Makes `value` the content of a document. Answers whether it changed.
pub(super) fn put(
    editor: &mut Editor,
    kind: &str,
    name: &str,
    value: Value,
) -> Result<bool, OpError> {
    // documents with a step list of their own and a counter of changes
    macro_rules! stepped {
        ($list:ident, $key:ident, $want:expr) => {{
            let project = &mut editor.project;
            let doc = project.$list.iter_mut().find(|doc| doc.$key == $want);
            let doc = doc.ok_or_else(|| missing(kind, name))?;
            let after = of(value, kind)?;
            if doc.def == after {
                return Ok(false);
            }
            doc.checkpoint(false);
            doc.def = after;
            doc
        }};
    }
    match kind {
        "world" => {
            let after: mge_format::WorldDef = of(value, kind)?;
            let world = &editor.project.world;
            let lists = |world: &mge_format::WorldDef| {
                json!([world.maps, world.prefabs, world.materials, world.documents])
            };
            if lists(world) != lists(&after) {
                return Err(OpError::invalid(
                    "the lists of documents of the world follow doc_create, doc_rename and doc_delete",
                ));
            }
            if let Some(map) = &after.default_map
                && !editor.project.maps.iter().any(|doc| doc.name == *map)
            {
                return Err(missing("map", map));
            }
            if same(world, &after) {
                return Ok(false);
            }
            let before = std::mem::replace(&mut editor.project.world, after);
            editor.project.touch();
            editor.record_world(before);
        }
        "material" => {
            let at = editor
                .project
                .materials
                .iter()
                .position(|doc| doc.name == name);
            let at = at.ok_or_else(|| missing(kind, name))?;
            let after: MaterialDef = of(value, kind)?;
            // a graph that cannot make a shader is not taken
            if let MaterialDef::Graph(graph) = &after {
                graph
                    .compile()
                    .map_err(|error| OpError::invalid(error.to_string()))?;
            }
            if editor.project.materials[at].def == after {
                return Ok(false);
            }
            editor.set_material(at, after);
        }
        "table" => {
            let doc = stepped!(tables, name, *name);
            doc.def.repair();
            doc.touch();
        }
        "text" => stepped!(texts, name, *name).touch(),
        "effect" => stepped!(effects, name, *name).touch(),
        "sheet" => stepped!(sheets, name, *name).touch(),
        "interface" => stepped!(interfaces, name, *name).touch(),
        "cue" => stepped!(cues, name, *name).dirty = true,
        "animator" => {
            docs::load(&mut editor.project, kind, name);
            if !editor.project.animators.iter().any(|doc| doc.is(name)) {
                return Err(missing(kind, name));
            }
            let path = AssetRef::new(name);
            // one the game would refuse to load is not taken
            let after: mge_format::AnimatorDef = of(value.clone(), kind)?;
            after.check().map_err(OpError::invalid)?;
            stepped!(animators, path, path).settle();
        }
        "behavior" => {
            docs::load(&mut editor.project, kind, name);
            if !editor.project.behaviors.iter().any(|doc| doc.is(name)) {
                return Err(missing(kind, name));
            }
            let path = AssetRef::new(name);
            // one that cannot run is not taken
            let after: mge_format::BehaviorDef = of(value.clone(), kind)?;
            after.check().map_err(OpError::invalid)?;
            stepped!(behaviors, path, path).settle();
        }
        "clip" => {
            docs::load(&mut editor.project, kind, name);
            let path = AssetRef::new(name);
            stepped!(clips, path, path).settle();
        }
        "collider" => {
            let path = AssetRef::new(name);
            let doc = stepped!(colliders, path, path);
            doc.settle();
            doc.rewire();
        }
        "lod" => {
            let path = AssetRef::new(name);
            stepped!(lods, path, path).settle();
        }
        "map" | "prefab" => {
            return Err(OpError::invalid(format!(
                "a {kind} is changed with the entity and map tools, not as a whole"
            )));
        }
        "rig" => return Err(OpError::invalid("a rig is only read here")),
        _ => return Err(docs::unknown_kind(kind)),
    }
    Ok(true)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    kind: String,
    name: Option<String>,
    value: Option<Value>,
    map_kind: Option<MapKind>,
    model: Option<String>,
    starter: Option<String>,
    base: Option<String>,
}

pub(super) fn create(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Create = parse(args)?;
    let editor = &mut *ctx.editor;
    let kind = args.kind.as_str();
    let wished = args
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let project = &mut editor.project;
    let made = failed("create it");
    let model = args.model.as_deref().map(AssetRef::new);
    let name = match kind {
        "map" => {
            let index = project.add_map(args.map_kind.unwrap_or_default());
            if let Some(name) = wished
                && let Err(error) = project.rename_map(index, name)
            {
                let _ = project.remove_map(index);
                return Err(made(error));
            }
            project.maps[index].name.clone()
        }
        "prefab" => {
            let index = match args.base.as_deref() {
                Some(base) => {
                    let at = (project.prefabs.iter()).position(|doc| doc.name == base);
                    let at = at.ok_or_else(|| missing("prefab", base))?;
                    project.write_prefab(at).map_err(&made)?;
                    project.add_variant(at).map_err(&made)?
                }
                None => project.add_prefab(Vec::new()).map_err(&made)?,
            };
            if let Some(name) = wished
                && let Err(error) = project.rename_prefab(index, name)
            {
                let _ = project.remove_prefab(index);
                return Err(made(error));
            }
            project.prefabs[index].name.clone()
        }
        "material" => {
            if let Some(name) = wished {
                // the project takes any name, even one that is taken
                if project.materials.iter().any(|doc| doc.name == name) {
                    return Err(OpError::failed(format!(
                        "a material called {name} already exists"
                    )));
                }
                if name.contains(['/', '\\', ':']) || name.starts_with('.') {
                    return Err(OpError::invalid(format!(
                        "{name:?} cannot be the name of a file"
                    )));
                }
            }
            let index = match wished {
                Some(name) => project.add_material_named(name.to_owned(), MaterialDef::default()),
                None => project.add_material(MaterialDef::default()),
            }
            .map_err(&made)?;
            project.materials[index].name.clone()
        }
        "table" => {
            let name = wished.map_or_else(|| project.free_table_name("table"), str::to_owned);
            project
                .add_table_with(&name, TableDef::default())
                .map_err(&made)?;
            name
        }
        "text" => {
            let name = wished.map_or_else(|| project.free_text_name("texts"), str::to_owned);
            project.add_text(&name, Default::default()).map_err(&made)?;
            name
        }
        "cue" => {
            let name = wished.map_or_else(|| project.free_cue_name("cue"), str::to_owned);
            project.add_cue(&name, Vec::new()).map_err(&made)?;
            name
        }
        "effect" => {
            let name = wished.map_or_else(|| project.free_effect_name("effect"), str::to_owned);
            let def = match args.starter.as_deref() {
                Some(starter) => crate::vfx_edit::starter(starter)
                    .ok_or_else(|| OpError::invalid(format!("there is no starter {starter:?}")))?,
                None => Default::default(),
            };
            project.add_effect(&name, def).map_err(&made)?;
            name
        }
        "sheet" => {
            let name = wished.map_or_else(|| project.free_sheet_name("sheet"), str::to_owned);
            project
                .add_sheet(&name, Default::default())
                .map_err(&made)?;
            name
        }
        "interface" => {
            let name =
                wished.map_or_else(|| project.free_interface_name("interface"), str::to_owned);
            project.add_interface(&name).map_err(&made)?;
            name
        }
        "animator" => {
            let index = project.new_animator(model.as_ref()).map_err(&made)?;
            project.animators[index].path.as_str().to_owned()
        }
        "behavior" => {
            let index = project
                .new_behavior(wished.unwrap_or("new"))
                .map_err(&made)?;
            project.behaviors[index].path.as_str().to_owned()
        }
        "clip" => {
            let index = project.new_clip(model.as_ref()).map_err(&made)?;
            project.clips[index].path.as_str().to_owned()
        }
        _ if docs::KINDS.contains(&kind) => {
            return Err(OpError::invalid(format!(
                "a {kind} is not made here, there are: {}",
                MADE.join(", ")
            )));
        }
        _ => return Err(docs::unknown_kind(kind)),
    };
    editor.sync = editor.sync.max(crate::state::Sync::Rebuild);
    if let Some(patch) = &args.value {
        if matches!(kind, "map" | "prefab") {
            return Err(OpError::invalid(format!(
                "the {kind} {name:?} was made, but its content comes from the entity and map tools"
            )));
        }
        docs::load(&mut editor.project, kind, &name);
        let mut value = docs::read(&editor.project, kind, &name)?;
        merge_patch(&mut value, patch);
        if let Err(error) = put(editor, kind, &name, value) {
            // nothing half made stays
            let _ = remove(editor, kind, &name);
            return Err(error);
        }
    }
    Ok(Reply::said(
        format!("created the {kind} {name:?}"),
        json!({"kind": kind, "name": name}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    kind: String,
    #[serde(default)]
    name: String,
    patch: Value,
}

fn update(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Update = parse(args)?;
    let editor = &mut *ctx.editor;
    let (kind, name) = (args.kind.as_str(), args.name.as_str());
    if !args.patch.is_object() {
        return Err(OpError::invalid("the patch is a json object"));
    }
    docs::load(&mut editor.project, kind, name);
    let mut value = docs::read(&editor.project, kind, name)?;
    merge_patch(&mut value, &args.patch);
    let changed = put(editor, kind, name, value)?;
    let text = match changed {
        true => format!("changed the {kind} {name:?}"),
        false => format!("the {kind} {name:?} already is that way"),
    };
    Ok(Reply::said(
        text,
        json!({"kind": kind, "name": name, "changed": changed}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameArgs {
    kind: String,
    name: String,
    to: String,
}

fn rename(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: RenameArgs = parse(args)?;
    let editor = &mut *ctx.editor;
    let (kind, name, to) = (args.kind.as_str(), args.name.as_str(), args.to.trim());
    if to.is_empty() {
        return Err(OpError::invalid("the new name is empty"));
    }
    let project = &mut editor.project;
    let at = |names: Vec<&String>| names.iter().position(|known| *known == name);
    let target = match kind {
        "map" => at(project.maps.iter().map(|doc| &doc.name).collect()).map(RenameTarget::Map),
        "prefab" => {
            at(project.prefabs.iter().map(|doc| &doc.name).collect()).map(RenameTarget::Prefab)
        }
        "material" => {
            at(project.materials.iter().map(|doc| &doc.name).collect()).map(RenameTarget::Material)
        }
        "interface" => at(project.interfaces.iter().map(|doc| &doc.name).collect())
            .map(RenameTarget::Interface),
        "cue" => at(project.cues.iter().map(|doc| &doc.name).collect()).map(RenameTarget::Cue),
        "effect" => {
            at(project.effects.iter().map(|doc| &doc.name).collect()).map(RenameTarget::Effect)
        }
        "sheet" => {
            at(project.sheets.iter().map(|doc| &doc.name).collect()).map(RenameTarget::Sheet)
        }
        "animator" | "behavior" | "clip" | "collider" | "lod" | "rig" => project
            .assets
            .iter()
            .any(|file| file == name)
            .then(|| RenameTarget::File(name.to_owned())),
        "table" => project.table(name).map(RenameTarget::Table),
        "text" => project.text(name).map(RenameTarget::Text),
        "world" => {
            return Err(OpError::invalid(
                "the world is renamed with doc_update, its name is a setting",
            ));
        }
        _ => return Err(docs::unknown_kind(kind)),
    };
    let target = target.ok_or_else(|| missing(kind, name))?;
    let by_path = matches!(target, RenameTarget::File(_));
    let before = docs::names(&editor.project, kind).unwrap_or_default();
    reported(editor, |editor| {
        editor.rename = Some(Rename {
            target,
            text: to.to_owned(),
            fresh: false,
        });
        editor.finish_rename(true);
    })?;
    let mut now = to.to_owned();
    if by_path {
        // the folder and the ending stayed
        let after = docs::names(&editor.project, kind).unwrap_or_default();
        if let Some(path) = after.into_iter().find(|path| !before.contains(path)) {
            now = path;
        } else if let Some((folder, file)) = name.rsplit_once('/') {
            let ending = crate::project::split_file_name(file).1;
            now = format!("{folder}/{to}{ending}");
        }
    }
    Ok(said_renamed(kind, name, &now))
}

fn said_renamed(kind: &str, name: &str, to: &str) -> Reply {
    Reply::said(
        format!("renamed the {kind} {name:?} to {to:?}"),
        json!({"kind": kind, "name": to, "was": name}),
    )
}

/// Deletes a document with its file.
fn remove(editor: &mut Editor, kind: &str, name: &str) -> Result<(), OpError> {
    let project = &editor.project;
    let at = |names: Vec<&String>| names.iter().position(|known| *known == name);
    let doomed = match kind {
        "map" => {
            let index = at(project.maps.iter().map(|doc| &doc.name).collect());
            let index = index.ok_or_else(|| missing(kind, name))?;
            if project.maps.len() < 2 {
                return Err(OpError::failed("a project keeps at least one map"));
            }
            let back = editor.active_map;
            return reported(editor, |editor| {
                editor.switch_map(index);
                editor.delete_map();
                // the map that was open stays the open one
                if back != index {
                    editor.switch_map(if back > index { back - 1 } else { back });
                }
            })
            .map(|_| ());
        }
        "prefab" => at(project.prefabs.iter().map(|doc| &doc.name).collect()).map(Doomed::Prefab),
        "material" => {
            at(project.materials.iter().map(|doc| &doc.name).collect()).map(Doomed::Material)
        }
        "table" => project.table(name).map(Doomed::Table),
        "text" => project.text(name).map(Doomed::Text),
        "interface" => project.interface(name).map(Doomed::Interface),
        "cue" => project.cue(name).map(Doomed::Cue),
        "effect" => project.effect(name).map(Doomed::Effect),
        "sheet" => project.sheet(name).map(Doomed::Sheet),
        "animator" | "behavior" | "clip" | "collider" | "lod" | "rig" => project
            .assets
            .iter()
            .any(|file| file == name)
            .then(|| Doomed::File(name.to_owned())),
        "world" => {
            return Err(OpError::invalid(
                "the world is the project, it is not deleted here",
            ));
        }
        _ => return Err(docs::unknown_kind(kind)),
    };
    let doomed = doomed.ok_or_else(|| missing(kind, name))?;
    reported(editor, |editor| editor.delete_doomed(doomed)).map(|_| ())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delete {
    kind: String,
    name: String,
}

pub(super) fn delete(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Delete = parse(args)?;
    remove(ctx.editor, &args.kind, &args.name)?;
    Ok(Reply::said(
        format!("deleted the {} {:?}", args.kind, args.name),
        json!({"kind": args.kind, "name": args.name}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::{editor, run};

    #[test]
    fn documents_are_made_changed_renamed_and_deleted() {
        let (mut editor, root) = editor("doc_edit");
        for kind in [
            "prefab",
            "material",
            "table",
            "text",
            "cue",
            "effect",
            "sheet",
            "interface",
        ] {
            let made = run(
                &mut editor,
                "doc_create",
                json!({"kind": kind, "name": "first"}),
            );
            let made = made.unwrap_or_else(|error| panic!("{kind}: {}", error.message));
            assert_eq!(made.structured["name"], "first", "{kind}");
            let twice = run(
                &mut editor,
                "doc_create",
                json!({"kind": kind, "name": "first"}),
            );
            assert!(twice.is_err(), "{kind}");

            let moved = run(
                &mut editor,
                "doc_rename",
                json!({"kind": kind, "name": "first", "to": "second"}),
            );
            let moved = moved.unwrap_or_else(|error| panic!("{kind}: {}", error.message));
            assert_eq!(moved.structured["name"], "second", "{kind}");
            let listed = run(&mut editor, "doc_list", json!({"kind": kind}))
                .unwrap()
                .structured;
            // a new project may bring documents of its own
            let names = listed[kind].as_array().unwrap();
            assert!(
                names.contains(&json!("second")) && !names.contains(&json!("first")),
                "{kind}"
            );

            let gone = run(
                &mut editor,
                "doc_delete",
                json!({"kind": kind, "name": "second"}),
            );
            gone.unwrap_or_else(|error| panic!("{kind}: {}", error.message));
            let listed = run(&mut editor, "doc_list", json!({"kind": kind}))
                .unwrap()
                .structured;
            assert!(
                !listed[kind].as_array().unwrap().contains(&json!("second")),
                "{kind}"
            );
            let again = run(
                &mut editor,
                "doc_delete",
                json!({"kind": kind, "name": "second"}),
            );
            assert_eq!(again.err().unwrap().code, OpError::NOT_FOUND, "{kind}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_behavior_tree_is_written_from_outside() {
        let (mut editor, root) = editor("doc_behavior");
        let made = run(
            &mut editor,
            "doc_create",
            json!({"kind": "behavior", "name": "guard"}),
        );
        let name = made.unwrap().structured["name"].clone();
        assert_eq!(name, "assets/ai/guard.behavior.ron");
        let listed = run(&mut editor, "doc_list", json!({"kind": "behavior"})).unwrap();
        assert!(
            listed.structured["behavior"]
                .as_array()
                .unwrap()
                .contains(&name)
        );
        // a name is a name, not a way out of the project
        for name in ["../out", "a/b", ".hidden", "a b"] {
            let made = run(
                &mut editor,
                "doc_create",
                json!({"kind": "behavior", "name": name}),
            );
            assert!(made.is_err(), "{name}");
        }
        assert!(!root.parent().unwrap().join("out.behavior.ron").exists());

        let tree = json!({
            "keys": [{"name": "post", "kind": {"Point": [1.0, 0.0, 2.0]}}],
            "nodes": [
                {"kind": {"Sequence": {"reactive": false}}, "children": [1, 2]},
                {"kind": {"MoveTo": {"key": "post", "reach": 0.5}}, "position": [0.0, 80.0]},
                {"kind": {"Wait": {"seconds": 2.0, "spread": 1.0}}, "position": [180.0, 80.0]},
            ],
        });
        let changed = run(
            &mut editor,
            "doc_update",
            json!({"kind": "behavior", "name": name, "patch": tree}),
        );
        let changed = changed.unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(changed.structured["changed"], true);
        let read = run(
            &mut editor,
            "doc_get",
            json!({"kind": "behavior", "name": name}),
        );
        let read = read.unwrap().structured;
        assert_eq!(read["nodes"][1]["kind"]["MoveTo"]["key"], "post");
        assert_eq!(read["nodes"][0]["children"], json!([1, 2]));

        run(
            &mut editor,
            "doc_open",
            json!({"kind": "behavior", "name": name}),
        )
        .unwrap();
        assert_eq!(editor.workspace, crate::workspace::Workspace::Ai);
        assert_eq!(editor.behavior_doc().unwrap().def.nodes.len(), 3);
        let none = run(
            &mut editor,
            "doc_open",
            json!({"kind": "behavior", "name": "nope"}),
        );
        assert_eq!(none.err().unwrap().code, OpError::NOT_FOUND);

        // a tree that cannot run is refused and nothing changes
        let knot = json!({"nodes": [
            {"kind": {"Sequence": {"reactive": false}}, "children": [1]},
            {"kind": {"Sequence": {"reactive": false}}, "children": [0]},
        ]});
        let wrong = run(
            &mut editor,
            "doc_update",
            json!({"kind": "behavior", "name": name, "patch": knot}),
        );
        assert_eq!(wrong.err().unwrap().code, OpError::INVALID);
        let still = run(
            &mut editor,
            "doc_get",
            json!({"kind": "behavior", "name": name}),
        );
        assert_eq!(still.unwrap().structured, read);

        run(
            &mut editor,
            "doc_delete",
            json!({"kind": "behavior", "name": name}),
        )
        .unwrap();
        let listed = run(&mut editor, "doc_list", json!({"kind": "behavior"})).unwrap();
        assert!(
            !listed.structured["behavior"]
                .as_array()
                .unwrap()
                .contains(&name)
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_patch_changes_a_document_and_wrong_ones_change_nothing() {
        let (mut editor, root) = editor("doc_patch");
        run(
            &mut editor,
            "doc_create",
            json!({"kind": "material", "name": "paint"}),
        )
        .unwrap();
        let before = run(
            &mut editor,
            "doc_get",
            json!({"kind": "material", "name": "paint"}),
        );
        let before = before.unwrap().structured;
        assert_eq!(before["Standard"]["metallic"], 0.0);
        let patch = json!({"Standard": {"metallic": 0.25}});
        let changed = run(
            &mut editor,
            "doc_update",
            json!({"kind": "material", "name": "paint", "patch": patch}),
        )
        .unwrap();
        assert_eq!(changed.structured["changed"], true);
        let after = run(
            &mut editor,
            "doc_get",
            json!({"kind": "material", "name": "paint"}),
        );
        let after = after.unwrap().structured;
        assert_eq!(after["Standard"]["metallic"], 0.25);
        assert_eq!(
            after["Standard"]["base_color"],
            before["Standard"]["base_color"]
        );
        let same = run(
            &mut editor,
            "doc_update",
            json!({"kind": "material", "name": "paint", "patch": patch}),
        )
        .unwrap();
        assert_eq!(same.structured["changed"], false);
        // a material is a step of the project, undo takes it back
        run(&mut editor, "undo", json!({})).unwrap();
        let undone = run(
            &mut editor,
            "doc_get",
            json!({"kind": "material", "name": "paint"}),
        );
        assert_eq!(undone.unwrap().structured, before);

        let wrong = run(
            &mut editor,
            "doc_update",
            json!({"kind": "material", "name": "paint", "patch": {"Standard": {"metallic": "red"}}}),
        );
        assert_eq!(wrong.err().unwrap().code, OpError::INVALID);
        let lists = run(
            &mut editor,
            "doc_update",
            json!({"kind": "world", "patch": {"maps": []}}),
        );
        assert_eq!(lists.err().unwrap().code, OpError::INVALID);
        let world = run(
            &mut editor,
            "doc_update",
            json!({"kind": "world", "patch": {"languages": ["en", "de"]}}),
        );
        assert_eq!(world.unwrap().structured["changed"], true);
        assert_eq!(editor.project.world.languages, ["en", "de"]);
        assert!(editor.project.world_dirty);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn maps_are_made_and_the_last_one_stays() {
        let (mut editor, root) = editor("doc_maps");
        let first = editor.project.maps[0].name.clone();
        let made = run(
            &mut editor,
            "doc_create",
            json!({"kind": "map", "name": "cellar", "map_kind": "D2"}),
        )
        .unwrap();
        assert_eq!(made.structured["name"], "cellar");
        assert_eq!(editor.project.maps[1].def.kind, MapKind::D2);
        run(
            &mut editor,
            "doc_delete",
            json!({"kind": "map", "name": first}),
        )
        .unwrap();
        assert_eq!(editor.project.maps.len(), 1);
        assert_eq!(editor.map().name, "cellar");
        let last = run(
            &mut editor,
            "doc_delete",
            json!({"kind": "map", "name": "cellar"}),
        );
        assert_eq!(last.err().unwrap().code, OpError::FAILED);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_graph_without_an_output_is_refused() {
        let (mut editor, root) = editor("doc_edit_graph");
        // a merge patch swaps the variant by clearing the old one
        let value = json!({"Standard": null, "Graph": {"nodes": [], "links": []}});
        let made = run(
            &mut editor,
            "doc_create",
            json!({"kind": "material", "name": "glow"}),
        );
        made.unwrap();
        let refused = run(
            &mut editor,
            "doc_update",
            json!({"kind": "material", "name": "glow", "patch": value}),
        );
        let error = refused.err().unwrap();
        assert!(error.message.contains("output"), "{}", error.message);
        let fine = json!({"Standard": null, "Graph": {}});
        run(
            &mut editor,
            "doc_update",
            json!({"kind": "material", "name": "glow", "patch": fine}),
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(root);
    }
}
