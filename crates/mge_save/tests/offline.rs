use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use mge_save::file::{Document, slot_file};
use mge_save::{
    AfterReset, BeforeReset, OfflineProgress, OfflineSettings, SaveAppExt, SaveClock, SavePlugin,
    SaveSection, Saves,
};
use serde::{Deserialize, Serialize};

const GAME: &str = "test-game";
const HOUR: u64 = 3600;
/// Some moment, in unix seconds.
const T: u64 = 1_800_000_000;

/// What a prestige takes away.
#[derive(Resource, Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Run {
    gold: u64,
}

impl SaveSection for Run {
    const KEY: &'static str = "run";
}

/// What a prestige pays.
#[derive(Resource, Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Prestige {
    points: u64,
}

impl SaveSection for Prestige {
    const KEY: &'static str = "prestige";
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mge_save_off_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    folder
}

/// An app whose clock shows what the returned counter holds.
fn app(folder: &Path) -> (App, Arc<AtomicU64>) {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        SavePlugin {
            game: GAME.to_owned(),
            autosave: 0.0,
            folder: Some(folder.to_owned()),
            offline: Some(OfflineSettings::default()),
            ..Default::default()
        },
    ))
    .save_resource_in::<Run>("run")
    .save_resource::<Prestige>();
    let clock = Arc::new(AtomicU64::new(T));
    let shown = clock.clone();
    app.world_mut().resource_mut::<SaveClock>().now =
        Box::new(move || shown.load(Ordering::Relaxed));
    (app, clock)
}

fn saves<T: 'static>(
    app: &mut App,
    mut ask: impl FnMut(&mut Saves) -> T + Send + Sync + 'static,
) -> T {
    app.world_mut()
        .run_system_once(move |mut saves: Saves| ask(&mut saves))
        .unwrap()
}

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

/// Saves, lets the clock show `now` and loads again.
fn come_back(app: &mut App, clock: &AtomicU64, now: u64) -> Vec<OfflineProgress> {
    saves(app, |saves| saves.save());
    settle(app);
    clock.store(now, Ordering::Relaxed);
    saves(app, |saves| saves.load("main"));
    settle(app);
    messages(app)
}

fn on_disk(path: &Path) -> Document {
    Document::from_bytes(&fs::read(path).unwrap(), GAME, u32::MAX).unwrap()
}

#[test]
fn time_away_is_reported_after_a_load() {
    let folder = folder("away");
    let (mut app, clock) = app(&folder);
    saves(&mut app, |saves| saves.new_game("main"));
    app.update();
    // a restart is no absence
    assert_eq!(come_back(&mut app, &clock, T + 30), Vec::new());
    let found = come_back(&mut app, &clock, T + 2 * HOUR);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].seconds, (2 * HOUR - 30) as f64);
    assert!(!found[0].capped && !found[0].clock_suspicious);
    assert_eq!(found[0].efficiency, 1.0);
    let found = come_back(&mut app, &clock, T + 100 * HOUR);
    assert_eq!(found[0].seconds, (8 * HOUR) as f64);
    assert_eq!(found[0].away, (98 * HOUR) as f64);
    assert!(found[0].capped);
}

#[test]
fn collecting_twice_by_moving_the_clock_fails() {
    let folder = folder("twice");
    let (mut app, clock) = app(&folder);
    saves(&mut app, |saves| saves.new_game("main"));
    app.update();
    let found = come_back(&mut app, &clock, T + 8 * HOUR);
    assert_eq!(found[0].seconds, (8 * HOUR) as f64);
    // the clock goes back, to collect the same hours again
    let found = come_back(&mut app, &clock, T + HOUR);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].seconds, 0.0);
    assert!(found[0].clock_suspicious);
    assert_eq!(
        on_disk(&slot_file(&folder, "main")).highest_seen,
        T + 8 * HOUR
    );
    // only time after the latest moment ever seen counts
    let found = come_back(&mut app, &clock, T + 9 * HOUR);
    assert_eq!(found[0].seconds, HOUR as f64);
    assert!(!found[0].clock_suspicious);
}

#[test]
fn the_override_wins_over_the_clock() {
    let folder = folder("override");
    let (mut app, clock) = app(&folder);
    saves(&mut app, |saves| saves.new_game("main"));
    app.update();
    saves(&mut app, |saves| saves.pretend_away(7200.0));
    let found = come_back(&mut app, &clock, T + 5);
    assert_eq!(found[0].seconds, 7200.0);
    // it holds for one load
    assert_eq!(come_back(&mut app, &clock, T + 10), Vec::new());
}

#[test]
fn a_reset_only_touches_its_group() {
    let folder = folder("reset");
    let (mut app, _) = app(&folder);
    saves(&mut app, |saves| saves.new_game("main"));
    app.update();
    app.world_mut().resource_mut::<Run>().gold = 500;
    app.world_mut().resource_mut::<Prestige>().points = 3;
    saves(&mut app, |saves| saves.reset("run"));
    settle(&mut app);
    assert_eq!(app.world().resource::<Run>().gold, 0);
    assert_eq!(app.world().resource::<Prestige>().points, 3);
    assert_eq!(messages::<AfterReset>(&mut app).len(), 1);
    // the reset is saved at once
    let saved = on_disk(&slot_file(&folder, "main"));
    assert_eq!(saved.sections["run"]["gold"], 0);
    assert_eq!(saved.sections["prestige"]["points"], 3);
}

#[test]
fn before_reset_sees_the_old_state() {
    let folder = folder("before");
    let (mut app, _) = app(&folder);
    // a prestige pays a point per hundred gold
    app.add_systems(
        Update,
        |mut resets: MessageReader<BeforeReset>, run: Res<Run>, mut prestige: ResMut<Prestige>| {
            for reset in resets.read() {
                assert_eq!(reset.group, "run");
                prestige.points += run.gold / 100;
            }
        },
    );
    saves(&mut app, |saves| saves.new_game("main"));
    app.update();
    app.world_mut().resource_mut::<Run>().gold = 500;
    saves(&mut app, |saves| saves.reset("run"));
    settle(&mut app);
    assert_eq!(app.world().resource::<Run>().gold, 0);
    assert_eq!(app.world().resource::<Prestige>().points, 5);
}

#[test]
fn a_reset_keeps_a_copy() {
    let folder = folder("copy");
    let (mut app, _) = app(&folder);
    saves(&mut app, |saves| saves.new_game("main"));
    app.update();
    app.world_mut().resource_mut::<Run>().gold = 500;
    saves(&mut app, |saves| saves.reset("run"));
    settle(&mut app);
    let copy = on_disk(&folder.join("main.before-run.json"));
    assert_eq!(copy.sections["run"]["gold"], 500);
    // the copy is no slot
    let slots = saves(&mut app, |saves| saves.slots());
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].name, "main");
}
