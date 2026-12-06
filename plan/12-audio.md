# 12 – Audio

## Goal

Sounds and music: one-shot effects from game code and animation events, looping sounds
placed in maps (3D positional), background music with crossfade, and volume buses
(master, music, effects, ui) a settings menu can change.

## Scope

- Runtime feature `audio` with our own small API over one audio backend.
- Sound cue documents (`audio/<name>.cue.ron`): one or more files with random pitch and
  volume, so repeated clicks do not sound identical.
- `AudioSource` and `AudioListener` components in the format + inspector.
- Editor: preview playback in the asset browser and inspector, "Audio" settings.

Not in scope: an in-editor mixer with effects, reverb zones, adaptive music layers,
voice-over tooling, a waveform editor.

## Current state

- No audio anywhere. `mge_runtime` does not enable `bevy_audio`. The animation docs
  already promise "play a sound" on `AnimEvent` (`crates/mge_runtime/src/lib.rs`).
- `bevy_audio` 0.20 (rodio): no buses, no fades, no live global volume, only inverse
  square attenuation.

## Decisions

1. **Backend: `bevy_seedling` 0.9.0** (Firewheel; supports Bevy 0.20): buses as nodes,
   fades, proper distance attenuation, pooled samplers. Its readme still calls it young,
   so **all use goes through our module** and no file format or game code names a
   seedling type. Fallback if the spike (step 1) fails: `bevy_kira_audio` 0.27.1 behind
   the same API (typed channels as buses).
2. **Bevy's own `audio` feature must be off** in every crate of the dependency graph when
   seedling is used (type name clashes). The game's `Cargo.toml` therefore switches from
   `bevy = "0.20"` with default features to an explicit feature list without `audio`
   (give the exact list in the docs: `default-features = false, features = ["2d", "3d",
   "ui"]` – verify these group names in `bevy-0.20.1/Cargo.toml`). The editor likewise.
3. **Four fixed buses**: Master ← Music, Effects, Ui. Fixed set = simple settings menu
   and no bus editor. (An `Ambience` bus can be appended later.)
4. **Cues** are documents so designers tune variation without code; game code plays
   cues by name.

## Data format

### `audio.rs` (new), `DocumentKind::Cue = 14`, suffix `.cue.ron`

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CueDef {
    /// One is picked per play (never the same twice in a row when there are several).
    pub files: Vec<AssetRef>,
    pub bus: AudioBus,               // default Effects
    pub volume: f32,                 // linear 0..=2, default 1
    pub volume_jitter: f32,          // ± range, default 0
    pub pitch: f32,                  // playback speed, default 1
    pub pitch_jitter: f32,           // ± range, default 0.05
    /// Most instances playing at once; further plays are dropped (or steal the oldest).
    pub max_instances: u8,           // default 4
    pub steal_oldest: bool,          // default true
    /// Shortest time between two plays, seconds (click spam guard).
    pub cooldown: f32,               // default 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AudioBus { Master, Music, #[default] Effects, Ui }
```

### `entity.rs` – append `AudioSource(AudioSourceDef)`, `AudioListener` to `ComponentDef`

```rust
/// Plays a sound at the entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSourceDef {
    /// A cue or a sound file.
    pub sound: Option<AssetRef>,
    pub autoplay: bool,              // default true
    pub looping: bool,               // default true
    pub volume: f32,                 // default 1
    pub spatial: bool,               // default true
    /// Full volume inside this distance.
    pub reference_distance: f32,     // default 5
    /// Silent beyond this distance.
    pub max_distance: f32,           // default 50
}
```

`AudioListener` is a unit variant: the entity that hears (usually the camera). When no
entity has it, the runtime uses the active camera.

Sound files: `.ogg` (Vorbis) and `.wav`. Document: music as ogg, short effects as wav
or ogg; mono files for spatial sounds.

## Runtime: `crates/mge_runtime/src/audio.rs` (new), feature `audio`

`Cargo.toml`: `audio = ["dep:bevy_seedling"]`; workspace dep `bevy_seedling = "0.9"`.

```rust
/// Plays sounds. All names are cue names (`world.documents`) or project file paths.
#[derive(SystemParam)]
pub struct Audio<'w, 's> { .. }
impl Audio<'_, '_> {
    /// One-shot, not positional.
    pub fn play(&mut self, sound: &str);
    /// One-shot at a world position.
    pub fn play_at(&mut self, sound: &str, position: Vec3);
    /// With overrides.
    pub fn play_with(&mut self, sound: &str, options: PlayOptions) -> Option<Entity>;
    /// Switches the music with a crossfade; `None` fades out.
    pub fn music(&mut self, sound: Option<&str>, fade: f32);
    pub fn stop(&mut self, sound: Entity, fade: f32);
}

