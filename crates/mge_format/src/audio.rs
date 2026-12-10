//! Sound cues and the audio components of entities.

use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind};

/// The volume group a sound belongs to: one of the four every game has, or
/// one the world defines in its [`AudioDef`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum AudioBus {
    Master,
    Music,
    #[default]
    Effects,
    Ui,
    /// A bus of the world by its name. One the world does not have is the effects bus.
    Named(String),
}

impl AudioBus {
    /// The buses every game has.
    pub const ALL: [AudioBus; 4] = [Self::Master, Self::Music, Self::Effects, Self::Ui];

    pub fn label(&self) -> &str {
        match self {
            Self::Master => "Master",
            Self::Music => "Music",
            Self::Effects => "Effects",
            Self::Ui => "Ui",
            Self::Named(name) => name,
        }
    }
}

/// A bus a world adds to the four every game has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioBusDef {
    pub name: String,
    /// The bus it plays into, whose volume it follows.
    pub parent: AudioBus,
    /// How loud it is before anybody touched a slider, as a factor.
    pub volume: f32,
}

impl Default for AudioBusDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            parent: AudioBus::Effects,
            volume: 1.0,
        }
    }
}

/// How the sound of a world is mixed.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioDef {
    pub buses: Vec<AudioBusDef>,
}

impl AudioDef {
    /// The bus of this name, the first when a name is there twice.
    pub fn bus(&self, name: &str) -> Option<&AudioBusDef> {
        self.buses.iter().find(|bus| bus.name == name)
    }

    /// A bus as the mixer knows it: a name the world does not have is the effects bus.
    pub fn known(&self, bus: &AudioBus) -> AudioBus {
        match bus {
            AudioBus::Named(name) if self.bus(name).is_none() => AudioBus::Effects,
            known => known.clone(),
        }
    }

    /// What `bus` plays into, `None` for the master. A bus whose parents
    /// lead back to itself, or to nowhere, plays into the master.
    pub fn parent(&self, bus: &AudioBus) -> Option<AudioBus> {
        let name = match bus {
            AudioBus::Master => return None,
            AudioBus::Music | AudioBus::Effects | AudioBus::Ui => return Some(AudioBus::Master),
            AudioBus::Named(name) => name,
        };
        let parent = self
            .bus(name)
            .map_or(AudioBus::Effects, |bus| bus.parent.clone());
        // walk up, more steps than there are buses is a ring
        let mut above = parent.clone();
        for _ in 0..=self.buses.len() {
            match &above {
                AudioBus::Named(next) => match self.bus(next) {
                    Some(next) => above = next.parent.clone(),
                    None => return Some(AudioBus::Master),
                },
                _ => return Some(parent),
            }
        }
        Some(AudioBus::Master)
    }

    /// What is wrong with the buses, for whoever edits them.
    pub fn problem(&self) -> Option<String> {
        for (index, bus) in self.buses.iter().enumerate() {
            if bus.name.trim().is_empty() {
                return Some("a bus has no name".to_owned());
            }
            if AudioBus::ALL
                .iter()
                .any(|own| own.label().eq_ignore_ascii_case(&bus.name))
            {
                return Some(format!("every game has a bus \"{}\" already", bus.name));
            }
            if self.buses[..index]
                .iter()
                .any(|other| other.name == bus.name)
            {
                return Some(format!("two buses are named \"{}\"", bus.name));
            }
            let named = AudioBus::Named(bus.name.clone());
            if self.parent(&named) != Some(bus.parent.clone()) {
                return Some(format!(
                    "the bus \"{}\" plays into itself or into a bus that is not there",
                    bus.name
                ));
            }
        }
        None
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
    /// How much of a wall between it and the listener is heard, 0 for nothing.
    pub occlusion: f32,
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
            occlusion: 1.0,
        }
    }
}

/// A box in which sounds with a place reverberate, for who listens inside of it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, bevy_reflect::Reflect)]
#[serde(default)]
pub struct ReverbZoneDef {
    /// Inside this box the sounds of the map reverberate. Flat sounds like
    /// music and the ui never do.
    #[reflect(@crate::inspect::Min(0.01), @crate::inspect::Speed(0.05))]
    pub size: bevy_math::Vec3,
    /// Metres around the box over which the reverb fades in.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Speed(0.05))]
    pub fade: f32,
    /// How large it sounds: a cupboard at 0, a cathedral at 1.
    #[reflect(@crate::inspect::Slider(0.0, 1.0))]
    pub room: f32,
    /// How fast the heights of the reverb die, stone at 0, curtains at 1.
    #[reflect(@crate::inspect::Slider(0.0, 1.0))]
    pub damping: f32,
    /// How loud the reverb is next to the sound itself.
    #[reflect(@crate::inspect::Slider(0.0, 2.0))]
    pub level: f32,
}

impl Default for ReverbZoneDef {
    fn default() -> Self {
        Self {
            size: bevy_math::Vec3::new(10.0, 4.0, 10.0),
            fade: 2.0,
            room: 0.6,
            damping: 0.5,
            level: 0.5,
        }
    }
}
