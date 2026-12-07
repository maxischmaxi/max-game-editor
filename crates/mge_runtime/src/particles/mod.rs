//! Particle effects: simulated on the cpu, one mesh per emitter, drawn as
//! quads that face the camera.

pub mod material;
pub mod mesh;
pub mod sim;

use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    camera::{
        primitives::Aabb,
        visibility::{NoAutoAabb, VisibilitySystems},
    },
    ecs::system::SystemParam,
    light::{NotShadowCaster, NotShadowReceiver},
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use mge_format::{EffectBlend, EffectDef, EffectSpace};

use crate::ActiveWorld;
use crate::assets::{MgeLoadError, MgeWorld, read_document};
use crate::paths::{resolve, world_root};
use material::{Dot, ParticleMaterial};
use mesh::Buffers;
use sim::{EmitterState, Origin};

/// Idle one shots kept per effect, more are despawned.
const POOL: usize = 32;
/// Up to this many particles an emitter with alpha blending is sorted.
const SORTED: usize = 512;

/// A particle effect with the textures of its emitters.
#[derive(Asset, TypePath)]
pub struct MgeEffect {
    pub def: EffectDef,
    /// One per emitter.
    pub textures: Vec<Option<Handle<Image>>>,
}

#[derive(TypePath, Default)]
pub struct MgeEffectLoader;

impl AssetLoader for MgeEffectLoader {
    type Asset = MgeEffect;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<MgeEffect, MgeLoadError> {
        let def: EffectDef = read_document(reader).await?;
        let root = world_root(ctx.path());
        let textures = (def.emitters.iter())
            .map(|emitter| {
                (emitter.texture.as_ref()).map(|texture| ctx.load(resolve(&root, texture)))
            })
            .collect();
        Ok(MgeEffect { def, textures })
    }

    fn extensions(&self) -> &[&str] {
        &["vfx.ron", "vfx.bin"]
    }
}

/// Plays a particle effect where the entity is.
#[derive(Component, Clone, Debug)]
#[require(Transform, Visibility, EffectState)]
pub struct ParticleEffect {
    pub handle: Handle<MgeEffect>,
    pub scale: f32,
    /// Off emits nothing, what flies finishes.
    pub playing: bool,
    pub tint: Color,
    /// How fast its time runs, 1 is as authored.
    pub speed: f32,
    restart: bool,
}

impl ParticleEffect {
    pub fn new(handle: Handle<MgeEffect>) -> Self {
        Self {
            handle,
            scale: 1.0,
            playing: true,
            tint: Color::WHITE,
            speed: 1.0,
            restart: false,
        }
    }

    /// Plays it from the start.
    pub fn restart(&mut self) {
        self.playing = true;
        self.restart = true;
    }

    /// Emits nothing more, the particles there finish.
    pub fn stop(&mut self) {
        self.playing = false;
    }
}

/// On an effect while it emits or has particles.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct EffectAlive;

/// An effect that does not loop emitted its last particle and it is gone.
#[derive(EntityEvent, Debug, Clone, PartialEq)]
pub struct EffectFinished {
    pub entity: Entity,
}

/// How many particles there may be. Past the limit nothing new is emitted.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct ParticleBudget {
    pub max_particles: usize,
    /// Share of the particles that is emitted, 0 to 1.
    pub quality: f32,
}

impl Default for ParticleBudget {
    fn default() -> Self {
        Self {
            max_particles: 10_000,
            quality: 1.0,
        }
    }
}

/// Holds every effect still while it is on, an editor wants that.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParticlesPaused(pub bool);

/// How many particles there were in the last frame.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParticleCount(pub usize);

struct Running {
    state: EmitterState,
    drawn: Entity,
    mesh: Option<Handle<Mesh>>,
}

/// The particles of an effect.
#[derive(Component, Default)]
pub struct EffectState {
    emitters: Vec<Running>,
    effect: Option<AssetId<MgeEffect>>,
}

impl EffectState {
    pub fn particles(&self) -> usize {
        (self.emitters.iter())
            .map(|running| running.state.particles.len())
            .sum()
    }

    /// The simulation of each emitter.
    pub fn emitters(&self) -> impl Iterator<Item = &EmitterState> {
        self.emitters.iter().map(|running| &running.state)
    }
}

/// The entity that draws one emitter. It has no parent: particles in world
/// space stay where they were emitted.
#[derive(Component)]
pub struct ParticleMesh;

/// A one shot that goes back into the pool when it finished.
#[derive(Component)]
struct Pooled(String);

