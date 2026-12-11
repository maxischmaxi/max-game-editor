//! The texts of a game in the data workspace: a row per key, a column
//! per language.

use bevy_egui::egui;
use mge_format::AssetRef;
use mge_runtime::text::native_name;

use crate::state::{Doomed, Editor};
use crate::table_edit::DataState;
use crate::text_edit::{self as edit, NEW_KEY, Rename, TextReport};
use crate::theme::{self, icon};

const HANDLE: f32 = 22.0;
const KEY_WIDTH: f32 = 220.0;
const NOTE_WIDTH: f32 = 160.0;
const TEXT_WIDTH: f32 = 240.0;

/// Codes offered for a new language.
const COMMON: [&str; 16] = [
    "en", "de", "fr", "es", "it", "pt", "pt-BR", "nl", "sv", "pl", "ru", "uk", "tr", "ja", "ko",
    "zh-CN",
];

enum Act {
    Add,
    Delete(usize),
    /// Row, language or none for the note, the new text.
    Cell(usize, Option<String>, String),
    /// A key was typed.
    Key(usize, String),
    /// The answer whether the uses of a key follow its new name.
    Rename(Rename, bool),
    AddLanguage(String),
    RemoveLanguage(usize),
    MoveLanguage(usize, usize),
    AddFont(AssetRef),
    RemoveFont(usize),
    Export,
    Import,
    /// Take the file that waits, with the languages it adds.
    ImportWaiting,
    Check,
}

fn open(editor: &Editor) -> Option<usize> {
    editor.project.text(editor.data.text.as_deref()?)
}

fn show(data: &mut DataState, name: &str) {
    if data.text.as_deref() != Some(name) {
        data.table = None;
        data.row = None;
        data.column = None;
        data.text = Some(name.to_owned());
        data.texts.row = None;
        data.texts.editing = None;
        data.texts.rename = None;
    }
}

fn language_label(code: &str) -> String {
    match native_name(code) {
        "" => code.to_owned(),
        name => format!("{code}  {name}"),
    }
}

/// The text tables of the project, below the tables.
pub fn list(ui: &mut egui::Ui, editor: &mut Editor) {
    theme::section(ui, "Texts");
    if theme::primary_button(ui, icon::PLUS, "New texts").clicked() {
        let name = editor.project.free_text_name("texts");
        match editor.project.add_text(&name, Default::default()) {
            Ok(_) => {
                show(&mut editor.data, &name);
                editor.data.texts.naming = Some((name.clone(), name, true));
            }
            Err(error) => editor.status = format!("could not create the texts: {error}"),
        }
    }
    ui.add_space(4.0);
    let search = editor.data.search.trim().to_lowercase();
    let names: Vec<String> = (editor.project.texts.iter())
        .map(|doc| doc.name.clone())
        .collect();
    enum Wish {
        Rename(usize, String),
        Delete(usize),
    }
    let mut wish = None;
    for (index, name) in names.iter().enumerate() {
        if !name.to_lowercase().contains(&search) {
            continue;
        }
        if let Some((renamed, text, fresh)) = &mut editor.data.texts.naming
            && renamed == name
        {
            match theme::rename_row(ui, 0, text, fresh) {
                Some(true) => {
                    wish = Some(Wish::Rename(index, text.trim().to_owned()));
                    editor.data.texts.naming = None;
                }
                Some(false) => editor.data.texts.naming = None,
                None => {}
            }
            continue;
        }
        let selected = editor.data.text.as_deref() == Some(name);
        let doc = &editor.project.texts[index];
        let label = if doc.dirty {
            format!("{name} *")
        } else {
            name.clone()
        };
        let row = ui.push_id(("texts", index), |ui| {
            theme::list_row(ui, selected, 0, icon::TRANSLATE, &label)
        });
        let row = row.inner;
        let languages = &editor.project.world.languages;
        if (languages.iter()).any(|language| edit::coverage(&doc.def, language) < 1.0) {
            let dot = egui::pos2(row.rect.right() - 10.0, row.rect.center().y);
            ui.painter().circle_filled(dot, 3.0, theme::WARN);
        }
        if row.clicked() {
            show(&mut editor.data, name);
        }
        if row.double_clicked() {
            editor.data.texts.naming = Some((name.clone(), name.clone(), true));
        }
        row.context_menu(|ui| {
            if theme::menu_item(ui, icon::TEXTBOX, "Rename") {
                editor.data.texts.naming = Some((name.clone(), name.clone(), true));
            }
            ui.separator();
            if theme::menu_item(ui, icon::TRASH, "Delete") {
                wish = Some(Wish::Delete(index));
            }
        });
    }
    if names.is_empty() {
        ui.weak("No texts yet. They hold what the player reads, in every language.");
    }
    match wish {
        Some(Wish::Rename(index, name)) if name != names[index] => {
            let open = editor.data.text.as_deref() == Some(&names[index]);
            match editor.project.rename_text(index, &name) {
                Ok(()) => {
                    if open {
                        editor.data.text = Some(name.clone());
                    }
                    editor.status = format!("renamed {} to {name}", names[index]);
                }
                Err(error) => {
                    editor.status = format!("could not rename {}: {error}", names[index]);
                }
            }
        }
        Some(Wish::Delete(index)) => editor.confirm = Some(Doomed::Text(index)),
        _ => {}
    }
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.centered_and_justified(|ui| {
        ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
    });
}

