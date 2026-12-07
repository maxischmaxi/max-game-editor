//! Save files for a game: the game says what is saved, this crate writes it
//! so that a crash never costs a save, keeps old saves loading and saves on
//! its own.
//!
//! ```ignore
//! app.add_plugins(SavePlugin { game: "my-game".into(), ..default() })
//!     .save_resource::<Economy>();
//! // later, in a system
//! saves.load("main");
//! ```

pub mod crash;
#[cfg(feature = "mge")]
pub mod entities;
pub mod file;
pub mod offline;
pub mod platform;
pub mod text;

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bevy::app::AppExit;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::WindowFocused;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

pub use crash::{install_panic_log, install_panic_log_in};
pub use file::{Document, Migration, SaveError, SlotInfo};
pub use offline::{Elapsed, OfflineProgress, OfflineSettings, elapsed, simulate};
pub use platform::{FileStorage, MemoryStorage, Storage};

use platform::Job;

/// Seconds a window may be out of focus before the game is saved.
const UNFOCUSED: f32 = 5.0;

pub struct SavePlugin {
    /// Folder name and "game" field, e.g. "max-incremental".
    pub game: String,
    /// Organisation for the data folder, may be empty.
    pub organisation: String,
    /// Current save version.
    pub version: u32,
    /// Seconds between autosaves, 0 = off.
    pub autosave: f32,
    /// Save when the app exits.
    pub save_on_exit: bool,
    /// Overrides the folder of the saves (tests, portable builds).
    pub folder: Option<PathBuf>,
    /// Keeps the saves somewhere else than the folder or the browser.
    pub storage: Option<Arc<dyn Storage>>,
    /// Credits the time away after a load, `None` for no offline progress.
    pub offline: Option<OfflineSettings>,
}

impl Default for SavePlugin {
    fn default() -> Self {
        Self {
            game: "game".to_owned(),
            organisation: String::new(),
            version: 1,
            // a browser tab is closed without a word
            autosave: if cfg!(target_arch = "wasm32") {
                10.0
            } else {
                30.0
            },
            save_on_exit: true,
            folder: None,
            storage: None,
            offline: None,
        }
    }
}

impl SavePlugin {
    /// Where the saves of this game are.
    pub fn folder(&self) -> PathBuf {
        (self.folder.clone())
            .or_else(|| Some(file::data_dir(&self.organisation, &self.game)?.join("saves")))
            .unwrap_or_else(|| PathBuf::from("saves"))
    }
}

impl Plugin for SavePlugin {
    fn build(&self, app: &mut App) {
        let folder = self.folder();
        let storage = (self.storage.clone())
            .unwrap_or_else(|| platform::default_storage(&self.game, folder.clone()));
        platform::watch_tab();
        app.insert_resource(SaveState {
            game: self.game.clone(),
            version: self.version,
            folder,
            storage,
            autosave: self.autosave,
            save_on_exit: self.save_on_exit,
            current: None,
            unknown: Map::new(),
            requests: VecDeque::new(),
            writing: None,
            pending: None,
            loading: None,
            since_save: 0.0,
            unfocused: None,
            exited: false,
            offline: self.offline,
            highest_seen: 0,
            pretend_away: std::env::var(offline::OVERRIDE)
                .ok()
                .and_then(|seconds| seconds.trim().parse().ok()),
            resets: Vec::new(),
        })
        .init_resource::<Sections>()
        .init_resource::<PlayTime>()
        .init_resource::<SaveClock>()
        .add_message::<SaveLoaded>()
        .add_message::<SaveWritten>()
        .add_message::<SaveFailed>()
        .add_message::<SaveExported>()
        .add_message::<OfflineProgress>()
        .add_message::<BeforeReset>()
        .add_message::<AfterReset>()
        .add_message::<WindowFocused>()
        .add_systems(Update, tick)
        .add_systems(Last, run);
    }

    fn finish(&self, app: &mut App) {
        let sections = app.world().resource::<Sections>();
        if let Some(missing) = gap(&sections.migrations, self.version) {
            panic!(
                "saves of version {missing} have no migration to version {}",
                missing + 1
            );
        }
    }
}

/// The first version between the oldest migration and `version` that
/// nothing upgrades.
fn gap(migrations: &BTreeMap<u32, Migration>, version: u32) -> Option<u32> {
    let oldest = *migrations.keys().next()?;
    (oldest..version).find(|step| !migrations.contains_key(step))
}

