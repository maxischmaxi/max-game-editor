use std::sync::Arc;

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, AssetPath, LoadContext, RenderAssetUsages, UntypedAssetId};
use bevy::gltf::GltfAssetLabel;
use bevy::image::{ImageAddressMode, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor};
use bevy::math::IVec2;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::world_serialization::WorldAsset;
use mge_format::{
    AlphaModeDef, AssetRef, BlendDef, ColliderAssetDef, ColliderShape, ComponentDef, Document,
    EntityDef, FormatError, GraphMaterialDef, MapDef, MaterialDef, MeshShape, OverridePatch,
    PrefabDef, PrefabOverride, Rgba, RigDef, StandardMaterialDef, TerrainDef, TerrainTile,
    WorldDef,
};
use thiserror::Error;

use crate::anim::MgeAnimatorAsset;
use crate::ik::read_rigs;
use crate::lod::MgeLod;
use crate::paths::{resolve, world_root};
use crate::shader_material::{MgeShaderExt, MgeShaderMaterial, TEXTURE_SLOTS};
use crate::sky::MapSkyShader;

/// Label of the `StandardMaterial` sub-asset inside a material document.
pub const STANDARD_MATERIAL_LABEL: &str = "standard";
pub const SHADER_MATERIAL_LABEL: &str = "shader";
/// Label of the shader a material graph is turned into.
pub const GRAPH_SHADER_LABEL: &str = "graph_shader";
/// Built-in shader of standard materials with variation, triplanar mapping or detail.
const SURFACE_SHADER: &str = "embedded://mge_runtime/surface.wesl";

/// A loaded world manifest.
#[derive(Asset, TypePath, Debug)]
pub struct MgeWorld {
    pub def: WorldDef,
    /// Folder all references of this world are relative to.
    pub root: AssetPath<'static>,
    /// Maps, prefabs and materials are loaded on demand, a world only knows where they are.
    pub maps: HashMap<String, AssetPath<'static>>,
    pub prefabs: HashMap<String, AssetPath<'static>>,
    pub materials: HashMap<String, AssetPath<'static>>,
}

/// A loaded map document.
#[derive(Asset, TypePath, Debug)]
pub struct MgeMap {
    pub def: MapDef,
    pub deps: Deps,
    /// The shader of the sky, if the map has one of its own.
    pub sky_shader: Option<MapSkyShader>,
    /// Which entities come and go with the cameras, none spawns all of them.
    pub stream: Option<crate::stream::StreamPlan>,
    /// The baked navigation mesh, if the map has one.
    pub nav: Option<Handle<crate::nav::MgeNavMesh>>,
}

/// A loaded prefab document.
#[derive(Asset, TypePath, Debug)]
pub struct MgePrefab {
    pub def: PrefabDef,
    pub deps: Deps,
}

/// A loaded material document.
#[derive(Asset, TypePath, Debug)]
pub struct MgeMaterial {
    pub def: MaterialDef,
    /// Shared by every mesh using this material so bevy can batch them.
    pub standard: Handle<StandardMaterial>,
    /// Set for materials with their own shader, used instead of `standard`.
    pub custom: Option<Handle<MgeShaderMaterial>>,
    /// Every texture the material samples.
    pub textures: Vec<Handle<Image>>,
}

/// One loaded tile of a terrain.
///
/// Changing it at runtime rebuilds the mesh and the collider of the tile.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct MgeTerrainTile {
    pub tile: TerrainTile,
}

/// Baked collision shapes of a model.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct MgeCollider {
    pub def: ColliderAssetDef,
}

