//! Plays animation clips on the bones of a model.
//!
//! Put an [`MgeAnimator`] on a model, or on anything above it, and call
//! [`MgeAnimator::play`]. Bones are found by name below the entity, so one
//! clip moves every model whose skeleton uses the same names.

use std::sync::Arc;

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, AssetPath, LoadContext};
use bevy::math::Affine3A;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::world_serialization::WorldInstanceReady;
use mge_anim::{
    BoneTransform, ClipBinding, ClipInfo, Machine, ParamValue, PoseScratch, Span, Step, events_in,
    layer_masks, pose_layers, root_delta, root_track,
};
pub use mge_format::EventValue;
use mge_format::{AnimClipDef, AnimatorDef, AssetRef, NamedRef};

use crate::assets::{MgeLoadError, read_document};
use crate::paths::{resolve, world_root};

/// Seconds [`MgeAnimator::play`] blends into the new state.
pub const DEFAULT_FADE: f32 = 0.15;

/// A loaded animation clip.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct MgeClip {
    pub def: AnimClipDef,
}

impl From<AnimClipDef> for MgeClip {
    fn from(def: AnimClipDef) -> Self {
        Self { def }
    }
}

#[derive(TypePath, Default)]
pub struct MgeClipLoader;

impl AssetLoader for MgeClipLoader {
    type Asset = MgeClip;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _ctx: &mut LoadContext<'_>,
    ) -> Result<MgeClip, MgeLoadError> {
        let def = read_document(reader).await?;
        Ok(MgeClip { def })
    }

    fn extensions(&self) -> &[&str] {
        &["anim.ron", "anim.bin"]
    }
}

/// A loaded animator: states, transitions and the clips they play.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct MgeAnimatorAsset {
    pub def: Arc<AnimatorDef>,
    /// One per clip of the animator.
    #[dependency]
    pub clips: Vec<Handle<MgeClip>>,
}

#[derive(TypePath, Default)]
pub struct MgeAnimatorLoader;

/// Folder the clips of an animator are looked up in.
///
/// Everything a project imports sits in `assets/`, the folder above it is the world.
fn clip_root(animator: &AssetPath<'_>) -> AssetPath<'static> {
    let world = animator
        .path()
        .ancestors()
        .skip(1)
        .find(|dir| dir.file_name().is_some_and(|name| name == "assets"))
        .and_then(|dir| dir.parent());
    match world {
        Some(world) => AssetPath::from_path_buf(world.to_path_buf())
            .with_source(animator.source().clone_owned()),
        None => world_root(animator),
    }
}

impl AssetLoader for MgeAnimatorLoader {
    type Asset = MgeAnimatorAsset;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<MgeAnimatorAsset, MgeLoadError> {
        let def: AnimatorDef = read_document(reader).await?;
        let root = clip_root(ctx.path());
        let clips = def
            .clips
            .iter()
            .map(|clip| ctx.load(resolve(&root, &clip.path)))
            .collect();
        Ok(MgeAnimatorAsset {
            def: Arc::new(def),
            clips,
        })
    }

    fn extensions(&self) -> &[&str] {
        &["animator.ron", "animator.bin"]
    }
}

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MgeAnimSystems {
    /// Finds the bones and moves the clocks of the animators.
    Advance,
    /// Writes the pose to the bones.
    Pose,
    /// Runs after the pose is written, for systems that correct it.
    Ik,
}

/// Triggered on an animator when a state that does not loop reaches its end.
#[derive(EntityEvent, Debug, Clone)]
pub struct AnimFinished {
    pub entity: Entity,
    pub state: String,
}

/// Triggered on an animator when it enters a state, by a transition or by [`MgeAnimator::play`].
#[derive(EntityEvent, Debug, Clone)]
pub struct AnimStateEntered {
    pub entity: Entity,
    pub state: String,
}

/// Triggered on an animator when a clip that plays passes one of its events.
///
/// ```ignore
/// app.add_observer(|event: On<AnimEvent>| {
///     if event.name == "footstep" { /* play a sound */ }
/// });
/// ```
#[derive(EntityEvent, Debug, Clone)]
pub struct AnimEvent {
    pub entity: Entity,
    /// Name the event was given in the editor.
    pub name: String,
    pub value: EventValue,
    /// State the clip plays in.
    pub state: String,
    /// How much the clip counts right now, below 1 while states blend.
    pub weight: f32,
}

/// How far the clips that play carried the model this frame, in the space of the animator.
///
/// With [`MgeAnimator::apply_root_motion`] the animator moves by this on its own.
/// Turn that off to move a character controller by it instead.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct RootMotion {
    pub translation: Vec3,
    pub rotation: Quat,
}