/// A piece of game state that is saved. Usually a `Resource`.
pub trait SaveSection: Serialize + DeserializeOwned + Default + Send + Sync + 'static {
    /// Key inside "sections". Never change it after release.
    const KEY: &'static str;
}

/// How one section gets out of the world and back into it.
#[derive(Clone, Copy)]
pub(crate) struct Section {
    pub key: &'static str,
    /// What `Saves::reset` of this name resets.
    pub group: Option<&'static str>,
    pub take: fn(&World) -> Result<Value, String>,
    pub put: fn(&mut World, Value) -> Result<(), String>,
    pub reset: fn(&mut World),
}

/// What the game registered to be saved.
#[derive(Resource, Default)]
pub struct Sections {
    list: Vec<Section>,
    migrations: BTreeMap<u32, Migration>,
}

impl Sections {
    pub(crate) fn add(&mut self, section: Section) {
        assert!(
            self.list.iter().all(|other| other.key != section.key),
            "the save section \"{}\" is registered twice",
            section.key
        );
        self.list.push(section);
    }
}

fn take<T: Resource + SaveSection>(world: &World) -> Result<Value, String> {
    let value = match world.get_resource::<T>() {
        Some(resource) => serde_json::to_value(resource),
        None => serde_json::to_value(T::default()),
    };
    value.map_err(|error| error.to_string())
}

fn put<T: Resource + SaveSection>(world: &mut World, value: Value) -> Result<(), String> {
    let resource: T = serde_json::from_value(value).map_err(|error| error.to_string())?;
    world.insert_resource(resource);
    Ok(())
}

fn reset<T: Resource + SaveSection>(world: &mut World) {
    world.insert_resource(T::default());
}

fn add_resource<T: Resource + SaveSection>(app: &mut App, group: Option<&'static str>) {
    app.init_resource::<T>();
    app.init_resource::<Sections>();
    app.world_mut().resource_mut::<Sections>().add(Section {
        key: T::KEY,
        group,
        take: take::<T>,
        put: put::<T>,
        reset: reset::<T>,
    });
}

pub trait SaveAppExt {
    /// Saves and restores the resource `T`. On load the resource is replaced;
    /// with no save it is `T::default()`.
    fn save_resource<T: Resource + SaveSection>(&mut self) -> &mut Self;
    /// As `save_resource`, and the resource is reset by `Saves::reset(group)`.
    fn save_resource_in<T: Resource + SaveSection>(&mut self, group: &'static str) -> &mut Self;
    /// Upgrades saves of `from` to `from + 1`. Runs on the raw json of all sections.
    fn save_migration(&mut self, from: u32, migrate: Migration) -> &mut Self;
}

impl SaveAppExt for App {
    fn save_resource<T: Resource + SaveSection>(&mut self) -> &mut Self {
        add_resource::<T>(self, None);
        self
    }

    fn save_resource_in<T: Resource + SaveSection>(&mut self, group: &'static str) -> &mut Self {
        add_resource::<T>(self, Some(group));
        self
    }

