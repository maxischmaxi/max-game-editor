use std::borrow::Cow;

use bevy::asset::{LoadState, RecursiveDependencyLoadState, UntypedAssetId};
use bevy::ecs::reflect::{AppTypeRegistry, ReflectCommandExt};
use bevy::ecs::system::SystemParam;
use bevy::light::NotShadowCaster;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::world_serialization::WorldAssetRoot;
use mge_format::{
    ColliderShape, ComponentDef, EntityDef, EntityId, LightDef, LightKind, MeshShape,
    OverridePatch, PrefabDef, PrefabInstanceDef, PrefabOverride, TransformDef,
};

use crate::anim::MgeAnimator;
use crate::assets::{Deps, MgeMap, MgeMaterial, MgePrefab, MgeWorld, color_of};
use crate::components::*;
use crate::dof::MgeDepthOfField;
use crate::game::{GameComponents, MgeIndex};
use crate::ik::MgeRig;
use crate::lod::ModelLod;
use crate::sky::{MapSky, MapSkyShader, SkyChild};
use crate::stream::StreamAnchor;
use crate::terrain::{MgeTerrain, TerrainTileEntity};
use crate::{ActiveWorld, MgeSettings};

/// Prefabs nested deeper than this are treated as a cycle.
const MAX_PREFAB_DEPTH: u8 = 16;

/// Shared meshes of primitive shapes, keyed by their exact parameters.
#[derive(Resource, Default)]
pub struct MeshCache {
    meshes: HashMap<MeshKey, Handle<Mesh>>,
    default_material: Option<Handle<StandardMaterial>>,
}

#[derive(PartialEq, Eq, Hash, Clone, Copy)]
enum MeshKey {
    Cuboid([u32; 3]),
    Sphere(u32),
    Capsule(u32, u32),
    Cylinder(u32, u32),
    Plane([u32; 2]),
}

#[derive(SystemParam)]
pub(crate) struct Spawner<'w, 's> {
    commands: Commands<'w, 's>,
    server: Res<'w, AssetServer>,
    prefabs: Res<'w, Assets<MgePrefab>>,
    materials: Res<'w, Assets<MgeMaterial>>,
    meshes: ResMut<'w, Assets<Mesh>>,
    standard_materials: ResMut<'w, Assets<StandardMaterial>>,
    cache: ResMut<'w, MeshCache>,
    game: Res<'w, GameComponents>,
    registry: Res<'w, AppTypeRegistry>,
    /// Components that were warned about already.
    unknown: Local<'s, HashSet<String>>,
}

enum Readiness {
    Waiting,
    Ready,
    Failed,
}

impl Spawner<'_, '_> {
    /// A document is spawned once it and everything it references is loaded.
    /// Broken references do not block it, they are skipped with a warning.
    fn readiness(&self, id: impl Into<UntypedAssetId>) -> Readiness {
        let id = id.into();
        match self.server.get_load_state(id) {
            Some(LoadState::Loaded) => {}
            Some(LoadState::Failed(error)) => {
                error!("failed to load document: {error}");
                return Readiness::Failed;
            }
            // assets added by hand have no load state
            None => return Readiness::Ready,
            _ => return Readiness::Waiting,
        }
        match self.server.recursive_dependency_load_state(id) {
            RecursiveDependencyLoadState::Loaded => Readiness::Ready,
            RecursiveDependencyLoadState::Failed(error) => {
                warn!("document has a broken reference: {error}");
                Readiness::Ready
            }
            _ => Readiness::Waiting,
        }
    }

    /// Documents built by hand are not tracked by the asset server, so their
    /// references have to be checked one by one.
    fn deps_ready(&self, deps: &Deps) -> bool {
        deps.ids().all(|id| {
            self.server.is_loaded_with_dependencies(id)
                // added by hand, like the unsaved tiles of the editor
                || self.server.get_load_state(id).is_none()
                || matches!(self.server.get_load_state(id), Some(LoadState::Failed(_)))
                || matches!(
                    self.server.recursive_dependency_load_state(id),
                    RecursiveDependencyLoadState::Failed(_)
                )
        })
    }

    fn spawn_entities(&mut self, parent: Entity, entities: &[EntityDef], deps: &Deps, depth: u8) {
        self.spawn_beside(parent, entities, deps, depth, HashMap::new());
    }

    /// Spawns entities next to the ones of the document that are `known` already.
    fn spawn_beside(
        &mut self,
        parent: Entity,
        entities: &[EntityDef],
        deps: &Deps,
        depth: u8,
        known: HashMap<EntityId, Entity>,
    ) -> HashMap<EntityId, Entity> {
        let ids = self.reserve(entities, known, None);
        for def in entities {
            self.spawn_one(parent, def, deps, depth, &ids);
        }
        self.commands.entity(parent).insert(MgeIndex(ids.clone()));
        ids
    }

    /// An entity for every one of the document, so they can refer to each other
    /// before they are filled. Under `root` they go with it if it is despawned.
    fn reserve(
        &mut self,
        entities: &[EntityDef],
        known: HashMap<EntityId, Entity>,
        root: Option<Entity>,
    ) -> HashMap<EntityId, Entity> {
        let mut ids = known;
        for def in entities {
            let entity = match root {
                Some(root) => self.commands.spawn((
                    Transform::default(),
                    Visibility::default(),
                    ChildOf(root),
                )),
                None => self.commands.spawn_empty(),
            };
            ids.insert(def.id, entity.id());
        }
        ids
    }

    fn spawn_one(
        &mut self,
        parent: Entity,
        def: &EntityDef,
        deps: &Deps,
        depth: u8,
        ids: &HashMap<EntityId, Entity>,
    ) {
        {
            let entity = ids[&def.id];
            let parent = def
                .parent
                .and_then(|parent| ids.get(&parent).copied())
                .unwrap_or(parent);
            self.commands.entity(entity).insert((
                Name::new(def.name.clone()),
                transform_of(&def.transform),
                Visibility::default(),
                MgeEntity { id: def.id },
                ChildOf(parent),
            ));
            if !def.tags.is_empty() {
                self.commands.entity(entity).insert(Tags(def.tags.clone()));
            }
            if !def.properties.is_empty() {
                self.commands
                    .entity(entity)
                    .insert(Properties(def.properties.clone()));
            }
            // a character brings its own body and capsule
            let walks = (def.components.iter())
                .any(|component| matches!(component, ComponentDef::CharacterController(_)));
            let own = |component: &&ComponentDef| {
                matches!(
                    component,
                    ComponentDef::Collider(_) | ComponentDef::RigidBody(_)
                )
            };
            if walks && def.components.iter().any(|component| own(&component)) {
                warn!(
                    "\"{}\" has a character controller, its rigid body and colliders are ignored",
                    def.name
                );
            }
            // colliders go first, the physics bridges look at them when the body is added
            let colliders: Vec<_> = def
                .components
                .iter()
                .filter_map(|component| match component {
                    ComponentDef::Collider(collider) if !walks => Some(collider.clone()),
                    _ => None,
                })
                .collect();
            if !colliders.is_empty() {
                let meshes: HashMap<_, _> = colliders
                    .iter()
                    .filter_map(|collider| match &collider.shape {
                        ColliderShape::ConvexHull { mesh: Some(source) }
                        | ColliderShape::Trimesh { mesh: Some(source) } => deps
                            .meshes
                            .get(&(source.clone(), 0, 0))
                            .map(|handle| (source.clone(), handle.clone())),
                        _ => None,
                    })
                    .collect();
                let assets: HashMap<_, _> = colliders
                    .iter()
                    .filter_map(|collider| match &collider.shape {
                        ColliderShape::Baked { asset } => deps
                            .colliders
                            .get(asset)
                            .map(|handle| (asset.clone(), handle.clone())),
                        _ => None,
                    })
                    .collect();
                let mut commands = self.commands.entity(entity);
                if !meshes.is_empty() {
                    commands.insert(ColliderMeshes(meshes));
                }
                if !assets.is_empty() {
                    commands.insert(ColliderAssets(assets));
                }
                commands.insert(MgeColliders(colliders));
            }
            for component in &def.components {
                if walks && own(&component) {
                    continue;
                }
                self.insert_component(entity, component, deps, depth, ids);
            }
            // what the editor set up for the skeleton goes with the animator
            let rig = def.components.iter().find_map(|component| match component {
                ComponentDef::Model(model) => deps.rigs.get(&model.source),
                _ => None,
            });
            if let Some(rig) = rig {
                self.commands.entity(entity).insert(MgeRig(rig.clone()));
            }
        }
    }

