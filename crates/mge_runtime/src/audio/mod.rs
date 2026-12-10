//! Sounds and music. Games play through [`Audio`]; without the feature
//! `audio` everything here exists and does nothing.

#[cfg(feature = "audio")]
mod backend;
mod cue;

use std::collections::BTreeMap;
use std::path::Path;

use bevy::asset::AssetPath;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use mge_format::{AudioBus, AudioSourceDef, ReverbZoneDef};
use serde::{Deserialize, Serialize};

#[cfg(feature = "audio")]
pub use backend::{AudioPlugin, MgeCue};
pub use cue::{CueState, Variation};

/// Volumes as a settings menu shows them, 0 to 1 each.
#[derive(Resource, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    pub master: f32,
    pub music: f32,
    pub effects: f32,
    pub ui: f32,
    /// The buses the world defines, by name. One that is not here is at 1.
    pub buses: BTreeMap<String, f32>,
    /// Fades everything out while no window has the focus.
    pub mute_in_background: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            master: 1.0,
            music: 0.7,
            effects: 1.0,
            ui: 1.0,
            buses: BTreeMap::new(),
            mute_in_background: true,
        }
    }
}

impl AudioSettings {
    /// What the file holds, the defaults when there is none or it is broken.
    pub fn load_or_default(path: &Path) -> Self {
        (crate::platform::read_text(path))
            .and_then(|text| ron::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(std::io::Error::other)?;
        crate::platform::write_text(path, &text)
    }

    pub fn of(&self, bus: &AudioBus) -> f32 {
        match bus {
            AudioBus::Master => self.master,
            AudioBus::Music => self.music,
            AudioBus::Effects => self.effects,
            AudioBus::Ui => self.ui,
            AudioBus::Named(name) => self.buses.get(name).copied().unwrap_or(1.0),
        }
    }

    /// Moves the slider of a bus.
    pub fn set(&mut self, bus: &AudioBus, slider: f32) {
        let slider = slider.clamp(0.0, 1.0);
        match bus {
            AudioBus::Master => self.master = slider,
            AudioBus::Music => self.music = slider,
            AudioBus::Effects => self.effects = slider,
            AudioBus::Ui => self.ui = slider,
            AudioBus::Named(name) => {
                self.buses.insert(name.clone(), slider);
            }
        }
    }
}

/// How loud a slider position is, as a factor. Ears hear in decibels, so
/// the slider walks from -50 dB to 0 dB and only its last bit goes to silence.
pub fn gain(slider: f32) -> f32 {
    const PIVOT: f32 = 0.01;
    const QUIET: f32 = -50.0;
    let slider = slider.clamp(0.0, 1.0);
    let decibels = |value: f32| 10f32.powf(value / 20.0);
    if slider < PIVOT {
        return slider / PIVOT * decibels(QUIET);
    }
    decibels(QUIET * (1.0 - (slider - PIVOT) / (1.0 - PIVOT)))
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayOptions {
    pub volume: f32,
    pub pitch: f32,
    /// Where in the world it sounds, `None` plays it flat.
    pub position: Option<Vec3>,
    pub looping: bool,
    /// Overrides the bus of the cue.
    pub bus: Option<AudioBus>,
    /// How much of a sound with a place is lost behind a wall, 0 to 1.
    pub occlusion: f32,
}

impl Default for PlayOptions {
    fn default() -> Self {
        Self {
            volume: 1.0,
            pitch: 1.0,
            position: None,
            looping: false,
            bus: None,
            occlusion: 1.0,
        }
    }
}

/// A sound placed in a map. It plays from a child of its entity.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct AudioSource {
    /// A cue or a sound file.
    pub sound: Option<AssetPath<'static>>,
    pub autoplay: bool,
    pub looping: bool,
    pub volume: f32,
    /// Off plays it flat, as loud everywhere.
    pub spatial: bool,
    /// Full volume inside of this distance.
    pub reference_distance: f32,
    /// Silent beyond this distance.
    pub max_distance: f32,
    /// How much of it is lost behind a wall, 0 to 1.
    pub occlusion: f32,
}

impl AudioSource {
    pub fn new(def: &AudioSourceDef, sound: Option<AssetPath<'static>>) -> Self {
        Self {
            sound,
            autoplay: def.autoplay,
            looping: def.looping,
            volume: def.volume,
            spatial: def.spatial,
            reference_distance: def.reference_distance,
            max_distance: def.max_distance,
            occlusion: def.occlusion,
        }
    }
}

/// A box that sounds like a room: who listens inside hears the sounds of the
/// world with its reverb. Of several the one the listener is deepest in counts.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(Transform)]
pub struct ReverbZone {
    pub def: ReverbZoneDef,
}

impl ReverbZone {
    pub fn new(def: ReverbZoneDef) -> Self {
        Self { def }
    }