    fn save_migration(&mut self, from: u32, migrate: Migration) -> &mut Self {
        self.init_resource::<Sections>();
        let mut sections = self.world_mut().resource_mut::<Sections>();
        sections.migrations.insert(from, migrate);
        self
    }
}

/// A save was read and is now what the game holds.
#[derive(Message, Debug, Clone)]
pub struct SaveLoaded {
    pub slot: String,
    /// Unix seconds the save was written at.
    pub saved_at: u64,
    pub from_backup: bool,
    pub migrated_from: Option<u32>,
}

#[derive(Message, Debug, Clone)]
pub struct SaveWritten {
    pub slot: String,
}

#[derive(Message, Debug, Clone)]
pub struct SaveFailed {
    pub slot: String,
    pub error: String,
    /// A load found no save in the slot, as on the first start.
    pub missing: bool,
}

/// The answer to [`Saves::export_text`].
#[derive(Message, Debug, Clone)]
pub struct SaveExported {
    pub text: String,
}

/// A group is about to be reset, its sections still hold the old state.
/// The place to grant what a prestige pays, into a section of another group.
#[derive(Message, Debug, Clone)]
pub struct BeforeReset {
    pub group: String,
}

#[derive(Message, Debug, Clone)]
pub struct AfterReset {
    pub group: String,
}

/// Seconds played in this save, counted while [`SaveClock`] is not paused.
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct PlayTime(pub f64);

/// Where "now" comes from, and whether time counts. Pausing stops the play
/// time and the autosave.
#[derive(Resource)]
pub struct SaveClock {
    /// Unix seconds of this moment. Replaceable, for tests and server time.
    pub now: Box<dyn Fn() -> u64 + Send + Sync>,
    pub paused: bool,
}

impl Default for SaveClock {
    fn default() -> Self {
        Self {
            now: Box::new(file::now),
            paused: false,
        }
    }
}

enum Request {
    Save(String),
    Load(String),
    NewGame(String),
    Delete(String),
    Import(Box<Document>),
    Export,
}

struct Writing {
    slot: String,
    job: Job<Result<(), SaveError>>,
}

struct Loading {
    slot: String,
    job: Job<Result<platform::Loaded, SaveError>>,
}

/// What the plugin is doing. Games talk to it through [`Saves`].
#[derive(Resource)]
pub struct SaveState {
    game: String,
    version: u32,
    folder: PathBuf,
    storage: Arc<dyn Storage>,
    autosave: f32,
    save_on_exit: bool,
    current: Option<String>,
    /// Sections of the loaded save nothing is registered for, written back as they are.
    unknown: Map<String, Value>,
    requests: VecDeque<Request>,
    writing: Option<Writing>,
    /// A save asked for during a write, it follows that write.
    pending: Option<String>,
    loading: Option<Loading>,
    since_save: f32,
    unfocused: Option<f32>,
    exited: bool,
    offline: Option<OfflineSettings>,
    /// The latest time the loaded save or this run has seen.
    highest_seen: u64,
    /// Seconds the next load takes the player to have been away.
    pretend_away: Option<f64>,
    /// Groups to reset, and whether a frame has passed since that was asked.
    resets: Vec<(String, bool)>,
}

impl SaveState {
    /// The folder of the saves on a desktop. A browser has none.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Where the saves are, for showing it: a folder or "browser storage".
    pub fn place(&self) -> String {
        self.storage.describe()
    }

    fn busy(&self) -> bool {
        self.writing.is_some()
            || self.loading.is_some()
            || !self.requests.is_empty()
            || !self.resets.is_empty()
    }
}

/// Saving and loading from a system. Everything but the listing happens at
/// the end of the frame or later, the result arrives as a message.
#[derive(SystemParam)]
pub struct Saves<'w> {
    state: ResMut<'w, SaveState>,
    failed: MessageWriter<'w, SaveFailed>,
    before_reset: MessageWriter<'w, BeforeReset>,
}

impl Saves<'_> {
    fn ask(&mut self, slot: &str, request: fn(String) -> Request) {
        match file::check_slot(slot) {
            Ok(()) => self.state.requests.push_back(request(slot.to_owned())),
            Err(error) => {
                self.failed.write(SaveFailed {
                    slot: slot.to_owned(),
                    error: error.to_string(),
                    missing: false,
                });
            }
        }
    }

    /// Saves the current slot. Does nothing before a slot was chosen.
    pub fn save(&mut self) {
        if let Some(slot) = self.state.current.clone() {
            self.state.requests.push_back(Request::Save(slot));
        }
    }

    /// Saves to a slot, which becomes the current one.
    pub fn save_to(&mut self, slot: &str) {
        self.ask(slot, Request::Save);
    }

    /// Loads a slot, which becomes the current one even when it holds no
    /// save yet. Answers with [`SaveLoaded`] or [`SaveFailed`].
    pub fn load(&mut self, slot: &str) {
        self.ask(slot, Request::Load);
    }

    /// Resets all sections to their default and makes the slot the current one.
    pub fn new_game(&mut self, slot: &str) {
        self.ask(slot, Request::NewGame);
    }

    /// Removes a slot with its backups.
    pub fn delete(&mut self, slot: &str) {
        self.ask(slot, Request::Delete);
    }

    /// Resets every section of the group to its default and saves. Sends
    /// [`BeforeReset`] now and resets a frame later, so that every system
    /// has seen the message while the old state was still there.
    pub fn reset(&mut self, group: &str) {
        self.before_reset.write(BeforeReset {
            group: group.to_owned(),
        });
        self.state.resets.push((group.to_owned(), false));
    }

    /// The next load takes the player to have been away this long, whatever
    /// the clock says. For trying out offline progress.
    pub fn pretend_away(&mut self, seconds: f64) {
        self.state.pretend_away = Some(seconds);
    }

    /// The saves on disk, the one saved last first.
    pub fn slots(&self) -> Vec<SlotInfo> {
        platform::slots(&*self.state.storage, &self.state.game)
    }

    pub fn current(&self) -> Option<&str> {
        self.state.current.as_deref()
    }

    /// Whether a save or a load is under way.
    pub fn busy(&self) -> bool {
        self.state.busy()
    }

    /// Asks for the game as one line of text, it arrives as [`SaveExported`].
    pub fn export_text(&mut self) {
        self.state.requests.push_back(Request::Export);
    }

    /// Takes over a game from its text. The current slot stays, the result
    /// arrives as [`SaveLoaded`].
    pub fn import_text(&mut self, text: &str) -> Result<(), SaveError> {
        let document = text::import(text, &self.state.game, self.state.version)?;
        (self.state.requests).push_back(Request::Import(Box::new(document)));
        Ok(())
    }
}