/// The languages of the world and the fonts that show them.
fn languages_menu(ui: &mut egui::Ui, editor: &mut Editor, acts: &mut Vec<Act>) {
    ui.set_min_width(260.0);
    let languages = editor.project.world.languages.clone();
    for (index, code) in languages.iter().enumerate() {
        ui.push_id(("language", index), |ui| {
            ui.horizontal(|ui| {
                ui.label(language_label(code));
                if index == 0 {
                    ui.label(egui::RichText::new("source").color(theme::TEXT_WEAK));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let only = languages.len() == 1;
                    let tip = "Take the language off the game, its translations stay in the files";
                    if ui
                        .add_enabled(!only, egui::Button::new(icon::X))
                        .on_hover_text(tip)
                        .clicked()
                    {
                        acts.push(Act::RemoveLanguage(index));
                    }
                    let last = index + 1 == languages.len();
                    if ui
                        .add_enabled(!last, egui::Button::new(icon::ARROW_DOWN))
                        .clicked()
                    {
                        acts.push(Act::MoveLanguage(index, index + 1));
                    }
                    if ui
                        .add_enabled(index > 0, egui::Button::new(icon::ARROW_UP))
                        .clicked()
                    {
                        acts.push(Act::MoveLanguage(index, index - 1));
                    }
                });
            });
        });
    }
    ui.horizontal(|ui| {
        let state = &mut editor.data.texts;
        theme::text_field(ui, &mut state.language, "code, like ja", 110.0);
        egui::ComboBox::from_id_salt("common languages")
            .selected_text("common")
            .show_ui(ui, |ui| {
                for code in COMMON {
                    if languages.iter().any(|have| have == code) {
                        continue;
                    }
                    if ui.selectable_label(false, language_label(code)).clicked() {
                        state.language = code.to_owned();
                    }
                }
            });
        let code = state.language.trim().to_owned();
        if ui
            .add_enabled(!code.is_empty(), egui::Button::new("Add"))
            .clicked()
        {
            acts.push(Act::AddLanguage(code));
            state.language.clear();
        }
    });
    ui.separator();
    ui.label(egui::RichText::new("Fallback fonts").color(theme::TEXT_WEAK))
        .on_hover_text("Fonts tried in order for signs the font of a text lacks, like Japanese");
    let fonts = editor.project.world.fallback_fonts.clone();
    for (index, font) in fonts.iter().enumerate() {
        ui.push_id(("font", index), |ui| {
            ui.horizontal(|ui| {
                ui.label(font.as_str());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(icon::X).clicked() {
                        acts.push(Act::RemoveFont(index));
                    }
                });
            });
        });
    }
    let free: Vec<&String> = (editor.project.assets.iter())
        .filter(|file| file.ends_with(".ttf") || file.ends_with(".otf"))
        .filter(|file| !fonts.iter().any(|font| font.as_str() == file.as_str()))
        .collect();
    if free.is_empty() && fonts.is_empty() {
        ui.weak("The project has no font files yet.");
    } else if !free.is_empty() {
        egui::ComboBox::from_id_salt("fallback font")
            .selected_text("Add a font")
            .show_ui(ui, |ui| {
                for file in free {
                    if ui.selectable_label(false, file.as_str()).clicked() {
                        acts.push(Act::AddFont(AssetRef::new(file.as_str())));
                    }
                }
            });
    }
}

