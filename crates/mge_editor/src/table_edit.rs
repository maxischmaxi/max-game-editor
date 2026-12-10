//! The steps the data workspace takes on a table. Each one is a step of undo.

use std::collections::HashMap;

use mge_format::num::Big;
use mge_format::{
    AssetRef, ColumnDef, ColumnKind, ComponentSchema, FieldKind, PropertyValue, RowDef,
};

use crate::project::TableDoc;

/// What the data workspace shows and has selected.
#[derive(Debug)]
pub struct DataState {
    /// Name of the open table.
    pub table: Option<String>,
    /// Name of the open table of texts, instead of a table.
    pub text: Option<String>,
    /// What the grid of texts shows and has selected.
    pub texts: crate::text_edit::TextState,
    pub row: Option<usize>,
    pub column: Option<usize>,
    /// Filters the rows of the grid.
    pub filter: String,
    /// Filters the list of tables.
    pub search: String,
    /// Width per table and column name.
    pub widths: HashMap<(String, String), f32>,
    /// Table of the list that is renamed, its text and whether it just opened.
    pub renaming: Option<(String, String, bool)>,
    /// Column that is renamed, its text and whether it just opened.
    pub naming: Option<(usize, String, bool)>,
    /// Levels the curve covers.
    pub levels: u64,
    /// Draws the curve with plain values instead of their magnitude.
    pub linear: bool,
}

impl Default for DataState {
    fn default() -> Self {
        Self {
            table: None,
            text: None,
            texts: Default::default(),
            row: None,
            column: None,
            filter: String::new(),
            search: String::new(),
            widths: HashMap::new(),
            renaming: None,
            naming: None,
            levels: 100,
            linear: false,
        }
    }
}

/// First of `base`, `base_2`, `base_3` that `taken` does not hold.
fn free(base: &str, taken: impl Fn(&str) -> bool) -> String {
    std::iter::once(base.to_owned())
        .chain((2..).map(|n| format!("{base}_{n}")))
        .find(|name| !taken(name))
        .unwrap_or_default()
}

fn free_id(doc: &TableDoc, base: &str) -> String {
    free(base, |id| doc.def.rows.iter().any(|row| row.id == id))
}

fn blank(doc: &TableDoc, id: String) -> RowDef {
    RowDef {
        id,
        cells: doc
            .def
            .columns
            .iter()
            .map(|column| column.kind.default_value())
            .collect(),
    }
}

/// Adds an empty row behind `after`, or at the end. Returns where it is.
pub fn add_row(doc: &mut TableDoc, after: Option<usize>) -> usize {
    doc.checkpoint(false);
    let row = blank(doc, free_id(doc, "row"));
    let at = after.map_or(doc.def.rows.len(), |after| {
        (after + 1).min(doc.def.rows.len())
    });
    doc.def.rows.insert(at, row);
    doc.touch();
    at
}

/// Copies a row right below itself.
pub fn duplicate_row(doc: &mut TableDoc, row: usize) -> Option<usize> {
    let mut copy = doc.def.rows.get(row)?.clone();
    doc.checkpoint(false);
    copy.id = free_id(doc, &format!("{}_copy", copy.id));
    doc.def.rows.insert(row + 1, copy);
    doc.touch();
    Some(row + 1)
}

pub fn remove_row(doc: &mut TableDoc, row: usize) {
    if row < doc.def.rows.len() {
        doc.checkpoint(false);
        doc.def.rows.remove(row);
        doc.touch();
    }
}

/// Moves a row so that it ends up at `to`.
pub fn move_row(doc: &mut TableDoc, from: usize, to: usize) {
    let count = doc.def.rows.len();
    if from >= count || to >= count || from == to {
        return;
    }
    doc.checkpoint(false);
    let row = doc.def.rows.remove(from);
    doc.def.rows.insert(to, row);
    doc.touch();
}

/// Renames a row. Returns the old id when it changed.
pub fn set_id(doc: &mut TableDoc, row: usize, id: &str) -> Option<String> {
    let old = doc.def.rows.get(row)?.id.clone();
    if old == id {
        return None;
    }
    doc.checkpoint(true);
    doc.def.rows[row].id = id.to_owned();
    doc.touch();
    Some(old)
}

