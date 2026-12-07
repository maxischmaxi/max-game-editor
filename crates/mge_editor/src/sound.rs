//! Plays sounds and cues of the project while they are edited.

use std::collections::HashMap;

use bevy::prelude::*;
use mge_format::{AudioBus, CueDef};
use mge_runtime::audio::{Audio, AudioSourcesEnabled, CueState, PlayOptions, gain};

use crate::{PROJECT_SOURCE, state::Editor};

/// Seconds a preview takes to go silent.
const FADE: f32 = 0.05;

enum Wish {
    File(String),
    /// A cue as it is edited, saved or not.
    Cue(String, Box<CueDef>),
    Stop,
}

/// What the editor plays right now.
#[derive(Default)]
pub struct Sounds {
    wish: Option<Wish>,
    /// Path of the file or cue that plays.
    playing: Option<String>,
    voice: Option<Entity>,
    states: HashMap<String, CueState>,
    started: u64,
}

impl Sounds {
    /// Path of the file or cue that plays.
    pub fn playing(&self) -> Option<&str> {
        self.playing.as_deref()
    }

    pub fn is_playing(&self, path: &str) -> bool {
        self.playing.as_deref() == Some(path)
    }

    /// Plays a sound file, or stops it when it plays.
    pub fn toggle_file(&mut self, path: &str) {
        self.wish = Some(if self.is_playing(path) {
            Wish::Stop
        } else {
            Wish::File(path.to_owned())
        });
    }

    /// Plays one variation of a cue, or stops it when it plays.
    pub fn toggle_cue(&mut self, path: &str, def: &CueDef) {
        self.wish = Some(if self.is_playing(path) {
            Wish::Stop
        } else {
            Wish::Cue(path.to_owned(), Box::new(def.clone()))
        });
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, play);
}

fn play(
    mut editor: ResMut<Editor>,
    mut audio: Audio,
    mut enabled: ResMut<AudioSourcesEnabled>,
    time: Res<Time<Real>>,
    alive: Query<()>,
) {
    let editor = editor.bypass_change_detection();
    if enabled.0 != editor.settings.play_sounds {
        enabled.0 = editor.settings.play_sounds;
    }
    let volume = gain(editor.settings.preview_volume);
    let sounds = &mut editor.sound;
    // a sound that ended is gone
    if (sounds.voice).is_some_and(|voice| sounds.wish.is_none() && !alive.contains(voice)) {
        sounds.voice = None;
        sounds.playing = None;
    }
    let Some(wish) = sounds.wish.take() else {
        return;
    };
    if let Some(voice) = sounds.voice.take() {
        audio.stop(voice, FADE);
    }
    sounds.playing = None;
    let (path, file, volume, pitch) = match wish {
        Wish::Stop => return,
        Wish::File(path) => (path.clone(), path, volume, 1.0),
        Wish::Cue(path, mut def) => {
            // a preview is never too early or one too many
            def.cooldown = 0.0;
            let seed = u64::from(time.elapsed().subsec_nanos()) | 1;
            let state = (sounds.states.entry(path.clone())).or_insert_with(|| CueState::new(seed));
            sounds.started += 1;
            let now = time.elapsed_secs_f64();
            let Some(variation) = state.start(&def, now, sounds.started, |_| false) else {
                return;
            };
            let Some(file) = def.files.get(variation.file) else {
                return;
            };
            let file = file.as_str().to_owned();
            (path, file, variation.volume * volume, variation.pitch)
        }
    };
    let options = PlayOptions {
        volume,
        pitch,
        bus: Some(AudioBus::Ui),
        ..default()
    };
    sounds.voice = audio.play_with(&format!("{PROJECT_SOURCE}://{file}"), options);
    sounds.playing = sounds.voice.map(|_| path);
}
