use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bevy::app::AppExit;
use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use bevy::window::WindowFocused;
use mge_save::file::{Document, slot_file, write_atomic};
use mge_save::{
    PlayTime, SaveAppExt, SaveExported, SaveFailed, SaveLoaded, SavePlugin, SaveSection, Saves,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

const GAME: &str = "test-game";

#[derive(Resource, Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Economy {
    gold: u64,
    #[serde(default)]
    gems: u64,
}

impl SaveSection for Economy {
    const KEY: &'static str = "economy";
}

#[derive(Resource, Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Settings {
    volume: f32,
}

impl SaveSection for Settings {
    const KEY: &'static str = "settings";
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mge_save_app_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    folder
}

fn plugin(folder: &Path, version: u32) -> SavePlugin {
    SavePlugin {
        game: GAME.to_owned(),
        version,
        autosave: 0.0,
        folder: Some(folder.to_owned()),
        ..Default::default()
    }
}

fn app(folder: &Path, version: u32) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, plugin(folder, version)))
        .save_resource::<Economy>()
        .save_resource::<Settings>();
    app
}

fn saves<T: 'static>(
    app: &mut App,
    mut ask: impl FnMut(&mut Saves) -> T + Send + Sync + 'static,
) -> T {
    app.world_mut()
        .run_system_once(move |mut saves: Saves| ask(&mut saves))
        .unwrap()
}