/// Handles of everything the entities of a document reference.
#[derive(Debug, Default, Clone)]
pub struct Deps {
    pub scenes: HashMap<(AssetRef, u32), Handle<WorldAsset>>,
    pub meshes: HashMap<(AssetRef, u32, u32), Handle<Mesh>>,
    pub materials: HashMap<AssetRef, Handle<MgeMaterial>>,
    pub prefabs: HashMap<AssetRef, Handle<MgePrefab>>,
    pub images: HashMap<AssetRef, Handle<Image>>,
    pub colliders: HashMap<AssetRef, Handle<MgeCollider>>,
    pub lods: HashMap<AssetRef, Handle<MgeLod>>,
    pub animators: HashMap<AssetRef, Handle<MgeAnimatorAsset>>,
    pub behaviors: HashMap<AssetRef, Handle<crate::behavior::MgeBehaviorAsset>>,
    /// What the editor set up for the skeleton of a model that has an animator, by model.
    pub rigs: HashMap<AssetRef, Arc<RigDef>>,
    /// Terrain tiles by their coordinate.
    pub tiles: HashMap<IVec2, Handle<MgeTerrainTile>>,
    /// Where the tiles of a terrain that loads by distance are.
    pub tile_paths: HashMap<IVec2, AssetPath<'static>>,
    /// Where placed sounds are. They are loaded when they play.
    pub sounds: HashMap<AssetRef, AssetPath<'static>>,
    pub effects: HashMap<AssetRef, Handle<crate::particles::MgeEffect>>,
    /// Normal maps of water, read as plain numbers.
    pub normals: HashMap<AssetRef, Handle<Image>>,
    /// Images of decals, they end at their edges.
    pub decals: HashMap<AssetRef, Handle<Image>>,
    pub sheets: HashMap<AssetRef, Handle<crate::sprite_anim::MgeSpriteSheet>>,
    /// The light volumes took in, kept next to the map.
    pub lights: HashMap<AssetRef, Handle<crate::volume::MgeLightBake>>,
}

/// Something that can hand out asset handles, used to fill [`Deps`].
pub trait DepLoader {
    fn load_dep<A: Asset>(&mut self, path: AssetPath<'static>) -> Handle<A>;
    /// Something out of a model file, its textures only kept on the gpu.
    fn load_model<A: Asset>(&mut self, path: AssetPath<'static>) -> Handle<A>;
    /// An image that holds no colours and repeats.
    fn load_linear(&mut self, path: AssetPath<'static>) -> Handle<Image>;
    /// A coloured image that ends at its edges.
    fn load_clamped(&mut self, path: AssetPath<'static>) -> Handle<Image>;
}

/// Textures of models go to the gpu without a copy staying behind, which
/// also spares the render world from cloning them on the frame they arrive.
fn model(settings: &mut bevy::gltf::GltfLoaderSettings) {
    settings.load_materials = RenderAssetUsages::RENDER_WORLD;
}

/// How an image that does not repeat is read.
fn clamped(settings: &mut ImageLoaderSettings) {
    settings.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
}

/// How an image that repeats and holds no colours is read.
fn linear(settings: &mut ImageLoaderSettings) {
    settings.is_srgb = false;
    settings.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::linear()
    });
}

/// Baked textures carry all of that themselves.
fn is_baked(path: &AssetPath<'static>) -> bool {
    let baked = format!(".{}", crate::texture::TEXTURE_EXTENSION);
    path.path().to_string_lossy().ends_with(&baked)
}

impl DepLoader for LoadContext<'_> {
    fn load_dep<A: Asset>(&mut self, path: AssetPath<'static>) -> Handle<A> {
        self.load(path)
    }

    fn load_model<A: Asset>(&mut self, path: AssetPath<'static>) -> Handle<A> {
        self.load_builder().with_settings(model).load(path)
    }

    fn load_linear(&mut self, path: AssetPath<'static>) -> Handle<Image> {
        if is_baked(&path) {
            return self.load(path);
        }
        self.load_builder().with_settings(linear).load(path)
    }

    fn load_clamped(&mut self, path: AssetPath<'static>) -> Handle<Image> {
        if is_baked(&path) {
            return self.load(path);
        }
        self.load_builder().with_settings(clamped).load(path)
    }
}

impl DepLoader for &AssetServer {
    fn load_dep<A: Asset>(&mut self, path: AssetPath<'static>) -> Handle<A> {
        self.load(path)
    }

    fn load_model<A: Asset>(&mut self, path: AssetPath<'static>) -> Handle<A> {
        self.load_builder().with_settings(model).load(path)
    }

    fn load_linear(&mut self, path: AssetPath<'static>) -> Handle<Image> {
        if is_baked(&path) {
            return self.load(path);
        }
        self.load_builder().with_settings(linear).load(path)
    }

