//! Graphics options of a game in one resource.
//!
//! [`GraphicsSettings`] holds what an options menu offers: window and vsync,
//! anti-aliasing, shadows, textures, detail levels and effects. Change the
//! resource at any time, the runtime carries it to the window, the cameras,
//! the lights and its own resources.
//!
//! ```ignore
//! // the defaults
//! app.add_plugins(MgePlugin::default());
//!
//! // a preset with single values changed
//! let mut graphics = GraphicsSettings::preset(GraphicsPreset::Medium);
//! graphics.display.vsync = Vsync::Off;
//! graphics.shadows.distance = 200.0;
//! app.add_plugins(MgePlugin { graphics, ..default() });
//!
//! // later, from an options menu
//! fn low(mut graphics: ResMut<GraphicsSettings>) {
//!     graphics.apply_preset(GraphicsPreset::Low);
//! }
//! ```
//!
//! Nothing here is forced on a game. A group is only carried over when it
//! changes, what stays at its default leaves windows, cameras and the other
//! settings of [`MgePlugin`](crate::MgePlugin) as the game set them up.
//! [`GraphicsConfig`] turns whole groups off, [`NoGraphicsSettings`] keeps a
//! single camera or light out. Below the options sit [`RenderSettings`],
//! [`LodSettings`], [`DofSettings`] and [`SkyConfig`], which stay free to be
//! written directly.

use std::path::Path;
use std::time::Duration;

use bevy::platform::time::Instant;

use bevy::anti_alias::fxaa::Fxaa;
use bevy::anti_alias::taa::TemporalAntiAliasing;
use bevy::core_pipeline::prepass::{
    DeferredPrepass, DepthPrepass, MotionVectorPrepass, NormalPrepass,
};
use bevy::light::ShadowFilteringMethod;
use bevy::pbr::{
    DefaultOpaqueRendererMethod, ScreenSpaceAmbientOcclusion,
    ScreenSpaceAmbientOcclusionQualityLevel, ScreenSpaceReflections, ScreenSpaceTransmission,
};
use bevy::prelude::*;
use bevy::render::camera::{MipBias, TemporalJitter};
use bevy::window::{
    Monitor, MonitorSelection, PresentMode, PrimaryWindow, VideoModeSelection, WindowMode,
};
use mge_format::DofMode;
use serde::{Deserialize, Serialize};

use crate::dof::DofSettings;
use crate::lod::{LodCrossfade, LodSettings};
use crate::look::LookSettings;
use crate::render::RenderSettings;
use crate::sky::SkyConfig;

/// Every graphics option of a game, see the [module](self).
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicsSettings {
    pub display: DisplaySettings,
    pub anti_aliasing: AntiAliasing,
    pub shadows: ShadowSettings,
    pub textures: TextureSettings,
    pub detail: DetailSettings,
    pub effects: EffectSettings,
    /// Draw meshes directly instead of through draw calls built on the gpu,
    /// see [`RenderSettings::direct_drawing`].
    pub direct_drawing: DrawCalls,
}

/// The primary window.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplaySettings {
    pub vsync: Vsync,
    pub mode: DisplayMode,
    /// Size of the window in logical pixels, in exclusive fullscreen the
    /// resolution of the screen. `None` keeps what there is.
    pub resolution: Option<[u32; 2]>,
    /// Index of the monitor fullscreen goes to, `None` is the one the window
    /// is on.
    pub monitor: Option<usize>,
    /// Caps the frames per second, also without vsync.
    pub frame_limit: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Vsync {
    Off,
    #[default]
    On,
    /// Vsync that tears instead of stuttering when a frame comes late.
    Adaptive,
    /// No tearing and no waiting, the screen shows the newest finished frame.
    Mailbox,
}