/// The rows and languages of the open texts.
pub fn grid(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(index) = open(editor) else {
        hint(ui, "Pick texts on the left, or create some.");
        return;
    };
    let mut acts = Vec::new();
    let languages = editor.project.world.languages.clone();
    let source = languages.first().cloned().unwrap_or_default();

    ui.horizontal(|ui| {
        if theme::icon_button(ui, icon::PLUS, "Add a key").clicked() {
            acts.push(Act::Add);
        }
        theme::divider(ui);
        let state = &mut editor.data.texts;
        theme::text_field(ui, &mut state.search, "Search", 180.0);
        theme::icon_toggle(
            ui,
            &mut state.missing_only,
            icon::WARNING,
            "Only keys that lack a text",
        );
        theme::divider(ui);
        let shown = state.preview.clone().unwrap_or_else(|| source.clone());
        egui::ComboBox::from_id_salt("preview language")
            .selected_text(shown.clone())
            .width(70.0)
            .show_ui(ui, |ui| {
                for code in &languages {
                    if ui
                        .selectable_label(*code == shown, language_label(code))
                        .clicked()
                    {
                        state.preview = Some(code.clone());
                    }
                }
            })
            .response
            .on_hover_text("Language the interface canvas shows");
        let tip = "Pseudo: stretches the texts of the canvas and puts accents on them";
        theme::icon_toggle(ui, &mut state.pseudo, icon::TEXT_AA, tip);
        theme::divider(ui);
        ui.menu_button("Languages", |ui| languages_menu(ui, editor, &mut acts));
        if ui.button("Import CSV…").clicked() {
            acts.push(Act::Import);
        }
        if ui.button("Export CSV…").clicked() {
            acts.push(Act::Export);
        }
        if ui
            .button("Check")
            .on_hover_text("Lists what is wrong with the texts")
            .clicked()
        {
            acts.push(Act::Check);
        }
        theme::divider(ui);
        let def = &editor.project.texts[index].def;
        let mut readout = match def.entries.len() {
            1 => "1 key".to_owned(),
            count => format!("{count} keys"),
        };
        for code in languages.iter().skip(1) {
            let done = (edit::coverage(def, code) * 100.0).floor();
            readout.push_str(&format!(", {code} {done} %"));
        }
        ui.label(egui::RichText::new(readout).color(theme::TEXT_WEAK));
    });
    ui.add_space(4.0);

    if let Some((_, added)) = &editor.data.texts.import {
        let added = added.join(", ");
        let mut answer = None;
        ui.horizontal(|ui| {
            let text = format!("The file has languages the world lacks: {added}.");
            ui.label(theme::with_icon(icon::WARNING, &text, theme::WARN));
            if ui.button("Add them and import").clicked() {
                answer = Some(true);
            }
            if ui.button("Cancel").clicked() {
                answer = Some(false);
            }
        });
        match answer {
            Some(true) => acts.push(Act::ImportWaiting),
            Some(false) => editor.data.texts.import = None,
            None => {}
        }
    }
    if let Some(rename) = editor.data.texts.rename.clone() {
        let mut answer = None;
        ui.horizontal(|ui| {
            let text = format!(
                "#{} is shown by {}. Rename it there too?",
                rename.from,
                rename.uses.join(", ")
            );
            ui.label(text);
            if ui.button("Everywhere").clicked() {
                answer = Some(Some(true));
            }
            if ui.button("Only the key").clicked() {
                answer = Some(Some(false));
            }
            if ui.button("Cancel").clicked() {
                answer = Some(None);
            }
        });
        match answer {
            Some(Some(follow)) => acts.push(Act::Rename(rename, follow)),
            Some(None) => editor.data.texts.rename = None,
            None => {}
        }
    }

    let Editor { project, data, .. } = editor;
    let state = &mut data.texts;
    let def = &project.texts[index].def;
    let search = state.search.trim().to_lowercase();
    let shown: Vec<usize> = (0..def.entries.len())
        .filter(|row| {
            let entry = &def.entries[*row];
            let found = search.is_empty()
                || entry.key.to_lowercase().contains(&search)
                || entry.note.to_lowercase().contains(&search)
                || (entry.texts.values()).any(|text| text.to_lowercase().contains(&search));
            let missing = languages.iter().any(|code| entry.text(code).is_none());
            found && (missing || !state.missing_only)
        })
        .collect();
    let total = HANDLE + KEY_WIDTH + NOTE_WIDTH + TEXT_WIDTH * languages.len() as f32 + 40.0;
    let size = |width: f32| egui::vec2(width, theme::CONTROL);

    egui::ScrollArea::horizontal()
        .id_salt("texts across")
        .show(ui, |ui| {
            ui.set_min_width(total);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let head = |ui: &mut egui::Ui, width: f32, text: &str| {
                    ui.allocate_ui_with_layout(
                        size(width),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(width);
                            ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
                        },
                    );
                };
                ui.add_space(HANDLE);
                head(ui, KEY_WIDTH, "key");
                head(ui, NOTE_WIDTH, "note");
                for code in &languages {
                    head(ui, TEXT_WIDTH, &language_label(code));
                }
            });
            egui::ScrollArea::vertical()
                .id_salt("texts down")
                .auto_shrink(false)
                .show_rows(ui, theme::CONTROL, shown.len(), |ui, range| {
                    ui.set_min_width(total);
                    for at in range {
                        let row = shown[at];
                        let entry = &def.entries[row];
                        let line = ui.push_id(("text row", row), |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let selected = state.row == Some(row);
                                let (mark, handle) =
                                    ui.allocate_exact_size(size(HANDLE), egui::Sense::click());
                                if selected {
                                    ui.painter().rect_filled(mark.shrink(3.0), 3, theme::ACCENT);
                                } else if handle.hovered() {
                                    ui.painter().rect_filled(mark.shrink(3.0), 3, theme::BORDER);
                                }
                                if handle.clicked() {
                                    state.row = Some(row);
                                }
                                handle.context_menu(|ui| {
                                    if theme::menu_item(ui, icon::TRASH, "Delete") {
                                        acts.push(Act::Delete(row));
                                    }
                                });

                                // the key is typed in full before it is taken
                                let typing =
                                    matches!(&state.editing, Some((at, 0, ..)) if *at == row);
                                if typing {
                                    let Some((_, _, text, fresh)) = &mut state.editing else {
                                        return;
                                    };
                                    let field = egui::TextEdit::singleline(text)
                                        .font(egui::TextStyle::Monospace);
                                    let field = ui.add_sized(size(KEY_WIDTH), field);
                                    if std::mem::take(fresh) {
                                        field.request_focus();
                                    } else if ui.input(|input| input.key_pressed(egui::Key::Escape))
                                    {
                                        state.editing = None;
                                    } else if field.lost_focus() {
                                        acts.push(Act::Key(row, text.trim().to_owned()));
                                        state.editing = None;
                                    }
                                } else {
                                    let text = egui::RichText::new(&entry.key).monospace();
                                    let label = egui::Button::new(text)
                                        .frame(false)
                                        .wrap_mode(egui::TextWrapMode::Truncate);
                                    let label = ui
                                        .add_sized(size(KEY_WIDTH), label)
                                        .on_hover_text("Double click to rename the key");
                                    if label.clicked() {
                                        state.row = Some(row);
                                    }
                                    if label.double_clicked() {
                                        state.editing = Some((row, 0, entry.key.clone(), true));
                                    }
                                }

                                let mut note = entry.note.clone();
                                let field = egui::TextEdit::singleline(&mut note);
                                let field = ui.add_sized(size(NOTE_WIDTH), field);
                                if field.gained_focus() {
                                    state.row = Some(row);
                                }
                                if field.changed() {
                                    acts.push(Act::Cell(row, None, note));
                                }

                                let original = entry.text(&source);
                                for code in &languages {
                                    let written =
                                        entry.texts.get(code).cloned().unwrap_or_default();
                                    let wrong = (original.filter(|_| *code != source))
                                        .and_then(|original| edit::mismatch(original, &written))
                                        .filter(|_| !written.is_empty());
                                    if written.contains('\n') {
                                        // more than a line is written in the panel of the row
                                        let text = written.replace('\n', " ↵ ");
                                        let label = egui::Button::new(text)
                                            .frame(false)
                                            .wrap_mode(egui::TextWrapMode::Truncate);
                                        let label =
                                            ui.add_sized(size(TEXT_WIDTH), label).on_hover_text(
                                                "Has several lines, edit it in the Row panel",
                                            );
                                        if label.clicked() {
                                            state.row = Some(row);
                                        }
                                        continue;
                                    }
                                    let mut text = written.clone();
                                    let mut field = egui::TextEdit::singleline(&mut text);
                                    if wrong.is_some() {
                                        field = field
                                            .background_color(theme::DANGER.gamma_multiply(0.25));
                                    } else if written.is_empty() {
                                        field = field
                                            .background_color(theme::WARN.gamma_multiply(0.15))
                                            .hint_text(icon::WARNING);
                                    }
                                    let mut field = ui.add_sized(size(TEXT_WIDTH), field);
                                    if let Some(wrong) = &wrong {
                                        field = field.on_hover_text(format!(
                                            "Values differ from {source}: {wrong}"
                                        ));
                                    }
                                    if field.gained_focus() {
                                        state.row = Some(row);
                                    }
                                    if field.changed() {
                                        acts.push(Act::Cell(row, Some(code.clone()), text));
                                    }
                                }
                            });
                        });
                        let _ = line;
                    }
                });
        });

    apply(editor, index, acts);
    report_window(ui.ctx(), editor);
}