    fn load_clamped(&mut self, path: AssetPath<'static>) -> Handle<Image> {
        if is_baked(&path) {
            return self.load(path);
        }
        self.load_builder().with_settings(clamped).load(path)
    }
}

impl Deps {
    /// Ids of every referenced asset.
    pub fn ids(&self) -> impl Iterator<Item = UntypedAssetId> + '_ {
        let scenes = self.scenes.values().map(|handle| handle.id().untyped());
        let meshes = self.meshes.values().map(|handle| handle.id().untyped());
        let materials = self.materials.values().map(|handle| handle.id().untyped());
        let prefabs = self.prefabs.values().map(|handle| handle.id().untyped());
        let images = self.images.values().map(|handle| handle.id().untyped());
        let tiles = self.tiles.values().map(|handle| handle.id().untyped());
        let colliders = self.colliders.values().map(|handle| handle.id().untyped());
        let lods = self.lods.values().map(|handle| handle.id().untyped());
        let animators = self.animators.values().map(|handle| handle.id().untyped());
        let effects = self.effects.values().map(|handle| handle.id().untyped());
        scenes
            .chain(meshes)
            .chain(materials)
            .chain(prefabs)
            .chain(images)
            .chain(tiles)
            .chain(colliders)
            .chain(lods)
            .chain(animators)
            .chain(effects)
            .chain(self.normals.values().map(|handle| handle.id().untyped()))
            .chain(self.decals.values().map(|handle| handle.id().untyped()))
            .chain(self.sheets.values().map(|handle| handle.id().untyped()))
            .chain(self.behaviors.values().map(|handle| handle.id().untyped()))
            .chain(self.lights.values().map(|handle| handle.id().untyped()))
    }

    /// Loads what the look of water uses.
    pub fn add_water(
        &mut self,
        look: &mge_format::WaterLook,
        root: &AssetPath<'static>,
        ctx: &mut impl DepLoader,
    ) {
        if let Some(map) = &look.normal_map {
            (self.normals)
                .entry(map.clone())
                .or_insert_with(|| ctx.load_linear(resolve(root, map)));
        }
    }

    /// Loads the tiles of a terrain and everything its layers and scatter kinds use.
    pub fn add_terrain(
        &mut self,
        terrain: &TerrainDef,
        root: &AssetPath<'static>,
        ctx: &mut impl DepLoader,
    ) {
        for tile in &terrain.tiles {
            // these come and go with the cameras, the map does not wait for them
            if terrain.load_distance > 0.0 {
                (self.tile_paths)
                    .entry(tile.coord)
                    .or_insert_with(|| resolve(root, &tile.path));
                continue;
            }
            self.tiles
                .entry(tile.coord)
                .or_insert_with(|| ctx.load_dep(resolve(root, &tile.path)));
        }
        for material in terrain
            .layers
            .iter()
            .filter_map(|layer| layer.material.as_ref())
        {
            self.materials
                .entry(material.clone())
                .or_insert_with(|| ctx.load_dep(resolve(root, material)));
        }
        for source in (terrain
            .scatter
            .iter()
            .filter_map(|kind| kind.source.as_ref()))
        .chain(
            terrain
                .cover
                .iter()
                .filter_map(|cover| cover.source.as_ref()),
        ) {
            if source.is_document() {
                self.prefabs
                    .entry(source.clone())
                    .or_insert_with(|| ctx.load_dep(resolve(root, source)));
            } else {
                self.scenes.entry((source.clone(), 0)).or_insert_with(|| {
                    ctx.load_model(GltfAssetLabel::Scene(0).from_asset(resolve(root, source)))
                });
            }
        }
        for lod in terrain.scatter.iter().filter_map(|kind| kind.lod.as_ref()) {
            if !lod.0.is_empty() {
                self.lods
                    .entry(lod.clone())
                    .or_insert_with(|| ctx.load_dep(resolve(root, lod)));
            }
        }
    }

    /// Loads everything `entities` reference, paths are relative to `root`.
    pub fn collect(
        entities: &[EntityDef],
        root: &AssetPath<'static>,
        ctx: &mut impl DepLoader,
    ) -> Self {
        let mut deps = Self::default();
        for entity in entities {
            for component in &entity.components {
                deps.add(component, root, ctx);
            }
        }
        deps
    }

    /// What the components and entities of overrides need.
    fn add_overrides(
        &mut self,
        overrides: &[PrefabOverride],
        root: &AssetPath<'static>,
        ctx: &mut impl DepLoader,
    ) {
        for patch in overrides {
            match &patch.patch {
                OverridePatch::Component(component) => self.add(component, root, ctx),
                OverridePatch::Added(entity) => {
                    for component in &entity.components {
                        self.add(component, root, ctx);
                    }
                }
                _ => {}
            }
        }
    }