impl Vsync {
    pub fn present_mode(self) -> PresentMode {
        match self {
            Vsync::Off => PresentMode::AutoNoVsync,
            Vsync::On => PresentMode::AutoVsync,
            Vsync::Adaptive => PresentMode::FifoRelaxed,
            Vsync::Mailbox => PresentMode::Mailbox,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DisplayMode {
    #[default]
    Windowed,
    /// A window without borders that covers the screen.
    Borderless,
    /// Exclusive fullscreen, changes the resolution of the screen.
    Fullscreen,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AntiAliasing {
    Off,
    /// Smooths edges in the finished image, the cheapest.
    Fxaa,
    Msaa2,
    #[default]
    Msaa4,
    Msaa8,
    /// Blends each frame with the ones before. Also calms shimmer inside
    /// surfaces, moving things can leave a trail.
    Taa,
}

impl AntiAliasing {
    pub fn msaa(self) -> Msaa {
        match self {
            AntiAliasing::Msaa2 => Msaa::Sample2,
            AntiAliasing::Msaa4 => Msaa::Sample4,
            AntiAliasing::Msaa8 => Msaa::Sample8,
            AntiAliasing::Off | AntiAliasing::Fxaa | AntiAliasing::Taa => Msaa::Off,
        }
    }

    pub fn is_msaa(self) -> bool {
        self.msaa() != Msaa::Off
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShadowSettings {
    /// Off keeps every light from casting shadows.
    pub enabled: bool,
    /// Cascades of directional lights, 1 to 4.
    pub cascades: usize,
    /// How far from the camera directional lights still cast shadows.
    pub distance: f32,
    /// Edge of the shadow maps of directional and spot lights, a power of two.
    pub map_size: usize,
    /// Edge of the six shadow maps of a point light, a power of two.
    pub point_map_size: usize,
    /// How many spot and point lights cast shadows at once, the nearest win.
    /// `None` lets every light cast that wants to.
    pub local_lights: Option<usize>,
    pub filtering: ShadowFiltering,
}

impl Default for ShadowSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            cascades: 4,
            distance: 150.0,
            map_size: 2048,
            point_map_size: 1024,
            local_lights: None,
            filtering: ShadowFiltering::Smooth,
        }
    }
}

/// How the edge of a shadow is softened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShadowFiltering {
    /// Four samples, hard edges.
    Fast,
    #[default]
    Smooth,
    /// Noise that [`AntiAliasing::Taa`] blends away, grainy without it.
    Temporal,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextureSettings {
    /// Anisotropic filtering of tiled textures, 1 to 16.
    pub anisotropy: u16,
    /// Largest edge of the terrain layer textures, a power of two up to 1024.
    pub terrain_size: u32,
    /// Fewer texture reads at the cost of blending, see
    /// [`MgePlugin::fast_materials`](crate::MgePlugin::fast_materials).
    pub fast_materials: bool,
}

impl Default for TextureSettings {
    fn default() -> Self {
        Self {
            anisotropy: 16,
            terrain_size: crate::terrain::material::MAX_LAYER_TEXTURE_SIZE,
            fast_materials: false,
        }
    }
}

/// Detail levels of models.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DetailSettings {
    /// Scales every switch distance, above 1 keeps detail for longer.
    pub bias: f32,
    /// Coarsest level that is used, `None` uses all of them.
    pub max_level: Option<u8>,
    pub crossfade: LodCrossfade,
}

impl Default for DetailSettings {
    fn default() -> Self {
        Self {
            bias: 1.0,
            max_level: None,
            crossfade: LodCrossfade::PerModel,
        }
    }
}

/// Effects of the camera. Hdr, bloom, fog and tonemapping are the ones a sky
/// asks for, off keeps the sky from setting them up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EffectSettings {
    pub hdr: bool,
    /// Needs hdr.
    pub bloom: bool,
    pub fog: bool,
    pub tonemapping: bool,
    pub depth_of_field: DepthOfFieldQuality,
    /// Darkens creases and where things touch. Not drawn with msaa.
    pub ambient_occlusion: AmbientOcclusion,
    /// Share of the particles that is emitted, 0 to 1.
    pub particles: f32,
    /// Share of the grass and ground cover that grows, 0 to 1, and how far
    /// it reaches as a part of its distance.
    pub ground_cover: f32,
    /// Whether water is coloured by its depth, with foam and soft edges.
    /// Costs a depth prepass.
    pub water_depth: bool,
    /// Whether the exposure follows the picture on maps that ask for it.
    /// Needs hdr.
    pub auto_exposure: bool,
    /// Whether the color grading of a map is applied.
    pub color_grading: bool,
    /// Whether the fog of a map that the sun shines through is drawn.
    pub volumetric_fog: bool,
    /// Whether the sky lights and is mirrored from all around instead of
    /// one ambient color.
    pub environment_light: bool,
    /// Whether the reflection probes of a map take their pictures and light.
    pub reflection_probes: bool,
    /// Whether the light volumes of a map take in the light that bounces
    /// and light matte surfaces with it.
    pub light_volumes: bool,
    /// Points a frame the light volumes that are live take in anew, 0 keeps
    /// them as they were taken in.
    pub live_light: u32,
    /// Whether smooth surfaces mirror what is on screen. Draws the scene
    /// deferred, so not with msaa.
    pub screen_reflections: bool,
}

impl Default for EffectSettings {
    fn default() -> Self {
        Self {
            hdr: true,
            bloom: true,
            fog: true,
            tonemapping: true,
            depth_of_field: DepthOfFieldQuality::Full,
            ambient_occlusion: AmbientOcclusion::Off,
            particles: 1.0,
            ground_cover: 1.0,
            water_depth: true,
            auto_exposure: true,
            color_grading: true,
            volumetric_fog: true,
            environment_light: true,
            reflection_probes: true,
            light_volumes: true,
            live_light: 1,
            screen_reflections: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DepthOfFieldQuality {
    Off,
    /// Every camera blurs with the cheap gaussian mode.
    Fast,
    /// As set up for each camera in the editor.
    #[default]
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AmbientOcclusion {
    #[default]
    Off,
    Low,
    Medium,
    High,
    Ultra,
}

impl AmbientOcclusion {
    fn quality(self) -> Option<ScreenSpaceAmbientOcclusionQualityLevel> {
        Some(match self {
            AmbientOcclusion::Off => return None,
            AmbientOcclusion::Low => ScreenSpaceAmbientOcclusionQualityLevel::Low,
            AmbientOcclusion::Medium => ScreenSpaceAmbientOcclusionQualityLevel::Medium,
            AmbientOcclusion::High => ScreenSpaceAmbientOcclusionQualityLevel::High,
            AmbientOcclusion::Ultra => ScreenSpaceAmbientOcclusionQualityLevel::Ultra,
        })
    }
}

/// How meshes reach the gpu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DrawCalls {
    /// Built on the cpu. Measured faster from a handful up to 100 000 objects.
    #[default]
    Direct,
    /// Built on the gpu.
    Indirect,
    /// Built on the gpu, without what other things hid a frame ago. Pays
    /// where much is hidden: rooms, streets, a dense wood.
    Culled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GraphicsPreset {
    Low,
    Medium,
    High,
    Ultra,
    /// What a browser draws well, the start of a game in a page. Not one of
    /// [`ALL`](Self::ALL), a desktop has no use for it.
    Web,
}

impl GraphicsPreset {
    pub const ALL: [GraphicsPreset; 4] = [
        GraphicsPreset::Low,
        GraphicsPreset::Medium,
        GraphicsPreset::High,
        GraphicsPreset::Ultra,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GraphicsPreset::Low => "Low",
            GraphicsPreset::Medium => "Medium",
            GraphicsPreset::High => "High",
            GraphicsPreset::Ultra => "Ultra",
            GraphicsPreset::Web => "Web",
        }
    }
}

/// What the platform can draw. The options are held to it, a menu hides
/// what is off here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub depth_of_field: bool,
    /// Ambient occlusion.
    pub ssao: bool,
    /// Reading the depth of the scene: water coloured by its depth, decals.
    pub depth_reads: bool,
    pub msaa: bool,
    /// Blending frames over time, and the shadow filtering that needs it.
    pub taa: bool,
    pub auto_exposure: bool,
    /// Fog that lights shine through in shafts.
    pub volumetric_fog: bool,
    /// Probes that light with a picture of what is around them.
    pub reflection_probes: bool,
    /// Light volumes, bevy reads them only off the web.
    pub light_volumes: bool,
    /// Deferred drawing and what mirrors the screen with it.
    pub screen_reflections: bool,
    /// [`ShadowFiltering::Temporal`].
    pub shadows_filtering_high: bool,
    /// Cascades a directional light can have.
    pub shadow_cascades: usize,
    /// Spot and point lights that can cast shadows at once, `None` is any number.
    pub local_shadows: Option<usize>,
}

impl Capabilities {
    /// A desktop.
    pub const ALL: Self = Self {
        depth_of_field: true,
        ssao: true,
        depth_reads: true,
        msaa: true,
        taa: true,
        auto_exposure: true,
        volumetric_fog: true,
        reflection_probes: true,
        light_volumes: true,
        screen_reflections: true,
        shadows_filtering_high: true,
        shadow_cascades: 4,
        local_shadows: None,
    };

    /// A browser without webgpu: no compute shaders, the depth of the scene
    /// cannot be copied and shadow maps are single textures.
    pub const WEBGL2: Self = Self {
        depth_of_field: false,
        ssao: false,
        depth_reads: false,
        msaa: true,
        taa: false,
        auto_exposure: false,
        volumetric_fog: false,
        reflection_probes: false,
        light_volumes: false,
        screen_reflections: false,
        shadows_filtering_high: false,
        shadow_cascades: 1,
        local_shadows: Some(1),
    };

    /// What this platform can do.
    pub fn detect() -> Self {
        if crate::platform::is_web() {
            Self::WEBGL2
        } else {
            Self::ALL
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GraphicsError {
    #[error("could not access the graphics settings: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not read the graphics settings: {0}")]
    Read(#[from] ron::error::SpannedError),
    #[error("could not write the graphics settings: {0}")]
    Write(#[from] ron::Error),
}

impl GraphicsSettings {
    /// The options of a preset with the default display. High is the default.
    pub fn preset(preset: GraphicsPreset) -> Self {
        let high = Self::default();
        match preset {
            GraphicsPreset::Low => Self {
                anti_aliasing: AntiAliasing::Fxaa,
                shadows: ShadowSettings {
                    cascades: 2,
                    distance: 60.0,
                    map_size: 1024,
                    point_map_size: 512,
                    local_lights: Some(1),
                    filtering: ShadowFiltering::Fast,
                    ..high.shadows
                },
                textures: TextureSettings {
                    anisotropy: 4,
                    terrain_size: 512,
                    fast_materials: true,
                },
                detail: DetailSettings {
                    bias: 0.7,
                    crossfade: LodCrossfade::Off,
                    ..high.detail
                },
                effects: EffectSettings {
                    hdr: false,
                    bloom: false,
                    depth_of_field: DepthOfFieldQuality::Off,
                    particles: 0.5,
                    ground_cover: 0.4,
                    water_depth: false,
                    auto_exposure: false,
                    volumetric_fog: false,
                    reflection_probes: false,
                    light_volumes: false,
                    live_light: 0,
                    environment_light: false,
                    ..high.effects
                },
                ..high
            },
            GraphicsPreset::Medium => Self {
                anti_aliasing: AntiAliasing::Msaa2,
                shadows: ShadowSettings {
                    cascades: 3,
                    distance: 100.0,
                    local_lights: Some(2),
                    ..high.shadows
                },
                textures: TextureSettings {
                    anisotropy: 8,
                    ..high.textures
                },
                effects: EffectSettings {
                    depth_of_field: DepthOfFieldQuality::Fast,
                    particles: 0.75,
                    ground_cover: 0.7,
                    ..high.effects
                },
                ..high
            },
            GraphicsPreset::High => high,
            GraphicsPreset::Web => Self {
                anti_aliasing: AntiAliasing::Fxaa,
                shadows: ShadowSettings {
                    // one cascade has to cover all of it
                    cascades: 1,
                    distance: 50.0,
                    local_lights: Some(1),
                    ..high.shadows
                },
                textures: TextureSettings {
                    anisotropy: 8,
                    ..high.textures
                },
                effects: EffectSettings {
                    depth_of_field: DepthOfFieldQuality::Off,
                    particles: 0.75,
                    ground_cover: 0.7,
                    water_depth: false,
                    auto_exposure: false,
                    volumetric_fog: false,
                    reflection_probes: false,
                    light_volumes: false,
                    live_light: 0,
                    ..high.effects
                },
                ..high
            },
            GraphicsPreset::Ultra => Self {
                anti_aliasing: AntiAliasing::Msaa8,
                shadows: ShadowSettings {
                    distance: 250.0,
                    map_size: 4096,
                    point_map_size: 2048,
                    ..high.shadows
                },
                detail: DetailSettings {
                    bias: 1.5,
                    ..high.detail
                },
                effects: EffectSettings {
                    live_light: 2,
                    ..high.effects
                },
                ..high
            },
        }
    }

    /// Sets everything but the display to a preset.
    pub fn apply_preset(&mut self, preset: GraphicsPreset) {
        let display = std::mem::take(&mut self.display);
        *self = Self {
            display,
            ..Self::preset(preset)
        };
    }

    /// The preset these options are, the display aside. `None` is custom.
    pub fn matching_preset(&self) -> Option<GraphicsPreset> {
        let presets = GraphicsPreset::ALL.into_iter().chain([GraphicsPreset::Web]);
        presets.into_iter().find(|preset| {
            let preset = Self::preset(*preset);
            self.anti_aliasing == preset.anti_aliasing
                && self.shadows == preset.shadows
                && self.textures == preset.textures
                && self.detail == preset.detail
                && self.effects == preset.effects
                && self.direct_drawing == preset.direct_drawing
        })
    }

    /// What a game starts with: high on a desktop, [`GraphicsPreset::Web`]
    /// in a browser.
    pub fn platform_default() -> Self {
        if Capabilities::detect() == Capabilities::ALL {
            Self::default()
        } else {
            Self::preset(GraphicsPreset::Web)
        }
    }

    /// The options without what the platform cannot draw.
    pub fn limited(mut self, can: &Capabilities) -> Self {
        if !can.taa && self.anti_aliasing == AntiAliasing::Taa {
            self.anti_aliasing = AntiAliasing::Fxaa;
        }
        if !can.msaa && self.anti_aliasing.is_msaa() {
            self.anti_aliasing = AntiAliasing::Fxaa;
        }
        let shadows = &mut self.shadows;
        shadows.cascades = shadows.cascades.min(can.shadow_cascades.max(1));
        if let Some(most) = can.local_shadows {
            shadows.local_lights =
                Some(shadows.local_lights.map_or(most, |lights| lights.min(most)));
        }
        if !can.shadows_filtering_high && shadows.filtering == ShadowFiltering::Temporal {
            shadows.filtering = ShadowFiltering::Smooth;
        }
        let effects = &mut self.effects;
        if !can.depth_of_field {
            effects.depth_of_field = DepthOfFieldQuality::Off;
        }
        if !can.ssao {
            effects.ambient_occlusion = AmbientOcclusion::Off;
        }
        // decals go with the depth of the water
        effects.water_depth &= can.depth_reads;
        effects.auto_exposure &= can.auto_exposure;
        effects.volumetric_fog &= can.volumetric_fog;
        effects.reflection_probes &= can.reflection_probes;
        effects.light_volumes &= can.light_volumes;
        if !effects.light_volumes {
            effects.live_light = 0;
        }
        effects.screen_reflections &= can.screen_reflections;
        self
    }

    /// The options with every value in its range, what does not go together
    /// resolved and what the platform cannot draw taken out. The runtime
    /// draws with these.
    pub fn clamped(self) -> Self {
        let mut limited = self.limited(&Capabilities::detect());
        limited.clamp();
        limited
    }

    fn clamp(&mut self) {
        let display = &mut self.display;
        display.frame_limit = display
            .frame_limit
            .filter(|limit| limit.is_finite() && *limit > 0.0)
            .map(|limit| limit.clamp(10.0, 1000.0));
        display.resolution = display
            .resolution
            .map(|[width, height]| [width.clamp(320, 16384), height.clamp(200, 16384)]);
        let shadows = &mut self.shadows;
        shadows.cascades = shadows.cascades.clamp(1, 4);
        shadows.distance = finite(shadows.distance, 150.0).clamp(1.0, 10_000.0);
        shadows.map_size = shadows.map_size.clamp(256, 8192).next_power_of_two();
        shadows.point_map_size = shadows.point_map_size.clamp(256, 4096).next_power_of_two();
        let textures = &mut self.textures;
        textures.anisotropy = textures.anisotropy.clamp(1, 16);
        textures.terrain_size = textures
            .terrain_size
            .clamp(16, crate::terrain::material::MAX_LAYER_TEXTURE_SIZE)
            .next_power_of_two();
        self.effects.live_light = self.effects.live_light.min(4);
        let detail = &mut self.detail;
        detail.bias = finite(detail.bias, 1.0).clamp(0.05, 10.0);
        if let LodCrossfade::Width(width) = &mut detail.crossfade {
            *width = finite(*width, 0.1).clamp(0.0, 1.0);
        }
        let effects = &mut self.effects;
        effects.bloom &= effects.hdr;
        effects.auto_exposure &= effects.hdr;
        // the anti-aliasing that was picked stays, the effect gives way
        if self.anti_aliasing.is_msaa() {
            effects.ambient_occlusion = AmbientOcclusion::Off;
            effects.screen_reflections = false;
        }
    }

    /// Whether a change from `old` only shows on assets loaded after it:
    /// textures keep the size and filtering they were loaded with.
    pub fn needs_reload(&self, old: &Self) -> bool {
        self.textures != old.textures
    }

    /// Reads options saved with [`save`](Self::save). Values the file does
    /// not name keep their default.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, GraphicsError> {
        let path = path.as_ref();
        let text = crate::platform::read_text(path)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        Ok(ron::de::from_str::<Self>(&text)?.clamped())
    }

    /// The saved options, what the platform starts with if there is no file
    /// or it is broken.
    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        match Self::load(path) {
            Ok(settings) => settings,
            Err(GraphicsError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                Self::platform_default()
            }
            Err(error) => {
                warn!("{}: {error}", path.display());
                Self::platform_default()
            }
        }
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), GraphicsError> {
        let path = path.as_ref();
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())?;
        Ok(crate::platform::write_text(path, &text)?)
    }
}

fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

/// Which groups of [`GraphicsSettings`] the runtime carries out. A group that
/// is off is left to the game entirely.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct GraphicsConfig {
    /// Off ignores the options altogether.
    pub enabled: bool,
    /// Vsync, window mode, resolution and frame limit of the primary window.
    pub display: bool,
    /// Anti-aliasing, shadow filtering, ambient occlusion and draw calls of
    /// the 3d cameras.
    pub cameras: bool,
    /// Every 3d camera takes the options. Off leaves it to those with a
    /// [`GraphicsCamera`].
    pub all_cameras: bool,
    /// Shadows of the lights, written to [`RenderSettings`].
    pub shadows: bool,
    pub textures: bool,
    /// Detail levels, written to [`LodSettings`].
    pub detail: bool,
    /// Written to [`SkyConfig`] and [`DofSettings`].
    pub effects: bool,
}

impl Default for GraphicsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            display: true,
            cameras: true,
            all_cameras: true,
            shadows: true,
            textures: true,
            detail: true,
            effects: true,
        }
    }
}

/// Keeps the graphics options away from a camera or a light: no
/// anti-aliasing or effects are put on the camera, the light keeps its
/// shadows and cascades.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct NoGraphicsSettings;

/// A camera that takes the graphics options while
/// [`GraphicsConfig::all_cameras`] is off.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct GraphicsCamera;

/// Prepasses the options put on a camera, only those are taken off again.
/// The camera got its transmissive pass from the screen reflections.
#[derive(Component)]
struct OwnTransmission;

#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
struct GraphicsPrepasses {
    depth: bool,
    normal: bool,
    motion: bool,
    deferred: bool,
}

pub(crate) fn plugin(app: &mut App, settings: GraphicsSettings, config: GraphicsConfig) {
    app.insert_resource(settings)
        .insert_resource(config)
        .add_systems(
            PostUpdate,
            (resources, display, cameras, deferred, other_cameras)
                .chain()
                .run_if(|config: Res<GraphicsConfig>| config.enabled)
                .before(crate::render::RenderSettingsSystems),
        )
        .add_systems(Last, frame_limit);
}

/// Carries changed groups to the resources below the options.
fn resources(
    settings: Res<GraphicsSettings>,
    config: Res<GraphicsConfig>,
    mut last: Local<GraphicsSettings>,
    mut render: Option<ResMut<RenderSettings>>,
    mut lod: Option<ResMut<LodSettings>>,
    mut dof: Option<ResMut<DofSettings>>,
    mut sky: Option<ResMut<SkyConfig>>,
    mut look: Option<ResMut<LookSettings>>,
    mut probes: Option<ResMut<crate::probe::ReflectionProbeSettings>>,
    mut volumes: Option<ResMut<crate::volume::LightVolumeSettings>>,
) {
    if !settings.is_changed() {
        return;
    }
    let now = settings.clone().clamped();
    if let Some(render) = &mut render {
        if config.shadows && now.shadows != last.shadows {
            let shadows = &now.shadows;
            render.shadows = shadows.enabled;
            render.shadow_cascades = shadows.cascades;
            render.shadow_distance = shadows.distance;
            render.shadow_map_size = shadows.map_size;
            render.point_shadow_map_size = shadows.point_map_size;
            render.local_shadows = shadows.local_lights;
        }
        if config.cameras && now.direct_drawing != last.direct_drawing {
            render.direct_drawing = now.direct_drawing == DrawCalls::Direct;
            render.occlusion_culling = now.direct_drawing == DrawCalls::Culled;
        }
    }
    if config.detail
        && now.detail != last.detail
        && let Some(lod) = &mut lod
    {
        lod.bias = now.detail.bias;
        lod.max_level = now.detail.max_level;
        lod.crossfade = now.detail.crossfade;
    }
    if config.effects && now.effects != last.effects {
        let effects = &now.effects;
        if let Some(sky) = &mut sky {
            sky.cameras.hdr = effects.hdr;
            sky.cameras.bloom = effects.bloom;
            sky.cameras.fog = effects.fog;
            sky.cameras.tonemapping = effects.tonemapping;
            sky.cameras.light = effects.environment_light;
        }
        if let Some(look) = &mut look {
            look.auto_exposure = effects.auto_exposure;
            look.grading = effects.color_grading;
            look.volumetric_fog = effects.volumetric_fog;
        }
        if let Some(probes) = &mut probes
            && probes.enabled != effects.reflection_probes
        {
            probes.enabled = effects.reflection_probes;
        }
        if let Some(volumes) = &mut volumes
            && volumes.enabled != effects.light_volumes
        {
            volumes.enabled = effects.light_volumes;
        }
        if let Some(volumes) = &mut volumes
            && volumes.live != effects.live_light
        {
            volumes.live = effects.live_light;
        }
        if let Some(dof) = &mut dof {
            dof.enabled = effects.depth_of_field != DepthOfFieldQuality::Off;
            dof.mode = match effects.depth_of_field {
                DepthOfFieldQuality::Fast => Some(DofMode::Gaussian),
                DepthOfFieldQuality::Off | DepthOfFieldQuality::Full => None,
            };
        }
    }
    if config.textures && now.textures != last.textures {
        let textures = &now.textures;
        crate::set_texture_options(
            textures.anisotropy,
            textures.terrain_size,
            textures.fast_materials,
        );
    }
    *last = now;
}

fn display(
    settings: Res<GraphicsSettings>,
    config: Res<GraphicsConfig>,
    mut last: Local<DisplaySettings>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    monitors: Query<&Monitor>,
) {
    if !config.display || !settings.is_changed() {
        return;
    }
    let now = settings.clone().clamped().display;
    if now == *last {
        return;
    }
    // without a window yet the options are carried out once there is one
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    if now.vsync != last.vsync {
        window.present_mode = now.vsync.present_mode();
    }
    if (now.mode, now.resolution, now.monitor) != (last.mode, last.resolution, last.monitor) {
        let monitor = now
            .monitor
            .map_or(MonitorSelection::Current, MonitorSelection::Index);
        match now.mode {
            DisplayMode::Windowed => {
                window.mode = WindowMode::Windowed;
                if let Some([width, height]) = now.resolution {
                    window.resolution.set(width as f32, height as f32);
                }
            }
            DisplayMode::Borderless => window.mode = WindowMode::BorderlessFullscreen(monitor),
            DisplayMode::Fullscreen => {
                let video = now.resolution.and_then(|size| {
                    let wanted = UVec2::from(size);
                    let on = |index: usize| monitors.iter().nth(index).into_iter();
                    let modes = |monitor: &Monitor| {
                        monitor
                            .video_modes
                            .iter()
                            .filter(|mode| mode.physical_size == wanted)
                            .max_by_key(|mode| (mode.refresh_rate_millihertz, mode.bit_depth))
                            .copied()
                    };
                    match now.monitor {
                        Some(index) => on(index).find_map(modes),
                        None => monitors.iter().find_map(modes),
                    }
                });
                window.mode = WindowMode::Fullscreen(
                    monitor,
                    video.map_or(VideoModeSelection::Current, VideoModeSelection::Specific),
                );
            }
        }
    }
    *last = now;
}

/// What of the options lands on a camera.
#[derive(Clone, Copy, PartialEq, Default)]
struct CameraOptions {
    anti_aliasing: AntiAliasing,
    filtering: ShadowFiltering,
    ambient_occlusion: AmbientOcclusion,
    reflections: bool,
}

type GraphicsCameras<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Ref<'static, Camera3d>,
        Option<Ref<'static, GraphicsCamera>>,
        Option<&'static Msaa>,
        Has<Fxaa>,
        Has<TemporalAntiAliasing>,
        Option<&'static ShadowFilteringMethod>,
        Option<&'static ScreenSpaceAmbientOcclusion>,
        Has<ScreenSpaceReflections>,
        Option<&'static GraphicsPrepasses>,
        (
            Has<DepthPrepass>,
            Has<NormalPrepass>,
            Has<MotionVectorPrepass>,
            Has<DeferredPrepass>,
        ),
    ),
    Without<NoGraphicsSettings>,
