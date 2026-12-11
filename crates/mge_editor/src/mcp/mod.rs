//! `mge_editor mcp`: the editor as a model context protocol server on stdin and stdout.

pub mod bridge;
pub mod discovery;
mod extras;
pub mod handler;
pub mod server;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock, mpsc},
    time::Duration,
};

use bevy::{
    prelude::*,
    winit::{EventLoopProxyWrapper, WinitUserEvent},
};
use serde_json::json;

use self::{
    discovery::Instance,
    handler::{Control, Handler, Toolset},
};
use crate::{
    cli,
    headless::Session,
    ops::{self, Mode, OpError, OpResult, Reply},
    state::Editor,
};

const HELP: &str = "\
mge_editor mcp [--project <folder>] [--headless] [--instance <pid>] [--tools <groups>]

Serves the operations of the editor as tools of the model context protocol on stdin and
stdout. The project is the one named, or the one the current folder is in. When an editor
has it open and its server is on (Settings > Agents), the tools work in that editor.
Otherwise the project is opened without a window. Without a project the tools
project_create and project_switch still work.

  --project <folder>   the project to open
  --headless           open the project here even when an editor has it open
  --instance <pid>     the editor to use when several have the project open
  --tools <groups>     the tools to list: all (default), core, or groups like core,terrain;
                       the others are still there through ops_list and ops_call";

/// How long a save may take when the project is closed.
const SAVE: Duration = Duration::from_secs(120);

#[derive(Default)]
struct Options {
    project: Option<PathBuf>,
    headless: bool,
    instance: Option<u32>,
    tools: Toolset,
}

fn options(words: &[String]) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut words = words.iter().map(String::as_str);
    while let Some(word) = words.next() {
        let (flag, inline) = match word.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (word, None),
        };
        match flag {
            "--help" | "-h" => return Ok(None),
            "--project" => {
                let folder = inline
                    .or_else(|| words.next())
                    .ok_or("--project needs a folder")?;
                options.project = Some(PathBuf::from(folder));
            }
            "--instance" => {
                let pid = inline
                    .or_else(|| words.next())
                    .ok_or("--instance needs a process id")?;
                let pid = pid
                    .parse()
                    .map_err(|_| format!("--instance {pid:?} is no process id"))?;
                options.instance = Some(pid);
            }
            "--headless" => options.headless = true,
            "--tools" => {
                let groups = inline
                    .or_else(|| words.next())
                    .ok_or("--tools needs groups, e.g. core")?;
                options.tools = Toolset::parse(groups)?;
            }
            _ => return Err(format!("mcp has no {word:?}\n\n{HELP}")),
        }
    }
    Ok(Some(options))
}

/// Why a project is not opened here.
pub enum Docked {
    /// An editor serves it.
    To(Instance),
    /// An editor has it open and does not let clients in.
    Closed(String),
}

/// The editor that has `root` open, when there is one to use in place of opening it here.
pub fn dock(root: &Path, wanted: Option<u32>) -> Option<Docked> {
    let mut open = discovery::on(root);
    if let Some(pid) = wanted {
        open.retain(|instance| instance.pid == pid);
        if open.is_empty() {
            return Some(Docked::Closed(format!(
                "no editor with the process id {pid} has the project open"
            )));
        }
    }
    // a window before a session without one, those end with their client
    open.sort_by_key(|instance| (!instance.serves(), instance.headless));
    let first = open.into_iter().next()?;
    if first.serves() {
        return Some(Docked::To(first));
    }
    Some(Docked::Closed(
        "an editor has the project open and its server is off, switch it on in \
         Settings > Agents, or pass --headless to open the project a second time"
            .to_owned(),
    ))
}

/// Tells other processes what this one has open.
fn announce(root: Option<&Path>, running: Option<&server::Running>) {
    let Some(root) = root else {
        discovery::remove_own();
        return;
    };
    let mut instance = Instance::here(root, true);
    if let Some(running) = running {
        instance.pipe_port = running.pipe_port;
        instance.http_url = running.http_url();
        instance.token = running.token.clone();
    }
    if let Err(error) = discovery::write(&instance) {
        eprintln!("warning: other programs will not find this session: {error}");
    }
}