/// Runs frames until the threads are done.
fn settle(app: &mut App) {
    for _ in 0..2000 {
        app.update();
        if !saves(app, |saves| saves.busy()) {
            app.update();
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the save never finished");
}

fn messages<M: Message + Clone>(app: &mut App) -> Vec<M> {
    app.world_mut()
        .resource_mut::<Messages<M>>()
        .drain()
        .collect()
}

fn gold(app: &App) -> u64 {
    app.world().resource::<Economy>().gold
}

fn on_disk(folder: &Path, slot: &str) -> Document {
    let bytes = fs::read(slot_file(folder, slot)).unwrap();
    Document::from_bytes(&bytes, GAME, u32::MAX).unwrap()
}

fn write(folder: &Path, slot: &str, version: u32, sections: Value) {
    let Value::Object(sections) = sections else {
        panic!()
    };
    let document = Document::new(GAME, version, 30.0, sections);
    write_atomic(&slot_file(folder, slot), &document.to_bytes()).unwrap();
}

#[test]
fn resources_are_restored() {
    let folder = folder("restore");
    let mut app = app(&folder, 1);
    app.update();
    app.world_mut().resource_mut::<Economy>().gold = 7;
    app.world_mut().resource_mut::<Settings>().volume = 0.5;
    app.world_mut().resource_mut::<PlayTime>().0 = 90.0;
    saves(&mut app, |saves| saves.save_to("main"));
    settle(&mut app);
    assert_eq!(
        saves(&mut app, |saves| saves.current().map(str::to_owned)).as_deref(),
        Some("main")
    );

    app.world_mut().resource_mut::<Economy>().gold = 1000;
    app.world_mut().resource_mut::<Settings>().volume = 1.0;
    messages::<SaveLoaded>(&mut app);
    saves(&mut app, |saves| saves.load("main"));
    settle(&mut app);
    assert_eq!(gold(&app), 7);
    assert_eq!(app.world().resource::<Settings>().volume, 0.5);
    assert!(app.world().resource::<PlayTime>().0 >= 90.0);
    let loaded = messages::<SaveLoaded>(&mut app);
    assert_eq!(loaded.len(), 1);
    assert!(!loaded[0].from_backup && loaded[0].migrated_from.is_none());

    let slots = saves(&mut app, |saves| saves.slots());
    assert_eq!(slots.len(), 1);
    assert!(slots[0].play_time >= 90.0 && slots[0].saved_at > 0);
}

#[test]
fn a_slot_without_a_save_starts_fresh() {
    let folder = folder("fresh");
    let mut app = app(&folder, 1);
    saves(&mut app, |saves| saves.load("main"));
    settle(&mut app);
    let failed = messages::<SaveFailed>(&mut app);
    assert!(failed.len() == 1 && failed[0].missing);
    // the slot is the current one all the same
    app.world_mut().resource_mut::<Economy>().gold = 3;
    saves(&mut app, |saves| saves.save());
    settle(&mut app);
    assert_eq!(
        on_disk(&folder, "main").sections["economy"]["gold"],
        json!(3)
    );

    saves(&mut app, |saves| saves.save_to("No Slot"));
    app.update();
    assert_eq!(messages::<SaveFailed>(&mut app).len(), 1);
}

#[test]
fn new_game_resets_sections() {
    let folder = folder("new_game");
    write(
        &folder,
        "main",
        1,
        json!({ "economy": { "gold": 5 }, "mod": { "a": 1 } }),
    );
    let mut app = app(&folder, 1);
    saves(&mut app, |saves| saves.load("main"));
    settle(&mut app);
    assert_eq!(gold(&app), 5);
    saves(&mut app, |saves| saves.new_game("second"));
    settle(&mut app);
    assert_eq!(gold(&app), 0);
    // the 30 seconds of the loaded save are gone
    assert!(app.world().resource::<PlayTime>().0 < 1.0);
    saves(&mut app, |saves| saves.save());
    settle(&mut app);
    let second = on_disk(&folder, "second");
    assert!(!second.sections.contains_key("mod"));
    assert_eq!(
        on_disk(&folder, "main").sections["economy"]["gold"],
        json!(5)
    );
}

#[test]
fn unknown_sections_survive_a_round_trip() {
    let folder = folder("unknown");
    write(
        &folder,
        "main",
        1,
        json!({ "economy": { "gold": 5 }, "mod": { "list": [1, 2, 3] } }),
    );
    let mut app = app(&folder, 1);
    saves(&mut app, |saves| saves.load("main"));
    settle(&mut app);
    app.world_mut().resource_mut::<Economy>().gold = 6;
    saves(&mut app, |saves| saves.save());
    settle(&mut app);
    let document = on_disk(&folder, "main");
    assert_eq!(document.sections["mod"], json!({ "list": [1, 2, 3] }));
    assert_eq!(document.sections["economy"]["gold"], json!(6));
}

#[test]
fn a_broken_section_becomes_default() {
    let folder = folder("broken");
    write(
        &folder,
        "main",
        1,
        json!({ "economy": { "gold": "plenty" }, "settings": { "volume": 0.25 } }),
    );
    let mut app = app(&folder, 1);
    app.world_mut().resource_mut::<Economy>().gold = 9;
    saves(&mut app, |saves| saves.load("main"));
    settle(&mut app);
    assert_eq!(gold(&app), 0);
    assert_eq!(app.world().resource::<Settings>().volume, 0.25);
    assert_eq!(messages::<SaveLoaded>(&mut app).len(), 1);
}

fn gems(sections: &mut Map<String, Value>) {
    let gold = sections["economy"]["gold"].as_u64().unwrap();
    sections["economy"]["gems"] = json!(gold / 10);
}

#[test]
fn an_old_save_is_migrated_and_kept() {
    let folder = folder("migrate");
    write(&folder, "main", 1, json!({ "economy": { "gold": 50 } }));
    let mut app = app(&folder, 2);
    app.save_migration(1, gems);
    app.finish();
    saves(&mut app, |saves| saves.load("main"));
    settle(&mut app);
    assert_eq!(
        *app.world().resource::<Economy>(),
        Economy { gold: 50, gems: 5 }
    );
    assert_eq!(messages::<SaveLoaded>(&mut app)[0].migrated_from, Some(1));
    let copy = fs::read(folder.join("main.v1.json")).unwrap();
    assert_eq!(Document::from_bytes(&copy, GAME, 2).unwrap().version, 1);
    saves(&mut app, |saves| saves.save());
    settle(&mut app);
    assert_eq!(on_disk(&folder, "main").version, 2);
}

#[test]
#[should_panic(expected = "no migration")]
fn a_gap_in_migrations_panics() {
    let mut app = app(&folder("gap"), 4);
    app.save_migration(1, gems).save_migration(3, gems);
    app.finish();
}

#[test]
fn a_newer_save_is_never_written_over() {
    let folder = folder("newer");
    write(&folder, "main", 9, json!({ "economy": { "gold": 50 } }));
    let mut app = app(&folder, 2);
    saves(&mut app, |saves| saves.load("main"));
    settle(&mut app);
    assert_eq!(messages::<SaveFailed>(&mut app).len(), 1);
    saves(&mut app, |saves| saves.save());
    settle(&mut app);
    assert_eq!(on_disk(&folder, "main").version, 9);
    assert_eq!(on_disk(&folder, "main-recovered").version, 2);
}

#[test]
fn the_game_is_saved_on_its_own() {
    let folder = folder("auto");
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        SavePlugin {
            autosave: 0.02,
            ..plugin(&folder, 1)
        },
    ))
    .save_resource::<Economy>();
    // nothing is saved before a slot was chosen
    std::thread::sleep(Duration::from_millis(30));
    app.update();
    app.update();
    assert!(!folder.exists());
    saves(&mut app, |saves| saves.new_game("main"));
    app.update();
    app.world_mut().resource_mut::<Economy>().gold = 4;
    std::thread::sleep(Duration::from_millis(30));
    settle(&mut app);
    assert_eq!(
        on_disk(&folder, "main").sections["economy"]["gold"],
        json!(4)
    );

    // leaving saves at once, without a thread
    app.world_mut().resource_mut::<Economy>().gold = 5;
    app.world_mut().write_message(AppExit::Success);
    app.update();
    assert_eq!(
        on_disk(&folder, "main").sections["economy"]["gold"],
        json!(5)
    );
}

