//! Where the game of a project lives, and commands of its crate run by the editor.
//!
//! The config is the file [`FILE`] in the project folder, so it travels with
//! the project. The editor never starts the game, that is done in a terminal.
//! It only runs short commands of the game crate, like its build, and shows
//! what they print.

use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, channel},
    },
    time::Duration,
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
    /// The name the game saves under, empty for the name of its package.
    pub game_name: String,
    /// The play button runs `hot_command` in place of the build and the program.
    pub hot_patch: bool,
    /// Builds and runs the game and patches changed code into it while it runs.
    pub hot_command: String,
    /// How the game is built for players.
    pub package: BuildConfig,
    pub steam: SteamConfig,
}

/// What a new game crate patches itself with.
pub const HOT_COMMAND: &str = "dx serve --hot-patch --features hotpatch";

impl GameConfig {
    /// The command that runs the game with hot patching, when that is wanted.
    pub fn hot(&self) -> Option<&str> {
        let command = self.hot_command.trim();
        (self.hot_patch && !command.is_empty()).then_some(command)
    }
}

/// The game on Steam. Passwords are never kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SteamConfig {
    /// 0 for a game that is not on Steam, 480 is the test app of Valve.
    pub app_id: u32,
    pub depot_linux: u32,
    pub depot_windows: u32,
    /// The branch uploads go to.
    pub branch: String,
    /// The account that uploads.
    pub user: String,
}

impl Default for SteamConfig {
    fn default() -> Self {
        Self {
            app_id: 0,
            depot_linux: 0,
            depot_windows: 0,
            branch: "beta".to_owned(),
            user: String::new(),
        }
    }
}

/// What the program of a target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TargetKind {
    /// A program that is started.
    #[default]
    Native,
    /// A page for a browser.
    Web,
    /// The program as a server: it comes with a script that starts it
    /// without a window, see `mge_runtime::server`.
    Server,
    /// A program for macOS, put into an application bundle `<name>.app`.
    Mac,
}

/// One platform a game is built for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuildTarget {
    /// Ends up in the name of the folder and the archive.
    pub name: String,
    pub enabled: bool,
    /// Run in the game crate, without a shell.
    pub command: String,
    /// The program the command produces, relative to the game crate.
    pub binary: String,
    pub kind: TargetKind,
}

impl Default for BuildTarget {
    fn default() -> Self {
        Self {
            name: "target".to_owned(),
            enabled: true,
            command: "cargo build --release".to_owned(),
            binary: String::new(),
            kind: TargetKind::Native,
        }
    }
}

impl BuildTarget {
    /// A page for browsers. Off until somebody wants one, it needs tools
    /// the other targets do not.
    pub fn web(package: &str, dev_by_default: bool) -> Self {
        let plain = if dev_by_default {
            " --no-default-features"
        } else {
            ""
        };
        Self {
            name: "web".to_owned(),
            enabled: false,
            command: format!("cargo build --profile {WEB_PROFILE}{plain} --target {WEB_TARGET}"),
            binary: format!("target/{WEB_TARGET}/{WEB_PROFILE}/{package}.wasm"),
            kind: TargetKind::Web,
        }
    }

    /// The game as a server for the machine the editor runs on, for games
    /// that are played over a network.
    pub fn server(package: &str, dev_by_default: bool) -> Self {
        let plain = if dev_by_default {
            " --no-default-features"
        } else {
            ""
        };
        Self {
            name: "server".to_owned(),
            enabled: true,
            command: format!("cargo build --release{plain}"),
            binary: format!("target/release/{package}"),
            kind: TargetKind::Server,
        }
    }

    /// An application bundle for Macs with Apple chips. On only on a Mac,
    /// elsewhere it needs a macOS SDK, `cargo zigbuild` brings one.
    pub fn mac(package: &str, dev_by_default: bool) -> Self {
        let plain = if dev_by_default {
            " --no-default-features"
        } else {
            ""
        };
        let build = if cfg!(target_os = "macos") {
            "build"
        } else {
            "zigbuild"
        };
        Self {
            name: "macos".to_owned(),
            enabled: cfg!(target_os = "macos"),
            command: format!("cargo {build} --release{plain} --target {MAC_TARGET}"),
            binary: format!("target/{MAC_TARGET}/release/{package}"),
            kind: TargetKind::Mac,
        }
    }

    /// The macOS target of the crate in `folder`.
    pub fn mac_of_crate(folder: &Path, name: &str) -> Self {
        let manifest = fs::read_to_string(folder.join("Cargo.toml")).unwrap_or_default();
        let package = package_name(&manifest).unwrap_or_else(|| name.to_owned());
        Self::mac(&package, dev_by_default(&manifest))
    }

    /// Steam has no depot for it: pages and servers are not what players install.
    pub fn for_players(&self) -> bool {
        matches!(self.kind, TargetKind::Native | TargetKind::Mac)
    }

