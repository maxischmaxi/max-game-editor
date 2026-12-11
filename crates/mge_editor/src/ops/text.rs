//! Keys and languages of the text documents, changed one by one.

use mge_format::{TextDef, TextEntry, valid_key};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

use super::{Ctx, OpError, OpResult, OpSpec, Reply, doc_edit::put, done, object, parse};
use crate::text_edit;

pub const OPS: &[OpSpec] = &[OpSpec {
    name: "text_edit",
    group: "text",
    verb: "edit",
    title: "Change keys and translations of a text document",
    description: "Changes a text document step by step, none stays when one fails. A step is an \
                  object with `do`: add {key, texts, note} adds a key at the end, set {key, \
                  texts, note} writes texts by language code (an empty one takes it away), \
                  remove {key}, rename {key, to, follow} (with follow every \"#old\" shown by an \
                  interface or a table becomes \"#new\"), language_add {language}, \
                  language_remove {language} (its texts stay in the files) and language_move \
                  {language, to}. Keys are made of letters, digits, _ and . and are unique among \
                  all text documents. The first language of the world is the one texts are \
                  written in, interfaces and tables show a key as \"#key\". texts_check finds \
                  what is missing.",
    input_schema: || {
        object(
            json!({
                "name": {"type": "string", "description": "The text document."},
                "steps": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "do": {"type": "string", "enum": ["add", "set", "remove", "rename", "language_add", "language_remove", "language_move"]},
                            "key": {"type": "string"},
                            "texts": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Text by language code, like {\"en\": \"Shop\"}."},
                            "note": {"type": "string", "description": "For the translator."},
                            "to": {"type": ["string", "integer"], "description": "New key, or new place of a language."},
                            "follow": {"type": "boolean"},
                            "language": {"type": "string"},
                        },
                        "required": ["do"],
                    },
                },
            }),
            &["name", "steps"],
        )
    },
    live_only: false,
    read_only: false,
    destructive: false,
    run: done!(text_edit),
}];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextEdit {
    name: String,
    steps: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    Add {
        key: String,
        #[serde(default)]
        texts: BTreeMap<String, String>,
        note: Option<String>,
    },
    Set {
        key: String,
        #[serde(default)]
        texts: BTreeMap<String, String>,
        note: Option<String>,
    },
    Remove {
        key: String,
    },
    Rename {
        key: String,
        to: String,
        #[serde(default)]
        follow: bool,
    },
    LanguageAdd {
        language: String,
    },
    LanguageRemove {
        language: String,
    },
    LanguageMove {
        language: String,
        to: usize,
    },
}

/// What the steps change, written when all of them worked.
struct Scratch {
    def: TextDef,
    languages: Vec<String>,
    /// Keys the other text documents have.
    others: Vec<String>,
    /// Keys renamed with `follow`.
    renamed: Vec<(String, String)>,
}

impl Scratch {
    fn row(&self, key: &str) -> Result<usize, OpError> {
        (self.def.entries.iter().position(|entry| entry.key == key))
            .ok_or_else(|| OpError::not_found(format!("the document has no key {key:?}")))
    }

    fn free(&self, key: &str) -> Result<(), OpError> {
        if !valid_key(key) {
            return Err(OpError::invalid(format!(
                "{key:?}: a key is made of letters, digits, _ and ."
            )));
        }
        if self.others.iter().any(|other| other == key)
            || self.def.entries.iter().any(|entry| entry.key == key)
        {
            return Err(OpError::invalid(format!("the key {key:?} is taken")));
        }
        Ok(())
    }

    fn write(&self, entry: &mut TextEntry, texts: BTreeMap<String, String>, note: Option<String>) {
        for (language, text) in texts {
            if text.is_empty() {
                entry.texts.remove(&language);
            } else {
                entry.texts.insert(language, text);
            }
        }
        if let Some(note) = note {
            entry.note = note;
        }
    }

