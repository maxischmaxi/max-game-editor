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
//! Colliders without a rigid body stand still, like those with a static one.
//! Moving bodies get avian's `TransformInterpolation`, so they are drawn
//! smoothly between physics steps; `NoTransformEasing` turns that off.
//!
//! Enable Bevy's `file_watcher` feature in development builds to reload maps,
//! prefabs and materials when the editor saves. A reloaded map is spawned again
//! and reports [`MapReady`] once more. [`Launch`] tells which project and map the
//! process was asked to show.
//!
//! # Level of detail
//!
//! A model with detail levels made in the editor is drawn with fewer triangles
//! the further the camera is away, with a dithered fade between two levels.
//! That holds for model and mesh components, skinned and morphed models and
//! objects scattered on a terrain, all from the one file next to the model.
//! A scattered prefab uses the lods of the models in it. Nothing has to be
//! set up for that. The last level can be an impostor baked in the editor, a
//! few crossed cards with pictures of the model and of the directions its
//! surfaces face, so it is lit like the model. A scattered prefab can have an
//! impostor of all of it, its models switch their own levels up to there.
//! The same holds for a prefab placed in a map: a lod component next to its
//! prefab instance makes everything below give way to the impostor, lights
//! and other components stay as they are. An impostor can have a card that
//! lies flat, for games that look down on the world.
//! A prefab switches as a whole, at the distance of its root to the camera.
//! With several cameras none of them sees a gap, a camera may see the prefab
//! and its impostor on top of each other for a moment instead.
//!
//! It is built to cost nothing while nothing changes: levels are only worked
//! out when a model spawns, moves in scale or the settings change, models of
//! about the same size share their ranges, and a terrain tile only spawns the
//! levels the camera can see there. Most tiles hold one mesh per object, a
//! level the camera just left is kept hidden for its way back, and the objects
//! of a tile far away are drawn as one mesh per material
//! ([`LodSettings::merge_scatter`]), objects without levels from
//! [`LodSettings::merge_distance`] on. [`LodSettings`] tunes it for the whole game,
//! as the start value in [`MgePlugin::lod`] or as a resource while it runs:
//!
//! ```ignore
//! fn low_quality(mut lod: ResMut<LodSettings>) {
//!     lod.bias = 0.5; // switch to simpler levels at half the distance
//!     lod.crossfade = LodCrossfade::Off; // or Width(0.2), or PerModel
//!     lod.max_level = Some(1); // never go below the first level
//!     lod.cull = false; // keep models that are far away
//!     // lod.enabled = false draws every model in full detail
//! }
//! ```
//!
//! A single model follows its own rules with [`LodBias`] or [`LodOverride`] on
//! the entity that carries [`ModelLod`]. The meshes of the levels carry
//! [`LodLevel`] and [`LodOf`], generated ones also [`LodCopyOf`] and the name
//! [`LOD_MESH_NAME`]. A fragment shader of your own has to call
//! `visibility_range_dither` to take part in the fade, see [`TEMPLATE_SHADER`].
//!
//! # Depth of field
//!
//! A camera with depth of field set up in the editor carries [`MgeDepthOfField`]
//! next to [`MgeCamera`]. As soon as you make the entity a `Camera3d` it gets
//! bevy's `DepthOfField`, nothing else has to be done. It only shows on
//! perspective cameras and not on WebGL2. Gaussian blur is the cheap mode, bokeh
//! costs more. [`DofSettings`] is the graphics option of the game:
//!
//! ```ignore
//! fn low_quality(mut dof: ResMut<DofSettings>) {
//!     dof.mode = Some(DofMode::Gaussian); // never pay for bokeh
//!     dof.max_blur = Some(24.0); // smaller blur is cheaper
//!     // dof.enabled = false removes the effect, it then costs nothing
//! }
//! ```
//!
//! # Sky and time of day
//!
//! A 3d map with a sky set up in the editor carries [`MapSky`] on its root. The
//! runtime draws it, moves suns and moons, drives their lights, the ambient
//! light and, if the map asks for it, fog, hdr, bloom and tonemapping of the
//! cameras. [`TimeOfDay`] is the clock, [`SkyStatus`] what the sky looks like
//! right now:
//!
//! ```ignore
//! fn clock(mut time: ResMut<TimeOfDay>, status: Res<SkyStatus>) {
//!     time.hour = 21.5; // jump to the evening
//!     time.speed = 4.0; // four times as fast as the map says
//!     time.paused = true; // or drive `hour` yourself
//!     let night = status.state.day_factor < 0.1;
//! }
//! ```
//!
//! Every part can be taken over. [`SkyConfig`] in [`MgePlugin`] switches the
//! sky, the clock, the lights or the ambient light off, [`SkyCameraSettings`]
//! the camera effects. A camera with [`NoSkyCamera`] is never touched, what a
//! camera already has is never overwritten. The sky also lights the cameras
//! from all around in place of the flat ambient light, [`SkyLight`] holds
//! what they are given. Change or insert [`MapSky`] at
//! runtime to swap the sky, remove it to have none.
//!
//! To draw the sky yourself put [`MapSkyShader`] on the root of the map, or
//! pick a shader in the editor. It replaces only the fragment stage and gets
//! everything the built in sky gets, start from [`SKY_TEMPLATE_SHADER`].
//!
//! # Graphics options
//!
//! [`GraphicsSettings`] is everything an options menu offers in one resource:
//! vsync, window mode and resolution, anti-aliasing, shadows, textures, detail
//! levels and effects. Hand it to [`MgePlugin`] and change it whenever the
//! player does, the runtime carries it to the window, the cameras and the
//! lights:
//!
//! ```ignore
//! app.add_plugins(MgePlugin {
//!     graphics: GraphicsSettings::load_or_default("graphics.ron"),
//!     ..default()
//! });
//!
//! fn menu(mut graphics: ResMut<GraphicsSettings>) {
//!     graphics.apply_preset(GraphicsPreset::Medium); // keeps the display
//!     graphics.display.vsync = Vsync::Off;
//!     graphics.shadows.distance = 200.0; // any single value
//!     let _ = graphics.save("graphics.ron");
//! }
//! ```
//!
//! None of it is in your way. A group is only carried over when it changes,
//! so what stays at its default leaves your window, your cameras and
//! [`RenderSettings`], [`LodSettings`], [`DofSettings`] and [`SkyConfig`] as
//! you set them up. [`GraphicsConfig`] hands whole groups back to you, for
//! example the window, [`NoGraphicsSettings`] keeps one camera or light out,
//! and with `all_cameras` off only cameras with [`GraphicsCamera`] follow.
//! Texture options show on what is loaded after the change,
//! [`GraphicsSettings::needs_reload`] tells when that is the case.
//!
//! # Animation
//!
//! A model with an animator set up in the editor carries [`MgeAnimator`] as
//! soon as it spawns, it plays the state the animator starts with. The game
//! only sets the parameters its transitions and blends read:
//!
//! ```ignore
//! fn hero(mut animators: Query<(&mut MgeAnimator, &Velocity), With<Hero>>) {
//!     for (mut animator, velocity) in &mut animators {
//!         animator.set_float("speed", velocity.length());
//!         if velocity.jumped {
//!             animator.trigger("jump");
//!         }
//!     }
//! }
//! ```
//!
//! Without an animator a few clips do, by the names you give them. Calling
//! `play` every frame is fine, it only does something when the state changes:
//!
//! ```ignore
//! commands.entity(hero).insert(MgeAnimator::from_clips([
//!     ("idle", server.load("my_world/assets/anims/hero/idle.anim.ron")),
//!     ("run", server.load("my_world/assets/anims/hero/run.anim.ron")),
//! ]));
//! animator.play("run"); // blends over within DEFAULT_FADE seconds
//! animator.play_with("idle", 0.4); // or within a time of your own
//! animator.replay("hit"); // from its start, also when it is playing
//! ```
//!
//! The animator finds its bones by their name among the entities below it, so
//! it works on a model, on a prefab and on entities you spawn yourself, and a
//! clip made for one model plays on every model with the same bone names.
//! [`MgeSkeleton::bone`] hands out the entity of a bone to attach things to.
//! What is asked for before the files have loaded is done once they have, a
//! name that does not exist is reported once in the log.
//!
//! Markers set in the timeline arrive as [`AnimEvent`], states as
//! [`AnimStateEntered`] and [`AnimFinished`], all on the entity of the animator:
//!
//! ```ignore
//! commands.entity(hero).observe(|event: On<AnimEvent>| {
//!     if event.name == "footstep" { /* play a sound */ }
//! });
//! ```
//!
//! A clip with root motion moves the entity of the animator instead of the
//! bone. [`RootMotion`] holds what the last frame moved, set
//! `apply_root_motion` to false to move the entity yourself, a character
//! controller for instance. The bones are written in [`MgeAnimSystems::Pose`]
//! in `PostUpdate`, put what corrects them into [`MgeAnimSystems::Ik`]. An
//! animator that is paused costs nothing and leaves its bones to you.
//!
//! A hand or a foot goes to a place in the world by the IK chain set up for
//! it in the animation workspace, the chains of a model come along as
//! [`MgeRig`]. The pose of the clips stays underneath, so a target blends in
//! and out within `ik_fade` seconds:
//!
//! ```ignore
//! animator.set_ik("right arm", door_handle); // world space
//! animator.set_ik_weight("right arm", 0.5);
//! animator.clear_ik("right arm");
//! animator.look_at("mixamorig:Head", enemy); // no further than DEFAULT_LOOK_LIMIT
//! // or let an entity pull the chain for as long as it lives
//! commands.spawn((Transform::from_translation(at), IkGoal::new(hero, "right arm")));
//! ```
//!
//! [`IkTarget`] also takes the way the end shall face and where the middle
//! bends to. Without a rig, [`MgeAnimator::with_ik_chain`] names a chain in
//! code. [`MgePose`] holds the pose of the clips before any of this.
//!
//! With the feature `avian3d`, `FootIk` keeps both feet on the colliders
//! under them and lowers the hips for the foot that stands lower:
//!
//! ```ignore
//! commands.entity(hero).insert(FootIk::new("left leg", "right leg", "mixamorig:Hips"));
//! ```
//!
//! A clip made for another model plays on this one too, as long as both have
//! body parts the editor knows: hips, spine, arms, legs. The clip is brought
//! over once when it arrives and plays like any other after that, a smaller
//! body walks a shorter way. Set `animator.retarget = false` to play clips by
//! bone names only.
//!
//! Clips also move the morph targets (blend shapes) of a model, a face for
//! one. A game holds a shape by its name over whatever the clips say:
//!
//! ```ignore
//! animator.set_morph("smile", 0.8);
//! animator.clear_morph("smile"); // back to the clips
//! ```
//!
//! A shape no clip names and the game does not hold is left alone, so code
//! that writes `MorphWeights` itself keeps working.

