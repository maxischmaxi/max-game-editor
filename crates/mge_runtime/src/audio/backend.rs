//! The audio backend. None of its types leaves this file.

use std::collections::{HashMap, HashSet};

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, AssetPath, LoadContext};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy_seedling::firewheel::dsp::distance_attenuation::{DistanceAttenuation, DistanceModel};
use bevy_seedling::prelude::{
    AudioGraphOutput, AudioGraphTemplate, AudioSample, Connect, EffectsQuery, LimiterNode, MainBus,
    NodeLabel, PlaybackSettings, PoolLabel, SampleEffects, SamplePlayer, SamplerPool,
    SeedlingPlugins, SpatialBasicNode, SpatialListener3D, Volume, VolumeNode, sample_effects,
};
use mge_format::{AudioBus, CueDef};

use super::{
    AudioListener, AudioSettings, AudioSource, AudioSourcesEnabled, CueState, Order, Orders, gain,
};
use crate::assets::{MgeLoadError, MgeWorld, read_document};
use crate::paths::{resolve, world_root};
use crate::{ActiveWorld, AnimEvent, EventValue};

/// Seconds an order waits for its world or cue to load.
const PATIENCE: f32 = 10.0;
/// Seconds everything takes to fade when the window loses the focus.
const BACKGROUND_FADE: f32 = 0.2;

#[derive(NodeLabel, PartialEq, Eq, Debug, Hash, Clone)]
struct MusicBus;
#[derive(NodeLabel, PartialEq, Eq, Debug, Hash, Clone)]
struct EffectsBus;
#[derive(NodeLabel, PartialEq, Eq, Debug, Hash, Clone)]
struct UiBus;

#[derive(PoolLabel, PartialEq, Eq, Debug, Hash, Clone)]
struct InMaster;
#[derive(PoolLabel, PartialEq, Eq, Debug, Hash, Clone)]
struct InMusic;
#[derive(PoolLabel, PartialEq, Eq, Debug, Hash, Clone)]
struct InEffects;
#[derive(PoolLabel, PartialEq, Eq, Debug, Hash, Clone)]
struct InUi;
/// Sounds with a place, they go to the effects bus.
#[derive(PoolLabel, PartialEq, Eq, Debug, Hash, Clone)]
struct InWorld;

/// A sound cue with its files.
#[derive(Asset, TypePath)]
pub struct MgeCue {
    pub def: CueDef,
    files: Vec<Handle<AudioSample>>,
}

#[derive(TypePath, Default)]
struct MgeCueLoader;

impl AssetLoader for MgeCueLoader {
    type Asset = MgeCue;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<MgeCue, MgeLoadError> {
        let def: CueDef = read_document(reader).await?;
        let root = world_root(ctx.path());
        let files = (def.files.iter())
            .map(|file| ctx.load(resolve(&root, file)))
            .collect();
        Ok(MgeCue { def, files })
    }

    fn extensions(&self) -> &[&str] {
        &["cue.ron", "cue.bin"]
    }
}

/// The cues of the active world by name, and what each has played.
#[derive(Resource, Default)]
struct Cues {
    handles: HashMap<String, Handle<MgeCue>>,
    world: Option<AssetId<MgeWorld>>,
    states: HashMap<AssetId<MgeCue>, CueState>,
}

/// The piece of music that plays.
#[derive(Resource, Default)]
struct Music {
    sound: Option<String>,
    entity: Option<Entity>,
}

/// A sound that plays.
#[derive(Component)]
struct Sounding;

/// The sound of an [`AudioSource`], a child of its entity.
#[derive(Component)]
struct Voice;

/// Moves the volume of a sound over time.
#[derive(Component)]
struct Fade {
    /// `None` starts from where the sound is.
    from: Option<f32>,
    to: f32,
    seconds: f32,
    elapsed: f32,
    /// Ends the sound when the fade is over.
    end: bool,
}

pub struct AudioPlugin;