/// Runs the server until the client closes stdin, and answers with the exit code.
pub fn run(words: &[String]) -> i32 {
    let options = match options(words) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{HELP}");
            return 0;
        }
        Err(error) => {
            eprintln!("error: {error}");
            return cli::USAGE;
        }
    };
    let root = options.project.or_else(cli::nearest_project);
    if let (Some(root), false) = (&root, options.headless) {
        match dock(root, options.instance) {
            Some(Docked::To(instance)) => return bridge::relay(&instance, &options.tools),
            Some(Docked::Closed(why)) => {
                eprintln!("error: {why}");
                return cli::NO_PROJECT;
            }
            None => {}
        }
    }
    let mut session = match root.as_deref().map(Session::open) {
        Some(Ok(session)) => Some(session),
        Some(Err(error)) => {
            eprintln!("error: {error}");
            return cli::NO_PROJECT;
        }
        None => None,
    };
    let sender = Arc::new(RwLock::new(session.as_ref().map(Session::sender)));
    let (control, controls) = mpsc::channel();
    let handler = Handler::headless(sender.clone(), control.clone());
    // commands and other clients of this project come in here
    let running = match server::start(handler.clone(), discovery::token(), None) {
        Ok(running) => Some(running),
        Err(error) => {
            eprintln!("warning: other programs cannot use this session: {error}");
            None
        }
    };
    let open = |session: &Option<Session>| {
        session
            .as_ref()
            .map(|session| session.editor().project.root.clone())
    };
    announce(open(&session).as_deref(), running.as_ref());
    let listed = handler.with_tools(options.tools);
    server::runtime().spawn(async move {
        use rmcp::ServiceExt;
        match listed.serve(rmcp::transport::stdio()).await {
            Ok(service) => {
                let _ = service.waiting().await;
            }
            // stdout belongs to the protocol
            Err(error) => eprintln!("error: the client did not get through: {error}"),
        }
        let _ = control.send(Control::Quit);
    });
    let mut retiring = None;
    loop {
        let next = match &mut session {
            Some(session) => {
                session.step();
                controls.try_recv().ok()
            }
            None => controls.recv().ok().or(Some(Control::Quit)),
        };
        match next {
            None => {}
            Some(Control::Switch(root, answer)) => {
                let result = switch(&mut session, &root);
                let sends = session.as_ref().map(Session::sender);
                *sender.write().unwrap_or_else(|poison| poison.into_inner()) = sends;
                announce(open(&session).as_deref(), running.as_ref());
                let _ = answer.send(result);
            }
            Some(Control::Retire(answer)) => {
                retiring = Some(answer);
                break;
            }
            Some(Control::Quit) => break,
        }
    }
    let saved = session.as_mut().map_or(Ok(()), save);
    discovery::remove_own();
    if let Err(error) = &saved {
        eprintln!("error: {}", error.message);
    }
    if let Some(answer) = retiring {
        let _ = answer.send(
            saved
                .as_ref()
                .map(|_| ())
                .map_err(|error| error.message.clone()),
        );
        // time for the answer to leave
        std::thread::sleep(Duration::from_millis(200));
        eprintln!("error: an editor opened the project, this session ends");
        std::process::exit(cli::FAILED);
    }
    // a read of stdin that is still waiting would keep the runtime from ending
    std::process::exit(if saved.is_ok() { 0 } else { cli::FAILED });
}

/// Ends the sessions without a window that have `root` open, before a window opens on it.
pub fn retire_sessions(root: &Path) {
    for instance in discovery::on(root) {
        if !instance.headless {
            continue;
        }
        if !instance.serves() {
            eprintln!(
                "a session without a window has the project open too (process {})",
                instance.pid
            );
            continue;
        }
        if let Err(error) = bridge::retire(&instance) {
            eprintln!(
                "a session without a window did not end (process {}): {error}",
                instance.pid
            );
        }
    }
}

/// What the settings show about the server of the editor.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub http_url: Option<String>,
    /// Zero while the server is off.
    pub pipe_port: u16,
    pub error: Option<String>,
    /// The project that is open.
    pub project: PathBuf,
}

static STATUS: Mutex<Status> = Mutex::new(Status {
    http_url: None,
    pipe_port: 0,
    error: None,
    project: PathBuf::new(),
});