    /// What a prefab needs, a variant also its base.
    pub fn of_prefab(def: &PrefabDef, root: &AssetPath<'static>, ctx: &mut impl DepLoader) -> Self {
        let mut deps = Self::collect(&def.entities, root, ctx);
        if let Some(base) = &def.base {
            deps.prefabs
                .entry(base.clone())
                .or_insert_with(|| ctx.load_dep(resolve(root, base)));
        }
        deps.add_overrides(&def.overrides, root, ctx);
        deps
    }

    fn add(
        &mut self,
        component: &ComponentDef,
        root: &AssetPath<'static>,
        ctx: &mut impl DepLoader,
    ) {
        match component {
            // a model without a file yet has nothing to load
            ComponentDef::Model(model) if model.source.as_str().is_empty() => {}
            ComponentDef::Model(model) => {
                self.scenes
                    .entry((model.source.clone(), model.scene))
                    .or_insert_with(|| {
                        let label = GltfAssetLabel::Scene(model.scene as usize);
                        ctx.load_model(label.from_asset(resolve(root, &model.source)))
                    });
            }
            ComponentDef::Mesh(mesh) => {
                if let MeshShape::Asset {
                    source,
                    mesh: mesh_index,
                    primitive,
                } = &mesh.shape
                {
                    self.meshes
                        .entry((source.clone(), *mesh_index, *primitive))
                        .or_insert_with(|| {
                            let label = GltfAssetLabel::Primitive {
                                mesh: *mesh_index as usize,
                                primitive: *primitive as usize,
                            };
                            ctx.load_dep(label.from_asset(resolve(root, source)))
                        });
                }
                self.add_material(mesh.material.as_ref(), root, ctx);
            }
            ComponentDef::Sprite(sprite) => {
                match &sprite.sheet {
                    // the sheet brings its image
                    Some(sheet) => {
                        if !self.sheets.contains_key(sheet) {
                            let handle = ctx.load_dep(resolve(root, sheet));
                            self.sheets.insert(sheet.clone(), handle);
                        }
                    }
                    None => self.add_image(&sprite.image, root, ctx),
                }
                self.add_material(sprite.material.as_ref(), root, ctx);
            }
            ComponentDef::TilemapLayer(layer) => self.add_image(&layer.tileset, root, ctx),
            ComponentDef::PrefabInstance(instance) => {
                self.prefabs
                    .entry(instance.prefab.clone())
                    .or_insert_with(|| ctx.load_dep(resolve(root, &instance.prefab)));
                self.add_overrides(&instance.overrides, root, ctx);
            }
            ComponentDef::Collider(collider) => {
                if let ColliderShape::Baked { asset } = &collider.shape
                    && !asset.as_str().is_empty()
                {
                    self.colliders
                        .entry(asset.clone())
                        .or_insert_with(|| ctx.load_dep(resolve(root, asset)));
                }
                if let ColliderShape::ConvexHull { mesh: Some(source) }
                | ColliderShape::Trimesh { mesh: Some(source) } = &collider.shape
                {
                    self.meshes
                        .entry((source.clone(), 0, 0))
                        .or_insert_with(|| {
                            let label = GltfAssetLabel::Primitive {
                                mesh: 0,
                                primitive: 0,
                            };
                            ctx.load_dep(label.from_asset(resolve(root, source)))
                        });
                }
            }
            // files of game components are loaded by the game itself
            ComponentDef::Game(_) => {}
            ComponentDef::Lod(lod) if lod.asset.as_str().is_empty() => {}
            ComponentDef::Lod(lod) => {
                self.lods
                    .entry(lod.asset.clone())
                    .or_insert_with(|| ctx.load_dep(resolve(root, &lod.asset)));
            }
            ComponentDef::Animator(animator) if animator.asset.as_str().is_empty() => {}
            ComponentDef::Animator(animator) => {
                self.animators
                    .entry(animator.asset.clone())
                    .or_insert_with(|| ctx.load_dep(resolve(root, &animator.asset)));
            }
            ComponentDef::Behavior(behavior) if behavior.asset.as_str().is_empty() => {}
            ComponentDef::Behavior(behavior) => {
                self.behaviors
                    .entry(behavior.asset.clone())
                    .or_insert_with(|| ctx.load_dep(resolve(root, &behavior.asset)));
            }
            ComponentDef::AudioSource(source) => {
                if let Some(sound) = &source.sound {
                    (self.sounds).insert(sound.clone(), resolve(root, sound));
                }
            }
            ComponentDef::ParticleEmitter(emitter) => {
                if let Some(effect) = &emitter.effect {
                    (self.effects)
                        .entry(effect.clone())
                        .or_insert_with(|| ctx.load_dep(resolve(root, effect)));
                }
            }
            ComponentDef::Water(water) => self.add_water(&water.look, root, ctx),
            ComponentDef::Decal(decal) => {
                if let Some(image) = &decal.image {
                    (self.decals)
                        .entry(image.clone())
                        .or_insert_with(|| ctx.load_clamped(resolve(root, image)));
                }
            }
            ComponentDef::LightVolume(volume) => {
                if let Some(baked) = &volume.baked {
                    (self.lights)
                        .entry(baked.clone())
                        .or_insert_with(|| ctx.load_dep(resolve(root, baked)));
                }
            }
            ComponentDef::AudioListener
            | ComponentDef::ReflectionProbe(_)
            | ComponentDef::FogVolume(_)
            | ComponentDef::SpriteAnimator(_)
            | ComponentDef::NavModifier(_)
            | ComponentDef::NavObstacle(_)
            | ComponentDef::ReverbZone(_)
            | ComponentDef::Joint(_)
            | ComponentDef::Vehicle(_)
            | ComponentDef::Ragdoll(_)
            | ComponentDef::Path(_)
            | ComponentDef::PathFollower(_)
            | ComponentDef::NavAgent(_)
            | ComponentDef::Perception(_)
            | ComponentDef::CharacterController(_)
            | ComponentDef::FollowCamera(_)
            | ComponentDef::Follow2d(_)
            | ComponentDef::Light(_)
            | ComponentDef::Camera(_)
            | ComponentDef::RigidBody(_)
            | ComponentDef::DepthOfField(_)
            | ComponentDef::Marker(_)
            | ComponentDef::Interactable(_)
            | ComponentDef::Trigger(_) => {}
        }
    }