    /// How much of the zone is heard at `point`: 1 inside of the box, less
    /// over its `fade` metres around it, 0 beyond.
    pub fn weight(&self, place: &GlobalTransform, point: Vec3) -> f32 {
        let (scale, _, _) = place.to_scale_rotation_translation();
        let local = place.affine().inverse().transform_point3(point);
        let half = self.def.size.abs() * 0.5;
        let outside = ((local.abs() - half).max(Vec3::ZERO) * scale.abs()).length();
        if outside <= 0.0 {
            1.0
        } else if self.def.fade <= 0.0 {
            0.0
        } else {
            (1.0 - outside / self.def.fade).max(0.0)
        }
    }
}

/// The ears of the player. Without one the first active 3d camera listens.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct AudioListener;

/// Whether placed sounds play on their own. The editor turns it off.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioSourcesEnabled(pub bool);

impl Default for AudioSourcesEnabled {
    fn default() -> Self {
        Self(true)
    }
}

/// What was asked of [`Audio`] this frame.
#[derive(Resource, Default)]
pub(crate) struct Orders(pub Vec<Order>);

// without a backend nothing reads them
#[cfg_attr(not(feature = "audio"), allow(dead_code))]
pub(crate) enum Order {
    Play {
        entity: Entity,
        sound: String,
        options: PlayOptions,
        /// A sound nobody has to provide, like the click of the interface.
        optional: bool,
    },
    Music {
        sound: Option<String>,
        fade: f32,
    },
    Stop {
        entity: Entity,
        fade: f32,
    },
    Source(Entity),
}

/// Plays sounds. A sound is the name of a cue of the world or the path of a
/// sound file (`sounds/click.ogg`).
#[derive(SystemParam)]
pub struct Audio<'w, 's> {
    commands: Commands<'w, 's>,
    orders: Option<ResMut<'w, Orders>>,
}

impl Audio<'_, '_> {
    /// One-shot, not positional.
    pub fn play(&mut self, sound: &str) {
        self.play_with(sound, PlayOptions::default());
    }

    /// One-shot at a place in the world.
    pub fn play_at(&mut self, sound: &str, position: Vec3) {
        let options = PlayOptions {
            position: Some(position),
            ..default()
        };
        self.play_with(sound, options);
    }

    /// Answers with the entity of the sound, to stop it later. `None`
    /// without an audio backend.
    pub fn play_with(&mut self, sound: &str, options: PlayOptions) -> Option<Entity> {
        self.order(sound, options, false)
    }

    /// Plays the cue when the world has one of that name, silently not otherwise.
    pub fn play_optional(&mut self, sound: &str) {
        self.order(sound, PlayOptions::default(), true);
    }

    fn order(&mut self, sound: &str, options: PlayOptions, optional: bool) -> Option<Entity> {
        let orders = self.orders.as_mut()?;
        let entity = self.commands.spawn_empty().id();
        orders.0.push(Order::Play {
            entity,
            sound: sound.to_owned(),
            options,
            optional,
        });
        Some(entity)
    }

    /// Fades to another piece of music over `fade` seconds, `None` to silence.
    /// Asking for what already plays changes nothing.
    pub fn music(&mut self, sound: Option<&str>, fade: f32) {
        if let Some(orders) = &mut self.orders {
            orders.0.push(Order::Music {
                sound: sound.map(str::to_owned),
                fade,
            });
        }
    }

