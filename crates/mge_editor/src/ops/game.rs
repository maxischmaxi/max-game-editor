//! The game of a project: where it lives, its build, running it and what it prints.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    game_config::{self, GameConfig, Output, Stage},
    state::Editor,
};

use super::{Ctx, OpError, OpResult, OpSpec, Outcome, Reply, done, object, parse, patched};

/// Lines of output one answer carries at most.
const LINES: usize = 400;

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: "game_config_get",
        group: "game",
        verb: "config",
        title: "Read the game config",
        description: "Where the game crate of the project lives, its build command, its program and how it is \
                      packaged. Null when no game was set up.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(config_get),
    },
    OpSpec {
        name: "game_config_set",
        group: "game",
        verb: "configure",
        title: "Change the game config",
        description: "Changes the game config with a JSON merge patch on what game_config_get answers, like \
                      {\"folder\": \"../my_game\", \"build\": \"cargo build\", \"program\": \"target/debug/my_game\"}. \
                      It is kept in game.config.ron of the project.",
        input_schema: || {
            object(
                json!({
                    "config": {"type": "object", "description": "Merge patch on the config."},
                    "local": {"type": "boolean", "description": "Keep the folder on this computer only instead of in the project."},
                }),
                &["config"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(config_set),
    },
    OpSpec {
        name: "game_build",
        group: "game",
        verb: "build",
        title: "Build the game",
        description: "Runs the build command of the game and waits for it. The answer has the end of what it \
                      printed, game_output has all of it.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: false,
        destructive: false,
        run: build,
    },
    OpSpec {
        name: "game_refresh_schema",
        group: "game",
        verb: "refresh",
        title: "Read the game's components",
        description: "Builds the game and asks it for its components, table rows and input actions, so the \
                      editor knows them. Needed after the game's types changed.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: false,
        destructive: false,
        run: refresh,
    },
    OpSpec {
        name: "game_run",
        group: "game",
        verb: "run",
        title: "Start the game",
        description: "Saves the project, builds the game and starts it on the open map. Answers once the game \
                      runs, it keeps running until game_stop or until it is closed. With `hot_patch` on in \
                      the game config its `hot_command` builds and runs the game and patches changed code \
                      into it, game_output shows how that goes.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: false,
        destructive: false,
        run,
    },
    OpSpec {
        name: "game_stop",
        group: "game",
        verb: "stop",
        title: "Stop the game",
        description: "Ends the game, or the command of the game that is running.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: false,
        destructive: false,
        run: stop,
    },
    OpSpec {
        name: "game_output",
        group: "game",
        verb: "output",
        title: "Read what the game printed",
        description: "The lines of the last command of the game: its build or the game itself. The numbers \
                      start again with every command. `stderr` says which stream a line came on, cargo and \
                      the log of a game write there without it being an error.",
        input_schema: || {
            object(
                json!({
                    "since": {"type": "integer", "description": "Only lines from this number on, the `next` of an earlier answer."},
                    "limit": {"type": "integer", "description": "How many lines at most, the newest win. Default and most 400."},
                    "errors": {"type": "boolean", "description": "Only lines of the error stream, stderr."},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(output),
    },
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

/// Where the log stands, to read later what was said since.
pub(super) fn log_mark(editor: &mut Editor) -> usize {
    editor.collect_status();
    editor.messages_gone + editor.messages.len()
}

/// What the log got since `mark`, and whether an error is among it.
pub(super) fn logged(editor: &mut Editor, mark: usize) -> (String, bool) {
    editor.collect_status();
    let skip = mark.saturating_sub(editor.messages_gone);
    let new: Vec<_> = editor.messages.iter().skip(skip).collect();
    let error = new.iter().any(|message| message.error);
    let text: Vec<&str> = new.iter().map(|message| message.text.as_str()).collect();
    (text.join("\n"), error)
}

fn config_value(editor: &Editor) -> Value {
    let root = &editor.project.root;
    match game_config::of(root) {
        Some(config) => json!({
            "config": config,
            "folder_is_local": game_config::folder_is_local(root),
        }),
        None => json!({"config": null, "folder_is_local": false}),
    }
}

fn config_get(ctx: &mut Ctx, args: Value) -> OpResult {
    let Nothing {} = parse(args)?;
    let about = config_value(ctx.editor);
    match about["config"].is_null() {
        true => Ok(Reply::said(
            "no game was set up, game_config_set does that",
            about,
        )),
        false => Ok(Reply::data(about)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigSet {
    config: Value,
    local: Option<bool>,
}

fn config_set(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: ConfigSet = parse(args)?;
    let root = ctx.editor.project.root.clone();
    let before = game_config::of(&root);
    let base = before.clone().unwrap_or_default();
    let mut config: GameConfig = patched(&base, &args.config, "config")?;
    if config.folder.is_relative() && !config.folder.as_os_str().is_empty() {
        config.folder = root.join(&config.folder);
    }
    if !config.folder.as_os_str().is_empty() && !config.folder.is_dir() {
        return Err(OpError::invalid(format!(
            "the folder {} does not exist",
            config.folder.display()
        )));
    }
    // a fresh config takes what the crate says about itself
    if before.is_none() && !config.folder.as_os_str().is_empty() {
        if config.program.trim().is_empty()
            && let Some(program) = game_config::detect(&config.folder)
        {
            config.program = program;
        }
        if args.config.get("package").is_none()
            && let Some(package) = game_config::BuildConfig::of_crate(&config.folder)
        {
            config.package = package;
        }
    }
    let local = args
        .local
        .unwrap_or_else(|| game_config::folder_is_local(&root));
    game_config::remember_folder(&root, config, local)
        .map_err(|error| OpError::failed(format!("could not write the game config: {error}")))?;
    Ok(Reply::data(config_value(ctx.editor)))
}

/// The config of a game whose folder is known.
fn config(editor: &Editor) -> Result<GameConfig, OpError> {
    game_config::of(&editor.project.root)
        .filter(|config| !config.folder.as_os_str().is_empty())
        .ok_or_else(|| {
            OpError::failed(
                "no game was set up: game_config_set sets its folder, build command and program",
            )
        })
}

fn no_commands() -> OpError {
    OpError::failed("commands of the game cannot be run here")
}

/// Whether a command of the game runs, an error where none can.
fn running(ctx: &mut Ctx) -> Result<bool, OpError> {
    match ctx.world.get_resource::<Output>() {
        Some(output) => Ok(output.running()),
        None => Err(no_commands()),
    }
}

fn free(ctx: &mut Ctx) -> Result<(), OpError> {
    match running(ctx)? {
        true => Err(OpError::failed(
            "a command of the game is still running, game_stop ends it",
        )),
        false => Ok(()),
    }
}

/// The end of what the command printed.
fn tail(output: &Output, count: usize) -> Vec<String> {
    let skip = output.lines.len().saturating_sub(count);
    output
        .lines
        .iter()
        .skip(skip)
        .map(|line| line.text.clone())
        .collect()
}

/// The answer for a command that ended: what the log said and the end of the output.
fn ended(ctx: &mut Ctx, mark: usize) -> OpResult {
    let (said, error) = logged(ctx.editor, mark);
    let Some(output) = ctx.world.get_resource::<Output>() else {
        return Err(no_commands());
    };
    let lines = tail(output, 40);
    let failure = output.last.as_ref().and_then(|last| {
        last.failure
            .clone()
            .map(|failure| (last.label.clone(), failure, last.stopped))
    });
    if let Some((label, failure, stopped)) = failure {
        let what = match stopped {
            true => format!("{} was stopped", label.to_lowercase()),
            false => format!("{} failed: {failure}", label.to_lowercase()),
        };
        return Err(OpError::failed(format!("{what}\n{}", lines.join("\n"))));
    }
    if error {
        return Err(OpError::failed(said));
    }
    Ok(Reply::said(
        format!("{said}\n{}", lines.join("\n")).trim().to_owned(),
        json!({"said": said, "output": lines}),
    ))
}

fn build(ctx: &mut Ctx, args: Value) -> Outcome {
    let begun = (|| {
        let Nothing {} = parse(args)?;
        let config = config(ctx.editor)?;
        if config.build.trim().is_empty() {
            return Err(OpError::failed(
                "the game has no build command, game_config_set sets one",
            ));
        }
        free(ctx)?;
        let mark = log_mark(ctx.editor);
        let mut output = ctx.world.resource_mut::<Output>();
        if !output.start(game_config::BUILD, &config.folder, &config.build, &[]) {
            return Err(OpError::failed("the build could not be started"));
        }
        Ok(mark)
    })();
    let mark = match begun {
        Ok(mark) => mark,
        Err(error) => return Outcome::Done(Err(error)),
    };
    Outcome::Pending(Box::new(move |ctx| match running(ctx) {
        Ok(true) => None,
        Ok(false) => Some(ended(ctx, mark)),
        Err(error) => Some(Err(error)),
    }))
}

/// Whether the row of commands the game menu started is through.
fn settled(ctx: &mut Ctx) -> Result<bool, OpError> {
    let busy = ctx
        .world
        .get_resource::<Stage>()
        .ok_or_else(no_commands)?
        .busy();
    Ok(!busy && !running(ctx)?)
}

fn refresh(ctx: &mut Ctx, args: Value) -> Outcome {
    let begun = (|| {
        let Nothing {} = parse(args)?;
        let config = config(ctx.editor)?;
        if config.program.trim().is_empty() {
            return Err(OpError::failed(
                "the game has no program, game_config_set sets one",
            ));
        }
        free(ctx)?;
        let mark = log_mark(ctx.editor);
        ctx.editor.refresh_requested = true;
        Ok(mark)
    })();
    let mark = match begun {
        Ok(mark) => mark,
        Err(error) => return Outcome::Done(Err(error)),
    };
    Outcome::Pending(Box::new(move |ctx| {
        if ctx.editor.refresh_requested {
            return None;
        }
        match settled(ctx) {
            Ok(false) => return None,
            Ok(true) => {}
            Err(error) => return Some(Err(error)),
        }
        let result = ended(ctx, mark);
        Some(result.map(|mut reply| {
            let schema = ctx.editor.project.schema.as_ref();
            reply.structured["components"] =
                json!(schema.map_or(0, |schema| schema.components.len()));
            reply.structured["rows"] = json!(schema.map_or(0, |schema| schema.rows.len()));
            reply.structured["actions"] = json!(schema.map_or(0, |schema| schema.actions.len()));
            reply
        }))
    }))
}

fn run(ctx: &mut Ctx, args: Value) -> Outcome {
    let begun = (|| {
        let Nothing {} = parse(args)?;
        let config = config(ctx.editor)?;
        if config.hot().is_none() && config.program.trim().is_empty() {
            return Err(OpError::failed(
                "the game has no program, game_config_set sets one",
            ));
        }
        free(ctx)?;
        let mark = log_mark(ctx.editor);
        ctx.editor.play_requested = true;
        Ok(mark)
    })();
    let mark = match begun {
        Ok(mark) => mark,
        Err(error) => return Outcome::Done(Err(error)),
    };
    Outcome::Pending(Box::new(move |ctx| {
        if ctx.editor.play_requested {
            return None;
        }
        let Some(stage) = ctx.world.get_resource::<Stage>() else {
            return Some(Err(no_commands()));
        };
        if stage.plays() {
            let (said, _) = logged(ctx.editor, mark);
            let map = ctx.editor.map().name.clone();
            return Some(Ok(Reply::said(said, json!({"running": true, "map": map}))));
        }
        match settled(ctx) {
            Ok(false) => None,
            // the row ended before the game ran
            Ok(true) => Some(match ended(ctx, mark) {
                Ok(reply) => Err(OpError::failed(format!(
                    "the game did not start\n{}",
                    reply.text
                ))),
                Err(error) => Err(error),
            }),
            Err(error) => Some(Err(error)),
        }
    }))
}

fn stop(ctx: &mut Ctx, args: Value) -> Outcome {
    let begun = (|| {
        let Nothing {} = parse(args)?;
        running(ctx)
    })();
    match begun {
        Err(error) => return Outcome::Done(Err(error)),
        Ok(false) => {
            return Outcome::Done(Ok(Reply::said(
                "nothing of the game runs",
                json!({"stopped": false}),
            )));
        }
        Ok(true) => {}
    }
    // the row of commands ends with it, a start that still builds as well
    ctx.editor.stop_requested = true;
    ctx.world.resource_mut::<Output>().stop();
    Outcome::Pending(Box::new(|ctx| match running(ctx) {
        Ok(true) => None,
        Ok(false) => Some(Ok(Reply::said("stopped", json!({"stopped": true})))),
        Err(error) => Some(Err(error)),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputArgs {
    #[serde(default)]
    since: usize,
    limit: Option<usize>,
    errors: Option<bool>,
}

fn output(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: OutputArgs = parse(args)?;
    let Some(output) = ctx.world.get_resource::<Output>() else {
        return Err(no_commands());
    };
    let limit = args.limit.unwrap_or(LINES).min(LINES);
    // numbers count every line of the command, also those dropped since
    let wanted: Vec<_> = (output.lines.iter().enumerate())
        .map(|(at, line)| (at + output.dropped, line))
        .skip(args.since.saturating_sub(output.dropped))
        .filter(|(_, line)| args.errors != Some(true) || line.error)
        .collect();
    let skipped = wanted.len().saturating_sub(limit);
    let lines: Vec<Value> = (wanted.iter().skip(skipped))
        .map(|(number, line)| json!({"number": number, "text": line.text.clone(), "stderr": line.error}))
        .collect();
    let text: Vec<String> = wanted
        .iter()
        .skip(skipped)
        .map(|(_, line)| line.text.clone())
        .collect();
    let about = json!({
        "command": output.title,
        "running": output.running(),
        "lines": lines,
        "skipped": skipped,
        "next": output.dropped + output.lines.len(),
    });
    let text = match text.is_empty() {
        true => "no lines".to_owned(),
        false => super::capped(text.join("\n")),
    };
    Ok(Reply::said(text, about))
}

/// The folder of a project the tests may use as its game.
#[cfg(test)]
fn folder_of(root: &std::path::Path) -> std::path::PathBuf {
    root.to_owned()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{headless::Session, ops::tests::editor};

    fn call(session: &mut Session, op: &str, args: Value) -> OpResult {
        session
            .call(op, args, Some(Duration::from_secs(60)))
            .expect("the operation ended in time")
    }

    #[test]
    fn the_build_of_a_game_is_run_and_read() {
        let (editor, root) = editor("game_build");
        let mut session = Session::new(editor);

        let none = call(&mut session, "game_config_get", json!({})).unwrap();
        assert!(none.structured["config"].is_null());
        let early = call(&mut session, "game_build", json!({}));
        assert_eq!(early.err().unwrap().code, OpError::FAILED);

        let config = json!({"folder": folder_of(&root), "build": "echo built it"});
        let set = call(&mut session, "game_config_set", json!({"config": config})).unwrap();
        assert_eq!(set.structured["config"]["build"], "echo built it");
        assert!(root.join(game_config::FILE).is_file());

        let built = call(&mut session, "game_build", json!({})).unwrap();
        assert_eq!(built.structured["output"], json!(["built it"]));
        let lines = call(&mut session, "game_output", json!({}))
            .unwrap()
            .structured;
        assert_eq!(lines["lines"][0]["text"], "built it");
        assert_eq!(lines["lines"][0]["stderr"], false);
        assert_eq!(lines["running"], false);
        assert_eq!(lines["next"], 1);

        let patch = json!({"config": {"build": "false"}});
        call(&mut session, "game_config_set", patch).unwrap();
        let failed = call(&mut session, "game_build", json!({})).err().unwrap();
        assert!(
            failed.message.starts_with("building failed"),
            "{}",
            failed.message
        );

        // without a program neither the components nor the game
        let refresh = call(&mut session, "game_refresh_schema", json!({}));
        assert_eq!(refresh.err().unwrap().code, OpError::FAILED);
        let run = call(&mut session, "game_run", json!({}));
        assert_eq!(run.err().unwrap().code, OpError::FAILED);
        let idle = call(&mut session, "game_stop", json!({})).unwrap();
        assert_eq!(idle.structured["stopped"], false);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_game_is_started_and_stopped() {
        use std::os::unix::fs::PermissionsExt;

        let (editor, root) = editor("game_run");
        let mut session = Session::new(editor);
        // a game that tells its components when asked and runs on otherwise
        let program = root.join("game.sh");
        let script = "#!/bin/sh\nif [ -n \"$MGE_SCHEMA\" ]; then echo '(components: [(name: \"Coin\")])' > \"$MGE_SCHEMA\"; exit 0; fi\necho \"on $MGE_MAP\"\nexec sleep 600\n";
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let config = json!({"folder": folder_of(&root), "build": "", "program": "game.sh"});
        call(&mut session, "game_config_set", json!({"config": config})).unwrap();

        let found = call(&mut session, "game_refresh_schema", json!({})).unwrap();
        assert_eq!(found.structured["components"], 1, "{}", found.text);

        let started = call(&mut session, "game_run", json!({})).unwrap();
        assert_eq!(started.structured["running"], true);
        let twice = call(&mut session, "game_run", json!({}));
        assert_eq!(twice.err().unwrap().code, OpError::FAILED);
        let stopped = call(&mut session, "game_stop", json!({})).unwrap();
        assert_eq!(stopped.structured["stopped"], true);
        let lines = call(&mut session, "game_output", json!({}))
            .unwrap()
            .structured;
        assert_eq!(lines["running"], false);

        // with hot patching its command is the game, neither build nor program are asked for
        let hot =
            json!({"program": "", "build": "false", "hot_patch": true, "hot_command": "./game.sh"});
        call(&mut session, "game_config_set", json!({"config": hot})).unwrap();
        let started = call(&mut session, "game_run", json!({})).unwrap();
        assert_eq!(started.structured["running"], true);
        assert!(started.text.contains("patched in"), "{}", started.text);
        let lines = call(&mut session, "game_output", json!({}))
            .unwrap()
            .structured;
        assert_eq!(lines["command"], "./game.sh");
        let stopped = call(&mut session, "game_stop", json!({})).unwrap();
        assert_eq!(stopped.structured["stopped"], true);
        let _ = std::fs::remove_dir_all(root);
    }
}