/// Writes one cell. Typing into the same table shortly after joins the step.
pub fn set_cell(doc: &mut TableDoc, row: usize, column: usize, value: PropertyValue) {
    let Some(cell) = doc.def.rows.get(row).and_then(|row| row.cells.get(column)) else {
        return;
    };
    if *cell == value {
        return;
    }
    doc.checkpoint(true);
    doc.def.rows[row].cells[column] = value;
    doc.touch();
}

/// Any other change to the table as one step.
pub fn change(doc: &mut TableDoc, coalesce: bool, change: impl FnOnce(&mut mge_format::TableDef)) {
    doc.checkpoint(coalesce);
    change(&mut doc.def);
    doc.def.repair();
    doc.touch();
}

/// Adds a text column at the end. Returns where it is.
pub fn add_column(doc: &mut TableDoc) -> usize {
    doc.checkpoint(false);
    let name = free("column", |name| doc.def.column(name).is_some());
    doc.def.columns.push(ColumnDef {
        name,
        kind: ColumnKind::String,
        doc: String::new(),
    });
    doc.def.repair();
    doc.touch();
    doc.def.columns.len() - 1
}

pub fn remove_column(doc: &mut TableDoc, column: usize) {
    if column >= doc.def.columns.len() {
        return;
    }
    doc.checkpoint(false);
    doc.def.columns.remove(column);
    for row in &mut doc.def.rows {
        if column < row.cells.len() {
            row.cells.remove(column);
        }
    }
    doc.touch();
}

/// Swaps a column with its neighbour, `by` is -1 or 1. Returns where it is.
pub fn move_column(doc: &mut TableDoc, column: usize, by: isize) -> usize {
    let Some(to) = column.checked_add_signed(by) else {
        return column;
    };
    if column >= doc.def.columns.len() || to >= doc.def.columns.len() {
        return column;
    }
    doc.checkpoint(false);
    doc.def.columns.swap(column, to);
    for row in &mut doc.def.rows {
        row.cells.swap(column, to);
    }
    doc.touch();
    to
}

/// Renames a column. Names are unique, a taken one is refused.
pub fn rename_column(doc: &mut TableDoc, column: usize, name: &str) -> bool {
    let name = name.trim();
    let taken = doc.def.column(name).is_some_and(|other| other != column);
    if name.is_empty() || taken || column >= doc.def.columns.len() {
        return false;
    }
    if doc.def.columns[column].name != name {
        doc.checkpoint(false);
        doc.def.columns[column].name = name.to_owned();
        doc.touch();
    }
    true
}

/// Changes what a column holds. Cells keep what fits the new kind, the rest
/// starts over.
pub fn change_kind(doc: &mut TableDoc, column: usize, kind: ColumnKind) {
    if doc.def.columns.get(column).is_none_or(|c| c.kind == kind) {
        return;
    }
    doc.checkpoint(false);
    for row in &mut doc.def.rows {
        if let Some(cell) = row.cells.get_mut(column) {
            *cell = kind.convert(cell).unwrap_or_else(|| kind.default_value());
        }
    }
    doc.def.columns[column].kind = kind;
    doc.touch();
}

/// The column a field of a game type is edited with.
fn column_kind(kind: &FieldKind) -> Option<ColumnKind> {
    Some(match kind {
        FieldKind::Bool => ColumnKind::Bool,
        FieldKind::Int => ColumnKind::Int,
        FieldKind::Float => ColumnKind::Float,
        FieldKind::String => ColumnKind::String,
        FieldKind::Color => ColumnKind::Color,
        FieldKind::Asset => ColumnKind::Asset,
        FieldKind::Big => ColumnKind::Big,
        FieldKind::Growth => ColumnKind::Growth,
        FieldKind::Modifier => ColumnKind::Modifier,
        FieldKind::Enum(names) => ColumnKind::Enum(names.clone()),
        FieldKind::List(item) => ColumnKind::List(Box::new(column_kind(item)?)),
        FieldKind::Vec2 | FieldKind::Vec3 | FieldKind::Entity | FieldKind::Struct(_) => {
            return None;
        }
    })
}