impl Plugin for AudioPlugin {
    fn build(&self, app: &mut App) {
        // the graph is ours: four buses, one pool each
        app.insert_resource(AudioGraphTemplate::Empty)
            .add_plugins(SeedlingPlugins)
            .init_asset::<MgeCue>()
            .init_asset_loader::<MgeCueLoader>()
            .init_resource::<Orders>()
            .init_resource::<Cues>()
            .init_resource::<Music>()
            .add_systems(PreStartup, graph)
            .add_systems(PreUpdate, collect)
            .add_systems(PostUpdate, (sources, play, fade, volumes, listen).chain())
            .add_observer(anim_sounds);
        #[cfg(feature = "ui")]
        app.add_systems(PostUpdate, ui_click.before(play));
    }
}

fn graph(mut commands: Commands) {
    commands
        .spawn((MainBus, VolumeNode::default()))
        .chain_node(LimiterNode::new(0.003, 0.15))
        .connect(AudioGraphOutput);
    commands
        .spawn((MusicBus, VolumeNode::default()))
        .connect(MainBus);
    commands
        .spawn((EffectsBus, VolumeNode::default()))
        .connect(MainBus);
    commands
        .spawn((UiBus, VolumeNode::default()))
        .connect(MainBus);
    commands
        .spawn((
            SamplerPool(InMaster),
            sample_effects![VolumeNode::default()],
        ))
        .connect(MainBus);
    commands
        .spawn((SamplerPool(InMusic), sample_effects![VolumeNode::default()]))
        .connect(MusicBus);
    commands
        .spawn((
            SamplerPool(InEffects),
            sample_effects![VolumeNode::default()],
        ))
        .connect(EffectsBus);
    commands
        .spawn((SamplerPool(InUi), sample_effects![VolumeNode::default()]))
        .connect(UiBus);
    commands
        .spawn((
            SamplerPool(InWorld),
            sample_effects![VolumeNode::default(), SpatialBasicNode::default()],
        ))
        .connect(EffectsBus);
}

/// Loads the cues the world lists, again whenever the world changes.
fn collect(
    active: Option<Res<ActiveWorld>>,
    worlds: Res<Assets<MgeWorld>>,
    mut changes: MessageReader<AssetEvent<MgeWorld>>,
    mut cues: ResMut<Cues>,
    server: Res<AssetServer>,
) {
    let Some(active) = active else {
        return;
    };
    let id = active.0.id();
    let changed = changes.read().any(|change| match change {
        AssetEvent::Modified { id: changed } => *changed == id,
        _ => false,
    });
    if cues.world == Some(id) && !changed {
        return;
    }
    let Some(world) = worlds.get(id) else {
        return;
    };
    cues.world = Some(id);
    let old = std::mem::take(&mut cues.handles);
    let root = world_root(active.0.path().unwrap_or(&world.root));
    for document in &world.def.documents {
        if document.path.document_kind() != Some("cue") {
            continue;
        }
        let path = resolve(&root, &document.path);
        // a handle that is kept does not reload its cue
        let handle = match old.get(&document.name) {
            Some(handle) if handle.path() == Some(&path) => handle.clone(),
            _ => server.load(path),
        };
        cues.handles.insert(document.name.clone(), handle);
    }
}

enum Sound {
    File(Handle<AudioSample>),
    Cue(Handle<MgeCue>),
}

enum Lookup {
    Found(Sound),
    /// The world that may know the name is not there yet.
    Wait,
    Unknown,
}

/// One sound ready to start.
struct Take {
    file: Handle<AudioSample>,
    volume: f32,
    pitch: f32,
    bus: AudioBus,
}

enum Step {
    Ready(Take),
    Wait,
    /// The cue said no, or its file is broken.
    Dropped,
}

enum Place {
    Flat(AudioBus),
    At(Vec3),
    /// Around the entity it is a child of.
    Around {
        reference: f32,
        max: f32,
    },
}

#[derive(PartialEq)]
enum Done {
    Yes,
    Wait,
}

