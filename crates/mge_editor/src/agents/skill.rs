//! The skill that teaches coding agents to work with the editor.

use std::fmt::Write;

use crate::{docs_site, ops};

pub const NAME: &str = "mge-editor";
/// The line in SKILL.md that marks a skill as written by the editor.
pub const MARK: &str = "generator: mge_editor";

const BODY: &str = include_str!("../../../../docs/skill/SKILL.md");
const REFERENCES: &[(&str, &str)] = &[
    (
        "world-building.md",
        include_str!("../../../../docs/skill/world-building.md"),
    ),
    (
        "documents.md",
        include_str!("../../../../docs/skill/documents.md"),
    ),
    (
        "game-code.md",
        include_str!("../../../../docs/skill/game-code.md"),
    ),
];

const DESCRIPTION: &str = "Build and change game worlds and projects of the max game editor \
(mge) from the command line: maps, terrain, entities, prefabs, lights, materials, tables, \
interfaces, assets and the game crate. Use when a folder has a *.world.ron file, when \
mge or mge_editor is mentioned, or when a level, scene or world is to be built in the editor.";

/// The files of the skill, by their path inside its folder.
pub fn files(exe: &str) -> Vec<(String, String)> {
    let exe = quoted(exe);
    let mut skill = format!(
        "---\nname: {NAME}\ndescription: {DESCRIPTION}\nmetadata:\n  {MARK} {}\n  \
         command: {}\n---\n\n# Max game editor\n\n",
        env!("CARGO_PKG_VERSION"),
        yaml(&exe),
    );
    skill.push_str(&BODY.replace("{{exe}}", &exe));
    let mut files = vec![("SKILL.md".to_owned(), skill)];
    for (name, text) in REFERENCES {
        files.push((format!("references/{name}"), text.replace("{{exe}}", &exe)));
    }
    files.push(("references/operations.md".into(), operations(&exe)));
    files
}

/// Every operation as its command, by group.
fn operations(exe: &str) -> String {
    let mut text = format!(
        "# Operations\n\nEvery operation is a command, `{exe} <group> <command>`, and a tool of \
         the same name under `{exe} mcp`. *window* needs an open editor, *reads* changes \
         nothing, *destroys* removes something.\n"
    );
    for group in ops::groups() {
        let _ = writeln!(text, "\n## {group}");
        for spec in ops::all().filter(|spec| spec.group == group) {
            let mut marks = String::new();
            for (on, mark) in [
                (spec.live_only, " *window*"),
                (spec.read_only, " *reads*"),
                (spec.destructive, " *destroys*"),
            ] {
                if on {
                    marks.push_str(mark);
                }
            }
            let _ = writeln!(
                text,
                "\n### {} {} (`{}`){marks}\n\n{}",
                spec.group, spec.verb, spec.name, spec.description
            );
            let arguments = docs_site::arguments(spec);
            if !arguments.is_empty() {
                text.push('\n');
            }
            for argument in arguments {
                let required = if argument.required { ", required" } else { "" };
                let about = argument.about.replace('\n', " ");
                let _ = writeln!(
                    text,
                    "- `{}` {}{required}: {about}",
                    argument.flag, argument.kind
                );
            }
        }
    }
    text
}

fn quoted(exe: &str) -> String {
    if exe.contains([' ', '\'', '"']) {
        format!("'{}'", exe.replace('\'', r"'\''"))
    } else {
        exe.to_owned()
    }
}

fn yaml(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skill_fits_the_spec_and_names_real_operations() {
        let files = files("/opt/mge/mge_editor");
        let skill = &files[0].1;
        assert!(skill.starts_with("---\nname: mge-editor\n"));
        assert!(DESCRIPTION.len() <= 1024);
        assert!(skill.lines().count() < 500);
        assert!(skill.contains(MARK));
        assert!(!files.iter().any(|(_, text)| text.contains("{{")));

        let names: Vec<&str> = ops::all().map(|spec| spec.name).collect();
        let reference = &files
            .iter()
            .find(|(path, _)| path.ends_with("operations.md"));
        let reference = &reference.unwrap().1;
        for name in &names {
            assert!(reference.contains(&format!("(`{name}`)")), "{name}");
        }
        // every command the texts show is one there is, with flags it has
        let mut wrong = Vec::new();
        for (path, text) in REFERENCES.iter().chain([("SKILL.md", BODY)].iter()) {
            for code in code(text) {
                let words: Vec<&str> = code
                    .trim_start_matches("{{exe}}")
                    .split_whitespace()
                    .collect();
                // `entity *` stands for the whole group
                if words.len() < 2 || !ops::groups().contains(&words[0]) || words[1] == "*" {
                    continue;
                }
                let spec = ops::all().find(|spec| spec.group == words[0] && spec.verb == words[1]);
                let Some(spec) = spec else {
                    wrong.push(format!("{path}: {code}"));
                    continue;
                };
                let flags: Vec<String> = (docs_site::arguments(spec).into_iter())
                    .map(|argument| argument.flag)
                    .collect();
                let global = [
                    "--json",
                    "--args",
                    "--out",
                    "--project",
                    "--no-save",
                    "--help",
                ];
                for word in words.iter().filter(|word| word.starts_with("--")) {
                    if !global.contains(word) && !flags.iter().any(|flag| flag == word) {
                        wrong.push(format!("{path}: {code} has no {word}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The spans and the lines of the blocks of code in markdown.
    fn code(text: &str) -> Vec<&str> {
        let mut found = Vec::new();
        let mut block = false;
        for line in text.lines() {
            if line.starts_with("```") {
                block = !block;
            } else if block {
                found.push(line);
            } else {
                found.extend(line.split('`').skip(1).step_by(2));
            }
        }
        found
    }

    #[test]
    fn a_path_with_spaces_is_quoted() {
        let files = files("/home/a b/mge_editor");
        assert!(files[0].1.contains("'/home/a b/mge_editor' state editor"));
    }
}