    fn add_material(
        &mut self,
        material: Option<&AssetRef>,
        root: &AssetPath<'static>,
        ctx: &mut impl DepLoader,
    ) {
        if let Some(material) = material {
            self.materials
                .entry(material.clone())
                .or_insert_with(|| ctx.load_dep(resolve(root, material)));
        }
    }

    fn add_image(&mut self, image: &AssetRef, root: &AssetPath<'static>, ctx: &mut impl DepLoader) {
        self.images
            .entry(image.clone())
            .or_insert_with(|| ctx.load_dep(resolve(root, image)));
    }
}

#[derive(Debug, Error)]
pub enum MgeLoadError {
    #[error("failed to read document: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Format(#[from] FormatError),
    #[error("texture file is damaged")]
    Texture,
    #[error("animator can not be played: {0}")]
    Animator(String),
    #[error("behavior tree can not be run: {0}")]
    Behavior(String),
    #[error("material graph can not be drawn: {0}")]
    Graph(String),
}

pub(crate) async fn read_document<D: Document>(reader: &mut dyn Reader) -> Result<D, MgeLoadError> {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).await?;
    Ok(D::decode(&bytes)?)
}

#[derive(TypePath, Default)]
pub struct MgeWorldLoader;

impl AssetLoader for MgeWorldLoader {
    type Asset = MgeWorld;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<MgeWorld, MgeLoadError> {
        let def: WorldDef = read_document(reader).await?;
        let root = world_root(ctx.path());
        let maps = def
            .maps
            .iter()
            .map(|map| (map.name.clone(), resolve(&root, &map.path)))
            .collect();
        let prefabs = def
            .prefabs
            .iter()
            .map(|prefab| (prefab.name.clone(), resolve(&root, &prefab.path)))
            .collect();
        let materials = def
            .materials
            .iter()
            .map(|material| (material.name.clone(), resolve(&root, &material.path)))
            .collect();
        Ok(MgeWorld {
            def,
            root,
            maps,
            prefabs,
            materials,
        })
    }

