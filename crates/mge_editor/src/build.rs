//! Builds the game into folders that can be given away: the program, the
//! exported project next to it, and an archive of both.

use std::{
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::{
    export::Snapshot,
    game_config::{self, BuildConfig, BuildTarget, Line, TargetKind},
    jobs::Progress,
    mac,
    project::same_file,
    steam, zip,
};

/// The exported project inside a build, the runtime looks for it there.
const DATA: &str = mge_runtime::launch::DATA_DIR;
/// The export all targets share, inside the build folder.
const SHARED: &str = ".data";
const VERSION_FILE: &str = "version.txt";
const LICENSES: &str = "licenses.txt";
/// The picture of the window, in the project.
const ICON: &str = "icon.png";
const CANCELLED: &str = "the build was cancelled";
/// The list of the exported files, the runtime reads it.
const MANIFEST: &str = mge_runtime::launch::MANIFEST_FILE;
/// The page of a web build, kept in the game crate.
const WEB_PAGE: &str = "web/index.html";
const INDEX: &str = "index.html";
/// What a new game gets as its page.
const PAGE_TEMPLATE: &str = include_str!("web_index.html");
/// What `wasm-opt` is told a build uses.
const WASM_FEATURES: [&str; 6] = [
    "--enable-bulk-memory",
    "--enable-nontrapping-float-to-int",
    "--enable-sign-ext",
    "--enable-mutable-globals",
    "--enable-multivalue",
    "--enable-reference-types",
];
/// Data above this loads too long for a page.
const WEB_DATA_LIMIT: u64 = 200 << 20;
/// Hosts of pages refuse files above this.
const WEB_FILE_LIMIT: u64 = 50 << 20;

/// What a build is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Export,
    Compile,
    Assemble,
    Zip,
}

impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Stage::Export => "exporting the project",
            Stage::Compile => "compiling",
            Stage::Assemble => "putting the folder together",
            Stage::Zip => "writing the archive",
        }
    }
}

/// What a running build tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A stage began, with the target it is for.
    Stage(Stage, Option<String>),
    Line(Line),
}

/// How one target ended.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BuildReport {
    pub target: String,
    pub folder: PathBuf,
    pub zip: Option<PathBuf>,
    /// Size of the folder.
    pub bytes: u64,
    pub warnings: Vec<String>,
    /// Why there is no build of this target.
    pub error: Option<String>,
}

/// Sizes as players read them.
pub fn size_text(bytes: u64) -> String {
    let megabytes = bytes as f64 / (1024.0 * 1024.0);
    match megabytes {
        size if size >= 1024.0 => format!("{:.1} GB", size / 1024.0),
        size if size >= 10.0 => format!("{size:.0} MB"),
        size => format!("{size:.1} MB"),
    }
}

/// One line about all targets, for the status bar.
pub fn summary(reports: &[BuildReport]) -> String {
    let built: Vec<String> = (reports.iter())
        .filter(|report| report.error.is_none())
        .map(|report| format!("{} ({})", report.target, size_text(report.bytes)))
        .collect();
    let failed: Vec<&str> = (reports.iter())
        .filter(|report| report.error.is_some())
        .map(|report| report.target.as_str())
        .collect();
    match (built.is_empty(), failed.is_empty()) {
        (_, true) => format!("built {}", built.join(", ")),
        (true, false) => format!("build failed: {}", failed.join(", ")),
        (false, false) => format!("built {}, failed: {}", built.join(", "), failed.join(", ")),
    }
}

/// Names end up in paths that are deleted and written, so they stay plain.
fn plain(name: &str, extra: &str) -> bool {
    let fine = |letter: char| {
        letter.is_ascii_alphanumeric() || "_-".contains(letter) || extra.contains(letter)
    };
    !name.is_empty() && !name.starts_with('.') && name.chars().all(fine)
}

/// A path that stays below the folder it is joined to.
fn below(path: &str) -> Option<&Path> {
    let path = Path::new(path.trim());
    let inside = path
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    (inside && path.components().next().is_some()).then_some(path)
}

/// Where the builds go. Old builds are deleted there, so it has to be a folder
/// of the game crate that does not hold the project.
pub fn output_folder(crate_folder: &Path, output: &str, project: &Path) -> Result<PathBuf, String> {
    let Some(relative) = below(output) else {
        return Err("the build folder must be inside the game crate".to_owned());
    };
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let folder = real(crate_folder).join(relative);
    if real(project).starts_with(real(&folder)) || same_file(&folder, project) {
        return Err("the project must not be inside the build folder".to_owned());
    }
    Ok(folder)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn folder_size(folder: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(folder) else {
        return 0;
    };
    (entries.flatten())
        .map(|entry| match entry.path() {
            path if path.is_dir() => folder_size(&path),
            path => fs::metadata(path).map(|file| file.len()).unwrap_or(0),
        })
        .sum()
}

/// Makes `folder` anew, what an older build left is gone.
fn fresh(folder: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| error.to_string();
    if folder.exists() {
        fs::remove_dir_all(folder).map_err(failed)?;
    }
    fs::create_dir_all(folder).map_err(failed)
}

/// The list of an exported project: its world, then every file, relative
/// and sorted. `None` when the folder has no world.
pub fn manifest(data: &Path) -> std::io::Result<Option<String>> {
    let mut files: Vec<String> = (zip::folder(data, "")?.into_iter())
        .map(|entry| entry.name)
        .filter(|name| name != MANIFEST)
        .collect();
    files.sort();
    let world = (files.iter())
        .find(|name| !name.contains('/') && mge_runtime::launch::world_file(name).is_some());
    let Some(world) = world else {
        return Ok(None);
    };
    let mut text = format!("world {world}\n");
    for file in &files {
        text.push_str(file);
        text.push('\n');
    }
    Ok(Some(text))
}

/// Adds what every build has: the data, its version and list, the extra
/// files and the licenses. Gives what could not be added.
fn fill(
    folder: &Path,
    data: &Path,
    crate_folder: &Path,
    config: &BuildConfig,
) -> Result<Vec<String>, String> {
    let failed = |error: std::io::Error| error.to_string();
    let inside = folder.join(DATA);
    copy_dir(data, &inside).map_err(failed)?;
    fs::write(inside.join(VERSION_FILE), &config.version).map_err(failed)?;
    if let Some(list) = manifest(&inside).map_err(failed)? {
        fs::write(inside.join(MANIFEST), list).map_err(failed)?;
    }

    let mut warnings = Vec::new();
    for (from, to) in &config.extra {
        let (source, Some(to)) = (crate_folder.join(from), below(to)) else {
            warnings.push(format!("{to} is not a place inside the build"));
            continue;
        };
        let copied = if source.is_dir() {
            copy_dir(&source, &folder.join(to))
        } else if source.is_file() {
            let target = folder.join(to);
            target
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| fs::copy(&source, target).map(|_| ()))
        } else {
            warnings.push(format!("{from} is not in the game crate"));
            continue;
        };
        copied.map_err(|error| format!("{from}: {error}"))?;
    }
    let licenses = crate_folder.join(LICENSES);
    if licenses.is_file() {
        fs::copy(licenses, folder.join(LICENSES)).map_err(failed)?;
    }
    Ok(warnings)
}