fn apply(editor: &mut Editor, index: usize, acts: Vec<Act>) {
    if acts.is_empty() {
        return;
    }
    // languages and fonts are settings of the world
    let world = editor.project.world.clone();
    for act in acts {
        let Editor { project, data, .. } = editor;
        let state = &mut data.texts;
        match act {
            Act::Add => {
                let row = edit::add_entry(project, index, NEW_KEY, "");
                let key = project.texts[index].def.entries[row].key.clone();
                state.row = Some(row);
                state.search.clear();
                state.missing_only = false;
                state.editing = Some((row, 0, key, true));
            }
            Act::Delete(row) => {
                let key = project.texts[index].def.entries[row].key.clone();
                let uses = edit::uses(project, &key);
                edit::delete_entry(project, index, row);
                state.row = None;
                editor.status = if uses.is_empty() {
                    format!("deleted {key}")
                } else {
                    let more = uses.len().saturating_sub(5);
                    let mut told = uses[..uses.len().min(5)].join(", ");
                    if more > 0 {
                        told.push_str(&format!(" and {more} more"));
                    }
                    format!("deleted {key}, still shown by {told} (Ctrl+Z brings it back)")
                };
            }
            Act::Cell(row, language, text) => {
                edit::set_cell(project, index, row, language.as_deref(), &text);
            }
            Act::Key(row, key) => {
                let Some(from) = project.texts[index]
                    .def
                    .entries
                    .get(row)
                    .map(|e| e.key.clone())
                else {
                    continue;
                };
                if from == key {
                    continue;
                }
                if let Some(problem) = edit::key_problem(project, index, row, &key) {
                    editor.status = problem;
                    continue;
                }
                let uses = edit::uses(project, &from);
                if uses.is_empty() {
                    let _ = edit::rename_key(project, index, row, &key, false);
                } else {
                    state.rename = Some(Rename {
                        row,
                        from,
                        to: key,
                        uses,
                    });
                }
            }
            Act::Rename(rename, follow) => {
                state.rename = None;
                editor.status =
                    match edit::rename_key(project, index, rename.row, &rename.to, follow) {
                        Ok(0) => format!("renamed {} to {}", rename.from, rename.to),
                        Ok(changed) => format!(
                            "renamed {} to {} in {changed} more documents",
                            rename.from, rename.to
                        ),
                        Err(problem) => problem,
                    };
            }
            Act::AddLanguage(code) => {
                if !edit::add_language(project, &code) {
                    editor.status = format!("the world has the language {code} already");
                }
            }
            Act::RemoveLanguage(at) => {
                let code = project.world.languages[at].clone();
                edit::remove_language(project, at);
                if state.preview.as_deref() == Some(&code) {
                    state.preview = None;
                }
                editor.status = format!("removed {code}, its translations stay in the files");
            }
            Act::MoveLanguage(from, to) => edit::move_language(project, from, to),
            Act::AddFont(font) => {
                project.world.fallback_fonts.push(font);
                project.world_dirty = true;
            }
            Act::RemoveFont(at) => {
                project.world.fallback_fonts.remove(at);
                project.world_dirty = true;
            }
            Act::Export => {
                let doc = &project.texts[index];
                let file = rfd::FileDialog::new()
                    .set_title("Export Texts")
                    .set_file_name(format!("{}.csv", doc.name))
                    .add_filter("CSV", &["csv"])
                    .save_file();
                if let Some(file) = file {
                    let csv = edit::write_csv(&doc.def, &project.world.languages);
                    editor.status = match std::fs::write(&file, csv) {
                        Ok(()) => format!("wrote {}", file.display()),
                        Err(error) => format!("could not write {}: {error}", file.display()),
                    };
                }
            }
            Act::Import => {
                let file = rfd::FileDialog::new()
                    .set_title("Import Texts")
                    .add_filter("CSV", &["csv"])
                    .pick_file();
                let Some(file) = file else {
                    continue;
                };
                let rows = std::fs::read_to_string(&file)
                    .map_err(|error| error.to_string())
                    .and_then(|text| edit::read_csv(&text));
                let read = rows.and_then(|rows| Ok((edit::csv_languages(&rows)?, rows)));
                match read {
                    Ok((found, rows)) => {
                        let added: Vec<String> = (found.into_iter())
                            .filter(|code| !project.world.languages.contains(code))
                            .collect();
                        state.import = Some((rows, added.clone()));
                        if added.is_empty() {
                            import(editor, index);
                        }
                    }
                    Err(problem) => {
                        editor.status = format!("could not read {}: {problem}", file.display());
                    }
                }
            }
            Act::ImportWaiting => import(editor, index),
            Act::Check => state.report = Some(edit::check_texts(project)),
        }
    }
    editor.record_world(world);
}