    /// The page target of the crate in `folder`.
    pub fn web_of_crate(folder: &Path, name: &str) -> Self {
        let manifest = fs::read_to_string(folder.join("Cargo.toml")).unwrap_or_default();
        let package = package_name(&manifest).unwrap_or_else(|| name.to_owned());
        Self::web(&package, dev_by_default(&manifest))
    }
}

/// How a game is built into folders that can be given away.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuildConfig {
    /// Name of the folders and archives, empty until the game crate is known.
    pub name: String,
    /// Written to `data/version.txt` and into the names of the archives.
    pub version: String,
    pub targets: Vec<BuildTarget>,
    /// Also writes an archive of every folder.
    pub zip: bool,
    /// Folder of the builds, relative to the game crate.
    pub output: String,
    /// More files or folders: from, relative to the game crate, and to, relative to a build.
    pub extra: Vec<(String, String)>,
    /// Id of the macOS bundle like `com.example.game`, empty makes one from the name.
    pub bundle_id: String,
}

impl Default for BuildConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            version: "0.1.0".to_owned(),
            targets: Vec::new(),
            zip: true,
            output: "dist".to_owned(),
            extra: Vec::new(),
            bundle_id: String::new(),
        }
    }
}

/// The target of windows builds.
pub const WINDOWS_TARGET: &str = "x86_64-pc-windows-msvc";
/// The target of macOS builds, Macs with Apple chips.
pub const MAC_TARGET: &str = "aarch64-apple-darwin";
/// The target of builds for browsers.
pub const WEB_TARGET: &str = "wasm32-unknown-unknown";
/// The profile pages are built with, small before fast.
pub const WEB_PROFILE: &str = "wasm-release";

impl BuildConfig {
    /// What a crate with this package name is built with. `dev_by_default` says its
    /// development feature is on unless a build turns the default features off.
    pub fn defaults(package: &str, dev_by_default: bool) -> Self {
        let plain = if dev_by_default {
            " --no-default-features"
        } else {
            ""
        };
        Self {
            name: package.to_owned(),
            targets: vec![
                BuildTarget {
                    name: "linux".to_owned(),
                    enabled: true,
                    command: format!("cargo build --release{plain}"),
                    binary: format!("target/release/{package}"),
                    kind: TargetKind::Native,
                },
                BuildTarget {
                    name: "windows".to_owned(),
                    enabled: true,
                    command: format!("cargo xwin build --release{plain} --target {WINDOWS_TARGET}"),
                    binary: format!("target/{WINDOWS_TARGET}/release/{package}.exe"),
                    kind: TargetKind::Native,
                },
                BuildTarget::mac(package, dev_by_default),
                BuildTarget::web(package, dev_by_default),
            ],
            ..Self::default()
        }
    }

    /// The defaults of the crate in `folder`. Files next to its code are shipped with it.
    pub fn of_crate(folder: &Path) -> Option<Self> {
        let manifest = fs::read_to_string(folder.join("Cargo.toml")).ok()?;
        let mut config = Self::defaults(&package_name(&manifest)?, dev_by_default(&manifest));
        if folder.join("assets").is_dir() {
            config
                .extra
                .push(("assets".to_owned(), "assets".to_owned()));
        }
        Some(config)
    }

    /// Fills in what is still empty once the game crate is known.
    pub fn settle(&mut self, folder: &Path) {
        if !self.name.is_empty() && !self.targets.is_empty() {
            return;
        }
        let Some(defaults) = Self::of_crate(folder) else {
            return;
        };
        if self.name.is_empty() {
            self.name = defaults.name;
        }
        if self.targets.is_empty() {
            self.targets = defaults.targets;
            if self.extra.is_empty() {
                self.extra = defaults.extra;
            }
        }
    }
}

/// Whether the default features of a manifest hold the feature `dev`.
pub fn dev_by_default(manifest: &str) -> bool {
    let mut inside = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[features]";
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && inside
            && key.trim() == "default"
        {
            let value = value.split('#').next().unwrap_or_default();
            return value
                .split(['[', ']', ','])
                .any(|feature| feature.trim().trim_matches(['"', '\'']) == "dev");
        }
    }
    false
}

impl GameConfig {
    /// Where the game keeps its saves, as `mge_save` lays them out.
    pub fn save_folder(&self) -> Option<PathBuf> {
        let name = match self.game_name.trim() {
            "" => {
                let manifest = fs::read_to_string(self.folder.join("Cargo.toml")).ok()?;
                package_name(&manifest)?
            }
            name => name.to_owned(),
        };
        Some(mge_save::file::data_dir("", &name)?.join("saves"))
    }
}

