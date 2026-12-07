//! Tables of game data: generators, upgrades, prices.

use std::collections::HashSet;

use mge_num::{Big, Growth};
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind, PropertyValue};

/// Rows of values the game reads by id. File: `tables/<name>.table.ron`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TableDef {
    /// Name of a row type of the game, empty for a free table.
    pub row_type: String,
    pub columns: Vec<ColumnDef>,
    pub rows: Vec<RowDef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnDef {
    /// Unique in the table, the name of the field in the game.
    pub name: String,
    pub kind: ColumnKind,
    #[serde(default)]
    pub doc: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ColumnKind {
    Bool,
    Int,
    Float,
    Big,
    String,
    Color,
    Asset,
    Growth,
    /// The names to choose from.
    Enum(Vec<String>),
    /// Id of a row in another table, or the same one.
    Row {
        table: String,
    },
    /// Several values of one kind.
    List(Box<ColumnKind>),
    /// A change to a stat, what an upgrade does.
    Modifier,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RowDef {
    /// Chosen by the designer, unique in the table, used by the game and saves.
    pub id: String,
    /// One value per column, in the order of the columns.
    pub cells: Vec<PropertyValue>,
}

/// What is wrong with a table, rows and columns by position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableProblem {
    EmptyId {
        row: usize,
    },
    DuplicateId {
        row: usize,
    },
    DuplicateColumn {
        column: usize,
    },
    /// The cell names a row that is not there.
    MissingRow {
        row: usize,
        column: usize,
    },
    /// A modifier in the cell names no stat, so it changes nothing.
    EmptyStat {
        row: usize,
        column: usize,
    },
}

impl ColumnKind {
    /// Points row columns at a table that was renamed. Returns whether one did.
    pub fn retarget(&mut self, old: &str, new: &str) -> bool {
        match self {
            ColumnKind::Row { table } if table == old => {
                *table = new.to_owned();
                true
            }
            ColumnKind::List(item) => item.retarget(old, new),
            _ => false,
        }
    }

    /// The value a new cell starts with.
    pub fn default_value(&self) -> PropertyValue {
        match self {
            ColumnKind::Bool => PropertyValue::Bool(false),
            ColumnKind::Int => PropertyValue::Int(0),
            ColumnKind::Float => PropertyValue::Float(0.0),
            ColumnKind::Big => PropertyValue::Big(Big::ZERO),
            ColumnKind::String | ColumnKind::Row { .. } => PropertyValue::String(String::new()),
            ColumnKind::Color => PropertyValue::Color(Default::default()),
            ColumnKind::Asset => PropertyValue::Asset(AssetRef(String::new())),
            ColumnKind::Growth => PropertyValue::Growth(Growth::Exponential {
                base: Big::TEN,
                rate: 1.15,
            }),
            ColumnKind::Enum(names) => {
                PropertyValue::Enum(names.first().cloned().unwrap_or_default())
            }
            ColumnKind::List(_) => PropertyValue::List(Vec::new()),
            ColumnKind::Modifier => PropertyValue::Modifier(Default::default()),
        }
    }

    /// Whether `value` is of this kind.
    pub fn fits(&self, value: &PropertyValue) -> bool {
        match (self, value) {
            (ColumnKind::Bool, PropertyValue::Bool(_))
            | (ColumnKind::Int, PropertyValue::Int(_))
            | (ColumnKind::Float, PropertyValue::Float(_))
            | (ColumnKind::Big, PropertyValue::Big(_))
            | (ColumnKind::String | ColumnKind::Row { .. }, PropertyValue::String(_))
            | (ColumnKind::Color, PropertyValue::Color(_))
            | (ColumnKind::Asset, PropertyValue::Asset(_))
            | (ColumnKind::Growth, PropertyValue::Growth(_))
            | (ColumnKind::Modifier, PropertyValue::Modifier(_)) => true,
            (ColumnKind::Enum(names), PropertyValue::Enum(name)) => names.contains(name),
            (ColumnKind::List(kind), PropertyValue::List(items)) => {
                items.iter().all(|item| kind.fits(item))
            }
            _ => false,
        }
    }

    /// `value` as this kind where that loses nothing worth keeping: numbers
    /// into other numbers, a price into a constant curve, names into text.
    pub fn convert(&self, value: &PropertyValue) -> Option<PropertyValue> {
        if self.fits(value) {
            return Some(value.clone());
        }
        let number = match value {
            PropertyValue::Int(value) => Some(Big::from(*value)),
            PropertyValue::Float(value) => Some(Big::from(*value)),
            PropertyValue::Big(value) => Some(*value),
            _ => None,
        };
        match (self, value) {
            (ColumnKind::Int, _) => {
                let whole = number?.round().to_f64();
                (whole.abs() < 9e18).then_some(PropertyValue::Int(whole as i64))
            }
            (ColumnKind::Float, _) => {
                let number = number?;
                // beyond that an f64 only has its largest value left
                (number.exponent() < 308).then_some(PropertyValue::Float(number.to_f64()))
            }
            (ColumnKind::Big, _) => Some(PropertyValue::Big(number?)),
            (ColumnKind::Growth, _) => {
                Some(PropertyValue::Growth(Growth::Constant { value: number? }))
            }
            (ColumnKind::String | ColumnKind::Row { .. }, PropertyValue::Enum(name)) => {
                Some(PropertyValue::String(name.clone()))
            }
            (ColumnKind::Enum(names), PropertyValue::String(name)) => names
                .contains(name)
                .then(|| PropertyValue::Enum(name.clone())),
            (ColumnKind::List(kind), PropertyValue::List(items)) => {
                let items: Option<Vec<_>> = items.iter().map(|item| kind.convert(item)).collect();
                items.map(PropertyValue::List)
            }
            // a single value becomes a list of one
            (ColumnKind::List(kind), _) => Some(PropertyValue::List(vec![kind.convert(value)?])),
            _ => None,
        }
    }
}

impl TableDef {
    /// Position of the column called `name`.
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|column| column.name == name)
    }

    pub fn row(&self, id: &str) -> Option<&RowDef> {
        self.rows.iter().find(|row| row.id == id)
    }

    /// Makes every row as long as the column list and replaces cells of the
    /// wrong kind.
    pub fn repair(&mut self) {
        for row in &mut self.rows {
            row.cells.truncate(self.columns.len());
            for (index, column) in self.columns.iter().enumerate() {
                match row.cells.get_mut(index) {
                    Some(cell) if column.kind.fits(cell) => {}
                    Some(cell) => {
                        *cell = (column.kind.convert(cell))
                            .unwrap_or_else(|| column.kind.default_value());
                    }
                    None => row.cells.push(column.kind.default_value()),
                }
            }
        }
    }

    /// What the editor warns about. `others` finds the tables rows refer to,
    /// an empty name is this table.
    pub fn problems<'a>(
        &'a self,
        others: &dyn Fn(&str) -> Option<&'a TableDef>,
    ) -> Vec<TableProblem> {
        let mut problems = Vec::new();
        let mut names = HashSet::new();
        for (column, def) in self.columns.iter().enumerate() {
            if !names.insert(def.name.as_str()) {
                problems.push(TableProblem::DuplicateColumn { column });
            }
        }
        let mut ids = HashSet::new();
        for (row, def) in self.rows.iter().enumerate() {
            if def.id.is_empty() {
                problems.push(TableProblem::EmptyId { row });
            } else if !ids.insert(def.id.as_str()) {
                problems.push(TableProblem::DuplicateId { row });
            }
        }
        for (column, def) in self.columns.iter().enumerate() {
            let (table, many) = match &def.kind {
                ColumnKind::Row { table } => (table, false),
                ColumnKind::List(kind) => match &**kind {
                    ColumnKind::Row { table } => (table, true),
                    _ => continue,
                },
                _ => continue,
            };
            let target = if table.is_empty() {
                Some(self)
            } else {
                others(table)
            };
            let known = |value: &PropertyValue| match value {
                // nothing chosen yet is fine
                PropertyValue::String(id) => {
                    id.is_empty() || target.is_some_and(|target| target.row(id).is_some())
                }
                _ => true,
            };
            for (row, def) in self.rows.iter().enumerate() {
                let fine = match def.cells.get(column) {
                    Some(PropertyValue::List(items)) if many => items.iter().all(known),
                    Some(cell) => known(cell),
                    None => true,
                };
                if !fine {
                    problems.push(TableProblem::MissingRow { row, column });
                }
            }
        }
        for (column, def) in self.columns.iter().enumerate() {
            let modifiers = match &def.kind {
                ColumnKind::Modifier => true,
                ColumnKind::List(kind) => **kind == ColumnKind::Modifier,
                _ => false,
            };
            if !modifiers {
                continue;
            }
            let named = |value: &PropertyValue| match value {
                PropertyValue::Modifier(modifier) => !modifier.stat.is_empty(),
                _ => true,
            };
            for (row, def) in self.rows.iter().enumerate() {
                let fine = match def.cells.get(column) {
                    Some(PropertyValue::List(items)) => items.iter().all(named),
                    Some(cell) => named(cell),
                    None => true,
                };
                if !fine {
                    problems.push(TableProblem::EmptyStat { row, column });
                }
            }
        }
        problems
    }
}

impl Document for TableDef {
    const KIND: DocumentKind = DocumentKind::Table;
}