pub struct PlayOptions { pub volume: f32, pub pitch: f32, pub position: Option<Vec3>, pub looping: bool, pub bus: Option<AudioBus> }

/// Bus volumes, linear 0..=1 as shown on sliders. Changing it takes effect at once.
#[derive(Resource, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioSettings { pub master: f32, pub music: f32, pub effects: f32, pub ui: f32, pub mute_in_background: bool }
impl AudioSettings { pub fn load_or_default(path) -> Self; pub fn save(&self, path) -> io::Result<()>; }
```

Implementation with seedling (read `bevy_seedling-0.9.0/src/` and its `examples/`
before writing; names below are from the 0.9 docs):

- Plugin setup adds `SeedlingPlugin::default()` and spawns our buses once:
  three `SamplerPool`s with labels `MusicBus`, `EffectsBus`, `UiBus` (each
  `#[derive(PoolLabel, PartialEq, Eq, Debug, Hash, Clone)]`) with
  `sample_effects![VolumeNode::default()]`, connected to `MainBus`; the effects pool
  additionally has a spatial variant (`SpatialBasicNode` in the effects chain) for
  positional sounds – follow seedling's `spatial` example for the exact bundle.
- `AudioSettings` changed → set each pool's `VolumeNode.volume` and the `MainBus` volume.
  Slider value → volume through seedling's `PerceptualVolume` helper (a linear slider on
  raw amplitude feels wrong).
- `play`: resolve the name → `MgeCue` asset (loader for `.cue.ron`, sound files loaded
  as seedling `Sample` handles as dependencies) or a plain file; check cooldown and
  `max_instances` (count live sampler entities tagged `CueInstance(cue id)`; steal =
  despawn the oldest); pick a file (shuffle without immediate repeat), compute
  volume/pitch with jitter (`fastrand`-free: a small xorshift in the resource, no new
  dependency), spawn `SamplePlayer::new(handle)` with volume, speed (pitch) and the pool
  label. One-shots despawn themselves on completion (seedling default `OnComplete`).
- `play_at`: as above in the spatial pool with a `Transform` at the position.
- `music`: two music entities at most; start the new one at volume 0 and fade in, fade
  the old one out and despawn after `fade` seconds (`VolumeFade`/the fade API of 0.9 –
  if unavailable, a small system lerping `VolumeNode` per entity).
- `AudioSource` component (from the map): spawns a looping or one-shot `SamplePlayer`
  as a **child** of the entity so it follows it; spatial settings map to seedling's
  `DistanceAttenuation { reference_distance, max_distance, .. }`. `autoplay: false` →
  nothing until game code calls `audio.play_source(entity)` (add that method).
- Listener: `AudioListener` marker → seedling `SpatialListener3D` on that entity (2D maps:
  `SpatialListener2D`); fallback system puts it on the first active camera if no marker
  exists.
- `mute_in_background`: on `WindowFocused { focused: false }` fade master to 0 in 0.2 s.
- Animation: a ready-made observer the game can add:
  `pub fn play_anim_event_sounds(event: On<AnimEvent>, ..)` – plays the cue whose name
  equals the event's string value when the event name is `"sound"`. Check
  `AnimEvent`/`EventValue` in `crates/mge_runtime/src/anim.rs` for field names.
- UI (plan 08): `UiDef` buttons get sounds through two optional style-level names
  resolved by the audio module: when `UiAction` is written and a cue named `ui_click`
  exists, play it on the Ui bus; hover → `ui_hover`. Convention over configuration; no
  format change.
- Browsers require a user gesture before audio starts (plan 24): seedling handles the
  resume; music requested before that simply starts late.

Without the `audio` feature `Audio` still exists and does nothing (methods are no-ops),
so game code compiles in both configurations.

## Editor

