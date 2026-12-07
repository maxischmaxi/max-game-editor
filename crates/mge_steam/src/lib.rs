//! Steam for a game: achievements, stats, what friends see, the language and
//! the time of Steam. Without Steam the game runs all the same and every call
//! does nothing.
//!
//! ```ignore
//! // before the default plugins, the overlay has to be there before the window
//! app.add_plugins(SteamPlugin { app_id: 480, relaunch: !cfg!(feature = "dev") });
//!
//! fn reward(mut steam: ResMut<Steam>) {
//!     steam.unlock("first_million");
//! }
//! ```
//!
//! # With the other crates
//!
//! - Offline progress: `mge_save` asks `SaveClock::now` for the time. A game
//!   that trusts Steam more than the clock of the machine sets it once:
//!   `if steam.server_time().is_some() { clock.now = steam_now }` with a plain
//!   function that reads [`server_time`].
//! - Interfaces: on [`OverlayToggled`] with `open` the game sets `UiBlocksGame`
//!   and stops what a held button does.
//! - Achievements are rows of a table of the game, e.g.
//!   `struct Achievement { id: String, name: String, description: String, hidden: bool }`
//!   where `id` is the API name on the Steamworks site.
//! - Saves: Auto-Cloud may bring an older file from another machine. A game that
//!   cares compares the play time of the loaded save with the one it had.
//!
//! # On the Steamworks site
//!
//! 1. Depots for Linux and Windows, a launch option for each with the name of
//!    the program.
//! 2. Achievements with the API names of the `id` column.
//! 3. Auto-Cloud: print `Saves::folder()` on both systems first, then root
//!    `WinAppDataRoaming` with the path below it and pattern `*.json`, and a
//!    root override for Linux with `LinuxXdgDataHome`. 10 MB and 20 files are
//!    plenty. Backups and unfinished files must not match the pattern.
//! 4. Rich presence localisation: token `#status` = `%text%`.
//! 5. The languages the game has texts for.
//!
//! Next to the program there has to be `libsteam_api.so` or `steam_api64.dll`.
//! A file `steam_appid.txt` lets the game start outside Steam while developing
//! and must never be shipped.

use std::{
    collections::HashSet,
    sync::{
        Mutex, OnceLock,
        mpsc::{Receiver, Sender, channel},
    },
};

use bevy::prelude::*;
use steamworks::{AppId, Client, GameOverlayActivated};

/// Steam stores stats at most this often, in seconds.
pub const FLUSH_EVERY: f64 = 5.0;

/// Add before the default plugins.
pub struct SteamPlugin {
    pub app_id: u32,
    /// Restart through Steam when started directly. Off while developing.
    pub relaunch: bool,
}

/// The overlay of Steam was opened or closed.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayToggled {
    pub open: bool,
}

/// Always there; [`Steam::active`] tells whether Steam was reached.
#[derive(Resource, Default)]
pub struct Steam {
    client: Option<Client>,
    /// What was unlocked while the game ran.
    unlocked: HashSet<String>,
    /// Something waits to be stored.
    dirty: bool,
    /// When it was stored last, in seconds since the start.
    stored: Option<f64>,
    overlay: bool,
    /// Why Steam was not reached, told once the log is there.
    problem: Option<String>,
    toggled: Option<Mutex<Receiver<bool>>>,
}

/// The client, for functions that have no access to the world.
static CLIENT: OnceLock<Client> = OnceLock::new();

/// Unix seconds from the servers of Steam, none without Steam.
pub fn server_time() -> Option<u64> {
    let seconds = CLIENT.get()?.utils().get_server_real_time();
    (seconds > 0).then_some(u64::from(seconds))
}

/// The code of a language as Steam names it.
pub fn language_code(steam: &str) -> Option<&'static str> {
    Some(match steam {
        "english" => "en",
        "german" => "de",
        "french" => "fr",
        "spanish" | "latam" => "es",
        "schinese" => "zh-CN",
        "tchinese" => "zh-TW",
        "japanese" => "ja",
        "koreana" => "ko",
        "russian" => "ru",
        "brazilian" => "pt-BR",
        "polish" => "pl",
        "italian" => "it",
        "turkish" => "tr",
        _ => return None,
    })
}