    fn language(&self, code: &str) -> Result<usize, OpError> {
        (self.languages.iter().position(|have| have == code)).ok_or_else(|| {
            OpError::not_found(format!(
                "the world has no language {code:?}, it has: {}",
                self.languages.join(", ")
            ))
        })
    }

    fn step(&mut self, step: Step) -> Result<(), OpError> {
        match step {
            Step::Add { key, texts, note } => {
                self.free(&key)?;
                let mut entry = TextEntry {
                    key,
                    ..Default::default()
                };
                self.write(&mut entry, texts, note);
                self.def.entries.push(entry);
            }
            Step::Set { key, texts, note } => {
                let row = self.row(&key)?;
                let mut entry = std::mem::take(&mut self.def.entries[row]);
                self.write(&mut entry, texts, note);
                self.def.entries[row] = entry;
            }
            Step::Remove { key } => {
                let row = self.row(&key)?;
                self.def.entries.remove(row);
            }
            Step::Rename { key, to, follow } => {
                let row = self.row(&key)?;
                if key != to {
                    self.free(&to)?;
                    self.def.entries[row].key.clone_from(&to);
                    if follow {
                        self.renamed.push((key, to));
                    }
                }
            }
            Step::LanguageAdd { language } => {
                let language = language.trim();
                if language.is_empty() || self.languages.iter().any(|have| have == language) {
                    return Err(OpError::invalid(format!(
                        "the language {language:?} is empty or there already"
                    )));
                }
                self.languages.push(language.to_owned());
            }
            Step::LanguageRemove { language } => {
                let at = self.language(&language)?;
                if self.languages.len() < 2 {
                    return Err(OpError::invalid("the world keeps one language"));
                }
                self.languages.remove(at);
            }
            Step::LanguageMove { language, to } => {
                let at = self.language(&language)?;
                let code = self.languages.remove(at);
                self.languages.insert(to.min(self.languages.len()), code);
            }
        }
        Ok(())
    }
}

/// Points what interfaces and tables show at the renamed keys.
fn follow(ctx: &mut Ctx, renamed: &[(String, String)]) -> Result<Vec<String>, OpError> {
    let swap = |text: &mut String| {
        for (from, to) in renamed {
            if text.strip_prefix('#') == Some(from.as_str()) {
                *text = format!("#{to}");
            }
        }
    };
    let mut changes = Vec::new();
    for doc in &ctx.editor.project.interfaces {
        let mut def = doc.def.clone();
        def.visit_texts(&mut |text| swap(text));
        if def != doc.def {
            changes.push(("interface", doc.name.clone(), serde_json::to_value(&def)));
        }
    }
    for doc in &ctx.editor.project.tables {
        let mut def = doc.def.clone();
        def.visit_texts(&mut |text| swap(text));
        if def != doc.def {
            changes.push(("table", doc.name.clone(), serde_json::to_value(&def)));
        }
    }
    let mut followed = Vec::new();
    for (kind, name, value) in changes {
        let value = value.map_err(|error| OpError::failed(error.to_string()))?;
        put(ctx.editor, kind, &name, value)?;
        followed.push(format!("{kind} {name}"));
    }
    Ok(followed)
}