/// Whether a sound is named by the path of a file.
fn is_file(sound: &str) -> bool {
    let lower = sound.to_ascii_lowercase();
    sound.contains("://")
        || [".ogg", ".wav", ".mp3", ".flac"]
            .iter()
            .any(|extension| lower.ends_with(extension))
}

fn is_cue(path: &AssetPath<'_>) -> bool {
    let path = path.path().to_string_lossy().to_ascii_lowercase();
    path.ends_with(".cue.ron") || path.ends_with(".cue.bin")
}

#[derive(SystemParam)]
struct Desk<'w, 's> {
    commands: Commands<'w, 's>,
    server: Res<'w, AssetServer>,
    cues: ResMut<'w, Cues>,
    loaded: Res<'w, Assets<MgeCue>>,
    active: Option<Res<'w, ActiveWorld>>,
    time: Res<'w, Time<Real>>,
    music: ResMut<'w, Music>,
    sounding: Query<'w, 's, (), With<Sounding>>,
    sources: Query<'w, 's, &'static AudioSource>,
    voices: Query<'w, 's, (Entity, &'static ChildOf), With<Voice>>,
}

impl Desk<'_, '_> {
    fn by_name(&self, sound: &str) -> Lookup {
        if is_file(sound) {
            return Lookup::Found(Sound::File(self.server.load(sound.to_owned())));
        }
        if let Some(handle) = self.cues.handles.get(sound) {
            return Lookup::Found(Sound::Cue(handle.clone()));
        }
        if self.active.is_some() && self.cues.world.is_none() {
            Lookup::Wait
        } else {
            Lookup::Unknown
        }
    }

