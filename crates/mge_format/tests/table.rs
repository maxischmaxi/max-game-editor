use mge_format::*;
use mge_num::{Big, Growth, ModOp, Modifier};

fn column(name: &str, kind: ColumnKind) -> ColumnDef {
    ColumnDef {
        name: name.to_owned(),
        kind,
        doc: String::new(),
    }
}

fn text(value: &str) -> PropertyValue {
    PropertyValue::String(value.to_owned())
}

fn generators() -> TableDef {
    let cost = Growth::Exponential {
        base: Big::from(15.0),
        rate: 1.15,
    };
    TableDef {
        row_type: "GeneratorRow".to_owned(),
        columns: vec![
            column("name", ColumnKind::String),
            column("cost", ColumnKind::Growth),
            column("production", ColumnKind::Big),
            column("icon", ColumnKind::Asset),
            column(
                "needs",
                ColumnKind::Row {
                    table: String::new(),
                },
            ),
            column(
                "tags",
                ColumnKind::List(Box::new(ColumnKind::Enum(vec![
                    "early".into(),
                    "late".into(),
                ]))),
            ),
        ],
        rows: vec![
            RowDef {
                id: "farm".to_owned(),
                cells: vec![
                    text("Farm"),
                    PropertyValue::Growth(cost),
                    PropertyValue::Big(Big::new(1.5, 400)),
                    PropertyValue::Asset("icons/farm.png".into()),
                    text(""),
                    PropertyValue::List(vec![PropertyValue::Enum("early".into())]),
                ],
            },
            RowDef {
                id: "mine".to_owned(),
                cells: vec![
                    text("Mine"),
                    PropertyValue::Growth(cost),
                    PropertyValue::Big(Big::from(8.0)),
                    PropertyValue::Asset("icons/mine.png".into()),
                    text("farm"),
                    PropertyValue::List(Vec::new()),
                ],
            },
        ],
    }
}

#[test]
fn tables_round_trip() {
    let table = generators();
    let ron = table.to_ron().unwrap();
    assert_eq!(TableDef::from_ron(&ron).unwrap(), table);
    // numbers beyond f64 are written the way they are typed
    assert!(ron.contains("\"1.5e400\""), "{ron}");
    let bytes = table.to_bytes().unwrap();
    assert_eq!(TableDef::decode(&bytes).unwrap(), table);
    assert!(matches!(
        MapDef::from_bytes(&bytes),
        Err(FormatError::Kind { found: 12, .. })
    ));
    assert_eq!(
        table.refs(),
        vec!["icons/farm.png".into(), "icons/mine.png".into()]
    );
    assert_eq!(table.column("production"), Some(2));
    assert_eq!(table.row("mine").unwrap().cells[0], text("Mine"));
    assert!(table.row("well").is_none());
}

#[test]
fn repair_fills_missing_cells() {
    let mut table = generators();
    table.rows[0].cells.truncate(2);
    table.rows[1].cells.push(PropertyValue::Bool(true));
    table.columns.push(column("unlocked", ColumnKind::Bool));
    table.repair();
    for row in &table.rows {
        assert_eq!(row.cells.len(), table.columns.len());
        for (cell, column) in row.cells.iter().zip(&table.columns) {
            assert!(column.kind.fits(cell), "{} in {}", column.name, row.id);
        }
    }
    assert_eq!(table.rows[0].cells[2], PropertyValue::Big(Big::ZERO));
    // what was there stays
    assert_eq!(table.rows[1].cells[6], PropertyValue::Bool(true));
    let untouched = generators();
    assert_eq!(table.rows[1].cells[..6], untouched.rows[1].cells[..]);
}

#[test]
fn repair_replaces_wrong_kinds() {
    let mut table = generators();
    table.rows[0].cells[0] = PropertyValue::Bool(true);
    // a plain number where a big one belongs is kept
    table.rows[0].cells[2] = PropertyValue::Int(40);
    table.rows[1].cells[5] = PropertyValue::List(vec![PropertyValue::Enum("never".into())]);
    table.repair();
    assert_eq!(table.rows[0].cells[0], text(""));
    assert_eq!(table.rows[0].cells[2], PropertyValue::Big(Big::from(40.0)));
    assert_eq!(table.rows[1].cells[5], PropertyValue::List(Vec::new()));
}

#[test]
fn kinds_convert_what_fits() {
    let convert = |kind: ColumnKind, value: PropertyValue| kind.convert(&value);
    assert_eq!(
        convert(ColumnKind::Float, PropertyValue::Int(3)),
        Some(PropertyValue::Float(3.0))
    );
    assert_eq!(
        convert(ColumnKind::Int, PropertyValue::Float(2.6)),
        Some(PropertyValue::Int(3))
    );
    // too large for the kind
    assert_eq!(
        convert(ColumnKind::Float, PropertyValue::Big(Big::new(1.0, 400))),
        None
    );
    assert_eq!(
        convert(ColumnKind::Int, PropertyValue::Big(Big::new(1.0, 30))),
        None
    );
    assert_eq!(
        convert(ColumnKind::Growth, PropertyValue::Int(5)),
        Some(PropertyValue::Growth(Growth::Constant {
            value: Big::from(5.0)
        }))
    );
    let names = ColumnKind::Enum(vec!["a".into()]);
    assert_eq!(
        names.convert(&text("a")),
        Some(PropertyValue::Enum("a".into()))
    );
    assert_eq!(names.convert(&text("b")), None);
    assert_eq!(
        convert(
            ColumnKind::List(Box::new(ColumnKind::Float)),
            PropertyValue::Int(2)
        ),
        Some(PropertyValue::List(vec![PropertyValue::Float(2.0)]))
    );
    assert_eq!(convert(ColumnKind::Bool, text("yes")), None);
}