impl Default for GameConfig {
    fn default() -> Self {
        Self {
            folder: PathBuf::new(),
            build: "cargo build".to_owned(),
            program: String::new(),
            game_name: String::new(),
            hot_patch: false,
            hot_command: HOT_COMMAND.to_owned(),
            package: BuildConfig::default(),
            steam: SteamConfig::default(),
        }
    }
}

/// A line without the codes a terminal colours it with, the panel and agents show plain text.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        if letter != '\u{1b}' {
            // what a progress line overwrote is gone on a terminal as well
            if letter == '\r' {
                out.clear();
            } else {
                out.push(letter);
            }
        } else if letters.next_if_eq(&'[').is_some() {
            // parameters, then one letter that ends the code
            while letters
                .next()
                .is_some_and(|code| !('\u{40}'..='\u{7e}').contains(&code))
            {}
        } else if letters.next_if_eq(&']').is_some() {
            // a title or a link, it ends with a bell or with escape and backslash
            while let Some(code) = letters.next() {
                if code == '\u{7}' || (code == '\u{1b}' && letters.next_if_eq(&'\\').is_some()) {
                    break;
                }
            }
        } else {
            // any other code is one more letter
            letters.next();
        }
    }
    out
}

/// File of the game config inside a project folder.
pub const FILE: &str = "game.config.ron";

/// What this machine sets apart from the projects, by project folder: a game
/// folder that is somewhere else here and the account that uploads to Steam.
/// Projects from before the config moved into them still have all of it here.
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
        crate::project::write_file(file, text.as_bytes())
    }

    pub fn get(&self, project: &Path) -> Option<&GameConfig> {
        self.entries.get(project)
    }

    pub fn set(&mut self, project: &Path, config: GameConfig) {
        self.entries.insert(project.to_owned(), config);
    }

    pub fn remove(&mut self, project: &Path) {
        self.entries.remove(project);
    }
}

/// The game folder as the project file names it: relative when it lies in the
/// project folder or next to it, so both can move together.
fn portable(project: &Path, folder: &Path) -> PathBuf {
    if let Ok(inside) = folder.strip_prefix(project) {
        return Path::new(".").join(inside);
    }
    if let Some(parent) = project.parent()
        && let Ok(beside) = folder.strip_prefix(parent)
    {
        return Path::new("..").join(beside);
    }
    folder.to_owned()
}

/// The folder a project file names, relative ones start at the project.
fn resolved(project: &Path, folder: &Path) -> PathBuf {
    if folder.as_os_str().is_empty() || folder.is_absolute() {
        return folder.to_owned();
    }
    let mut whole = project.to_owned();
    for part in folder.components() {
        match part {
            std::path::Component::ParentDir => {
                whole.pop();
            }
            std::path::Component::CurDir => {}
            part => whole.push(part),
        }
    }
    whole
}

/// What the project itself says about its game. A broken file counts as none.
fn read_shared(project: &Path) -> Option<GameConfig> {
    let text = fs::read_to_string(project.join(FILE)).ok()?;
    let mut config: GameConfig = ron::from_str(&text).ok()?;
    config.folder = resolved(project, &config.folder);
    Some(config)
}

/// Writes the file of the project alone, nothing of this machine is touched.
pub fn write_shared(project: &Path, config: &GameConfig) -> std::io::Result<()> {
    let mut config = config.clone();
    config.folder = portable(project, &config.folder);
    let text =
        ron::ser::to_string_pretty(&config, Default::default()).map_err(std::io::Error::other)?;
    crate::project::write_file(&project.join(FILE), (text + "\n").as_bytes())
}

/// The game of a project, if one was set up.
pub fn of(project: &Path) -> Option<GameConfig> {
    of_in(project, GameConfigs::file().as_deref())
}

/// Whether this machine keeps a game folder of its own for the project.
pub fn folder_is_local(project: &Path) -> bool {
    local_in(project, GameConfigs::file().as_deref())
}

/// Stores the game of a project in its folder. The game folder stays where it
/// was kept, in the project or on this machine.
pub fn remember(project: &Path, config: GameConfig) -> std::io::Result<()> {
    remember_folder(project, config, folder_is_local(project))
}

/// Like [`remember`], `local` keeps the game folder on this machine only and
/// leaves the one of the project alone.
pub fn remember_folder(project: &Path, config: GameConfig, local: bool) -> std::io::Result<()> {
    remember_in(project, GameConfigs::file().as_deref(), config, local)
}

fn of_in(project: &Path, machine: Option<&Path>) -> Option<GameConfig> {
    let own = machine.and_then(|file| GameConfigs::read(file).get(project).cloned());
    let Some(mut config) = read_shared(project) else {
        return own;
    };
    if let Some(own) = own {
        if !own.folder.as_os_str().is_empty() {
            config.folder = own.folder;
        }
        if !own.steam.user.is_empty() {
            config.steam.user = own.steam.user;
        }
    }
    Some(config)
}

