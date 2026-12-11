//! Rows and columns of a data table, changed one by one instead of as a whole.

use mge_format::{ColumnDef, ColumnKind, PropertyValue};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{Ctx, OpError, OpResult, OpSpec, Reply, doc_edit::put, done, object, parse};
use crate::{project::TableDoc, table_edit as edit, ui};

pub const OPS: &[OpSpec] = &[OpSpec {
    name: "table_edit",
    group: "table",
    verb: "edit",
    title: "Change rows and columns of a table",
    description: "Changes a data table step by step, all steps are one step of undo and none \
                  stays when one fails. Rows are named by their id, columns by their name. A \
                  step is an object with `do`: add_row {id, after, values}, set {row, values}, \
                  remove_row {row}, move_row {row, to}, duplicate_row {row, id}, rename_row \
                  {row, to}, add_column {name, kind, doc, after}, remove_column {column}, \
                  rename_column {column, to}, move_column {column, to}, column_kind {column, \
                  kind}. `values` maps column names to cells: numbers, strings and booleans are \
                  read like typed into the table, other cells are given as doc_get shows them. A \
                  kind is \"Int\", \"Float\", \"Big\", \"Bool\", \"String\", \"Color\", \"Asset\", \
                  \"Growth\", \"Modifier\", {\"Enum\": [names]}, {\"Row\": {\"table\": name}} or \
                  {\"List\": kind}. Answers with the rows and what is wrong with the table.",
    input_schema: || {
        object(
            json!({
                "name": {"type": "string", "description": "The table."},
                "steps": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "do": {"type": "string", "enum": DOINGS},
                            "row": {"type": "string"},
                            "column": {"type": "string"},
                            "id": {"type": "string"},
                            "name": {"type": "string"},
                            "to": {"type": ["string", "integer"], "description": "New name, or new place counted from 0."},
                            "after": {"type": "string", "description": "Row id or column name it comes after."},
                            "values": {"type": "object"},
                            "kind": {},
                            "doc": {"type": "string"},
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
    run: done!(table_edit),
}];

const DOINGS: &[&str] = &[
    "add_row",
    "set",
    "remove_row",
    "move_row",
    "duplicate_row",
    "rename_row",
    "add_column",
    "remove_column",
    "rename_column",
    "move_column",
    "column_kind",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TableEdit {
    name: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    AddRow {
        id: Option<String>,
        after: Option<String>,
        #[serde(default)]
        values: Map<String, Value>,
    },
    Set {
        row: String,
        values: Map<String, Value>,
    },
    RemoveRow {
        row: String,
    },
    MoveRow {
        row: String,
        to: usize,
    },
    DuplicateRow {
        row: String,
        id: Option<String>,
    },
    RenameRow {
        row: String,
        to: String,
    },
    AddColumn {
        name: String,
        kind: Option<Value>,
        doc: Option<String>,
        after: Option<String>,
    },
    RemoveColumn {
        column: String,
    },
    RenameColumn {
        column: String,
        to: String,
    },
    MoveColumn {
        column: String,
        to: usize,
    },
    ColumnKind {
        column: String,
        kind: Value,
    },
}

fn row_at(doc: &TableDoc, id: &str) -> Result<usize, OpError> {
    (doc.def.rows.iter().position(|row| row.id == id))
        .ok_or_else(|| OpError::not_found(format!("the table has no row {id:?}")))
}

fn column_at(doc: &TableDoc, name: &str) -> Result<usize, OpError> {
    doc.def.column(name).ok_or_else(|| {
        let names: Vec<&str> = doc.def.columns.iter().map(|c| c.name.as_str()).collect();
        OpError::not_found(format!(
            "the table has no column {name:?}, it has {}",
            names.join(", ")
        ))
    })
}

fn kind_of(value: Value) -> Result<ColumnKind, OpError> {
    serde_json::from_value(value)
        .map_err(|error| OpError::invalid(format!("no such kind: {error}")))
}

/// A cell from json, checked against the kind of its column.
fn cell(kind: &ColumnKind, column: &str, value: &Value) -> Result<PropertyValue, OpError> {
    let text = match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(value) => Some(value.to_string()),
        _ => None,
    };
    let read = match text {
        Some(text) => edit::read(kind, &text),
        None => (serde_json::from_value::<PropertyValue>(value.clone()).ok())
            .filter(|cell| kind.fits(cell)),
    };
    read.ok_or_else(|| OpError::invalid(format!("{value} does not fit the column {column:?}")))
}

fn fill(doc: &mut TableDoc, row: usize, values: &Map<String, Value>) -> Result<(), OpError> {
    for (name, value) in values {
        let column = column_at(doc, name)?;
        let value = cell(&doc.def.columns[column].kind, name, value)?;
        edit::set_cell(doc, row, column, value);
    }
    Ok(())
}

fn unique(doc: &TableDoc, id: &str) -> Result<(), OpError> {
    if id.trim().is_empty() {
        return Err(OpError::invalid("a row needs an id"));
    }
    match doc.def.rows.iter().any(|row| row.id == id) {
        true => Err(OpError::invalid(format!(
            "the table has a row {id:?} already"
        ))),
        false => Ok(()),
    }
}

fn step(doc: &mut TableDoc, step: Step) -> Result<(), OpError> {
    match step {
        Step::AddRow { id, after, values } => {
            let after = after.map(|after| row_at(doc, &after)).transpose()?;
            if let Some(id) = &id {
                unique(doc, id)?;
            }
            let at = edit::add_row(doc, after);
            if let Some(id) = id {
                edit::set_id(doc, at, &id);
            }
            fill(doc, at, &values)?;
        }
        Step::Set { row, values } => {
            let at = row_at(doc, &row)?;
            fill(doc, at, &values)?;
        }
        Step::RemoveRow { row } => edit::remove_row(doc, row_at(doc, &row)?),
        Step::MoveRow { row, to } => {
            let from = row_at(doc, &row)?;
            edit::move_row(doc, from, to.min(doc.def.rows.len() - 1));
        }
        Step::DuplicateRow { row, id } => {
            let from = row_at(doc, &row)?;
            if let Some(id) = &id {
                unique(doc, id)?;
            }
            let at = edit::duplicate_row(doc, from).unwrap_or(from);
            if let Some(id) = id {
                edit::set_id(doc, at, &id);
            }
        }
        Step::RenameRow { row, to } => {
            let at = row_at(doc, &row)?;
            if row != to {
                unique(doc, &to)?;
                edit::set_id(doc, at, &to);
            }
        }
        Step::AddColumn {
            name,
            kind,
            doc: about,
            after,
        } => {
            let name = name.trim().to_owned();
            if name.is_empty() || doc.def.column(&name).is_some() {
                return Err(OpError::invalid(format!(
                    "the column {name:?} is empty or taken"
                )));
            }
            let after = after.map(|after| column_at(doc, &after)).transpose()?;
            let kind = kind.map(kind_of).transpose()?.unwrap_or(ColumnKind::String);
            let at = edit::add_column(doc);
            edit::rename_column(doc, at, &name);
            edit::change_kind(doc, at, kind);
            doc.def.columns[at].doc = about.unwrap_or_default();
            if let Some(after) = after {
                place_column(doc, at, after + 1);
            }
        }
        Step::RemoveColumn { column } => edit::remove_column(doc, column_at(doc, &column)?),
        Step::RenameColumn { column, to } => {
            let at = column_at(doc, &column)?;
            if !edit::rename_column(doc, at, &to) {
                return Err(OpError::invalid(format!(
                    "the column {to:?} is empty or taken"
                )));
            }
        }
        Step::MoveColumn { column, to } => {
            let at = column_at(doc, &column)?;
            place_column(doc, at, to);
        }
        Step::ColumnKind { column, kind } => {
            let at = column_at(doc, &column)?;
            edit::change_kind(doc, at, kind_of(kind)?);
        }
    }
    Ok(())
}

/// Moves a column until it is at `to`.
fn place_column(doc: &mut TableDoc, mut at: usize, to: usize) {
    let to = to.min(doc.def.columns.len() - 1);
    while at != to {
        let by = if to > at { 1 } else { -1 };
        at = edit::move_column(doc, at, by);
    }
}

fn table_edit(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: TableEdit = parse(args)?;
    let project = &ctx.editor.project;
    let index = (project.tables.iter().position(|doc| doc.name == args.name))
        .ok_or_else(|| OpError::not_found(format!("there is no table {:?}", args.name)))?;
    let table = &project.tables[index];
    let mut scratch = TableDoc::new(table.name.clone(), table.path.clone(), table.def.clone());
    for (number, next) in args.steps.into_iter().enumerate() {
        step(&mut scratch, next).map_err(|mut error| {
            error.message = format!("step {number}: {}", error.message);
            error
        })?;
    }
    scratch.def.repair();
    let value = serde_json::to_value(&scratch.def)
        .map_err(|error| OpError::failed(format!("the table could not be written: {error}")))?;
    let changed = put(ctx.editor, "table", &args.name, value)?;
    let project = &ctx.editor.project;
    let def = &project.tables[index].def;
    let problems: Vec<String> = (project.table_problems(index).iter())
        .map(|problem| ui::data::problem_text(def, problem))
        .collect();
    let columns: Vec<Value> = (def.columns.iter())
        .map(|ColumnDef { name, kind, .. }| json!({"name": name, "kind": kind}))
        .collect();
    let rows: Vec<&str> = def.rows.iter().map(|row| row.id.as_str()).collect();
    let mut text = match changed {
        true => format!("changed the table {:?}", args.name),
        false => format!("the table {:?} already is that way", args.name),
    };
    text.push_str(&format!(", {} rows, {} columns", rows.len(), columns.len()));
    for problem in &problems {
        text.push_str(&format!("\n{problem}"));
    }
    Ok(Reply::said(
        text,
        json!({
            "name": args.name,
            "changed": changed,
            "columns": columns,
            "rows": rows,
            "problems": problems,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::ops::tests::{editor, run};

    #[test]
    fn a_table_is_changed_step_by_step() {
        let (mut editor, root) = editor("table_edit");
        run(
            &mut editor,
            "doc_create",
            json!({"kind": "table", "name": "items"}),
        )
        .unwrap();
        let steps = json!([
            {"do": "add_column", "name": "price", "kind": "Int"},
            {"do": "add_column", "name": "rarity", "kind": {"Enum": ["common", "rare"]}},
            {"do": "add_column", "name": "label", "after": "price"},
            {"do": "add_row", "id": "sword", "values": {"price": 12, "rarity": "rare"}},
            {"do": "add_row", "id": "apple", "values": {"price": "2", "label": "An apple"}},
            {"do": "move_row", "row": "apple", "to": 0},
            {"do": "rename_column", "column": "label", "to": "title"},
        ]);
        let reply = run(
            &mut editor,
            "table_edit",
            json!({"name": "items", "steps": steps}),
        )
        .unwrap();
        let rows = &reply.structured["rows"];
        assert_eq!(rows[0], "apple");
        assert_eq!(rows[1], "sword");
        let names: Vec<&str> = (reply.structured["columns"].as_array().unwrap().iter())
            .map(|column| column["name"].as_str().unwrap())
            .collect();
        assert!(names.ends_with(&["price", "title", "rarity"]), "{names:?}");
        let table = editor
            .project
            .tables
            .iter()
            .find(|t| t.name == "items")
            .unwrap();
        let price = table.def.column("price").unwrap();
        assert_eq!(
            table.def.rows[1].cells[price],
            mge_format::PropertyValue::Int(12)
        );

        // a step that fails leaves all of them out
        let wrong = json!([
            {"do": "remove_row", "row": "apple"},
            {"do": "set", "row": "sword", "values": {"rarity": "legendary"}},
        ]);
        let error = run(
            &mut editor,
            "table_edit",
            json!({"name": "items", "steps": wrong}),
        );
        assert!(error.is_err());
        let table = editor
            .project
            .tables
            .iter()
            .find(|t| t.name == "items")
            .unwrap();
        assert_eq!(table.def.rows.len(), 2);

        let rows = |editor: &crate::Editor| {
            let table = editor.project.tables.iter().find(|t| t.name == "items");
            table.unwrap().def.rows.len()
        };
        run(&mut editor, "undo", json!({"doc": "table:items"})).unwrap();
        assert_ne!(rows(&editor), 2);
        run(&mut editor, "redo", json!({"doc": "table:items"})).unwrap();
        assert_eq!(rows(&editor), 2);
        let _ = std::fs::remove_dir_all(root);
    }
}