fn text_edit(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: TextEdit = parse(args)?;
    super::docs::load(&mut ctx.editor.project, "text", &args.name);
    // interfaces and tables are read when a renamed key is followed
    for kind in ["interface", "table"] {
        for name in super::docs::names(&ctx.editor.project, kind).unwrap_or_default() {
            super::docs::load(&mut ctx.editor.project, kind, &name);
        }
    }
    let project = &ctx.editor.project;
    let doc = (project.texts.iter())
        .find(|doc| doc.name == args.name)
        .ok_or_else(|| OpError::not_found(format!("there is no text document {:?}", args.name)))?;
    let others = (project.texts.iter())
        .filter(|other| other.name != args.name)
        .flat_map(|other| other.def.entries.iter().map(|entry| entry.key.clone()))
        .collect();
    let mut scratch = Scratch {
        def: doc.def.clone(),
        languages: project.world.languages.clone(),
        others,
        renamed: Vec::new(),
    };
    for (number, next) in args.steps.into_iter().enumerate() {
        let at = |mut error: OpError| {
            error.message = format!("step {number}: {}", error.message);
            error
        };
        let next: Step = parse(next).map_err(at)?;
        scratch.step(next).map_err(at)?;
    }
    let value = serde_json::to_value(&scratch.def)
        .map_err(|error| OpError::failed(format!("the texts could not be written: {error}")))?;
    let mut changed = put(ctx.editor, "text", &args.name, value)?;
    if scratch.languages != ctx.editor.project.world.languages {
        let before = ctx.editor.project.world.clone();
        ctx.editor.project.world.languages = scratch.languages.clone();
        ctx.editor.record_world(before);
        changed = true;
    }
    let followed = follow(ctx, &scratch.renamed)?;
    let source = text_edit::source_language(&ctx.editor.project);
    let missing: Vec<&str> = (scratch.def.entries.iter())
        .filter(|entry| entry.text(&source).is_none())
        .map(|entry| entry.key.as_str())
        .collect();
    let mut text = format!(
        "{} {:?}, {} keys, languages: {}",
        if changed {
            "changed"
        } else {
            "nothing changed in"
        },
        args.name,
        scratch.def.entries.len(),
        scratch.languages.join(", ")
    );
    if !followed.is_empty() {
        text += &format!(
            "\nthe renamed keys are followed in: {}",
            followed.join(", ")
        );
    }
    if !missing.is_empty() {
        text += &format!("\nwithout a text in {source}: {}", missing.join(", "));
    }
    Ok(Reply::said(
        text,
        json!({
            "name": args.name,
            "changed": changed,
            "keys": scratch.def.entries.len(),
            "languages": scratch.languages,
            "followed": followed,
            "untranslated": missing,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::ops::tests::{editor, run};

    #[test]
    fn keys_are_added_translated_and_renamed() {
        let (mut editor, root) = editor("text_edit");
        run(
            &mut editor,
            "doc_create",
            json!({"kind": "text", "name": "shop"}),
        )
        .unwrap();
        let source = crate::text_edit::source_language(&editor.project);
        let steps = json!([
            {"do": "language_add", "language": "xx"},
            {"do": "add", "key": "shop.title", "texts": {source.clone(): "Shop", "xx": "Laden"}, "note": "header"},
            {"do": "add", "key": "shop.buy"},
            {"do": "set", "key": "shop.buy", "texts": {source.clone(): "Buy"}},
            {"do": "rename", "key": "shop.title", "to": "shop.name", "follow": true},
        ]);
        let reply = run(
            &mut editor,
            "text_edit",
            json!({"name": "shop", "steps": steps}),
        )
        .unwrap();
        assert_eq!(reply.structured["keys"], 2);
        let def = &editor
            .project
            .texts
            .iter()
            .find(|d| d.name == "shop")
            .unwrap()
            .def;
        assert_eq!(def.entries[0].key, "shop.name");
        assert_eq!(def.entries[0].text("xx"), Some("Laden"));
        assert!(editor.project.world.languages.contains(&"xx".to_owned()));

        // a taken key is refused, the earlier step does not stay
        let wrong = json!([{"do": "remove", "key": "shop.buy"}, {"do": "add", "key": "shop.name"}]);
        let Err(error) = run(
            &mut editor,
            "text_edit",
            json!({"name": "shop", "steps": wrong}),
        ) else {
            panic!("a taken key");
        };
        assert!(error.message.starts_with("step 1"), "{}", error.message);
        let def = &editor
            .project
            .texts
            .iter()
            .find(|d| d.name == "shop")
            .unwrap()
            .def;
        assert_eq!(def.entries.len(), 2);
        let _ = std::fs::remove_dir_all(root);
    }
}