/// Puts a build together in `folder`, which is made anew. Gives what could not be added.
pub fn assemble(
    folder: &Path,
    binary: &Path,
    data: &Path,
    crate_folder: &Path,
    config: &BuildConfig,
) -> Result<Vec<String>, String> {
    let Some(program) = binary.file_name() else {
        return Err("the target names no program".to_owned());
    };
    fresh(folder)?;
    fs::copy(binary, folder.join(program))
        .map_err(|error| format!("{}: {error}", binary.display()))?;
    fill(folder, data, crate_folder, config)
}

/// The icon of a macOS bundle: `icon.icns` of the game crate, else the
/// picture of the project.
fn mac_icon(crate_folder: &Path, data: &Path) -> Option<PathBuf> {
    [crate_folder.join("icon.icns"), data.join(ICON)]
        .into_iter()
        .find(|file| file.is_file())
}

/// Runs a tool and gives the end of what it printed when it fails.
fn tool(program: &str, arguments: &[&std::ffi::OsStr]) -> Result<(), String> {
    let output = (Command::new(program).args(arguments).output())
        .map_err(|error| format!("{program}: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let end = lines[lines.len().saturating_sub(4)..].join(" | ");
    Err(format!("{program} failed: {end}"))
}

/// Turns the compiled game into what a page loads, `game.js` and
/// `game_bg.wasm` in `folder`. Gives what could not be done.
fn bind(folder: &Path, binary: &Path) -> Result<Vec<String>, String> {
    let wasm = folder.join("game_bg.wasm");
    let arguments = ["--target", "web", "--no-typescript", "--out-name", "game"];
    let mut arguments: Vec<&std::ffi::OsStr> = arguments.iter().map(|part| part.as_ref()).collect();
    arguments.extend(["--out-dir".as_ref(), folder.as_os_str(), binary.as_os_str()]);
    tool("wasm-bindgen", &arguments)?;
    if !wasm.is_file() {
        return Err("wasm-bindgen left no game_bg.wasm".to_owned());
    }
    let mut warnings = Vec::new();
    if on_path("wasm-opt") {
        let smaller = folder.join("game_opt.wasm");
        // a stripped build no longer says what it uses, these are what rust
        // turns on for this target
        let mut args: Vec<&std::ffi::OsStr> = vec!["-Os".as_ref()];
        args.extend(WASM_FEATURES.map(std::ffi::OsStr::new));
        args.extend(["-o".as_ref(), smaller.as_os_str(), wasm.as_os_str()]);
        let run = tool("wasm-opt", &args);
        match run.and_then(|()| fs::rename(&smaller, &wasm).map_err(|error| error.to_string())) {
            Ok(()) => {}
            Err(error) => {
                let _ = fs::remove_file(&smaller);
                warnings.push(format!("the build was not made smaller: {error}"));
            }
        }
    } else {
        warnings.push("install binaryen for smaller builds".to_owned());
    }
    Ok(warnings)
}

/// The page of the game. Written once, then it belongs to the game.
pub fn web_page(crate_folder: &Path, title: &str) -> std::io::Result<PathBuf> {
    let page = crate_folder.join(WEB_PAGE);
    if !page.is_file() {
        if let Some(parent) = page.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&page, PAGE_TEMPLATE.replace("{{title}}", title))?;
    }
    Ok(page)
}

/// What is too large for a page.
fn web_sizes(data: &Path) -> Vec<String> {
    let mut warnings = Vec::new();
    let total = folder_size(data);
    if total > WEB_DATA_LIMIT {
        warnings.push(format!(
            "the data is {}, a page loads that for a long time",
            size_text(total)
        ));
    }
    for entry in zip::folder(data, "").unwrap_or_default() {
        let size = fs::metadata(&entry.file).map_or(0, |file| file.len());
        if size > WEB_FILE_LIMIT {
            warnings.push(format!(
                "{} is {}, many hosts refuse files that large",
                entry.name,
                size_text(size)
            ));
        }
    }
    warnings
}

/// Adds the page and the data to a folder that holds the bound game.
/// Writes the script that starts the program in `folder` as a server, and
/// answers with its name. What follows the script on the command line reaches
/// the program.
pub fn server_script(folder: &Path, binary: &Path) -> Result<String, String> {
    let program = binary
        .file_name()
        .map(|file| file.to_string_lossy().into_owned())
        .ok_or("the program has no name")?;
    let argument = mge_runtime::server::ARGUMENT;
    let (name, text) = match program.ends_with(".exe") {
        true => (
            "start-server.bat",
            format!("@echo off\r\ncd /d \"%~dp0\"\r\n\"{program}\" {argument} %*\r\n"),
        ),
        false => (
            "start-server.sh",
            format!(
                "#!/bin/sh\ncd \"$(dirname \"$0\")\" || exit 1\nexec \"./{program}\" {argument} \"$@\"\n"
            ),
        ),
    };
    let file = folder.join(name);
    fs::write(&file, text).map_err(|error| format!("{}: {error}", file.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("{}: {error}", file.display()))?;
    }
    Ok(name.to_owned())
}

pub fn assemble_web(
    folder: &Path,
    data: &Path,
    crate_folder: &Path,
    config: &BuildConfig,
) -> Result<Vec<String>, String> {
    let page =
        web_page(crate_folder, &config.name).map_err(|error| format!("{WEB_PAGE}: {error}"))?;
    fs::copy(page, folder.join(INDEX)).map_err(|error| format!("{WEB_PAGE}: {error}"))?;
    let mut warnings = fill(folder, data, crate_folder, config)?;
    let inside = folder.join(DATA);
    if !inside.join(MANIFEST).is_file() {
        return Err("the export has no world, a page cannot find its data".to_owned());
    }
    warnings.extend(web_sizes(&inside));
    Ok(warnings)
}

/// Serves the web build of a project on this machine and gives its address.
/// No browser is opened.
pub fn serve_web(project: &Path) -> Result<String, String> {
    let game = game_config::of(project).ok_or("no game crate is set, see Game Settings")?;
    let config = &game.package;
    let target = (config.targets.iter())
        .find(|target| target.kind == TargetKind::Web)
        .ok_or("the game has no web target, add one in the build window")?;
    let folder = output_folder(&game.folder, &config.output, project)?
        .join(format!("{}-{}", config.name, target.name));
    if !folder.join(INDEX).is_file() {
        return Err(format!("build the target {} first", target.name));
    }
    crate::serve::serve(folder).map_err(|error| format!("the server did not start: {error}"))
}

/// Everything a build needs, copied so a thread can run it.
pub struct BuildPlan {
    pub snapshot: Snapshot,
    pub crate_folder: PathBuf,
    pub config: BuildConfig,
}

impl BuildPlan {
    /// Exports once and builds every enabled target. A target that fails does not stop the others.
    pub fn run(
        self,
        progress: &Progress,
        cancel: &AtomicBool,
        mut tell: impl FnMut(Event) + Send,
    ) -> Result<Vec<BuildReport>, String> {
        let Self {
            snapshot,
            crate_folder,
            config,
        } = self;
        if !plain(&config.name, "") {
            return Err("the name may only contain letters, digits, _ and -".to_owned());
        }
        if !plain(&config.version, ".+") {
            return Err("the version may only contain letters, digits and . _ - +".to_owned());
        }
        let targets: Vec<&BuildTarget> = config
            .targets
            .iter()
            .filter(|target| target.enabled)
            .collect();
        if let Some(target) = targets.iter().find(|target| !plain(&target.name, "")) {
            return Err(format!("\"{}\" is no name for a target", target.name));
        }
        let output = output_folder(&crate_folder, &config.output, snapshot.root())?;
        let failed = |error: std::io::Error| error.to_string();
        fs::create_dir_all(&output).map_err(failed)?;

        tell(Event::Stage(Stage::Export, None));
        progress.set(0.02);
        let data = output.join(SHARED);
        let _leftover = Leftover {
            data: &data,
            cancel,
        };
        if data.exists() {
            fs::remove_dir_all(&data).map_err(failed)?;
        }
        let icon = snapshot.root().join(ICON);
        let exported = snapshot
            .run(&data, &Progress::default())
            .map_err(|error| format!("the export failed: {error}"))?;
        // nothing in the world points at the icon, the window asks for it
        if icon.is_file() {
            fs::copy(icon, data.join(ICON)).map_err(failed)?;
        }
        let missing: Vec<String> = (exported.missing.iter())
            .map(|file| format!("{file} is missing"))
            .collect();

        let share = 0.9 / targets.len().max(1) as f32;
        let mut reports = Vec::new();
        for (index, target) in targets.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(CANCELLED.to_owned());
            }
            let begin = 0.1 + share * index as f32;
            let name = format!("{}-{}", config.name, target.name);
            let folder = output.join(&name);
            let stage = |stage, part: f32| {
                progress.set(begin + share * part);
                Event::Stage(stage, Some(target.name.clone()))
            };

            let built = (|| {
                tell(stage(Stage::Compile, 0.0));
                let status =
                    game_config::run_until(&crate_folder, &target.command, &[], cancel, |line| {
                        let text = format!("[build {}] {}", target.name, line.text);
                        tell(Event::Line(Line { text, ..line }));
                    })
                    .map_err(|error| format!("{}: {error}", target.command))?;
                if cancel.load(Ordering::Relaxed) {
                    return Err(CANCELLED.to_owned());
                }
                if !status.success() {
                    return Err(match status.code() {
                        Some(code) => format!("the command ended with code {code}"),
                        None => "the command was stopped".to_owned(),
                    });
                }
                let binary = crate_folder.join(&target.binary);
                if target.binary.trim().is_empty() || !binary.is_file() {
                    return Err(format!(
                        "the command left no program at {}",
                        binary.display()
                    ));
                }

                // a Steam build does not start without the library of Steam beside it
                let library = if steam::wants_steam(&game_config::split(&target.command)) {
                    let name = steam::library_name(target);
                    let found = steam::find_library(&binary, name);
                    Some(found.ok_or_else(|| {
                        format!("{name} was not found in the target folder of the build")
                    })?)
                } else {
                    None
                };

                tell(stage(Stage::Assemble, 0.8));
                let mut warnings = missing.clone();
                let web = target.kind == TargetKind::Web;
                // where libraries the program loads go, beside it unless it is in a bundle
                let mut programs = folder.clone();
                if web {
                    fresh(&folder)?;
                    warnings.extend(bind(&folder, &binary)?);
                    warnings.extend(assemble_web(&folder, &data, &crate_folder, &config)?);
                } else if target.kind == TargetKind::Mac {
                    fresh(&folder)?;
                    let icon = mac_icon(&crate_folder, &data);
                    let bundle =
                        mac::bundle(&folder, &binary, &config, icon.as_deref(), |inside| {
                            fill(inside, &data, &crate_folder, &config)
                        })?;
                    programs = bundle.programs;
                    warnings.extend(bundle.warnings);
                } else {
                    warnings.extend(assemble(&folder, &binary, &data, &crate_folder, &config)?);
                }
                let script = match target.kind {
                    TargetKind::Server => Some(server_script(&folder, &binary)?),
                    _ => None,
                };
                if let Some(library) = &library
                    && let Some(name) = library.file_name()
                {
                    fs::copy(library, programs.join(name))
                        .map_err(|error| format!("{}: {error}", library.display()))?;
                }
                if steam::has_app_id_file(&folder) {
                    let _ = fs::remove_dir_all(&folder);
                    return Err(format!(
                        "{} must never be shipped, it was in the build",
                        steam::APP_ID_FILE
                    ));
                }

                let mut archive = None;
                if config.zip {
                    tell(stage(Stage::Zip, 0.9));
                    // hosts of pages want the page at the root of the archive
                    let prefix = if web { "" } else { name.as_str() };
                    let mut entries = zip::folder(&folder, prefix).map_err(failed)?;
                    let program = binary
                        .file_name()
                        .map(|file| file.to_string_lossy().into_owned());
                    let program = format!("{name}/{}", program.unwrap_or_default());
                    let script = script.as_ref().map(|script| format!("{name}/{script}"));
                    let bundled = format!(
                        "{name}/{}/{}/{}",
                        mac::app_name(&config),
                        mac::PROGRAM_FOLDER,
                        program.rsplit('/').next().unwrap_or_default()
                    );
                    for entry in &mut entries {
                        entry.executable = entry.name == program
                            || entry.name == bundled
                            || Some(&entry.name) == script.as_ref();
                    }
                    let file = output.join(format!("{name}-{}.zip", config.version));
                    zip::write(&file, &entries, || {}).map_err(failed)?;
                    archive = Some(file);
                }
                Ok(BuildReport {
                    target: target.name.clone(),
                    bytes: folder_size(&folder),
                    folder: folder.clone(),
                    zip: archive,
                    warnings,
                    error: None,
                })
            })();
            reports.push(built.unwrap_or_else(|error| {
                let text = format!("[build {}] {error}", target.name);
                tell(Event::Line(Line { text, error: true }));
                BuildReport {
                    target: target.name.clone(),
                    folder,
                    error: Some(error),
                    ..Default::default()
                }
            }));
        }
        let _ = fs::remove_dir_all(&data);
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.to_owned());
        }
        progress.set(1.0);
        Ok(reports)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Fail,
}