/// The game as it is now, as one line of text.
pub fn export_text(world: &World) -> String {
    let state = world.resource::<SaveState>();
    let sections = &world.resource::<Sections>().list;
    text::export(&snapshot(world, state, sections))
}

fn snapshot(world: &World, state: &SaveState, sections: &[Section]) -> Document {
    // sections of a newer build or a mod survive
    let mut all = state.unknown.clone();
    for section in sections {
        match (section.take)(world) {
            Ok(value) => {
                all.insert(section.key.to_owned(), value);
            }
            Err(error) => error!(
                "the save section \"{}\" was not saved: {error}",
                section.key
            ),
        }
    }
    let play_time = world.get_resource::<PlayTime>().map_or(0.0, |time| time.0);
    let mut document = Document::new(&state.game, state.version, play_time, all);
    document.saved_at = now(world);
    document.highest_seen = state.highest_seen.max(document.saved_at);
    document
}

fn now(world: &World) -> u64 {
    (world.get_resource::<SaveClock>()).map_or_else(file::now, |clock| (clock.now)())
}

/// Says how long the player was away from a save that was just loaded.
fn credit(world: &mut World, state: &mut SaveState, saved_at: u64, highest_seen: u64) {
    let now = now(world);
    let latest = highest_seen.max(saved_at);
    state.highest_seen = latest.max(now);
    let pretend = state.pretend_away.take();
    let Some(settings) = state.offline else {
        return;
    };
    // time is counted from the latest moment a save has seen: a clock set
    // forward and back again is not paid twice
    let clock_suspicious = pretend.is_none() && offline::suspicious(latest, now);
    let mut found = match pretend {
        Some(away) => offline::clamped(away, &settings),
        None => offline::elapsed(latest, now, &settings),
    };
    if clock_suspicious {
        found.seconds = 0.0;
    }
    if found.seconds > 0.0 || clock_suspicious {
        world.write_message(OfflineProgress {
            seconds: found.seconds,
            away: found.away,
            capped: found.capped,
            clock_suspicious,
            efficiency: settings.efficiency,
        });
    }
}

/// Resets the sections of a group, with a copy of the game as it was.
fn reset_group(world: &mut World, state: &mut SaveState, sections: &[Section], group: &str) {
    finish_write(world, state);
    state.pending = None;
    if let Some(slot) = state.current.clone() {
        // cheap insurance against a prestige by accident
        let copy = format!("{slot}.before-{group}.json");
        let bytes = snapshot(world, state, sections).to_bytes();
        if let Err(error) = state.storage.keep(&copy, &bytes) {
            warn!("no copy was kept before the reset of \"{group}\": {error}");
        }
    }
    for section in sections
        .iter()
        .filter(|section| section.group == Some(group))
    {
        (section.reset)(world);
    }
    world.write_message(AfterReset {
        group: group.to_owned(),
    });
    if let Some(slot) = state.current.clone() {
        start_write(world, state, sections, slot);
    }
}