- Asset browser (`ui/assets.rs`, `browse.rs`): `Kind::Sound` for `.ogg`/`.wav`
  (icon `theme::icon::SPEAKER_HIGH`), `Kind::Cue` (icon `theme::icon::WAVEFORM`),
  "New Sound Cue" in `create_items` (when sound files are selected, the cue starts with
  those files). Hovering a sound or cue tile shows a small play button
  (`theme::icon::PLAY`); click plays it once through the editor's audio (stop on second
  click or when another starts). Space on a selected sound toggles playback.
- The editor enables the runtime's `audio` feature and uses `Audio::play_with` on the Ui
  bus for previews. Editor master volume: new settings category `Category::Audio` in
  `ui/settings.rs` with entries "preview volume" (slider) and "play placed sounds in the
  viewport" (switch, default off – when on, `AudioSource`s in the open map are audible
  with the viewport camera as listener; when off the runtime's source system is skipped
  via a resource flag `AudioSourcesEnabled(bool)`).
- Cue editing: a cue has few fields, so no workspace. Selecting a cue in the asset
  browser shows it in the **Inspector panel** (the inspector already switches on what is
  selected – follow how a selected material is shown): file list (`pick` rows with trash
  buttons, plus button, drag files from the browser onto the list), bus `choice`,
  volume/pitch `theme::Slider`s with jitter `drag`s, max instances, steal, cooldown, and
  a `theme::primary_button` "Play" that plays with the current unsaved values.
  `CueDoc` with undo like `ClipDoc`.
- Inspector `audio_source_ui`: sound `pick` (cues and sound files), autoplay, looping,
  volume slider, spatial switch, reference/max distance `drag`s (hidden when not
  spatial), play/stop preview button. `component_name`: "audio source"; hierarchy icon
  `SPEAKER_HIGH`. `AudioListener`: no fields, text "sounds are heard from here".
- Viewport: for a selected spatial source draw two gizmo spheres (reference distance in
  `theme::ACCENT`, max distance weak) in `draw_markers`; unselected sources get the
  small marker sphere like lights (and are clickable through plan 03's mark picking).
- Add menu: "Audio Source".

## Export

Cues via `world.documents` (conventions §5.8); sound files through `References`
(cue files, `AudioSourceDef::sound`). No transcoding.

## Steps

1. **Spike**: add `bevy_seedling`, turn Bevy's `audio` feature off where needed, play one
   file in `crates/mge_runtime/examples/audio.rs`. Confirm the editor still builds and
   starts. Stop and report if not.
2. Buses + `AudioSettings` + `Audio::play` for plain files.
3. Cue format, loader, variation, instance limits, cooldown.
4. Spatial playback, listener. 5. Music with crossfade.
6. `AudioSource`/`AudioListener` components (conventions §4).
7. Editor: browser kinds + preview, settings category.
8. Cue inspector. 9. Source inspector + viewport spheres.
10. Anim event observer, UI click convention.
11. Game: click sound, purchase sound, music, volume sliders in a settings interface.

## Tests

- format: `cues_round_trip`, `audio_sources_round_trip`, `cues_report_their_files`.
- runtime (pure logic, no audio device): `the_same_file_is_not_picked_twice_in_a_row`,
  `jitter_stays_in_range`, `a_cooldown_drops_fast_repeats`,
  `the_instance_limit_steals_the_oldest`, `slider_values_map_to_volumes`
  (0 → silent, 1 → unity), `settings_survive_a_round_trip`.
  Structure the code so these are plain functions on a `CueState` struct.
- A headless smoke test only if seedling offers a dummy backend; otherwise the example
  is the manual test.

## Done when

- The example plays an effect with variation, positional sound that pans when the camera
  turns, and crossfading music; four sliders change the bus volumes live.
- Sounds preview in the editor's asset browser.
- An exported build contains the cue documents and sound files.

## Pitfalls

- Mixing Bevy's `audio` feature with seedling fails to compile or links two audio
  stacks; check `cargo tree -e features -i bevy_audio` is empty.
- Stereo files do not spatialise properly; warn in the cue inspector when a spatial
  source uses a stereo file (read the channel count from the file header – wav and ogg
  headers are simple; if it costs more than an hour, skip the warning).
- Spawning a sampler per click without `max_instances` exhausts the pool in a clicker
  game. The defaults above exist for that reason.
- Never block on file decoding in a frame; samples load through the asset server.
