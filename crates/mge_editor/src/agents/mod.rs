//! Coding agents on this computer, and the skill and server the editor gives them.

pub mod cli;
pub mod config;
pub mod skill;
pub mod ui;

use std::{
    fs,
    path::{Path, PathBuf},
};

use config::Format;

/// The name of the editor's server in the settings of an agent.
pub const SERVER: &str = "mge-editor";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Missing,
    Current,
    /// Written by an older editor, or one somewhere else.
    Outdated,
    /// Something of the same name that the editor did not write.
    Foreign,
    Broken(String),
}

impl Status {
    pub fn installed(&self) -> bool {
        matches!(self, Status::Current | Status::Outdated)
    }

    pub fn text(&self) -> String {
        match self {
            Status::Missing => "not there".into(),
            Status::Current => "up to date".into(),
            Status::Outdated => "outdated".into(),
            Status::Foreign => "someone else's".into(),
            Status::Broken(why) => why.clone(),
        }
    }
}

/// Where to look, read from the environment so that tests can bring their own.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub home: PathBuf,
    pub claude_config_dir: Option<PathBuf>,
    pub codex_home: Option<PathBuf>,
    pub copilot_home: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    /// Folders added by hand: settings of Claude Code, or a folder named skills.
    pub extra: Vec<PathBuf>,
}

impl Env {
    pub fn current(extra: &[PathBuf]) -> Option<Env> {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        Some(Env {
            home: var("HOME").or_else(|| var("USERPROFILE"))?,
            claude_config_dir: var("CLAUDE_CONFIG_DIR"),
            codex_home: var("CODEX_HOME"),
            copilot_home: var("COPILOT_HOME"),
            xdg_config_home: var("XDG_CONFIG_HOME"),
            extra: extra.to_vec(),
        })
    }

    fn config(&self) -> PathBuf {
        (self.xdg_config_home.clone()).unwrap_or_else(|| self.home.join(".config"))
    }
}

/// A coding agent, or one setup of it, and where it reads skills and servers from.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// Short name for the command line: claude, codex, …
    pub agent: &'static str,
    pub title: &'static str,
    /// The folder the agent keeps its settings in.
    pub home: PathBuf,
    /// The folder of skills, the skill goes into a folder of its own in there.
    pub skills: Option<PathBuf>,
    pub mcp: Option<(PathBuf, Format)>,
    /// The arguments its server is started with.
    pub args: &'static [&'static str],
}

const ALL_TOOLS: &[&str] = &["mcp"];
/// For agents that send every tool along with every message, the rest is called by name.
const CORE_TOOLS: &[&str] = &["mcp", "--tools", "core"];

/// Every agent found, one target for each setup of Claude Code.
pub fn detect(env: &Env) -> Vec<Target> {
    let mut found = Vec::new();
    let shared = env.home.join(".agents").join("skills");
    for home in claude_homes(env) {
        // the first setup keeps its servers beside the folder
        let inside = home.join(".claude.json");
        let file = if home == env.home.join(".claude") && !inside.exists() {
            env.home.join(".claude.json")
        } else {
            inside
        };
        found.push(Target {
            agent: "claude",
            title: "Claude Code",
            skills: Some(home.join("skills")),
            mcp: Some((file, Format::Claude)),
            home,
            args: ALL_TOOLS,
        });
    }
    let mut other = |agent, title, home: PathBuf, skills, mcp: Option<(&str, Format)>, args| {
        if home.is_dir() {
            found.push(Target {
                agent,
                title,
                skills: Some(skills),
                mcp: mcp.map(|(file, format)| (home.join(file), format)),
                home,
                args,
            });
        }
    };
    let codex = (env.codex_home.clone()).unwrap_or_else(|| env.home.join(".codex"));
    let toml = Some(("config.toml", Format::Toml));
    other("codex", "Codex", codex, shared.clone(), toml, ALL_TOOLS);
    let gemini = env.home.join(".gemini");
    let servers = Some(("settings.json", Format::Servers));
    other(
        "gemini",
        "Gemini CLI",
        gemini,
        shared.clone(),
        servers,
        CORE_TOOLS,
    );
    let opencode = env.config().join("opencode");
    let file = match ["opencode.json", "opencode.jsonc"].map(|name| opencode.join(name).exists()) {
        [false, true] => "opencode.jsonc",
        _ => "opencode.json",
    };
    let format = Some((file, Format::Opencode));
    other(
        "opencode",
        "opencode",
        opencode,
        shared.clone(),
        format,
        CORE_TOOLS,
    );
    let copilot = (env.copilot_home.clone()).unwrap_or_else(|| env.home.join(".copilot"));
    let format = Some(("mcp-config.json", Format::Copilot));
    other(
        "copilot",
        "Copilot CLI",
        copilot,
        shared.clone(),
        format,
        ALL_TOOLS,
    );
    let cursor = env.home.join(".cursor");
    let format = Some(("mcp.json", Format::Servers));
    other(
        "cursor",
        "Cursor",
        cursor.clone(),
        cursor.join("skills"),
        format,
        ALL_TOOLS,
    );
    let windsurf = env.home.join(".codeium").join("windsurf");
    let skills = windsurf.join("skills");
    let format = Some(("mcp_config.json", Format::Servers));
    other("windsurf", "Windsurf", windsurf, skills, format, CORE_TOOLS);
    for folder in &env.extra {
        if folder.file_name().is_some_and(|name| name == "skills") {
            found.push(Target {
                agent: "folder",
                title: "Skills folder",
                home: folder.clone(),
                skills: Some(folder.clone()),
                mcp: None,
                args: ALL_TOOLS,
            });
        }
    }
    found
}