fn local_in(project: &Path, machine: Option<&Path>) -> bool {
    project.join(FILE).is_file()
        && machine
            .and_then(|file| GameConfigs::read(file).get(project).cloned())
            .is_some_and(|own| !own.folder.as_os_str().is_empty())
}

fn remember_in(
    project: &Path,
    machine: Option<&Path>,
    config: GameConfig,
    local: bool,
) -> std::io::Result<()> {
    // who uploads is a matter of the machine, never of the project
    let mut own = GameConfig {
        build: String::new(),
        ..GameConfig::default()
    };
    own.steam.user = config.steam.user.clone();
    let mut shared = config;
    shared.steam.user.clear();
    if local {
        own.folder = std::mem::take(&mut shared.folder);
        if let Some(before) = read_shared(project) {
            shared.folder = before.folder;
        }
    }
    write_shared(project, &shared)?;
    let nothing = own.folder.as_os_str().is_empty() && own.steam.user.is_empty();
    let Some(file) = machine else {
        return if nothing {
            Ok(())
        } else {
            Err(std::io::Error::other("no config folder"))
        };
    };
    let mut all = GameConfigs::read(file);
    if nothing {
        if all.get(project).is_none() {
            return Ok(());
        }
        all.remove(project);
    } else {
        all.set(project, own);
    }
    all.write(file)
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
pub fn package_name(manifest: &str) -> Option<String> {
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
pub fn split(command: &str) -> Vec<String> {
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
#[cfg(test)]
pub fn run(
    folder: &Path,
    command: &str,
    env: &[(&str, &str)],
    line: impl FnMut(Line) + Send,
) -> std::io::Result<ExitStatus> {
    run_until(folder, command, env, &AtomicBool::new(false), line)
}

/// Ends a command with everything it started.
fn kill_all(id: u32) {
    #[cfg(unix)]
    let ended = Command::new("kill")
        .args(["-KILL", "--", &format!("-{id}")])
        .status();
    #[cfg(not(unix))]
    let ended = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &id.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = ended;
}

/// Like [`run`], and ends the command with all it started once `cancel` is set.
pub fn run_until(
    folder: &Path,
    command: &str,
    env: &[(&str, &str)],
    cancel: &AtomicBool,
    mut line: impl FnMut(Line) + Send,
) -> std::io::Result<ExitStatus> {
    let parts = split(command);
    let Some((program, arguments)) = parts.split_first() else {
        return Err(std::io::Error::other("the command is empty"));
    };
    let mut command = Command::new(program);
    // a group of its own, so cargo ends together with its compilers
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command
        .args(arguments)
        .current_dir(folder)
        // what cargo gave the editor must not reach the game
        .env_remove("CARGO_MANIFEST_DIR")
        .env_remove("BEVY_ASSET_ROOT")
        .envs(env.iter().copied())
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
                let text = plain(String::from_utf8_lossy(&text).trim_end());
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
    let (id, over) = (child.id(), AtomicBool::new(false));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !over.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    kill_all(id);
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        for text in lines {
            line(text);
        }
        over.store(true, Ordering::Relaxed);
    });
    child.wait()
}

/// Lines of the last command the editor ran.
#[derive(Resource, Default)]
pub struct Output {
    /// The command.
    pub title: String,
    pub lines: VecDeque<Line>,
    /// Lines dropped from the front since the command started, the number of
    /// the first kept line.
    pub dropped: usize,
    running: Option<Running>,
    /// The label of the command that just ended and whether it worked, until somebody takes it.
    pub done: Option<(String, bool)>,
    /// How the last command ended, until the next one starts.
    pub last: Option<Ended>,
}

/// The end of a command.
#[derive(Debug, Clone, PartialEq)]
pub struct Ended {
    pub label: String,
    /// What went wrong, `None` when it worked.
    pub failure: Option<String>,
    /// It was asked to end.
    pub stopped: bool,
}

struct Running {
    /// What the command is doing, for messages.
    label: String,
    job: Job<ExitStatus>,
    lines: Mutex<Receiver<Line>>,
    /// The editor asked it to end.
    stopped: bool,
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
            self.dropped += 1;
        }
        self.lines.push_back(line);
    }

    /// Ends the running command with everything it started.
    pub fn stop(&mut self) {
        if let Some(running) = &mut self.running {
            running.stopped = true;
            running.job.cancel();
        }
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
        self.launch(label, folder, command, env, false)
    }

    /// Like [`Self::start`] for a program that runs until somebody ends it:
    /// the editor does not count as working meanwhile.
    pub fn play(
        &mut self,
        label: &str,
        folder: &Path,
        command: &str,
        env: &[(&str, &str)],
    ) -> bool {
        self.launch(label, folder, command, env, true)
    }

    fn launch(
        &mut self,
        label: &str,
        folder: &Path,
        command: &str,
        env: &[(&str, &str)],
        waits: bool,
    ) -> bool {
        if self.running.is_some() {
            return false;
        }
        self.title = command.to_owned();
        self.lines.clear();
        self.dropped = 0;
        self.last = None;
        let (sender, lines) = channel();
        let (folder, command) = (folder.to_owned(), command.to_owned());
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        let job = Job::start(label, move |context| {
            let _waiting = waits.then(crate::jobs::Waiting::new);
            let env: Vec<(&str, &str)> = env
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str()))
                .collect();
            run_until(&folder, &command, &env, context.cancel(), |line| {
                let _ = sender.send(line);
            })
            .map_err(|error| error.to_string())
        })
        .stoppable();
        self.running = Some(Running {
            label: label.to_owned(),
            job,
            lines: Mutex::new(lines),
            stopped: false,
        });
        true
    }
}

