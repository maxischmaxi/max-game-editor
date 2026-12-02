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
mod paths;
#[cfg(feature = "avian2d")]
mod physics2d;
#[cfg(feature = "avian3d")]
mod physics3d;
pub mod shader_material;
mod spawn;
pub mod terrain;
mod tilemap;

use bevy::prelude::*;

pub use assets::{MgeLoadError, MgeMap, MgeMaterial, MgePrefab, MgeTerrainTile, MgeWorld};
pub use components::*;
pub use shader_material::{MgeShaderExt, MgeShaderMaterial, TEMPLATE_SHADER};
pub use spawn::MeshCache;

pub mod prelude {
    pub use crate::assets::{MgeMap, MgeMaterial, MgePrefab, MgeWorld};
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
}

impl Default for MgePlugin {
    fn default() -> Self {
        Self {
            apply_map_settings: true,
        }
    }
}

impl Plugin for MgePlugin {
    fn build(&self, app: &mut App) {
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
            .init_resource::<MeshCache>()
            .insert_resource(MgeSettings {
                apply_map_settings: self.apply_map_settings,
            })
            .add_systems(
                PreUpdate,
                (
                    spawn::respawn_modified,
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