/// Makes a document what the game holds.
fn apply(world: &mut World, state: &mut SaveState, sections: &[Section], document: Document) {
    let mut left = document.sections;
    for section in sections {
        let Some(value) = left.remove(section.key) else {
            (section.reset)(world);
            continue;
        };
        // one lost section is better than a lost save
        if let Err(error) = (section.put)(world, value) {
            error!("the save section \"{}\" starts over: {error}", section.key);
            (section.reset)(world);
        }
    }
    state.unknown = left;
    world.insert_resource(PlayTime(document.play_time));
    state.since_save = 0.0;
}

fn start_write(world: &World, state: &mut SaveState, sections: &[Section], slot: String) {
    let bytes = snapshot(world, state, sections).to_bytes();
    let storage = state.storage.clone();
    state.current = Some(slot.clone());
    state.since_save = 0.0;
    let name = slot.clone();
    state.writing = Some(Writing {
        slot,
        job: Job::start(move || storage.write(&name, &bytes)),
    });
}

/// Waits for the write under way and reports how it went.
fn finish_write(world: &mut World, state: &mut SaveState) {
    let Some(writing) = state.writing.take() else {
        return;
    };
    let error = match writing.job.finish() {
        Some(Ok(())) => {
            world.write_message(SaveWritten { slot: writing.slot });
            return;
        }
        Some(Err(error)) => error.to_string(),
        None => "the write gave up".to_owned(),
    };
    error!("the slot \"{}\" was not saved: {error}", writing.slot);
    world.write_message(SaveFailed {
        slot: writing.slot,
        error,
        missing: false,
    });
}

/// Brings a read document to the current version and into the world.
fn take_over(
    world: &mut World,
    state: &mut SaveState,
    sections: &[Section],
    migrations: &BTreeMap<u32, Migration>,
    slot: String,
    read: platform::Loaded,
) {
    let mut document = read.document;
    let migrated_from = match file::migrate(&mut document, migrations, state.version) {
        Ok(from) => from,
        Err(error) => {
            world.write_message(SaveFailed {
                slot,
                error: error.to_string(),
                missing: false,
            });
            return;
        }
    };
    // the file as the old version wrote it stays around, once
    if let Some(old) = migrated_from
        && let Ok(Some(bytes)) = state.storage.read(&read.source)
    {
        let copy = format!("{slot}.v{old}.json");
        if matches!(state.storage.read(&copy), Ok(None))
            && let Err(error) = state.storage.keep(&copy, &bytes)
        {
            warn!("no copy of the old save was kept: {error}");
        }
    }
    let (saved_at, highest_seen) = (document.saved_at, document.highest_seen);
    apply(world, state, sections, document);
    world.write_message(SaveLoaded {
        slot,
        saved_at,
        from_backup: read.from_backup,
        migrated_from,
    });
    credit(world, state, saved_at, highest_seen);
}

fn finish_load(
    world: &mut World,
    state: &mut SaveState,
    sections: &[Section],
    migrations: &BTreeMap<u32, Migration>,
) {
    let Some(loading) = state.loading.take() else {
        return;
    };
    let slot = loading.slot;
    let read = (loading.job.finish())
        .unwrap_or_else(|| Err(SaveError::Format("the read gave up".to_owned())));
    state.current = Some(slot.clone());
    match read {
        Ok(read) => take_over(world, state, sections, migrations, slot, read),
        Err(error) => {
            if matches!(error, SaveError::Newer { .. }) {
                // a save of a newer build is never written over
                let short: String = slot.chars().take(22).collect();
                state.current = Some(format!("{short}-recovered"));
            }
            let missing = matches!(error, SaveError::Missing);
            if !missing {
                error!("the slot \"{slot}\" was not loaded: {error}");
            }
            world.write_message(SaveFailed {
                slot,
                error: error.to_string(),
                missing,
            });
        }
    }
}

/// Counts the play time and asks for the saves nobody asked for.
fn tick(
    time: Res<Time<Real>>,
    clock: Res<SaveClock>,
    mut state: ResMut<SaveState>,
    mut play_time: ResMut<PlayTime>,
    mut focus: MessageReader<WindowFocused>,
) {
    let state = state.bypass_change_detection();
    let delta = time.delta_secs();
    for change in focus.read() {
        state.unfocused = (!change.focused).then_some(0.0);
    }
    if clock.paused {
        return;
    }
    play_time.bypass_change_detection().0 += f64::from(delta);
    state.since_save += delta;
    let mut wanted = state.autosave > 0.0 && state.since_save >= state.autosave;
    // players switch away and end the game from outside
    if let Some(away) = &mut state.unfocused {
        *away += delta;
        if *away >= UNFOCUSED {
            state.unfocused = None;
            wanted = true;
        }
    }
    // a save during a load would write the defaults over the save
    if wanted
        && !state.busy()
        && let Some(slot) = state.current.clone()
    {
        state.requests.push_back(Request::Save(slot));
    }
}

