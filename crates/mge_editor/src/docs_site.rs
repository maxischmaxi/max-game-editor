//! The documentation site: the pages of `docs/` and a reference of every
//! operation, written as static HTML by `mge_editor docs-site <folder>`.
//! The pages are compiled in, the reference comes from the operations
//! themselves, so the site never lags behind the editor.

use std::{fmt::Write as _, fs, path::Path};

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use serde_json::{Map, Value};

use crate::ops::{self, OpSpec};

/// The pages in the order of the navigation: file name, title, markdown.
const PAGES: &[(&str, &str, &str)] = &[
    ("index", "Overview", include_str!("../../../docs/index.md")),
    (
        "start",
        "Getting started",
        include_str!("../../../docs/start.md"),
    ),
    (
        "game",
        "A game on the engine",
        include_str!("../../../docs/game.md"),
    ),
    ("builds", "Builds", include_str!("../../../docs/builds.md")),
    (
        "agents",
        "Commands and agents",
        include_str!("../../../docs/agents.md"),
    ),
    ("operations", "Operations", ""),
    (
        "mods",
        "Mods and plugins",
        include_str!("../../../docs/mods.md"),
    ),
];

const STYLE: &str = include_str!("docs_site.css");

/// Writes the site into `folder` and answers with the number of pages.
pub fn write(folder: &Path) -> std::io::Result<usize> {
    fs::create_dir_all(folder)?;
    fs::write(folder.join("style.css"), STYLE)?;
    for (file, title, markdown) in PAGES {
        let markdown = match *file {
            "operations" => operations(),
            _ => (*markdown).to_owned(),
        };
        fs::write(
            folder.join(format!("{file}.html")),
            page(file, title, &markdown),
        )?;
    }
    Ok(PAGES.len())
}

/// One page: the navigation and the markdown as HTML.
fn page(file: &str, title: &str, markdown: &str) -> String {
    let mut nav = String::new();
    for (other, name, _) in PAGES {
        let current = if *other == file {
            " aria-current=\"page\""
        } else {
            ""
        };
        let _ = write!(
            nav,
            "<a href=\"{other}.html\"{current}>{}</a>",
            escape(name)
        );
        nav.push('\n');
    }
    let options = Options::ENABLE_TABLES | Options::ENABLE_HEADING_ATTRIBUTES;
    let mut body = String::new();
    html::push_html(
        &mut body,
        with_anchors(Parser::new_ext(markdown, options)).into_iter(),
    );
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{} · max game editor</title>\n<link rel=\"stylesheet\" href=\"style.css\">\n\
         </head>\n<body>\n<nav>\n<p class=\"brand\">max game editor</p>\n{nav}</nav>\n\
         <main>\n{body}</main>\n</body>\n</html>\n",
        escape(title)
    )
}

/// Gives headings without an id one made from their text, so they can be linked.
fn with_anchors<'a>(parser: Parser<'a>) -> Vec<Event<'a>> {
    let mut events: Vec<Event<'a>> = parser.collect();
    let mut index = 0;
    while index < events.len() {
        if let Event::Start(Tag::Heading { id: None, .. }) = &events[index] {
            let mut text = String::new();
            for event in &events[index + 1..] {
                match event {
                    Event::End(TagEnd::Heading(_)) => break,
                    Event::Text(part) | Event::Code(part) => text.push_str(part),
                    _ => {}
                }
            }
            if let Event::Start(Tag::Heading { id, .. }) = &mut events[index] {
                *id = Some(slug(&text).into());
            }
        }
        index += 1;
    }
    events
}