    /// Ends a sound started with [`Audio::play_with`].
    pub fn stop(&mut self, entity: Entity, fade: f32) {
        if let Some(orders) = &mut self.orders {
            orders.0.push(Order::Stop { entity, fade });
        }
    }

    /// Starts the [`AudioSource`] of an entity, again when it already plays.
    pub fn play_source(&mut self, entity: Entity) {
        if let Some(orders) = &mut self.orders {
            orders.0.push(Order::Source(entity));
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<AudioSettings>()
        .init_resource::<AudioSourcesEnabled>();
    // a server has nobody who listens, and often no sound card
    #[cfg(feature = "audio")]
    if !crate::server::wanted() {
        app.add_plugins(backend::AudioPlugin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_values_map_to_volumes() {
        assert_eq!(gain(0.0), 0.0);
        assert!((gain(1.0) - 1.0).abs() < 1e-6);
        assert_eq!(gain(2.0), gain(1.0));
        // half the slider is far less than half the amplitude
        assert!(gain(0.5) < 0.1 && gain(0.5) > 0.01);
        let mut last = 0.0;
        for step in 1..=100 {
            let now = gain(step as f32 / 100.0);
            assert!(now > last, "step {step}");
            last = now;
        }
    }

    #[test]
    fn a_reverb_zone_fades_out_around_its_box() {
        let zone = ReverbZone::new(ReverbZoneDef {
            size: Vec3::new(4.0, 2.0, 4.0),
            fade: 2.0,
            ..default()
        });
        let place = GlobalTransform::from(Transform::from_xyz(10.0, 0.0, 0.0));
        assert_eq!(zone.weight(&place, Vec3::new(10.0, 0.0, 0.0)), 1.0);
        assert_eq!(zone.weight(&place, Vec3::new(11.9, 0.9, -1.9)), 1.0);
        let half = zone.weight(&place, Vec3::new(13.0, 0.0, 0.0));
        assert!((half - 0.5).abs() < 1e-4, "{half}");
        assert_eq!(zone.weight(&place, Vec3::new(14.5, 0.0, 0.0)), 0.0);
        // a zone that is scaled and turned fades over the same metres
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let big = Transform::from_xyz(10.0, 0.0, 0.0)
            .with_scale(Vec3::new(2.0, 1.0, 1.0))
            .with_rotation(turn);
        let place = GlobalTransform::from(big);
        // its x, 8 m long now, lies along z
        assert_eq!(zone.weight(&place, Vec3::new(10.0, 0.0, 3.9)), 1.0);
        let half = zone.weight(&place, Vec3::new(10.0, 0.0, 5.0));
        assert!((half - 0.5).abs() < 1e-4, "{half}");
        let sharp = ReverbZone::new(ReverbZoneDef {
            fade: 0.0,
            ..zone.def
        });
        assert_eq!(sharp.weight(&place, Vec3::new(10.0, 0.0, 4.1)), 0.0);
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let folder = std::env::temp_dir().join(format!("mge_audio_{}", std::process::id()));
        let file = folder.join("deep").join("audio.ron");
        assert_eq!(
            AudioSettings::load_or_default(&file),
            AudioSettings::default()
        );
        let settings = AudioSettings {
            master: 0.4,
            music: 0.0,
            effects: 0.9,
            ui: 0.25,
            buses: BTreeMap::from([("voices".to_owned(), 0.5)]),
            mute_in_background: false,
        };
        assert_eq!(settings.of(&AudioBus::Named("voices".to_owned())), 0.5);
        assert_eq!(settings.of(&AudioBus::Named("steps".to_owned())), 1.0);
        settings.save(&file).unwrap();
        assert_eq!(AudioSettings::load_or_default(&file), settings);
        std::fs::write(&file, "no settings").unwrap();
        assert_eq!(
            AudioSettings::load_or_default(&file),
            AudioSettings::default()
        );
        std::fs::remove_dir_all(folder).unwrap();
    }
}