/// Runs the build command of the game once it was asked for.
fn build(mut editor: ResMut<Editor>, mut output: ResMut<Output>) {
    if !std::mem::take(&mut editor.build_requested) {
        return;
    }
    let config = of(&editor.project.root).filter(|config| !config.folder.as_os_str().is_empty());
    let Some(config) = config else {
        editor.show_game_settings = true;
        return;
    };
    if config.build.trim().is_empty() {
        editor.status = "the game has no build command".to_owned();
    } else if !config.program.trim().is_empty() {
        // a build may have changed the components, so they are read again
        editor.refresh_requested = true;
    } else if !output.start(BUILD, &config.folder, &config.build, &[]) {
        editor.status = "a command is still running".to_owned();
    }
}

/// What a row of commands of the game is waiting for.
#[derive(Resource, Default, PartialEq)]
pub enum Stage {
    #[default]
    Idle,
    /// The build of a refresh.
    Build,
    Dump,
    /// The build in front of a start of the game.
    PlayBuild,
    /// The new build tells its components before it starts.
    PlayDump,
    /// The project is still being written, the game reads it from the disk.
    PlaySave,
    Play,
}

pub const BUILD: &str = "Building";
pub const DUMP: &str = "Reading components";
pub const PLAY: &str = "Game";

/// The config of a game whose folder is known, the settings open without one.
fn config_or_settings(editor: &mut Editor) -> Option<GameConfig> {
    let config = of(&editor.project.root).filter(|config| !config.folder.as_os_str().is_empty());
    if config.is_none() {
        editor.show_game_settings = true;
    }
    config
}

/// Runs what was asked for in the game menu: a refresh of the components, or the game itself.
fn refresh(mut editor: ResMut<Editor>, mut output: ResMut<Output>, mut stage: ResMut<Stage>) {
    let done = output.done.take();
    if std::mem::take(&mut editor.stop_requested) && editor.playing {
        if *stage == Stage::PlaySave {
            editor.status = "game stopped".to_owned();
        }
        *stage = Stage::Idle;
        output.stop();
    }
    if std::mem::take(&mut editor.refresh_requested)
        && let Some(config) = config_or_settings(&mut editor)
    {
        if config.program.trim().is_empty() {
            editor.status = "could not read the game's components: no program is set".to_owned();
            editor.show_game_settings = true;
        } else if output.running() {
            editor.status = "a command is still running".to_owned();
        } else if config.build.trim().is_empty() {
            *stage = dump(&mut output, &editor, &config);
        } else if output.start(BUILD, &config.folder, &config.build, &[]) {
            *stage = Stage::Build;
        }
    }
    if std::mem::take(&mut editor.play_requested)
        && let Some(config) = config_or_settings(&mut editor)
    {
        let hot = config.hot().is_some();
        if !hot && config.program.trim().is_empty() {
            editor.status = "could not start the game: no program is set".to_owned();
            editor.show_game_settings = true;
        } else if output.running() {
            editor.status = "a command is still running".to_owned();
        } else {
            // the game reads the project from the disk
            if editor.project.is_dirty() {
                editor.save_quietly();
            }
            // the command for hot patching builds the game itself
            if hot || config.build.trim().is_empty() {
                *stage = Stage::PlaySave;
            } else if output.start(BUILD, &config.folder, &config.build, &[]) {
                *stage = Stage::PlayBuild;
            }
        }
    }
    if let Some((label, ok)) = done {
        match std::mem::take(&mut *stage) {
            Stage::Build if label == BUILD && ok => {
                if let Some(config) = of(&editor.project.root) {
                    *stage = dump(&mut output, &editor, &config);
                }
            }
            Stage::Dump if label == DUMP && ok => {
                editor.status = match editor.project.reload_schema() {
                    Ok(1) => "found 1 game component".to_owned(),
                    Ok(count) => format!("found {count} game components"),
                    Err(error) => format!("could not read the game's components: {error}"),
                };
            }
            Stage::PlayBuild if label == BUILD && ok => {
                *stage = match of(&editor.project.root) {
                    Some(config) => match dump(&mut output, &editor, &config) {
                        Stage::Dump => Stage::PlayDump,
                        other => other,
                    },
                    None => Stage::Idle,
                };
            }
            Stage::PlayDump if label == DUMP => {
                // a game that cannot tell its components still starts
                if ok && let Err(error) = editor.project.reload_schema() {
                    editor.status = format!("could not read the game's components: {error}");
                }
                *stage = Stage::PlaySave;
            }
            Stage::Play if label == PLAY && ok => editor.status = "the game ended".to_owned(),
            // a failed command reported itself
            _ => {}
        }
    }
    if *stage == Stage::PlaySave && !editor.project.saving() {
        *stage = match of(&editor.project.root) {
            Some(config) => play(&mut output, &mut editor, &config),
            None => Stage::Idle,
        };
    }
    editor.playing = matches!(
        *stage,
        Stage::PlayBuild | Stage::PlayDump | Stage::PlaySave | Stage::Play
    );
}

