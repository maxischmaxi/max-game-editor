//! The data workspace: the tables of a game, their rows and their curves.

use std::collections::HashMap;
use std::sync::Arc;

use bevy_egui::egui::{self, DragValue};
use mge_format::num::Big;
use mge_format::{AssetRef, ColumnDef, ColumnKind, PropertyValue, TableProblem};

use super::{fields, inspector, numbers};
use crate::project::{Project, TableDoc};
use crate::state::{Doomed, Editor};
use crate::table_edit::{self as edit, DataState};
use crate::theme::{self, icon};

const HANDLE: f32 = 22.0;
const ID_WIDTH: f32 = 150.0;
const COLUMN_WIDTH: f32 = 150.0;
const MIN_WIDTH: f32 = 60.0;
const GAP: f32 = 2.0;
/// Points the curve is drawn with at most.
const SAMPLES: usize = 256;

/// A change to the open table, taken once its panel is drawn.
enum Act {
    AddRow,
    DuplicateRow(usize),
    RemoveRow(usize),
    MoveRow(usize, usize),
    SetId(usize, String),
    SetCell(usize, usize, PropertyValue),
    AddColumn,
    RemoveColumn(usize),
    MoveColumn(usize, isize),
    RenameColumn(usize, String),
    ChangeKind(usize, ColumnKind),
    Describe(usize, String),
    RowType(String),
    MatchType,
    Paste(String),
}

/// Index of the table the workspace shows.
fn open(editor: &Editor) -> Option<usize> {
    let name = editor.data.table.as_deref()?;
    editor.project.table(name)
}

fn show(data: &mut DataState, name: &str) {
    if data.table.as_deref() != Some(name) {
        *data = DataState {
            table: Some(name.to_owned()),
            texts: std::mem::take(&mut data.texts),
            search: std::mem::take(&mut data.search),
            widths: std::mem::take(&mut data.widths),
            levels: data.levels,
            linear: data.linear,
            ..Default::default()
        };
    }
}

fn apply(editor: &mut Editor, acts: Vec<Act>) {
    let Some(index) = open(editor) else {
        return;
    };
    for act in acts {
        let doc = &mut editor.project.tables[index];
        let data = &mut editor.data;
        match act {
            Act::AddRow => data.row = Some(edit::add_row(doc, data.row)),
            Act::DuplicateRow(row) => {
                if let Some(copy) = edit::duplicate_row(doc, row) {
                    data.row = Some(copy);
                }
            }
            Act::RemoveRow(row) => {
                edit::remove_row(doc, row);
                let last = doc.def.rows.len().checked_sub(1);
                data.row = last.map(|last| row.min(last));
            }
            Act::MoveRow(from, to) => {
                edit::move_row(doc, from, to);
                if data.row == Some(from) && to < doc.def.rows.len() {
                    data.row = Some(to);
                }
            }
            Act::SetId(row, id) => {
                if let Some(old) = edit::set_id(doc, row, &id)
                    && !old.is_empty()
                {
                    editor.status =
                        format!("ids are used by saves and code, renamed {old} to {id}");
                }
            }
            Act::SetCell(row, column, value) => {
                if matches!(value, PropertyValue::Float(number) if !number.is_finite()) {
                    editor.status = "could not take the number, it is too big for a float".into();
                } else {
                    edit::set_cell(doc, row, column, value);
                }
            }
            Act::AddColumn => {
                let column = edit::add_column(doc);
                data.column = Some(column);
                data.naming = Some((column, doc.def.columns[column].name.clone(), true));
            }
            Act::RemoveColumn(column) => {
                edit::remove_column(doc, column);
                data.column = None;
            }
            Act::MoveColumn(column, by) => {
                let to = edit::move_column(doc, column, by);
                if data.column == Some(column) {
                    data.column = Some(to);
                }
            }
            Act::RenameColumn(column, name) => {
                if !edit::rename_column(doc, column, &name) {
                    editor.status = format!("could not rename the column, {name} is taken");
                }
            }
            Act::ChangeKind(column, kind) => edit::change_kind(doc, column, kind),
            Act::Describe(column, text) => edit::change(doc, true, |def| {
                if let Some(column) = def.columns.get_mut(column) {
                    column.doc = text;
                }
            }),
            Act::RowType(name) => edit::change(doc, false, |def| def.row_type = name),
            Act::MatchType => {
                let schema = editor.project.schema.as_ref();
                let row = schema.and_then(|schema| schema.row(&doc.def.row_type));
                editor.status = match row {
                    Some(row) => match edit::match_type(doc, row) {
                        0 => format!("the table already fits {}", row.name),
                        count => format!("changed {count} columns to fit {}", row.name),
                    },
                    None => "could not find the row type, refresh the components".into(),
                };
            }
            Act::Paste(text) => {
                let count = edit::paste(doc, &text, data.row);
                if count > 0 {
                    data.row = Some(data.row.map_or(doc.def.rows.len() - 1, |row| row + count));
                    editor.status = format!("pasted {count} rows");
                }
            }
        }
    }
}

/// The problems of every table. Checked again when a table changed.
fn problems(ctx: &egui::Context, project: &Project) -> Arc<Vec<Vec<TableProblem>>> {
    type Kept = (u64, Arc<Vec<Vec<TableProblem>>>);
    let revisions: u64 = project.tables.iter().map(|doc| doc.revision as u64).sum();
    let stamp = revisions + project.revision + ((project.tables.len() as u64) << 48);
    let id = egui::Id::new("table problems");
    if let Some((kept, found)) = ctx.data(|data| data.get_temp::<Kept>(id))
        && kept == stamp
    {
        return found;
    }
    let found: Vec<_> = (0..project.tables.len())
        .map(|index| project.table_problems(index))
        .collect();
    let found = Arc::new(found);
    ctx.data_mut(|data| data.insert_temp::<Kept>(id, (stamp, found.clone())));
    found
}

