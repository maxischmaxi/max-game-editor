//! The audio backend. None of its types leaves this file.

use std::collections::{HashMap, HashSet};

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, AssetPath, LoadContext};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy_seedling::firewheel::dsp::distance_attenuation::{DistanceAttenuation, DistanceModel};
use bevy_seedling::prelude::{
    AudioGraphOutput, AudioGraphTemplate, AudioSample, Connect, Disconnect, EffectsQuery,
    FreeverbNode, LimiterNode, MainBus, PlaybackSettings, PoolLabel, SampleEffects, SamplePlayer,
    SamplerPool, SeedlingPlugins, SendNode, SpatialBasicNode, SpatialListener3D, Volume,
    VolumeNode, sample_effects,
};
use mge_format::{AudioBus, CueDef};

use super::{
    AudioListener, AudioSettings, AudioSource, AudioSourcesEnabled, CueState, Order, Orders,
    ReverbZone, gain,
};
use crate::assets::{MgeLoadError, MgeWorld, read_document};
use crate::paths::{resolve, world_root};
use crate::{ActiveWorld, AnimEvent, EventValue};

/// Seconds an order waits for its world or cue to load.
const PATIENCE: f32 = 10.0;
/// Seconds everything takes to fade when the window loses the focus.
const BACKGROUND_FADE: f32 = 0.2;

/// Seconds the reverb takes to come and go when the listener walks in or out of a zone.
const ROOM_FADE: f32 = 0.4;
/// Seconds between two looks of a sound for what is in its way.
const MUFFLE_LOOK: f32 = 0.1;
/// Seconds a sound takes to get dull behind a wall, and clear again.
const MUFFLE_FADE: f32 = 0.25;
/// What is this close to the listener or the sound is not in the way.
#[cfg(feature = "avian3d")]
const MUFFLE_NEAR: f32 = 0.6;
/// The highest frequency a sound fully behind a wall keeps.
const MUFFLED_HZ: f32 = 900.0;
/// With this as the highest frequency nothing is taken away.
const CLEAR_HZ: f32 = 20_480.0;
/// How much quieter a sound fully behind a wall is.
const MUFFLED_QUIETER: f32 = 0.5;
/// The slot of the bus sounds go to whose own bus is gone.
const FALLBACK: usize = 2;

/// A factor as a volume of the backend. Its own linear scale is that of a
/// slider and squared on the way out, half of it would be a quarter.
fn factor(level: f32) -> Volume {
    Volume::Linear(level.max(0.0).sqrt())
}

/// The sounds of the bus in this slot that have no place.
#[derive(PoolLabel, PartialEq, Eq, Debug, Hash, Clone)]
struct Flat(u32);
/// The sounds of the bus in this slot that have a place in the world.
#[derive(PoolLabel, PartialEq, Eq, Debug, Hash, Clone)]
struct Spatial(u32);

/// Sends what the placed sounds of a bus play to the reverb.
#[derive(Component)]
struct Wet(usize);

/// One bus of the mixer.
struct Channel {
    bus: AudioBus,
    /// Its volume node, everything of the bus runs through it.
    node: Entity,
    /// The slot of the bus it plays into, `None` for the master and one not yet wired.
    parent: Option<usize>,
    /// The volume the world gives it.
    volume: f32,
    /// The world still has it. A bus that is gone keeps its slot, sounds may still play in it.
    alive: bool,
}

/// The buses: the four every world has in the order of [`AudioBus::ALL`], then those of the world.
#[derive(Resource)]
struct Mixer {
    channels: Vec<Channel>,
    reverb: Entity,
    world: Option<AssetId<MgeWorld>>,
}

impl Mixer {
    fn slot(&self, bus: &AudioBus) -> usize {
        let found = (self.channels.iter()).position(|channel| channel.alive && channel.bus == *bus);
        found.unwrap_or(FALLBACK)
    }