#[test]
fn duplicate_ids_are_a_problem() {
    let mut table = generators();
    assert_eq!(table.problems(&|_| None), []);
    table.rows[1].id = "farm".to_owned();
    table.rows.push(RowDef::default());
    table.columns.push(column("name", ColumnKind::String));
    table.repair();
    let problems = table.problems(&|_| None);
    assert!(problems.contains(&TableProblem::DuplicateId { row: 1 }));
    assert!(problems.contains(&TableProblem::EmptyId { row: 2 }));
    assert!(problems.contains(&TableProblem::DuplicateColumn { column: 6 }));
    assert!(!problems.contains(&TableProblem::DuplicateId { row: 0 }));
}

#[test]
fn a_missing_row_reference_is_a_problem() {
    let mut table = generators();
    table.rows[0].cells[4] = text("well");
    let missing = TableProblem::MissingRow { row: 0, column: 4 };
    assert_eq!(table.problems(&|_| None), std::slice::from_ref(&missing));

    // the same through another table and inside a list
    let upgrades = TableDef {
        columns: vec![
            column(
                "for",
                ColumnKind::Row {
                    table: "generators".into(),
                },
            ),
            column(
                "also",
                ColumnKind::List(Box::new(ColumnKind::Row {
                    table: "generators".into(),
                })),
            ),
        ],
        rows: vec![RowDef {
            id: "plough".to_owned(),
            cells: vec![
                text("farm"),
                PropertyValue::List(vec![text("mine"), text("well")]),
            ],
        }],
        ..Default::default()
    };
    let generators = generators();
    let find = |name: &str| (name == "generators").then_some(&generators);
    assert_eq!(
        upgrades.problems(&find),
        [TableProblem::MissingRow { row: 0, column: 1 }]
    );
    // a table that is not there misses every row
    assert_eq!(upgrades.problems(&|_| None).len(), 2);
}

fn upgrades() -> TableDef {
    let double = PropertyValue::Modifier(Modifier::new("production/farm", ModOp::More, 2.0));
    let faster = PropertyValue::Modifier(Modifier::new("production", ModOp::Increase, 0.1));
    TableDef {
        columns: vec![
            column("effect", ColumnKind::Modifier),
            column("effects", ColumnKind::List(Box::new(ColumnKind::Modifier))),
        ],
        rows: vec![RowDef {
            id: "plough".to_owned(),
            cells: vec![double.clone(), PropertyValue::List(vec![double, faster])],
        }],
        ..Default::default()
    }
}

#[test]
fn modifiers_round_trip() {
    let table = upgrades();
    let ron = table.to_ron().unwrap();
    assert_eq!(TableDef::from_ron(&ron).unwrap(), table);
    let bytes = table.to_bytes().unwrap();
    assert_eq!(TableDef::decode(&bytes).unwrap(), table);
    for (cell, column) in table.rows[0].cells.iter().zip(&table.columns) {
        assert!(column.kind.fits(cell), "{}", column.name);
    }
    assert!(!ColumnKind::Modifier.fits(&PropertyValue::Int(2)));
    // a number says nothing about the stat
    assert_eq!(ColumnKind::Modifier.convert(&PropertyValue::Int(2)), None);
    assert_eq!(
        ColumnKind::Modifier.default_value(),
        PropertyValue::Modifier(Modifier::default())
    );
    // a single modifier becomes a list of one
    assert_eq!(
        table.columns[1].kind.convert(&table.rows[0].cells[0]),
        Some(PropertyValue::List(vec![table.rows[0].cells[0].clone()]))
    );
}

#[test]
fn a_modifier_without_a_stat_is_a_problem() {
    let mut table = upgrades();
    assert_eq!(table.problems(&|_| None), []);
    table.rows[0].cells[0] = ColumnKind::Modifier.default_value();
    assert_eq!(
        table.problems(&|_| None),
        [TableProblem::EmptyStat { row: 0, column: 0 }]
    );
    let PropertyValue::List(items) = &mut table.rows[0].cells[1] else {
        panic!("not a list");
    };
    items.push(ColumnKind::Modifier.default_value());
    assert_eq!(
        table.problems(&|_| None),
        [
            TableProblem::EmptyStat { row: 0, column: 0 },
            TableProblem::EmptyStat { row: 0, column: 1 },
        ]
    );
}

#[test]
fn old_worlds_load_without_documents() {
    let text = r#"(
        version: 6,
        data: (
            name: "demo",
            maps: [(name: "main", path: "maps/main.map.ron")],
        ),
    )"#;
    let mut world = WorldDef::from_ron(text).unwrap();
    assert!(world.documents.is_empty());
    world.documents.push(NamedRef {
        name: "prices".to_owned(),
        path: "tables/prices.table.ron".into(),
    });
    let back = WorldDef::from_ron(&world.to_ron().unwrap()).unwrap();
    assert_eq!(back, world);
    assert_eq!(
        back.document("prices", "table"),
        Some(&"tables/prices.table.ron".into())
    );
    assert!(back.document("prices", "map").is_none());
    assert!(back.document("costs", "table").is_none());
    assert_eq!(world.refs().len(), 2);
    // exported the list points at the binary files
    let mut exported = world.clone();
    exported.visit_refs(&mut |reference| *reference = reference.to_binary());
    assert_eq!(
        exported.document("prices", "table"),
        Some(&"tables/prices.table.bin".into())
    );
}