/// Takes the CSV that waits into the open texts.
fn import(editor: &mut Editor, index: usize) {
    let Some((rows, added)) = editor.data.texts.import.take() else {
        return;
    };
    let project = &mut editor.project;
    // a file that is wrong half way changes nothing
    let mut def = project.texts[index].def.clone();
    match edit::import_csv(&mut def, &rows) {
        Ok(done) => {
            for code in &added {
                edit::add_language(project, code);
            }
            let doc = &mut project.texts[index];
            if def != doc.def {
                doc.checkpoint(false);
                doc.def = def;
                doc.touch();
            }
            editor.status = done.told();
        }
        Err(problem) => editor.status = format!("nothing imported: {problem}"),
    }
}

/// Runs the check and shows what it found.
pub fn check(editor: &mut Editor) {
    editor.data.texts.report = Some(edit::check_texts(&editor.project));
}

fn report_lines(report: &TextReport) -> Vec<(bool, String)> {
    let mut lines = Vec::new();
    for key in &report.duplicate {
        lines.push((true, format!("{key} is in more than one document")));
    }
    for (key, place) in &report.unknown {
        lines.push((true, format!("{place} shows #{key}, which no texts have")));
    }
    for (key, language, what) in &report.mismatched {
        lines.push((true, format!("{key} in {language}: {what}")));
    }
    for line in report.missing_lines() {
        lines.push((true, line));
    }
    for key in &report.unused {
        lines.push((false, format!("{key} is shown by no interface or table")));
    }
    lines
}