/// What the game is told about the project: the folder, its world and the map that is open.
/// Where a game started from the editor writes its frame times: a folder of
/// the user alone, not the shared temporary one where others could put a file
/// or a link in its place.
pub fn game_profile() -> std::path::PathBuf {
    let folder = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map(|dir| std::path::PathBuf::from(dir).join("mge_editor"))
        .or_else(|| crate::recent::Recent::file().and_then(|file| file.parent().map(Into::into)))
        .unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&folder);
    folder.join(format!("profile-{}.ron", std::process::id()))
}

fn play_env(editor: &Editor) -> [(&'static str, String); 4] {
    use mge_runtime::launch::{ENV_MAP, ENV_PROFILE, ENV_PROJECT, ENV_WORLD};
    // what an earlier run left is not this one
    let _ = std::fs::remove_file(game_profile());
    [
        (
            ENV_PROJECT,
            editor.project.root.to_string_lossy().into_owned(),
        ),
        (ENV_WORLD, editor.project.world_file.clone()),
        (ENV_MAP, editor.map().name.clone()),
        (ENV_PROFILE, game_profile().to_string_lossy().into_owned()),
    ]
}

/// Starts the game on the project.
fn play(output: &mut Output, editor: &mut Editor, config: &GameConfig) -> Stage {
    let command = match config.hot() {
        Some(command) => command.to_owned(),
        None => {
            let program = config.folder.join(config.program.trim());
            if !program.is_file() {
                editor.status =
                    format!("could not start the game: {} is missing", program.display());
                editor.show_game_settings = true;
                return Stage::Idle;
            }
            format!("\"{}\"", program.display())
        }
    };
    let env = play_env(editor);
    // the assets of the game itself lie in its crate, like under `cargo run`
    let own = config.folder.to_string_lossy();
    let mut env: Vec<(&str, &str)> = env
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    env.push(("BEVY_ASSET_ROOT", &own));
    if output.play(PLAY, &config.folder, &command, &env) {
        editor.status = match config.hot() {
            Some(_) => format!(
                "the game builds and runs on {}, changed code is patched in",
                editor.map().name
            ),
            None => format!("the game runs on {}", editor.map().name),
        };
        Stage::Play
    } else {
        Stage::Idle
    }
}

/// Starts the game so that it only writes its schema.
fn dump(output: &mut Output, editor: &Editor, config: &GameConfig) -> Stage {
    let program = config.folder.join(config.program.trim());
    let command = format!("\"{}\"", program.display());
    let file = editor.project.root.join(mge_format::SchemaDef::FILE);
    let file = file.to_string_lossy();
    if output.start(DUMP, &config.folder, &command, &[("MGE_SCHEMA", &file)]) {
        Stage::Dump
    } else {
        Stage::Idle
    }
}

impl Stage {
    /// A row of commands is still under way, a running game included.
    pub fn busy(&self) -> bool {
        *self != Stage::Idle
    }

    /// The game itself runs.
    pub fn plays(&self) -> bool {
        *self == Stage::Play
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Output>()
        .init_resource::<Stage>()
        .add_systems(Update, (collect, build, refresh).chain());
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
    let stopped = running.stopped || running.job.stopped();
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
    output.done = Some((ended.clone(), failure.is_none()));
    output.last = Some(Ended {
        label: ended,
        failure: failure.clone(),
        stopped,
    });
    match failure {
        None => editor.status = format!("{label} done"),
        // asked for, so nothing to look at
        Some(_) if stopped => editor.status = format!("{label} stopped"),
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
    fn colour_codes_are_taken_out_of_a_line() {
        assert_eq!(
            plain("\u{1b}[2m12:00\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m ok"),
            "12:00  INFO ok"
        );
        assert_eq!(
            plain("\u{1b}[33mwarning\u{1b}[0m: waiting"),
            "warning: waiting"
        );
        assert_eq!(
            plain("\u{1b}]8;;http://a\u{1b}\\link\u{1b}]8;;\u{7} here"),
            "link here"
        );
        assert_eq!(plain("building 1/9\rbuilding 9/9"), "building 9/9");
        assert_eq!(plain("größer ✓"), "größer ✓");
    }

    #[test]
    fn the_save_folder_follows_the_name_of_the_game() {
        let dir = scratch("saves");
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"clicker\"\n").unwrap();
        let mut config = GameConfig {
            folder: dir,
            ..Default::default()
        };
        let folder = config.save_folder().unwrap();
        assert!(folder.ends_with("saves"));
        assert!(folder.to_string_lossy().contains("clicker"));
        config.game_name = "other".to_owned();
        assert!(
            config
                .save_folder()
                .unwrap()
                .to_string_lossy()
                .contains("other")
        );
        config.folder = PathBuf::from("/nowhere");
        config.game_name.clear();
        assert_eq!(config.save_folder(), None);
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
            game_name: "my-game".to_owned(),
            hot_patch: true,
            hot_command: "dx serve --hot-patch".to_owned(),
            package: BuildConfig::defaults("my-game", true),
            steam: SteamConfig {
                app_id: 480,
                depot_linux: 481,
                user: "builder".to_owned(),
                ..SteamConfig::default()
            },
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
    fn the_config_lives_in_the_project() {
        let dir = scratch("shared");
        let (project, machine) = (dir.join("worlds/a"), dir.join("config/game"));
        fs::create_dir_all(&project).unwrap();
        assert_eq!(of_in(&project, Some(&machine)), None);

        let config = GameConfig {
            folder: dir.join("worlds/game"),
            program: "target/debug/game".to_owned(),
            ..Default::default()
        };
        remember_in(&project, Some(&machine), config.clone(), false).unwrap();
        // nothing of it is the machine's
        assert!(!machine.exists());
        assert_eq!(of_in(&project, Some(&machine)), Some(config.clone()));
        assert_eq!(of_in(&project, None), Some(config.clone()));
        assert!(!local_in(&project, Some(&machine)));

        // a folder next to the project is named from it, both move together
        let text = fs::read_to_string(project.join(FILE)).unwrap();
        assert!(text.contains("\"../game\""), "{text}");
        let moved = dir.join("elsewhere/a");
        fs::create_dir_all(&moved).unwrap();
        fs::copy(project.join(FILE), moved.join(FILE)).unwrap();
        assert_eq!(
            of_in(&moved, None).unwrap().folder,
            dir.join("elsewhere/game")
        );

        fs::write(project.join(FILE), "not ron").unwrap();
        assert_eq!(of_in(&project, Some(&machine)), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn game_folders_are_named_from_the_project() {
        let project = Path::new("/worlds/a");
        for (folder, named) in [
            ("/worlds/a", "."),
            ("/worlds/a/game", "./game"),
            ("/worlds/game", "../game"),
            ("/code/game", "/code/game"),
            ("", ""),
        ] {
            let portable = portable(project, Path::new(folder));
            assert_eq!(portable, Path::new(named));
            assert_eq!(resolved(project, &portable), Path::new(folder));
        }
    }

    #[test]
    fn the_machine_only_overrides() {
        let dir = scratch("override");
        let (project, machine) = (dir.join("a"), dir.join("config/game"));
        fs::create_dir_all(&project).unwrap();
        let mut config = GameConfig {
            folder: PathBuf::from("/code/theirs"),
            ..Default::default()
        };
        remember_in(&project, Some(&machine), config.clone(), false).unwrap();

        // a folder of this machine leaves the one of the project alone
        config.folder = PathBuf::from("/code/mine");
        config.build = "cargo build --features dev".to_owned();
        config.steam.user = "builder".to_owned();
        remember_in(&project, Some(&machine), config.clone(), true).unwrap();
        assert!(local_in(&project, Some(&machine)));
        assert_eq!(of_in(&project, Some(&machine)), Some(config.clone()));
        let shared = of_in(&project, None).unwrap();
        assert_eq!(shared.folder, Path::new("/code/theirs"));
        assert_eq!(shared.build, config.build);
        // who uploads never reaches the project
        assert_eq!(shared.steam.user, "");

        // back in the project the machine keeps only the account
        remember_in(&project, Some(&machine), config.clone(), false).unwrap();
        assert!(!local_in(&project, Some(&machine)));
        assert_eq!(
            of_in(&project, None).unwrap().folder,
            Path::new("/code/mine")
        );
        assert_eq!(of_in(&project, Some(&machine)), Some(config.clone()));
        config.steam.user.clear();
        remember_in(&project, Some(&machine), config, false).unwrap();
        assert_eq!(GameConfigs::read(&machine), GameConfigs::default());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn configs_of_the_machine_move_into_the_project() {
        let dir = scratch("legacy");
        let (project, machine) = (dir.join("a"), dir.join("config/game"));
        fs::create_dir_all(&project).unwrap();
        let config = GameConfig {
            folder: PathBuf::from("/code/a"),
            program: "target/debug/a".to_owned(),
            ..Default::default()
        };
        let mut all = GameConfigs::default();
        all.set(&project, config.clone());
        all.write(&machine).unwrap();
        // still found, and not taken for an override
        assert_eq!(of_in(&project, Some(&machine)), Some(config.clone()));
        assert!(!local_in(&project, Some(&machine)));

        remember_in(&project, Some(&machine), config.clone(), false).unwrap();
        assert_eq!(of_in(&project, None), Some(config));
        assert_eq!(GameConfigs::read(&machine), GameConfigs::default());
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
    fn old_play_files_still_load() {
        let dir = scratch("old");
        let file = dir.join("game");
        let old = r#"{"/worlds/a": (folder: "/code/a", build: "cargo build", program: "target/debug/a", game_name: "")}"#;
        fs::write(&file, old).unwrap();
        let read = GameConfigs::read(&file);
        let config = read.get(Path::new("/worlds/a")).unwrap();
        assert_eq!(config.program, "target/debug/a");
        assert_eq!(config.package, BuildConfig::default());
        assert!(config.package.zip);
        assert_eq!(config.package.output, "dist");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn defaults_come_from_the_package_name() {
        let config = BuildConfig::defaults("my-game", false);
        assert_eq!(config.name, "my-game");
        assert_eq!(config.version, "0.1.0");
        let names: Vec<&str> = config
            .targets
            .iter()
            .map(|target| target.name.as_str())
            .collect();
        assert_eq!(names, ["linux", "windows", "macos", "web"]);
        let mac = &config.targets[2];
        assert_eq!(mac.kind, TargetKind::Mac);
        assert_eq!(mac.binary, "target/aarch64-apple-darwin/release/my-game");
        assert_eq!(mac.enabled, cfg!(target_os = "macos"));
        let web = &config.targets[3];
        assert!(!web.enabled && web.kind == TargetKind::Web);
        assert_eq!(
            web.binary,
            "target/wasm32-unknown-unknown/wasm-release/my-game.wasm"
        );
        assert_eq!(config.targets[0].command, "cargo build --release");
        assert_eq!(config.targets[0].binary, "target/release/my-game");
        assert_eq!(
            config.targets[1].binary,
            "target/x86_64-pc-windows-msvc/release/my-game.exe"
        );

        let dir = scratch("defaults");
        let manifest =
            "[package]\nname = \"clicker\"\n\n[features]\ndefault = [\"dev\"]\ndev = []\n";
        fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        fs::create_dir_all(dir.join("assets")).unwrap();
        let mut config = BuildConfig::default();
        config.settle(&dir);
        assert_eq!(config.name, "clicker");
        assert_eq!(
            config.targets[0].command,
            "cargo build --release --no-default-features"
        );
        assert_eq!(config.extra, [("assets".to_owned(), "assets".to_owned())]);
        // what somebody set up stays
        config.targets.truncate(1);
        config.name = "other".to_owned();
        config.settle(&dir);
        assert_eq!((config.name.as_str(), config.targets.len()), ("other", 1));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_cancelled_command_ends() {
        let dir = scratch("cancel");
        let cancel = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let status = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                cancel.store(true, Ordering::Relaxed);
            });
            run_until(&dir, "sleep 30", &[], &cancel, |_| {}).unwrap()
        });
        assert!(!status.success());
        assert!(started.elapsed() < Duration::from_secs(10));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_running_program_is_stopped() {
        let dir = scratch("stop");
        let mut output = Output::default();
        assert!(output.play("Game", &dir, "sleep 30", &[]));
        // one command at a time
        assert!(!output.start("Building", &dir, "true", &[]));
        output.stop();
        let started = std::time::Instant::now();
        let running = output.running.as_ref().unwrap();
        let status = loop {
            if let Some(result) = running.job.poll() {
                break result.unwrap();
            }
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(running.stopped && !status.success());
        let _ = fs::remove_dir_all(&dir);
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

    #[test]
    fn lines_past_the_cap_count_as_dropped() {
        let mut output = Output::default();
        for at in 0..Output::CAP + 3 {
            output.push(Line {
                text: at.to_string(),
                error: false,
            });
        }
        assert_eq!(output.lines.len(), Output::CAP);
        assert_eq!(output.dropped, 3);
        assert_eq!(output.lines[0].text, "3");
    }
}
