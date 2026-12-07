use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use mge_save::file::{
    Document, Migration, SaveError, check_slot, delete, migrate, read_with_backups, slot_file,
    slots, write_atomic,
};
use mge_save::text;
use serde_json::{Map, Value, json};

const GAME: &str = "test-game";

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mge_save_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn sections(gold: u32) -> Map<String, Value> {
    let mut sections = Map::new();
    sections.insert("economy".into(), json!({ "gold": gold, "rate": 0.1 }));
    sections
}

fn document(gold: u32) -> Document {
    Document::new(GAME, 1, 12.5, sections(gold))
}

fn gold(document: &Document) -> u64 {
    document.sections["economy"]["gold"].as_u64().unwrap()
}

#[test]
fn a_written_file_can_be_read() {
    let path = slot_file(&folder("read"), "main");
    let written = document(3);
    write_atomic(&path, &written.to_bytes()).unwrap();
    let read = read_with_backups(&path, GAME, 1).unwrap();
    assert_eq!(read.document, written);
    assert!(!read.from_backup);
    assert!(!path.with_extension("tmp").exists());
}

#[test]
fn an_interrupted_write_leaves_the_old_file() {
    let path = slot_file(&folder("interrupted"), "main");
    write_atomic(&path, &document(3).to_bytes()).unwrap();
    // a write that died half way
    let half = document(4).to_bytes();
    fs::write(path.with_extension("tmp"), &half[..half.len() / 2]).unwrap();
    let read = read_with_backups(&path, GAME, 1).unwrap();
    assert_eq!(gold(&read.document), 3);
    // the next write is not bothered by what was left
    write_atomic(&path, &document(5).to_bytes()).unwrap();
    assert_eq!(
        gold(&read_with_backups(&path, GAME, 1).unwrap().document),
        5
    );
}

#[test]
fn a_damaged_file_falls_back_to_the_backup() {
    let path = slot_file(&folder("damaged"), "main");
    write_atomic(&path, &document(1).to_bytes()).unwrap();
    write_atomic(&path, &document(2).to_bytes()).unwrap();
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    let read = read_with_backups(&path, GAME, 1).unwrap();
    assert!(read.from_backup);
    assert_eq!(gold(&read.document), 1);

    // a crash between the renames leaves no main file at all
    fs::remove_file(&path).unwrap();
    assert_eq!(
        gold(&read_with_backups(&path, GAME, 1).unwrap().document),
        1
    );

    fs::write(path.with_extension("bak1"), b"{").unwrap();
    assert!(matches!(
        read_with_backups(&path, GAME, 1),
        Err(SaveError::Damaged)
    ));
    fs::remove_file(path.with_extension("bak1")).unwrap();
    assert!(matches!(
        read_with_backups(&path, GAME, 1),
        Err(SaveError::Missing)
    ));
}

#[test]
fn backups_rotate() {
    let path = slot_file(&folder("rotate"), "main");
    for gold in 1..=4 {
        write_atomic(&path, &document(gold).to_bytes()).unwrap();
    }
    let read =
        |file: PathBuf| gold(&Document::from_bytes(&fs::read(file).unwrap(), GAME, 1).unwrap());
    assert_eq!(read(path.clone()), 4);
    assert_eq!(read(path.with_extension("bak1")), 3);
    assert_eq!(read(path.with_extension("bak2")), 2);
}

#[test]
fn the_checksum_detects_a_changed_section() {
    let mut changed = document(3);
    changed.sections = sections(4);
    assert!(matches!(
        Document::from_bytes(&changed.to_bytes(), GAME, 1),
        Err(SaveError::Damaged)
    ));
    changed.seal();
    assert!(Document::from_bytes(&changed.to_bytes(), GAME, 1).is_ok());
}

#[test]
fn floats_keep_their_checksum() {
    let mut sections = Map::new();
    let values: Vec<f64> = (1..200)
        .map(|at| 1.0 / f64::from(at) * 1e17 + 0.1)
        .collect();
    sections.insert("values".into(), json!(values));
    let document = Document::new(GAME, 1, 0.1 + 0.2, sections);
    assert_eq!(
        Document::from_bytes(&document.to_bytes(), GAME, 1).unwrap(),
        document
    );
}

#[test]
fn a_save_of_another_game_is_refused() {
    let path = slot_file(&folder("foreign"), "main");
    write_atomic(&path, &document(1).to_bytes()).unwrap();
    assert!(matches!(
        read_with_backups(&path, "other-game", 1),
        Err(SaveError::Foreign)
    ));
}