/// Whether stats may be stored now.
pub fn may_flush(now: f64, stored: Option<f64>) -> bool {
    stored.is_none_or(|stored| now - stored >= FLUSH_EVERY)
}

impl Steam {
    /// Asks Steam for the game. Without Steam the result does nothing.
    pub fn connect(app_id: u32) -> Self {
        let client = match Client::init_app(app_id) {
            Ok(client) => client,
            Err(error) => {
                return Self {
                    problem: Some(error.to_string()),
                    ..default()
                };
            }
        };
        let (sender, receiver): (Sender<bool>, _) = channel();
        // the handle is dropped on purpose, the callback lives as long as the game
        std::mem::forget(
            client.register_callback(move |overlay: GameOverlayActivated| {
                let _ = sender.send(overlay.active);
            }),
        );
        let _ = CLIENT.set(client.clone());
        Self {
            client: Some(client),
            toggled: Some(Mutex::new(receiver)),
            ..default()
        }
    }

    pub fn active(&self) -> bool {
        self.client.is_some()
    }

    /// Unlocks once; repeated calls are cheap. Stored at the next flush.
    pub fn unlock(&mut self, achievement: &str) {
        if !self.unlocked.insert(achievement.to_owned()) {
            return;
        }
        let Some(client) = &self.client else {
            return;
        };
        let stats = client.user_stats();
        if stats.achievement(achievement).get() == Ok(true) {
            return;
        }
        match stats.achievement(achievement).set() {
            Ok(()) => self.dirty = true,
            Err(()) => warn!("Steam knows no achievement \"{achievement}\""),
        }
    }

    pub fn is_unlocked(&self, achievement: &str) -> bool {
        self.unlocked.contains(achievement)
            || (self.client.as_ref()).is_some_and(|client| {
                client.user_stats().achievement(achievement).get() == Ok(true)
            })
    }

    /// Removes all achievements and stats. Development only.
    pub fn reset_all(&mut self) {
        self.unlocked.clear();
        if let Some(client) = &self.client {
            self.dirty |= client.user_stats().reset_all_stats(true).is_ok();
        }
    }

    pub fn set_stat(&mut self, name: &str, value: i32) {
        let Some(client) = &self.client else {
            return;
        };
        let stats = client.user_stats();
        if stats.get_stat_i32(name) != Ok(value) {
            self.dirty |= stats.set_stat_i32(name, value).is_ok();
        }
    }

    pub fn set_stat_f32(&mut self, name: &str, value: f32) {
        let Some(client) = &self.client else {
            return;
        };
        let stats = client.user_stats();
        if stats.get_stat_f32(name) != Ok(value) {
            self.dirty |= stats.set_stat_f32(name, value).is_ok();
        }
    }

    /// Text under the name of the player in the friends list. Needs the token
    /// `#status` = `%text%` on the Steamworks site.
    pub fn set_presence(&mut self, text: &str) {
        if let Some(client) = &self.client {
            let friends = client.friends();
            friends.set_rich_presence("text", Some(text));
            friends.set_rich_presence("steam_display", Some("#status"));
        }
    }

    /// The code of the language picked in Steam, none without Steam.
    pub fn language(&self) -> Option<&'static str> {
        language_code(&self.client.as_ref()?.apps().current_game_language())
    }

    /// Unix seconds from the servers of Steam, none without Steam.
    pub fn server_time(&self) -> Option<u64> {
        self.client.as_ref().and_then(|_| server_time())
    }

    pub fn user_name(&self) -> Option<String> {
        Some(self.client.as_ref()?.friends().name())
    }

    pub fn overlay_active(&self) -> bool {
        self.overlay
    }

    /// Whether something waits to be stored.
    pub fn pending(&self) -> bool {
        self.dirty
    }

    /// Stores what changed, when Steam allows it again or `force` is set.
    pub fn flush(&mut self, now: f64, force: bool) -> bool {
        if !self.dirty || !(force || may_flush(now, self.stored)) {
            return false;
        }
        if let Some(client) = &self.client
            && client.user_stats().store_stats().is_err()
        {
            // stays dirty and is tried again
            self.stored = Some(now);
            return false;
        }
        self.dirty = false;
        self.stored = Some(now);
        true
    }
}