/// The list of tables.
pub fn tables(ui: &mut egui::Ui, editor: &mut Editor) {
    let width = ui.available_width();
    theme::text_field(ui, &mut editor.data.search, "Search", width);
    ui.add_space(4.0);
    if theme::primary_button(ui, icon::PLUS, "New table").clicked() {
        let name = editor.project.free_table_name("table");
        match editor.project.add_table(&name) {
            Ok(_) => {
                show(&mut editor.data, &name);
                editor.data.renaming = Some((name.clone(), name, true));
            }
            Err(error) => editor.status = format!("could not create the table: {error}"),
        }
    }
    ui.add_space(4.0);

    let problems = problems(ui.ctx(), &editor.project);
    let search = editor.data.search.trim().to_lowercase();
    let names: Vec<String> = editor
        .project
        .tables
        .iter()
        .map(|doc| doc.name.clone())
        .collect();
    enum Wish {
        Rename(usize, String),
        Duplicate(usize),
        Delete(usize),
    }
    let mut wish = None;
    for (index, name) in names.iter().enumerate() {
        if !name.to_lowercase().contains(&search) {
            continue;
        }
        if let Some((renamed, text, fresh)) = &mut editor.data.renaming
            && renamed == name
        {
            match theme::rename_row(ui, 0, text, fresh) {
                Some(true) => {
                    wish = Some(Wish::Rename(index, text.trim().to_owned()));
                    editor.data.renaming = None;
                }
                Some(false) => editor.data.renaming = None,
                None => {}
            }
            continue;
        }
        let selected = editor.data.table.as_deref() == Some(name);
        let dirty = editor.project.tables[index].dirty;
        let label = if dirty {
            format!("{name} *")
        } else {
            name.clone()
        };
        let row = theme::list_row(ui, selected, 0, icon::TABLE, &label);
        if problems.get(index).is_some_and(|found| !found.is_empty()) {
            let dot = egui::pos2(row.rect.right() - 10.0, row.rect.center().y);
            ui.painter().circle_filled(dot, 3.0, theme::WARN);
        }
        if row.clicked() {
            show(&mut editor.data, name);
        }
        if row.double_clicked() {
            editor.data.renaming = Some((name.clone(), name.clone(), true));
        }
        row.context_menu(|ui| {
            if theme::menu_item(ui, icon::TEXTBOX, "Rename") {
                editor.data.renaming = Some((name.clone(), name.clone(), true));
            }
            if theme::menu_item(ui, icon::COPY, "Duplicate") {
                wish = Some(Wish::Duplicate(index));
            }
            ui.separator();
            if theme::menu_item(ui, icon::TRASH, "Delete") {
                wish = Some(Wish::Delete(index));
            }
        });
    }
    if names.is_empty() {
        ui.weak("No tables yet. They hold what a game balances: prices, rates, unlocks.");
    }

    match wish {
        Some(Wish::Rename(index, name)) if name != names[index] => {
            let open = editor.data.table.as_deref() == Some(&names[index]);
            match editor.project.rename_table(index, &name) {
                Ok(()) => {
                    if open {
                        editor.data.table = Some(name.clone());
                    }
                    editor.status = format!("renamed {} to {name}", names[index]);
                }
                Err(error) => {
                    editor.status = format!("could not rename {}: {error}", names[index]);
                }
            }
        }
        Some(Wish::Duplicate(index)) => {
            let name = editor
                .project
                .free_table_name(&format!("{}_copy", names[index]));
            let def = editor.project.tables[index].def.clone();
            match editor.project.add_table_with(&name, def) {
                Ok(_) => show(&mut editor.data, &name),
                Err(error) => editor.status = format!("could not copy the table: {error}"),
            }
        }
        Some(Wish::Delete(index)) => editor.confirm = Some(Doomed::Table(index)),
        _ => {}
    }
    super::texts::list(ui, editor);
}

/// What the cells of a table choose from.
struct Choices<'a> {
    files: &'a [String],
    /// Row ids per table a column points at.
    rows: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Choices<'a> {
    fn new(project: &'a Project, doc: &'a TableDoc) -> Self {
        fn target(kind: &ColumnKind) -> Option<&str> {
            match kind {
                ColumnKind::Row { table } => Some(table),
                ColumnKind::List(item) => target(item),
                _ => None,
            }
        }
        let mut rows = HashMap::new();
        for name in doc.def.columns.iter().filter_map(|c| target(&c.kind)) {
            // no name means the table itself
            let found = if name.is_empty() {
                Some(doc)
            } else {
                project.tables.iter().find(|other| other.name == name)
            };
            if let Some(found) = found {
                rows.entry(name)
                    .or_insert_with(|| found.def.rows.iter().map(|row| &*row.id).collect());
            }
        }
        Self {
            files: &project.assets,
            rows,
        }
    }
}