/// What the editor can do about a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    /// Adds the build folder to the `.gitignore` of the game crate.
    IgnoreOutput,
}

/// Something a build needs, looked at before it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub level: Level,
    pub text: String,
    pub fix: Option<Fix>,
}

impl Check {
    fn new(level: Level, text: impl Into<String>) -> Self {
        Self {
            level,
            text: text.into(),
            fix: None,
        }
    }
}

/// What is installed on this machine.
pub struct Machine<'a> {
    /// Whether a program is found.
    pub has: &'a dyn Fn(&str) -> bool,
    /// The targets rustup has installed, none without rustup.
    pub rust_targets: Option<Vec<String>>,
    /// The version of the installed `wasm-bindgen`, none without it.
    pub bindgen: Option<String>,
}

/// The version of the installed `wasm-bindgen`.
pub fn bindgen_version() -> Option<String> {
    let output = Command::new("wasm-bindgen")
        .arg("--version")
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let version = text.split_whitespace().nth(1)?;
    output.status.success().then(|| version.to_owned())
}

/// The version of `wasm-bindgen` a `Cargo.lock` builds with. The installed
/// tool has to be the very same.
pub fn locked_bindgen(lock: &str) -> Option<String> {
    let mut lines = lock.lines().map(str::trim);
    lines.find(|line| *line == "name = \"wasm-bindgen\"")?;
    let version = lines.next()?.strip_prefix("version = ")?;
    Some(version.trim_matches('"').to_owned())
}