    fn extensions(&self) -> &[&str] {
        &["world.ron", "world.bin"]
    }
}

#[derive(TypePath, Default)]
pub struct MgeMapLoader;

impl AssetLoader for MgeMapLoader {
    type Asset = MgeMap;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<MgeMap, MgeLoadError> {
        let def: MapDef = read_document(reader).await?;
        let root = world_root(ctx.path());
        let mut deps = Deps::collect(&def.entities, &root, ctx);
        deps.rigs = read_rigs(&def.entities, &root, ctx).await;
        if let Some(terrain) = &def.terrain {
            deps.add_terrain(terrain, &root, ctx);
        }
        if let Some(sea) = &def.sea {
            deps.add_water(&sea.look, &root, ctx);
        }
        let sky_shader = def
            .sky
            .as_ref()
            .and_then(|sky| sky.shader.as_ref())
            .map(|custom| MapSkyShader {
                shader: ctx.load(resolve(&root, &custom.shader)),
                textures: custom
                    .textures
                    .iter()
                    .map(|slot| ctx.load(resolve(&root, &slot.texture)))
                    .collect(),
            });
        let nav = (def.nav.mesh.as_ref())
            .filter(|_| def.nav.enabled)
            .map(|mesh| ctx.load(resolve(&root, mesh)));
        let stream = crate::stream::StreamPlan::of(&def);
        Ok(MgeMap {
            def,
            deps,
            sky_shader,
            stream,
            nav,
        })
    }

    fn extensions(&self) -> &[&str] {
        &["map.ron", "map.bin"]
    }
}

#[derive(TypePath, Default)]
pub struct MgeTerrainTileLoader;

impl AssetLoader for MgeTerrainTileLoader {
    type Asset = MgeTerrainTile;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _ctx: &mut LoadContext<'_>,
    ) -> Result<MgeTerrainTile, MgeLoadError> {
        let tile = read_document(reader).await?;
        Ok(MgeTerrainTile { tile })
    }

    fn extensions(&self) -> &[&str] {
        &["tile.bin"]
    }
}

#[derive(TypePath, Default)]
pub struct MgeColliderLoader;

impl AssetLoader for MgeColliderLoader {
    type Asset = MgeCollider;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _ctx: &mut LoadContext<'_>,
    ) -> Result<MgeCollider, MgeLoadError> {
        let def = read_document(reader).await?;
        Ok(MgeCollider { def })
    }

    fn extensions(&self) -> &[&str] {
        &["collider.ron", "collider.bin"]
    }
}

#[derive(TypePath, Default)]
pub struct MgePrefabLoader;

impl AssetLoader for MgePrefabLoader {
    type Asset = MgePrefab;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<MgePrefab, MgeLoadError> {
        let def: PrefabDef = read_document(reader).await?;
        let root = world_root(ctx.path());
        let mut deps = Deps::of_prefab(&def, &root, ctx);
        deps.rigs = read_rigs(&def.entities, &root, ctx).await;
        Ok(MgePrefab { def, deps })
    }

    fn extensions(&self) -> &[&str] {
        &["prefab.ron", "prefab.bin"]
    }
}

#[derive(TypePath, Default)]
pub struct MgeMaterialLoader;