#[test]
fn a_newer_save_is_not_loaded() {
    let path = slot_file(&folder("newer"), "main");
    // an older backup must not be taken instead
    write_atomic(&path, &document(1).to_bytes()).unwrap();
    let newer = Document::new(GAME, 5, 0.0, sections(2));
    write_atomic(&path, &newer.to_bytes()).unwrap();
    assert!(matches!(
        read_with_backups(&path, GAME, 4),
        Err(SaveError::Newer {
            found: 5,
            supported: 4
        })
    ));
}

fn rename(sections: &mut Map<String, Value>) {
    let economy = sections.remove("economy").unwrap();
    sections.insert("money".into(), economy);
}

fn double(sections: &mut Map<String, Value>) {
    let gold = sections["money"]["gold"].as_u64().unwrap();
    sections["money"]["gold"] = json!(gold * 2);
}

#[test]
fn migrations_run_in_order() {
    let mut migrations: BTreeMap<u32, Migration> = BTreeMap::new();
    migrations.insert(2, double);
    migrations.insert(1, rename);
    let mut old = document(3);
    assert_eq!(migrate(&mut old, &migrations, 3).unwrap(), Some(1));
    assert_eq!(old.version, 3);
    assert_eq!(old.sections["money"]["gold"], json!(6));
    // still a sound document
    assert!(Document::from_bytes(&old.to_bytes(), GAME, 3).is_ok());
    assert_eq!(migrate(&mut old, &migrations, 3).unwrap(), None);

    let mut ancient = Document::new(GAME, 0, 0.0, sections(1));
    assert!(matches!(
        migrate(&mut ancient, &migrations, 3),
        Err(SaveError::Format(_))
    ));
}

#[test]
fn slot_names_are_checked() {
    for fine in ["main", "slot-2", "a_b", "0", &"x".repeat(32)] {
        assert!(check_slot(fine).is_ok(), "{fine}");
    }
    for bad in ["", "Main", "a b", "../x", "a.b", "ä", &"x".repeat(33)] {
        assert!(
            matches!(check_slot(bad), Err(SaveError::Format(_))),
            "{bad}"
        );
    }
}

#[test]
fn slots_are_listed_and_deleted() {
    let folder = folder("slots");
    let mut first = document(1);
    first.saved_at = 100;
    let mut second = document(2);
    second.saved_at = 200;
    second.play_time = 60.0;
    write_atomic(&slot_file(&folder, "first"), &first.to_bytes()).unwrap();
    write_atomic(&slot_file(&folder, "first"), &first.to_bytes()).unwrap();
    write_atomic(&slot_file(&folder, "second"), &second.to_bytes()).unwrap();
    fs::write(slot_file(&folder, "broken"), b"{").unwrap();
    // neither a copy from before a migration nor a save of another game is a slot
    fs::write(folder.join("first.v1.json"), first.to_bytes()).unwrap();
    let other = Document::new("other-game", 1, 0.0, Map::new());
    fs::write(slot_file(&folder, "other"), other.to_bytes()).unwrap();

    let found = slots(&folder, GAME);
    let names: Vec<&str> = found.iter().map(|slot| slot.name.as_str()).collect();
    assert_eq!(names, ["second", "first", "broken"]);
    assert_eq!((found[0].saved_at, found[0].play_time), (200, 60.0));
    assert!(found[2].damaged && !found[0].damaged);

    delete(&folder, "first").unwrap();
    assert!(!slot_file(&folder, "first").exists());
    assert!(!slot_file(&folder, "first").with_extension("bak1").exists());
    delete(&folder, "first").unwrap();
    assert_eq!(slots(&folder, GAME).len(), 2);
}

#[test]
fn exported_text_imports_again() {
    let document = document(42);
    let exported = text::export(&document);
    assert!(exported.bytes().all(|byte| byte.is_ascii_graphic()));
    assert_eq!(text::import(&exported, GAME, 1).unwrap(), document);
    // pasted text comes with line breaks
    let (start, end) = exported.split_at(exported.len() / 2);
    assert_eq!(
        text::import(&format!(" {start}\n{end}\n"), GAME, 1).unwrap(),
        document
    );
    assert!(matches!(
        text::import("not a save!", GAME, 1),
        Err(SaveError::Format(_))
    ));
    // letters alone are base64, but of nothing that unpacks
    assert!(matches!(
        text::import("not a save", GAME, 1),
        Err(SaveError::Damaged)
    ));
    assert!(matches!(
        text::import(&exported, "other-game", 1),
        Err(SaveError::Foreign)
    ));
}