/// What a target for browsers needs.
fn web_checks(
    name: &str,
    parts: &[String],
    crate_folder: &Path,
    manifest: &str,
    machine: &Machine,
) -> Vec<Check> {
    use Level::{Fail, Warn};

    let mut checks = Vec::new();
    let lock = fs::read_to_string(crate_folder.join("Cargo.lock")).ok();
    let wanted = lock.as_deref().and_then(locked_bindgen);
    match (&machine.bindgen, &wanted) {
        (None, Some(wanted)) => checks.push(Check::new(
            Fail,
            format!("{name}: install with: cargo install wasm-bindgen-cli --version {wanted}"),
        )),
        (None, None) => checks.push(Check::new(
            Fail,
            format!("{name}: install with: cargo install wasm-bindgen-cli"),
        )),
        (Some(found), Some(wanted)) if found != wanted => checks.push(Check::new(
            Fail,
            format!(
                "{name}: wasm-bindgen is {found}, the game builds with {wanted}: cargo install wasm-bindgen-cli --version {wanted}"
            ),
        )),
        (Some(_), None) => checks.push(Check::new(
            Warn,
            format!("{name}: no wasm-bindgen in the Cargo.lock, cannot tell whether the installed one fits"),
        )),
        (Some(_), Some(_)) => {}
    }
    let profile =
        (parts.iter().position(|part| part == "--profile")).and_then(|at| parts.get(at + 1));
    if let Some(profile) = profile
        && !manifest
            .lines()
            .any(|line| line.trim() == format!("[profile.{profile}]"))
    {
        checks.push(Check::new(
            Fail,
            format!("{name}: the Cargo.toml of the game has no [profile.{profile}]"),
        ));
    }
    if !(machine.has)("wasm-opt") {
        checks.push(Check::new(
            Warn,
            format!("{name}: install binaryen for smaller builds"),
        ));
    }
    checks
}

/// Whether a program is on the path.
pub fn on_path(program: &str) -> bool {
    if program.contains(std::path::MAIN_SEPARATOR) {
        return Path::new(program).is_file();
    }
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let file = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&path).any(|folder| folder.join(&file).is_file())
}

/// The targets rustup has installed.
pub fn rust_targets() -> Option<Vec<String>> {
    let output = (Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output())
    .ok()?;
    output.status.success().then(|| {
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines().map(|line| line.trim().to_owned()).collect()
    })
}

/// Whether a build command turns the development feature on.
fn uses_dev(parts: &[String], dev_by_default: bool) -> bool {
    let mut listed = false;
    for (index, part) in parts.iter().enumerate() {
        let features = match part.as_str() {
            "--all-features" => return true,
            "--features" | "-F" => parts.get(index + 1).map(String::as_str),
            part => part.strip_prefix("--features="),
        };
        let mut features = features.unwrap_or_default().split([',', ' ']);
        listed |= features.any(|feature| feature == "dev" || feature.ends_with("/dev"));
    }
    let defaults = !parts.iter().any(|part| part == "--no-default-features");
    listed || (dev_by_default && defaults)
}

/// The line of a `.gitignore` that keeps the builds out.
fn ignores(gitignore: &str, output: &str) -> bool {
    let output = output.trim().trim_matches('/');
    gitignore
        .lines()
        .any(|line| line.trim().trim_matches('/') == output)
}

/// Adds the build folder to the `.gitignore` of the game crate.
pub fn ignore_output(crate_folder: &Path, output: &str) -> std::io::Result<()> {
    let file = crate_folder.join(".gitignore");
    let mut text = fs::read_to_string(&file).unwrap_or_default();
    if ignores(&text, output) {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("/{}\n", output.trim().trim_matches('/')));
    fs::write(file, text)
}

/// Looks at everything a build needs. A failed check keeps the build from starting.
/// What the texts of the project lack. A language that is not finished
/// still builds, its gaps show the source language.
pub fn text_checks(project: &crate::project::Project) -> Vec<Check> {
    let report = crate::text_edit::check_texts(project);
    let mut checks = Vec::new();
    for line in report.missing_lines() {
        checks.push(Check::new(Level::Warn, line));
    }
    if !report.unknown.is_empty() {
        let count = report.unknown.len();
        let text = format!("{count} shown text keys are in no texts, see Game > Check Texts");
        checks.push(Check::new(Level::Warn, text));
    }
    checks
}

/// What the navigation of the maps lacks.
pub fn nav_checks(project: &crate::project::Project) -> Vec<Check> {
    let checks = crate::nav::stale_maps(project)
        .into_iter()
        .map(|(map, baked)| {
            let text = match baked {
                true => {
                    format!("the navigation of {map} is out of date, bake it in the map settings")
                }
                false => format!("the navigation of {map} is not baked, nobody finds a way there"),
            };
            Check::new(Level::Warn, text)
        });
    checks.collect()
}