impl AssetLoader for MgeMaterialLoader {
    type Asset = MgeMaterial;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<MgeMaterial, MgeLoadError> {
        let def: MaterialDef = read_document(reader).await?;
        let root = world_root(ctx.path());
        let base = def.base().clone();
        let mut textures = Vec::new();
        let standard = ctx.labeled_asset_scope(STANDARD_MATERIAL_LABEL, |ctx| {
            Ok::<_, MgeLoadError>(standard_material(&base, &root, ctx, &mut textures))
        })?;
        let custom = match &def {
            MaterialDef::Standard(standard) if standard.needs_surface_shader() => {
                Some(ctx.labeled_asset_scope(SHADER_MATERIAL_LABEL, |ctx| {
                    let slots = surface_textures(standard, &root, ctx);
                    textures.extend(slots.iter().flatten().cloned());
                    Ok::<_, MgeLoadError>(MgeShaderMaterial {
                        // the shader samples the textures itself
                        base: plain_material(standard),
                        extension: MgeShaderExt::with_slots(
                            ctx.load(SURFACE_SHADER),
                            surface_params(standard),
                            slots,
                        ),
                    })
                })?)
            }
            MaterialDef::Standard(_) | MaterialDef::Graph(_) => None,
            MaterialDef::Custom(custom) => {
                Some(ctx.labeled_asset_scope(SHADER_MATERIAL_LABEL, |ctx| {
                    let shader = ctx.load(resolve(&root, &custom.shader));
                    // repeating and with a mip chain as the textures of the standard
                    // material, data slots read linear
                    let slots: Vec<Handle<Image>> = custom
                        .textures
                        .iter()
                        .map(|slot| load_texture(&slot.texture, !slot.data, &root, ctx))
                        .collect();
                    textures.extend(slots.iter().cloned());
                    Ok::<_, MgeLoadError>(MgeShaderMaterial {
                        base: standard_material(&base, &root, ctx, &mut textures),
                        extension: MgeShaderExt::new(
                            shader,
                            custom.params.iter().map(|param| param.value),
                            slots,
                        ),
                    })
                })?)
            }
        };
        let custom = match (&def, custom) {
            (MaterialDef::Graph(graph), _) => {
                Some(graph_material(graph, &base, &root, ctx, &mut textures)?)
            }
            (_, custom) => custom,
        };
        textures.sort_by_key(|texture| texture.id());
        textures.dedup();
        Ok(MgeMaterial {
            def,
            standard,
            custom,
            textures,
        })
    }

    fn extensions(&self) -> &[&str] {
        &["mat.ron", "mat.bin"]
    }
}

/// The shader of a node graph is made here and lives in the material.
fn graph_material(
    graph: &GraphMaterialDef,
    base: &StandardMaterialDef,
    root: &AssetPath<'static>,
    ctx: &mut LoadContext<'_>,
    textures: &mut Vec<Handle<Image>>,
) -> Result<Handle<MgeShaderMaterial>, MgeLoadError> {
    let compiled = graph
        .compile()
        .map_err(|error| MgeLoadError::Graph(error.to_string()))?;
    let path = format!("{}.wesl", ctx.path());
    let shader = ctx.add_labeled_asset(
        GRAPH_SHADER_LABEL.to_string(),
        Shader::from_wesl(compiled.source, path),
    );
    ctx.labeled_asset_scope(SHADER_MATERIAL_LABEL, |ctx| {
        let slots: Vec<Handle<Image>> = (compiled.textures.iter().zip(&compiled.data))
            .map(|(texture, data)| load_texture(texture, !data, root, ctx))
            .collect();
        textures.extend(slots.iter().cloned());
        Ok::<_, MgeLoadError>(MgeShaderMaterial {
            base: standard_material(base, root, ctx, textures),
            extension: MgeShaderExt::new(shader, compiled.params, slots),
        })
    })
}

/// Parameters `surface.wesl` reads, see its header.
fn surface_params(def: &StandardMaterialDef) -> [Vec4; 5] {
    let variation = &def.variation;
    let detail = &def.detail;
    let uv = def.uv.transform();
    let flag = |on: bool| if on { 1.0 } else { 0.0 };
    let present = [
        &def.base_color_texture,
        &def.emissive_texture,
        &def.metallic_roughness_texture,
        &def.occlusion_texture,
        &def.normal_map_texture,
        &detail.color_texture,
        &detail.normal_texture,
    ];
    let bits = present
        .iter()
        .enumerate()
        .filter(|(_, texture)| texture.is_some())
        .fold(0u32, |bits, (index, _)| bits | 1 << index);
    [
        Vec4::new(
            flag(variation.stochastic),
            1.0 / variation.patch_size.max(0.01),
            variation.macro_strength.clamp(0.0, 1.0),
            1.0 / variation.macro_size.max(0.01),
        ),
        Vec4::new(
            uv.matrix2.x_axis.x,
            uv.matrix2.x_axis.y,
            uv.matrix2.y_axis.x,
            uv.matrix2.y_axis.y,
        ),
        Vec4::new(
            uv.translation.x,
            uv.translation.y,
            1.0 + variation.blend_sharpness.clamp(0.0, 1.0) * 7.0,
            flag(def.blend == BlendDef::Dithered || crate::fast_materials()),
        ),
        Vec4::new(
            flag(def.triplanar.enabled),
            1.0 + def.triplanar.sharpness.clamp(0.0, 1.0) * 15.0,
            detail.color_strength.max(0.0),
            detail.normal_strength.max(0.0),
        ),
        Vec4::new(
            detail.tiling.x,
            detail.tiling.y,
            detail.fade_distance.max(0.0),
            bits as f32,
        ),
    ]
}

