//! Everything the editor warns about, in one list.

use std::collections::HashSet;

use mge_format::{AssetRef, MaterialDef, References};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Ctx, OpResult, OpSpec, Reply, docs, done, object, parse};
use crate::{state::Editor, text_edit, ui};

pub const OPS: &[OpSpec] = &[OpSpec {
    name: "project_check",
    group: "project",
    verb: "check",
    title: "Check the project",
    description: "What the editor warns about, for the whole project in one list: files that \
                  documents name but that are not there, material graphs that do not compile, \
                  animators and behaviors that cannot run, tables, interfaces, skies and texts. \
                  Run it after a change of many steps.",
    input_schema: || {
        object(
            json!({
                "kind": {"type": "string", "enum": docs::KINDS, "description": "Only documents of this kind."},
            }),
            &[],
        )
    },
    live_only: false,
    read_only: true,
    destructive: false,
    run: done!(check),
}];

#[derive(Default)]
struct Found {
    problems: Vec<Value>,
    errors: usize,
}

impl Found {
    fn error(&mut self, kind: &str, doc: &str, text: impl Into<String>) {
        self.errors += 1;
        self.push("error", kind, doc, text.into());
    }

    fn warning(&mut self, kind: &str, doc: &str, text: impl Into<String>) {
        self.push("warning", kind, doc, text.into());
    }