#[derive(Resource, Default)]
struct Pool {
    handles: HashMap<String, Handle<MgeEffect>>,
    world: Option<AssetId<MgeWorld>>,
    idle: HashMap<String, Vec<Entity>>,
    unknown: HashSet<String>,
}

/// Starts effects that are not placed in a map.
#[derive(SystemParam)]
pub struct Effects<'w, 's> {
    commands: Commands<'w, 's>,
    pool: ResMut<'w, Pool>,
    server: Res<'w, AssetServer>,
    budget: Res<'w, ParticleBudget>,
    count: Res<'w, ParticleCount>,
}

impl Effects<'_, '_> {
    /// Plays the effect once at a place. See [`Effects::spawn_with`].
    pub fn spawn(&mut self, effect: &str, at: Vec3) -> Entity {
        self.spawn_with(effect, Transform::from_translation(at), 1.0, Color::WHITE)
    }

    /// Plays an effect of the world by its name, or by its path. Entities of
    /// finished effects are used again. Gives [`Entity::PLACEHOLDER`] when
    /// there is no such effect or already too many particles.
    pub fn spawn_with(
        &mut self,
        effect: &str,
        transform: Transform,
        scale: f32,
        tint: Color,
    ) -> Entity {
        let handle = match self.pool.handles.get(effect) {
            Some(handle) => handle.clone(),
            None if effect.contains(".vfx.") => {
                let handle: Handle<MgeEffect> = self.server.load(effect.to_owned());
                (self.pool.handles).insert(effect.to_owned(), handle.clone());
                handle
            }
            None => {
                if self.pool.unknown.insert(effect.to_owned()) {
                    warn!("the world has no effect \"{effect}\"");
                }
                return Entity::PLACEHOLDER;
            }
        };
        if self.count.0 >= self.budget.max_particles {
            return Entity::PLACEHOLDER;
        }
        let mut particles = ParticleEffect::new(handle);
        particles.scale = scale;
        particles.tint = tint;
        particles.restart = true;
        let bundle = (particles, transform, Visibility::Inherited);
        while let Some(idle) = self.pool.idle.get_mut(effect).and_then(Vec::pop) {
            if let Ok(mut entity) = self.commands.get_entity(idle) {
                entity.insert(bundle);
                return idle;
            }
        }
        (self.commands)
            .spawn((bundle, Pooled(effect.to_owned())))
            .id()
    }
}

/// Loads the effects the world lists, so they can be started by name.
fn collect(
    active: Option<Res<ActiveWorld>>,
    worlds: Res<Assets<MgeWorld>>,
    mut changes: MessageReader<AssetEvent<MgeWorld>>,
    mut pool: ResMut<Pool>,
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
    if pool.world == Some(id) && !changed {
        return;
    }
    let Some(world) = worlds.get(id) else {
        return;
    };
    pool.world = Some(id);
    pool.unknown.clear();
    let old = std::mem::take(&mut pool.handles);
    let root = world_root(active.0.path().unwrap_or(&world.root));
    for document in &world.def.documents {
        if document.path.document_kind() != Some("vfx") {
            continue;
        }
        let path = resolve(&root, &document.path);
        // a handle that is kept does not reload its effect
        let handle = match old.get(&document.name) {
            Some(handle) if handle.path() == Some(&path) => handle.clone(),
            _ => server.load(path),
        };
        pool.handles.insert(document.name.clone(), handle);
    }
}

/// The systems that move and draw the particles, in `PostUpdate`.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParticleSystems;

#[derive(SystemParam)]
struct Drawing<'w, 's> {
    commands: Commands<'w, 's>,
    meshes: Option<ResMut<'w, Assets<Mesh>>>,
    materials: Option<ResMut<'w, Assets<ParticleMaterial>>>,
    dot: Option<Res<'w, Dot>>,
    #[allow(clippy::type_complexity)]
    drawn: Query<
        'w,
        's,
        (
            &'static mut Transform,
            &'static mut GlobalTransform,
            &'static mut Aabb,
            &'static mut Visibility,
            &'static ViewVisibility,
        ),
        (With<ParticleMesh>, Without<ParticleEffect>),
    >,
    #[allow(clippy::type_complexity)]
    cameras: Query<
        'w,
        's,
        (&'static GlobalTransform, &'static Camera),
        (
            With<Camera3d>,
            Without<ParticleMesh>,
            Without<ParticleEffect>,
        ),
    >,
}