/// Does what was asked for, one write and one load at a time.
fn run(world: &mut World) {
    world.resource_scope(|world, mut state: Mut<SaveState>| {
        let state = state.bypass_change_detection();
        let (sections, migrations) = {
            let sections = world.resource::<Sections>();
            (sections.list.clone(), sections.migrations.clone())
        };
        if (state.writing.as_ref()).is_some_and(|writing| writing.job.is_finished()) {
            finish_write(world, state);
        }
        if (state.loading.as_ref()).is_some_and(|loading| loading.job.is_finished()) {
            finish_load(world, state, &sections, &migrations);
        }
        // a hidden tab got no frames: that time counts as time away
        if let Some(hidden_at) = platform::tab_returned()
            && !state.busy()
            && let Some(slot) = state.current.clone()
        {
            let seen = state.highest_seen;
            credit(world, state, hidden_at, seen);
            state.requests.push_back(Request::Save(slot));
        }
        if state.writing.is_none()
            && state.loading.is_none()
            && let Some(slot) = state.pending.take()
        {
            start_write(world, state, &sections, slot);
        }
        if state.loading.is_none() {
            let asked = std::mem::take(&mut state.resets);
            for (group, waited) in asked {
                if waited {
                    reset_group(world, state, &sections, &group);
                } else {
                    state.resets.push((group, true));
                }
            }
        }
        while state.loading.is_none() {
            let Some(request) = state.requests.pop_front() else {
                break;
            };
            match request {
                Request::Save(slot) if state.writing.is_some() => state.pending = Some(slot),
                Request::Save(slot) => start_write(world, state, &sections, slot),
                Request::Load(slot) => {
                    // the file has to be whole before it is read
                    finish_write(world, state);
                    state.pending = None;
                    let storage = state.storage.clone();
                    let (game, version) = (state.game.clone(), state.version);
                    let name = slot.clone();
                    state.loading = Some(Loading {
                        slot,
                        job: Job::start(move || platform::load(&*storage, &name, &game, version)),
                    });
                }
                Request::NewGame(slot) => {
                    for section in &sections {
                        (section.reset)(world);
                    }
                    state.unknown.clear();
                    state.highest_seen = 0;
                    state.since_save = 0.0;
                    state.current = Some(slot);
                    world.insert_resource(PlayTime::default());
                }
                Request::Delete(slot) => {
                    finish_write(world, state);
                    if state.pending.as_deref() == Some(slot.as_str()) {
                        state.pending = None;
                    }
                    if let Err(error) = state.storage.delete(&slot) {
                        world.write_message(SaveFailed {
                            slot: slot.clone(),
                            error: error.to_string(),
                            missing: false,
                        });
                    }
                    if state.current.as_deref() == Some(slot.as_str()) {
                        state.current = None;
                    }
                }
                Request::Import(document) => {
                    let slot = state.current.clone().unwrap_or_default();
                    let read = platform::Loaded {
                        document: *document,
                        from_backup: false,
                        source: String::new(),
                    };
                    take_over(world, state, &sections, &migrations, slot, read);
                }
                Request::Export => {
                    let text = text::export(&snapshot(world, state, &sections));
                    world.write_message(SaveExported { text });
                }
            }
        }

        let exiting =
            (world.get_resource::<Messages<AppExit>>()).is_some_and(|exits| !exits.is_empty());
        if !exiting || state.exited {
            return;
        }
        state.exited = true;
        // a thread would be ended with the process, so this one is waited for
        finish_write(world, state);
        if state.save_on_exit
            && state.loading.is_none()
            && let Some(slot) = state.current.clone()
        {
            let bytes = snapshot(world, state, &sections).to_bytes();
            if let Err(error) = state.storage.write(&slot, &bytes) {
                error!("the slot \"{slot}\" was not saved on exit: {error}");
            }
        }
    });
}