pub use mge_format as format;
/// Numbers beyond `f64` with their formatting and growth curves.
pub use mge_num as num;

mod anim;
pub mod assets;
pub mod audio;
pub mod behavior;
#[cfg(feature = "bench")]
pub mod bench;
mod bones;
mod capture;
#[cfg(feature = "avian3d")]
pub mod cast;
#[cfg(feature = "avian3d")]
pub mod combat;
pub mod components;
pub mod controller;
mod cubemap;
pub mod decal;
mod dof;
#[cfg(feature = "avian3d")]
mod feet;
mod fog;
pub mod follow;
pub mod follow2d;
pub mod game;
pub mod glass;
mod graphics;
mod ik;
pub mod input;
pub mod interact;
pub mod joint;
pub mod launch;
mod lod;
mod look;
pub mod mipmaps;
pub mod mods;
pub mod nav;
pub mod origin;
pub mod particles;
pub mod paths;
pub mod perception;
#[cfg(feature = "avian2d")]
mod physics2d;
#[cfg(feature = "avian3d")]
mod physics3d;
pub mod platform;
mod probe;
pub mod profile;
pub mod ragdoll;
mod render;
pub mod server;
pub mod shader_material;
mod sky;
mod spawn;
pub mod spline;
pub mod sprite_anim;
pub mod stats;
pub mod stream;
pub mod tables;
pub mod terrain;
pub mod text;
pub mod texture;
pub mod texture_filter;
mod tilemap;
pub mod trigger;
#[cfg(feature = "ui")]
pub mod ui;
pub mod vehicle;
mod volume;
pub mod water;
pub mod wind;
#[cfg(feature = "window")]
pub mod window;