fn kind_name(kind: &ColumnKind) -> String {
    match kind {
        ColumnKind::Bool => "bool".into(),
        ColumnKind::Int => "int".into(),
        ColumnKind::Float => "float".into(),
        ColumnKind::Big => "big".into(),
        ColumnKind::String => "text".into(),
        ColumnKind::Color => "color".into(),
        ColumnKind::Asset => "asset".into(),
        ColumnKind::Growth => "growth".into(),
        ColumnKind::Enum(_) => "enum".into(),
        ColumnKind::Row { table } if table.is_empty() => "row".into(),
        ColumnKind::Row { table } => format!("row of {table}"),
        ColumnKind::List(item) => format!("list of {}", kind_name(item)),
        ColumnKind::Modifier => "modifier".into(),
    }
}

/// The kinds a column can have, as the entries of a menu.
fn kind_menu(ui: &mut egui::Ui, current: &ColumnKind, tables: &[&str]) -> Option<ColumnKind> {
    let plain = [
        ColumnKind::Bool,
        ColumnKind::Int,
        ColumnKind::Float,
        ColumnKind::Big,
        ColumnKind::String,
        ColumnKind::Color,
        ColumnKind::Asset,
        ColumnKind::Growth,
        ColumnKind::Modifier,
    ];
    let mut picked = None;
    for kind in &plain {
        if ui
            .selectable_label(kind == current, kind_name(kind))
            .clicked()
        {
            picked = Some(kind.clone());
        }
    }
    let names = match current {
        ColumnKind::Enum(names) => names.clone(),
        _ => Vec::new(),
    };
    let is_enum = matches!(current, ColumnKind::Enum(_));
    if ui.selectable_label(is_enum, "enum").clicked() {
        picked = Some(ColumnKind::Enum(names));
    }
    ui.menu_button("row of", |ui| {
        for table in tables {
            if ui.button(*table).clicked() {
                picked = Some(ColumnKind::Row {
                    table: (*table).to_owned(),
                });
            }
        }
    });
    ui.menu_button("list of", |ui| {
        for kind in &plain {
            if ui.button(kind_name(kind)).clicked() {
                picked = Some(ColumnKind::List(Box::new(kind.clone())));
            }
        }
        for table in tables {
            if ui.button(format!("row of {table}")).clicked() {
                let row = ColumnKind::Row {
                    table: (*table).to_owned(),
                };
                picked = Some(ColumnKind::List(Box::new(row)));
            }
        }
    });
    if picked.is_some() {
        ui.close();
    }
    picked.filter(|kind| kind != current)
}

/// A text field that keeps what is typed to itself until it is left.
/// Returns the text once it changed.
fn held_text(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    current: &str,
    width: f32,
    wrong: bool,
) -> Option<String> {
    let id = ui.id().with("held").with(salt);
    let typed: Option<String> = ui.data(|data| data.get_temp(id));
    let mut text = typed.clone().unwrap_or_else(|| current.to_owned());
    let response = ui
        .scope(|ui| {
            let color = if wrong { theme::DANGER } else { theme::BORDER };
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.bg_stroke = egui::Stroke::new(1.0, color);
            widgets.hovered.bg_stroke = egui::Stroke::new(1.0, color);
            ui.add(
                egui::TextEdit::singleline(&mut text)
                    .id(id.with("edit"))
                    .desired_width(width)
                    .background_color(theme::SURFACE)
                    .margin(egui::Margin::symmetric(8, 5)),
            )
        })
        .inner;
    if response.lost_focus() {
        ui.data_mut(|data| data.remove_temp::<String>(id));
        let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
        return (!escaped && text != current).then_some(text);
    }
    if response.has_focus() || typed.is_some() {
        ui.data_mut(|data| data.insert_temp(id, text));
    }
    None
}