    fn insert_component(
        &mut self,
        entity: Entity,
        component: &ComponentDef,
        deps: &Deps,
        depth: u8,
        ids: &HashMap<EntityId, Entity>,
    ) {
        match component {
            ComponentDef::Model(model) => {
                if let Some(scene) = deps.scenes.get(&(model.source.clone(), model.scene)) {
                    self.commands
                        .entity(entity)
                        .insert(WorldAssetRoot(scene.clone()));
                }
            }
            ComponentDef::Mesh(mesh) => {
                let Some(handle) = self.mesh(&mesh.shape, deps) else {
                    return;
                };
                let (standard, custom) = mesh
                    .material
                    .as_ref()
                    .and_then(|material| deps.materials.get(material))
                    .and_then(|material| self.materials.get(material))
                    .map(|material| (Some(material.standard.clone()), material.custom.clone()))
                    .unwrap_or_default();
                let standard = standard.unwrap_or_else(|| self.default_material());
                let mut commands = self.commands.entity(entity);
                commands.insert(Mesh3d(handle));
                match custom {
                    Some(custom) => commands.insert(MeshMaterial3d(custom)),
                    None => commands.insert(MeshMaterial3d(standard)),
                };
                if !mesh.cast_shadows {
                    commands.insert(NotShadowCaster);
                }
            }
            ComponentDef::Light(light) => {
                insert_light(&mut self.commands.entity(entity), light);
            }
            ComponentDef::Camera(camera) => {
                let looks = crate::water::WantsDepthPrepass;
                self.commands
                    .entity(entity)
                    .insert((MgeCamera(*camera), looks));
            }
            ComponentDef::DepthOfField(dof) => {
                self.commands.entity(entity).insert(MgeDepthOfField(*dof));
            }
            ComponentDef::Marker(marker) => {
                self.commands.entity(entity).insert(Marker::from(marker));
            }
            ComponentDef::Interactable(interactable) => {
                self.commands
                    .entity(entity)
                    .insert(crate::interact::Interactable::from(interactable));
            }
            ComponentDef::Trigger(trigger) => {
                self.commands
                    .entity(entity)
                    .insert(crate::trigger::Trigger::from(trigger));
            }
            ComponentDef::AudioSource(source) => {
                let sound = (source.sound.as_ref()).and_then(|sound| deps.sounds.get(sound));
                self.commands
                    .entity(entity)
                    .insert(crate::audio::AudioSource::new(source, sound.cloned()));
            }
            ComponentDef::AudioListener => {
                self.commands
                    .entity(entity)
                    .insert(crate::audio::AudioListener);
            }
            ComponentDef::ParticleEmitter(emitter) => {
                let handle = (emitter.effect.as_ref()).and_then(|effect| deps.effects.get(effect));
                if let Some(handle) = handle {
                    let mut effect = crate::particles::ParticleEffect::new(handle.clone());
                    effect.scale = emitter.scale;
                    effect.playing = emitter.autoplay;
                    self.commands.entity(entity).insert(effect);
                }
            }
            ComponentDef::RigidBody(body) => {
                self.commands.entity(entity).insert(MgeRigidBody(*body));
            }
            ComponentDef::CharacterController(def) => {
                self.commands
                    .entity(entity)
                    .insert(crate::controller::CharacterController::new(*def));
            }
            ComponentDef::Perception(def) => {
                (self.commands.entity(entity))
                    .insert(crate::perception::Perception::new(def.clone()));
            }
            ComponentDef::NavAgent(def) => {
                self.commands
                    .entity(entity)
                    .insert(crate::nav::NavAgent::new(*def));
            }
            ComponentDef::NavObstacle(def) => {
                self.commands
                    .entity(entity)
                    .insert(crate::nav::NavObstacle::new(*def));
            }
            ComponentDef::ReverbZone(def) => {
                self.commands
                    .entity(entity)
                    .insert(crate::audio::ReverbZone::new(*def));
            }
            // only the bake reads these
            ComponentDef::NavModifier(_) => {}
            ComponentDef::Path(def) => {
                self.commands
                    .entity(entity)
                    .insert(crate::spline::Path::new(def.clone()));
            }
            ComponentDef::Water(def) => {
                let map = (def.look.normal_map.as_ref()).and_then(|map| deps.normals.get(map));
                let water = crate::water::Water::new(def.clone(), map.cloned());
                self.commands.entity(entity).insert(water);
            }
            ComponentDef::Decal(def) => {
                let image = def.image.as_ref().and_then(|image| deps.decals.get(image));
                let decal = crate::decal::Decal::new(def.clone(), image.cloned());
                self.commands.entity(entity).insert(decal);
            }
            ComponentDef::ReflectionProbe(def) => {
                let probe = crate::probe::ReflectionProbe::new(def.clone());
                self.commands.entity(entity).insert(probe);
            }
            ComponentDef::FogVolume(def) => {
                self.commands
                    .entity(entity)
                    .insert(crate::fog::MgeFogVolume::new(*def));
            }
            ComponentDef::LightVolume(def) => {
                let stored = def.baked.as_ref().and_then(|baked| deps.lights.get(baked));
                let volume =
                    crate::volume::LightVolume::new(def.clone()).with_stored(stored.cloned());
                self.commands.entity(entity).insert(volume);
            }
            ComponentDef::PathFollower(def) => {
                match def.path.and_then(|path| ids.get(&path).copied()) {
                    Some(path) => {
                        let follower = crate::spline::PathFollower::new(path, *def);
                        self.commands.entity(entity).insert(follower);
                    }
                    None => warn!("a path follower has no path to follow"),
                }
            }
            ComponentDef::Vehicle(def) => {
                let visuals = (def.wheels.iter())
                    .map(|wheel| wheel.visual.and_then(|visual| ids.get(&visual).copied()))
                    .collect();
                let vehicle = crate::vehicle::Vehicle::new(def.clone()).with_visuals(visuals);
                self.commands.entity(entity).insert(vehicle);
            }
            ComponentDef::Ragdoll(def) => {
                self.commands
                    .entity(entity)
                    .insert(crate::ragdoll::Ragdoll::new(*def));
            }
            ComponentDef::Joint(def) => {
                let mut joint = crate::joint::Joint::new(*def);
                if let Some(other) = def.other.and_then(|other| ids.get(&other).copied()) {
                    joint = joint.with_other(other);
                }
                self.commands.entity(entity).insert(joint);
            }
            ComponentDef::FollowCamera(def) => {
                let mut camera = crate::follow::FollowCamera::new(*def);
                camera.target = def.target.and_then(|target| ids.get(&target).copied());
                self.commands.entity(entity).insert(camera);
            }
            ComponentDef::Follow2d(def) => {
                let mut camera = crate::follow2d::Follow2d::new(*def);
                camera.target = def.target.and_then(|target| ids.get(&target).copied());
                self.commands.entity(entity).insert(camera);
            }
            ComponentDef::PrefabInstance(instance) => {
                self.commands
                    .entity(entity)
                    .insert(PrefabInstance(instance.prefab.clone()));
                self.spawn_instance(entity, instance, deps, depth);
            }
            // collected per entity by the caller
            ComponentDef::Collider(_) => {}
            ComponentDef::Sprite(sprite) => {
                use crate::sprite_anim::{SheetSprite, SpriteSheet, anchor_of, image_mode};

                let mut shown = Sprite {
                    color: color_of(sprite.color),
                    custom_size: sprite.size,
                    flip_x: sprite.flip_x,
                    flip_y: sprite.flip_y,
                    ..default()
                };
                let anchor = anchor_of(sprite.anchor.unwrap_or(Vec2::splat(0.5)));
                if let Some(sheet) = &sprite.sheet {
                    let Some(sheet) = deps.sheets.get(sheet) else {
                        warn!("sprite sheet {:?} is missing", sheet.as_str());
                        return;
                    };
                    // the frame is cut out once the sheet is there
                    let sheet = SpriteSheet(sheet.clone());
                    let frame = SheetSprite::new(sprite);
                    self.commands
                        .entity(entity)
                        .insert((shown, anchor, sheet, frame));
                    return;
                }
                let Some(image) = deps.images.get(&sprite.image) else {
                    warn!("sprite image {:?} is missing", sprite.image.as_str());
                    return;
                };
                shown.image = image.clone();
                shown.image_mode = image_mode(sprite.draw, [0; 4]);
                self.commands.entity(entity).insert((shown, anchor));
            }
            ComponentDef::SpriteAnimator(def) => {
                let animator = crate::sprite_anim::SpriteAnimator::new(def);
                self.commands.entity(entity).insert(animator);
            }
            ComponentDef::TilemapLayer(layer) => {
                let Some(tileset) = deps.images.get(&layer.tileset) else {
                    warn!("tileset {:?} is missing", layer.tileset.as_str());
                    return;
                };
                self.commands.entity(entity).insert(MgeTilemapLayer {
                    def: layer.clone(),
                    tileset: tileset.clone(),
                });
            }
            ComponentDef::Lod(lod) => {
                if let Some(handle) = deps.lods.get(&lod.asset) {
                    self.commands
                        .entity(entity)
                        .insert(ModelLod(handle.clone()));
                }
            }
            ComponentDef::Animator(animator) => {
                if let Some(handle) = deps.animators.get(&animator.asset) {
                    self.commands
                        .entity(entity)
                        .insert(MgeAnimator::new(handle.clone()));
                }
            }
            ComponentDef::Behavior(def) => {
                if let Some(handle) = deps.behaviors.get(&def.asset) {
                    let mut behavior = crate::behavior::MgeBehavior::new(handle.clone());
                    for (key, value) in &def.values {
                        if let Some(value) = crate::behavior::start_value(value, ids) {
                            behavior.set(key, value);
                        }
                    }
                    self.commands.entity(entity).insert(behavior);
                }
            }
            ComponentDef::Game(game) => {
                let Some(type_id) = self.game.get(&game.name) else {
                    if self.unknown.insert(game.name.clone()) {
                        warn!(
                            "map uses the component {} the game does not register",
                            game.name
                        );
                    }
                    return;
                };
                let registry = self.registry.read();
                if let Some(value) = crate::game::instance(type_id, &game.fields, &registry, ids) {
                    self.commands
                        .entity(entity)
                        .insert_reflect(value.into_partial_reflect());
                }
            }
        }
    }