/// Folders deeper than this below home are not looked at for settings of Claude Code.
const DEPTH: usize = 3;
const SKIP: &[&str] = &[
    "node_modules",
    "target",
    "Library",
    "Applications",
    "AppData",
    "snap",
    "go",
    "venv",
    "__pycache__",
    "dist",
    "build",
    "vendor",
];

/// The setups of Claude Code: the usual one, `CLAUDE_CONFIG_DIR`, and every folder below
/// home that looks like one, for those who keep several.
fn claude_homes(env: &Env) -> Vec<PathBuf> {
    let mut homes = Vec::new();
    homes.extend(env.claude_config_dir.clone());
    let usual = env.home.join(".claude");
    if usual.is_dir() {
        homes.push(usual);
    }
    scan(&env.home, DEPTH, &mut homes);
    homes.extend(
        (env.extra.iter())
            .filter(|folder| folder.file_name().is_none_or(|name| name != "skills"))
            .cloned(),
    );
    let mut seen = Vec::new();
    homes.retain(|home| {
        let real = fs::canonicalize(home).unwrap_or_else(|_| home.clone());
        let new = !seen.contains(&real);
        seen.push(real);
        new
    });
    homes
}

fn scan(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    // links are not followed, they could go in circles
    let mut folders: Vec<PathBuf> = (entries.flatten())
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    folders.sort();
    for sub in folders {
        let name = sub.file_name().unwrap_or_default().to_string_lossy();
        let hidden = name.starts_with('.');
        if SKIP.contains(&&*name) || hidden && !(depth == DEPTH && name.starts_with(".claude")) {
            continue;
        }
        if is_claude_home(&sub) {
            found.push(sub);
        } else if depth > 1 {
            scan(&sub, depth - 1, found);
        }
    }
}

fn is_claude_home(folder: &Path) -> bool {
    folder.join(".claude.json").is_file()
        && ["projects", "settings.json", "skills", "CLAUDE.md"]
            .iter()
            .any(|part| folder.join(part).exists())
}

/// The command that starts this editor: its name when the path finds this very program,
/// else where it is.
pub fn command() -> String {
    let Ok(exe) = std::env::current_exe() else {
        return "mge_editor".into();
    };
    let exe = fs::canonicalize(&exe).unwrap_or(exe);
    let (Some(file), Some(stem)) = (exe.file_name(), exe.file_stem()) else {
        return exe.to_string_lossy().into_owned();
    };
    let on_path = std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path)
            .any(|folder| fs::canonicalize(folder.join(file)).is_ok_and(|found| found == exe))
    });
    if on_path {
        stem.to_string_lossy().into_owned()
    } else {
        exe.to_string_lossy().into_owned()
    }
}

/// A target with what it has of the editor.
#[derive(Clone, Debug)]
pub struct Row {
    pub target: Target,
    pub skill: Option<Status>,
    pub mcp: Option<Status>,
}