/// The widget of one value. `wide` has room for more than a line. `pick` is
/// set when the value asks to be looked at in the side panels.
fn value_ui(
    ui: &mut egui::Ui,
    kind: &ColumnKind,
    value: &PropertyValue,
    choices: &Choices,
    wide: bool,
    pick: &mut bool,
) -> Option<PropertyValue> {
    let mut next = value.clone();
    let width = ui.available_width();
    match (kind, &mut next) {
        (_, PropertyValue::Bool(value)) => {
            theme::switch(ui, value);
        }
        (_, PropertyValue::Int(value)) => {
            ui.add_sized([width, theme::CONTROL - 4.0], DragValue::new(value));
        }
        (_, PropertyValue::Float(value)) => {
            ui.add_sized(
                [width, theme::CONTROL - 4.0],
                DragValue::new(value).speed(0.05),
            );
        }
        (_, PropertyValue::Big(value)) => {
            numbers::big_field(ui, "big", value, width - 16.0);
        }
        (ColumnKind::Row { table }, PropertyValue::String(value)) => {
            let ids = choices.rows.get(table.as_str());
            let missing = !value.is_empty() && ids.is_none_or(|ids| !ids.contains(&value.as_str()));
            let color = if missing { theme::DANGER } else { theme::TEXT };
            let shown = if value.is_empty() {
                "none".to_owned()
            } else {
                value.clone()
            };
            egui::ComboBox::from_id_salt("row")
                .selected_text(egui::RichText::new(shown).color(color))
                .width(width)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(value.is_empty(), "none").clicked() {
                        value.clear();
                    }
                    for id in ids.into_iter().flatten() {
                        if ui.selectable_label(value.as_str() == *id, *id).clicked() {
                            *value = (*id).to_owned();
                        }
                    }
                });
        }
        (_, PropertyValue::String(value)) => {
            theme::text_field(ui, value, "", width - 16.0);
        }
        (_, PropertyValue::Color(value)) => inspector::color(ui, value),
        (_, PropertyValue::Asset(value)) => asset(ui, value, choices.files, width),
        (ColumnKind::Enum(names), PropertyValue::Enum(value)) => {
            egui::ComboBox::from_id_salt("variant")
                .selected_text(value.as_str())
                .width(width)
                .show_ui(ui, |ui| {
                    for name in names {
                        if ui.selectable_label(name == value, name).clicked() {
                            *value = name.clone();
                        }
                    }
                });
        }
        (_, PropertyValue::Growth(value)) if wide => {
            ui.vertical(|ui| numbers::growth_ui(ui, value));
        }
        (_, PropertyValue::Growth(value)) => {
            let text = numbers::growth_summary(value);
            let button = egui::Button::new(text).truncate();
            if ui
                .add_sized([width, theme::CONTROL - 4.0], button)
                .clicked()
            {
                *pick = true;
            }
        }
        (_, PropertyValue::Modifier(value)) if wide => {
            ui.vertical(|ui| numbers::modifier_ui(ui, value));
        }
        (_, PropertyValue::Modifier(value)) => {
            let text = numbers::modifier_summary(value);
            let button = egui::Button::new(text).truncate();
            if ui
                .add_sized([width, theme::CONTROL - 4.0], button)
                .clicked()
            {
                *pick = true;
            }
        }
        (ColumnKind::List(item), PropertyValue::List(items)) if wide => {
            ui.vertical(|ui| {
                let mut gone = None;
                for (index, entry) in items.iter_mut().enumerate() {
                    ui.push_id(index, |ui| {
                        ui.horizontal(|ui| {
                            if theme::icon_button(ui, icon::X, "Remove").clicked() {
                                gone = Some(index);
                            }
                            if let Some(changed) = value_ui(ui, item, entry, choices, true, pick) {
                                *entry = changed;
                            }
                        });
                    });
                }
                if let Some(gone) = gone {
                    items.remove(gone);
                }
                if theme::icon_button(ui, icon::PLUS, "Add an item").clicked() {
                    items.push(item.default_value());
                }
            });
        }
        (_, PropertyValue::List(items)) => {
            let text = match items.len() {
                1 => "1 item".to_owned(),
                count => format!("{count} items"),
            };
            if ui
                .add_sized([width, theme::CONTROL - 4.0], egui::Button::new(text))
                .clicked()
            {
                *pick = true;
            }
        }
        (_, other) => inspector::readout(ui, fields::summary(other)),
    }
    (next != *value).then_some(next)
}

/// A file of the project, picked from a list to search.
fn asset(ui: &mut egui::Ui, value: &mut AssetRef, files: &[String], width: f32) {
    let text = if value.0.is_empty() {
        egui::RichText::new("none").color(theme::TEXT_WEAK)
    } else {
        egui::RichText::new(&value.0)
    };
    let button = egui::Button::new(text).truncate();
    let button = ui.add_sized([width, theme::CONTROL - 4.0], button);
    let picked = fields::search_popup(&button, "none", |search| {
        let found = files
            .iter()
            .filter(|file| file.to_lowercase().contains(search));
        found.map(|file| (file.clone(), file.clone())).collect()
    });
    if let Some(picked) = picked {
        value.0 = picked.unwrap_or_default();
    }
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.centered_and_justified(|ui| {
        ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
    });
}

/// A child that fills `rect` without moving the layout around it.
fn slot(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    salt: impl std::hash::Hash + std::fmt::Debug,
) -> egui::Ui {
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let builder = egui::UiBuilder::new()
        .max_rect(rect.shrink2(egui::vec2(GAP, 0.0)))
        .layout(layout)
        .id_salt(salt);
    let mut child = ui.new_child(builder);
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child
}

/// The rows and columns of the open table.
pub fn grid(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.data.text.is_some() {
        return super::texts::grid(ui, editor);
    }
    let Some(index) = open(editor) else {
        hint(ui, "Pick a table on the left, or create one.");
        return;
    };
    let mut acts = Vec::new();
    let found = problems(ui.ctx(), &editor.project);
    let Editor { project, data, .. } = editor;
    let doc = &project.tables[index];
    let def = &doc.def;
    let tables: Vec<&str> = project.tables.iter().map(|doc| &*doc.name).collect();

    ui.horizontal(|ui| {
        if theme::icon_button(ui, icon::PLUS, "Add a row (Insert)").clicked() {
            acts.push(Act::AddRow);
        }
        if theme::icon_button(ui, icon::COLUMNS, "Add a column").clicked() {
            acts.push(Act::AddColumn);
        }
        theme::divider(ui);
        theme::text_field(ui, &mut data.filter, "Filter", 180.0);
        let count = match def.rows.len() {
            1 => "1 row".to_owned(),
            count => format!("{count} rows"),
        };
        ui.label(egui::RichText::new(count).color(theme::TEXT_WEAK));
        if !def.row_type.is_empty() {
            theme::divider(ui);
            let tip = format!("Gives the table a column per field of {}", def.row_type);
            let button = ui.button("Match game type").on_hover_text(tip);
            if button.clicked() {
                acts.push(Act::MatchType);
            }
        }
    });
    ui.add_space(4.0);

    let widths: Vec<f32> = def
        .columns
        .iter()
        .map(|column| {
            let key = (doc.name.clone(), column.name.clone());
            data.widths.get(&key).copied().unwrap_or(COLUMN_WIDTH)
        })
        .collect();
    let total = HANDLE + ID_WIDTH + widths.iter().sum::<f32>();
    let shown: Vec<usize> = (0..def.rows.len())
        .filter(|row| edit::matches(&def.rows[*row], &data.filter))
        .collect();
    let choices = Choices::new(project, doc);
    let wrong = found.get(index).map(Vec::as_slice).unwrap_or_default();
    let bad_id = |row: usize| {
        wrong.iter().any(|problem| {
            matches!(problem, TableProblem::EmptyId { row: at } | TableProblem::DuplicateId { row: at } if *at == row)
        })
    };

    egui::ScrollArea::horizontal()
        .id_salt("grid across")
        .show(ui, |ui| {
            ui.set_min_width(total);
            header(ui, doc, data, &widths, &tables, &mut acts);
            egui::ScrollArea::vertical()
                .id_salt("grid down")
                .auto_shrink(false)
                .show_rows(ui, theme::CONTROL, shown.len(), |ui, range| {
                    ui.set_min_width(total);
                    for at in range {
                        let row = shown[at];
                        // rows keep their widgets when they move, bad ids fall back to the place
                        let salt = if bad_id(row) {
                            egui::Id::new(("row at", row))
                        } else {
                            egui::Id::new(("row", &def.rows[row].id))
                        };
                        ui.push_id(salt, |ui| {
                            line(
                                ui,
                                doc,
                                data,
                                row,
                                &widths,
                                &choices,
                                bad_id(row),
                                &mut acts,
                            );
                        });
                    }
                });
        });

    keys(ui, doc, data, &mut acts);
    apply(editor, acts);
}

