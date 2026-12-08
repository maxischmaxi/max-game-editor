//! Making projects.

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
];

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