impl Default for RootMotion {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }
    }
}

/// Animates the model on this entity or below it.
///
/// ```ignore
/// // an animator made in the editor: states, transitions and blends
/// commands.entity(hero).insert(MgeAnimator::new(server.load("assets/anims/hero.animator.ron")));
/// animator.set_float("speed", velocity.length());
/// animator.trigger("jump");
///
/// // or just a few clips to switch between
/// commands.entity(hero).insert(MgeAnimator::from_clips([
///     ("idle", server.load("assets/anims/idle.anim.ron")),
///     ("run", server.load("assets/anims/run.anim.ron")),
/// ]));
/// // later, every frame if you like
/// animator.play("run");
/// ```
///
/// What is asked for before the animator has loaded is done as soon as it has.
#[derive(Component, Debug, Clone)]
#[require(BonesPending, RootMotion)]
pub struct MgeAnimator {
    /// Scales the speed of everything that plays, negative plays backwards.
    pub speed: f32,
    pub paused: bool,
    /// Moves this entity by the [`RootMotion`] of clips that have any.
    pub apply_root_motion: bool,
    asset: Option<Handle<MgeAnimatorAsset>>,
    def: Option<Arc<AnimatorDef>>,
    clips: Vec<Handle<MgeClip>>,
    machine: Option<Machine>,
    /// Asked for while there was no machine yet.
    orders: Vec<Order>,
    /// States entered by a call, to tell about.
    entered: Vec<usize>,
    seek: Option<f32>,
    time: f32,
    duration: f32,
    /// Counts the animators this one had, what is kept per animator goes by it.
    revision: u32,
    /// Name that was asked for last without being there, to complain once.
    unknown: Option<String>,
}

#[derive(Debug, Clone)]
enum Order {
    Play {
        state: String,
        fade: f32,
        restart: bool,
    },
    Param(String, ParamValue),
    LayerWeight(String, f32),
}

impl MgeAnimator {
    /// Runs an animator made in the editor.
    pub fn new(animator: Handle<MgeAnimatorAsset>) -> Self {
        Self {
            asset: Some(animator),
            ..Self::empty()
        }
    }

    /// Plays one clip.
    pub fn from_clip(clip: Handle<MgeClip>) -> Self {
        Self::from_clips([("clip", clip)])
    }

    /// Clips to switch between by name, the first one plays.
    pub fn from_clips(
        clips: impl IntoIterator<Item = (impl Into<String>, Handle<MgeClip>)>,
    ) -> Self {
        let (names, clips): (Vec<NamedRef>, Vec<_>) = clips
            .into_iter()
            .map(|(name, clip)| {
                let named = NamedRef {
                    name: name.into(),
                    path: AssetRef::new(""),
                };
                (named, clip)
            })
            .unzip();
        let def = AnimatorDef::of_clips(names);
        Self {
            machine: Some(Machine::new(&def)),
            def: Some(Arc::new(def)),
            clips,
            ..Self::empty()
        }
    }

    fn empty() -> Self {
        Self {
            speed: 1.0,
            paused: false,
            apply_root_motion: true,
            asset: None,
            def: None,
            clips: Vec::new(),
            machine: None,
            orders: Vec::new(),
            entered: Vec::new(),
            seek: None,
            time: 0.0,
            duration: 0.0,
            revision: 0,
            unknown: None,
        }
    }

    /// Blends into a state. Does nothing when it already plays, so this can be called every frame.
    pub fn play(&mut self, state: &str) -> &mut Self {
        self.play_with(state, DEFAULT_FADE)
    }

    /// Like [`Self::play`] with a blend of `fade` seconds, 0 switches at once.
    pub fn play_with(&mut self, state: &str, fade: f32) -> &mut Self {
        self.order(Order::Play {
            state: state.to_owned(),
            fade,
            restart: false,
        })
    }

    /// Starts a state from its beginning, also when it already plays.
    pub fn replay(&mut self, state: &str) -> &mut Self {
        self.order(Order::Play {
            state: state.to_owned(),
            fade: DEFAULT_FADE,
            restart: true,
        })
    }

    /// Jumps to a time of the state that plays, in seconds.
    pub fn seek(&mut self, time: f32) -> &mut Self {
        self.time = time;
        self.seek = Some(time);
        self
    }