    fn spawn_instance(
        &mut self,
        entity: Entity,
        instance: &PrefabInstanceDef,
        deps: &Deps,
        depth: u8,
    ) {
        if depth >= MAX_PREFAB_DEPTH {
            error!(
                "prefab {:?} is nested too deep, is it recursive?",
                instance.prefab
            );
            return;
        }
        let Some(handle) = deps.prefabs.get(&instance.prefab) else {
            return;
        };
        // the handle clone keeps the borrow of the asset collection short
        let prefabs = Res::clone(&self.prefabs);
        let Some(prefab) = prefabs.get(handle) else {
            warn!("prefab {:?} is not loaded", instance.prefab);
            return;
        };
        let Some((entities, own)) = resolve_prefab(&prefabs, prefab) else {
            warn!("the bases of prefab {:?} are not loaded", instance.prefab);
            return;
        };
        let entities = apply_overrides(&entities, &instance.overrides);
        // overrides may reference assets only the instantiating document knows
        let merged;
        let deps = if instance.overrides.is_empty() {
            &*own
        } else {
            merged = merge_deps(&own, deps);
            &merged
        };
        self.spawn_entities(entity, &entities, deps, depth + 1);
    }

    fn mesh(&mut self, shape: &MeshShape, deps: &Deps) -> Option<Handle<Mesh>> {
        let (key, mesh): (MeshKey, fn(&MeshShape) -> Mesh) = match *shape {
            MeshShape::Asset {
                ref source,
                mesh,
                primitive,
            } => return deps.meshes.get(&(source.clone(), mesh, primitive)).cloned(),
            MeshShape::Cuboid { size } => (
                MeshKey::Cuboid(size.to_array().map(f32::to_bits)),
                build_mesh,
            ),
            MeshShape::Sphere { radius } => (MeshKey::Sphere(radius.to_bits()), build_mesh),
            MeshShape::Capsule { radius, height } => (
                MeshKey::Capsule(radius.to_bits(), height.to_bits()),
                build_mesh,
            ),
            MeshShape::Cylinder { radius, height } => (
                MeshKey::Cylinder(radius.to_bits(), height.to_bits()),
                build_mesh,
            ),
            MeshShape::Plane { size } => (
                MeshKey::Plane(size.to_array().map(f32::to_bits)),
                build_mesh,
            ),
        };
        let meshes = &mut self.meshes;
        Some(
            self.cache
                .meshes
                .entry(key)
                .or_insert_with(|| meshes.add(mesh(shape)))
                .clone(),
        )
    }

    fn default_material(&mut self) -> Handle<StandardMaterial> {
        let materials = &mut self.standard_materials;
        self.cache
            .default_material
            .get_or_insert_with(|| materials.add(StandardMaterial::default()))
            .clone()
    }
}

/// The mesh of a shape that is built, shapes taken from a file have none.
pub fn shape_mesh(shape: &MeshShape) -> Option<Mesh> {
    (!matches!(shape, MeshShape::Asset { .. })).then(|| build_mesh(shape))
}

fn build_mesh(shape: &MeshShape) -> Mesh {
    let mut mesh: Mesh = match *shape {
        MeshShape::Cuboid { size } => Cuboid::from_size(size).into(),
        MeshShape::Sphere { radius } => Sphere::new(radius).into(),
        // height is the full height including both caps
        MeshShape::Capsule { radius, height } => {
            Capsule3d::new(radius, (height - 2.0 * radius).max(0.0)).into()
        }
        MeshShape::Cylinder { radius, height } => Cylinder::new(radius, height).into(),
        MeshShape::Plane { size } => Plane3d::default().mesh().size(size.x, size.y).into(),
        MeshShape::Asset { .. } => unreachable!("asset meshes are loaded, not built"),
    };
    // normal maps need tangents
    if let Err(error) = mesh.generate_tangents() {
        warn!("no tangents for a {shape:?}: {error}");
    }
    mesh
}

fn insert_light(commands: &mut EntityCommands, light: &LightDef) {
    let color = color_of(light.color);
    // the definition decides anew whether the light wants shadows
    commands.remove::<crate::render::ShadowsOverBudget>();
    match light.kind {
        LightKind::Directional { illuminance } => commands.insert(DirectionalLight {
            color,
            illuminance,
            shadow_maps_enabled: light.shadows,
            ..default()
        }),
        LightKind::Point { intensity, range } => commands.insert(PointLight {
            color,
            intensity,
            range,
            shadow_maps_enabled: light.shadows,
            ..default()
        }),
        LightKind::Spot {
            intensity,
            range,
            inner_angle,
            outer_angle,
        } => commands.insert(SpotLight {
            color,
            intensity,
            range,
            inner_angle,
            outer_angle,
            shadow_maps_enabled: light.shadows,
            ..default()
        }),
    };
}

