//! Where the game of a project lives, and commands of its crate run by the editor.
//!
//! The editor never starts the game, that is done in a terminal. It only runs
//! short commands of the game crate, like its build, and shows what they print.

use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::{
        Mutex,
        mpsc::{Receiver, channel},
    },
};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{jobs::Job, recent::Recent, state::Editor};

/// Where the game of one project lives and how it is built.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameConfig {
    /// The game crate, commands run in it.
    pub folder: PathBuf,
    /// Build command, empty for no build step.
    pub build: String,
    /// Program the build produces, relative to `folder` or absolute.
    pub program: String,
}

impl Default for GameConfig {
    fn default() -> Self {
        Self {
            folder: PathBuf::new(),
            build: "cargo build".to_owned(),
            program: String::new(),
        }
    }
}

/// The games of all projects, by project folder. They differ from machine to
/// machine, so they are kept with the editor and not in the project.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GameConfigs {
    entries: BTreeMap<PathBuf, GameConfig>,
}

impl GameConfigs {
    /// Lives next to the list of recent projects.
    pub fn file() -> Option<PathBuf> {
        Recent::file().map(|file| file.with_file_name("game"))
    }

    /// A missing or broken file gives an empty list.
    pub fn read(file: &Path) -> Self {
        let entries = fs::read_to_string(file)
            .ok()
            .and_then(|text| ron::from_str(&text).ok())
            .unwrap_or_default();
        Self { entries }
    }

    pub fn write(&self, file: &Path) -> std::io::Result<()> {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = ron::ser::to_string_pretty(&self.entries, Default::default())
            .map_err(std::io::Error::other)?;
        fs::write(file, text)
    }

    pub fn get(&self, project: &Path) -> Option<&GameConfig> {
        self.entries.get(project)
    }

    pub fn set(&mut self, project: &Path, config: GameConfig) {
        self.entries.insert(project.to_owned(), config);
    }
}

/// The game of a project, if one was set up.
pub fn of(project: &Path) -> Option<GameConfig> {
    let file = GameConfigs::file()?;
    GameConfigs::read(&file).get(project).cloned()
}

/// Stores the game of a project.
pub fn remember(project: &Path, config: GameConfig) -> std::io::Result<()> {
    let file = GameConfigs::file().ok_or_else(|| std::io::Error::other("no config folder"))?;
    let mut all = GameConfigs::read(&file);
    all.set(project, config);
    all.write(&file)
}

/// The program a debug build of the crate in `folder` produces, relative to it.
pub fn detect(folder: &Path) -> Option<String> {
    let manifest = fs::read_to_string(folder.join("Cargo.toml")).ok()?;
    let name = package_name(&manifest)?;
    Some(format!(
        "target/debug/{name}{}",
        std::env::consts::EXE_SUFFIX
    ))
}

/// `name` of the `[package]` table of a manifest.
fn package_name(manifest: &str) -> Option<String> {
    let mut inside = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[package]";
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if inside && key.trim() == "name" {
            let value = value.split('#').next().unwrap_or_default().trim();
            let name = value.trim_matches(['"', '\'']);
            return (!name.is_empty()).then(|| name.to_owned());
        }
    }
    None
}

/// Splits a command at whitespace, double quotes keep a part together.
fn split(command: &str) -> Vec<String> {
    let (mut parts, mut part) = (Vec::new(), String::new());
    let (mut quoted, mut begun) = (false, false);
    for letter in command.chars() {
        match letter {
            '"' => {
                quoted = !quoted;
                begun = true;
            }
            letter if letter.is_whitespace() && !quoted => {
                if std::mem::take(&mut begun) {
                    parts.push(std::mem::take(&mut part));
                }
            }
            letter => {
                part.push(letter);
                begun = true;
            }
        }
    }
    if begun {
        parts.push(part);
    }
    parts
}

/// A line a command printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    /// It came from the error stream.
    pub error: bool,
}

