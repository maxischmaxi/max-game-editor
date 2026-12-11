//! Making projects and getting back unsaved work.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Ctx, OpError, OpResult, OpSpec, Outcome, Reply, object, parse};
use crate::templates::{self, Template};

/// The one operation that runs without a project.
pub const CREATE: &str = "project_create";

/// Opens another project. A server without a window does it itself.
pub const SWITCH: &str = "project_switch";

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: CREATE,
        group: "project",
        verb: "create",
        title: "Create a project",
        description: "Writes a new project from a template into a folder that is missing or \
                  empty. Templates: blank_3d, blank_2d, primitives_3d, sample_2d, \
                  terrain_island, physics_playground, greybox, top_down_2d, incremental, multiplayer. \
                  With `game` a crate for the game is written next to it. The project is \
                  not opened: name it as the project of the next call.",
        input_schema: || {
            object(
                json!({
                    "path": {"type": "string", "description": "Folder of the new project, its name is the name of the project."},
                    "template": {"type": "string", "description": "blank_3d unless given."},
                    "game": {"type": "boolean", "description": "Also write a crate for the game."},
                    "title": {"type": "string", "description": "Title of the game, the name of the folder unless given."},
                }),
                &["path"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: |_: &mut Ctx, args| Outcome::Done(create(args)),
    },
    OpSpec {
        name: SWITCH,
        group: "project",
        verb: "switch",
        title: "Open another project",
        description: "Saves and closes the project that is open and opens the one in a folder. \
                  The tools work on that one from then on.",
        input_schema: || {
            object(
                json!({"path": {"type": "string", "description": "Folder of the project."}}),
                &["path"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: |_: &mut Ctx, args| {
            Outcome::Done(switch_target(args).and_then(|_| Err(crate::mcp::only_a_server(SWITCH))))
        },
    },
    OpSpec {
        name: "recovery",
        group: "project",
        verb: "recover",
        title: "Recover unsaved work",
        description: "Lists the documents an editor of this project left unsaved when it \
                  crashed or was killed, takes them back or throws the copy away. Recovered \
                  documents stay unsaved until save. `action` is list (the default), restore \
                  or discard, `index` picks a copy of the list, 0 is the newest.",
        input_schema: || {
            object(
                json!({
                    "action": {"type": "string", "enum": ["list", "restore", "discard"]},
                    "index": {"type": "integer", "minimum": 0},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: |ctx: &mut Ctx, args| Outcome::Done(recovery(ctx, args)),
    },
    OpSpec {
        name: "outside_changes",
        group: "project",
        verb: "outside",
        title: "Documents changed outside",
        description: "Lists the documents that something else (git, an agent, another editor) \
                  wrote while the editor held unsaved changes of them. A save leaves them out \
                  until one side is chosen: `take` reads the file, `keep` writes what the \
                  editor holds over it on the next save. Documents without unsaved changes \
                  are read again by themselves.",
        input_schema: || {
            object(
                json!({
                    "action": {"type": "string", "enum": ["list", "take", "keep"]},
                    "path": {"type": "string", "description": "file of the document, from the project folder"},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: |ctx: &mut Ctx, args| Outcome::Done(outside(ctx, args)),
    },
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Outside {
    action: Option<String>,
    path: Option<String>,
}

fn outside(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Outside = parse(args)?;
    let editor = &mut *ctx.editor;
    editor.project.check_disk();
    let action = args.action.as_deref().unwrap_or("list");
    if action == "list" {
        let list: Vec<Value> = (editor.project.outside.iter())
            .map(|(kind, path)| json!({"kind": kind.label(), "path": path}))
            .collect();
        let text = match list.len() {
            0 => "nothing changed outside".to_owned(),
            count => format!("{count} document(s) changed outside and here"),
        };
        return Ok(Reply::said(text, json!({"documents": list})));
    }
    let take = match action {
        "take" => true,
        "keep" => false,
        other => {
            return Err(OpError::invalid(format!(
                "action is list, take or keep, not {other:?}"
            )));
        }
    };
    let Some(path) = args.path else {
        return Err(OpError::invalid("name the document with path"));
    };
    editor
        .project
        .settle_outside(&path, take)
        .map_err(|error| OpError::invalid(error.to_string()))?;
    editor.settle_outside_done(take);
    let text = match take {
        true => format!("read {path} again"),
        false => format!("{path} is written over on the next save"),
    };
    Ok(Reply::said(text, Value::Null))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recover {
    action: Option<String>,
    #[serde(default)]
    index: usize,
}

fn recovery(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Recover = parse(args)?;
    let found = crate::recovery::find(&ctx.editor.project.root);
    let list = |found: &[crate::recovery::Found]| -> Value {
        found
            .iter()
            .map(|found| {
                json!({
                    "written": found.manifest.written,
                    "documents": found.manifest.entries.iter().zip(&found.newer)
                        .map(|(entry, newer)| json!({
                            "kind": entry.kind.label(),
                            "path": entry.path,
                            "file_changed_since": newer,
                        }))
                        .collect::<Vec<_>>(),
                })
            })
            .collect()
    };
    let action = args.action.as_deref().unwrap_or("list");
    if action == "list" {
        let text = match found.len() {
            0 => "nothing to recover".to_owned(),
            count => format!("{count} copy(s) of unsaved work"),
        };
        return Ok(Reply::said(text, json!({"copies": list(&found)})));
    }
    let Some(chosen) = found.get(args.index) else {
        return Err(OpError::invalid(format!(
            "there is no copy {}, there are {}",
            args.index,
            found.len()
        )));
    };
    let editor = &mut *ctx.editor;
    editor
        .recovered
        .retain(|other| other.folder != chosen.folder);
    match action {
        "restore" => {
            let failed = chosen.restore(&mut editor.project);
            editor.after_recover(&failed);
            if let Some(mut recovery) = ctx.world.get_resource_mut::<crate::recovery::Recovery>() {
                recovery.write_now(&mut editor.project);
            }
            chosen.discard();
            let text = match failed.is_empty() {
                true => format!(
                    "recovered {} document(s), they are unsaved",
                    chosen.manifest.entries.len()
                ),
                false => format!("recovered with errors: {}", failed.join(", ")),
            };
            Ok(Reply::said(text, json!({"failed": failed})))
        }
        "discard" => {
            chosen.discard();
            Ok(Reply::said("threw the copy away", Value::Null))
        }
        other => Err(OpError::invalid(format!(
            "action is list, restore or discard, not {other:?}"
        ))),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Switch {
    path: PathBuf,
}

/// The folder a call of project_switch names.
pub fn switch_target(args: Value) -> Result<PathBuf, OpError> {
    let args: Switch = parse(args)?;
    std::path::absolute(&args.path)
        .map_err(|error| OpError::invalid(format!("{}: {error}", args.path.display())))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    path: PathBuf,
    template: Option<String>,
    #[serde(default)]
    game: bool,
    title: Option<String>,
}

/// Needs no editor, so a command line without a project can run it.
pub fn create(args: Value) -> OpResult {
    let args: Create = parse(args)?;
    let slug = args.template.as_deref().unwrap_or("blank_3d");
    let Some(template) = Template::ALL
        .into_iter()
        .find(|template| template.slug() == slug)
    else {
        let known: Vec<&str> = Template::ALL
            .iter()
            .map(|template| template.slug())
            .collect();
        return Err(OpError::invalid(format!(
            "there is no template {slug:?}, there are: {}",
            known.join(", ")
        )));
    };
    let root = std::path::absolute(&args.path)
        .map_err(|error| OpError::invalid(format!("{}: {error}", args.path.display())))?;
    templates::check(&root).map_err(OpError::invalid)?;
    templates::create(template, &root)
        .map_err(|error| OpError::failed(format!("could not create the project: {error}")))?;
    let mut text = format!("created the project {} from {slug}", root.display());
    let mut game = Value::Null;
    if args.game {
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        let title = args.title.as_deref().unwrap_or(&name);
        templates::add_game(template, &root, title).map_err(|error| {
            OpError::failed(format!("{text}, but not the crate of its game: {error}"))
        })?;
        let folder = crate::game_crate::folder(&root);
        text.push_str(&format!(", its game is in {}", folder.display()));
        game = json!(folder);
    }
    Ok(Reply::said(
        text,
        json!({"project": root, "template": slug, "game": game}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_is_created_once() {
        let root = std::env::temp_dir().join(format!("mge_ops_created_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let reply = create(json!({"path": root, "template": "blank_2d"})).unwrap();
        assert_eq!(reply.structured["template"], "blank_2d");
        assert!(crate::project::Project::is_project(&root));

        let again = create(json!({"path": root}));
        assert_eq!(again.err().unwrap().code, OpError::INVALID);
        let unknown = create(json!({"path": root.with_extension("other"), "template": "nope"}));
        assert_eq!(unknown.err().unwrap().code, OpError::INVALID);
        assert!(!root.with_extension("other").exists());
        let _ = std::fs::remove_dir_all(root);
    }
}
