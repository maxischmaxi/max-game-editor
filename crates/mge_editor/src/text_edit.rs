//! Editing the text tables of a project: keys, their uses, CSV and the
//! check of what is missing.

use std::collections::{BTreeMap, BTreeSet};

use mge_format::{TextDef, TextEntry, parse_template, text_key, valid_key};

use crate::project::Project;

/// Key of a row that was just added.
pub const NEW_KEY: &str = "new_key";

/// What the grid of texts shows and has selected.
#[derive(Debug, Clone, Default)]
pub struct TextState {
    /// Selected row, by position in the document.
    pub row: Option<usize>,
    pub search: String,
    pub missing_only: bool,
    /// Language the interface canvas shows, the source one when not set.
    pub preview: Option<String>,
    pub pseudo: bool,
    /// Cell that is edited: row, column, its text and whether it just
    /// opened. Column 0 is the key, 1 the note, then the languages.
    pub editing: Option<(usize, usize, String, bool)>,
    /// Texts of the list that are renamed, the name and whether it just opened.
    pub naming: Option<(String, String, bool)>,
    /// Text of the "add language" field.
    pub language: String,
    /// A rename that waits for the answer whether its uses follow.
    pub rename: Option<Rename>,
    pub report: Option<TextReport>,
    /// CSV whose unknown languages wait to be confirmed.
    pub import: Option<(Vec<Vec<String>>, Vec<String>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rename {
    pub row: usize,
    pub from: String,
    pub to: String,
    pub uses: Vec<String>,
}

/// Names of the values a text takes.
pub fn placeholders(text: &str) -> BTreeSet<String> {
    (parse_template(text).iter())
        .filter_map(|part| part.name().map(str::to_owned))
        .collect()
}

/// Whether a translation takes other values than the source text.
pub fn mismatch(source: &str, translation: &str) -> Option<String> {
    let (wanted, found) = (placeholders(source), placeholders(translation));
    if wanted == found {
        return None;
    }
    let list = |names: Vec<&String>| {
        let names: Vec<String> = names.iter().map(|name| format!("{{{name}}}")).collect();
        names.join(", ")
    };
    let missing: Vec<&String> = wanted.difference(&found).collect();
    let extra: Vec<&String> = found.difference(&wanted).collect();
    let mut told = Vec::new();
    if !missing.is_empty() {
        told.push(format!("missing {}", list(missing)));
    }
    if !extra.is_empty() {
        told.push(format!("unknown {}", list(extra)));
    }
    Some(told.join(", "))
}

/// Every key of the project with the document it is in and its source text.
#[derive(Debug, Clone, Default)]
pub struct KeyIndex {
    pub keys: BTreeMap<String, (usize, String)>,
    /// Name of the document a new key goes into.
    pub first: Option<String>,
}

impl KeyIndex {
    pub fn of(project: &Project) -> Self {
        let source = source_language(project);
        let mut keys = BTreeMap::new();
        for (index, doc) in project.texts.iter().enumerate() {
            for entry in &doc.def.entries {
                let text = entry.text(&source).unwrap_or_default().to_owned();
                keys.entry(entry.key.clone()).or_insert((index, text));
            }
        }
        Self {
            keys,
            first: project.texts.first().map(|doc| doc.name.clone()),
        }
    }

    /// Keys that contain what is typed, with their source text.
    pub fn matching(&self, typed: &str, limit: usize) -> Vec<(&str, &str)> {
        let typed = typed.to_lowercase();
        (self.keys.iter())
            .filter(|(key, _)| key.to_lowercase().contains(&typed))
            .take(limit)
            .map(|(key, (_, text))| (key.as_str(), text.as_str()))
            .collect()
    }
}

pub fn source_language(project: &Project) -> String {
    project.world.languages.first().cloned().unwrap_or_default()
}

/// A key no document of the project has yet.
pub fn free_key(project: &Project, base: &str) -> String {
    let taken = |key: &str| {
        (project.texts.iter()).any(|doc| doc.def.entries.iter().any(|entry| entry.key == key))
    };
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|number| format!("{base}_{number}"))
        .find(|key| !taken(key))
        .unwrap_or_default()
}

/// Adds a row at the end. Returns where it is.
pub fn add_entry(project: &mut Project, doc: usize, key: &str, source: &str) -> usize {
    let key = free_key(project, key);
    let language = source_language(project);
    let doc = &mut project.texts[doc];
    doc.checkpoint(false);
    let mut entry = TextEntry {
        key,
        ..Default::default()
    };
    if !source.is_empty() {
        entry.texts.insert(language, source.to_owned());
    }
    doc.def.entries.push(entry);
    doc.touch();
    doc.def.entries.len() - 1
}

pub fn delete_entry(project: &mut Project, doc: usize, row: usize) {
    let doc = &mut project.texts[doc];
    if row < doc.def.entries.len() {
        doc.checkpoint(false);
        doc.def.entries.remove(row);
        doc.touch();
    }
}

/// Writes a note (column 1) or a text of a language.
pub fn set_cell(project: &mut Project, doc: usize, row: usize, language: Option<&str>, text: &str) {
    let doc = &mut project.texts[doc];
    let Some(entry) = doc.def.entries.get(row) else {
        return;
    };
    let old = match language {
        Some(language) => entry.texts.get(language).map_or("", String::as_str),
        None => entry.note.as_str(),
    };
    if old == text {
        return;
    }
    // typing is one step
    doc.checkpoint(true);
    let entry = &mut doc.def.entries[row];
    match language {
        Some(language) if text.is_empty() => {
            entry.texts.remove(language);
        }
        Some(language) => {
            entry.texts.insert(language.to_owned(), text.to_owned());
        }
        None => entry.note = text.to_owned(),
    }
    doc.touch();
}

/// Why a key cannot be named so, none when it can.
pub fn key_problem(project: &Project, doc: usize, row: usize, key: &str) -> Option<String> {
    if !valid_key(key) {
        return Some("a key is made of letters, digits, _ and .".to_owned());
    }
    for (index, other) in project.texts.iter().enumerate() {
        for (at, entry) in other.def.entries.iter().enumerate() {
            if entry.key == key && (index, at) != (doc, row) {
                return Some(format!("\"{}\" has the key \"{key}\" already", other.name));
            }
        }
    }
    None
}

/// Where a key is shown: "interface hud", "table generators".
pub fn uses(project: &Project, key: &str) -> Vec<String> {
    let mut found = Vec::new();
    let is = |text: &mut String| text_key(text) == Some(key);
    for doc in &project.interfaces {
        let mut hit = false;
        doc.def.clone().visit_texts(&mut |text| hit |= is(text));
        if hit {
            found.push(format!("interface {}", doc.name));
        }
    }
    for doc in &project.tables {
        let mut hit = false;
        doc.def.clone().visit_texts(&mut |text| hit |= is(text));
        if hit {
            found.push(format!("table {}", doc.name));
        }
    }
    found
}

/// Renames a key. With `follow` every `#old` shown by an interface or a
/// table becomes `#new`. Returns how many documents were changed.
pub fn rename_key(
    project: &mut Project,
    doc: usize,
    row: usize,
    to: &str,
    follow: bool,
) -> Result<usize, String> {
    if let Some(problem) = key_problem(project, doc, row, to) {
        return Err(problem);
    }
    let Some(from) = (project.texts[doc].def.entries.get(row)).map(|entry| entry.key.clone())
    else {
        return Err("the row is gone".to_owned());
    };
    if from == to {
        return Ok(0);
    }
    let texts = &mut project.texts[doc];
    texts.checkpoint(false);
    texts.def.entries[row].key = to.to_owned();
    texts.touch();
    if !follow {
        return Ok(0);
    }
    let (old, new) = (format!("#{from}"), format!("#{to}"));
    let mut changed = 0;
    for doc in &mut project.interfaces {
        let mut def = doc.def.clone();
        def.visit_texts(&mut |text| {
            if *text == old {
                text.clone_from(&new);
            }
        });
        if def != doc.def {
            doc.checkpoint(false);
            doc.def = def;
            doc.touch();
            changed += 1;
        }
    }
    for doc in &mut project.tables {
        let mut def = doc.def.clone();
        def.visit_texts(&mut |text| {
            if *text == old {
                text.clone_from(&new);
            }
        });
        if def != doc.def {
            doc.checkpoint(false);
            doc.def = def;
            doc.touch();
            changed += 1;
        }
    }
    Ok(changed)
}

/// Adds a language to the world. Returns whether it was new.
pub fn add_language(project: &mut Project, code: &str) -> bool {
    let code = code.trim();
    if code.is_empty() || project.world.languages.iter().any(|have| have == code) {
        return false;
    }
    project.world.languages.push(code.to_owned());
    project.world_dirty = true;
    true
}

/// Takes a language off the world. Its texts stay in the files.
pub fn remove_language(project: &mut Project, index: usize) {
    if index < project.world.languages.len() && project.world.languages.len() > 1 {
        project.world.languages.remove(index);
        project.world_dirty = true;
    }
}

pub fn move_language(project: &mut Project, from: usize, to: usize) {
    let languages = &mut project.world.languages;
    if from < languages.len() && to < languages.len() && from != to {
        let code = languages.remove(from);
        languages.insert(to, code);
        project.world_dirty = true;
    }
}

/// How much of a document is translated into a language, 0 to 1.
pub fn coverage(def: &TextDef, language: &str) -> f32 {
    if def.entries.is_empty() {
        return 1.0;
    }
    let done = (def.entries.iter()).filter(|entry| entry.text(language).is_some());
    done.count() as f32 / def.entries.len() as f32
}

// CSV as RFC 4180 has it: fields with a comma, a quote or a line break are
// quoted, a quote in them is doubled.

fn csv_field(text: &str, out: &mut String) {
    if text.contains([',', '"', '\n', '\r']) {
        out.push('"');
        out.push_str(&text.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(text);
    }
}

/// A document as CSV: `key,note,<language>…`, one row per key.
pub fn write_csv(def: &TextDef, languages: &[String]) -> String {
    let mut out = String::from("key,note");
    for language in languages {
        out.push(',');
        csv_field(language, &mut out);
    }
    out.push_str("\r\n");
    for entry in &def.entries {
        csv_field(&entry.key, &mut out);
        out.push(',');
        csv_field(&entry.note, &mut out);
        for language in languages {
            out.push(',');
            csv_field(
                entry.texts.get(language).map_or("", String::as_str),
                &mut out,
            );
        }
        out.push_str("\r\n");
    }
    out
}

/// The rows of a CSV text.
pub fn read_csv(text: &str) -> Result<Vec<Vec<String>>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows = Vec::new();
    let (mut row, mut field) = (Vec::new(), String::new());
    let (mut quoted, mut was_quoted) = (false, false);
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '"' if quoted && letters.peek() == Some(&'"') => {
                letters.next();
                field.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if field.is_empty() && !was_quoted => (quoted, was_quoted) = (true, true),
            '"' => return Err(format!("line {}: a quote inside a field", rows.len() + 1)),
            _ if quoted => field.push(letter),
            ',' => {
                row.push(std::mem::take(&mut field));
                was_quoted = false;
            }
            '\r' if letters.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                row.push(std::mem::take(&mut field));
                was_quoted = false;
                // an empty line is no row
                if row.len() > 1 || !row[0].is_empty() {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
            }
            _ => field.push(letter),
        }
    }
    if quoted {
        return Err("a quoted field is never closed".to_owned());
    }
    if !field.is_empty() || was_quoted || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

/// The language columns of a CSV, after `key` and `note`.
pub fn csv_languages(rows: &[Vec<String>]) -> Result<Vec<String>, String> {
    let header = rows.first().ok_or("the file is empty")?;
    let named = |at: usize, name: &str| header.get(at).is_some_and(|field| field.trim() == name);
    if !named(0, "key") || !named(1, "note") {
        return Err("the first line has to start with key,note".to_owned());
    }
    Ok(header[2..]
        .iter()
        .map(|code| code.trim().to_owned())
        .collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Imported {
    pub updated: usize,
    pub added: usize,
    pub unchanged: usize,
}

impl Imported {
    pub fn told(&self) -> String {
        format!(
            "updated {}, added {}, unchanged {}",
            self.updated, self.added, self.unchanged
        )
    }
}

/// Takes the texts of a CSV into a document, by key. Nothing is ever
/// deleted: a key the file lacks stays, an empty field keeps the text.
pub fn import_csv(def: &mut TextDef, rows: &[Vec<String>]) -> Result<Imported, String> {
    let languages = csv_languages(rows)?;
    let mut done = Imported::default();
    for (line, row) in rows.iter().enumerate().skip(1) {
        let key = row[0].trim();
        if !valid_key(key) {
            return Err(format!("line {}: \"{key}\" is no key", line + 1));
        }
        let at = match def.entries.iter().position(|entry| entry.key == key) {
            Some(at) => at,
            None => {
                def.entries.push(TextEntry {
                    key: key.to_owned(),
                    ..Default::default()
                });
                done.added += 1;
                def.entries.len() - 1
            }
        };
        let fresh = at + done.added == def.entries.len() && done.added > 0;
        let entry = &mut def.entries[at];
        let before = entry.clone();
        if let Some(note) = row.get(1).filter(|note| !note.is_empty()) {
            entry.note.clone_from(note);
        }
        for (language, text) in languages.iter().zip(row.iter().skip(2)) {
            if !text.is_empty() {
                entry.texts.insert(language.clone(), text.clone());
            }
        }
        if fresh {
            continue;
        }
        if *entry == before {
            done.unchanged += 1;
        } else {
            done.updated += 1;
        }
    }
    Ok(done)
}

/// What is wrong with the texts of a project.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextReport {
    /// Keys that are shown but that no document has, with where.
    pub unknown: Vec<(String, String)>,
    /// Keys no interface and no table shows. Code may still use them.
    pub unused: Vec<String>,
    /// Keys more than one document has.
    pub duplicate: Vec<String>,
    /// Keys without a text, by language.
    pub missing: BTreeMap<String, Vec<String>>,
    /// Translations that take other values than the source: key, language, what.
    pub mismatched: Vec<(String, String, String)>,
}

impl TextReport {
    pub fn is_clean(&self) -> bool {
        self.unknown.is_empty()
            && self.duplicate.is_empty()
            && self.mismatched.is_empty()
            && self.missing.values().all(Vec::is_empty)
    }

    /// One line per language that lacks texts: "37 missing translations in ja".
    pub fn missing_lines(&self) -> Vec<String> {
        (self.missing.iter())
            .filter(|(_, keys)| !keys.is_empty())
            .map(|(language, keys)| {
                let noun = if keys.len() == 1 {
                    "translation"
                } else {
                    "translations"
                };
                format!("{} missing {noun} in {language}", keys.len())
            })
            .collect()
    }
}

pub fn check_texts(project: &Project) -> TextReport {
    let mut report = TextReport::default();
    let source = source_language(project);
    let mut known = BTreeSet::new();
    for doc in &project.texts {
        for entry in &doc.def.entries {
            if !known.insert(entry.key.clone()) {
                report.duplicate.push(entry.key.clone());
                continue;
            }
            for language in &project.world.languages {
                let missing = report.missing.entry(language.clone()).or_default();
                match (entry.text(language), entry.text(&source)) {
                    (None, _) => missing.push(entry.key.clone()),
                    (Some(text), Some(original)) if *language != source => {
                        if let Some(what) = mismatch(original, text) {
                            report
                                .mismatched
                                .push((entry.key.clone(), language.clone(), what));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let mut used = BTreeSet::new();
    let mut see = |place: String, text: &str| {
        if let Some(key) = text_key(text) {
            used.insert(key.to_owned());
            if !known.contains(key) && !report.unknown.iter().any(|(k, p)| k == key && *p == place)
            {
                report.unknown.push((key.to_owned(), place));
            }
        }
    };
    for doc in &project.interfaces {
        let place = format!("interface {}", doc.name);
        doc.def
            .clone()
            .visit_texts(&mut |text| see(place.clone(), text));
    }
    for doc in &project.tables {
        let place = format!("table {}", doc.name);
        doc.def
            .clone()
            .visit_texts(&mut |text| see(place.clone(), text));
    }
    report.unused = known.difference(&used).cloned().collect();
    report.duplicate.dedup();
    report
}

#[cfg(test)]
mod tests {
    use mge_format::{ColumnDef, ColumnKind, PropertyValue, RowDef, TableDef, UiWidgetDef};

    use super::*;

    fn entry(key: &str, texts: &[(&str, &str)]) -> TextEntry {
        TextEntry {
            key: key.to_owned(),
            note: String::new(),
            texts: (texts.iter())
                .map(|(code, text)| ((*code).to_owned(), (*text).to_owned()))
                .collect(),
        }
    }

    fn project(name: &str) -> Project {
        let dir = std::env::temp_dir().join(format!("mge_text_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut project = Project::open(&dir).unwrap();
        project.world.languages = vec!["en".to_owned(), "de".to_owned()];
        let def = TextDef {
            entries: vec![
                entry("shop.title", &[("en", "Shop"), ("de", "Laden")]),
                entry("shop.buy", &[("en", "Buy {name}"), ("de", "Kaufe {nam}")]),
                entry("shop.old", &[("en", "Old")]),
            ],
        };
        project.add_text("words", def).unwrap();
        let hud = project.add_interface("hud").unwrap();
        let doc = &mut project.interfaces[hud];
        let id = doc.def.free_id();
        let mut node = doc.def.nodes[0].clone();
        (node.id, node.parent) = (id, Some(doc.def.nodes[0].id));
        node.widget = UiWidgetDef::Text {
            text: "#shop.title".to_owned(),
        };
        node.tooltip = "#shop.gone".to_owned();
        doc.def.nodes.push(node);
        let table = TableDef {
            row_type: String::new(),
            columns: vec![ColumnDef {
                name: "label".to_owned(),
                kind: ColumnKind::String,
                doc: String::new(),
            }],
            rows: vec![RowDef {
                id: "mine".to_owned(),
                cells: vec![PropertyValue::String("#shop.title".to_owned())],
            }],
        };
        project.add_table_with("generators", table).unwrap();
        project
    }

    #[test]
    fn placeholder_sets_are_compared() {
        let names = placeholders("Buy {name} for {count|one:# coin|other:# coins} {name:short}");
        assert_eq!(names.into_iter().collect::<Vec<_>>(), ["count", "name"]);
        assert_eq!(mismatch("Buy {name}", "Kaufe {name}"), None);
        assert_eq!(mismatch("Buy {name}", "{name} kaufen"), None);
        let told = mismatch("Buy {name}", "Kaufe {nam}").unwrap();
        assert_eq!(told, "missing {name}, unknown {nam}");
    }

    #[test]
    fn csv_round_trips_quotes_and_newlines() {
        let def = TextDef {
            entries: vec![
                entry("a", &[("en", "plain"), ("de", "with, comma")]),
                entry("b", &[("en", "say \"hi\""), ("de", "two\nlines")]),
                entry("c", &[("de", "")]),
            ],
        };
        let languages = ["en".to_owned(), "de".to_owned()];
        let csv = write_csv(&def, &languages);
        assert!(csv.starts_with("key,note,en,de\r\n"));
        assert!(csv.contains("\"say \"\"hi\"\"\""));
        let rows = read_csv(&csv).unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1], ["a", "", "plain", "with, comma"]);
        assert_eq!(rows[2], ["b", "", "say \"hi\"", "two\nlines"]);
        assert_eq!(rows[3], ["c", "", "", ""]);

        let mut read = TextDef::default();
        import_csv(&mut read, &rows).unwrap();
        assert_eq!(read.entries[1], def.entries[1]);
        assert!(read_csv("key,note\r\n\"open").is_err());
        assert!(read_csv("\u{feff}key,note\nx,y").unwrap()[0][0] == "key");
    }

    #[test]
    fn an_import_never_deletes() {
        let mut def = TextDef {
            entries: vec![
                entry("keep", &[("en", "Keep"), ("de", "Behalten")]),
                entry("change", &[("en", "Change"), ("de", "alt")]),
                entry("same", &[("en", "Same")]),
            ],
        };
        let csv = "key,note,de,ja\nchange,,neu,\nsame,,,\nfresh,a note,frisch,新しい\n";
        let rows = read_csv(csv).unwrap();
        assert_eq!(csv_languages(&rows).unwrap(), ["de", "ja"]);
        let done = import_csv(&mut def, &rows).unwrap();
        assert_eq!((done.updated, done.added, done.unchanged), (1, 1, 1));
        assert_eq!(done.told(), "updated 1, added 1, unchanged 1");
        assert_eq!(def.entries.len(), 4);
        assert_eq!(def.entries[0].text("de"), Some("Behalten"));
        assert_eq!(def.entries[1].text("de"), Some("neu"));
        assert_eq!(
            def.entries[1].text("en"),
            Some("Change"),
            "an empty field keeps the text"
        );
        assert_eq!(def.entries[3].note, "a note");
        assert_eq!(def.entries[3].text("ja"), Some("新しい"));
        assert!(import_csv(&mut def, &read_csv("name,text\na,b").unwrap()).is_err());
    }

    #[test]
    fn renaming_a_key_updates_its_uses() {
        let mut project = project("rename");
        assert_eq!(
            uses(&project, "shop.title"),
            ["interface hud", "table generators"]
        );
        assert!(rename_key(&mut project, 0, 0, "shop.buy", true).is_err());
        assert!(rename_key(&mut project, 0, 0, "no key", true).is_err());
        assert_eq!(rename_key(&mut project, 0, 0, "store.title", true), Ok(2));
        assert_eq!(project.texts[0].def.entries[0].key, "store.title");
        assert!(uses(&project, "shop.title").is_empty());
        assert_eq!(uses(&project, "store.title").len(), 2);
        let cell = &project.tables[0].def.rows[0].cells[0];
        assert_eq!(*cell, PropertyValue::String("#store.title".to_owned()));
        // without following the uses stay as they are
        assert_eq!(rename_key(&mut project, 0, 0, "mall.title", false), Ok(0));
        assert_eq!(uses(&project, "store.title").len(), 2);
    }

    #[test]
    fn the_report_finds_unknown_and_unused_keys() {
        let project = project("report");
        let report = check_texts(&project);
        assert_eq!(
            report.unknown,
            [("shop.gone".to_owned(), "interface hud".to_owned())]
        );
        assert_eq!(report.unused, ["shop.buy", "shop.old"]);
        assert_eq!(report.missing["de"], ["shop.old"]);
        assert!(report.missing["en"].is_empty());
        assert_eq!(report.missing_lines(), ["1 missing translation in de"]);
        assert_eq!(report.mismatched.len(), 1);
        assert_eq!(report.mismatched[0].0, "shop.buy");
        assert!(!report.is_clean());
    }

    #[test]
    fn rows_and_languages_are_edited() {
        let mut project = project("rows");
        let row = add_entry(&mut project, 0, NEW_KEY, "");
        assert_eq!(project.texts[0].def.entries[row].key, "new_key");
        let next = add_entry(&mut project, 0, NEW_KEY, "Hello");
        assert_eq!(project.texts[0].def.entries[next].key, "new_key_2");
        assert_eq!(project.texts[0].def.entries[next].text("en"), Some("Hello"));
        set_cell(&mut project, 0, row, Some("de"), "Hallo");
        set_cell(&mut project, 0, row, None, "greeting");
        assert_eq!(project.texts[0].def.entries[row].text("de"), Some("Hallo"));
        assert_eq!(project.texts[0].def.entries[row].note, "greeting");
        set_cell(&mut project, 0, row, Some("de"), "");
        assert!(!project.texts[0].def.entries[row].texts.contains_key("de"));
        delete_entry(&mut project, 0, row);
        assert_eq!(project.texts[0].def.entries.len(), 4);

        assert!(add_language(&mut project, "ja"));
        assert!(!add_language(&mut project, "ja"));
        move_language(&mut project, 2, 1);
        assert_eq!(project.world.languages, ["en", "ja", "de"]);
        remove_language(&mut project, 1);
        assert_eq!(project.world.languages, ["en", "de"]);
        assert!((coverage(&project.texts[0].def, "de") - 0.5).abs() < 0.01);

        let index = KeyIndex::of(&project);
        assert!(index.keys.contains_key("shop.title"));
        assert_eq!(index.matching("TITLE", 5), [("shop.title", "Shop")]);
        assert_eq!(index.first.as_deref(), Some("words"));
    }
}