fn header(
    ui: &mut egui::Ui,
    doc: &TableDoc,
    data: &mut DataState,
    widths: &[f32],
    tables: &[&str],
    acts: &mut Vec<Act>,
) {
    let total = HANDLE + ID_WIDTH + widths.iter().sum::<f32>();
    let (bar, _) = ui.allocate_exact_size(egui::vec2(total, theme::CONTROL), egui::Sense::hover());
    ui.painter().rect_filled(bar, 0, theme::SURFACE);
    let font = egui::FontId::proportional(13.0);
    let id_at = egui::pos2(bar.left() + HANDLE + 8.0, bar.center().y);
    ui.painter().text(
        id_at,
        egui::Align2::LEFT_CENTER,
        "id",
        font.clone(),
        theme::TEXT_WEAK,
    );

    let mut left = bar.left() + HANDLE + ID_WIDTH;
    let count = doc.def.columns.len();
    for (index, (column, width)) in doc.def.columns.iter().zip(widths).enumerate() {
        let rect = egui::Rect::from_min_size(
            egui::pos2(left, bar.top()),
            egui::vec2(*width, theme::CONTROL),
        );
        left += width;

        if let Some((naming, text, fresh)) = &mut data.naming
            && *naming == index
        {
            let mut child = slot(ui, rect, ("naming", index));
            let field = theme::text_field(&mut child, text, "", rect.width() - 20.0);
            if std::mem::take(fresh) {
                field.request_focus();
            } else if field.lost_focus() {
                let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
                if !escaped && text.trim() != column.name {
                    acts.push(Act::RenameColumn(index, text.trim().to_owned()));
                }
                data.naming = None;
            }
            continue;
        }

        let cell = ui.interact(rect, ui.id().with(("column", index)), egui::Sense::click());
        let selected = data.column == Some(index);
        if selected {
            ui.painter().rect_filled(rect, 0, theme::ACCENT_SOFT);
        } else if cell.hovered() {
            ui.painter().rect_filled(rect, 0, theme::SURFACE_HOVER);
        }
        let painter = ui
            .painter()
            .with_clip_rect(rect.shrink2(egui::vec2(6.0, 0.0)));
        let name_at = egui::pos2(rect.left() + 8.0, rect.center().y);
        let name = painter.text(
            name_at,
            egui::Align2::LEFT_CENTER,
            &column.name,
            font.clone(),
            theme::TEXT_STRONG,
        );
        painter.text(
            egui::pos2(name.right() + 6.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            kind_name(&column.kind),
            egui::FontId::proportional(11.0),
            theme::TEXT_WEAK,
        );
        if cell.clicked() {
            data.column = Some(index);
        }
        if cell.double_clicked() {
            data.naming = Some((index, column.name.clone(), true));
        }
        let cell = if column.doc.is_empty() {
            cell
        } else {
            cell.on_hover_text(&column.doc)
        };
        cell.context_menu(|ui| {
            if theme::menu_item(ui, icon::TEXTBOX, "Rename") {
                data.naming = Some((index, column.name.clone(), true));
            }
            ui.menu_button("Change kind", |ui| {
                if let Some(kind) = kind_menu(ui, &column.kind, tables) {
                    acts.push(Act::ChangeKind(index, kind));
                }
            });
            if theme::menu_item_enabled(ui, index > 0, icon::ARROW_LEFT, "Move left") {
                acts.push(Act::MoveColumn(index, -1));
            }
            if theme::menu_item_enabled(ui, index + 1 < count, icon::ARROW_RIGHT, "Move right") {
                acts.push(Act::MoveColumn(index, 1));
            }
            ui.separator();
            if theme::menu_item(ui, icon::TRASH, "Delete column") {
                acts.push(Act::RemoveColumn(index));
            }
        });

        // the right edge sets the width
        let edge = egui::Rect::from_center_size(
            egui::pos2(rect.right(), rect.center().y),
            egui::vec2(6.0, rect.height()),
        );
        let grip = ui.interact(edge, ui.id().with(("width", index)), egui::Sense::drag());
        if grip.hovered() || grip.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if grip.dragged() {
            let wide = (*width + grip.drag_delta().x).max(MIN_WIDTH);
            data.widths
                .insert((doc.name.clone(), column.name.clone()), wide);
        }
        ui.painter().vline(
            rect.right(),
            (rect.top() + 5.0)..=(rect.bottom() - 5.0),
            egui::Stroke::new(1.0, theme::BORDER),
        );
    }
}

/// One row of the grid.
fn line(
    ui: &mut egui::Ui,
    doc: &TableDoc,
    data: &mut DataState,
    row: usize,
    widths: &[f32],
    choices: &Choices,
    bad_id: bool,
    acts: &mut Vec<Act>,
) {
    let entry = &doc.def.rows[row];
    let total = HANDLE + ID_WIDTH + widths.iter().sum::<f32>();
    let (rect, back) =
        ui.allocate_exact_size(egui::vec2(total, theme::CONTROL), egui::Sense::click());
    let selected = data.row == Some(row);
    if selected {
        ui.painter().rect_filled(rect, 0, theme::ACCENT_SOFT);
    } else if ui.rect_contains_pointer(rect) {
        ui.painter().rect_filled(rect, 0, theme::SURFACE);
    }
    if back.clicked() {
        data.row = Some(row);
    }

    // the handle selects, moves and holds the menu of the row
    let grip = egui::Rect::from_min_size(rect.min, egui::vec2(HANDLE, rect.height()));
    let handle = ui.interact(grip, ui.id().with("handle"), egui::Sense::click_and_drag());
    let color = if handle.hovered() || handle.dragged() {
        theme::TEXT
    } else {
        theme::TEXT_WEAK
    };
    ui.painter().text(
        grip.center(),
        egui::Align2::CENTER_CENTER,
        icon::DOTS_SIX_VERTICAL,
        theme::icon_font(14.0),
        color,
    );
    if handle.clicked() {
        data.row = Some(row);
    }
    if handle.dragged()
        && data.filter.trim().is_empty()
        && let Some(pointer) = ui.ctx().pointer_interact_pos()
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let step = rect.height() + ui.spacing().item_spacing.y;
        let by = ((pointer.y - rect.center().y) / step).round() as isize;
        let last = doc.def.rows.len() - 1;
        let to = row.saturating_add_signed(by).min(last);
        if to != row {
            acts.push(Act::MoveRow(row, to));
        }
    }
    let count = doc.def.rows.len();
    handle.context_menu(|ui| {
        if theme::menu_item(ui, icon::COPY, "Duplicate") {
            acts.push(Act::DuplicateRow(row));
        }
        if theme::menu_item_enabled(ui, row > 0, icon::ARROW_UP, "Move up") {
            acts.push(Act::MoveRow(row, row - 1));
        }
        if theme::menu_item_enabled(ui, row + 1 < count, icon::ARROW_DOWN, "Move down") {
            acts.push(Act::MoveRow(row, row + 1));
        }
        ui.separator();
        if theme::menu_item(ui, icon::TRASH, "Delete") {
            acts.push(Act::RemoveRow(row));
        }
    });

    let mut left = rect.left() + HANDLE;
    let id_rect = egui::Rect::from_min_size(
        egui::pos2(left, rect.top()),
        egui::vec2(ID_WIDTH, rect.height()),
    );
    left += ID_WIDTH;
    let mut child = slot(ui, id_rect, "id");
    if let Some(id) = held_text(&mut child, "id", &entry.id, ID_WIDTH - 20.0, bad_id) {
        acts.push(Act::SetId(row, id.trim().to_owned()));
    }

    for (index, (column, width)) in doc.def.columns.iter().zip(widths).enumerate() {
        let cell = egui::Rect::from_min_size(
            egui::pos2(left, rect.top()),
            egui::vec2(*width, rect.height()),
        );
        left += width;
        if !ui.is_rect_visible(cell) {
            continue;
        }
        let Some(value) = entry.cells.get(index) else {
            continue;
        };
        let mut child = slot(ui, cell, index);
        let mut pick = false;
        if let Some(value) = value_ui(&mut child, &column.kind, value, choices, false, &mut pick) {
            acts.push(Act::SetCell(row, index, value));
            data.row = Some(row);
            data.column = Some(index);
        }
        if pick {
            data.row = Some(row);
            data.column = Some(index);
        }
    }
}