>;

fn cameras(
    settings: Res<GraphicsSettings>,
    config: Res<GraphicsConfig>,
    mut last: Local<CameraOptions>,
    mut commands: Commands,
    cameras: GraphicsCameras,
) {
    if !config.cameras {
        return;
    }
    let now = if settings.is_changed() {
        let settings = settings.clone().clamped();
        CameraOptions {
            anti_aliasing: settings.anti_aliasing,
            filtering: settings.shadows.filtering,
            ambient_occlusion: settings.effects.ambient_occlusion,
            reflections: settings.effects.screen_reflections,
        }
    } else {
        *last
    };
    let changed = now != *last;
    // new cameras only get what differs from what they come with
    let custom = now != CameraOptions::default();
    *last = now;
    if !changed && !custom {
        return;
    }
    for (entity, camera, marked, msaa, fxaa, taa, filtering, occlusion, mirrors, owned, has) in
        &cameras
    {
        if !config.all_cameras && marked.is_none() {
            continue;
        }
        let new = camera.is_added() || marked.is_some_and(|marked| marked.is_added());
        if !changed && !new {
            continue;
        }
        let Ok(mut camera) = commands.get_entity(entity) else {
            continue;
        };
        let wanted = now.anti_aliasing.msaa();
        if msaa != Some(&wanted) {
            camera.try_insert(wanted);
        }
        match (now.anti_aliasing == AntiAliasing::Fxaa, fxaa) {
            (true, false) => {
                camera.try_insert(Fxaa::default());
            }
            (false, true) => {
                camera.try_remove::<Fxaa>();
            }
            _ => {}
        }
        let wants_taa = now.anti_aliasing == AntiAliasing::Taa;
        match (wants_taa, taa) {
            (true, false) => {
                camera.try_insert(TemporalAntiAliasing::default());
            }
            (false, true) => {
                camera.try_remove::<(TemporalAntiAliasing, TemporalJitter, MipBias)>();
            }
            _ => {}
        }
        let wanted = match now.filtering {
            ShadowFiltering::Fast => ShadowFilteringMethod::Hardware2x2,
            ShadowFiltering::Smooth => ShadowFilteringMethod::Gaussian,
            ShadowFiltering::Temporal => ShadowFilteringMethod::Temporal,
        };
        if filtering != Some(&wanted) {
            camera.try_insert(wanted);
        }
        let quality = now.ambient_occlusion.quality();
        match (quality, occlusion) {
            (Some(quality), Some(occlusion)) if occlusion.quality_level == quality => {}
            (Some(quality), occlusion) => {
                camera.try_insert(ScreenSpaceAmbientOcclusion {
                    quality_level: quality,
                    ..occlusion.cloned().unwrap_or_default()
                });
            }
            (None, Some(_)) => {
                camera.try_remove::<ScreenSpaceAmbientOcclusion>();
            }
            (None, None) => {}
        }

        match (now.reflections, mirrors) {
            (true, false) => {
                camera.try_insert(ScreenSpaceReflections {
                    // bevy leaves the smoothest surfaces to the probes, here they mirror most
                    min_perceptual_roughness: 0.0..0.0,
                    ..default()
                });
                // water is not drawn deferred, it mirrors with the copy of the
                // lit scene the transmissive pass makes
                camera.queue_silenced(|mut camera: EntityWorldMut| {
                    if !camera.contains::<ScreenSpaceTransmission>() {
                        camera.insert((ScreenSpaceTransmission::default(), OwnTransmission));
                    }
                });
            }
            (false, true) => {
                camera.try_remove::<ScreenSpaceReflections>();
                camera.queue_silenced(|mut camera: EntityWorldMut| {
                    if camera.contains::<OwnTransmission>() {
                        camera.remove::<(ScreenSpaceTransmission, OwnTransmission)>();
                    }
                });
            }
            _ => {}
        }

        // the effects bring their prepasses, a prepass the game added stays
        let before = owned.copied().unwrap_or_default();
        let needs = GraphicsPrepasses {
            depth: wants_taa || quality.is_some() || now.reflections,
            normal: quality.is_some(),
            motion: wants_taa,
            deferred: now.reflections,
        };
        let (depth, normal, motion, deferred) = has;
        let after = GraphicsPrepasses {
            depth: needs.depth && (before.depth || !depth),
            normal: needs.normal && (before.normal || !normal),
            motion: needs.motion && (before.motion || !motion),
            deferred: needs.deferred && (before.deferred || !deferred),
        };
        // reflections ask for these themselves, they are put on here first
        // so that they are known as the options'
        if after.depth && !depth {
            camera.try_insert(DepthPrepass);
        }
        if after.deferred && !deferred {
            camera.try_insert(DeferredPrepass);
        }
        if before.depth && !after.depth {
            camera.try_remove::<DepthPrepass>();
        }
        if before.normal && !after.normal {
            camera.try_remove::<NormalPrepass>();
        }
        if before.motion && !after.motion {
            camera.try_remove::<MotionVectorPrepass>();
        }
        if before.deferred && !after.deferred {
            camera.try_remove::<DeferredPrepass>();
        }
        if after == GraphicsPrepasses::default() {
            if owned.is_some() {
                camera.try_remove::<GraphicsPrepasses>();
            }
        } else if after != before {
            camera.try_insert(after);
        }
    }
}

