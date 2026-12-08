//! What the editor has open, without changing anything.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Ctx, Mode, OpError, OpResult, OpSpec, Reply, done, label, object, parse, resolve};

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: "editor_state",
        group: "state",
        verb: "editor",
        title: "Editor state",
        description: "What is open right now: project, document, workspace, selection, \
                      whether there are unsaved changes and whether undo has steps.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(editor_state),
    },
    OpSpec {
        name: "project_info",
        group: "state",
        verb: "project",
        title: "Project overview",
        description: "The world of the project and how many documents of each kind it has. \
                      Use doc_list for their names.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(project_info),
    },
    OpSpec {
        name: "messages",
        group: "state",
        verb: "messages",
        title: "Message log",
        description: "The messages and errors the editor logged, the newest 200 are kept. \
                      Pass the `next` of the last answer as `since` to read only what is new.",
        input_schema: || {
            object(
                json!({
                    "since": {"type": "integer", "minimum": 0, "description": "Skip this many messages."},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(messages),
    },
    OpSpec {
        name: "schema_components",
        group: "schema",
        verb: "components",
        title: "Components of the game",
        description: "The components, table rows and input actions the game of this project \
                      declares, as its last build wrote them. Empty until the game was built.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(schema_components),
    },
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

fn editor_state(ctx: &mut Ctx, args: Value) -> OpResult {
    let Nothing {} = parse(args)?;
    let editor = &*ctx.editor;
    let addr = resolve(editor, None)?;
    let map = editor.map();
    Ok(Reply::data(json!({
        "mode": match ctx.mode {
            Mode::Live => "live",
            Mode::Headless => "headless",
        },
        "project": editor.project.root,
        "world": editor.project.world.name,
        "doc": label(editor, addr),
        "kind": map.def.kind,
        "entities": map.def.entities.len(),
        "workspace": format!("{:?}", editor.workspace).to_lowercase(),
        "selection": editor.selection,
        "picked": editor.picked,
        "unsaved": editor.project.is_dirty(),
        "saving": editor.project.saving(),
        "can_undo": map.history.can_undo() || editor.project_history.undo_stamp().is_some(),
        "can_redo": map.history.can_redo() || editor.project_history.redo_stamp().is_some(),
        "status": editor.status,
        "messages": editor.messages_gone + editor.messages.len(),
    })))
}

fn project_info(ctx: &mut Ctx, args: Value) -> OpResult {
    let Nothing {} = parse(args)?;
    let project = &ctx.editor.project;
    let mut counts = serde_json::Map::new();
    for kind in super::docs::KINDS {
        if let Some(names) = super::docs::names(project, kind) {
            counts.insert((*kind).to_owned(), json!(names.len()));
        }
    }
    Ok(Reply::data(json!({
        "root": project.root,
        "world_file": project.world_file,
        "world": project.world.name,
        "documents": counts,
        "assets": project.assets.len(),
        "game_schema": project.schema.is_some(),
        "game": crate::game_config::of(&project.root).map(|game| json!({
            "folder": game.folder,
            "program": game.program,
        })),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Messages {
    #[serde(default)]
    since: usize,
}

fn messages(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Messages = parse(args)?;
    // a status that was not logged yet belongs to the log
    ctx.editor.collect_status();
    let all = &ctx.editor.messages;
    // the log drops its oldest entries, the numbers go on
    let gone = ctx.editor.messages_gone;
    let skip = args.since.saturating_sub(gone);
    let new: Vec<Value> = all
        .iter()
        .skip(skip)
        .map(|message| json!({"text": message.text, "error": message.error}))
        .collect();
    let text = if new.is_empty() {
        "no new messages".to_owned()
    } else {
        all.iter()
            .skip(skip)
            .map(|message| match message.error {
                true => format!("error: {}", message.text),
                false => message.text.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    Ok(Reply::said(
        super::capped(text),
        json!({"messages": new, "next": gone + all.len()}),
    ))
}

fn schema_components(ctx: &mut Ctx, args: Value) -> OpResult {
    let Nothing {} = parse(args)?;
    let Some(schema) = &ctx.editor.project.schema else {
        return Ok(Reply::said(
            "the game of this project was not built yet, so it declares nothing",
            json!({"components": [], "rows": [], "actions": []}),
        ));
    };
    let value = serde_json::to_value(schema).map_err(|error| OpError::failed(error.to_string()))?;
    Ok(Reply::data(value))
}
