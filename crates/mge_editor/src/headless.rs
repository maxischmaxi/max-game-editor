//! An editor without a window: a project in memory that runs operations.

use std::{
    path::Path,
    sync::{atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

use bevy::prelude::*;
use serde_json::Value;

use crate::{
    ops::{self, Mode, OpResult},
    project::Project,
    state::Editor,
};

/// How long a frame waits for work at most, saves and scans are picked up this often.
const IDLE: Duration = Duration::from_millis(50);
/// Frames are never closer together than this, work that takes frames asks for one each frame.
const FRAME: Duration = Duration::from_millis(4);

/// Why a session could not be opened.
#[derive(Debug)]
pub enum OpenError {
    /// The folder holds no project.
    NoProject(String),
    /// It does, and it could not be read.
    Broken(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::NoProject(text) | Self::Broken(text) => f.write_str(text),
        }
    }
}

/// The call took longer than it was given, it was told to stop.
#[derive(Debug)]
pub struct TimedOut;

pub struct Session {
    app: App,
    sender: ops::Sender,
    woken: mpsc::Receiver<()>,
    last_frame: Instant,
}

impl Session {
    pub fn open(root: &Path) -> Result<Self, OpenError> {
        // opening would create the folder
        if !Project::is_project(root) {
            return Err(OpenError::NoProject(format!(
                "{} is not a project",
                root.display()
            )));
        }
        let project = Project::open(root).map_err(|error| {
            OpenError::Broken(format!("could not open {}: {error}", root.display()))
        })?;
        Ok(Self::new(Editor::new(project)))
    }

    pub fn new(editor: Editor) -> Self {
        let (wake, woken) = mpsc::sync_channel(1);
        let (sender, queue) = ops::channel(Mode::Headless, move || {
            // one waiting wake is enough
            let _ = wake.try_send(());
        });
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(crate::game_config::plugin)
            .insert_resource(editor)
            .insert_resource(queue)
            .add_systems(Update, (follow, ops::pump).chain());
        app.finish();
        app.cleanup();
        Self {
            app,
            sender,
            woken,
            last_frame: Instant::now(),
        }
    }

    /// The way in for other threads.
    pub fn sender(&self) -> ops::Sender {
        self.sender.clone()
    }

    pub fn editor(&self) -> &Editor {
        self.app.world().resource::<Editor>()
    }

    fn frame(&mut self) {
        let since = self.last_frame.elapsed();
        if since < FRAME {
            std::thread::sleep(FRAME - since);
        }
        self.last_frame = Instant::now();
        self.app.update();
    }

    /// Runs a frame and sleeps until there is work, or for a moment.
    pub fn step(&mut self) {
        self.frame();
        let _ = self.woken.recv_timeout(IDLE);
    }

    /// Runs frames until `done` answers. Sleeps while there is nothing to do.
    pub fn run_until<T>(&mut self, mut done: impl FnMut() -> Option<T>) -> T {
        loop {
            self.frame();
            if let Some(value) = done() {
                return value;
            }
            let _ = self.woken.recv_timeout(IDLE);
        }
    }

    /// Runs one operation to its end.
    pub fn call(
        &mut self,
        op: &str,
        args: Value,
        timeout: Option<Duration>,
    ) -> Result<OpResult, TimedOut> {
        let (answer, cancel) = self.sender.call(op, args);
        let deadline = timeout.and_then(|timeout| Instant::now().checked_add(timeout));
        let mut late = false;
        self.run_until(|| {
            if let Ok(result) = answer.try_recv() {
                return Some(match late {
                    true => Err(TimedOut),
                    false => Ok(result),
                });
            }
            if !late && deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                // the next frame answers that it stopped
                cancel.store(true, Ordering::Relaxed);
                late = true;
            }
            None
        })
    }
}

/// What the window does once a frame for work on other threads.
fn follow(mut editor: ResMut<Editor>) {
    let editor = editor.bypass_change_detection();
    editor.poll_save();
    editor.project.poll_scan();
    editor.collect_status();
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::ops::OpError;

    #[test]
    fn a_session_runs_operations_and_saves() {
        let (editor, root) = crate::ops::tests::editor("session");
        let mut session = Session::new(editor);
        let created = session
            .call("entity_create", json!({"name": "from_a_session"}), None)
            .unwrap()
            .unwrap();
        assert!(created.structured["id"].is_u64());
        let saved = session.call("save", json!({}), Some(Duration::from_secs(20)));
        assert_eq!(saved.unwrap().unwrap().structured["saved"], true);
        assert!(!session.editor().project.is_dirty());

        let unknown = session.call("nope", json!({}), None).unwrap();
        assert_eq!(unknown.err().unwrap().code, OpError::UNKNOWN);
        let _ = std::fs::remove_dir_all(&root);

        let missing = Session::open(&root);
        assert!(matches!(missing, Err(OpenError::NoProject(_))));
        // asking did not create it
        assert!(!root.exists());
    }
}