pub fn status() -> Status {
    STATUS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

/// What the settings and the project asked of the server the last time it was looked at.
#[derive(Clone, PartialEq)]
struct Wish {
    enabled: bool,
    port: u16,
    token: String,
    root: PathBuf,
}

/// The server of the editor with a window.
#[derive(Resource)]
struct Live {
    sender: ops::Sender,
    running: Option<server::Running>,
    wish: Option<Wish>,
}

/// Lets clients into the editor with a window, when the settings say so.
pub fn plugin(app: &mut App) {
    let proxy = app
        .world()
        .get_resource::<EventLoopProxyWrapper>()
        .map(|proxy| (**proxy).clone());
    // an editor that is not looked at still answers at once
    let wake = move || {
        if let Some(proxy) = &proxy {
            let _ = proxy.send_event(WinitUserEvent::WakeUp);
        }
    };
    let (sender, queue) = ops::channel(Mode::Live, wake);
    app.insert_resource(queue)
        .insert_resource(Live {
            sender,
            running: None,
            wish: None,
        })
        .add_systems(Update, (lifecycle, ops::pump).chain());
}

/// Starts and stops the server as the settings change, and keeps the instance file right.
fn lifecycle(live: ResMut<Live>, editor: Res<Editor>, mouse: Res<ButtonInput<MouseButton>>) {
    // a port that is being dragged is not one to listen on yet
    if mouse.pressed(MouseButton::Left) && live.wish.is_some() {
        return;
    }
    let wish = Wish {
        enabled: editor.settings.mcp_enabled,
        port: editor.settings.mcp_port,
        token: discovery::token(),
        root: editor.project.root.clone(),
    };
    if live.wish.as_ref() == Some(&wish) {
        return;
    }
    let live = live.into_inner();
    let before = live.wish.replace(wish.clone());
    let restart = before.is_none_or(|before| {
        (before.enabled, before.port, &before.token) != (wish.enabled, wish.port, &wish.token)
    });
    let mut status = Status {
        project: wish.root.clone(),
        ..Default::default()
    };
    if restart {
        // the old one lets go of its port first
        live.running = None;
        if wish.enabled {
            let handler = Handler::live(live.sender.clone());
            match server::start(handler, wish.token.clone(), Some(wish.port)) {
                Ok(running) => live.running = Some(running),
                Err(error) => status.error = Some(format!("could not listen: {error}")),
            }
        }
    }
    let mut instance = Instance::here(&wish.root, false);
    if let Some(running) = &live.running {
        instance.pipe_port = running.pipe_port;
        instance.http_url = running.http_url();
        instance.token = running.token.clone();
        status.pipe_port = running.pipe_port;
        status.http_url = running.http_url();
        if wish.port != 0 && running.http_port != Some(wish.port) {
            status.error = Some(format!("port {} is taken, another one is used", wish.port));
        }
    }
    if let Err(error) = discovery::write(&instance) {
        status
            .error
            .get_or_insert(format!("commands will not find this editor: {error}"));
    }
    *STATUS.lock().unwrap_or_else(|poison| poison.into_inner()) = status;
}

/// Writes what is unsaved, nothing else would after the session is gone.
fn save(session: &mut Session) -> Result<(), OpError> {
    if !session.editor().project.is_dirty() {
        return Ok(());
    }
    match session.call("save", json!({}), Some(SAVE)) {
        Ok(result) => result.map(|_| ()),
        Err(_) => Err(OpError::failed("saving took too long")),
    }
}

/// Closes the open project and opens the one in `root`. The old one stays when that fails.
fn switch(session: &mut Option<Session>, root: &Path) -> OpResult {
    let next = Session::open(root).map_err(|error| OpError::not_found(error.to_string()))?;
    if let Some(open) = session {
        save(open).map_err(|error| {
            OpError::failed(format!(
                "the open project could not be saved, it stays open: {}",
                error.message
            ))
        })?;
    }
    let root = next.editor().project.root.clone();
    *session = Some(next);
    Ok(Reply::said(
        format!("opened {}", root.display()),
        json!({"project": root}),
    ))
}

/// Says that a tool of the server is no command.
pub fn only_a_server(name: &str) -> OpError {
    OpError::failed(format!(
        "{name} is for a server that stays open, a command names its project with --project"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_switches_projects_and_keeps_the_old_one_on_failure() {
        let (editor, first) = crate::ops::tests::editor("switch_from");
        let (_, second) = crate::ops::tests::editor("switch_to");
        let mut session = Some(Session::new(editor));
        let made = session
            .as_mut()
            .unwrap()
            .call("entity_create", json!({"name": "kept"}), None);
        made.unwrap().unwrap();

        let missing = switch(&mut session, &first.with_extension("nope"));
        assert_eq!(missing.err().unwrap().code, OpError::NOT_FOUND);
        assert_eq!(session.as_ref().unwrap().editor().project.root, first);

        let reply = switch(&mut session, &second).unwrap();
        assert_eq!(reply.structured["project"], json!(second));
        // what was unsaved in the first one was written
        let back = switch(&mut session, &first);
        assert!(back.is_ok());
        let found = session
            .as_mut()
            .unwrap()
            .call("entity_find", json!({"name": "kept"}), None);
        assert_eq!(found.unwrap().unwrap().structured["total"], 1);
        for root in [first, second] {
            let _ = std::fs::remove_dir_all(root);
        }
    }
}
