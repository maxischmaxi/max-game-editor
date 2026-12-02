//! Loads and spawns worlds made with the editor.
//!
//! ```ignore
//! app.add_plugins(MgePlugin::default());
//!
//! fn setup(mut commands: Commands, server: Res<AssetServer>) {
//!     commands.insert_resource(ActiveWorld(server.load("my_world/game.world.ron")));
//!     commands.spawn_map("level1");
//!     commands.spawn_prefab("car", Transform::from_xyz(0.0, 1.0, 0.0));
//! }
//! ```
//!
//! Colliders and rigid bodies are spawned as the neutral [`MgeColliders`] and
//! [`MgeRigidBody`]. With the `avian3d` feature they are also turned into avian
//! components, add avian's `PhysicsPlugins` yourself.

pub use mge_format as format;

pub mod assets;
pub mod components;
pub mod mipmaps;
pub mod paths;
#[cfg(feature = "avian2d")]
mod physics2d;
#[cfg(feature = "avian3d")]
mod physics3d;
pub mod shader_material;
mod spawn;
pub mod terrain;
pub mod texture;
mod tilemap;

use bevy::prelude::*;

pub use assets::{
    MgeCollider, MgeLoadError, MgeMap, MgeMaterial, MgePrefab, MgeTerrainTile, MgeWorld,
};
pub use components::*;
pub use shader_material::{MgeShaderExt, MgeShaderMaterial, TEMPLATE_SHADER};
pub use spawn::{MeshCache, patch_entity};

pub mod prelude {
    pub use crate::assets::{MgeCollider, MgeMap, MgeMaterial, MgePrefab, MgeWorld};
    pub use crate::components::*;
    pub use crate::terrain::{
        MgeTerrain, MgeTerrainCollider, Terrain, TerrainTileEntity, TerrainTiles,
    };
    pub use crate::{ActiveWorld, MgeCommandsExt, MgePlugin, MgeSystems};
}

/// The world [`MapByName`] and [`PrefabByName`] are looked up in.
#[derive(Resource, Debug, Clone)]
pub struct ActiveWorld(pub Handle<MgeWorld>);

#[derive(Resource, Debug, Clone)]
pub(crate) struct MgeSettings {
    pub apply_map_settings: bool,
}

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MgeSystems {
    /// Spawns loaded maps and prefabs, runs in `PreUpdate`.
    Spawn,
}

pub struct MgePlugin {
    /// Apply clear color and ambient light of a map when it spawns.
    pub apply_map_settings: bool,
    /// Anisotropic filtering of tiled textures, 1 to 16. Lower is cheaper on weak gpus.
    pub anisotropy: u16,
    /// Largest edge of the terrain layer textures, a power of two up to 1024.
    pub terrain_texture_size: u32,
    /// Trade blending quality for fewer texture reads: materials with variation or
    /// triplanar mapping dither instead of blending, terrain drops weak layers.
    pub fast_materials: bool,
}

static ANISOTROPY: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(16);

static TERRAIN_TEXTURE_SIZE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(terrain::material::MAX_LAYER_TEXTURE_SIZE);
static FAST_MATERIALS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn terrain_texture_size() -> u32 {
    TERRAIN_TEXTURE_SIZE.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn fast_materials() -> bool {
    FAST_MATERIALS.load(std::sync::atomic::Ordering::Relaxed)
}

/// The anisotropy tiled textures are sampled with.
pub(crate) fn anisotropy() -> u16 {
    ANISOTROPY.load(std::sync::atomic::Ordering::Relaxed)
}

impl Default for MgePlugin {
    fn default() -> Self {
        Self {
            apply_map_settings: true,
            anisotropy: 16,
            terrain_texture_size: terrain::material::MAX_LAYER_TEXTURE_SIZE,
            fast_materials: false,
        }
    }
}

impl Plugin for MgePlugin {
    fn build(&self, app: &mut App) {
        ANISOTROPY.store(
            self.anisotropy.clamp(1, 16),
            std::sync::atomic::Ordering::Relaxed,
        );
        TERRAIN_TEXTURE_SIZE.store(
            self.terrain_texture_size
                .clamp(16, terrain::material::MAX_LAYER_TEXTURE_SIZE)
                .next_power_of_two(),
            std::sync::atomic::Ordering::Relaxed,
        );
        FAST_MATERIALS.store(self.fast_materials, std::sync::atomic::Ordering::Relaxed);
        // needs the renderer, headless apps only get the asset type
        bevy::asset::embedded_asset!(app, "surface.wesl");
        bevy::asset::embedded_asset!(app, "terrain.wesl");
        let rendered = app.is_plugin_added::<bevy::pbr::PbrPlugin>();
        if rendered {
            app.add_plugins(MaterialPlugin::<MgeShaderMaterial>::default());
            mipmaps::plugin(app);
        } else {
            app.init_asset::<MgeShaderMaterial>();
        }
        app.init_asset::<MgeWorld>()
            .init_asset::<MgeMap>()
            .init_asset::<MgePrefab>()
            .init_asset::<MgeMaterial>()
            .init_asset_loader::<assets::MgeWorldLoader>()
            .init_asset_loader::<assets::MgeMapLoader>()
            .init_asset_loader::<assets::MgePrefabLoader>()
            .init_asset_loader::<assets::MgeMaterialLoader>()
            .init_asset::<assets::MgeTerrainTile>()
            .init_asset_loader::<assets::MgeTerrainTileLoader>()
            .init_asset::<assets::MgeCollider>()
            .init_asset_loader::<assets::MgeColliderLoader>()
            .init_asset_loader::<texture::MgeTextureLoader>()
            .init_resource::<MeshCache>()
            .insert_resource(MgeSettings {
                apply_map_settings: self.apply_map_settings,
            })
            .add_systems(
                PreUpdate,
                (
                    spawn::respawn_modified.run_if(
                        on_message::<AssetEvent<MgeMap>>
                            .or_else(on_message::<AssetEvent<MgePrefab>>),
                    ),
                    spawn::resolve_names,
                    spawn::spawn_maps,
                    spawn::spawn_prefabs,
                )
                    .chain()
                    .in_set(MgeSystems::Spawn),
            );
        tilemap::plugin(app);
        terrain::sync::plugin(app);
        if rendered {
            terrain::material::plugin(app);
        }
        #[cfg(feature = "avian2d")]
        physics2d::plugin(app);
        #[cfg(feature = "avian3d")]
        physics3d::plugin(app);
    }
}

pub trait MgeCommandsExt {
    /// Spawns a map of the [`ActiveWorld`] by name.
    fn spawn_map(&mut self, name: impl Into<String>) -> EntityCommands<'_>;

    /// Spawns a prefab of the [`ActiveWorld`] by name.
    ///
    /// Add your own gameplay components to the returned entity.
    fn spawn_prefab(&mut self, name: impl Into<String>, transform: Transform)
    -> EntityCommands<'_>;
}

impl MgeCommandsExt for Commands<'_, '_> {
    fn spawn_map(&mut self, name: impl Into<String>) -> EntityCommands<'_> {
        self.spawn(MapByName(name.into()))
    }

    fn spawn_prefab(
        &mut self,
        name: impl Into<String>,
        transform: Transform,
    ) -> EntityCommands<'_> {
        self.spawn((PrefabByName(name.into()), transform))
    }
}