    /// How loud each bus is on its own, and what reaches the master of what plays into it.
    fn levels(&self, settings: &AudioSettings, heard: f32) -> (Vec<f32>, Vec<f32>) {
        let own: Vec<f32> = (self.channels.iter().enumerate())
            .map(|(slot, channel)| {
                let level = gain(settings.of(&channel.bus)) * channel.volume;
                if slot == 0 { level * heard } else { level }
            })
            .collect();
        let below = (0..own.len())
            .map(|slot| {
                let (mut level, mut at) = (1.0, slot);
                // a ring cannot be, but nothing here trusts that
                for _ in 0..own.len() {
                    if at == 0 {
                        break;
                    }
                    level *= own[at];
                    at = self.channels[at].parent.unwrap_or(0);
                }
                level
            })
            .collect();
        (own, below)
    }
}

/// The reverb the listener is in, as it is heard right now.
#[derive(Resource, Default)]
struct Room {
    /// How much of it is heard, 0 outside of every zone.
    weight: f32,
    level: f32,
    room: f32,
    damping: f32,
}

/// A sound with a place that walls make dull.
#[derive(Component)]
struct Muffled {
    strength: f32,
    /// 0 clear to 1 fully behind a wall.
    now: f32,
    aim: f32,
    wait: f32,
    fresh: bool,
}

impl Muffled {
    fn new(strength: f32) -> Self {
        Self {
            strength: strength.clamp(0.0, 1.0),
            now: 0.0,
            aim: 0.0,
            wait: 0.0,
            fresh: true,
        }
    }
}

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
        // the graph is ours: a volume and two pools for every bus, one reverb
        app.insert_resource(AudioGraphTemplate::Empty)
            .add_plugins(SeedlingPlugins)
            .init_asset::<MgeCue>()
            .init_asset_loader::<MgeCueLoader>()
            .init_resource::<Orders>()
            .init_resource::<Cues>()
            .init_resource::<Music>()
            .init_resource::<Room>()
            .add_systems(PreStartup, graph)
            .add_systems(PreUpdate, (collect, mix))
            .add_systems(
                PostUpdate,
                (sources, play, fade, rooms, volumes, listen).chain(),
            )
            .add_observer(anim_sounds);
        #[cfg(feature = "ui")]
        app.add_systems(PostUpdate, ui_click.before(play));
        let after = bevy::transform::TransformSystems::Propagate;
        app.add_systems(PostUpdate, muffle.after(fade).after(after));
    }
}

/// The two pools of a bus. Its placed sounds pass the send to the reverb.
fn pools(commands: &mut Commands, slot: usize, node: Entity, reverb: Entity) {
    let label = slot as u32;
    commands
        .spawn((
            SamplerPool(Flat(label)),
            sample_effects![VolumeNode::default()],
        ))
        .connect(node);
    commands
        .spawn((
            SamplerPool(Spatial(label)),
            sample_effects![VolumeNode::default(), SpatialBasicNode::default()],
        ))
        .chain_node((SendNode::new(Volume::SILENT, reverb), Wet(slot)))
        .connect(node);
}

fn graph(mut commands: Commands) {
    let master = commands.spawn((MainBus, VolumeNode::default())).id();
    commands
        .entity(master)
        .chain_node(LimiterNode::new(0.003, 0.15))
        .connect(AudioGraphOutput);
    // only what the rooms add comes out of it
    let reverb = commands.spawn(FreeverbNode::default()).id();
    commands.entity(reverb).connect(master);
    let mut channels = Vec::new();
    for (slot, bus) in AudioBus::ALL.into_iter().enumerate() {
        let node = if slot == 0 {
            master
        } else {
            let node = commands.spawn(VolumeNode::default()).id();
            commands.entity(node).connect(master);
            node
        };
        pools(&mut commands, slot, node, reverb);
        channels.push(Channel {
            bus,
            node,
            parent: (slot > 0).then_some(0),
            volume: 1.0,
            alive: true,
        });
    }
    debug_assert!(channels[FALLBACK].bus == AudioBus::Effects);
    commands.insert_resource(Mixer {
        channels,
        reverb,
        world: None,
    });
}