pub fn preflight(
    config: &BuildConfig,
    crate_folder: &Path,
    project: &Path,
    default_map: bool,
    machine: &Machine,
) -> Vec<Check> {
    use Level::{Fail, Ok, Warn};

    let mut checks = Vec::new();
    // an empty path would be the folder the editor runs in
    let known = !crate_folder.as_os_str().is_empty();
    let manifest = known.then(|| fs::read_to_string(crate_folder.join("Cargo.toml")).ok());
    let Some(manifest) = manifest.flatten() else {
        let text = if crate_folder.as_os_str().is_empty() {
            "no game crate is set, see Game Settings".to_owned()
        } else {
            format!("{} has no Cargo.toml", crate_folder.display())
        };
        return vec![Check::new(Fail, text)];
    };
    checks.push(Check::new(
        Ok,
        format!("game crate {}", crate_folder.display()),
    ));
    if !plain(&config.name, "") {
        checks.push(Check::new(
            Fail,
            "the name may only contain letters, digits, _ and -",
        ));
    }
    if !plain(&config.version, ".+") {
        checks.push(Check::new(
            Fail,
            "the version may only contain letters, digits and . _ - +",
        ));
    }
    if let Err(error) = output_folder(crate_folder, &config.output, project) {
        checks.push(Check::new(Fail, error));
    }

    let dev_by_default = game_config::dev_by_default(&manifest);
    let targets: Vec<&BuildTarget> = config
        .targets
        .iter()
        .filter(|target| target.enabled)
        .collect();
    if targets.is_empty() {
        checks.push(Check::new(Fail, "no target is enabled"));
    }
    for target in &targets {
        let name = &target.name;
        let parts = game_config::split(&target.command);
        let before = checks.len();
        if !plain(name, "") {
            checks.push(Check::new(
                Fail,
                format!("\"{name}\" is no name for a target"),
            ));
        }
        match parts.first() {
            None => checks.push(Check::new(Fail, format!("{name}: the command is empty"))),
            Some(tool) if !(machine.has)(tool) => {
                checks.push(Check::new(Fail, format!("{name}: {tool} is not installed")));
            }
            Some(_) => {}
        }
        let xwin = parts.first().is_some_and(|tool| tool == "cargo")
            && parts.get(1).is_some_and(|tool| tool == "xwin");
        if xwin && !(machine.has)("cargo-xwin") {
            checks.push(Check::new(
                Fail,
                format!("{name}: install with: cargo install cargo-xwin"),
            ));
        }
        let zigbuild = parts.first().is_some_and(|tool| tool == "cargo")
            && parts.get(1).is_some_and(|tool| tool == "zigbuild");
        if zigbuild && !(machine.has)("cargo-zigbuild") {
            checks.push(Check::new(
                Fail,
                format!("{name}: install with: cargo install cargo-zigbuild"),
            ));
        }
        if zigbuild && !(machine.has)("zig") {
            checks.push(Check::new(
                Fail,
                format!("{name}: zig is not installed, cargo zigbuild links with it"),
            ));
        }
        if target.kind == TargetKind::Mac && !cfg!(target_os = "macos") {
            checks.push(Check::new(
                Warn,
                format!(
                    "{name}: built off a Mac the game needs a macOS SDK (SDKROOT), \
                     and the bundle is only signed with rcodesign"
                ),
            ));
        }
        let wanted = parts.iter().position(|part| part == "--target");
        if let Some(wanted) = wanted.and_then(|at| parts.get(at + 1)) {
            match &machine.rust_targets {
                None => checks.push(Check::new(
                    Warn,
                    format!("{name}: no rustup, cannot tell whether {wanted} is installed"),
                )),
                Some(installed) if !installed.contains(wanted) => checks.push(Check::new(
                    Fail,
                    format!("{name}: install with: rustup target add {wanted}"),
                )),
                Some(_) => {}
            }
        }
        if uses_dev(&parts, dev_by_default) {
            checks.push(Check::new(
                Fail,
                format!("{name}: builds must not use the dev feature"),
            ));
        }
        if target.binary.trim().is_empty() {
            checks.push(Check::new(
                Fail,
                format!("{name}: the program of the build is not named"),
            ));
        }
        let container = parts.iter().any(|part| part == steam::CONTAINER_SCRIPT);
        if container && !(machine.has)("podman") && !(machine.has)("docker") {
            checks.push(Check::new(
                Fail,
                format!(
                    "{name}: the Steam Runtime needs podman or docker, or disable Steam for this target"
                ),
            ));
        }
        if container && !crate_folder.join(steam::CONTAINER_SCRIPT).is_file() {
            checks.push(Check::new(
                Fail,
                format!(
                    "{name}: {} is not in the game crate",
                    steam::CONTAINER_SCRIPT
                ),
            ));
        }
        if steam::wants_steam(&parts) && !steam::has_feature(&manifest, "steam") {
            checks.push(Check::new(
                Fail,
                format!("{name}: the game crate has no feature \"steam\""),
            ));
        }
        let web = target.kind == TargetKind::Web;
        if web {
            checks.extend(web_checks(name, &parts, crate_folder, &manifest, machine));
        }
        if steam::uses_steam(&manifest) && !steam::wants_steam(&parts) && target.for_players() {
            checks.push(Check::new(
                Warn,
                format!("{name}: built without Steam, no achievements and no overlay"),
            ));
        }
        if checks.len() == before {
            checks.push(Check::new(Ok, format!("{name}: {}", target.command)));
        }
    }

    for (from, _) in &config.extra {
        if steam::has_app_id_file(&crate_folder.join(from)) {
            checks.push(Check::new(
                Fail,
                format!(
                    "{from} holds {}, it must never be shipped",
                    steam::APP_ID_FILE
                ),
            ));
        }
    }
    if !default_map {
        checks.push(Check::new(
            Warn,
            "the world has no default map, the game has to name its map",
        ));
    }
    if !project.join(ICON).is_file() {
        checks.push(Check::new(
            Warn,
            "no icon.png in the project, the window has no icon",
        ));
    }
    let windows = targets.iter().any(|target| target.binary.ends_with(".exe"));
    if windows && !crate_folder.join("icon.ico").is_file() {
        checks.push(Check::new(
            Warn,
            "no icon.ico in the game crate, the exe has no icon",
        ));
    }
    if !crate_folder.join(LICENSES).is_file() {
        checks.push(Check::new(
            Warn,
            "no licenses.txt in the game crate, write one with: cargo about generate",
        ));
    }
    let gitignore = fs::read_to_string(crate_folder.join(".gitignore")).unwrap_or_default();
    if below(&config.output).is_some() && !ignores(&gitignore, &config.output) {
        checks.push(Check {
            fix: Some(Fix::IgnoreOutput),
            ..Check::new(
                Warn,
                format!(
                    "{} is not in the .gitignore of the game crate",
                    config.output
                ),
            )
        });
    }
    checks
}