    pub fn set_float(&mut self, name: &str, value: f32) -> &mut Self {
        self.order(Order::Param(name.to_owned(), ParamValue::Float(value)))
    }

    pub fn set_int(&mut self, name: &str, value: i32) -> &mut Self {
        self.order(Order::Param(name.to_owned(), ParamValue::Int(value)))
    }

    pub fn set_bool(&mut self, name: &str, value: bool) -> &mut Self {
        self.order(Order::Param(name.to_owned(), ParamValue::Bool(value)))
    }

    /// Sets a trigger, the transition that takes it uses it up.
    pub fn trigger(&mut self, name: &str) -> &mut Self {
        self.order(Order::Param(name.to_owned(), ParamValue::Trigger(true)))
    }

    /// A float or int parameter as it is now, zero when there is none of that name.
    pub fn float(&self, name: &str) -> f32 {
        match (&self.def, &self.machine) {
            (Some(def), Some(machine)) => machine.float(def, name),
            _ => 0.0,
        }
    }

    /// How much a layer above the first one shows, 0 to 1.
    pub fn set_layer_weight(&mut self, layer: &str, weight: f32) -> &mut Self {
        self.order(Order::LayerWeight(layer.to_owned(), weight))
    }

    /// Name of the state that plays, on the first layer.
    pub fn state(&self) -> &str {
        self.state_on(0)
    }

    /// Name of the state a layer is in.
    pub fn state_on(&self, layer: usize) -> &str {
        let state = self
            .machine
            .as_ref()
            .and_then(|machine| machine.layers.get(layer)?.current);
        let layer = self.def.as_ref().and_then(|def| def.layers.get(layer));
        match (layer, state) {
            (Some(layer), Some(state)) => layer
                .states
                .get(state.state)
                .map_or("", |state| state.name.as_str()),
            _ => "",
        }
    }

    pub fn is_in(&self, state: &str) -> bool {
        self.state() == state
    }