impl Drawing<'_, '_> {
    /// One drawing entity per emitter, with the material the emitter asks for.
    fn fit(&mut self, state: &mut EffectState, effect: &MgeEffect) {
        let wanted = effect.def.emitters.len();
        for running in state.emitters.drain(wanted.min(state.emitters.len())..) {
            self.commands.entity(running.drawn).try_despawn();
        }
        while state.emitters.len() < wanted {
            let mesh = (self.meshes.as_mut()).map(|meshes| meshes.add(mesh::empty()));
            let mut drawn = self.commands.spawn((
                ParticleMesh,
                Transform::default(),
                Visibility::Hidden,
                Aabb::default(),
                NoAutoAabb,
                NotShadowCaster,
                NotShadowReceiver,
            ));
            if let Some(mesh) = &mesh {
                drawn.insert(Mesh3d(mesh.clone()));
            }
            // every emitter draws other random numbers
            let seed = (drawn.id().to_bits() as u32) ^ 0x9e37_79b9;
            state.emitters.push(Running {
                state: EmitterState::new(seed.wrapping_mul(state.emitters.len() as u32 + 1)),
                drawn: drawn.id(),
                mesh,
            });
        }
        let (Some(materials), Some(dot)) = (self.materials.as_mut(), self.dot.as_ref()) else {
            return;
        };
        for (index, running) in state.emitters.iter().enumerate() {
            let def = &effect.def.emitters[index];
            let texture = effect.textures.get(index).cloned().flatten();
            let material = materials.add(ParticleMaterial::new(
                texture.unwrap_or_else(|| dot.0.clone()),
                def.blend == EffectBlend::Additive,
            ));
            (self.commands.entity(running.drawn)).insert(MeshMaterial3d(material));
        }
    }
}