/// Textures of `surface.wesl` in the order of its bindings.
fn surface_textures(
    def: &StandardMaterialDef,
    root: &AssetPath<'static>,
    ctx: &mut LoadContext<'_>,
) -> [Option<Handle<Image>>; TEXTURE_SLOTS] {
    let mut load = |texture: &Option<AssetRef>, is_srgb: bool| {
        texture
            .as_ref()
            .map(|texture| load_texture(texture, is_srgb, root, ctx))
    };
    [
        load(&def.base_color_texture, true),
        load(&def.emissive_texture, true),
        load(&def.metallic_roughness_texture, false),
        load(&def.occlusion_texture, false),
        load(&def.normal_map_texture, false),
        load(&def.detail.color_texture, true),
        load(&def.detail.normal_texture, false),
        None,
    ]
}

/// Tiled textures have to repeat, data textures must not be decoded as srgb.
fn load_texture(
    texture: &AssetRef,
    is_srgb: bool,
    root: &AssetPath<'static>,
    ctx: &mut LoadContext<'_>,
) -> Handle<Image> {
    // baked textures carry color space, sampler and mip chain themselves
    if texture
        .as_str()
        .ends_with(&format!(".{}", crate::texture::TEXTURE_EXTENSION))
    {
        return ctx.load(resolve(root, texture));
    }
    ctx.load_builder()
        .with_settings(move |settings: &mut ImageLoaderSettings| {
            settings.is_srgb = is_srgb;
            // reaches the gpu once its mip chain is there, not a second time with it
            settings.asset_usage = crate::mipmaps::BEFORE_CHAIN;
            settings.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                // keeps tiled ground sharp at flat angles
                anisotropy_clamp: match is_srgb {
                    true => crate::anisotropy(),
                    false => crate::data_anisotropy(),
                },
                ..ImageSamplerDescriptor::linear()
            });
        })
        .load(resolve(root, texture))
}

/// The material without its textures.
fn plain_material(def: &StandardMaterialDef) -> StandardMaterial {
    StandardMaterial {
        base_color: color_of(def.base_color),
        emissive: linear_of(def.emissive),
        metallic: def.metallic,
        perceptual_roughness: def.perceptual_roughness,
        alpha_mode: match def.alpha_mode {
            AlphaModeDef::Opaque => AlphaMode::Opaque,
            AlphaModeDef::Mask(cutoff) => AlphaMode::Mask(cutoff),
            AlphaModeDef::Blend => AlphaMode::Blend,
            AlphaModeDef::Add => AlphaMode::Add,
            AlphaModeDef::Multiply => AlphaMode::Multiply,
        },
        double_sided: def.double_sided,
        cull_mode: if def.double_sided {
            None
        } else {
            StandardMaterial::default().cull_mode
        },
        unlit: def.unlit,
        uv_transform: def.uv.transform(),
        ..default()
    }
}

/// Loaded textures are also pushed onto `textures`.
fn standard_material(
    def: &StandardMaterialDef,
    root: &AssetPath<'static>,
    ctx: &mut LoadContext<'_>,
    textures: &mut Vec<Handle<Image>>,
) -> StandardMaterial {
    let mut load = |texture: &Option<AssetRef>, is_srgb: bool| {
        let handle = texture
            .as_ref()
            .map(|texture| load_texture(texture, is_srgb, root, ctx));
        textures.extend(handle.clone());
        handle
    };
    StandardMaterial {
        base_color_texture: load(&def.base_color_texture, true),
        emissive_texture: load(&def.emissive_texture, true),
        metallic_roughness_texture: load(&def.metallic_roughness_texture, false),
        normal_map_texture: load(&def.normal_map_texture, false),
        occlusion_texture: load(&def.occlusion_texture, false),
        ..plain_material(def)
    }
}

pub(crate) fn color_of(color: Rgba) -> Color {
    Color::LinearRgba(linear_of(color))
}

pub(crate) fn linear_of(color: Rgba) -> LinearRgba {
    let [red, green, blue, alpha] = color.0;
    LinearRgba::new(red, green, blue, alpha)
}