/// The keys of the grid, while nothing is typed anywhere.
fn keys(ui: &egui::Ui, doc: &TableDoc, data: &mut DataState, acts: &mut Vec<Act>) {
    if ui.ctx().memory(|memory| memory.focused().is_some()) {
        return;
    }
    let count = doc.def.rows.len();
    ui.input(|input| {
        if input.key_pressed(egui::Key::Insert) {
            acts.push(Act::AddRow);
        }
        if let Some(row) = data.row.filter(|row| *row < count) {
            if input.key_pressed(egui::Key::Delete) {
                acts.push(Act::RemoveRow(row));
            }
            if input.modifiers.command && input.key_pressed(egui::Key::D) {
                acts.push(Act::DuplicateRow(row));
            }
            if input.key_pressed(egui::Key::ArrowUp) {
                data.row = Some(row.saturating_sub(1));
            }
            if input.key_pressed(egui::Key::ArrowDown) {
                data.row = Some((row + 1).min(count - 1));
            }
        } else if count > 0 && input.key_pressed(egui::Key::ArrowDown) {
            data.row = Some(0);
        }
        for event in &input.events {
            match event {
                egui::Event::Copy => {
                    if let Some(line) = data.row.and_then(|row| edit::copy_row(doc, row)) {
                        ui.ctx().copy_text(line);
                    }
                }
                egui::Event::Paste(text) => acts.push(Act::Paste(text.clone())),
                _ => {}
            }
        }
    });
}