    fn push(&mut self, severity: &str, kind: &str, doc: &str, text: String) {
        self.problems.push(json!({
            "severity": severity,
            "doc": format!("{kind}:{doc}"),
            "text": text,
        }));
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    kind: Option<String>,
}

fn check(ctx: &mut Ctx, args: Value) -> OpResult {
    let Args { kind } = parse(args)?;
    if let Some(kind) = &kind
        && !docs::KINDS.contains(&kind.as_str())
    {
        return Err(docs::unknown_kind(kind));
    }
    let wants = |one: &str| kind.as_deref().is_none_or(|kind| kind == one);
    // graphs are read when they are first needed
    let project = &mut ctx.editor.project;
    for (kind, paths) in [
        ("animator", project.kinds.animators.clone()),
        ("behavior", project.kinds.behaviors.clone()),
        ("clip", project.kinds.clips.clone()),
    ] {
        if wants(kind) {
            for path in paths.iter() {
                docs::load(project, kind, path);
            }
        }
    }
    let editor = &*ctx.editor;
    let mut found = Found::default();
    files(editor, &wants, &mut found);
    contents(editor, &wants, &mut found);
    let lines: Vec<String> = (found.problems.iter())
        .map(|problem| {
            format!(
                "{} {}: {}",
                problem["severity"].as_str().unwrap_or_default(),
                problem["doc"].as_str().unwrap_or_default(),
                problem["text"].as_str().unwrap_or_default()
            )
        })
        .collect();
    let text = if lines.is_empty() {
        "nothing to warn about".to_owned()
    } else {
        lines.join("\n")
    };
    let warnings = found.problems.len() - found.errors;
    Ok(Reply::said(
        text,
        json!({
            "clean": found.problems.is_empty(),
            "errors": found.errors,
            "warnings": warnings,
            "problems": found.problems,
        }),
    ))
}

/// Files that documents name but that are neither on disk nor open.
fn files(editor: &Editor, wants: &dyn Fn(&str) -> bool, found: &mut Found) {
    let project = &editor.project;
    let mut open: HashSet<&str> = HashSet::new();
    open.extend(project.maps.iter().map(|doc| doc.path.as_str()));
    open.extend(project.prefabs.iter().map(|doc| doc.path.as_str()));
    open.extend(project.materials.iter().map(|doc| doc.path.as_str()));
    open.extend(project.tables.iter().map(|doc| doc.path.as_str()));
    open.extend(project.texts.iter().map(|doc| doc.path.as_str()));
    open.extend(project.cues.iter().map(|doc| doc.path.as_str()));
    open.extend(project.effects.iter().map(|doc| doc.path.as_str()));
    open.extend(project.sheets.iter().map(|doc| doc.path.as_str()));
    open.extend(project.interfaces.iter().map(|doc| doc.path.as_str()));
    open.extend(project.clips.iter().map(|doc| doc.path.as_str()));
    open.extend(project.animators.iter().map(|doc| doc.path.as_str()));
    open.extend(project.behaviors.iter().map(|doc| doc.path.as_str()));
    open.extend(project.colliders.iter().map(|doc| doc.path.as_str()));
    open.extend(project.lods.iter().map(|doc| doc.path.as_str()));
    open.extend(project.rigs.iter().map(|doc| doc.path.as_str()));
    let gone = |reference: &AssetRef| {
        // a part of a file is named after a #
        let file = reference.as_str().split('#').next().unwrap_or_default();
        !file.is_empty() && !open.contains(file) && !project.root.join(file).exists()
    };
    let mut scan = |kind: &str, doc: &str, named: Vec<AssetRef>| {
        let mut seen = HashSet::new();
        for reference in named {
            if gone(&reference) && seen.insert(reference.clone()) {
                found.error(
                    kind,
                    doc,
                    format!("names {}, which is not there", reference.as_str()),
                );
            }
        }
    };
    if wants("world") {
        scan("world", "", named(&project.world));
    }
    for (kind, docs) in [("map", &project.maps), ("prefab", &project.prefabs)] {
        if wants(kind) {
            for doc in docs {
                scan(kind, &doc.name, named(&doc.def));
            }
        }
    }
    macro_rules! each {
        ($kind:literal, $list:ident, $name:ident $(. $as_str:ident())?) => {
            if wants($kind) {
                for doc in &project.$list {
                    scan($kind, &doc.$name $(.$as_str())?, named(&doc.def));
                }
            }
        };
    }
    each!("material", materials, name);
    each!("table", tables, name);
    each!("cue", cues, name);
    each!("effect", effects, name);
    each!("sheet", sheets, name);
    each!("interface", interfaces, name);
    each!("clip", clips, path.as_str());
    each!("animator", animators, path.as_str());
    each!("behavior", behaviors, path.as_str());
    each!("collider", colliders, path.as_str());
    each!("lod", lods, path.as_str());
    each!("rig", rigs, path.as_str());
}

fn named<D: References>(def: &D) -> Vec<AssetRef> {
    let mut def = def.clone();
    let mut named = Vec::new();
    def.visit_refs(&mut |reference| named.push(reference.clone()));
    named
}

/// What each kind of document checks of itself.
fn contents(editor: &Editor, wants: &dyn Fn(&str) -> bool, found: &mut Found) {
    let project = &editor.project;
    if wants("material") {
        for doc in &project.materials {
            if let MaterialDef::Graph(graph) = &doc.def
                && let Err(error) = graph.compile()
            {
                found.error("material", &doc.name, error.to_string());
            }
        }
    }
    if wants("animator") {
        for doc in &project.animators {
            if let Err(why) = doc.def.check() {
                found.error("animator", doc.path.as_str(), why);
            }
        }
    }
    if wants("behavior") {
        for doc in &project.behaviors {
            if let Err(why) = doc.def.check() {
                found.error("behavior", doc.path.as_str(), why);
            }
            for why in doc.def.warnings() {
                found.warning("behavior", doc.path.as_str(), why);
            }
        }
    }
    if wants("table") {
        for (index, doc) in project.tables.iter().enumerate() {
            for problem in project.table_problems(index) {
                let text = ui::data::problem_text(&doc.def, &problem);
                found.warning("table", &doc.name, text);
            }
        }
    }
    if wants("interface") {
        for doc in &project.interfaces {
            for (node, text) in ui::ui_nodes::problems(editor, doc) {
                let text = match node {
                    Some(node) => format!("node {node}: {text}"),
                    None => text,
                };
                found.warning("interface", &doc.name, text);
            }
        }
    }
    if wants("map") {
        for doc in &project.maps {
            if let Some(sky) = &doc.def.sky {
                for problem in sky.problems(&doc.def) {
                    let text = ui::sky::problem_text(&problem, sky);
                    found.warning("map", &doc.name, text);
                }
            }
        }
    }
    if wants("text") {
        let report = text_edit::check_texts(project);
        for (key, at) in &report.unknown {
            found.warning(
                "text",
                "",
                format!("{at} shows the key {key}, no text has it"),
            );
        }
        for key in &report.duplicate {
            found.warning(
                "text",
                "",
                format!("the key {key} is in more than one document"),
            );
        }
        for (language, keys) in &report.missing {
            found.warning(
                "text",
                "",
                format!("{} keys have no text in {language}", keys.len()),
            );
        }
        for (key, language, what) in &report.mismatched {
            found.warning("text", "", format!("{key} in {language}: {what}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::{editor, run};

    #[test]
    fn a_new_project_is_clean_and_a_missing_file_is_found() {
        let (mut editor, root) = editor("check");
        let clean = run(&mut editor, "project_check", json!({})).unwrap();
        assert_eq!(clean.structured["errors"], 0, "{}", clean.text);

        run(
            &mut editor,
            "doc_create",
            json!({"kind": "material", "name": "stone"}),
        )
        .unwrap();
        let patch = json!({"Standard": {"base_color_texture": "textures/gone.png"}});
        run(
            &mut editor,
            "doc_update",
            json!({"kind": "material", "name": "stone", "patch": patch}),
        )
        .unwrap();
        let found = run(&mut editor, "project_check", json!({"kind": "material"})).unwrap();
        assert_eq!(found.structured["errors"], 1, "{}", found.text);
        assert!(found.text.contains("textures/gone.png"), "{}", found.text);
        let _ = std::fs::remove_dir_all(root);
    }
}