/// Brings a spawned entity in line with its definition without spawning it again.
///
/// Covers name, transform, tags, properties, lights of the same kind, cameras,
/// depth of field, rigid bodies, markers, character controllers, follow cameras and the values of
/// colliders. Anything that loads assets or
/// spawns children needs a respawn, physics bridges do not follow either.
pub fn patch_entity(commands: &mut EntityCommands, def: &EntityDef) {
    commands.insert((Name::new(def.name.clone()), transform_of(&def.transform)));
    if def.tags.is_empty() {
        commands.remove::<Tags>();
    } else {
        commands.insert(Tags(def.tags.clone()));
    }
    if def.properties.is_empty() {
        commands.remove::<Properties>();
    } else {
        commands.insert(Properties(def.properties.clone()));
    }
    let mut colliders = Vec::new();
    for component in &def.components {
        match component {
            ComponentDef::Light(light) => insert_light(commands, light),
            ComponentDef::Camera(camera) => {
                commands.insert(MgeCamera(*camera));
            }
            ComponentDef::DepthOfField(dof) => {
                commands.insert(MgeDepthOfField(*dof));
            }
            ComponentDef::RigidBody(body) => {
                commands.insert(MgeRigidBody(*body));
            }
            ComponentDef::Marker(marker) => {
                commands.insert(Marker::from(marker));
            }
            ComponentDef::Interactable(interactable) => {
                commands.insert(crate::interact::Interactable::from(interactable));
            }
            ComponentDef::Collider(collider) => colliders.push(collider.clone()),
            ComponentDef::CharacterController(def) => {
                commands.insert(crate::controller::CharacterController::new(*def));
            }
            ComponentDef::NavAgent(def) => {
                let def = *def;
                // where it is going stays
                commands.queue(move |mut entity: EntityWorldMut| {
                    match entity.get_mut::<crate::nav::NavAgent>() {
                        Some(mut agent) => {
                            agent.speed = def.speed;
                            agent.stop_distance = def.stop_distance;
                            agent.separation = def.separation;
                            agent.avoidance = def.avoidance;
                        }
                        None => {
                            entity.insert(crate::nav::NavAgent::new(def));
                        }
                    }
                });
            }
            ComponentDef::NavObstacle(def) => {
                commands.insert(crate::nav::NavObstacle::new(*def));
            }
            ComponentDef::ReverbZone(def) => {
                commands.insert(crate::audio::ReverbZone::new(*def));
            }
            ComponentDef::Ragdoll(def) => {
                let def = *def;
                // what the game switched stays switched
                commands.queue(move |mut entity: EntityWorldMut| {
                    match entity.get_mut::<crate::ragdoll::Ragdoll>() {
                        Some(mut ragdoll) => ragdoll.def = def,
                        None => {
                            entity.insert(crate::ragdoll::Ragdoll::new(def));
                        }
                    }
                });
            }
            ComponentDef::Vehicle(def) => {
                let def = def.clone();
                // the wheels stay the ones that are shown
                commands.queue(move |mut entity: EntityWorldMut| {
                    let same = (entity.get::<crate::vehicle::Vehicle>())
                        .is_some_and(|vehicle| vehicle.def.wheels == def.wheels);
                    match entity.get_mut::<crate::vehicle::Vehicle>() {
                        Some(mut vehicle) if same => vehicle.def = def,
                        _ => {
                            entity.insert(crate::vehicle::Vehicle::new(def));
                        }
                    }
                });
            }
            // joined anew, from the pose the bodies have now
            ComponentDef::Joint(def) => {
                commands.insert(crate::joint::Joint::new(*def));
            }
            ComponentDef::Perception(def) => {
                let def = def.clone();
                // what it knows of stays
                commands.queue(move |mut entity: EntityWorldMut| match entity
                    .get_mut::<crate::perception::Perception>(
                ) {
                    Some(mut perception) => perception.def = def,
                    None => {
                        entity.insert(crate::perception::Perception::new(def));
                    }
                });
            }
            ComponentDef::NavModifier(_) => {}
            ComponentDef::Path(def) => {
                commands.insert(crate::spline::Path::new(def.clone()));
            }
            ComponentDef::Water(def) => {
                let def = def.clone();
                // another normal map needs a respawn, it has to be loaded
                commands.queue(move |mut entity: EntityWorldMut| {
                    match entity.get_mut::<crate::water::Water>() {
                        Some(mut water) => water.def = def,
                        None => {
                            entity.insert(crate::water::Water::new(def, None));
                        }
                    }
                });
            }
            ComponentDef::Decal(def) => {
                let def = def.clone();
                // another image needs a respawn, it has to be loaded
                commands.queue(move |mut entity: EntityWorldMut| {
                    match entity.get_mut::<crate::decal::Decal>() {
                        Some(mut decal) => decal.def = def,
                        None => {
                            entity.insert(crate::decal::Decal::new(def, None));
                        }
                    }
                });
            }
            ComponentDef::ReflectionProbe(def) => {
                let def = def.clone();
                // the picture is taken anew where it no longer fits
                commands.queue(move |mut entity: EntityWorldMut| match entity
                    .get_mut::<crate::probe::ReflectionProbe>(
                ) {
                    Some(mut probe) => probe.def = def,
                    None => {
                        entity.insert(crate::probe::ReflectionProbe::new(def));
                    }
                });
            }
            ComponentDef::FogVolume(def) => {
                let def = *def;
                commands.queue(move |mut entity: EntityWorldMut| {
                    match entity.get_mut::<crate::fog::MgeFogVolume>() {
                        Some(mut volume) => volume.def = def,
                        None => {
                            entity.insert(crate::fog::MgeFogVolume::new(def));
                        }
                    }
                });
            }
            ComponentDef::LightVolume(def) => {
                let def = def.clone();
                // the light is taken in anew where it no longer fits
                commands.queue(move |mut entity: EntityWorldMut| match entity
                    .get_mut::<crate::volume::LightVolume>(
                ) {
                    Some(mut volume) => volume.def = def,
                    None => {
                        entity.insert(crate::volume::LightVolume::new(def));
                    }
                });
            }
            ComponentDef::PathFollower(def) => {
                let def = *def;
                // where it is on its path stays, as does the path
                commands.queue(move |mut entity: EntityWorldMut| {
                    if let Some(mut follower) = entity.get_mut::<crate::spline::PathFollower>() {
                        follower.set(def);
                    }
                });
            }
            ComponentDef::FollowCamera(def) => {
                let def = *def;
                // where the player looked stays
                commands.queue(move |mut entity: EntityWorldMut| match entity
                    .get_mut::<crate::follow::FollowCamera>(
                ) {
                    Some(mut camera) => camera.def = def,
                    None => {
                        entity.insert(crate::follow::FollowCamera::new(def));
                    }
                });
            }
            ComponentDef::Follow2d(def) => {
                let def = *def;
                commands.queue(move |mut entity: EntityWorldMut| {
                    match entity.get_mut::<crate::follow2d::Follow2d>() {
                        Some(mut camera) => camera.def = def,
                        None => {
                            entity.insert(crate::follow2d::Follow2d::new(def));
                        }
                    }
                });
            }
            _ => {}
        }
    }
    let walks = (def.components.iter())
        .any(|component| matches!(component, ComponentDef::CharacterController(_)));
    if walks {
        commands.remove::<(MgeColliders, MgeRigidBody)>();
    } else if !colliders.is_empty() {
        commands.insert(MgeColliders(colliders));
    }
}

pub(crate) fn transform_of(def: &TransformDef) -> Transform {
    Transform {
        translation: def.translation,
        rotation: def.rotation,
        scale: def.scale,
    }
}