/// Whether the scene is drawn deferred, for screen reflections. That holds
/// for the whole app, a material is prepared for one way of drawing.
pub(crate) fn wants_deferred(settings: &GraphicsSettings, config: &GraphicsConfig) -> bool {
    config.cameras && settings.clone().clamped().effects.screen_reflections
}

/// Switches how opaque materials draw and has every material prepared anew.
fn deferred(
    settings: Res<GraphicsSettings>,
    config: Res<GraphicsConfig>,
    mut last: Local<bool>,
    mut method: Option<ResMut<DefaultOpaqueRendererMethod>>,
    mut materials: MaterialsToPrepare,
) {
    if !settings.is_changed() && !config.is_changed() {
        return;
    }
    let now = wants_deferred(&settings, &config);
    if now == *last {
        return;
    }
    *last = now;
    let Some(method) = &mut method else {
        return;
    };
    if now {
        method.set_to_deferred();
    } else {
        method.set_to_forward();
    }
    materials.touch();
}

/// Every kind of material whose opaque ones can draw deferred.
#[derive(bevy::ecs::system::SystemParam)]
struct MaterialsToPrepare<'w> {
    standard: Option<ResMut<'w, Assets<StandardMaterial>>>,
    terrain: Option<ResMut<'w, Assets<crate::terrain::MgeTerrainMaterial>>>,
    shader: Option<ResMut<'w, Assets<crate::shader_material::MgeShaderMaterial>>>,
    wind: Option<ResMut<'w, Assets<crate::wind::WindMaterial>>>,
}