impl Plugin for SteamPlugin {
    fn build(&self, app: &mut App) {
        if self.relaunch && steamworks::restart_app_if_necessary(AppId(self.app_id)) {
            // Steam starts the game again
            std::process::exit(0);
        }
        app.insert_resource(Steam::connect(self.app_id))
            .add_systems(Startup, tell)
            .add_message::<OverlayToggled>()
            .add_systems(First, callbacks)
            .add_systems(Last, store);
    }
}

/// The plugin is built before the log is, so this waits for the first frame.
fn tell(mut steam: ResMut<Steam>) {
    if let Some(problem) = steam.problem.take() {
        warn!("no Steam, achievements and the overlay are off: {problem}");
    } else if let Some(name) = steam.user_name() {
        info!("Steam is there, playing as {name}");
    }
}

fn callbacks(mut steam: ResMut<Steam>, mut toggled: MessageWriter<OverlayToggled>) {
    let Some(client) = &steam.client else {
        return;
    };
    client.run_callbacks();
    let heard: Vec<bool> = (steam.toggled.as_ref())
        .and_then(|toggled| toggled.lock().ok())
        .map(|toggled| toggled.try_iter().collect())
        .unwrap_or_default();
    for open in heard {
        steam.overlay = open;
        toggled.write(OverlayToggled { open });
    }
}

fn store(mut steam: ResMut<Steam>, time: Res<Time<Real>>, mut exit: MessageReader<AppExit>) {
    let leaving = exit.read().count() > 0;
    if steam.dirty {
        steam.flush(time.elapsed_secs_f64(), leaving);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_steam_every_call_is_a_no_op() {
        let mut steam = Steam::default();
        assert!(!steam.active());
        steam.set_stat("clicks", 3);
        steam.set_stat_f32("gold", 1.5);
        steam.set_presence("Prestige 3");
        steam.reset_all();
        assert_eq!(steam.language(), None);
        assert_eq!(steam.server_time(), None);
        assert_eq!(steam.user_name(), None);
        assert!(!steam.overlay_active());
        assert!(!steam.pending());
        assert!(!steam.flush(100.0, true));

        // the game can still show what was reached
        steam.unlock("first_click");
        assert!(steam.is_unlocked("first_click"));
        assert!(!steam.is_unlocked("first_million"));
    }

    #[test]
    fn the_systems_run_without_steam() {
        let mut app = App::new();
        app.add_plugins(bevy::time::TimePlugin)
            .insert_resource(Steam::default())
            .add_message::<OverlayToggled>()
            .add_message::<AppExit>()
            .add_systems(First, callbacks)
            .add_systems(Last, store);
        app.world_mut().resource_mut::<Steam>().dirty = true;
        app.update();
        assert!(!app.world().resource::<Steam>().pending());
    }

    #[test]
    fn languages_map_to_codes() {
        assert_eq!(language_code("german"), Some("de"));
        assert_eq!(language_code("latam"), Some("es"));
        assert_eq!(language_code("schinese"), Some("zh-CN"));
        assert_eq!(language_code("brazilian"), Some("pt-BR"));
        assert_eq!(language_code("klingon"), None);
    }

    #[test]
    fn stats_are_not_flushed_more_often_than_allowed() {
        assert!(may_flush(0.0, None));
        assert!(!may_flush(4.9, Some(0.0)));
        assert!(may_flush(5.0, Some(0.0)));

        let mut steam = Steam {
            dirty: true,
            ..default()
        };
        assert!(steam.flush(10.0, false));
        steam.dirty = true;
        assert!(!steam.flush(12.0, false));
        assert!(steam.pending());
        // leaving the game does not wait
        assert!(steam.flush(12.0, true));
        assert!(!steam.flush(30.0, false), "nothing to store");
    }

    #[test]
    fn unlocking_twice_marks_dirty_once() {
        let mut steam = Steam::default();
        steam.unlock("first_click");
        steam.unlock("first_click");
        assert_eq!(steam.unlocked.len(), 1);
        assert!(!steam.pending(), "nothing to store without Steam");
    }
}