/// Brings the buses to what the world defines, again whenever the world changes.
fn mix(
    active: Option<Res<ActiveWorld>>,
    worlds: Res<Assets<MgeWorld>>,
    mut changes: MessageReader<AssetEvent<MgeWorld>>,
    mut mixer: ResMut<Mixer>,
    mut commands: Commands,
) {
    let Some(active) = active else {
        return;
    };
    let id = active.0.id();
    let changed = changes.read().any(|change| match change {
        AssetEvent::Modified { id: changed } => *changed == id,
        _ => false,
    });
    if mixer.world == Some(id) && !changed {
        return;
    }
    let Some(world) = worlds.get(id) else {
        return;
    };
    mixer.world = Some(id);
    let audio = &world.def.audio;
    if let Some(problem) = audio.problem() {
        warn!("the audio buses of the world: {problem}");
    }
    let built_in = AudioBus::ALL.len();
    let mixer = &mut *mixer;
    for channel in mixer.channels.iter_mut().skip(built_in) {
        channel.alive = false;
    }
    for def in &audio.buses {
        if def.name.is_empty() || AudioBus::ALL.iter().any(|bus| bus.label() == def.name) {
            continue;
        }
        let bus = AudioBus::Named(def.name.clone());
        let volume = def.volume.max(0.0);
        match mixer.channels.iter_mut().find(|channel| channel.bus == bus) {
            // the first of a name counts
            Some(channel) if channel.alive => {}
            Some(channel) => {
                channel.alive = true;
                channel.volume = volume;
            }
            None => {
                let node = commands.spawn(VolumeNode::default()).id();
                pools(&mut commands, mixer.channels.len(), node, mixer.reverb);
                mixer.channels.push(Channel {
                    bus,
                    node,
                    parent: None,
                    volume,
                    alive: true,
                });
            }
        }
    }
    for slot in built_in..mixer.channels.len() {
        let channel = &mixer.channels[slot];
        // one that is gone plays on into what it played into
        if !channel.alive && channel.parent.is_some() {
            continue;
        }
        let above = audio.parent(&channel.bus).unwrap_or(AudioBus::Master);
        let above = match mixer.slot(&above) {
            parent if parent == slot => 0,
            parent => parent,
        };
        if channel.parent == Some(above) {
            continue;
        }
        let node = channel.node;
        if let Some(old) = channel.parent {
            commands.entity(node).disconnect(mixer.channels[old].node);
        }
        commands.entity(node).connect(mixer.channels[above].node);
        mixer.channels[slot].parent = Some(above);
    }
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
    Flat,
    At {
        position: Vec3,
        occlusion: f32,
    },
    /// Around the entity it is a child of.
    Around {
        reference: f32,
        max: f32,
        occlusion: f32,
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
    mixer: Res<'w, Mixer>,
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
            bus: cue.def.bus.clone(),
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
        let slot = self.mixer.slot(&take.bus) as u32;
        let mut player = SamplePlayer::new(take.file).with_volume(factor(take.volume * volume));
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
        let muffled = match place {
            Place::Flat => {
                entity.try_insert((base, Flat(slot), sample_effects![level]));
                0.0
            }
            Place::At {
                position,
                occlusion,
            } => {
                entity.try_insert((
                    base,
                    Spatial(slot),
                    Transform::from_translation(position),
                    sample_effects![level, SpatialBasicNode::default()],
                ));
                occlusion
            }
            Place::Around {
                reference,
                max,
                occlusion,
            } => {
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
                    Spatial(slot),
                    Transform::default(),
                    sample_effects![level, spatial],
                ));
                occlusion
            }
        };
        if muffled > 0.0 {
            entity.try_insert(Muffled::new(muffled));
        }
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
                let mut take = match self.take(found, entity.to_bits(), fresh) {
                    Step::Ready(take) => take,
                    Step::Wait => return Done::Wait,
                    Step::Dropped => {
                        self.commands.entity(*entity).try_despawn();
                        return Done::Yes;
                    }
                };
                if let Some(bus) = &options.bus {
                    take.bus = bus.clone();
                }
                let place = match options.position {
                    Some(position) => Place::At {
                        position,
                        occlusion: options.occlusion,
                    },
                    None => Place::Flat,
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
                if let Some((entity, mut take)) = next {
                    let fade_in = (*fade > 0.0).then_some(*fade);
                    // a piece on a bus of its own stays there, everything else is music
                    if !matches!(take.bus, AudioBus::Named(_)) {
                        take.bus = AudioBus::Music;
                    }
                    self.start(entity, take, 1.0, 1.0, true, Place::Flat, fade_in);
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
                        occlusion: source.occlusion,
                    }
                } else {
                    Place::Flat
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
        // even on the scale of a slider, as a factor it would end abruptly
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

/// Finds the reverb zone the listener is in and moves the reverb towards it.
fn rooms(
    time: Res<Time<Real>>,
    ears: Query<&GlobalTransform, With<SpatialListener3D>>,
    zones: Query<(&ReverbZone, &GlobalTransform)>,
    mut room: ResMut<Room>,
) {
    let mut best: Option<(f32, &ReverbZone)> = None;
    if let Some(ear) = ears.iter().next() {
        let point = ear.translation();
        for (zone, place) in &zones {
            let weight = zone.weight(place, point);
            if weight > 0.0 && best.is_none_or(|(most, _)| weight > most) {
                best = Some((weight, zone));
            }
        }
    }
    let step = (time.delta_secs() / ROOM_FADE).min(1.0);
    let towards = |now: f32, aim: f32| now + (aim - now).clamp(-step, step);
    let room = room.bypass_change_detection();
    match best {
        Some((weight, zone)) => {
            let def = &zone.def;
            if room.weight <= 0.0 {
                // nothing is heard of it yet, it may jump
                (room.room, room.damping, room.level) = (def.room, def.damping, def.level);
            } else {
                room.room = towards(room.room, def.room);
                room.damping = towards(room.damping, def.damping);
                room.level = towards(room.level, def.level);
            }
            room.weight = towards(room.weight, weight);
        }
        None => room.weight = towards(room.weight, 0.0),
    }
}

/// Brings the buses to the settings, and to silence in the background.
fn volumes(
    settings: Res<AudioSettings>,
    time: Res<Time<Real>>,
    windows: Query<&Window>,
    mixer: Res<Mixer>,
    room: Res<Room>,
    mut heard: Local<Option<f32>>,
    mut nodes: Query<&mut VolumeNode>,
    mut sends: Query<(&mut SendNode, &Wet)>,
    mut reverbs: Query<&mut FreeverbNode>,
) {
    let away = settings.mute_in_background
        && !windows.is_empty()
        && windows.iter().all(|window| !window.focused);
    let heard = heard.get_or_insert(1.0);
    let step = time.delta_secs() / BACKGROUND_FADE;
    *heard += (f32::from(u8::from(!away)) - *heard).clamp(-step, step);
    let (own, below) = mixer.levels(&settings, *heard);
    for (channel, level) in mixer.channels.iter().zip(own) {
        let Ok(mut node) = nodes.get_mut(channel.node) else {
            continue;
        };
        let volume = factor(level);
        if node.volume != volume {
            node.volume = volume;
        }
    }
    // the reverb plays into the master, so a send carries what the buses on the way there would do
    let wet = room.weight * room.level.max(0.0);
    for (mut send, slot) in &mut sends {
        let volume = factor(wet * below.get(slot.0).copied().unwrap_or(1.0));
        if send.send_volume != volume {
            send.send_volume = volume;
        }
    }
    if let Ok(mut reverb) = reverbs.get_mut(mixer.reverb) {
        let (size, damping) = (room.room.clamp(0.0, 1.0), room.damping.clamp(0.0, 1.0));
        if (reverb.room_size - size).abs() > 1e-3 {
            reverb.room_size = size;
        }
        if (reverb.damping - damping).abs() > 1e-3 {
            reverb.damping = damping;
        }
    }
}

#[cfg(feature = "avian3d")]
type Walls<'w, 's> = Option<crate::cast::Casts<'w, 's>>;
#[cfg(not(feature = "avian3d"))]
type Walls<'w, 's> = Query<'w, 's, (), With<Muffled>>;

/// Whether something stands between the listener and a sound. Without physics nothing does.
#[cfg(feature = "avian3d")]
fn blocked(walls: &Walls, holder: Option<Entity>, from: Vec3, to: Vec3) -> bool {
    let Some(walls) = walls else {
        return false;
    };
    let reach = from.distance(to);
    let Ok(direction) = Dir3::new(to - from) else {
        return false;
    };
    let mut filter = crate::cast::CastFilter::default();
    filter.ignore.extend(holder);
    let hits = walls.raycast_all(from, direction, reach, &filter);
    // who listens and what sounds are not in the way themselves
    (hits.iter()).any(|hit| hit.distance > MUFFLE_NEAR && hit.distance < reach - MUFFLE_NEAR)
}

#[cfg(not(feature = "avian3d"))]
fn blocked(_: &Walls, _: Option<Entity>, _: Vec3, _: Vec3) -> bool {
    false
}

/// How dull and how quiet a sound is that is `share` behind a wall.
fn muffling(share: f32) -> (f32, f32) {
    let share = share.clamp(0.0, 1.0);
    (
        CLEAR_HZ * (MUFFLED_HZ / CLEAR_HZ).powf(share),
        1.0 - MUFFLED_QUIETER * share,
    )
}

/// Makes sounds dull that have something between them and the listener.
fn muffle(
    time: Res<Time<Real>>,
    ears: Query<&GlobalTransform, With<SpatialListener3D>>,
    mut voices: Query<(
        Entity,
        &GlobalTransform,
        &mut Muffled,
        &SampleEffects,
        Option<&ChildOf>,
    )>,
    mut spatial: Query<&mut SpatialBasicNode>,
    walls: Walls,
) {
    let Some(ear) = ears.iter().next().map(GlobalTransform::translation) else {
        return;
    };
    let delta = time.delta_secs();
    for (entity, place, mut muffled, effects, parent) in &mut voices {
        let muffled = muffled.bypass_change_detection();
        muffled.wait -= delta;
        if muffled.wait <= 0.0 {
            // not every sound looks in the same frame
            let turn = if muffled.fresh {
                (entity.index_u32() % 8) as f32 / 8.0
            } else {
                1.0
            };
            muffled.wait = MUFFLE_LOOK * turn.max(0.125);
            let holder = parent.map(ChildOf::parent);
            let behind = blocked(&walls, holder, ear, place.translation());
            muffled.aim = if behind { muffled.strength } else { 0.0 };
        }
        let before = muffled.now;
        if std::mem::take(&mut muffled.fresh) {
            // a sound that starts behind a wall starts dull
            muffled.now = muffled.aim;
        } else {
            let step = delta / MUFFLE_FADE;
            muffled.now += (muffled.aim - muffled.now).clamp(-step, step);
        }
        if muffled.now == before {
            continue;
        }
        let Ok(mut node) = spatial.get_effect_mut(effects) else {
            continue;
        };
        let (cutoff, volume) = muffling(muffled.now);
        node.muffle_cutoff_hz = cutoff;
        node.volume = factor(volume);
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

/// What is pressed in an interface clicks, when the world has a cue `ui_click`.
#[cfg(feature = "ui")]
fn ui_click(mut clicks: MessageReader<crate::ui::Clicked>, mut audio: super::Audio) {
    if clicks.read().count() > 0 {
        audio.play_optional("ui_click");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixer(buses: &[(AudioBus, Option<usize>, f32)]) -> Mixer {
        Mixer {
            channels: (buses.iter())
                .map(|(bus, parent, volume)| Channel {
                    bus: bus.clone(),
                    node: Entity::PLACEHOLDER,
                    parent: *parent,
                    volume: *volume,
                    alive: true,
                })
                .collect(),
            reverb: Entity::PLACEHOLDER,
            world: None,
        }
    }

    #[test]
    fn a_send_carries_the_buses_above_it() {
        let voices = AudioBus::Named("voices".to_owned());
        let radio = AudioBus::Named("radio".to_owned());
        let mut mixer = mixer(&[
            (AudioBus::Master, None, 1.0),
            (AudioBus::Music, Some(0), 1.0),
            (AudioBus::Effects, Some(0), 1.0),
            (AudioBus::Ui, Some(0), 1.0),
            (voices.clone(), Some(2), 0.5),
            (radio.clone(), Some(4), 0.5),
        ]);
        assert_eq!(mixer.slot(&radio), 5);
        let mut settings = AudioSettings::default();
        settings.set(&AudioBus::Master, 1.0);
        settings.set(&AudioBus::Effects, 1.0);
        let (own, below) = mixer.levels(&settings, 0.5);
        // the master is quieter in the background, nothing else is
        assert_eq!((own[0], own[2], own[4], own[5]), (0.5, 1.0, 0.5, 0.5));
        // what plays into the radio passes the radio, the voices and the effects
        assert_eq!(
            (below[0], below[2], below[4], below[5]),
            (1.0, 1.0, 0.5, 0.25)
        );
        settings.set(&voices, 0.0);
        let (_, below) = mixer.levels(&settings, 1.0);
        assert_eq!((below[4], below[5]), (0.0, 0.0));
        // a bus the world no longer has gives its sounds to the effects
        mixer.channels[5].alive = false;
        assert_eq!(mixer.slot(&radio), FALLBACK);
        assert_eq!(mixer.slot(&AudioBus::Named("nobody".to_owned())), FALLBACK);
        // a ring does not hang
        mixer.channels[4].parent = Some(5);
        mixer.channels[5].parent = Some(4);
        let _ = mixer.levels(&settings, 1.0);
    }

    #[test]
    fn a_factor_reaches_the_backend_as_it_is() {
        for level in [0.0, 0.05, 0.25, 0.5, 1.0, 1.7] {
            let heard = factor(level).amp();
            assert!((heard - level).abs() < 1e-6, "{level}: {heard}");
        }
        assert_eq!(factor(-1.0).amp(), 0.0);
    }

    #[test]
    fn a_bus_is_as_loud_as_its_slider_and_its_world_say() {
        let mut app = App::new();
        let voices = AudioBus::Named("voices".to_owned());
        let mut mixer = mixer(&[
            (AudioBus::Master, None, 1.0),
            (AudioBus::Music, Some(0), 1.0),
            (AudioBus::Effects, Some(0), 1.0),
            (AudioBus::Ui, Some(0), 1.0),
            (voices, Some(2), 0.5),
        ]);
        for channel in &mut mixer.channels {
            channel.node = app.world_mut().spawn(VolumeNode::default()).id();
        }
        let nodes: Vec<Entity> = mixer.channels.iter().map(|channel| channel.node).collect();
        app.insert_resource(mixer)
            .insert_resource(AudioSettings {
                music: 0.7,
                effects: 0.4,
                ..default()
            })
            .init_resource::<Room>()
            .init_resource::<Time<Real>>()
            .add_systems(Update, volumes);
        app.update();
        let heard = |slot: usize| {
            let node = app.world().get::<VolumeNode>(nodes[slot]).unwrap();
            node.volume.amp()
        };
        for (slot, level) in [(0, 1.0), (1, gain(0.7)), (2, gain(0.4)), (3, 1.0), (4, 0.5)] {
            assert!((heard(slot) - level).abs() < 1e-5, "bus {slot}: {level}");
        }
    }

    #[test]
    fn a_wall_takes_the_height_and_half_the_volume() {
        assert_eq!(muffling(0.0), (CLEAR_HZ, 1.0));
        let (cutoff, volume) = muffling(1.0);
        assert!((cutoff - MUFFLED_HZ).abs() < 0.5 && (volume - 0.5).abs() < 1e-6);
        let (cutoff, volume) = muffling(0.5);
        assert!(cutoff > MUFFLED_HZ && cutoff < CLEAR_HZ / 2.0 && volume == 0.75);
    }
}