/// Gives the table a column per field of the row type of the game. Columns
/// the type does not know stay. Returns how many were added or changed.
pub fn match_type(doc: &mut TableDoc, schema: &ComponentSchema) -> usize {
    let wanted: Vec<(&str, &str, ColumnKind)> = schema
        .fields
        .iter()
        .filter_map(|field| Some((&*field.name, &*field.doc, column_kind(&field.kind)?)))
        .collect();
    let differs = |(name, _, kind): &(&str, &str, ColumnKind)| {
        doc.def
            .column(name)
            // a column pointing at another table reads into a text field
            .is_none_or(|at| match (&doc.def.columns[at].kind, kind) {
                (ColumnKind::Row { .. }, ColumnKind::String) => false,
                (have, want) => have != want,
            })
    };
    let changes: Vec<_> = wanted.iter().filter(|field| differs(field)).collect();
    if changes.is_empty() {
        return 0;
    }
    doc.checkpoint(false);
    for (name, text, kind) in &changes {
        match doc.def.column(name) {
            Some(at) => {
                for row in &mut doc.def.rows {
                    if let Some(cell) = row.cells.get_mut(at) {
                        *cell = kind.convert(cell).unwrap_or_else(|| kind.default_value());
                    }
                }
                doc.def.columns[at].kind = kind.clone();
            }
            None => doc.def.columns.push(ColumnDef {
                name: (*name).to_owned(),
                kind: kind.clone(),
                doc: (*text).to_owned(),
            }),
        }
    }
    doc.def.repair();
    doc.touch();
    changes.len()
}

/// A cell as text, for the clipboard and the filter.
pub fn written(value: &PropertyValue) -> String {
    match value {
        PropertyValue::Bool(value) => value.to_string(),
        PropertyValue::Int(value) => value.to_string(),
        PropertyValue::Float(value) => value.to_string(),
        PropertyValue::Big(value) => value.exact(),
        PropertyValue::String(value) | PropertyValue::Enum(value) => value.clone(),
        PropertyValue::Asset(value) => value.as_str().to_owned(),
        other => ron::to_string(other).unwrap_or_default(),
    }
}

/// Reads a cell of the clipboard. `None` when the text does not fit the kind.
pub fn read(kind: &ColumnKind, text: &str) -> Option<PropertyValue> {
    let text = text.trim();
    let value = match kind {
        ColumnKind::Bool => PropertyValue::Bool(match text.to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" => true,
            "false" | "no" | "0" | "" => false,
            _ => return None,
        }),
        ColumnKind::Int => PropertyValue::Int(text.parse().ok()?),
        ColumnKind::Float => {
            let value: f64 = text.parse().ok()?;
            PropertyValue::Float(value).filter_finite()?
        }
        ColumnKind::Big => PropertyValue::Big(text.parse::<Big>().ok()?),
        ColumnKind::String | ColumnKind::Row { .. } => PropertyValue::String(text.to_owned()),
        ColumnKind::Asset => PropertyValue::Asset(AssetRef(text.to_owned())),
        ColumnKind::Enum(names) => {
            PropertyValue::Enum(names.iter().find(|name| *name == text)?.clone())
        }
        ColumnKind::Color | ColumnKind::Growth | ColumnKind::Modifier | ColumnKind::List(_) => {
            let value: PropertyValue = ron::from_str(text).ok()?;
            kind.fits(&value).then_some(value)?
        }
    };
    Some(value)
}

trait Finite: Sized {
    fn filter_finite(self) -> Option<Self>;
}

impl Finite for PropertyValue {
    fn filter_finite(self) -> Option<Self> {
        match self {
            PropertyValue::Float(value) if !value.is_finite() => None,
            other => Some(other),
        }
    }
}

/// A row as one line: its id and its cells, separated by tabs.
pub fn copy_row(doc: &TableDoc, row: usize) -> Option<String> {
    let row = doc.def.rows.get(row)?;
    let clean = |text: String| text.replace(['\t', '\n', '\r'], " ");
    let cells = row.cells.iter().map(|cell| clean(written(cell)));
    let line: Vec<String> = std::iter::once(clean(row.id.clone()))
        .chain(cells)
        .collect();
    Some(line.join("\t"))
}