use bevy::prelude::*;

pub use anim::{
    AnimEvent, AnimFinished, AnimStateEntered, BonesPending, DEFAULT_FADE, EventValue,
    MgeAnimSystems, MgeAnimator, MgeAnimatorAsset, MgeAnimatorLoader, MgeClip, MgeClipLoader,
    MgeSkeleton, RootMotion,
};
pub use assets::{
    MgeCollider, MgeLoadError, MgeMap, MgeMaterial, MgePrefab, MgeTerrainTile, MgeWorld,
};
pub use bones::MgeBoneFollow;
pub use components::*;
pub use dof::{DofSettings, MgeDepthOfField, depth_of_field};
#[cfg(feature = "avian3d")]
pub use feet::{DEFAULT_FOOT_SMOOTH, DEFAULT_MAX_STEP, FootIk};
pub use fog::{FogVolumePart, MgeFogVolume, box_density, height_density};
pub use graphics::{
    AmbientOcclusion, AntiAliasing, Capabilities, DepthOfFieldQuality, DetailSettings, DisplayMode,
    DisplaySettings, DrawCalls, EffectSettings, GraphicsCamera, GraphicsConfig, GraphicsError,
    GraphicsPreset, GraphicsSettings, NoGraphicsSettings, ShadowFiltering, ShadowSettings,
    TextureSettings, Vsync,
};
pub use ik::{DEFAULT_IK_FADE, DEFAULT_LOOK_LIMIT, IkGoal, IkTarget, MgePose, MgeRig};
pub use lod::per_view_plugin as lod_per_view_plugin;
pub use lod::{
    LOD_MESH_NAME, LodBias, LodCopyOf, LodCrossfade, LodLevel, LodOf, LodOverride, LodPerView,
    LodSettings, MgeLod, MgeLodMeshes, ModelLod,
};
pub use look::{LookSettings, LookSystems, MapLookCamera, NoMapLook};
pub use probe::{ProbeCamera, ProbeSystems, ReflectionProbe, ReflectionProbeSettings};
pub use render::{RenderSettings, render_plugin};
pub use shader_material::{BAKE_DEF, MgeShaderExt, MgeShaderMaterial, TEMPLATE_SHADER};
pub use sky::{
    CloudWeather, MapSky, MapSkyShader, MgeSkyMaterial, NoSkyCamera, SKY_TEMPLATE_SHADER,
    SkyBodyUniform, SkyCamera, SkyCameraSettings, SkyClouds, SkyConfig, SkyLight, SkyMoon,
    SkyMotion, SkyStatus, SkySun, SkySystems, SkyUniform, TimeOfDay, blend_clouds, ground_cover,
    sky_cover,
};
pub use spawn::{
    MeshCache, apply_overrides, patch_entity, resolve_prefab, shape_mesh, variant_diff,
    variant_entities, with_overrides,
};
pub use volume::{
    AmbientCube, LightVolume, LightVolumeSettings, MgeLightBake, VolumeSystems, cell_point,
    light_box,
};