/// Takes the exported data away again when the build was cancelled.
struct Leftover<'a> {
    data: &'a Path,
    cancel: &'a AtomicBool,
}

impl Drop for Leftover<'_> {
    fn drop(&mut self) {
        if self.cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_dir_all(self.data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mge_build_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A game crate with a manifest, and a project next to it.
    fn game(name: &str) -> (PathBuf, PathBuf) {
        let dir = scratch(name);
        let (crate_folder, project) = (dir.join("game"), dir.join("project"));
        fs::create_dir_all(&crate_folder).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::write(
            crate_folder.join("Cargo.toml"),
            "[package]\nname = \"clicker\"\n",
        )
        .unwrap();
        (crate_folder, project)
    }

    fn everything() -> Machine<'static> {
        Machine {
            has: &|_| true,
            rust_targets: Some(vec![game_config::WINDOWS_TARGET.to_owned()]),
            bindgen: Some("0.2.118".to_owned()),
        }
    }

    fn fails(checks: &[Check]) -> Vec<&str> {
        (checks.iter())
            .filter(|check| check.level == Level::Fail)
            .map(|check| check.text.as_str())
            .collect()
    }

    #[test]
    fn a_crate_that_has_all_passes() {
        let (crate_folder, project) = game("passes");
        let config = BuildConfig::defaults("clicker", false);
        let checks = preflight(&config, &crate_folder, &project, true, &everything());
        assert_eq!(fails(&checks), Vec::<&str>::new());
        // what is missing is only pointed out
        let warned = checks
            .iter()
            .filter(|check| check.level == Level::Warn)
            .count();
        assert_eq!(warned, 4);

        let none = preflight(&config, Path::new(""), &project, true, &everything());
        assert_eq!(fails(&none), ["no game crate is set, see Game Settings"]);
    }

    #[test]
    fn the_dev_feature_fails_the_check() {
        let (crate_folder, project) = game("dev");
        let mut config = BuildConfig::defaults("clicker", false);
        config.targets.truncate(1);
        config.targets[0].command = "cargo build --release --features dev".to_owned();
        let checks = preflight(&config, &crate_folder, &project, true, &everything());
        assert_eq!(
            fails(&checks),
            ["linux: builds must not use the dev feature"]
        );

        // a default feature has to be turned off
        let manifest = "[package]\nname = \"clicker\"\n[features]\ndefault = [\"dev\"]\n";
        fs::write(crate_folder.join("Cargo.toml"), manifest).unwrap();
        config.targets[0].command = "cargo build --release".to_owned();
        let checks = preflight(&config, &crate_folder, &project, true, &everything());
        assert_eq!(
            fails(&checks),
            ["linux: builds must not use the dev feature"]
        );
        config.targets[0].command = "cargo build --release --no-default-features".to_owned();
        let checks = preflight(&config, &crate_folder, &project, true, &everything());
        assert!(fails(&checks).is_empty());
    }

    #[test]
    fn a_missing_tool_fails_the_check() {
        let (crate_folder, project) = game("tool");
        let config = BuildConfig::defaults("clicker", false);
        let machine = Machine {
            has: &|tool| tool == "cargo",
            rust_targets: Some(Vec::new()),
            bindgen: Some("0.2.118".to_owned()),
        };
        let checks = preflight(&config, &crate_folder, &project, true, &machine);
        assert_eq!(
            fails(&checks),
            [
                "windows: install with: cargo install cargo-xwin",
                "windows: install with: rustup target add x86_64-pc-windows-msvc",
            ]
        );
        let nothing = Machine {
            has: &|_| false,
            rust_targets: None,
            bindgen: Some("0.2.118".to_owned()),
        };
        let checks = preflight(&config, &crate_folder, &project, true, &nothing);
        assert!(fails(&checks).contains(&"linux: cargo is not installed"));
    }

    #[test]
    fn the_manifest_is_sorted_and_relative() {
        let data = scratch("manifest");
        fs::create_dir_all(data.join("maps")).unwrap();
        assert_eq!(manifest(&data).unwrap(), None);
        for file in [
            "maps/b.map.bin",
            "maps/a.map.bin",
            "game.world.bin",
            "icon.png",
            MANIFEST,
        ] {
            fs::write(data.join(file), b"x").unwrap();
        }
        let text = manifest(&data).unwrap().unwrap();
        assert_eq!(
            text,
            "world game.world.bin\ngame.world.bin\nicon.png\nmaps/a.map.bin\nmaps/b.map.bin\n"
        );
        let read = mge_runtime::launch::Manifest::parse(&text).unwrap();
        assert_eq!(read.world, "game.world.bin");
        assert!(read.exists("maps/a.map.bin"));
    }

    #[test]
    fn the_bindgen_version_is_read_from_the_lock() {
        let lock = "[[package]]\nname = \"wasm-bindgen-macro\"\nversion = \"0.2.1\"\n\n\
                    [[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.130\"\nsource = \"x\"\n";
        assert_eq!(locked_bindgen(lock).as_deref(), Some("0.2.130"));
        assert_eq!(locked_bindgen("[[package]]\nname = \"bevy\"\n"), None);

        let (crate_folder, project) = game("bindgen");
        let mut config = BuildConfig::defaults("clicker", false);
        config
            .targets
            .retain(|target| target.kind == TargetKind::Web);
        config.targets[0].enabled = true;
        let check = |machine: &Machine| {
            let checks = preflight(&config, &crate_folder, &project, true, machine);
            fails(&checks)
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let machine = |bindgen: Option<&str>| Machine {
            has: &|_| true,
            rust_targets: Some(vec![game_config::WEB_TARGET.to_owned()]),
            bindgen: bindgen.map(str::to_owned),
        };
        // the profile is missing and nothing tells the version
        assert_eq!(
            check(&machine(None)),
            [
                "web: install with: cargo install wasm-bindgen-cli",
                "web: the Cargo.toml of the game has no [profile.wasm-release]",
            ]
        );
        let manifest =
            "[package]\nname = \"clicker\"\n[profile.wasm-release]\ninherits = \"release\"\n";
        fs::write(crate_folder.join("Cargo.toml"), manifest).unwrap();
        fs::write(crate_folder.join("Cargo.lock"), lock).unwrap();
        assert_eq!(
            check(&machine(Some("0.2.118"))),
            [
                "web: wasm-bindgen is 0.2.118, the game builds with 0.2.130: cargo install wasm-bindgen-cli --version 0.2.130"
            ]
        );
        assert!(check(&machine(Some("0.2.130"))).is_empty());
    }

    #[test]
    fn web_targets_get_an_index_page() {
        let (crate_folder, _) = game("page");
        let data = crate_folder.join("dist/.data");
        fs::create_dir_all(data.join("maps")).unwrap();
        fs::write(data.join("game.world.bin"), b"world").unwrap();
        fs::write(data.join("maps/one.map.bin"), b"map").unwrap();
        let config = BuildConfig::defaults("clicker", false);
        let folder = crate_folder.join("dist/clicker-web");
        fresh(&folder).unwrap();
        let warnings = assemble_web(&folder, &data, &crate_folder, &config).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");

        let read = |file: &str| fs::read_to_string(folder.join(file)).unwrap();
        assert!(read("index.html").contains("<title>clicker</title>"));
        assert!(read("index.html").lines().count() < 70);
        assert_eq!(
            read("data/manifest.txt"),
            "world game.world.bin\ngame.world.bin\nmaps/one.map.bin\nversion.txt\n"
        );
        // the page belongs to the game once it is written
        let page = crate_folder.join(WEB_PAGE);
        fs::write(&page, "mine").unwrap();
        fresh(&folder).unwrap();
        assemble_web(&folder, &data, &crate_folder, &config).unwrap();
        assert_eq!(read("index.html"), "mine");
        // the archive has the page at its root
        let names: Vec<String> = (zip::folder(&folder, "").unwrap().into_iter())
            .map(|entry| entry.name)
            .collect();
        assert!(names.contains(&"index.html".to_owned()));

        // without a world a page finds nothing
        fs::remove_file(data.join("game.world.bin")).unwrap();
        fresh(&folder).unwrap();
        assert!(assemble_web(&folder, &data, &crate_folder, &config).is_err());
    }

    #[test]
    fn commands_split_like_play_commands() {
        let parts = game_config::split("cross build --release --features \"steam, dev\"");
        assert_eq!(
            parts,
            ["cross", "build", "--release", "--features", "steam, dev"]
        );
        assert!(uses_dev(&parts, false));
        assert!(!uses_dev(
            &game_config::split("cargo build --features steam"),
            false
        ));
        assert!(uses_dev(
            &game_config::split("cargo build --features=bevy/dev"),
            false
        ));
        assert!(uses_dev(
            &game_config::split("cargo build --all-features"),
            false
        ));
    }

    #[test]
    fn the_output_must_be_inside_the_crate() {
        let (crate_folder, project) = game("output");
        for output in ["", "../dist", "/tmp/dist", "dist/../.."] {
            assert!(
                output_folder(&crate_folder, output, &project).is_err(),
                "{output}"
            );
        }
        let folder = output_folder(&crate_folder, "dist", &project).unwrap();
        assert!(folder.ends_with("game/dist"));
        // old builds are deleted, that must never reach the project
        let inside = crate_folder.join("dist/project");
        fs::create_dir_all(&inside).unwrap();
        assert!(output_folder(&crate_folder, "dist", &inside).is_err());
        assert!(output_folder(&crate_folder, "dist/project", &inside).is_err());
    }

    #[test]
    fn the_build_folder_is_ignored_once() {
        let (crate_folder, _) = game("ignore");
        fs::write(crate_folder.join(".gitignore"), "/target").unwrap();
        ignore_output(&crate_folder, "dist").unwrap();
        ignore_output(&crate_folder, "dist").unwrap();
        let text = fs::read_to_string(crate_folder.join(".gitignore")).unwrap();
        assert_eq!(text, "/target\n/dist\n");
    }

    #[test]
    fn steam_targets_are_checked() {
        let (crate_folder, project) = game("steam");
        let manifest = "[package]\nname = \"clicker\"\n[dependencies]\nmge_steam = \"1\"\n";
        fs::write(crate_folder.join("Cargo.toml"), manifest).unwrap();
        let mut config = BuildConfig::defaults("clicker", false);
        config.targets.truncate(1);
        // a build without Steam is allowed, but pointed out
        let checks = preflight(&config, &crate_folder, &project, true, &everything());
        assert_eq!(fails(&checks), Vec::<&str>::new());
        assert!(
            checks
                .iter()
                .any(|check| check.text.contains("without Steam"))
        );

        steam::steam_targets(&mut config, &crate_folder).unwrap();
        assert!(crate_folder.join(steam::CONTAINER_SCRIPT).is_file());
        let checks = preflight(&config, &crate_folder, &project, true, &everything());
        assert_eq!(fails(&checks).len(), 1, "{:?}", fails(&checks));
        assert!(fails(&checks)[0].contains("no feature \"steam\""));

        let manifest = format!("{manifest}[features]\nsteam = []\n");
        fs::write(crate_folder.join("Cargo.toml"), manifest).unwrap();
        let checks = preflight(&config, &crate_folder, &project, true, &everything());
        assert_eq!(fails(&checks), Vec::<&str>::new());

        let bare = Machine {
            has: &|tool| tool == "sh",
            rust_targets: None,
            bindgen: Some("0.2.118".to_owned()),
        };
        let checks = preflight(&config, &crate_folder, &project, true, &bare);
        assert!(fails(&checks)[0].contains("podman or docker"));

        // the file that lets a game start outside Steam stays at home
        fs::create_dir_all(crate_folder.join("assets")).unwrap();
        fs::write(crate_folder.join("assets").join(steam::APP_ID_FILE), "480").unwrap();
        config.extra = vec![("assets".to_owned(), "assets".to_owned())];
        let checks = preflight(&config, &crate_folder, &project, true, &everything());
        assert!(fails(&checks)[0].contains("must never be shipped"));
    }

    #[test]
    fn a_server_comes_with_a_script_that_starts_it() {
        let dir = scratch("server");
        let name = server_script(&dir, Path::new("target/release/arena")).unwrap();
        assert_eq!(name, "start-server.sh");
        let text = fs::read_to_string(dir.join(&name)).unwrap();
        assert!(text.starts_with("#!/bin/sh\n"));
        assert!(text.contains("exec \"./arena\" --server \"$@\""));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join(&name)).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111);
        }
        let name = server_script(&dir, Path::new("target/x/release/arena.exe")).unwrap();
        assert_eq!(name, "start-server.bat");
        let text = fs::read_to_string(dir.join(&name)).unwrap();
        assert!(text.contains("\"arena.exe\" --server %*\r\n"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn assembling_copies_binary_and_data() {
        let (crate_folder, _) = game("assemble");
        let data = crate_folder.join("dist/.data");
        fs::create_dir_all(data.join("maps")).unwrap();
        fs::write(data.join("maps/one.map.bin"), b"map").unwrap();
        fs::create_dir_all(crate_folder.join("target/release")).unwrap();
        let binary = crate_folder.join("target/release/clicker");
        fs::write(&binary, b"program").unwrap();
        fs::create_dir_all(crate_folder.join("assets/ui")).unwrap();
        fs::write(crate_folder.join("assets/ui/hud.ui.ron"), b"hud").unwrap();
        fs::write(crate_folder.join(LICENSES), b"mit").unwrap();

        let mut config = BuildConfig::defaults("clicker", false);
        config.version = "1.2.0".to_owned();
        config.extra = vec![
            ("assets".to_owned(), "assets".to_owned()),
            ("readme.txt".to_owned(), "readme.txt".to_owned()),
            ("assets".to_owned(), "../outside".to_owned()),
        ];
        let folder = crate_folder.join("dist/clicker-linux");
        // what an older build left is gone afterwards
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("old"), b"old").unwrap();
        let warnings = assemble(&folder, &binary, &data, &crate_folder, &config).unwrap();
        assert_eq!(warnings.len(), 2, "{warnings:?}");

        let read = |file: &str| fs::read_to_string(folder.join(file)).unwrap();
        assert_eq!(read("clicker"), "program");
        assert_eq!(read("data/maps/one.map.bin"), "map");
        assert_eq!(read("data/version.txt"), "1.2.0");
        assert_eq!(read("assets/ui/hud.ui.ron"), "hud");
        assert_eq!(read("licenses.txt"), "mit");
        assert!(!folder.join("old").exists());
        assert!(!crate_folder.join("dist/outside").exists());
    }

    /// `MGE_BUILD_PROJECT=/a/project MGE_BUILD_CRATE=/a/game cargo test -p mge_editor
    /// build::tests::build_a_game -- --ignored --nocapture`, `MGE_BUILD_TARGET` names
    /// another target than linux.
    #[test]
    #[ignore]
    fn build_a_game() {
        let folder = |name: &str| PathBuf::from(std::env::var(name).expect(name));
        let (root, crate_folder) = (folder("MGE_BUILD_PROJECT"), folder("MGE_BUILD_CRATE"));
        let wanted = std::env::var("MGE_BUILD_TARGET").unwrap_or_else(|_| "linux".to_owned());
        let project = Project::open(&root).unwrap();
        let mut config = BuildConfig::of_crate(&crate_folder).expect("a crate with a Cargo.toml");
        // MGE_BUILD_STEAM builds with the steam feature, linux in the Steam Runtime
        if std::env::var_os("MGE_BUILD_STEAM").is_some() {
            steam::steam_targets(&mut config, &crate_folder).unwrap();
        }
        config.targets.retain(|target| target.name == wanted);
        // the web target is off until it is asked for
        for target in &mut config.targets {
            target.enabled = true;
        }
        let machine = Machine {
            has: &on_path,
            rust_targets: rust_targets(),
            bindgen: bindgen_version(),
        };
        let default_map = project.world.default_map.is_some();
        for check in preflight(&config, &crate_folder, &root, default_map, &machine) {
            println!("{:?}: {}", check.level, check.text);
        }
        let plan = BuildPlan {
            snapshot: Snapshot::of(&project),
            crate_folder,
            config,
        };
        let tell = |event| match event {
            Event::Stage(stage, _) => println!("-- {}", stage.label()),
            Event::Line(line) => println!("{}", line.text),
        };
        let reports = plan
            .run(&Progress::default(), &AtomicBool::new(false), tell)
            .unwrap();
        println!("{}", summary(&reports));
        for report in &reports {
            println!("{report:#?}");
        }
        assert!(reports.iter().all(|report| report.error.is_none()));
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_target_does_not_stop_the_others() {
        let (crate_folder, root) = game("targets");
        let project = Project::open(&root).unwrap();
        fs::create_dir_all(crate_folder.join("bin")).unwrap();
        fs::write(crate_folder.join("bin/clicker"), b"program").unwrap();
        fs::write(root.join(ICON), b"picture").unwrap();
        let target = |name: &str, command: &str| BuildTarget {
            name: name.to_owned(),
            enabled: true,
            command: command.to_owned(),
            binary: "bin/clicker".to_owned(),
            kind: TargetKind::Native,
        };
        let mut config = BuildConfig::defaults("clicker", false);
        config.targets = vec![
            target("broken", "false"),
            target("fine", "echo compiled"),
            BuildTarget {
                enabled: false,
                ..target("off", "false")
            },
            BuildTarget {
                kind: TargetKind::Mac,
                ..target("mac", "true")
            },
        ];
        let plan = BuildPlan {
            snapshot: Snapshot::of(&project),
            crate_folder: crate_folder.clone(),
            config,
        };
        let mut events = Vec::new();
        let progress = Progress::default();
        let reports = (plan.run(&progress, &AtomicBool::new(false), |event| {
            events.push(event)
        }))
        .unwrap();

        assert_eq!(reports.len(), 3);
        assert_eq!(reports[2].error, None);
        let app = crate_folder.join("dist/clicker-mac/clicker.app/Contents");
        assert!(app.join("MacOS/clicker").is_file());
        assert!(app.join("Info.plist").is_file());
        assert!(app.join("Resources/data/version.txt").is_file());
        // the picture of the test is no picture, the bundle goes without an icon
        assert!(!app.join("Resources/icon.icns").exists());
        assert_eq!(
            reports[0].error.as_deref(),
            Some("the command ended with code 1")
        );
        assert_eq!(reports[1].error, None);
        assert_eq!(
            summary(&reports),
            "built fine (0.0 MB), mac (0.0 MB), failed: broken"
        );
        let dist = crate_folder.join("dist");
        assert!(!dist.join("clicker-broken").exists());
        assert!(dist.join("clicker-fine/clicker").is_file());
        assert!(dist.join("clicker-fine/data/version.txt").is_file());
        assert!(dist.join("clicker-fine/data").join(ICON).is_file());
        assert_eq!(
            reports[1].zip,
            Some(dist.canonicalize().unwrap().join("clicker-fine-0.1.0.zip"))
        );
        assert!(dist.join("clicker-fine-0.1.0.zip").is_file());
        assert!(reports[1].bytes > 0);
        // the shared export is only there while the build runs
        assert!(!dist.join(SHARED).exists());
        // the runtime finds the world of the build
        let launch = fs::read_dir(dist.join("clicker-fine/data"))
            .unwrap()
            .count();
        assert!(launch >= 2);
        let said = Event::Line(Line {
            text: "[build fine] compiled".to_owned(),
            error: false,
        });
        assert!(events.contains(&said));
        assert!(events.contains(&Event::Stage(Stage::Zip, Some("fine".to_owned()))));
        assert_eq!(progress.fraction(), 1.0);
    }
}