/// Entities of a prefab with the overrides of one instance applied.
pub fn with_overrides<'a>(
    entities: &'a [EntityDef],
    instance: &PrefabInstanceDef,
) -> Cow<'a, [EntityDef]> {
    apply_overrides(entities, &instance.overrides)
}

/// Entities with `overrides` applied. An override with a path is handed on to
/// the instance its path starts at, after the overrides that instance has itself.
pub fn apply_overrides<'a>(
    entities: &'a [EntityDef],
    overrides: &[PrefabOverride],
) -> Cow<'a, [EntityDef]> {
    if overrides.is_empty() {
        return Cow::Borrowed(entities);
    }
    let mut entities = entities.to_vec();
    let mut removed = Vec::new();
    for patch in overrides {
        if let Some((&head, rest)) = patch.path.split_first() {
            let instance = (entities.iter_mut())
                .find(|entity| entity.id == head)
                .and_then(|entity| {
                    (entity.components.iter_mut()).find_map(|component| match component {
                        ComponentDef::PrefabInstance(instance) => Some(instance),
                        _ => None,
                    })
                });
            if let Some(instance) = instance {
                instance.overrides.push(PrefabOverride {
                    path: rest.to_vec(),
                    target: patch.target,
                    patch: patch.patch.clone(),
                });
            }
            continue;
        }
        if let OverridePatch::Added(entity) = &patch.patch {
            if !entities.iter().any(|own| own.id == patch.target) {
                let mut entity = EntityDef::clone(entity);
                entity.id = patch.target;
                entities.push(entity);
            }
            continue;
        }
        let Some(entity) = entities.iter_mut().find(|entity| entity.id == patch.target) else {
            continue;
        };
        match &patch.patch {
            OverridePatch::Transform(transform) => entity.transform = *transform,
            OverridePatch::Property(key, value) => {
                entity.properties.insert(key.clone(), value.clone());
            }
            // replaces the first component of the same kind
            OverridePatch::Component(component) => {
                let kind = std::mem::discriminant(component);
                // game components share a variant, their name tells them apart
                let same = |own: &ComponentDef| match (own, component) {
                    (ComponentDef::Game(own), ComponentDef::Game(new)) => own.name == new.name,
                    _ => std::mem::discriminant(own) == kind,
                };
                match entity.components.iter_mut().find(|own| same(own)) {
                    Some(own) => *own = component.clone(),
                    None => entity.components.push(component.clone()),
                }
            }
            OverridePatch::Removed => removed.push(patch.target),
            OverridePatch::Added(_) => {}
        }
    }
    if !removed.is_empty() {
        // what was below a removed entity goes with it
        let mut gone: std::collections::HashSet<EntityId> = removed.into_iter().collect();
        loop {
            let more: Vec<EntityId> = (entities.iter())
                .filter(|entity| !gone.contains(&entity.id))
                .filter(|entity| entity.parent.is_some_and(|parent| gone.contains(&parent)))
                .map(|entity| entity.id)
                .collect();
            if more.is_empty() {
                break;
            }
            gone.extend(more);
        }
        entities.retain(|entity| !gone.contains(&entity.id));
    }
    Cow::Owned(entities)
}

/// The entities of a loaded prefab with its bases resolved, and what they need.
/// `None` while a base is not loaded or when bases go round.
pub fn resolve_prefab<'a>(
    prefabs: &'a Assets<MgePrefab>,
    prefab: &'a MgePrefab,
) -> Option<(Cow<'a, [EntityDef]>, Cow<'a, Deps>)> {
    let mut chain = vec![prefab];
    while let Some(base) = &chain[chain.len() - 1].def.base {
        if chain.len() >= MAX_PREFAB_DEPTH as usize {
            error!("prefab base {base:?} is nested too deep, do the bases go round?");
            return None;
        }
        let last = chain[chain.len() - 1];
        let handle = last.deps.prefabs.get(base)?;
        chain.push(prefabs.get(handle)?);
    }
    if chain.len() == 1 {
        return Some((
            Cow::Borrowed(&prefab.def.entities),
            Cow::Borrowed(&prefab.deps),
        ));
    }
    let defs: Vec<&PrefabDef> = chain.iter().map(|link| &link.def).collect();
    let entities = Cow::Owned(variant_entities(&defs).into_owned());
    let deps = (chain.iter().skip(1)).fold(prefab.deps.clone(), |deps, link| {
        merge_deps(&deps, &link.deps)
    });
    Some((entities, Cow::Owned(deps)))
}

/// The entities of a prefab, `chain` holds it and then its bases, the first base last.
/// A variant takes the entities of its base with its overrides, then its own.
pub fn variant_entities<'a>(chain: &[&'a PrefabDef]) -> Cow<'a, [EntityDef]> {
    let Some((first, bases)) = chain.split_first() else {
        return Cow::Borrowed(&[]);
    };
    if bases.is_empty() || first.base.is_none() {
        return Cow::Borrowed(&first.entities);
    }
    let base = variant_entities(bases);
    let mut entities = apply_overrides(&base, &first.overrides).into_owned();
    for own in &first.entities {
        match entities.iter_mut().find(|entity| entity.id == own.id) {
            Some(entity) => *entity = own.clone(),
            None => entities.push(own.clone()),
        }
    }
    Cow::Owned(entities)
}

/// What makes `entities` out of `base`: overrides for what changed in an
/// entity of the base and entities of its own, the inverse of [`variant_entities`].
pub fn variant_diff(
    base: &[EntityDef],
    entities: &[EntityDef],
) -> (Vec<PrefabOverride>, Vec<EntityDef>) {
    let mut overrides = Vec::new();
    let mut own = Vec::new();
    for before in base {
        let Some(after) = entities.iter().find(|entity| entity.id == before.id) else {
            overrides.push(PrefabOverride::new(before.id, OverridePatch::Removed));
            continue;
        };
        if after == before {
            continue;
        }
        let mut patches = Vec::new();
        if after.transform != before.transform {
            patches.push(OverridePatch::Transform(after.transform));
        }
        for (key, value) in &after.properties {
            if before.properties.get(key) != Some(value) {
                patches.push(OverridePatch::Property(key.clone(), value.clone()));
            }
        }
        for component in &after.components {
            if !before.components.contains(component) {
                patches.push(OverridePatch::Component(component.clone()));
            }
        }
        // overrides only change and add, anything else keeps the whole entity
        let mut patched = before.clone();
        let tried: Vec<PrefabOverride> = (patches.iter())
            .map(|patch| PrefabOverride::new(before.id, patch.clone()))
            .collect();
        if let Some(entity) = apply_overrides(std::slice::from_ref(&patched), &tried).first() {
            patched = entity.clone();
        }
        if patched == *after {
            overrides.extend(tried);
        } else {
            own.push(after.clone());
        }
    }
    let known: std::collections::HashSet<EntityId> = base.iter().map(|entity| entity.id).collect();
    own.extend(
        (entities.iter())
            .filter(|entity| !known.contains(&entity.id))
            .cloned(),
    );
    (overrides, own)
}