/// The selected row as a form, the selected column and the table itself.
pub fn row(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.data.text.is_some() {
        return super::texts::entry(ui, editor);
    }
    let Some(index) = open(editor) else {
        hint(ui, "No table is open.");
        return;
    };
    let mut acts = Vec::new();
    let found = problems(ui.ctx(), &editor.project);
    let Editor { project, data, .. } = editor;
    let doc = &project.tables[index];
    let def = &doc.def;
    let choices = Choices::new(project, doc);
    let tables: Vec<&str> = project.tables.iter().map(|doc| &*doc.name).collect();

    if let Some((at, entry)) = data.row.and_then(|row| Some((row, def.rows.get(row)?))) {
        theme::section(ui, "Row");
        inspector::grid(ui, "row", |ui| {
            inspector::row_hint(ui, "id", "Saves and code know the row by it.", |ui| {
                let width = ui.available_width() - 16.0;
                if let Some(id) = held_text(ui, ("id", at), &entry.id, width, false) {
                    acts.push(Act::SetId(at, id.trim().to_owned()));
                }
            });
            for (column, (kind, value)) in def.columns.iter().zip(&entry.cells).enumerate() {
                ui.push_id((&entry.id, column), |ui| {
                    inspector::row_hint(ui, &kind.name, &kind.doc, |ui| {
                        let mut pick = false;
                        let changed = value_ui(ui, &kind.kind, value, &choices, true, &mut pick);
                        if let Some(value) = changed {
                            acts.push(Act::SetCell(at, column, value));
                        }
                    });
                });
            }
        });
    }

    if let Some((at, column)) = data.column.and_then(|at| Some((at, def.columns.get(at)?))) {
        theme::section(ui, "Column");
        column_ui(ui, at, column, &tables, &mut acts);
    }

    theme::section(ui, "Table");
    inspector::grid(ui, "table", |ui| {
        let tip = "The type of the game a row is read into. Refresh the components to list them.";
        inspector::row_hint(ui, "row type", tip, |ui| {
            let shown = if def.row_type.is_empty() {
                "none"
            } else {
                &def.row_type
            };
            egui::ComboBox::from_id_salt("row type")
                .selected_text(shown)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(def.row_type.is_empty(), "none")
                        .clicked()
                    {
                        acts.push(Act::RowType(String::new()));
                    }
                    let rows = project.schema.iter().flat_map(|schema| &schema.rows);
                    for row in rows {
                        let picked = row.name == def.row_type;
                        if ui.selectable_label(picked, &row.name).clicked() && !picked {
                            acts.push(Act::RowType(row.name.clone()));
                        }
                    }
                });
        });
    });
    for problem in found.get(index).into_iter().flatten() {
        let text = problem_text(def, problem);
        ui.label(egui::RichText::new(text).color(theme::WARN));
    }

    apply(editor, acts);
}

fn column_ui(
    ui: &mut egui::Ui,
    at: usize,
    column: &ColumnDef,
    tables: &[&str],
    acts: &mut Vec<Act>,
) {
    inspector::grid(ui, "column", |ui| {
        ui.push_id(at, |ui| {
            inspector::row(ui, "name", |ui| {
                let width = ui.available_width() - 16.0;
                if let Some(name) = held_text(ui, "name", &column.name, width, false) {
                    acts.push(Act::RenameColumn(at, name));
                }
            });
            inspector::row_hint(ui, "note", "Shown when the column is hovered.", |ui| {
                let width = ui.available_width() - 16.0;
                if let Some(text) = held_text(ui, "note", &column.doc, width, false) {
                    acts.push(Act::Describe(at, text));
                }
            });
            inspector::row(ui, "kind", |ui| {
                ui.menu_button(kind_name(&column.kind), |ui| {
                    if let Some(kind) = kind_menu(ui, &column.kind, tables) {
                        acts.push(Act::ChangeKind(at, kind));
                    }
                });
            });
            if let ColumnKind::Enum(names) = &column.kind {
                let tip = "The names to choose from, separated by commas.";
                inspector::row_hint(ui, "names", tip, |ui| {
                    let width = ui.available_width() - 16.0;
                    let joined = names.join(", ");
                    if let Some(text) = held_text(ui, "names", &joined, width, names.is_empty()) {
                        let names = text.split(',').map(str::trim);
                        let names = names.filter(|name| !name.is_empty()).map(str::to_owned);
                        acts.push(Act::ChangeKind(at, ColumnKind::Enum(names.collect())));
                    }
                });
            }
        });
    });
}