    /// Seconds into the state that plays.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// How far the state that plays is, 0 to 1.
    pub fn progress(&self) -> f32 {
        if self.duration > 0.0 {
            (self.time / self.duration).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Whether a state that does not loop reached its end.
    pub fn finished(&self) -> bool {
        self.machine
            .as_ref()
            .and_then(|machine| machine.layers.first()?.current)
            .is_some_and(|current| current.finished)
    }

    /// Names of the states of the first layer.
    pub fn states(&self) -> impl Iterator<Item = &str> {
        self.def
            .iter()
            .flat_map(|def| def.layers.first())
            .flat_map(|layer| layer.states.iter().map(|state| state.name.as_str()))
    }

    fn order(&mut self, order: Order) -> &mut Self {
        if self.machine.is_some() {
            self.obey(order);
        } else {
            self.orders.push(order);
        }
        self
    }

    fn complain(&mut self, what: &str, name: &str) {
        if self.unknown.as_deref() != Some(name) {
            warn!("animator has no {what} named {name:?}");
            self.unknown = Some(name.to_owned());
        }
    }

    fn obey(&mut self, order: Order) {
        let (Some(def), Some(machine)) = (self.def.clone(), self.machine.as_mut()) else {
            return;
        };
        match order {
            Order::Play {
                state,
                fade,
                restart,
            } => {
                let Some(index) = def.layers.first().and_then(|layer| layer.state(&state)) else {
                    return self.complain("state", &state);
                };
                let current = machine.layers[0].current.map(|current| current.state);
                if restart || current != Some(index) {
                    machine.go(0, index, fade, 0.0);
                    self.entered.push(index);
                    self.seek = None;
                    self.time = 0.0;
                    self.duration = 0.0;
                }
            }
            Order::Param(name, value) => {
                let Some(index) = def.param(&name) else {
                    return self.complain("parameter", &name);
                };
                if !machine.set(index, value) && self.unknown.as_deref() != Some(&name) {
                    warn!("animator parameter {name:?} is of another kind");
                    self.unknown = Some(name);
                }
            }
            Order::LayerWeight(name, weight) => {
                match def.layers.iter().position(|layer| layer.name == name) {
                    Some(index) => machine.layers[index].weight = weight,
                    None => self.complain("layer", &name),
                }
            }
        }
    }

    /// Takes over an animator that has loaded or changed.
    fn adopt(&mut self, asset: &MgeAnimatorAsset) {
        let machine = match (&self.def, &self.machine) {
            (Some(old_def), Some(old)) => Machine::renewed(&asset.def, old_def, old),
            _ => Machine::new(&asset.def),
        };
        self.machine = Some(machine);
        self.def = Some(asset.def.clone());
        self.clips.clone_from(&asset.clips);
        self.revision += 1;
        for order in std::mem::take(&mut self.orders) {
            self.obey(order);
        }
    }
}

/// The bones of an animator have to be looked up.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct BonesPending;

/// The bones an [`MgeAnimator`] found below itself.
#[derive(Component, Debug, Default)]
pub struct MgeSkeleton {
    entities: Vec<Entity>,
    names: Vec<String>,
    /// Bone above each bone.
    parents: Vec<Option<usize>>,
    rest: Vec<BoneTransform>,
    /// Bones a clip moved once, they are written from then on.
    moved: Vec<bool>,
    clips: HashMap<AssetId<MgeClip>, ClipBinding>,
    /// Per layer the bones it may move, none for all of them.
    masks: Vec<Option<Vec<bool>>>,
    /// Revision of the animator the masks were made for.
    masked: Option<u32>,
}

impl MgeSkeleton {
    /// Entity of a bone, to attach things to it.
    pub fn bone(&self, name: &str) -> Option<Entity> {
        let index = self.names.iter().position(|bone| bone == name)?;
        Some(self.entities[index])
    }

    pub fn bones(&self) -> impl Iterator<Item = (&str, Entity)> {
        self.names
            .iter()
            .map(String::as_str)
            .zip(self.entities.iter().copied())
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.init_asset::<MgeClip>()
        .init_asset_loader::<MgeClipLoader>()
        .init_asset::<MgeAnimatorAsset>()
        .init_asset_loader::<MgeAnimatorLoader>()
        .configure_sets(
            PostUpdate,
            (
                MgeAnimSystems::Advance,
                MgeAnimSystems::Pose,
                MgeAnimSystems::Ik,
            )
                .chain()
                .before(TransformSystems::Propagate),
        )
        .add_observer(rebind)
        .add_systems(
            PostUpdate,
            (
                (forget_changed, bind, advance)
                    .chain()
                    .in_set(MgeAnimSystems::Advance),
                pose.in_set(MgeAnimSystems::Pose),
            ),
        );
}

/// A model that arrives below an animator brings new bones.
fn rebind(
    ready: On<WorldInstanceReady>,
    animators: Query<(), With<MgeAnimator>>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    let above = parents.iter_ancestors(ready.entity);
    for entity in std::iter::once(ready.entity).chain(above) {
        if animators.contains(entity) {
            commands.entity(entity).try_insert(BonesPending);
        }
    }
}

fn bind(
    pending: Query<(Entity, Option<&MgeSkeleton>), (With<MgeAnimator>, With<BonesPending>)>,
    children: Query<&Children>,
    named: Query<(&Name, &Transform)>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    for (entity, old) in &pending {
        let mut skeleton = MgeSkeleton::default();
        let mut found: HashMap<Entity, usize> = HashMap::default();
        for bone in children.iter_descendants(entity) {
            let Ok((name, transform)) = named.get(bone) else {
                continue;
            };
            // a bone that is animated already is not at rest
            let known = old.and_then(|old| {
                let index = old.entities.iter().position(|&known| known == bone)?;
                Some((old.rest[index], old.moved[index]))
            });
            let at_rest = BoneTransform {
                translation: transform.translation,
                rotation: transform.rotation,
                scale: transform.scale,
            };
            let (rest, moved) = known.unwrap_or((at_rest, false));
            // bones come top down, the one above is known already
            let above = parents
                .iter_ancestors(bone)
                .take_while(|above| *above != entity)
                .find_map(|above| found.get(&above).copied());
            found.insert(bone, skeleton.entities.len());
            skeleton.entities.push(bone);
            skeleton.names.push(name.as_str().to_owned());
            skeleton.parents.push(above);
            skeleton.rest.push(rest);
            skeleton.moved.push(moved);
        }
        // the model is not there yet
        if skeleton.entities.is_empty() {
            continue;
        }
        commands
            .entity(entity)
            .try_insert(skeleton)
            .try_remove::<BonesPending>();
    }
}

/// A clip that was saved again may have other tracks.
fn forget_changed(
    mut changes: MessageReader<AssetEvent<MgeClip>>,
    mut skeletons: Query<&mut MgeSkeleton>,
) {
    for change in changes.read() {
        if let AssetEvent::Modified { id } | AssetEvent::Removed { id } = change {
            for mut skeleton in &mut skeletons {
                if skeleton.clips.contains_key(id) {
                    skeleton.clips.remove(id);
                }
            }
        }
    }
}

/// What the machine has to know about each clip, one that has not loaded yet stands still.
fn infos(handles: &[Handle<MgeClip>], clips: &Assets<MgeClip>, out: &mut Vec<ClipInfo>) {
    out.clear();
    out.extend(handles.iter().map(|handle| match clips.get(handle) {
        Some(clip) => ClipInfo {
            duration: clip.def.duration,
            looping: clip.def.looping,
        },
        None => ClipInfo {
            duration: 0.0,
            looping: true,
        },
    }));
}

fn state_name(def: &AnimatorDef, layer: usize, state: usize) -> String {
    def.layers
        .get(layer)
        .and_then(|layer| layer.states.get(state))
        .map(|state| state.name.clone())
        .unwrap_or_default()
}

fn advance(
    time: Res<Time>,
    clips: Res<Assets<MgeClip>>,
    assets: Res<Assets<MgeAnimatorAsset>>,
    mut animators: Query<(
        Entity,
        &mut MgeAnimator,
        &mut RootMotion,
        Option<&MgeSkeleton>,
        Option<&mut Transform>,
    )>,
    places: Query<&GlobalTransform>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
    mut known: Local<Vec<ClipInfo>>,
    mut step: Local<Step>,
) {
    let delta = time.delta_secs();
    for (entity, mut animator, mut motion, skeleton, transform) in &mut animators {
        motion.set_if_neq(RootMotion::default());
        // an animator made in the editor arrives late and may be saved again
        if let Some(asset) = animator.asset.as_ref().and_then(|asset| assets.get(asset))
            && !animator
                .def
                .as_ref()
                .is_some_and(|def| Arc::ptr_eq(def, &asset.def))
        {
            animator.adopt(asset);
        }
        let Some(def) = animator.def.clone() else {
            continue;
        };
        // one that stands still is left alone, so its pose is not worked out again
        let still = animator.paused || delta == 0.0 || animator.speed == 0.0;
        let settled = animator.machine.is_some() && animator.duration > 0.0;
        if still
            && settled
            && animator.seek.is_none()
            && animator.entered.is_empty()
            && !animator.is_changed()
        {
            continue;
        }
        let animator = animator.into_inner();
        infos(&animator.clips, &clips, &mut known);
        let Some(machine) = animator.machine.as_mut() else {
            continue;
        };

        if let Some(seek) = animator.seek
            && let Some((duration, _)) = machine.state_timing(&def, &known, 0)
            && duration > 0.0
        {
            machine.set_phase(0, seek / duration);
            animator.seek = None;
        }
        for state in animator.entered.drain(..) {
            commands.trigger(AnimStateEntered {
                entity,
                state: state_name(&def, 0, state),
            });
        }

        if !animator.paused && delta != 0.0 && animator.speed != 0.0 {
            step.clear();
            machine.advance(&def, &known, delta * animator.speed, &mut step);

            let mut moved = RootMotion::default();
            let mut carries = false;
            for ran in &step.ran {
                let layer_weight = match ran.layer {
                    0 => 1.0,
                    layer => machine.layers[layer].weight.clamp(0.0, 1.0),
                };
                let weight = ran.weight * layer_weight;
                let Some(clip) = animator
                    .clips
                    .get(ran.clip as usize)
                    .and_then(|handle| clips.get(handle))
                else {
                    continue;
                };
                if weight > 0.0 {
                    for event in events_in(&clip.def, ran.span) {
                        commands.trigger(AnimEvent {
                            entity,
                            name: event.name.clone(),
                            value: event.value.clone(),
                            state: state_name(&def, ran.layer, ran.state),
                            weight,
                        });
                    }
                }
                // only the first layer carries the model
                if ran.layer == 0
                    && let Some(skeleton) = skeleton
                    && let Some(part) =
                        carried(&clip.def, ran.span, entity, skeleton, &places, &parents)
                {
                    carries = true;
                    moved.translation += part.translation * ran.weight;
                    moved.rotation = (moved.rotation
                        * Quat::IDENTITY.slerp(part.rotation, ran.weight))
                    .normalize();
                }
            }
            if carries {
                *motion = moved;
                if animator.apply_root_motion
                    && let Some(mut transform) = transform
                {
                    let (turned, scale) = (transform.rotation, transform.scale);
                    transform.translation += turned * (moved.translation * scale);
                    transform.rotation = (turned * moved.rotation).normalize();
                }
            }
            for (layer, state) in step.finished.drain(..) {
                commands.trigger(AnimFinished {
                    entity,
                    state: state_name(&def, layer, state),
                });
            }
            for (layer, state) in step.entered.drain(..) {
                commands.trigger(AnimStateEntered {
                    entity,
                    state: state_name(&def, layer, state),
                });
            }
        }

        // where the first layer is, for whoever asks
        if animator.seek.is_none()
            && let Some((duration, loops)) = machine.state_timing(&def, &known, 0)
            && let Some(current) = machine.layers.first().and_then(|layer| layer.current)
        {
            let part = match loops {
                true => current.phase.rem_euclid(1.0),
                false => current.phase.clamp(0.0, 1.0),
            };
            animator.duration = duration;
            animator.time = part * duration;
        }
    }
}

/// The root motion of a clip over a span, brought from the space of the bone to the animator.
fn carried(
    clip: &AnimClipDef,
    span: Span,
    animator: Entity,
    skeleton: &MgeSkeleton,
    places: &Query<&GlobalTransform>,
    parents: &Query<&ChildOf>,
) -> Option<RootMotion> {
    let track = root_track(clip)?;
    let bone = skeleton
        .names
        .iter()
        .position(|name| *name == clip.root_motion.bone)?;
    let (moved, turned) = root_delta(clip, track, skeleton.rest[bone], span);
    // what the bone hangs on may be scaled and turned against the animator
    let between = parents
        .get(skeleton.entities[bone])
        .ok()
        .and_then(|parent| {
            Some((
                places.get(parent.parent()).ok()?,
                places.get(animator).ok()?,
            ))
        })
        .map(|(parent, animator)| animator.affine().inverse() * parent.affine())
        .filter(|between| between.is_finite() && between.matrix3.determinant().abs() > 1e-9)
        .unwrap_or(Affine3A::IDENTITY);
    let moved = between * Affine3A::from_rotation_translation(turned, moved) * between.inverse();
    let (_, rotation, translation) = moved.to_scale_rotation_translation();
    Some(RootMotion {
        translation,
        rotation,
    })
}

#[derive(Default)]
struct Scratch {
    infos: Vec<ClipInfo>,
    layers: PoseScratch,
    pose: Vec<BoneTransform>,
}

fn pose(
    clips: Res<Assets<MgeClip>>,
    mut animators: Query<(Ref<MgeAnimator>, &mut MgeSkeleton)>,
    mut transforms: Query<&mut Transform>,
    mut scratch: Local<Scratch>,
) {
    let scratch = &mut *scratch;
    for (animator, mut skeleton) in &mut animators {
        let (Some(def), Some(machine)) = (&animator.def, &animator.machine) else {
            continue;
        };
        // what is kept here is no change of the skeleton, the bones found anew are
        let mut fresh = animator.is_changed() || skeleton.is_changed();
        let skeleton = skeleton.bypass_change_detection();
        if skeleton.masked != Some(animator.revision) {
            skeleton.masks = layer_masks(def, &skeleton.names, &skeleton.parents);
            skeleton.masked = Some(animator.revision);
        }
        // the bones of clips that arrived
        for handle in &animator.clips {
            let id = handle.id();
            if skeleton.clips.contains_key(&id) {
                continue;
            }
            let Some(clip) = clips.get(id) else { continue };
            let binding = ClipBinding::new(&clip.def, &skeleton.names);
            for bone in binding.bones.iter().flatten() {
                skeleton.moved[*bone] = true;
            }
            skeleton.clips.insert(id, binding);
            fresh = true;
        }
        // an animator that did not move since has its bones where they belong
        if !fresh {
            continue;
        }
        infos(&animator.clips, &clips, &mut scratch.infos);
        let bound = &skeleton.clips;
        let clip = |index: u32| {
            let handle = animator.clips.get(index as usize)?;
            Some((&clips.get(handle)?.def, bound.get(&handle.id())?))
        };
        pose_layers(
            def,
            machine,
            &scratch.infos,
            &clip,
            &skeleton.rest,
            &skeleton.masks,
            &mut scratch.layers,
            &mut scratch.pose,
        );

        for (index, bone) in scratch.pose.iter().enumerate() {
            if !skeleton.moved[index] {
                continue;
            }
            if let Ok(mut transform) = transforms.get_mut(skeleton.entities[index]) {
                transform.set_if_neq(Transform {
                    translation: bone.translation,
                    rotation: bone.rotation,
                    scale: bone.scale,
                });
            }
        }
    }
}