pub mod prelude {
    pub use crate::anim::{
        AnimEvent, AnimFinished, AnimStateEntered, EventValue, MgeAnimSystems, MgeAnimator,
        MgeAnimatorAsset, MgeClip, MgeSkeleton, RootMotion,
    };
    pub use crate::assets::{MgeCollider, MgeMap, MgeMaterial, MgePrefab, MgeWorld};
    pub use crate::audio::{
        Audio, AudioListener, AudioSettings, AudioSource, AudioSourcesEnabled, PlayOptions,
        ReverbZone,
    };
    pub use crate::behavior::{
        BehaviorAction, BehaviorActionStopped, BehaviorActions, BehaviorActionsExt, BehaviorStatus,
        BehaviorTick, BoardValue, MgeBehavior, MgeBehaviorAsset,
    };
    pub use crate::bones::MgeBoneFollow;
    #[cfg(feature = "avian3d")]
    pub use crate::cast::{CastFilter, Casts, Hit};
    #[cfg(feature = "avian3d")]
    pub use crate::combat::{
        Damage, DamageElsewhere, Damaged, Died, Health, HitZone, HitZones, Inventory, ItemStack,
        Loadout, Projectile, ProjectileHit, Rewind, ShotFired, Weapon, WeaponIntent, WeaponState,
    };
    pub use crate::components::*;
    #[cfg(feature = "avian3d")]
    pub use crate::controller::CharacterSim;
    pub use crate::controller::{
        CharacterController, CharacterControllerDef, CharacterSnapshot, CharacterState, Fling,
        Jumped, Landed, Led, MoveIntent, Puppet, drive_animator,
    };
    pub use crate::decal::{Decal, DecalCommands, DecalQuad};
    pub use crate::dof::{DofSettings, MgeDepthOfField};
    #[cfg(feature = "avian3d")]
    pub use crate::feet::FootIk;
    pub use crate::fog::MgeFogVolume;
    pub use crate::follow::{
        CameraInput, FollowCamera, FollowCameraDef, FollowMode, FollowPaused, camera_relative,
    };
    pub use crate::follow2d::{Follow2d, Follow2dDef};
    pub use crate::format::{AudioBus, AudioBusDef, AudioDef, ReverbZoneDef};
    pub use crate::game::{FileRef, GameComponents, GameComponentsExt, MgeIndex};
    pub use crate::graphics::{
        AmbientOcclusion, AntiAliasing, Capabilities, DepthOfFieldQuality, DisplayMode, DrawCalls,
        GraphicsCamera, GraphicsConfig, GraphicsPreset, GraphicsSettings, NoGraphicsSettings,
        ShadowFiltering, Vsync,
    };
    pub use crate::ik::{IkGoal, IkTarget, MgePose, MgeRig};
    pub use crate::input::{
        ActionDef, ActionKind, Actions, Binding, Bindings, BindingsFile, Device, InputAppExt,
        PadStick, Rebind, RebindDone, Sign, Source,
    };
    #[cfg(feature = "picking")]
    pub use crate::interact::{Clicked, HoverEnded, HoverStarted};
    pub use crate::interact::{Hover, Hovered3d, Interactable, InteractionEnabled};
    pub use crate::joint::{Joint, JointBroke, JointDef, JointKind, JointMotorDef, JointTick};
    pub use crate::launch::{Launch, LaunchError, LaunchFailed, LaunchPlugin, Manifest};
    pub use crate::lod::{
        LodBias, LodCopyOf, LodCrossfade, LodLevel, LodOf, LodOverride, LodPerView, LodSettings,
        ModelLod,
    };
    pub use crate::look::{LookSettings, LookSystems, MapLookCamera, NoMapLook};
    pub use crate::mods::{Mod, ModInfo, Mods};
    pub use crate::nav::{
        Arrived, Nav, NavAgent, NavAgentDef, NavMesh, NavMeshDef, NavObstacle, NavObstacleDef,
        NavPath, NavTick, PathFailed,
    };
    pub use crate::num::{Big, Growth, ModOp, Modifier, Total};
    pub use crate::origin::{OriginHeld, OriginShifted, WorldOrigin};
    pub use crate::particles::{
        EffectAlive, EffectFinished, Effects, MgeEffect, ParticleBudget, ParticleCount,
        ParticleEffect, ParticleSystems, ParticlesPaused,
    };
    pub use crate::perception::{
        Heard, Known, Lost, Noise, Perception, PerceptionTick, ShotLoudness, Spotted,
    };
    pub use crate::probe::{ProbeCamera, ProbeSystems, ReflectionProbe, ReflectionProbeSettings};
    pub use crate::ragdoll::{Limp, Ragdoll, RagdollDef, RagdollTick};
    pub use crate::render::RenderSettings;
    pub use crate::server::HeadlessPlugins;
    pub use crate::sky::{
        MapSky, MapSkyShader, NoSkyCamera, SkyCamera, SkyCameraSettings, SkyConfig, SkyLight,
        SkyMoon, SkyStatus, SkySun, SkySystems, TimeOfDay,
    };
    pub use crate::spline::{
        Path, PathAlign, PathCurve, PathDef, PathEnd, PathEnded, PathFollower, PathFollowerDef,
        PathPointPassed, Paths, PathsRunning,
    };
    pub use crate::sprite_anim::{
        Flipbook, MgeSpriteSheet, SheetSprite, SpriteAnimEvent, SpriteAnimFinished, SpriteAnimator,
        SpriteCommands, SpriteSheet,
    };
    pub use crate::stats::Stats;
    pub use crate::stream::StreamAnchor;
    pub use crate::tables::{MgeTable, Row, TableChanged, TableHandles, Tables};
    pub use crate::terrain::{
        MgeTerrain, MgeTerrainCollider, Terrain, TerrainTileEntity, TerrainTiles,
    };
    pub use crate::text::{
        Category, LanguageChanged, MgeLang, MgeTexts, TextArg, Texts, best_match, native_name,
        plural, system_language,
    };
    pub use crate::trigger::{Entered, Left, Occupants, Trigger};
    #[cfg(feature = "ui")]
    pub use crate::ui::{
        MgeUi, Ui, UiAction, UiBlocksGame, UiFocus, UiFocused, UiFollow, UiFonts, UiItem,
        UiMotionEnabled, UiNavigation, UiNode, UiNumberFormat, UiRoot, UiSlot, UiValue, UiValues,
        UiValuesOverride, UiWorldCamera, handle_rebind_actions, publish_bindings,
    };
    pub use crate::vehicle::{
        Vehicle, VehicleDef, VehicleIntent, VehicleTick, WheelDef, WheelState,
    };
    pub use crate::volume::{LightVolume, LightVolumeSettings, VolumeSystems};
    pub use crate::water::{Sea, WantsDepthPrepass, Water, Waters};
    #[cfg(feature = "window")]
    pub use crate::window::WindowIconPlugin;
    pub use crate::{ActiveWorld, MgeCommandsExt, MgePlugin, MgeSystems};
    pub use mge_format::PerceptionDef;
    pub use mge_format::ReflectionProbeDef;
    pub use mge_format::{
        BehaviorDef, BehaviorKind, BehaviorNodeDef, KeyDef, KeyKind, KeyTest, SetValue,
    };
    pub use mge_format::{DecalBlend, DecalDef, SeaDef, WaterDef, WaterLook, WaterShape};
}