fn merge_deps(base: &Deps, extra: &Deps) -> Deps {
    fn merge<K: Clone + Eq + std::hash::Hash, V: Clone>(
        base: &HashMap<K, V>,
        extra: &HashMap<K, V>,
    ) -> HashMap<K, V> {
        let mut merged = extra.clone();
        merged.extend(base.iter().map(|(key, value)| (key.clone(), value.clone())));
        merged
    }
    Deps {
        scenes: merge(&base.scenes, &extra.scenes),
        meshes: merge(&base.meshes, &extra.meshes),
        materials: merge(&base.materials, &extra.materials),
        prefabs: merge(&base.prefabs, &extra.prefabs),
        tiles: merge(&base.tiles, &extra.tiles),
        tile_paths: merge(&base.tile_paths, &extra.tile_paths),
        images: merge(&base.images, &extra.images),
        colliders: merge(&base.colliders, &extra.colliders),
        lods: merge(&base.lods, &extra.lods),
        animators: merge(&base.animators, &extra.animators),
        behaviors: merge(&base.behaviors, &extra.behaviors),
        rigs: merge(&base.rigs, &extra.rigs),
        sounds: merge(&base.sounds, &extra.sounds),
        effects: merge(&base.effects, &extra.effects),
        normals: merge(&base.normals, &extra.normals),
        sheets: merge(&base.sheets, &extra.sheets),
        decals: merge(&base.decals, &extra.decals),
        lights: merge(&base.lights, &extra.lights),
    }
}

/// How many entities a frame spawns under a [`MgeSettings::spawn_budget`].
#[derive(Resource)]
pub(crate) struct SpawnPace {
    count: usize,
    /// When the commands of this frame began to be applied.
    started: Option<std::time::Instant>,
}

impl Default for SpawnPace {
    fn default() -> Self {
        Self {
            count: 16,
            started: None,
        }
    }
}

/// Fits the next part to the time the last one took. Runs as the last command
/// of [`spawn_maps`], so only its own work is timed and not the wait for the
/// schedule.
fn pace_spawn(world: &mut World, spawned: usize, own: std::time::Duration) {
    let budget = world.resource::<MgeSettings>().spawn_budget;
    let mut pace = world.resource_mut::<SpawnPace>();
    let (Some(started), Some(budget)) = (pace.started.take(), budget) else {
        return;
    };
    let took = (started.elapsed() + own).as_secs_f64().max(1e-6);
    let fits = (spawned as f64 * budget.as_secs_f64() / took) as usize;
    // one slow entity does not stall the rest, one fast one does not flood a frame
    pace.count = fits.clamp(pace.count / 2, pace.count * 2).max(1);
}

pub(crate) fn spawn_maps(
    mut spawner: Spawner,
    maps: Res<Assets<MgeMap>>,
    settings: Res<MgeSettings>,
    pace: Res<SpawnPace>,
    mut roots: Query<
        (Entity, &MapRoot, Option<&mut MapSpawning>),
        (Without<MgeSpawned>, Without<MgeFailed>),
    >,
) {
    // what is left of this frame's share, all roots draw from it
    let mut left = settings.spawn_budget.map(|_| pace.count);
    let mut spawned = 0;
    let started = std::time::Instant::now();
    if left.is_some() && !roots.is_empty() {
        // ahead of all other commands of this system
        spawner.commands.queue(|world: &mut World| {
            world.resource_mut::<SpawnPace>().started = Some(std::time::Instant::now());
        });
    }
    for (entity, root, spawning) in &mut roots {
        match spawner.readiness(&root.0) {
            Readiness::Waiting => continue,
            Readiness::Failed => {
                spawner.commands.entity(entity).insert(MgeFailed);
                continue;
            }
            Readiness::Ready => {}
        }
        let Some(map) = maps.get(&root.0) else {
            continue;
        };
        if !spawner.deps_ready(&map.deps) {
            continue;
        }
        // scenery that streams comes later, with the cameras
        let entities = match &map.stream {
            Some(plan) => &plan.always,
            None => &map.def.entities,
        };
        if left == Some(0) && !entities.is_empty() {
            // this frame's share is used up
            continue;
        }
        if let Some(mut spawning) = spawning {
            // the rest of a map that began in an earlier frame
            let to = (spawning.done + left.unwrap_or(usize::MAX)).min(entities.len());
            for def in &entities[spawning.done..to] {
                spawner.spawn_one(entity, def, &map.deps, 0, &spawning.ids);
            }
            spawned += to - spawning.done;
            left = left.map(|left| left - (to - spawning.done));
            spawning.done = to;
            if to == entities.len() {
                let ids = std::mem::take(&mut spawning.ids);
                let mut root = spawner.commands.entity(entity);
                root.remove::<MapSpawning>()
                    .insert((MgeIndex(ids), MgeSpawned));
                spawner.commands.trigger(MapReady { entity });
            }
            continue;
        }
        let whole = left.is_none_or(|left| entities.len() <= left);
        if whole {
            spawner.spawn_entities(entity, entities, &map.deps, 0);
            left = left.map(|left| left - entities.len());
            spawned += entities.len();
        } else {
            let count = left.unwrap_or(0);
            let ids = spawner.reserve(entities, HashMap::new(), Some(entity));
            for def in &entities[..count] {
                spawner.spawn_one(entity, def, &map.deps, 0, &ids);
            }
            left = Some(0);
            spawned += count;
            spawner.commands.entity(entity).insert(MapSpawning {
                done: count,
                total: entities.len(),
                ids,
            });
        }
        match &map.def.terrain {
            Some(terrain) => {
                let terrain = MgeTerrain::new(terrain, &map.deps);
                spawner.commands.entity(entity).insert(terrain);
            }
            None => {
                spawner.commands.entity(entity).remove::<MgeTerrain>();
            }
        }
        let map_settings = &map.def.settings;
        if settings.apply_map_settings {
            spawner
                .commands
                .insert_resource(ClearColor(color_of(map_settings.clear_color)));
            spawner.commands.insert_resource(GlobalAmbientLight {
                color: color_of(map_settings.ambient_color),
                brightness: map_settings.ambient_brightness,
                ..default()
            });
        }
        spawner.commands.entity(entity).remove::<Respawn>();
        spawner.commands.entity(entity).insert(MapInfo {
            kind: map.def.kind,
            settings: *map_settings,
        });
        match map
            .def
            .sky
            .as_ref()
            .filter(|_| map.def.kind == mge_format::MapKind::D3)
        {
            Some(sky) => {
                let mut root = spawner.commands.entity(entity);
                root.insert(MapSky(sky.clone()));
                match &map.sky_shader {
                    Some(shader) => root.insert(shader.clone()),
                    None => root.remove::<MapSkyShader>(),
                };
            }
            None => {
                spawner
                    .commands
                    .entity(entity)
                    .remove::<(MapSky, MapSkyShader)>();
            }
        }
        match &map.nav {
            Some(mesh) => {
                let source = crate::nav::NavSource(mesh.clone());
                spawner.commands.entity(entity).insert(source);
            }
            None => {
                let mut root = spawner.commands.entity(entity);
                root.remove::<(
                    crate::nav::NavSource,
                    crate::nav::NavMesh,
                    crate::nav::NavCuts,
                )>();
            }
        }
        if let Some(sea) = &map.def.sea {
            let normal =
                (sea.look.normal_map.as_ref()).and_then(|normal| map.deps.normals.get(normal));
            let sea = crate::water::Sea::new(sea, normal.cloned());
            let place = Transform::from_xyz(0.0, sea.level, 0.0);
            (spawner.commands).spawn((sea, place, Visibility::default(), ChildOf(entity)));
        }
        if whole {
            spawner.commands.entity(entity).insert(MgeSpawned);
            spawner.commands.trigger(MapReady { entity });
        }
    }
    if settings.spawn_budget.is_some() && spawned > 0 {
        let own = started.elapsed();
        spawner
            .commands
            .queue(move |world: &mut World| pace_spawn(world, spawned, own));
    }
}