/// Adds a row per line of `text` behind `after`: the id first, then the cells
/// in the order of the columns. Cells that do not fit start empty. Returns
/// how many rows came in.
pub fn paste(doc: &mut TableDoc, text: &str, after: Option<usize>) -> usize {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if lines.is_empty() {
        return 0;
    }
    doc.checkpoint(false);
    let start = after.map_or(doc.def.rows.len(), |after| {
        (after + 1).min(doc.def.rows.len())
    });
    for (offset, line) in lines.iter().enumerate() {
        let mut parts = line.split('\t');
        let id = parts.next().unwrap_or_default().trim();
        let id = free_id(doc, if id.is_empty() { "row" } else { id });
        let mut row = blank(doc, id);
        for ((cell, column), part) in row.cells.iter_mut().zip(&doc.def.columns).zip(parts) {
            if let Some(value) = read(&column.kind, part) {
                *cell = value;
            }
        }
        doc.def.rows.insert(start + offset, row);
    }
    doc.touch();
    lines.len()
}

/// Whether a row shows up for the filter: its id or any cell holds the text.
pub fn matches(row: &RowDef, filter: &str) -> bool {
    let filter = filter.trim().to_lowercase();
    filter.is_empty()
        || row.id.to_lowercase().contains(&filter)
        || row
            .cells
            .iter()
            .any(|cell| written(cell).to_lowercase().contains(&filter))
}

#[cfg(test)]
mod tests {
    use mge_format::num::Growth;
    use mge_format::{FieldSchema, TableDef};

    use super::*;

    fn doc() -> TableDoc {
        let def = TableDef {
            columns: vec![
                ColumnDef {
                    name: "name".into(),
                    kind: ColumnKind::String,
                    doc: String::new(),
                },
                ColumnDef {
                    name: "cost".into(),
                    kind: ColumnKind::Int,
                    doc: String::new(),
                },
            ],
            rows: vec![RowDef {
                id: "farm".into(),
                cells: vec![PropertyValue::String("Farm".into()), PropertyValue::Int(15)],
            }],
            ..Default::default()
        };
        TableDoc::new(
            "generators".into(),
            "tables/generators.table.ron".into(),
            def,
        )
    }

    #[test]
    fn changing_a_cell_can_be_undone() {
        let mut doc = doc();
        set_cell(&mut doc, 0, 1, PropertyValue::Int(20));
        assert!(doc.dirty);
        assert_eq!(doc.def.rows[0].cells[1], PropertyValue::Int(20));
        doc.undo();
        assert_eq!(doc.def.rows[0].cells[1], PropertyValue::Int(15));
        doc.redo();
        assert_eq!(doc.def.rows[0].cells[1], PropertyValue::Int(20));

        // the same value again is no step
        let revision = doc.revision;
        set_cell(&mut doc, 0, 1, PropertyValue::Int(20));
        assert_eq!(doc.revision, revision);
    }

    #[test]
    fn changing_a_column_kind_converts_what_fits() {
        let mut doc = doc();
        change_kind(&mut doc, 1, ColumnKind::Big);
        assert_eq!(
            doc.def.rows[0].cells[1],
            PropertyValue::Big(Big::from(15.0))
        );
        change_kind(&mut doc, 1, ColumnKind::Growth);
        let constant = Growth::Constant {
            value: Big::from(15.0),
        };
        assert_eq!(doc.def.rows[0].cells[1], PropertyValue::Growth(constant));
        // text is no number, the cell starts over
        change_kind(&mut doc, 0, ColumnKind::Int);
        assert_eq!(doc.def.rows[0].cells[0], PropertyValue::Int(0));
        doc.undo();
        assert_eq!(
            doc.def.rows[0].cells[0],
            PropertyValue::String("Farm".into())
        );
    }