#[test]
fn a_window_left_alone_saves_the_game() {
    let folder = folder("focus");
    let mut app = app(&folder, 1);
    saves(&mut app, |saves| saves.new_game("main"));
    app.update();
    let window = app.world_mut().spawn_empty().id();
    app.world_mut().write_message(WindowFocused {
        window,
        focused: false,
    });
    app.update();
    assert!(!slot_file(&folder, "main").exists());
    // five seconds later
    let mut time = app.world_mut().resource_mut::<Time<Real>>();
    time.advance_by(Duration::from_secs(6));
    app.world_mut().run_schedule(Update);
    app.world_mut().run_schedule(Last);
    settle(&mut app);
    assert!(slot_file(&folder, "main").exists());
}

#[test]
fn a_game_travels_as_text() {
    let folder = folder("text");
    let mut app = app(&folder, 1);
    saves(&mut app, |saves| saves.new_game("main"));
    app.update();
    app.world_mut().resource_mut::<Economy>().gold = 77;
    saves(&mut app, |saves| saves.export_text());
    app.update();
    let text = messages::<SaveExported>(&mut app).remove(0).text;
    assert_eq!(text, mge_save::export_text(app.world()));

    app.world_mut().resource_mut::<Economy>().gold = 1;
    let taken = text.clone();
    saves(&mut app, move |saves| saves.import_text(&taken)).unwrap();
    settle(&mut app);
    assert_eq!(gold(&app), 77);
    assert!(saves(&mut app, |saves| saves.import_text("nonsense")).is_err());
}

#[test]
fn a_deleted_slot_is_gone() {
    let folder = folder("delete");
    let mut app = app(&folder, 1);
    saves(&mut app, |saves| saves.save_to("main"));
    settle(&mut app);
    saves(&mut app, |saves| saves.save());
    saves(&mut app, |saves| saves.delete("main"));
    settle(&mut app);
    assert!(saves(&mut app, |saves| saves.slots()).is_empty());
    assert!(saves(&mut app, |saves| saves.current().is_none()));
}