pub fn survey(targets: &[Target], exe: &str) -> Vec<Row> {
    let files = skill::files(exe);
    (targets.iter())
        .map(|target| Row {
            target: target.clone(),
            skill: (target.skills.as_deref()).map(|skills| skill_status(skills, &files)),
            mcp: (target.mcp.as_ref())
                .map(|(file, format)| config::status(file, *format, exe, target.args)),
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Skill,
    Mcp,
}

/// Puts the skill or the server into a target, or takes it out.
pub fn apply(target: &Target, part: Part, on: bool, exe: &str) -> Result<(), String> {
    match part {
        Part::Skill => {
            let skills = (target.skills.as_deref()).ok_or("takes no skills")?;
            if on {
                install_skill(skills, &skill::files(exe))
            } else {
                remove_skill(skills)
            }
        }
        Part::Mcp => {
            let (file, format) = target.mcp.as_ref().ok_or("takes no servers")?;
            let command = on.then_some((exe, target.args));
            config::write(file, *format, command)
                .map_err(|why| format!("{}: {why}", file.display()))
        }
    }
}

fn skill_status(skills: &Path, files: &[(String, String)]) -> Status {
    let folder = skills.join(skill::NAME);
    let Ok(text) = fs::read_to_string(folder.join("SKILL.md")) else {
        return if folder.exists() {
            Status::Foreign
        } else {
            Status::Missing
        };
    };
    if !text.contains(skill::MARK) {
        return Status::Foreign;
    }
    let same = (files.iter())
        .all(|(path, text)| fs::read(folder.join(path)).is_ok_and(|on| on == text.as_bytes()));
    if same {
        Status::Current
    } else {
        Status::Outdated
    }
}

fn install_skill(skills: &Path, files: &[(String, String)]) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("{}: {error}", skills.display());
    match skill_status(skills, files) {
        Status::Current => return Ok(()),
        Status::Foreign => {
            return Err(format!(
                "{} holds a skill {} that the editor did not write",
                skills.display(),
                skill::NAME
            ));
        }
        _ => {}
    }
    let mut folder = skills.join(skill::NAME);
    // a link is followed to where the skill is
    if folder.is_symlink() {
        folder = fs::canonicalize(&folder).map_err(failed)?;
    }
    let parent = folder.parent().unwrap_or(skills).to_owned();
    fs::create_dir_all(&parent).map_err(failed)?;
    let fresh = parent.join(format!(".{}.new", skill::NAME));
    let _ = fs::remove_dir_all(&fresh);
    for (path, text) in files {
        let at = fresh.join(path);
        if let Some(folder) = at.parent() {
            fs::create_dir_all(folder).map_err(failed)?;
        }
        fs::write(&at, text).map_err(failed)?;
    }
    if folder.exists() {
        let old = parent.join(format!(".{}.old", skill::NAME));
        let _ = fs::remove_dir_all(&old);
        fs::rename(&folder, &old).map_err(failed)?;
        fs::rename(&fresh, &folder).map_err(failed)?;
        let _ = fs::remove_dir_all(&old);
    } else {
        fs::rename(&fresh, &folder).map_err(failed)?;
    }
    Ok(())
}

fn remove_skill(skills: &Path) -> Result<(), String> {
    let folder = skills.join(skill::NAME);
    let failed = |error: std::io::Error| format!("{}: {error}", folder.display());
    match fs::read_to_string(folder.join("SKILL.md")) {
        Err(_) if !folder.exists() => Ok(()),
        Ok(text) if text.contains(skill::MARK) => {
            if folder.is_symlink() {
                fs::remove_file(&folder).map_err(failed)
            } else {
                fs::remove_dir_all(&folder).map_err(failed)
            }
        }
        _ => Err(format!(
            "{} was not written by the editor",
            folder.display()
        )),
    }
}

/// Writes a file through a new one beside it, so that it is never half there.
/// A link stays a link and the file it points to is written.
pub fn write_atomic(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let file = fs::canonicalize(file).unwrap_or_else(|_| file.to_owned());
    let mut fresh = file.as_os_str().to_owned();
    fresh.push(".mge-new");
    let fresh = PathBuf::from(fresh);
    fs::write(&fresh, bytes)?;
    fs::rename(&fresh, &file)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A home with the usual Claude Code, two more setups of it, Codex and opencode.
    pub fn home(name: &str) -> (Env, PathBuf) {
        let root = std::env::temp_dir().join(format!("mge_agents_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in [
            ".claude/skills",
            "x/claude/a/projects",
            "x/claude/b",
            ".codex",
            ".config/opencode",
            "deep/a/b/c/claude",
            "node_modules/claude",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        fs::write(root.join(".claude.json"), "{\n  \"numStartups\": 1\n}\n").unwrap();
        fs::write(root.join("x/claude/a/.claude.json"), "{}").unwrap();
        fs::write(root.join("x/claude/b/.claude.json"), "{}").unwrap();
        fs::write(root.join("x/claude/b/settings.json"), "{}").unwrap();
        // too deep, and in a folder that is skipped
        fs::write(root.join("deep/a/b/c/claude/.claude.json"), "{}").unwrap();
        fs::write(root.join("deep/a/b/c/claude/settings.json"), "{}").unwrap();
        fs::write(root.join("node_modules/claude/.claude.json"), "{}").unwrap();
        fs::write(root.join("node_modules/claude/settings.json"), "{}").unwrap();
        fs::write(root.join(".codex/config.toml"), "model = \"o\"\n").unwrap();
        let env = Env {
            home: root.clone(),
            ..Env::default()
        };
        (env, root)
    }

    #[test]
    fn every_setup_is_found() {
        let (env, root) = home("detect");
        let targets = detect(&env);
        let homes: Vec<(&str, PathBuf)> = (targets.iter())
            .map(|target| {
                (
                    target.agent,
                    target.home.strip_prefix(&root).unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            homes,
            [
                ("claude", PathBuf::from(".claude")),
                ("claude", PathBuf::from("x/claude/a")),
                ("claude", PathBuf::from("x/claude/b")),
                ("codex", PathBuf::from(".codex")),
                ("opencode", PathBuf::from(".config/opencode")),
            ]
        );
        assert_eq!(
            targets[0].mcp.as_ref().unwrap().0,
            root.join(".claude.json")
        );
        assert_eq!(
            targets[1].mcp.as_ref().unwrap().0,
            root.join("x/claude/a/.claude.json")
        );
        assert_eq!(targets[3].skills, Some(root.join(".agents/skills")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_skill_goes_in_and_out_and_leaves_others_alone() {
        let (env, root) = home("install");
        let targets = detect(&env);
        for target in &targets {
            apply(target, Part::Skill, true, "/bin/mge").unwrap();
            apply(target, Part::Mcp, true, "/bin/mge").unwrap();
        }
        let rows = survey(&targets, "/bin/mge");
        for row in &rows {
            assert_eq!(row.skill, Some(Status::Current), "{:?}", row.target.home);
            assert_eq!(row.mcp, Some(Status::Current), "{:?}", row.target.home);
        }
        assert!(
            root.join(".agents/skills/mge-editor/references/operations.md")
                .is_file()
        );
        let claude = fs::read_to_string(root.join(".claude.json")).unwrap();
        assert!(
            claude.starts_with("{\n  \"numStartups\": 1,\n  \"mcpServers\""),
            "{claude}"
        );
        assert!(root.join(".claude.json.bak").is_file());

        // another editor somewhere else
        let rows = survey(&targets, "/other/mge");
        assert_eq!(rows[0].skill, Some(Status::Outdated));
        assert_eq!(rows[0].mcp, Some(Status::Outdated));

        // a skill of the same name that is not the editor's
        let foreign = root.join("x/claude/b/skills/mge-editor");
        fs::remove_dir_all(&foreign).unwrap();
        fs::create_dir_all(&foreign).unwrap();
        fs::write(foreign.join("SKILL.md"), "---\nname: mge-editor\n---\nmine").unwrap();
        assert!(apply(&targets[2], Part::Skill, true, "/bin/mge").is_err());
        assert!(apply(&targets[2], Part::Skill, false, "/bin/mge").is_err());
        assert!(foreign.join("SKILL.md").is_file());

        for target in &targets[..2] {
            apply(target, Part::Skill, false, "/bin/mge").unwrap();
            apply(target, Part::Mcp, false, "/bin/mge").unwrap();
        }
        let rows = survey(&targets, "/bin/mge");
        assert_eq!(rows[0].skill, Some(Status::Missing));
        assert_eq!(rows[0].mcp, Some(Status::Missing));
        let claude = fs::read_to_string(root.join(".claude.json")).unwrap();
        assert_eq!(
            claude,
            "{\n  \"numStartups\": 1,\n  \"mcpServers\": {}\n}\n"
        );
        let _ = fs::remove_dir_all(root);
    }
}