/// What the last check found, as a window.
pub fn report_window(ctx: &egui::Context, editor: &mut Editor) {
    let Some(report) = &editor.data.texts.report else {
        return;
    };
    let mut open = true;
    egui::Window::new("Text Check")
        .open(&mut open)
        .default_width(420.0)
        .show(ctx, |ui| {
            let lines = report_lines(report);
            if report.is_clean() {
                ui.label("Every key is known, used and translated.");
                return;
            }
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    for (bad, line) in &lines {
                        if *bad {
                            ui.label(theme::with_icon(icon::WARNING, line, theme::WARN));
                        } else {
                            ui.label(egui::RichText::new(line).color(theme::TEXT_WEAK));
                        }
                    }
                });
        });
    if !open {
        editor.data.texts.report = None;
    }
}

/// The selected key with room for long texts, and what shows it.
pub fn entry(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(index) = open(editor) else {
        hint(ui, "No texts are open.");
        return;
    };
    let languages = editor.project.world.languages.clone();
    let row = editor.data.texts.row;
    let def = &editor.project.texts[index].def;
    let Some((row, entry)) = row.and_then(|row| Some((row, def.entries.get(row)?.clone()))) else {
        hint(ui, "Select a key to write its texts.");
        return;
    };
    let mut acts = Vec::new();
    theme::section(ui, "Key");
    ui.label(egui::RichText::new(format!("#{}", entry.key)).monospace())
        .on_hover_text("Write this where the text is shown");
    let mut note = entry.note.clone();
    let width = ui.available_width();
    if theme::text_field(ui, &mut note, "Note for the translator", width).changed() {
        acts.push(Act::Cell(row, None, note));
    }
    let source = languages.first().cloned().unwrap_or_default();
    for code in &languages {
        theme::section(ui, &language_label(code));
        let mut text = entry.texts.get(code).cloned().unwrap_or_default();
        let field = egui::TextEdit::multiline(&mut text)
            .desired_rows(2)
            .desired_width(f32::INFINITY);
        if ui
            .push_id(("text of", code), |ui| ui.add(field))
            .inner
            .changed()
        {
            acts.push(Act::Cell(row, Some(code.clone()), text.clone()));
        }
        if text.is_empty() {
            ui.label(theme::with_icon(
                icon::WARNING,
                "not translated",
                theme::WARN,
            ));
        } else if *code != source
            && let Some(wrong) = entry
                .text(&source)
                .and_then(|from| edit::mismatch(from, &text))
        {
            ui.label(theme::with_icon(icon::WARNING, &wrong, theme::DANGER));
        }
    }
    theme::section(ui, "Shown by");
    let uses = edit::uses(&editor.project, &entry.key);
    if uses.is_empty() {
        ui.weak("No interface and no table. Code may still ask for it.");
    }
    for place in uses.iter().take(5) {
        ui.label(place);
    }
    if uses.len() > 5 {
        ui.weak(format!("and {} more", uses.len() - 5));
    }
    ui.add_space(8.0);
    if ui.button("Delete key").clicked() {
        acts.push(Act::Delete(row));
    }
    apply(editor, index, acts);
}