/// Runs a command in `folder` to its end and hands over its lines as they come.
/// There is no shell in between. Blocks, so call it on a thread.
pub fn run(
    folder: &Path,
    command: &str,
    env: &[(&str, &str)],
    mut line: impl FnMut(Line) + Send,
) -> std::io::Result<ExitStatus> {
    let parts = split(command);
    let Some((program, arguments)) = parts.split_first() else {
        return Err(std::io::Error::other("the command is empty"));
    };
    let mut child = Command::new(program)
        .args(arguments)
        .current_dir(folder)
        .envs(env.iter().copied())
        // what cargo gave the editor must not reach the game
        .env_remove("CARGO_MANIFEST_DIR")
        .env_remove("BEVY_ASSET_ROOT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (sender, lines) = channel();
    let read = |stream: Option<Box<dyn Read + Send>>, error: bool| {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let Some(stream) = stream else {
                return;
            };
            // output that is not text must not end the reading, the pipe would fill up
            for text in BufReader::new(stream).split(b'\n').map_while(Result::ok) {
                let text = String::from_utf8_lossy(&text).trim_end().to_owned();
                if sender.send(Line { text, error }).is_err() {
                    break;
                }
            }
        });
    };
    read(child.stdout.take().map(|out| Box::new(out) as _), false);
    read(child.stderr.take().map(|out| Box::new(out) as _), true);
    // ends when both readers are through
    drop(sender);
    for text in lines {
        line(text);
    }
    child.wait()
}

/// Lines of the last command the editor ran.
#[derive(Resource, Default)]
pub struct Output {
    /// The command.
    pub title: String,
    pub lines: VecDeque<Line>,
    running: Option<Running>,
    /// The label of the command that just ended and whether it worked, until somebody takes it.
    pub done: Option<(String, bool)>,
}

struct Running {
    /// What the command is doing, for messages.
    label: String,
    job: Job<ExitStatus>,
    lines: Mutex<Receiver<Line>>,
}

