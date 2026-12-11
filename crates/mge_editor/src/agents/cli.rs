//! `mge_editor agents` and `mge_editor skill`.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::{Env, Part, Row, Status, Target, apply, command, detect, skill, survey};

const USAGE: i32 = 2;
const FAILED: i32 = 1;

const HELP: &str = "\
mge_editor agents [list] [--json]           the coding agents found and what they have
mge_editor agents install [what] [which…]   gives them the skill and the server
mge_editor agents remove [what] [which…]    takes both out again
mge_editor skill write <folder>             writes the skill into <folder>/mge-editor

what: --skill, --mcp, or both when neither is given
which: a number or agent of the list (claude, codex, …) or a folder, all when none is given";

pub fn agents(args: &[String]) -> i32 {
    let verb = args.first().map(String::as_str).unwrap_or("list");
    let rest = if args.is_empty() { args } else { &args[1..] };
    if verb == "--json" {
        return list(true);
    }
    match verb {
        "list" => list(rest.iter().any(|arg| arg == "--json")),
        "install" => change(rest, true),
        "remove" => change(rest, false),
        "help" | "--help" | "-h" => {
            println!("{HELP}");
            0
        }
        other => {
            eprintln!("mge_editor agents has no {other}\n\n{HELP}");
            USAGE
        }
    }
}

pub fn skill(args: &[String]) -> i32 {
    match args {
        [verb, folder] if verb == "write" => {
            let skills = Path::new(folder);
            let target = Target {
                agent: "folder",
                title: "Skills folder",
                home: skills.into(),
                skills: Some(skills.into()),
                mcp: None,
                args: &[],
            };
            match apply(&target, Part::Skill, true, &command()) {
                Ok(()) => {
                    println!("{}", skills.join(skill::NAME).display());
                    0
                }
                Err(error) => {
                    eprintln!("{error}");
                    FAILED
                }
            }
        }
        _ => {
            eprintln!("{HELP}");
            USAGE
        }
    }
}

fn targets() -> Option<(Env, Vec<Target>)> {
    let extra = crate::settings::Settings::load().agent_dirs;
    let env = Env::current(&extra)?;
    let targets = detect(&env);
    Some((env, targets))
}

fn list(as_json: bool) -> i32 {
    let Some((env, targets)) = targets() else {
        eprintln!("there is no home folder");
        return FAILED;
    };
    let exe = command();
    let rows = survey(&targets, &exe);
    if as_json {
        let rows: Vec<_> = (rows.iter().enumerate())
            .map(|(index, row)| {
                json!({
                    "number": index + 1,
                    "agent": row.target.agent,
                    "title": row.target.title,
                    "home": row.target.home,
                    "skills": row.target.skills,
                    "skill": row.skill.as_ref().map(Status::text),
                    "mcp_file": row.target.mcp.as_ref().map(|(file, _)| file),
                    "mcp": row.mcp.as_ref().map(Status::text),
                })
            })
            .collect();
        let answer = json!({"command": exe, "agents": rows});
        println!(
            "{}",
            serde_json::to_string_pretty(&answer).unwrap_or_default()
        );
        return 0;
    }
    if rows.is_empty() {
        println!("no coding agents found");
        return 0;
    }
    println!(
        "{:>2}  {:<12} {:<36} {:<14} mcp",
        "", "agent", "folder", "skill"
    );
    for (index, row) in rows.iter().enumerate() {
        let text = |status: &Option<Status>| status.as_ref().map_or("-".into(), Status::text);
        println!(
            "{:>2}  {:<12} {:<36} {:<14} {}",
            index + 1,
            row.target.title,
            short(&env, &row.target.home),
            text(&row.skill),
            text(&row.mcp),
        );
    }
    println!("\nthe skill and the server start {exe}");
    0
}

fn change(args: &[String], on: bool) -> i32 {
    let mut parts = Vec::new();
    let mut which = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--skill" => parts.push(Part::Skill),
            "--mcp" => parts.push(Part::Mcp),
            flag if flag.starts_with('-') => {
                eprintln!("{flag} is not a flag of agents\n\n{HELP}");
                return USAGE;
            }
            _ => which.push(arg.as_str()),
        }
    }
    if parts.is_empty() {
        parts = vec![Part::Skill, Part::Mcp];
    }
    let Some((env, targets)) = targets() else {
        eprintln!("there is no home folder");
        return FAILED;
    };
    let mut chosen = Vec::new();
    for wish in &which {
        let found: Vec<&Target> = (targets.iter().enumerate())
            .filter(|(index, target)| picks(wish, *index, target))
            .map(|(_, target)| target)
            .collect();
        if found.is_empty() {
            eprintln!("no agent is {wish}, see mge_editor agents list");
            return USAGE;
        }
        chosen.extend(found);
    }
    if which.is_empty() {
        chosen.extend(targets.iter());
    }
    let exe = command();
    let mut failed = false;
    let mut done: Vec<(Part, PathBuf)> = Vec::new();
    for target in chosen {
        for &part in &parts {
            let place = match part {
                Part::Skill => target.skills.clone(),
                Part::Mcp => target.mcp.as_ref().map(|(file, _)| file.clone()),
            };
            // agents that share a folder get it once
            let Some(place) = place else { continue };
            if done.contains(&(part, place.clone())) {
                continue;
            }
            done.push((part, place.clone()));
            let what = match part {
                Part::Skill => "skill",
                Part::Mcp => "server",
            };
            match apply(target, part, on, &exe) {
                Ok(()) => println!("{} {what}: {}", target.title, short(&env, &place)),
                Err(error) => {
                    failed = true;
                    eprintln!("{} {what}: {error}", target.title);
                }
            }
        }
    }
    if failed { FAILED } else { 0 }
}

fn picks(wish: &str, index: usize, target: &Target) -> bool {
    if wish
        .parse::<usize>()
        .is_ok_and(|number| number == index + 1)
        || wish == target.agent
    {
        return true;
    }
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    real(Path::new(wish)) == real(&target.home)
}

fn short(env: &Env, path: &Path) -> String {
    match path.strip_prefix(&env.home) {
        Ok(inside) => format!("~/{}", inside.display()),
        Err(_) => path.display().to_string(),
    }
}

/// What the rows say about a target, for the settings.
pub fn summary(rows: &[Row]) -> usize {
    (rows.iter())
        .filter(|row| row.skill == Some(Status::Outdated) || row.mcp == Some(Status::Outdated))
        .count()
}