impl MaterialsToPrepare<'_> {
    /// Marks every material changed, which prepares it again.
    fn touch(&mut self) {
        fn all<A: Asset>(assets: &mut Option<ResMut<Assets<A>>>) {
            if let Some(assets) = assets {
                for _ in assets.iter_mut() {}
            }
        }
        all(&mut self.standard);
        all(&mut self.terrain);
        all(&mut self.shader);
        all(&mut self.wind);
    }
}

/// Deferred materials are only drawn by cameras with the deferred prepass,
/// those the options leave alone get it here while the scene draws deferred.
#[derive(Component, Debug, Clone, Copy)]
struct DeferredForAll {
    depth: bool,
}

type OtherCameras<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Has<NoGraphicsSettings>,
        Has<GraphicsCamera>,
        Has<DeferredPrepass>,
        Has<DepthPrepass>,
        Option<&'static DeferredForAll>,
    ),
    With<Camera3d>,
>;

fn other_cameras(
    settings: Res<GraphicsSettings>,
    config: Res<GraphicsConfig>,
    added: Query<(), Added<Camera3d>>,
    cameras: OtherCameras,
    mut commands: Commands,
) {
    if !settings.is_changed() && !config.is_changed() && added.is_empty() {
        return;
    }
    let deferred = wants_deferred(&settings, &config);
    for (entity, unset, marked, has_deferred, has_depth, ours) in &cameras {
        let handled = !unset && (config.all_cameras || marked);
        let wanted = deferred && !handled;
        let Ok(mut camera) = commands.get_entity(entity) else {
            continue;
        };
        match (wanted, ours) {
            (true, None) if !has_deferred => {
                camera.try_insert((DeferredPrepass, DeferredForAll { depth: !has_depth }));
                if !has_depth {
                    camera.try_insert(DepthPrepass);
                }
            }
            (false, Some(ours)) => {
                camera.try_remove::<(DeferredPrepass, DeferredForAll)>();
                if ours.depth {
                    camera.try_remove::<DepthPrepass>();
                }
            }
            _ => {}
        }
    }
}

