//! The texts of a game in every language.
//!
//! A text document is a table of one topic: a key per row, the languages
//! side by side. Wherever a string is shown, `#key` stands for the text of
//! that key in the language in use, `##` writes a plain `#`, and a string
//! that starts with neither is shown as it is.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{ColumnKind, Document, DocumentKind, PropertyValue, TableDef, UiDef, UiWidgetDef};

/// The language a new world is written in.
pub const DEFAULT_LANGUAGE: &str = "en";

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TextDef {
    pub entries: Vec<TextEntry>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TextEntry {
    /// Unique among all text documents of the world.
    pub key: String,
    /// For the translator, never shown.
    pub note: String,
    /// The text by language code. A missing or empty one is not translated.
    pub texts: BTreeMap<String, String>,
}

impl TextEntry {
    /// The text in a language, none when it is not translated.
    pub fn text(&self, language: &str) -> Option<&str> {
        (self.texts.get(language).map(String::as_str)).filter(|text| !text.is_empty())
    }
}

impl TextDef {
    pub fn entry(&self, key: &str) -> Option<&TextEntry> {
        self.entries.iter().find(|entry| entry.key == key)
    }

    /// Adds the texts of one language to `into`. A key that is there
    /// already keeps its text.
    pub fn collect(&self, language: &str, into: &mut LangDef) {
        for entry in &self.entries {
            if let Some(text) = entry.text(language)
                && !into.texts.contains_key(&entry.key)
            {
                into.texts.insert(entry.key.clone(), text.to_owned());
            }
        }
    }
}

impl Document for TextDef {
    const KIND: DocumentKind = DocumentKind::Text;
}

/// Every text of one language, what an exported game reads.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LangDef {
    pub texts: BTreeMap<String, String>,
}

impl Document for LangDef {
    const KIND: DocumentKind = DocumentKind::Lang;
}

/// Path of the texts of a language in an exported world.
pub fn lang_file(language: &str) -> String {
    format!("text/{language}.lang")
}

/// Whether a key is made of letters, digits, `_` and `.` only.
pub fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && (key.chars()).all(|letter| letter.is_alphanumeric() || letter == '_' || letter == '.')
}

/// The key a shown string stands for: `#shop.title` is `shop.title`.
pub fn text_key(shown: &str) -> Option<&str> {
    let key = shown.strip_prefix('#')?;
    valid_key(key).then_some(key)
}

/// A shown string that is no key: `##1` is `#1`, anything else itself.
pub fn literal_text(shown: &str) -> &str {
    match shown.strip_prefix("##") {
        Some(_) => &shown[1..],
        None => shown,
    }
}

impl UiDef {
    /// Calls `visit` for every string the interface shows.
    pub fn visit_texts(&mut self, visit: &mut dyn FnMut(&mut String)) {
        for node in &mut self.nodes {
            if let UiWidgetDef::Text { text } = &mut node.widget {
                visit(text);
            }
            visit(&mut node.tooltip);
        }
    }
}

impl TableDef {
    /// Calls `visit` for every cell of a text column.
    pub fn visit_texts(&mut self, visit: &mut dyn FnMut(&mut String)) {
        let shown: Vec<bool> = (self.columns.iter())
            .map(|column| column.kind == ColumnKind::String)
            .collect();
        for row in &mut self.rows {
            for (cell, shown) in row.cells.iter_mut().zip(&shown) {
                if let (PropertyValue::String(text), true) = (cell, shown) {
                    visit(text);
                }
            }
        }
    }
}