    /// Asks the cue which file plays and how. `id` names the new sound.
    fn take(&mut self, sound: Sound, id: u64, fresh: &mut HashSet<u64>) -> Step {
        let handle = match sound {
            Sound::File(file) => {
                return Step::Ready(Take {
                    file,
                    volume: 1.0,
                    pitch: 1.0,
                    bus: AudioBus::Effects,
                });
            }
            Sound::Cue(handle) => handle,
        };
        let Some(cue) = self.loaded.get(&handle) else {
            let failed = self.server.load_state(&handle).is_failed();
            return if failed { Step::Dropped } else { Step::Wait };
        };
        let now = self.time.elapsed_secs_f64();
        let seed = u64::from(self.time.elapsed().subsec_nanos()) ^ 0x9E37_79B9_7F4A_7C15;
        let state = (self.cues.states.entry(handle.id())).or_insert_with(|| CueState::new(seed));
        let sounding = &self.sounding;
        // sounds started this frame are not spawned yet
        let alive = |other: u64| {
            fresh.contains(&other)
                || Entity::try_from_bits(other).is_some_and(|entity| sounding.contains(entity))
        };
        let Some(variation) = state.start(&cue.def, now, id, alive) else {
            return Step::Dropped;
        };
        let Some(file) = cue.files.get(variation.file) else {
            return Step::Dropped;
        };
        if let Some(stolen) = variation.stolen.and_then(Entity::try_from_bits) {
            self.commands.entity(stolen).try_despawn();
        }
        fresh.insert(id);
        Step::Ready(Take {
            file: file.clone(),
            volume: variation.volume,
            pitch: variation.pitch,
            bus: cue.def.bus,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn start(
        &mut self,
        entity: Entity,
        take: Take,
        volume: f32,
        pitch: f32,
        looping: bool,
        place: Place,
        fade_in: Option<f32>,
    ) {
        let mut player = SamplePlayer::new(take.file)
            .with_volume(Volume::Linear((take.volume * volume).max(0.0)));
        if looping {
            player = player.looping();
        }
        let speed = f64::from((take.pitch * pitch).max(0.01));
        let base = (
            player,
            PlaybackSettings::default().with_speed(speed),
            Sounding,
        );
        let level = VolumeNode {
            volume: match fade_in {
                Some(_) => Volume::SILENT,
                None => Volume::UNITY_GAIN,
            },
            ..default()
        };
        let mut entity = self.commands.entity(entity);
        // everything at once: the backend picks the pool when the player arrives
        match place {
            Place::Flat(AudioBus::Master) => {
                entity.try_insert((base, InMaster, sample_effects![level]))
            }
            Place::Flat(AudioBus::Music) => {
                entity.try_insert((base, InMusic, sample_effects![level]))
            }
            Place::Flat(AudioBus::Effects) => {
                entity.try_insert((base, InEffects, sample_effects![level]))
            }
            Place::Flat(AudioBus::Ui) => entity.try_insert((base, InUi, sample_effects![level])),
            Place::At(position) => entity.try_insert((
                base,
                InWorld,
                Transform::from_translation(position),
                sample_effects![level, SpatialBasicNode::default()],
            )),
            Place::Around { reference, max } => {
                let reference = reference.max(0.01);
                let spatial = SpatialBasicNode {
                    distance_attenuation: DistanceAttenuation {
                        distance_model: DistanceModel::Linear,
                        reference_distance: reference,
                        max_distance: max.max(reference + 0.01),
                        ..default()
                    },
                    ..default()
                };
                entity.try_insert((
                    base,
                    InWorld,
                    Transform::default(),
                    sample_effects![level, spatial],
                ))
            }
        };
        if let Some(seconds) = fade_in {
            entity.try_insert(Fade {
                from: Some(0.0),
                to: 1.0,
                seconds,
                elapsed: 0.0,
                end: false,
            });
        }
    }

    fn end(&mut self, entity: Entity, fade: f32) {
        let Ok(mut entity) = self.commands.get_entity(entity) else {
            return;
        };
        if fade <= 0.0 {
            entity.try_despawn();
            return;
        }
        entity.try_insert(Fade {
            from: None,
            to: 0.0,
            seconds: fade,
            elapsed: 0.0,
            end: true,
        });
    }

    fn carry_out(&mut self, order: &Order, fresh: &mut HashSet<u64>) -> Done {
        match order {
            Order::Play {
                entity,
                sound,
                options,
                optional,
            } => {
                let found = match self.by_name(sound) {
                    Lookup::Found(found) => found,
                    Lookup::Wait => return Done::Wait,
                    Lookup::Unknown => {
                        if !optional {
                            warn!("the world has no sound cue \"{sound}\"");
                        }
                        self.commands.entity(*entity).try_despawn();
                        return Done::Yes;
                    }
                };
                let take = match self.take(found, entity.to_bits(), fresh) {
                    Step::Ready(take) => take,
                    Step::Wait => return Done::Wait,
                    Step::Dropped => {
                        self.commands.entity(*entity).try_despawn();
                        return Done::Yes;
                    }
                };
                let place = match options.position {
                    Some(position) => Place::At(position),
                    None => Place::Flat(options.bus.unwrap_or(take.bus)),
                };
                let (volume, pitch, looping) = (options.volume, options.pitch, options.looping);
                self.start(*entity, take, volume, pitch, looping, place, None);
            }
            Order::Music { sound, fade } => {
                if self.music.sound == *sound {
                    return Done::Yes;
                }
                let mut next = None;
                if let Some(name) = sound {
                    let found = match self.by_name(name) {
                        Lookup::Found(found) => found,
                        Lookup::Wait => return Done::Wait,
                        Lookup::Unknown => {
                            warn!("the world has no sound cue \"{name}\"");
                            return Done::Yes;
                        }
                    };
                    let entity = self.commands.spawn_empty().id();
                    match self.take(found, entity.to_bits(), fresh) {
                        Step::Ready(take) => next = Some((entity, take)),
                        Step::Wait => {
                            self.commands.entity(entity).despawn();
                            return Done::Wait;
                        }
                        Step::Dropped => {
                            self.commands.entity(entity).despawn();
                            return Done::Yes;
                        }
                    }
                }
                if let Some(old) = self.music.entity.take() {
                    self.end(old, *fade);
                }
                if let Some((entity, take)) = next {
                    let fade_in = (*fade > 0.0).then_some(*fade);
                    let place = Place::Flat(AudioBus::Music);
                    self.start(entity, take, 1.0, 1.0, true, place, fade_in);
                    self.music.entity = Some(entity);
                }
                self.music.sound = sound.clone();
            }
            Order::Stop { entity, fade } => self.end(*entity, *fade),
            Order::Source(entity) => {
                let Ok(source) = self.sources.get(*entity).cloned() else {
                    return Done::Yes;
                };
                for (voice, parent) in &self.voices {
                    if parent.parent() == *entity {
                        self.commands.entity(voice).try_despawn();
                    }
                }
                let Some(path) = source.sound else {
                    return Done::Yes;
                };
                let found = if is_cue(&path) {
                    Sound::Cue(self.server.load(path))
                } else {
                    Sound::File(self.server.load(path))
                };
                let voice = self.commands.spawn_empty().id();
                let take = match self.take(found, voice.to_bits(), fresh) {
                    Step::Ready(take) => take,
                    Step::Wait => {
                        self.commands.entity(voice).despawn();
                        return Done::Wait;
                    }
                    Step::Dropped => {
                        self.commands.entity(voice).despawn();
                        return Done::Yes;
                    }
                };
                self.commands
                    .entity(voice)
                    .insert((ChildOf(*entity), Voice));
                let place = if source.spatial {
                    Place::Around {
                        reference: source.reference_distance,
                        max: source.max_distance,
                    }
                } else {
                    Place::Flat(take.bus)
                };
                self.start(voice, take, source.volume, 1.0, source.looping, place, None);
            }
        }
        Done::Yes
    }

    fn give_up(&mut self, order: &Order) {
        match order {
            Order::Play { entity, sound, .. } => {
                warn!("the sound \"{sound}\" never loaded");
                self.commands.entity(*entity).try_despawn();
            }
            Order::Music {
                sound: Some(sound), ..
            } => warn!("the music \"{sound}\" never loaded"),
            Order::Source(entity) => warn!("the sound of {entity} never loaded"),
            Order::Music { .. } | Order::Stop { .. } => {}
        }
    }
}

/// Does what was asked of [`super::Audio`]. Orders whose sound still loads wait.
fn play(mut orders: ResMut<Orders>, mut waiting: Local<Vec<(Order, f32)>>, mut desk: Desk) {
    if orders.0.is_empty() && waiting.is_empty() {
        return;
    }
    let delta = desk.time.delta_secs();
    let mut todo = std::mem::take(&mut *waiting);
    todo.extend(orders.0.drain(..).map(|order| (order, 0.0)));
    // only the last wish for the music and for each source counts
    let mut music = false;
    let mut seen = HashSet::new();
    let mut kept = Vec::with_capacity(todo.len());
    for (order, waited) in todo.into_iter().rev() {
        let late = match &order {
            Order::Music { .. } => std::mem::replace(&mut music, true),
            Order::Source(entity) => !seen.insert(*entity),
            _ => false,
        };
        if !late {
            kept.push((order, waited));
        }
    }
    let mut fresh = HashSet::new();
    for (order, waited) in kept.into_iter().rev() {
        if desk.carry_out(&order, &mut fresh) == Done::Yes {
            continue;
        }
        if waited < PATIENCE {
            waiting.push((order, waited + delta));
        } else {
            desk.give_up(&order);
        }
    }
}

/// Starts placed sounds when they appear or change.
fn sources(
    enabled: Res<AudioSourcesEnabled>,
    placed: Query<(Entity, Ref<AudioSource>)>,
    voices: Query<(Entity, &ChildOf), With<Voice>>,
    mut orders: ResMut<Orders>,
    mut commands: Commands,
) {
    let switched = enabled.is_changed() && !enabled.is_added();
    if switched && !enabled.0 {
        for (voice, _) in &voices {
            commands.entity(voice).try_despawn();
        }
    }
    for (entity, source) in &placed {
        if !source.is_changed() && !switched {
            continue;
        }
        if enabled.0 && source.autoplay {
            orders.0.push(Order::Source(entity));
        } else if source.is_changed() {
            for (voice, parent) in &voices {
                if parent.parent() == entity {
                    commands.entity(voice).try_despawn();
                }
            }
        }
    }
}

fn fade(
    time: Res<Time<Real>>,
    mut fading: Query<(Entity, &mut Fade, &SampleEffects)>,
    mut levels: Query<&mut VolumeNode>,
    mut commands: Commands,
) {
    for (entity, mut fade, effects) in &mut fading {
        let Ok(mut level) = levels.get_effect_mut(effects) else {
            continue;
        };
        let from = *fade.from.get_or_insert(level.volume.linear());
        fade.elapsed += time.delta_secs();
        let share = (fade.elapsed / fade.seconds.max(0.001)).min(1.0);
        level.volume = Volume::Linear(from + (fade.to - from) * share);
        if share < 1.0 {
            continue;
        }
        if fade.end {
            commands.entity(entity).try_despawn();
        } else {
            commands.entity(entity).remove::<Fade>();
        }
    }
}

type Buses = Or<(With<MainBus>, With<MusicBus>, With<EffectsBus>, With<UiBus>)>;

/// Brings the buses to the settings, and to silence in the background.
fn volumes(
    settings: Res<AudioSettings>,
    time: Res<Time<Real>>,
    windows: Query<&Window>,
    mut heard: Local<Option<f32>>,
    mut buses: Query<
        (
            &mut VolumeNode,
            Has<MainBus>,
            Has<MusicBus>,
            Has<EffectsBus>,
        ),
        Buses,
    >,
) {
    let away = settings.mute_in_background
        && !windows.is_empty()
        && windows.iter().all(|window| !window.focused);
    let heard = heard.get_or_insert(1.0);
    let step = time.delta_secs() / BACKGROUND_FADE;
    *heard += (f32::from(u8::from(!away)) - *heard).clamp(-step, step);
    for (mut node, main, music, effects) in &mut buses {
        let level = if main {
            gain(settings.master) * *heard
        } else if music {
            gain(settings.music)
        } else if effects {
            gain(settings.effects)
        } else {
            gain(settings.ui)
        };
        let volume = Volume::Linear(level);
        if node.volume != volume {
            node.volume = volume;
        }
    }
}

/// Gives the backend its ears: the listeners, else the first active 3d camera.
fn listen(
    listeners: Query<Entity, With<AudioListener>>,
    cameras: Query<(Entity, &Camera), (With<Camera3d>, Without<crate::probe::ProbeCamera>)>,
    ears: Query<Entity, With<SpatialListener3D>>,
    mut commands: Commands,
) {
    let wanted: Vec<Entity> = if listeners.is_empty() {
        let camera = cameras.iter().find(|(_, camera)| camera.is_active);
        camera.map(|(entity, _)| entity).into_iter().collect()
    } else {
        listeners.iter().collect()
    };
    for entity in &ears {
        if !wanted.contains(&entity) {
            commands.entity(entity).remove::<SpatialListener3D>();
        }
    }
    for entity in wanted {
        if !ears.contains(entity) {
            commands.entity(entity).try_insert(SpatialListener3D);
        }
    }
}

/// An animation event "sound" plays the cue its text names, where the model is.
fn anim_sounds(event: On<AnimEvent>, places: Query<&GlobalTransform>, mut audio: super::Audio) {
    if event.name != "sound" {
        return;
    }
    let EventValue::Text(sound) = &event.value else {
        return;
    };
    match places.get(event.entity) {
        Ok(place) => audio.play_at(sound, place.translation()),
        Err(_) => audio.play(sound),
    }
}

/// Every action of an interface clicks, when the world has a cue `ui_click`.
#[cfg(feature = "ui")]
fn ui_click(mut actions: MessageReader<crate::ui::UiAction>, mut audio: super::Audio) {
    if actions.read().count() > 0 {
        audio.play_optional("ui_click");
    }
}