/// The world [`MapByName`] and [`PrefabByName`] are looked up in.
#[derive(Resource, Debug, Clone)]
pub struct ActiveWorld(pub Handle<MgeWorld>);

#[derive(Resource, Debug, Clone)]
pub(crate) struct MgeSettings {
    pub apply_map_settings: bool,
    pub spawn_budget: Option<std::time::Duration>,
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
    /// Detail levels of models, later changed through the [`LodSettings`] resource.
    pub lod: LodSettings,
    /// Depth of field of cameras, later changed through the [`DofSettings`] resource.
    pub depth_of_field: DofSettings,
    /// Sky and day night cycle, later changed through the [`SkyConfig`] resource.
    pub sky: SkyConfig,
    /// Shadows and draw calls, later changed through the [`RenderSettings`] resource.
    pub render: RenderSettings,
    /// The graphics options of the game, later changed through the
    /// [`GraphicsSettings`] resource. What is not at its default here wins
    /// over the fields above.
    pub graphics: GraphicsSettings,
    /// Which of the graphics options the runtime carries out.
    pub graphics_config: GraphicsConfig,
    /// Pointing at and clicking [`Interactable`] entities, with the `picking`
    /// feature. An editor turns it off.
    pub interaction: bool,
    /// Time a frame may spend on spawning the entities of a map. A big map then
    /// comes over several frames instead of holding one up, [`MapSpawning`] on its
    /// root tells how far it is and [`MapReady`] comes at the end.
    ///
    /// `None` spawns a map within one frame. Physics and game systems run on a map
    /// that is not complete yet, so set this only when the game waits for
    /// [`MapReady`], behind a loading screen for example.
    pub spawn_budget: Option<std::time::Duration>,
    /// Measures the frames and the sections of the runtime, see [`profile`].
    /// A game started with `MGE_PROFILE` measures without it.
    pub profile: bool,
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

/// Textures loaded from here on use these.
pub(crate) fn set_texture_options(anisotropy: u16, terrain_size: u32, fast_materials: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    ANISOTROPY.store(anisotropy.clamp(1, 16), Relaxed);
    TERRAIN_TEXTURE_SIZE.store(
        terrain_size
            .clamp(16, terrain::material::MAX_LAYER_TEXTURE_SIZE)
            .next_power_of_two(),
        Relaxed,
    );
    FAST_MATERIALS.store(fast_materials, Relaxed);
}

/// The anisotropy normal and surface maps are sampled with. Their detail is
/// blended into the lighting, more samples cost time and show nowhere.
pub(crate) fn data_anisotropy() -> u16 {
    anisotropy().min(4)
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
            lod: LodSettings::default(),
            depth_of_field: DofSettings::default(),
            sky: SkyConfig::default(),
            render: RenderSettings::default(),
            graphics: GraphicsSettings::platform_default(),
            graphics_config: GraphicsConfig::default(),
            interaction: true,
            spawn_budget: None,
            profile: false,
        }
    }
}