/// The curve of the selected column.
pub fn curve(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.data.text.is_some() {
        return hint(ui, "Texts have no curve.");
    }
    let Some(index) = open(editor) else {
        return;
    };
    let Editor { project, data, .. } = editor;
    let def = &project.tables[index].def;
    let Some((at, column)) = data.column.and_then(|at| Some((at, def.columns.get(at)?))) else {
        hint(ui, "Select a growth or number column to see its curve.");
        return;
    };
    let growth = column.kind == ColumnKind::Growth;
    let number = matches!(
        column.kind,
        ColumnKind::Int | ColumnKind::Float | ColumnKind::Big
    );
    if !growth && !number {
        hint(ui, "Select a growth or number column to see its curve.");
        return;
    }

    ui.horizontal(|ui| {
        if growth {
            ui.label(egui::RichText::new("levels").color(theme::TEXT_WEAK));
            ui.add(DragValue::new(&mut data.levels).range(1..=1_000_000));
        }
        let scale = usize::from(data.linear);
        if let Some(picked) = theme::tabs(ui, "curve scale", scale, &["log", "linear"]) {
            data.linear = picked == 1;
        }
    });

    // x, then the magnitude of the value
    let (points, across) = if growth {
        let row = data.row.filter(|row| *row < def.rows.len()).unwrap_or(0);
        let Some(PropertyValue::Growth(growth)) =
            def.rows.get(row).and_then(|row| row.cells.get(at))
        else {
            hint(ui, "The table has no rows yet.");
            return;
        };
        let label = format!("{}, level", def.rows[row].id);
        (numbers::series(growth, data.levels, SAMPLES), label)
    } else {
        let cells = def.rows.iter().filter_map(|row| row.cells.get(at));
        let points = cells
            .enumerate()
            .filter_map(|(row, cell)| {
                let value = ColumnKind::Big.convert(cell)?;
                let PropertyValue::Big(value) = value else {
                    return None;
                };
                Some([row as f64 + 1.0, value.log10()])
            })
            .collect();
        (points, "row".to_owned())
    };
    plot(ui, &points, data.linear, &across);
}

/// Draws points of `[x, log10(value)]` as a line and names the one under the
/// pointer.
fn plot(ui: &mut egui::Ui, points: &[[f64; 2]], linear: bool, across: &str) {
    let size = ui.available_size().max(egui::vec2(80.0, 60.0));
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, egui::CornerRadius::same(theme::RADIUS), theme::BG);
    let area = rect.shrink2(egui::vec2(12.0, 22.0));

    // a linear scale cannot show what leaves f64, zero has no magnitude
    let height = |log: f64| if linear { 10f64.powf(log) } else { log };
    let drawn: Vec<[f64; 2]> = points
        .iter()
        .map(|[x, log]| [*x, height(*log)])
        .filter(|[_, y]| y.is_finite())
        .collect();
    if drawn.is_empty() {
        let text = if linear {
            "too big for a linear scale"
        } else {
            "nothing above zero"
        };
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(13.0),
            theme::TEXT_WEAK,
        );
        return;
    }
    let fold = |pick: fn(f64, f64) -> f64, axis: usize| {
        drawn
            .iter()
            .map(|point| point[axis])
            .reduce(pick)
            .unwrap_or(0.0)
    };
    let (left, right) = (fold(f64::min, 0), fold(f64::max, 0));
    let (low, high) = (fold(f64::min, 1), fold(f64::max, 1));
    let place = |[x, y]: [f64; 2]| {
        let across = if right > left {
            (x - left) / (right - left)
        } else {
            0.5
        };
        let up = if high > low {
            (y - low) / (high - low)
        } else {
            0.5
        };
        egui::pos2(
            area.left() + across as f32 * area.width(),
            area.bottom() - up as f32 * area.height(),
        )
    };
    let line: Vec<egui::Pos2> = drawn.iter().map(|point| place(*point)).collect();
    if line.len() == 1 {
        painter.circle_filled(line[0], 3.0, theme::ACCENT);
    }
    painter.add(egui::Shape::line(
        line,
        egui::Stroke::new(1.5, theme::ACCENT),
    ));

    let value = |y: f64| {
        if linear {
            Big::from(y).short()
        } else {
            Big::pow10(y).short()
        }
    };
    let font = egui::FontId::proportional(11.0);
    let label = |at: egui::Pos2, anchor: egui::Align2, text: String| {
        painter.text(at, anchor, text, font.clone(), theme::TEXT_WEAK);
    };
    let inset = egui::vec2(6.0, 4.0);
    label(rect.left_top() + inset, egui::Align2::LEFT_TOP, value(high));
    label(
        rect.left_bottom() + egui::vec2(inset.x, -inset.y),
        egui::Align2::LEFT_BOTTOM,
        value(low),
    );

    let Some(pointer) = response.hover_pos() else {
        return;
    };
    let nearest = drawn.iter().min_by(|a, b| {
        let far = |point: &[f64; 2]| (place(*point).x - pointer.x).abs();
        far(a).total_cmp(&far(b))
    });
    if let Some(point) = nearest {
        let at = place(*point);
        painter.vline(at.x, area.y_range(), egui::Stroke::new(1.0, theme::BORDER));
        painter.circle_filled(at, 3.0, theme::TEXT_STRONG);
        let text = format!("{across} {}: {}", point[0], value(point[1]));
        painter.text(
            rect.right_top() + egui::vec2(-inset.x, inset.y),
            egui::Align2::RIGHT_TOP,
            text,
            font.clone(),
            theme::TEXT,
        );
    }
}

/// A problem of a table in words.
pub fn problem_text(def: &mge_format::TableDef, problem: &TableProblem) -> String {
    let name = |column: usize| def.columns.get(column).map_or("?", |column| &*column.name);
    let id = |row: usize| def.rows.get(row).map_or("?", |row| &*row.id);
    match problem {
        TableProblem::EmptyId { row } => format!("row {} has no id", row + 1),
        TableProblem::DuplicateId { row } => format!("the id {} is used twice", id(*row)),
        TableProblem::DuplicateColumn { column } => {
            format!("the column {} exists twice", name(*column))
        }
        TableProblem::MissingRow { row, column } => {
            format!(
                "{}: {} points at a row that is gone",
                id(*row),
                name(*column)
            )
        }
        TableProblem::EmptyStat { row, column } => {
            format!(
                "{}: a modifier in {} names no stat",
                id(*row),
                name(*column)
            )
        }
    }
}