/// The entities that have to be spawned again with `wanted`: their children and
/// whatever refers to one of them.
fn respawned(entities: &[EntityDef], wanted: &[EntityId]) -> HashSet<EntityId> {
    let mut found: HashSet<EntityId> = wanted.iter().copied().collect();
    let refers: Vec<(EntityId, Vec<EntityId>)> = entities
        .iter()
        .filter(|def| {
            !def.properties.is_empty()
                || def.components.iter().any(|component| {
                    matches!(
                        component,
                        ComponentDef::Game(_)
                            | ComponentDef::Behavior(_)
                            | ComponentDef::FollowCamera(_)
                            | ComponentDef::Follow2d(_)
                            | ComponentDef::PathFollower(_)
                            | ComponentDef::Joint(_)
                            | ComponentDef::Vehicle(_)
                    )
                })
        })
        .map(|def| {
            let mut targets = Vec::new();
            // the visit may write, so it gets a copy
            def.clone().visit_entities(&mut |id| targets.extend(*id));
            (def.id, targets)
        })
        .filter(|(_, targets)| !targets.is_empty())
        .collect();
    loop {
        let before = found.len();
        for def in entities {
            if def.parent.is_some_and(|parent| found.contains(&parent)) {
                found.insert(def.id);
            }
        }
        for (id, targets) in &refers {
            if targets.iter().any(|target| found.contains(target)) {
                found.insert(*id);
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

/// Squares of scenery a map has spawned.
#[derive(Component, Default)]
pub(crate) struct MapStream(HashMap<IVec2, Vec<Entity>>);

/// Spawns the scenery near the anchors of a map and despawns what is far from all.
pub(crate) fn stream_maps(
    mut spawner: Spawner,
    maps: Res<Assets<MgeMap>>,
    settings: Res<MgeSettings>,
    pace: Res<SpawnPace>,
    mut roots: Query<
        (
            Entity,
            &MapRoot,
            &GlobalTransform,
            &mut MgeIndex,
            Option<&mut MapStream>,
        ),
        With<MgeSpawned>,
    >,
    anchors: Query<&GlobalTransform, With<StreamAnchor>>,
    cameras: Query<&GlobalTransform, (With<Camera>, Without<crate::probe::ProbeCamera>)>,
) {
    let mut left = settings.spawn_budget.map_or(STREAM_SHARE, |_| pace.count);
    for (root, map, place, mut index, stream) in &mut roots {
        let Some(map) = maps.get(&map.0) else {
            continue;
        };
        let Some(plan) = &map.stream else {
            continue;
        };
        let Some(mut stream) = stream else {
            spawner.commands.entity(root).insert(MapStream::default());
            continue;
        };
        let to_map = place.affine().inverse();
        let mut near: Vec<Vec3> = anchors
            .iter()
            .map(|anchor| to_map.transform_point3(anchor.translation()))
            .collect();
        if near.is_empty() {
            near.extend(
                cameras
                    .iter()
                    .map(|camera| to_map.transform_point3(camera.translation())),
            );
        }
        if near.is_empty() {
            continue;
        }
        let near: Vec<Vec2> = near.into_iter().map(|point| plan.flat(point)).collect();
        stream.0.retain(|cell, entities| {
            if plan.distance(*cell, &near) <= plan.def.radius + plan.def.margin {
                return true;
            }
            for &entity in entities.iter() {
                spawner.commands.entity(entity).try_despawn();
            }
            index.0.retain(|_, entity| !entities.contains(entity));
            false
        });
        if left == 0 {
            continue;
        }
        let mut wanted: Vec<(f32, IVec2)> = (plan.cells.keys())
            .filter(|cell| !stream.0.contains_key(*cell))
            .map(|cell| (plan.distance(*cell, &near), *cell))
            .filter(|(distance, _)| *distance <= plan.def.radius)
            .collect();
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, cell) in wanted {
            let entities = &plan.cells[&cell];
            // nothing outside refers to them and they refer to nothing outside
            let ids = spawner.reserve(entities, HashMap::new(), Some(root));
            for def in entities {
                spawner.spawn_one(root, def, &map.deps, 0, &ids);
            }
            stream.0.insert(cell, ids.values().copied().collect());
            index.0.extend(ids);
            left = left.saturating_sub(entities.len());
            if left == 0 {
                break;
            }
        }
    }
}

/// Entities of scenery spawned in a frame while no spawn budget is set.
const STREAM_SHARE: usize = 256;

/// Spawns the entities a root asks for again, the rest of its map stays.
pub(crate) fn respawn_entities(
    mut spawner: Spawner,
    maps: Res<Assets<MgeMap>>,
    mut roots: Query<
        (
            Entity,
            &MapRoot,
            &Respawn,
            &MgeIndex,
            Option<&mut MapStream>,
        ),
        With<MgeSpawned>,
    >,
) {
    for (root, map, respawn, index, stream) in &mut roots {
        let Some(map) = maps.get(&map.0) else {
            continue;
        };
        if !spawner.deps_ready(&map.deps) {
            continue;
        }
        let ids = respawned(&map.def.entities, &respawn.0);
        let mut known = index.0.clone();
        let mut gone = HashMap::new();
        for id in &ids {
            if let Some(old) = known.remove(id) {
                spawner.commands.entity(old).try_despawn();
                gone.insert(old, *id);
            }
        }
        // what the document no longer has went with its parent
        let kept: HashSet<EntityId> = map.def.entities.iter().map(|def| def.id).collect();
        known.retain(|id, _| kept.contains(id));
        // scenery that is streamed out stays out
        let away = |id: &EntityId| {
            (map.stream.as_ref()).is_some_and(|plan| plan.streamed.contains(id))
                && !index.0.contains_key(id)
        };
        let entities: Vec<EntityDef> = (map.def.entities.iter())
            .filter(|def| ids.contains(&def.id) && !away(&def.id))
            .cloned()
            .collect();
        let new = spawner.spawn_beside(root, &entities, &map.deps, 0, known);
        // streamed scenery that came again belongs to its square, which
        // despawns it when it streams out
        if let Some(mut stream) = stream {
            for entities in stream.0.values_mut() {
                for entity in entities {
                    if let Some(id) = gone.get(entity)
                        && let Some(again) = new.get(id)
                    {
                        *entity = *again;
                    }
                }
            }
        }
        spawner.commands.entity(root).remove::<Respawn>();
        spawner.commands.trigger(MapRespawned { entity: root });
    }
}

pub(crate) fn spawn_prefabs(
    mut spawner: Spawner,
    roots: Query<(Entity, &PrefabRoot), (Without<MgeSpawned>, Without<MgeFailed>)>,
) {
    for (entity, root) in &roots {
        match spawner.readiness(&root.0) {
            Readiness::Waiting => continue,
            Readiness::Failed => {
                spawner.commands.entity(entity).insert(MgeFailed);
                continue;
            }
            Readiness::Ready => {}
        }
        let prefabs = Res::clone(&spawner.prefabs);
        let Some(prefab) = prefabs.get(&root.0) else {
            continue;
        };
        let Some((entities, deps)) = resolve_prefab(&prefabs, prefab) else {
            continue;
        };
        if !spawner.deps_ready(&deps) {
            continue;
        }
        spawner.spawn_entities(entity, &entities, &deps, 0);
        spawner.commands.entity(entity).insert(MgeSpawned);
        spawner.commands.trigger(PrefabReady { entity });
    }
}

/// Turns by-name roots into handle roots once the active world is loaded.
pub(crate) fn resolve_names(
    mut commands: Commands,
    active: Option<Res<ActiveWorld>>,
    worlds: Res<Assets<MgeWorld>>,
    server: Res<AssetServer>,
    maps: Query<(Entity, &MapByName), (Without<MapRoot>, Without<MgeFailed>)>,
    prefabs: Query<(Entity, &PrefabByName), (Without<PrefabRoot>, Without<MgeFailed>)>,
) {
    if maps.is_empty() && prefabs.is_empty() {
        return;
    }
    let Some(active) = active else {
        return;
    };
    let Some(world) = worlds.get(&active.0) else {
        if let Some(LoadState::Failed(error)) = server.get_load_state(&active.0) {
            error!("failed to load world: {error}");
            for entity in maps.iter().map(|(entity, _)| entity) {
                commands.entity(entity).insert(MgeFailed);
            }
            for entity in prefabs.iter().map(|(entity, _)| entity) {
                commands.entity(entity).insert(MgeFailed);
            }
        }
        return;
    };
    for (entity, name) in &maps {
        if let Some(path) = world.maps.get(&name.0) {
            commands
                .entity(entity)
                .insert(MapRoot(server.load(path.clone())));
        } else {
            error!("world {:?} has no map {:?}", world.def.name, name.0);
            commands.entity(entity).insert(MgeFailed);
        }
    }
    for (entity, name) in &prefabs {
        if let Some(path) = world.prefabs.get(&name.0) {
            commands
                .entity(entity)
                .insert(PrefabRoot(server.load(path.clone())));
        } else {
            error!("world {:?} has no prefab {:?}", world.def.name, name.0);
            commands.entity(entity).insert(MgeFailed);
        }
    }
}

/// Respawns roots whose document changed on disk.
pub(crate) fn respawn_modified(
    mut commands: Commands,
    mut map_events: MessageReader<AssetEvent<MgeMap>>,
    mut prefab_events: MessageReader<AssetEvent<MgePrefab>>,
    maps: Query<(Entity, &MapRoot), Or<(With<MgeSpawned>, With<MapSpawning>)>>,
    prefabs: Query<(Entity, &PrefabRoot), With<MgeSpawned>>,
    children: Query<&Children>,
    kept: Query<(), Or<(With<TerrainTileEntity>, With<SkyChild>)>>,
) {
    let mut respawn = |entity: Entity| {
        // terrain tiles and the sky are kept, they follow their own data
        for &child in children.get(entity).into_iter().flatten() {
            if !kept.contains(child) {
                commands.entity(child).despawn();
            }
        }
        // a map that was still coming starts over
        commands
            .entity(entity)
            .remove::<(MgeSpawned, MapSpawning, MapStream)>();
    };
    let prefab_changed = prefab_events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Modified { id } => Some(*id),
            _ => None,
        })
        .collect::<Vec<_>>();
    // a variant or a prefab with instances follows the prefabs it is made of
    if !prefab_changed.is_empty() {
        for (entity, _) in &prefabs {
            respawn(entity);
        }
    }
    let map_changed = map_events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Modified { id } => Some(*id),
            _ => None,
        })
        .collect::<Vec<_>>();
    for (entity, root) in &maps {
        // maps may contain instances of a changed prefab
        if !prefab_changed.is_empty() || map_changed.contains(&root.0.id()) {
            respawn(entity);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::{AssetRef, PropertyValue};

    fn entity(id: u64, parent: Option<u64>) -> EntityDef {
        let mut entity = EntityDef::new(EntityId(id), format!("e{id}"));
        entity.parent = parent.map(EntityId);
        entity
    }

    fn instance(id: u64, prefab: &str, overrides: Vec<PrefabOverride>) -> EntityDef {
        let mut entity = entity(id, None);
        entity.components = vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
            prefab: AssetRef::new(prefab),
            overrides,
        })];
        entity
    }

    fn ids(entities: &[EntityDef]) -> Vec<u64> {
        entities.iter().map(|entity| entity.id.0).collect()
    }

    #[test]
    fn removed_entities_take_their_children_along_and_added_ones_come_in() {
        let entities = vec![
            entity(1, None),
            entity(2, Some(1)),
            entity(3, Some(2)),
            entity(4, None),
        ];
        let overrides = vec![
            PrefabOverride::new(EntityId(2), OverridePatch::Removed),
            PrefabOverride::new(
                EntityId(9),
                OverridePatch::Added(Box::new(entity(9, Some(4)))),
            ),
            // an added entity never replaces one of the prefab
            PrefabOverride::new(
                EntityId(4),
                OverridePatch::Added(Box::new(entity(4, Some(1)))),
            ),
        ];
        let out = apply_overrides(&entities, &overrides);
        assert_eq!(ids(&out), [1, 4, 9]);
        assert_eq!(out[1].parent, None);
        assert_eq!(out[2].parent, Some(EntityId(4)));
    }

    #[test]
    fn overrides_with_a_path_go_into_the_nested_instance_and_outer_ones_win() {
        let inner = PrefabOverride::new(
            EntityId(7),
            OverridePatch::Property("worth".into(), PropertyValue::Int(1)),
        );
        let entities = vec![instance(1, "prefabs/wheel.prefab.ron", vec![inner])];
        let outer = PrefabOverride {
            path: vec![EntityId(1)],
            target: EntityId(7),
            patch: OverridePatch::Property("worth".into(), PropertyValue::Int(5)),
        };
        let deeper = PrefabOverride {
            path: vec![EntityId(1), EntityId(3)],
            target: EntityId(2),
            patch: OverridePatch::Removed,
        };
        let out = apply_overrides(&entities, &[outer.clone(), deeper]);
        let ComponentDef::PrefabInstance(nested) = &out[0].components[0] else {
            panic!("the instance stays");
        };
        assert_eq!(nested.overrides.len(), 3);
        // the outer one comes after the prefab's own, so it is applied last
        assert_eq!(
            nested.overrides[1],
            PrefabOverride {
                path: Vec::new(),
                ..outer
            }
        );
        assert_eq!(nested.overrides[2].path, vec![EntityId(3)]);
        let wheel = vec![entity(7, None)];
        let applied = apply_overrides(&wheel, &nested.overrides[..2]);
        assert_eq!(
            applied[0].properties.get("worth"),
            Some(&PropertyValue::Int(5))
        );
        // a path to an entity that is not there changes nothing
        let lost = PrefabOverride {
            path: vec![EntityId(8)],
            ..PrefabOverride::new(EntityId(1), OverridePatch::Removed)
        };
        assert_eq!(*apply_overrides(&entities, &[lost]), *entities);
    }

    #[test]
    fn a_variant_is_its_base_with_overrides_and_entities_of_its_own() {
        let base = PrefabDef {
            entities: vec![entity(1, None), entity(2, Some(1))],
            ..Default::default()
        };
        let mut own = entity(2, Some(1));
        own.name = "renamed".into();
        let middle = PrefabDef {
            base: Some("prefabs/base.prefab.ron".into()),
            overrides: vec![PrefabOverride::new(
                EntityId(1),
                OverridePatch::Property("hp".into(), PropertyValue::Int(3)),
            )],
            entities: vec![entity(5, Some(1))],
        };
        let top = PrefabDef {
            base: Some("prefabs/middle.prefab.ron".into()),
            overrides: vec![PrefabOverride::new(EntityId(5), OverridePatch::Removed)],
            entities: vec![own],
        };
        let out = variant_entities(&[&top, &middle, &base]);
        assert_eq!(ids(&out), [1, 2]);
        assert_eq!(out[0].properties.get("hp"), Some(&PropertyValue::Int(3)));
        assert_eq!(out[1].name, "renamed");
        assert!(matches!(variant_entities(&[&base]), Cow::Borrowed(_)));
    }

    #[test]
    fn the_diff_of_a_variant_makes_it_again() {
        let base = vec![entity(1, None), entity(2, Some(1)), entity(3, Some(1))];
        let mut entities = base.clone();
        entities[0].transform.translation.x = 4.0;
        entities[0]
            .properties
            .insert("hp".into(), PropertyValue::Int(3));
        entities[1].name = "renamed".into();
        entities.remove(2);
        entities.push(entity(9, Some(1)));
        let (overrides, own) = variant_diff(&base, &entities);
        // the first is patched, the renamed one is its own
        assert_eq!(overrides.len(), 3);
        assert_eq!(ids(&own), [2, 9]);
        let variant = PrefabDef {
            base: Some("prefabs/base.prefab.ron".into()),
            overrides,
            entities: own,
        };
        let base = PrefabDef {
            entities: base,
            ..Default::default()
        };
        assert_eq!(*variant_entities(&[&variant, &base]), *entities);
    }
}