/// Bytes of textures and meshes sent to the gpu in one frame. A whole asset
/// always goes, so one larger than this still arrives the same frame.
/// 64 MiB stay under a frame on desktop gpus and keep a big model's textures
/// from all arriving together.
/// Size a mesh buffer starts at, a streamed world needs that much right away.
pub const MESH_SLAB_BYTES: u64 = 32 << 20;

pub const UPLOAD_BYTES_PER_FRAME: usize = 64 << 20;

impl Plugin for MgePlugin {
    fn build(&self, app: &mut App) {
        set_texture_options(
            self.anisotropy,
            self.terrain_texture_size,
            self.fast_materials,
        );
        // before the first asset loads, the rest follows with the first frame
        let textures = self.graphics.clone().clamped().textures;
        let config = &self.graphics_config;
        if config.enabled && config.textures && textures != TextureSettings::default() {
            set_texture_options(
                textures.anisotropy,
                textures.terrain_size,
                textures.fast_materials,
            );
        }
        interact::plugin(app, self.interaction);
        if !app.world().contains_resource::<launch::Launch>() {
            app.insert_resource(launch::Launch::from_env());
        }
        // needs the renderer, headless apps only get the asset type
        bevy::asset::embedded_asset!(app, "surface.wesl");
        bevy::asset::embedded_asset!(app, "terrain.wesl");
        bevy::asset::embedded_asset!(app, "water.wesl");
        bevy::asset::embedded_asset!(app, "screen_reflection.wesl");
        bevy::asset::embedded_asset!(app, "sky/sky.wesl");
        bevy::asset::embedded_asset!(app, "particles/particles.wesl");
        bevy::asset::embedded_asset!(app, "particles/buffer.wesl");
        bevy::asset::embedded_asset!(app, "particles/gpu.wesl");
        let rendered = app.is_plugin_added::<bevy::pbr::PbrPlugin>();
        if rendered {
            app.add_plugins(MaterialPlugin::<MgeShaderMaterial>::default())
                .insert_resource(bevy::render::render_asset::RenderAssetBytesPerFrame::new(
                    UPLOAD_BYTES_PER_FRAME,
                ));
            mipmaps::plugin(app);
            app.add_systems(Last, shader_material::forget_shaders);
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
            .add_systems(PreStartup, texture::find_block_support)
            .init_resource::<MeshCache>()
            .init_resource::<game::GameComponents>()
            .insert_resource(MgeSettings {
                apply_map_settings: self.apply_map_settings,
                spawn_budget: self.spawn_budget,
            })
            .init_resource::<spawn::SpawnPace>()
            .add_systems(
                PreUpdate,
                (
                    spawn::respawn_modified.run_if(
                        on_message::<AssetEvent<MgeMap>>
                            .or_else(on_message::<AssetEvent<MgePrefab>>),
                    ),
                    spawn::resolve_names,
                    spawn::spawn_maps,
                    spawn::respawn_entities,
                    spawn::stream_maps,
                    spawn::spawn_prefabs,
                )
                    .chain()
                    .in_set(MgeSystems::Spawn),
            );
        anim::plugin(app);
        bones::plugin(app);
        ik::plugin(app);
        lod::plugin(app, self.lod.clone());
        tilemap::plugin(app);
        terrain::sync::plugin(app);
        terrain::cover::plugin(app);
        sky::plugin(app, self.sky.clone());
        look::plugin(app);
        fog::plugin(app);
        wind::plugin(app);
        glass::plugin(app);
        probe::plugin(app, rendered);
        volume::plugin(app, rendered);
        graphics::plugin(app, self.graphics.clone(), self.graphics_config.clone());
        if rendered {
            // the default plugins leave it out, a map can ask for it
            use bevy::post_process::auto_exposure::AutoExposurePlugin;
            if !platform::is_web() && !app.is_plugin_added::<AutoExposurePlugin>() {
                app.add_plugins(AutoExposurePlugin);
            }
            render::plugin(app, self.render.clone());
            look::render_plugin(app);
            fog::render_plugin(app);
            volume::render_plugin(app);
            dof::plugin(app, self.depth_of_field.clone());
            terrain::material::plugin(app);
            sky::material::plugin(app);
            particles::material::plugin(app);
            app.add_plugins(particles::gpu::GpuParticlesPlugin);
            water::draw_plugin(app);
            decal::draw_plugin(app);
        }
        app.add_plugins((
            tables::TablePlugin,
            text::TextPlugin,
            trigger::TriggerPlugin,
        ));
        app.init_resource::<stats::Stats>();
        audio::plugin(app);
        input::plugin(app);
        particles::plugin(app);
        #[cfg(feature = "ui")]
        app.add_plugins(ui::InterfacePlugin);
        #[cfg(feature = "avian2d")]
        physics2d::plugin(app);
        #[cfg(feature = "avian3d")]
        physics3d::plugin(app);
        #[cfg(feature = "avian3d")]
        controller::plugin(app);
        #[cfg(feature = "avian3d")]
        combat::plugin(app);
        follow::plugin(app);
        follow2d::plugin(app);
        texture_filter::plugin(app);
        joint::plugin(app);
        vehicle::plugin(app);
        ragdoll::plugin(app);
        origin::plugin(app);
        nav::plugin(app);
        behavior::plugin(app);
        perception::plugin(app);
        let file = app.world().resource::<launch::Launch>().profile.clone();
        if self.profile || file.is_some() {
            profile::plugin(app, file);
        }
        spline::plugin(app);
        water::plugin(app);
        decal::plugin(app);
        sprite_anim::plugin(app);
        #[cfg(feature = "avian3d")]
        feet::plugin(app);
    }

    /// Every plugin has registered its components by now and no window is open yet.
    fn finish(&self, app: &mut App) {
        // a streamed world fills its mesh buffers within seconds, starting them
        // large spares the copies of growing them step by step
        if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render_app.insert_resource(bevy::render::mesh::allocator::MeshAllocatorSettings {
                slab_allocator_settings: bevy::render::slab_allocator::SlabAllocatorSettings {
                    min_slab_size: MESH_SLAB_BYTES,
                    growth_factor: 2.0,
                    ..default()
                },
                ..default()
            });
        }
        let Some(file) = app.world().resource::<launch::Launch>().schema.clone() else {
            return;
        };
        match game::write_schema(app.world(), &file) {
            Ok(()) => platform::exit(0),
            Err(error) => {
                eprintln!("could not write the schema to {}: {error}", file.display());
                platform::exit(1);
            }
        }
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