    #[test]
    fn pasted_lines_become_rows() {
        let mut doc = doc();
        let line = copy_row(&doc, 0).unwrap();
        assert_eq!(line, "farm\tFarm\t15");
        let text = format!("{line}\nmine\tMine\t100\n\nbad\tBad\tmany\textra");
        assert_eq!(paste(&mut doc, &text, Some(0)), 3);
        let ids: Vec<&str> = doc.def.rows.iter().map(|row| &*row.id).collect();
        assert_eq!(ids, ["farm", "farm_2", "mine", "bad"]);
        assert_eq!(doc.def.rows[2].cells[1], PropertyValue::Int(100));
        // what does not fit starts empty, what is too much is dropped
        assert_eq!(
            doc.def.rows[3].cells,
            [PropertyValue::String("Bad".into()), PropertyValue::Int(0)]
        );
        doc.undo();
        assert_eq!(doc.def.rows.len(), 1);
    }

    #[test]
    fn columns_keep_every_row_in_step() {
        let mut doc = doc();
        let added = add_column(&mut doc);
        assert_eq!(doc.def.columns[added].name, "column");
        assert_eq!(doc.def.rows[0].cells.len(), 3);
        assert!(!rename_column(&mut doc, added, "cost"));
        assert!(rename_column(&mut doc, added, "note"));

        assert_eq!(move_column(&mut doc, 1, -1), 0);
        assert_eq!(doc.def.columns[0].name, "cost");
        assert_eq!(doc.def.rows[0].cells[0], PropertyValue::Int(15));

        remove_column(&mut doc, 0);
        assert_eq!(doc.def.rows[0].cells.len(), 2);
        assert_eq!(
            doc.def.rows[0].cells[0],
            PropertyValue::String("Farm".into())
        );
    }

    #[test]
    fn rows_are_added_copied_and_moved() {
        let mut doc = doc();
        assert_eq!(add_row(&mut doc, None), 1);
        assert_eq!(doc.def.rows[1].id, "row");
        assert_eq!(duplicate_row(&mut doc, 0), Some(1));
        assert_eq!(doc.def.rows[1].id, "farm_copy");
        move_row(&mut doc, 2, 0);
        assert_eq!(doc.def.rows[0].id, "row");
        assert_eq!(set_id(&mut doc, 0, "barn"), Some("row".into()));
        remove_row(&mut doc, 0);
        assert_eq!(doc.def.rows.len(), 2);
        assert!(matches(&doc.def.rows[0], "FARM"));
        assert!(!matches(&doc.def.rows[0], "mine"));
    }

    #[test]
    fn modifiers_go_through_the_clipboard() {
        use mge_format::num::{ModOp, Modifier};

        let double = PropertyValue::Modifier(Modifier::new("production/farm", ModOp::More, 2.0));
        let list = ColumnKind::List(Box::new(ColumnKind::Modifier));
        let both = PropertyValue::List(vec![double.clone(), ColumnKind::Modifier.default_value()]);
        assert_eq!(read(&ColumnKind::Modifier, &written(&double)), Some(double));
        assert_eq!(read(&list, &written(&both)), Some(both));
        assert_eq!(read(&ColumnKind::Modifier, "2"), None);
        assert_eq!(
            column_kind(&FieldKind::Modifier),
            Some(ColumnKind::Modifier)
        );
        assert_eq!(
            column_kind(&FieldKind::List(Box::new(FieldKind::Modifier))),
            Some(list)
        );
    }

    #[test]
    fn a_table_follows_the_type_of_the_game() {
        let field = |name: &str, kind: FieldKind| FieldSchema {
            name: name.into(),
            doc: String::new(),
            default: kind.default_value(),
            kind,
            min: None,
            max: None,
        };
        let schema = ComponentSchema {
            name: "GeneratorRow".into(),
            path: "game::GeneratorRow".into(),
            doc: String::new(),
            hidden: Vec::new(),
            fields: vec![
                field("name", FieldKind::String),
                field("cost", FieldKind::Growth),
                field("production", FieldKind::Big),
                field("at", FieldKind::Vec3),
            ],
        };
        let mut doc = doc();
        assert_eq!(match_type(&mut doc, &schema), 2);
        let names: Vec<&str> = doc.def.columns.iter().map(|c| &*c.name).collect();
        assert_eq!(names, ["name", "cost", "production"]);
        assert_eq!(doc.def.columns[1].kind, ColumnKind::Growth);
        assert!(matches!(
            doc.def.rows[0].cells[1],
            PropertyValue::Growth(Growth::Constant { .. })
        ));
        assert_eq!(match_type(&mut doc, &schema), 0);
    }
}