/// Moves the particles of every effect and writes them into their meshes.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn simulate(
    time: Res<Time>,
    paused: Res<ParticlesPaused>,
    budget: Res<ParticleBudget>,
    mut count: ResMut<ParticleCount>,
    effects: Res<Assets<MgeEffect>>,
    mut changes: MessageReader<AssetEvent<MgeEffect>>,
    mut pool: ResMut<Pool>,
    mut emitters: Query<(
        Entity,
        &mut ParticleEffect,
        &mut EffectState,
        &GlobalTransform,
        Option<&InheritedVisibility>,
        Option<&Pooled>,
        Has<EffectAlive>,
    )>,
    mut drawing: Drawing,
    mut order: Local<Vec<u32>>,
    mut depths: Local<Vec<f32>>,
) {
    let changed: HashSet<AssetId<MgeEffect>> = (changes.read())
        .filter_map(|change| match change {
            AssetEvent::Modified { id } | AssetEvent::LoadedWithDependencies { id } => Some(*id),
            _ => None,
        })
        .collect();
    let dt = if paused.0 { 0.0 } else { time.delta_secs() };
    let camera = (drawing.cameras.iter())
        .find(|(_, camera)| camera.is_active)
        .map(|(transform, _)| (transform.translation(), transform.forward().as_vec3()));
    let mut total = 0;
    for (entity, mut particles, mut state, transform, visible, pooled, alive) in &mut emitters {
        let id = particles.handle.id();
        let Some(effect) = effects.get(id) else {
            continue;
        };
        let state = &mut *state;
        if state.effect != Some(id)
            || changed.contains(&id)
            || state.emitters.len() != effect.def.emitters.len()
        {
            state.effect = Some(id);
            drawing.fit(state, effect);
        }
        if visible.is_some_and(|visible| !visible.get()) {
            // hidden effects stand still
            for running in &state.emitters {
                if let Ok((.., mut shown, _)) = drawing.drawn.get_mut(running.drawn) {
                    shown.set_if_neq(Visibility::Hidden);
                }
            }
            continue;
        }
        if particles.restart {
            particles.bypass_change_detection().restart = false;
            for running in &mut state.emitters {
                running.state.restart();
            }
        }
        let (scale, rotation, translation) = transform.to_scale_rotation_translation();
        let tint = particles.tint.to_linear().to_f32_array();
        let mut done = true;
        for (index, running) in state.emitters.iter_mut().enumerate() {
            let def = &effect.def.emitters[index];
            let world = def.space == EffectSpace::World;
            let mut drawn = drawing.drawn.get_mut(running.drawn).ok();
            running.state.stopped = !particles.playing;

            // a looping emitter nobody saw only lets its time pass
            let unseen = camera.is_some()
                && def.looping
                && !running.state.particles.is_empty()
                // a mesh shown only now was not looked at yet
                && (drawn.as_ref())
                    .is_some_and(|drawn| *drawn.3 == Visibility::Inherited && !drawn.4.get());
            if unseen {
                running.state.time += dt.min(sim::MAX_STEP);
                total += running.state.particles.len();
                done = false;
                if let Some((place, global, ..)) = &mut drawn {
                    // where it is now, or it would never be seen again
                    place.translation = translation;
                    if !world {
                        (place.rotation, place.scale) = (rotation, scale);
                    }
                    **global = GlobalTransform::from(**place);
                }
                continue;
            }

            let origin = Origin {
                translation,
                rotation,
                scale: particles.scale * if world { scale.max_element() } else { 1.0 },
            };
            let rate = if total >= budget.max_particles {
                0.0
            } else {
                budget.quality.clamp(0.0, 1.0)
            };
            let dt = dt * particles.speed.max(0.0);
            running.state.step(def, &origin, dt, rate);
            total += running.state.particles.len();
            done &= running.state.done(def);

            let Some((mut place, mut global, mut aabb, mut shown, _)) = drawn else {
                continue;
            };
            let Some((min, max)) = mesh::bounds(def, &running.state.particles) else {
                shown.set_if_neq(Visibility::Hidden);
                continue;
            };
            shown.set_if_neq(Visibility::Inherited);
            // the mesh sits in the middle of its particles: what is drawn
            // over what is decided by where the entity is
            let offset = if world { (min + max) / 2.0 } else { Vec3::ZERO };
            *place = if world {
                Transform::from_translation(offset)
            } else {
                Transform {
                    translation,
                    rotation,
                    scale,
                }
            };
            *global = GlobalTransform::from(*place);
            *aabb = Aabb::from_min_max(min - offset, max - offset);

            let sorted = match camera {
                Some((eye, forward))
                    if def.blend == EffectBlend::Alpha
                        && running.state.particles.len() <= SORTED =>
                {
                    depths.clear();
                    depths.extend(running.state.particles.iter().map(|particle| {
                        let at = if world {
                            particle.position
                        } else {
                            global.transform_point(particle.position)
                        };
                        (at - eye).dot(forward)
                    }));
                    order.clear();
                    order.extend(0..depths.len() as u32);
                    // the farthest first
                    order.sort_unstable_by(|a, b| {
                        depths[*b as usize].total_cmp(&depths[*a as usize])
                    });
                    true
                }
                _ => false,
            };
            let mesh = (running.mesh.as_ref())
                .zip(drawing.meshes.as_mut())
                .and_then(|(handle, meshes)| meshes.get_mut(handle));
            if let Some(mut mesh) = mesh {
                let mut buffers = Buffers::take(&mut mesh);
                buffers.fill(
                    def,
                    &running.state.particles,
                    sorted.then_some(order.as_slice()),
                    offset,
                    tint,
                );
                buffers.give(&mut mesh);
            }
        }

        if !done {
            if !alive {
                drawing.commands.entity(entity).insert(EffectAlive);
            }
        } else if alive {
            let mut commands = drawing.commands.entity(entity);
            commands.remove::<EffectAlive>();
            commands.trigger(|entity| EffectFinished { entity });
            if let Some(Pooled(name)) = pooled {
                let idle = pool.idle.entry(name.clone()).or_default();
                if idle.len() < POOL {
                    idle.push(entity);
                    commands.insert(Visibility::Hidden);
                } else {
                    commands.despawn();
                }
            }
        }
    }
    count.0 = total;
}

/// The drawing entities have no parent, they go with their effect.
fn clean_up(removed: On<Remove<EffectState>>, states: Query<&EffectState>, mut commands: Commands) {
    let Ok(state) = states.get(removed.entity) else {
        return;
    };
    for running in &state.emitters {
        commands.entity(running.drawn).try_despawn();
    }
}

/// Fewer particles on weaker graphics settings.
fn quality(
    settings: Option<Res<crate::graphics::GraphicsSettings>>,
    mut budget: ResMut<ParticleBudget>,
) {
    if let Some(settings) = settings
        && settings.is_changed()
    {
        budget.quality = settings.effects.particles.clamp(0.0, 1.0);
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.init_asset::<MgeEffect>()
        .init_asset_loader::<MgeEffectLoader>()
        .init_resource::<ParticleBudget>()
        .init_resource::<ParticleCount>()
        .init_resource::<ParticlesPaused>()
        .init_resource::<Pool>()
        .add_observer(clean_up)
        .add_systems(PreUpdate, (collect, quality))
        .add_systems(
            PostUpdate,
            simulate
                .in_set(ParticleSystems)
                .after(TransformSystems::Propagate)
                .before(VisibilitySystems::CalculateBounds)
                .before(VisibilitySystems::VisibilityPropagate),
        );
}