impl Output {
    /// Older lines are dropped beyond this.
    pub const CAP: usize = 5000;

    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn push(&mut self, line: Line) {
        if self.lines.len() >= Self::CAP {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    /// Runs a command of the game crate, its lines replace the old ones.
    /// `label` names it in the status bar. False while another one runs.
    pub fn start(
        &mut self,
        label: &str,
        folder: &Path,
        command: &str,
        env: &[(&str, &str)],
    ) -> bool {
        if self.running.is_some() {
            return false;
        }
        self.title = command.to_owned();
        self.lines.clear();
        let (sender, lines) = channel();
        let (folder, command) = (folder.to_owned(), command.to_owned());
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        let job = Job::start(label, move |_| {
            let env: Vec<(&str, &str)> = env
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str()))
                .collect();
            run(&folder, &command, &env, |line| {
                let _ = sender.send(line);
            })
            .map_err(|error| error.to_string())
        });
        self.running = Some(Running {
            label: label.to_owned(),
            job,
            lines: Mutex::new(lines),
        });
        true
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Output>().add_systems(Update, collect);
}

/// Picks up the lines of a running command and its end.
pub fn collect(mut output: ResMut<Output>, mut editor: ResMut<Editor>) {
    let Some(running) = &output.running else {
        return;
    };
    let lines: Vec<Line> = match running.lines.lock() {
        Ok(lines) => lines.try_iter().collect(),
        Err(_) => Vec::new(),
    };
    let result = running.job.poll();
    let ended = running.label.clone();
    let label = ended.to_lowercase();
    for line in lines {
        output.push(line);
    }
    let Some(result) = result else {
        return;
    };
    output.running = None;
    let failure = match result {
        Ok(status) if status.success() => None,
        Ok(status) => Some(match status.code() {
            Some(code) => format!("it ended with code {code}"),
            None => "it was stopped".to_owned(),
        }),
        Err(error) => Some(error),
    };
    output.done = Some((ended, failure.is_none()));
    match failure {
        None => editor.status = format!("{label} done"),
        Some(failure) => {
            output.push(Line {
                text: failure.clone(),
                error: true,
            });
            editor.status = format!("{label} failed: {failure}");
            editor.show_output = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mge_game_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn game_configs_survive_a_round_trip() {
        let dir = scratch("round_trip");
        let file = dir.join("game");
        let mut all = GameConfigs::default();
        let config = GameConfig {
            folder: PathBuf::from("/code/my game"),
            build: "cargo build --features dev".to_owned(),
            program: "target/debug/my-game".to_owned(),
        };
        all.set(Path::new("/worlds/a"), config.clone());
        all.set(Path::new("/worlds/b"), GameConfig::default());
        all.write(&file).unwrap();

        let read = GameConfigs::read(&file);
        assert_eq!(read, all);
        assert_eq!(read.get(Path::new("/worlds/a")), Some(&config));
        assert_eq!(
            config.folder.join(&config.program),
            Path::new("/code/my game/target/debug/my-game")
        );

        // fields a later version adds are filled in, a broken file is an empty list
        fs::write(&file, r#"{"/worlds/c": (folder: "/code/c")}"#).unwrap();
        let read = GameConfigs::read(&file);
        assert_eq!(
            read.get(Path::new("/worlds/c")).unwrap().build,
            "cargo build"
        );
        fs::write(&file, "not ron").unwrap();
        assert_eq!(GameConfigs::read(&file), GameConfigs::default());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_config_is_none() {
        let dir = scratch("missing");
        let all = GameConfigs::read(&dir.join("game"));
        assert_eq!(all.get(Path::new("/worlds/a")), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn detect_finds_the_binary_name() {
        let dir = scratch("detect");
        assert_eq!(detect(&dir), None);
        let manifest = "[workspace]\nname = \"wrong\"\n\n[package]\nversion = \"0.1.0\"\n\
                        name = \"max-incremental\" # the game\n\n[dependencies]\nname = \"1\"\n";
        fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        let expected = format!(
            "target/debug/max-incremental{}",
            std::env::consts::EXE_SUFFIX
        );
        assert_eq!(detect(&dir), Some(expected));
        assert_eq!(package_name("[dependencies]\nname = \"1\""), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn quoted_arguments_stay_together() {
        assert_eq!(
            split("cargo  build --release"),
            ["cargo", "build", "--release"]
        );
        assert_eq!(
            split(r#"sh -c "echo a  b" """#),
            ["sh", "-c", "echo a  b", ""]
        );
        assert_eq!(split(r#"--name="my game""#), ["--name=my game"]);
        assert!(split("  ").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn lines_arrive_with_their_stream() {
        let dir = scratch("lines");
        let mut lines = Vec::new();
        let command = r#"sh -c "echo hi; echo $MGE_TEST; echo err 1>&2""#;
        let status = run(&dir, command, &[("MGE_TEST", "set")], |line| {
            lines.push(line)
        })
        .unwrap();
        assert!(status.success());
        let out: Vec<&str> = lines
            .iter()
            .filter(|line| !line.error)
            .map(|line| line.text.as_str())
            .collect();
        let err: Vec<&str> = lines
            .iter()
            .filter(|line| line.error)
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(out, ["hi", "set"]);
        assert_eq!(err, ["err"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_exit_code_is_reported() {
        let dir = scratch("code");
        let status = run(&dir, r#"sh -c "exit 3""#, &[], |_| {}).unwrap();
        assert_eq!(status.code(), Some(3));
        assert!(run(&dir, "", &[], |_| {}).is_err());
        assert!(run(&dir, "mge-no-such-program", &[], |_| {}).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn old_lines_make_room() {
        let mut output = Output::default();
        for index in 0..Output::CAP + 2 {
            output.push(Line {
                text: index.to_string(),
                error: false,
            });
        }
        assert_eq!(output.lines.len(), Output::CAP);
        assert_eq!(output.lines[0].text, "2");
    }
}
