//! Sound cues and the audio components of entities.

use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind};

/// The volume group a sound belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum AudioBus {
    Master,
    Music,
    #[default]
    Effects,
    Ui,
}

impl AudioBus {
    pub const ALL: [AudioBus; 4] = [Self::Master, Self::Music, Self::Effects, Self::Ui];

    pub fn label(self) -> &'static str {
        match self {
            Self::Master => "Master",
            Self::Music => "Music",
            Self::Effects => "Effects",
            Self::Ui => "Ui",
        }
    }
}

/// A sound with variation: one of its files, slightly different every time.
/// Stored as `audio/<name>.cue.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CueDef {
    /// One is picked per play, never the same twice in a row.
    pub files: Vec<AssetRef>,
    pub bus: AudioBus,
    pub volume: f32,
    /// Share the volume varies by, 0.1 = up to 10 % quieter or louder.
    pub volume_jitter: f32,
    pub pitch: f32,
    /// Share the pitch varies by.
    pub pitch_jitter: f32,
    /// How many may sound at once, 0 for no limit.
    pub max_instances: u8,
    /// At the limit the oldest one stops. Otherwise the new one is dropped.
    pub steal_oldest: bool,
    /// Seconds before the cue may play again.
    pub cooldown: f32,
}

impl Default for CueDef {
    fn default() -> Self {
        Self {
            files: Vec::new(),
            bus: AudioBus::Effects,
            volume: 1.0,
            volume_jitter: 0.0,
            pitch: 1.0,
            pitch_jitter: 0.05,
            max_instances: 4,
            steal_oldest: true,
            cooldown: 0.0,
        }
    }
}

impl Document for CueDef {
    const KIND: DocumentKind = DocumentKind::Cue;
}

/// Plays a sound file or a cue where the entity is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSourceDef {
    pub sound: Option<AssetRef>,
    /// Starts with the map.
    pub autoplay: bool,
    pub looping: bool,
    pub volume: f32,
    /// Gets quieter with distance and comes from its direction.
    pub spatial: bool,
    /// Full volume up to here.
    pub reference_distance: f32,
    /// Silent from here on.
    pub max_distance: f32,
}

impl Default for AudioSourceDef {
    fn default() -> Self {
        Self {
            sound: None,
            autoplay: true,
            looping: true,
            volume: 1.0,
            spatial: true,
            reference_distance: 5.0,
            max_distance: 50.0,
        }
    }
}