/// The anchor of a heading: lower case, words joined by `-`.
pub fn slug(text: &str) -> String {
    let mut slug = String::new();
    for letter in text.chars() {
        if letter.is_alphanumeric() {
            slug.extend(letter.to_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_end_matches('-').to_owned()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The reference of the operations as markdown, by group.
pub fn operations() -> String {
    let mut text = String::from(
        "# Operations\n\nEvery operation is a command, `mge_editor <group> <command> --<argument> \
         <value>`, and a tool of the same name for agents, see [commands and agents](agents.html). \
         Marks: *window* needs an editor with a window on the project, *reads* changes nothing, \
         *destroys* removes something.\n\n",
    );
    let groups = ops::groups();
    for group in &groups {
        let _ = write!(text, "[{group}](#{}) ", slug(group));
    }
    text.push_str("\n\n");
    for group in groups {
        let _ = writeln!(text, "## {group}\n");
        for spec in ops::all().filter(|spec| spec.group == group) {
            operation(&mut text, spec);
        }
    }
    text
}

fn operation(text: &mut String, spec: &OpSpec) {
    let mut marks = Vec::new();
    if spec.live_only {
        marks.push("*window*");
    }
    if spec.read_only {
        marks.push("*reads*");
    }
    if spec.destructive {
        marks.push("*destroys*");
    }
    let _ = writeln!(
        text,
        "### {} {} {{#{}}}\n\n`{}` · {} {}\n\n{}\n",
        spec.group,
        spec.verb,
        slug(spec.name),
        spec.name,
        spec.title,
        marks.join(" "),
        spec.description
    );
    let arguments = arguments(spec);
    if arguments.is_empty() {
        return;
    }
    text.push_str("| argument | type | what it is |\n| --- | --- | --- |\n");
    for argument in arguments {
        let mut about = cell(&argument.about);
        if argument.required {
            about = format!("**required** {about}");
        }
        let _ = writeln!(
            text,
            "| `{}` | {} | {about} |",
            argument.flag, argument.kind
        );
    }
    text.push('\n');
}

/// One argument of an operation, as a flag of its command.
pub struct Argument {
    pub flag: String,
    pub kind: String,
    pub required: bool,
    pub about: String,
}

pub fn arguments(spec: &OpSpec) -> Vec<Argument> {
    let schema = (spec.input_schema)();
    let none = Map::new();
    let properties = schema["properties"].as_object().unwrap_or(&none);
    let required: Vec<&str> = (schema["required"].as_array())
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    (properties.iter())
        .map(|(name, property)| {
            let kind = (crate::cli::kinds_of(property).iter())
                .filter(|kind| **kind != "null")
                .copied()
                .collect::<Vec<_>>()
                .join(" or ");
            Argument {
                flag: format!("--{}", name.replace('_', "-")),
                kind: if kind.is_empty() { "json".into() } else { kind },
                required: required.contains(&name.as_str()),
                about: property["description"].as_str().unwrap_or_default().into(),
            }
        })
        .collect()
}

/// Text that fits into one cell of a table.
fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_site_has_every_page_and_operation() {
        let folder = std::env::temp_dir().join(format!("mge-docs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        assert_eq!(write(&folder).unwrap(), PAGES.len());
        assert!(folder.join("style.css").is_file());
        let reference = fs::read_to_string(folder.join("operations.html")).unwrap();
        for spec in ops::all() {
            let anchor = format!("id=\"{}\"", slug(spec.name));
            assert!(reference.contains(&anchor), "{} has no heading", spec.name);
        }
        assert!(reference.contains("<table>"));
        let mods = fs::read_to_string(folder.join("mods.html")).unwrap();
        assert!(mods.contains("<h2 id=\"plugins\">Plugins</h2>"));
        assert!(mods.contains("href=\"mods.html\" aria-current=\"page\""));
        // every link between pages leads to a page
        for (file, _, _) in PAGES {
            let html = fs::read_to_string(folder.join(format!("{file}.html"))).unwrap();
            for link in html.split("href=\"").skip(1) {
                let target = &link[..link.find('"').unwrap()];
                let target = target.split('#').next().unwrap();
                if target.is_empty() || target.starts_with("http") {
                    continue;
                }
                assert!(folder.join(target).is_file(), "{file} links to {target}");
            }
        }
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn slugs_are_plain() {
        assert_eq!(slug("Mods and plugins"), "mods-and-plugins");
        assert_eq!(slug("entity_create"), "entity-create");
        assert_eq!(slug("`MGE_MODS` (env)"), "mge-mods-env");
    }
}