fn frame_limit(
    settings: Res<GraphicsSettings>,
    config: Res<GraphicsConfig>,
    mut next: Local<Option<Instant>>,
) {
    let limit = settings
        .display
        .frame_limit
        .filter(|limit| config.enabled && config.display && limit.is_finite() && *limit > 0.0);
    let Some(limit) = limit else {
        *next = None;
        return;
    };
    let step = Duration::from_secs_f32(1.0 / limit.clamp(10.0, 1000.0));
    let now = Instant::now();
    let due = next.unwrap_or(now);
    if due > now {
        crate::platform::sleep(due - now);
    }
    // a frame that came late does not make the next ones hurry
    *next = Some(due.max(now.checked_sub(step).unwrap_or(now)) + step);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::light::{CascadeShadowConfig, DirectionalLightShadowMap, PointLightShadowMap};

    #[test]
    fn capabilities_clamp_settings() {
        let wanted = GraphicsSettings {
            anti_aliasing: AntiAliasing::Taa,
            shadows: ShadowSettings {
                filtering: ShadowFiltering::Temporal,
                ..default()
            },
            effects: EffectSettings {
                ambient_occlusion: AmbientOcclusion::High,
                ..default()
            },
            ..default()
        };
        // a desktop keeps everything
        assert_eq!(wanted.clone().limited(&Capabilities::ALL), wanted);
        let web = wanted.limited(&Capabilities::WEBGL2);
        assert_eq!(web.anti_aliasing, AntiAliasing::Fxaa);
        assert_eq!(web.shadows.cascades, 1);
        assert_eq!(web.shadows.local_lights, Some(1));
        assert_eq!(web.shadows.filtering, ShadowFiltering::Smooth);
        assert_eq!(web.effects.depth_of_field, DepthOfFieldQuality::Off);
        assert_eq!(web.effects.ambient_occlusion, AmbientOcclusion::Off);
        assert!(!web.effects.water_depth);
        // what a browser draws stays
        assert!(web.effects.bloom && web.effects.hdr && web.shadows.enabled);
        let msaa = GraphicsSettings::default().limited(&Capabilities::WEBGL2);
        assert_eq!(msaa.anti_aliasing, AntiAliasing::Msaa4);
    }

    #[test]
    fn the_web_preset_passes_its_own_clamp() {
        let web = GraphicsSettings::preset(GraphicsPreset::Web);
        assert_eq!(web.clone().limited(&Capabilities::WEBGL2), web);
        assert_eq!(web.clone().clamped(), web);
        assert_eq!(web.matching_preset(), Some(GraphicsPreset::Web));
        assert_eq!(
            GraphicsSettings::platform_default(),
            GraphicsSettings::default()
        );
    }

    fn app(settings: GraphicsSettings, config: GraphicsConfig) -> App {
        let mut app = App::new();
        app.init_resource::<DirectionalLightShadowMap>()
            .init_resource::<PointLightShadowMap>();
        crate::render::plugin(&mut app, RenderSettings::default());
        // texture options are process wide, other tests read them
        let config = GraphicsConfig {
            textures: false,
            ..config
        };
        plugin(&mut app, settings, config);
        app
    }

    #[test]
    fn presets_are_valid_and_found_again() {
        for preset in GraphicsPreset::ALL {
            let settings = GraphicsSettings::preset(preset);
            assert_eq!(settings.clone().clamped(), settings, "{preset:?}");
            assert_eq!(settings.matching_preset(), Some(preset));
        }
        assert_eq!(
            GraphicsSettings::default(),
            GraphicsSettings::preset(GraphicsPreset::High)
        );
        let mut custom = GraphicsSettings::default();
        custom.shadows.distance = 33.0;
        assert_eq!(custom.matching_preset(), None);
        // the display is not part of a preset
        custom.display.vsync = Vsync::Off;
        custom.apply_preset(GraphicsPreset::Low);
        assert_eq!(custom.matching_preset(), Some(GraphicsPreset::Low));
        assert_eq!(custom.display.vsync, Vsync::Off);
    }

    #[test]
    fn clamping_resolves_what_does_not_go_together() {
        let mut settings = GraphicsSettings::default();
        settings.effects.ambient_occlusion = AmbientOcclusion::High;
        settings.effects.hdr = false;
        settings.shadows.map_size = 3000;
        settings.shadows.cascades = 9;
        settings.display.frame_limit = Some(0.0);
        let clamped = settings.clone().clamped();
        assert_eq!(clamped.effects.ambient_occlusion, AmbientOcclusion::Off);
        assert!(!clamped.effects.bloom);
        assert_eq!(clamped.shadows.map_size, 4096);
        assert_eq!(clamped.shadows.cascades, 4);
        assert_eq!(clamped.display.frame_limit, None);

        settings.anti_aliasing = AntiAliasing::Taa;
        let clamped = settings.clamped();
        assert_eq!(clamped.effects.ambient_occlusion, AmbientOcclusion::High);
    }

    #[test]
    fn files_round_trip_and_tolerate_missing_values() {
        let folder = std::env::temp_dir().join(format!("mge_graphics_{}", std::process::id()));
        let file = folder.join("graphics.ron");
        let mut settings = GraphicsSettings::preset(GraphicsPreset::Medium);
        settings.display.resolution = Some([1280, 720]);
        settings.display.frame_limit = Some(120.0);
        settings.detail.crossfade = LodCrossfade::Width(0.2);
        settings.save(&file).unwrap();
        assert_eq!(GraphicsSettings::load(&file).unwrap(), settings);

        // an older file that knows fewer values
        std::fs::write(&file, "(shadows: (distance: 80.0), anti_aliasing: Taa)").unwrap();
        let loaded = GraphicsSettings::load(&file).unwrap();
        assert_eq!(loaded.shadows.distance, 80.0);
        assert_eq!(loaded.shadows.cascades, 4);
        assert_eq!(loaded.anti_aliasing, AntiAliasing::Taa);

        std::fs::write(&file, "not ron").unwrap();
        assert!(GraphicsSettings::load(&file).is_err());
        assert_eq!(
            GraphicsSettings::load_or_default(&file),
            GraphicsSettings::default()
        );
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(
            GraphicsSettings::load_or_default(&file),
            GraphicsSettings::default()
        );
    }

    #[test]
    fn defaults_leave_the_game_alone() {
        let mut app = app(GraphicsSettings::default(), GraphicsConfig::default());
        app.world_mut()
            .resource_mut::<RenderSettings>()
            .shadow_cascades = 2;
        let camera = app.world_mut().spawn((Camera3d::default(), Msaa::Off)).id();
        let window = app
            .world_mut()
            .spawn((
                Window {
                    present_mode: PresentMode::Immediate,
                    ..default()
                },
                PrimaryWindow,
            ))
            .id();
        app.update();
        app.update();
        let world = app.world();
        assert_eq!(world.resource::<RenderSettings>().shadow_cascades, 2);
        assert_eq!(world.get::<Msaa>(camera), Some(&Msaa::Off));
        assert_eq!(
            world.get::<Window>(window).unwrap().present_mode,
            PresentMode::Immediate
        );
    }

    #[test]
    fn changes_reach_window_cameras_and_lights() {
        let mut app = app(
            GraphicsSettings::preset(GraphicsPreset::Low),
            GraphicsConfig::default(),
        );
        let world = app.world_mut();
        let camera = world.spawn(Camera3d::default()).id();
        let kept = world
            .spawn((Camera3d::default(), Msaa::Sample2, NoGraphicsSettings))
            .id();
        let light = world
            .spawn(DirectionalLight {
                shadow_maps_enabled: true,
                ..default()
            })
            .id();
        let unlit = world.spawn(DirectionalLight::default()).id();
        let window = world.spawn((Window::default(), PrimaryWindow)).id();
        app.update();
        app.update();
        let world = app.world();
        assert_eq!(world.get::<Msaa>(camera), Some(&Msaa::Off));
        assert!(world.get::<Fxaa>(camera).is_some());
        assert_eq!(
            world.get::<ShadowFilteringMethod>(camera),
            Some(&ShadowFilteringMethod::Hardware2x2)
        );
        assert_eq!(world.get::<Msaa>(kept), Some(&Msaa::Sample2));
        assert!(world.get::<Fxaa>(kept).is_none());
        assert_eq!(world.resource::<RenderSettings>().local_shadows, Some(1));
        assert_eq!(world.resource::<DirectionalLightShadowMap>().size, 1024);
        let cascades = world.get::<CascadeShadowConfig>(light).unwrap();
        assert_eq!(cascades.bounds.len(), 2);

        // an options menu changes single values while the game runs
        let mut settings = app.world_mut().resource_mut::<GraphicsSettings>();
        settings.display.vsync = Vsync::Off;
        settings.display.mode = DisplayMode::Borderless;
        settings.anti_aliasing = AntiAliasing::Taa;
        settings.effects.ambient_occlusion = AmbientOcclusion::Medium;
        settings.shadows.enabled = false;
        app.update();
        app.update();
        let world = app.world();
        let shown = world.get::<Window>(window).unwrap();
        assert_eq!(shown.present_mode, PresentMode::AutoNoVsync);
        assert!(matches!(shown.mode, WindowMode::BorderlessFullscreen(_)));
        assert!(world.get::<Fxaa>(camera).is_none());
        assert!(world.get::<TemporalAntiAliasing>(camera).is_some());
        assert!(world.get::<ScreenSpaceAmbientOcclusion>(camera).is_some());
        assert!(world.get::<NormalPrepass>(camera).is_some());
        assert!(
            !world
                .get::<DirectionalLight>(light)
                .unwrap()
                .shadow_maps_enabled
        );

        // back to msaa takes the effects and their prepasses off again
        let mut settings = app.world_mut().resource_mut::<GraphicsSettings>();
        settings.anti_aliasing = AntiAliasing::Msaa4;
        settings.shadows.enabled = true;
        app.update();
        app.update();
        let world = app.world();
        assert_eq!(world.get::<Msaa>(camera), Some(&Msaa::Sample4));
        assert!(world.get::<TemporalAntiAliasing>(camera).is_none());
        assert!(world.get::<ScreenSpaceAmbientOcclusion>(camera).is_none());
        assert!(world.get::<DepthPrepass>(camera).is_none());
        assert!(world.get::<MotionVectorPrepass>(camera).is_none());
        assert!(world.get::<GraphicsPrepasses>(camera).is_none());
        assert!(
            world
                .get::<DirectionalLight>(light)
                .unwrap()
                .shadow_maps_enabled
        );
        // a light that never cast shadows does not start to
        assert!(
            !world
                .get::<DirectionalLight>(unlit)
                .unwrap()
                .shadow_maps_enabled
        );
    }

    #[test]
    fn screen_reflections_draw_every_camera_deferred() {
        let mut settings = GraphicsSettings {
            anti_aliasing: AntiAliasing::Taa,
            ..default()
        };
        settings.effects.screen_reflections = true;
        let mut app = app(settings, GraphicsConfig::default());
        app.init_resource::<DefaultOpaqueRendererMethod>();
        let world = app.world_mut();
        let camera = world.spawn(Camera3d::default()).id();
        let own = world.spawn((Camera3d::default(), NoGraphicsSettings)).id();
        app.update();
        app.update();
        let world = app.world();
        assert!(world.get::<ScreenSpaceReflections>(camera).is_some());
        assert!(world.get::<ScreenSpaceTransmission>(camera).is_some());
        assert!(world.get::<DeferredPrepass>(camera).is_some());
        // deferred materials are drawn by no camera without the pass
        assert!(world.get::<DeferredPrepass>(own).is_some());
        assert!(world.get::<ScreenSpaceReflections>(own).is_none());
        assert_eq!(
            format!("{:?}", world.resource::<DefaultOpaqueRendererMethod>()),
            format!("{:?}", DefaultOpaqueRendererMethod::deferred())
        );

        // msaa cannot go deferred, everything goes back to forward
        app.world_mut()
            .resource_mut::<GraphicsSettings>()
            .anti_aliasing = AntiAliasing::Msaa4;
        app.update();
        app.update();
        let world = app.world();
        for camera in [camera, own] {
            assert!(world.get::<ScreenSpaceReflections>(camera).is_none());
            assert!(world.get::<ScreenSpaceTransmission>(camera).is_none());
            assert!(world.get::<DeferredPrepass>(camera).is_none());
            assert!(world.get::<DepthPrepass>(camera).is_none());
        }
        assert_eq!(
            format!("{:?}", world.resource::<DefaultOpaqueRendererMethod>()),
            format!("{:?}", DefaultOpaqueRendererMethod::forward())
        );
    }

    #[test]
    fn only_marked_cameras_when_asked_to() {
        let mut app = app(
            GraphicsSettings::preset(GraphicsPreset::Low),
            GraphicsConfig {
                all_cameras: false,
                ..default()
            },
        );
        let marked = app
            .world_mut()
            .spawn((Camera3d::default(), GraphicsCamera))
            .id();
        let other = app.world_mut().spawn(Camera3d::default()).id();
        app.update();
        app.update();
        assert!(app.world().get::<Fxaa>(marked).is_some());
        assert!(app.world().get::<Fxaa>(other).is_none());
        // a camera marked later catches up
        app.world_mut().entity_mut(other).insert(GraphicsCamera);
        app.update();
        app.update();
        assert!(app.world().get::<Fxaa>(other).is_some());
    }

    #[test]
    fn groups_that_are_off_stay_untouched() {
        let mut app = app(
            GraphicsSettings::preset(GraphicsPreset::Low),
            GraphicsConfig {
                cameras: false,
                shadows: false,
                ..default()
            },
        );
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        app.update();
        app.update();
        let world = app.world();
        assert!(world.get::<Fxaa>(camera).is_none());
        assert_eq!(world.resource::<RenderSettings>().local_shadows, None);
    }
}
