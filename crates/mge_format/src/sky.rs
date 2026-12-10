//! Sky and day night cycle of a map.
//!
//! The math lives here so the runtime, the editor and the tests agree on it.

use std::f32::consts::TAU;

use bevy_math::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    AssetRef, ComponentDef, EntityId, LightKind, MapDef, Rgba, ShaderParam, ShaderTexture,
};

/// Suns and moons a sky shader can draw.
pub const MAX_SKY_BODIES: usize = 8;
/// Free parameters of a custom sky shader.
pub const MAX_SKY_PARAMS: usize = 8;
/// Texture slots of a custom sky shader.
pub const MAX_SKY_TEXTURES: usize = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkyDef {
    pub cycle: CycleDef,
    pub day: DaySkyDef,
    pub night: NightSkyDef,
    pub stars: StarsDef,
    /// Suns and moons, at most [`MAX_SKY_BODIES`].
    pub bodies: Vec<SkyBodyDef>,
    pub clouds: Option<CloudsDef>,
    pub aurora: Option<AuroraDef>,
    pub meteors: Option<MeteorsDef>,
    pub fog: Option<SkyFogDef>,
    pub camera: SkyCameraDef,
    pub lighting: SkyLightingDef,
    /// Replaces the built in sky shader.
    pub shader: Option<SkyShaderDef>,
}

impl Default for SkyDef {
    fn default() -> Self {
        Self {
            cycle: CycleDef::default(),
            day: DaySkyDef::default(),
            night: NightSkyDef::default(),
            stars: StarsDef::default(),
            bodies: vec![SkyBodyDef::sun(), SkyBodyDef::moon()],
            clouds: None,
            aurora: None,
            meteors: None,
            fog: None,
            camera: SkyCameraDef::default(),
            lighting: SkyLightingDef::default(),
            shader: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CycleDef {
    /// Hour the map starts at, 0 to 24.
    pub start_hour: f32,
    /// Real minutes one day takes, 0 stops the clock.
    pub day_minutes: f32,
    /// Hour the suns cross the horizon upwards.
    pub sunrise: f32,
    /// Hour the suns cross the horizon downwards.
    pub sunset: f32,
}

impl Default for CycleDef {
    fn default() -> Self {
        Self {
            start_hour: 10.0,
            day_minutes: 20.0,
            sunrise: 6.0,
            sunset: 18.0,
        }
    }
}

impl CycleDef {
    /// Turns of the sky since midnight: 0 at sunrise, 0.25 at noon, 0.5 at
    /// sunset. Negative before sunrise, so a whole day adds exactly one turn.
    pub fn turns(&self, hour: f32) -> f32 {
        let hour = hour.rem_euclid(24.0);
        // a file may say NaN, clamp would panic on it
        let rise = if self.sunrise.is_finite() {
            self.sunrise.clamp(0.0, 23.0)
        } else {
            6.0
        };
        let set = if self.sunset.is_finite() {
            self.sunset
        } else {
            18.0
        };
        let set = set.clamp(rise + 0.5, 24.0);
        let day = set - rise;
        let night = 24.0 - day;
        if hour < rise {
            -0.5 * (rise - hour) / night
        } else if hour <= set {
            0.5 * (hour - rise) / day
        } else {
            0.5 + 0.5 * (hour - set) / night
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DayStyle {
    /// Plain gradient from the horizon to the zenith.
    #[default]
    Gradient,
    /// Approximated atmospheric scattering around the sun.
    Scattering,
    /// Banded colors.
    Stylized,
    /// Gradient with a second glow opposite of the sun.
    Alien,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DaySkyDef {
    pub style: DayStyle,
    pub zenith: Rgba,
    pub horizon: Rgba,
    /// Color below the horizon.
    pub ground: Rgba,
    /// Color of the sky around a low sun.
    pub sunset_tint: Rgba,
    pub haze: f32,
    pub brightness: f32,
}

impl Default for DaySkyDef {
    fn default() -> Self {
        Self {
            style: DayStyle::Scattering,
            zenith: Rgba::rgb(0.09, 0.27, 0.72),
            horizon: Rgba::rgb(0.52, 0.7, 0.92),
            ground: Rgba::rgb(0.2, 0.19, 0.18),
            sunset_tint: Rgba::rgb(1.0, 0.42, 0.14),
            haze: 0.4,
            brightness: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum NightStyle {
    /// Dark gradient, only stars.
    #[default]
    Clear,
    /// A band of dust and dense stars across the sky.
    MilkyWay,
    /// Colored nebulae and star clusters.
    Universe,
    /// Few large stars with glints.
    Stylized,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightSkyDef {
    pub style: NightStyle,
    pub zenith: Rgba,
    pub horizon: Rgba,
    /// Colors of the band or the nebulae.
    pub tint_a: Rgba,
    pub tint_b: Rgba,
    pub intensity: f32,
    pub scale: f32,
    pub detail: f32,
    pub seed: u32,
    /// How fast the gas of the band or the nebulae drifts, 0 keeps it in place.
    pub speed: f32,
    /// Heading of the drift in radians.
    pub direction: f32,
    /// How much faster the near gas drifts than the far, 0 to 1.
    pub parallax: f32,
    /// How fast the gas changes its shape, 0 keeps it rigid.
    pub turbulence: f32,
}

impl Default for NightSkyDef {
    fn default() -> Self {
        Self {
            style: NightStyle::MilkyWay,
            zenith: Rgba::rgb(0.0012, 0.002, 0.006),
            horizon: Rgba::rgb(0.004, 0.007, 0.018),
            tint_a: Rgba::rgb(0.32, 0.26, 0.5),
            tint_b: Rgba::rgb(0.1, 0.3, 0.5),
            intensity: 1.0,
            scale: 1.0,
            detail: 0.6,
            seed: 1,
            speed: 1.0,
            direction: 0.0,
            parallax: 0.5,
            turbulence: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StarsDef {
    /// Share of the sky cells holding a star, 0 to 1.
    pub density: f32,
    pub size: f32,
    pub size_variation: f32,
    pub brightness: f32,
    pub twinkle: f32,
    /// 0 keeps all stars white, 1 spreads them from red to blue.
    pub color_variation: f32,
    pub seed: u32,
}

impl Default for StarsDef {
    fn default() -> Self {
        Self {
            density: 0.5,
            size: 1.0,
            size_variation: 0.6,
            brightness: 1.0,
            twinkle: 0.4,
            color_variation: 0.5,
            seed: 1,
        }
    }
}

/// The clouds of the sky. Every number can be blended towards another set,
/// see [`CloudsDef::lerp`] and [`CloudPreset`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudsDef {
    /// Share of the sky the clouds cover, 0 to 1.
    pub coverage: f32,
    pub softness: f32,
    /// Drift in cloud tiles per minute.
    pub speed: f32,
    /// Heading of the drift in radians.
    pub direction: f32,
    pub scale: f32,
    pub color: Rgba,
    /// How fast the clouds change their shape, 0 keeps them rigid.
    pub morph: f32,
    /// How dark the thick middle of a cloud is, 0 to 1: rain and storm.
    pub darkness: f32,
    /// How far the clouds are drawn out along the wind, 0 to 1: veils and
    /// streaks of high clouds.
    pub stretch: f32,
    /// How much of the small detail shows, 0 smooth to 1 torn.
    pub detail: f32,
    /// How dark the shadows of the clouds on the ground are, 0 to 1.
    pub shadows: f32,
    /// How far a cloud tile reaches on the ground, in metres.
    pub shadow_size: f32,
    /// How much a cloud in front of the sun takes of its light, 0 to 1.
    pub sun_dimming: f32,
}

impl Default for CloudsDef {
    fn default() -> Self {
        Self {
            coverage: 0.45,
            softness: 0.35,
            speed: 1.0,
            direction: 0.6,
            scale: 1.0,
            color: Rgba::WHITE,
            morph: 1.0,
            darkness: 0.0,
            stretch: 0.0,
            detail: 0.5,
            shadows: 0.6,
            shadow_size: 400.0,
            sun_dimming: 0.8,
        }
    }
}

impl CloudsDef {
    /// The clouds of a preset.
    pub fn preset(preset: CloudPreset) -> Self {
        let base = Self::default();
        match preset {
            CloudPreset::Clear => Self {
                coverage: 0.0,
                ..base
            },
            CloudPreset::Fair => Self {
                coverage: 0.3,
                softness: 0.3,
                scale: 1.3,
                ..base
            },
            CloudPreset::Scattered => base,
            CloudPreset::Broken => Self {
                coverage: 0.68,
                softness: 0.4,
                speed: 1.3,
                darkness: 0.25,
                ..base
            },
            CloudPreset::Overcast => Self {
                coverage: 0.9,
                softness: 0.6,
                speed: 1.6,
                color: Rgba::rgb(0.8, 0.82, 0.85),
                darkness: 0.35,
                detail: 0.35,
                shadows: 0.4,
                sun_dimming: 0.9,
                ..base
            },
            CloudPreset::Storm => Self {
                coverage: 0.97,
                softness: 0.5,
                speed: 4.0,
                scale: 0.8,
                color: Rgba::rgb(0.55, 0.58, 0.62),
                morph: 3.0,
                darkness: 0.85,
                detail: 0.7,
                shadows: 0.5,
                sun_dimming: 0.97,
                ..base
            },
            CloudPreset::Cirrus => Self {
                coverage: 0.42,
                softness: 0.8,
                speed: 2.5,
                scale: 0.6,
                stretch: 0.85,
                detail: 0.75,
                shadows: 0.15,
                sun_dimming: 0.3,
                ..base
            },
        }
    }

    /// Partway from `self` to `other`, `t` from 0 to 1. The heading turns
    /// the short way round.
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let turn = (other.direction - self.direction + std::f32::consts::PI)
            .rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        let [r0, g0, b0, a0] = self.color.0;
        let [r1, g1, b1, a1] = other.color.0;
        Self {
            coverage: mix(self.coverage, other.coverage),
            softness: mix(self.softness, other.softness),
            speed: mix(self.speed, other.speed),
            direction: self.direction + turn * t,
            scale: mix(self.scale, other.scale),
            color: Rgba([mix(r0, r1), mix(g0, g1), mix(b0, b1), mix(a0, a1)]),
            morph: mix(self.morph, other.morph),
            darkness: mix(self.darkness, other.darkness),
            stretch: mix(self.stretch, other.stretch),
            detail: mix(self.detail, other.detail),
            shadows: mix(self.shadows, other.shadows),
            shadow_size: mix(self.shadow_size, other.shadow_size),
            sun_dimming: mix(self.sun_dimming, other.sun_dimming),
        }
    }

    /// Clouds that blend in from none: as they are, only covering nothing.
    pub fn none_like(&self) -> Self {
        Self {
            coverage: 0.0,
            ..*self
        }
    }
}

/// Weather of the clouds to start from or to blend towards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum CloudPreset {
    Clear,
    Fair,
    #[default]
    Scattered,
    Broken,
    Overcast,
    Storm,
    Cirrus,
}

impl CloudPreset {
    pub const ALL: [CloudPreset; 7] = [
        CloudPreset::Clear,
        CloudPreset::Fair,
        CloudPreset::Scattered,
        CloudPreset::Broken,
        CloudPreset::Overcast,
        CloudPreset::Storm,
        CloudPreset::Cirrus,
    ];

    pub fn name(self) -> &'static str {
        match self {
            CloudPreset::Clear => "Clear",
            CloudPreset::Fair => "Fair",
            CloudPreset::Scattered => "Scattered",
            CloudPreset::Broken => "Broken",
            CloudPreset::Overcast => "Overcast",
            CloudPreset::Storm => "Storm",
            CloudPreset::Cirrus => "Cirrus",
        }
    }

    /// The preset of a name, as [`CloudPreset::name`] gives it, any case.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.name().eq_ignore_ascii_case(name))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuroraDef {
    /// Color at the lower edge.
    pub color_a: Rgba,
    /// Color at the upper edge.
    pub color_b: Rgba,
    pub intensity: f32,
    pub height: f32,
    /// How fast the curtains wave.
    pub speed: f32,
    pub scale: f32,
    /// How fast the curtains travel over the sky, 0 keeps them in place.
    pub drift: f32,
    /// Heading of the travel in radians.
    pub direction: f32,
    /// Flicker running along the rays, 0 to 1.
    pub shimmer: f32,
    /// Waves of light running through the curtains, 0 to 1.
    pub pulse: f32,
}

impl Default for AuroraDef {
    fn default() -> Self {
        Self {
            color_a: Rgba::rgb(0.1, 1.0, 0.45),
            color_b: Rgba::rgb(0.5, 0.15, 0.9),
            intensity: 1.0,
            height: 1.0,
            speed: 1.0,
            scale: 1.0,
            drift: 1.0,
            direction: 0.0,
            shimmer: 0.5,
            pulse: 0.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeteorsDef {
    /// Shooting stars per minute.
    pub rate: f32,
    pub length: f32,
    pub speed: f32,
    pub brightness: f32,
    pub seed: u32,
}

impl Default for MeteorsDef {
    fn default() -> Self {
        Self {
            rate: 6.0,
            length: 1.0,
            speed: 1.0,
            brightness: 1.0,
            seed: 1,
        }
    }
}

/// Distance fog on the cameras that follows the cycle.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkyFogDef {
    pub day_color: Rgba,
    pub night_color: Rgba,
    pub sunset_color: Rgba,
    /// Distance in units where things fade out.
    pub day_visibility: f32,
    pub night_visibility: f32,
    /// Sharpness of the glow towards the sun, 0 turns it off.
    pub sun_glow: f32,
    /// Take the horizon color of the sky instead of the colors above.
    pub match_horizon: bool,
}

impl Default for SkyFogDef {
    fn default() -> Self {
        Self {
            day_color: Rgba::rgb(0.55, 0.7, 0.9),
            night_color: Rgba::rgb(0.01, 0.015, 0.03),
            sunset_color: Rgba::rgb(0.9, 0.5, 0.3),
            day_visibility: 800.0,
            night_visibility: 400.0,
            sun_glow: 24.0,
            match_horizon: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SkyTonemapping {
    /// Leave the camera as it is.
    #[default]
    Keep,
    AcesFitted,
    AgX,
    TonyMcMapface,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkyBloomDef {
    pub intensity: f32,
    pub threshold: f32,
}

impl Default for SkyBloomDef {
    fn default() -> Self {
        Self {
            intensity: 0.15,
            threshold: 0.0,
        }
    }
}

/// What the map asks of the cameras showing it.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SkyCameraDef {
    pub hdr: bool,
    /// Needs hdr.
    pub bloom: Option<SkyBloomDef>,
    pub tonemapping: SkyTonemapping,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkyLightingDef {
    /// Blend the ambient light between day and night.
    pub drive_ambient: bool,
    pub ambient_day: Rgba,
    pub ambient_night: Rgba,
    pub ambient_day_brightness: f32,
    pub ambient_night_brightness: f32,
    /// Let the ambient light come from the colors of the sky: bluish from
    /// above, the ground from below, mirrored by what is smooth. Off it is
    /// the same from everywhere. Only with `drive_ambient`.
    pub sky_light: bool,
    /// Set the clear color to the horizon, seen where no sky is drawn.
    pub drive_clear_color: bool,
}

impl Default for SkyLightingDef {
    fn default() -> Self {
        Self {
            drive_ambient: true,
            ambient_day: Rgba::rgb(0.75, 0.85, 1.0),
            ambient_night: Rgba::rgb(0.3, 0.38, 0.6),
            ambient_day_brightness: 120.0,
            ambient_night_brightness: 14.0,
            sky_light: true,
            drive_clear_color: true,
        }
    }
}

/// A user shader drawing the sky. The position inside `params` and `textures`
/// is the slot the shader reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkyShaderDef {
    pub shader: AssetRef,
    #[serde(default)]
    pub params: Vec<ShaderParam>,
    #[serde(default)]
    pub textures: Vec<ShaderTexture>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SkyBodyKind {
    #[default]
    Sun,
    Moon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BodyStyle {
    /// Disc with a darker limb and a glow.
    #[default]
    SunDisc,
    /// Only a glow.
    SunSoft,
    /// Hard disc with rays.
    SunStylized,
    /// Large disc with a boiling surface.
    SunGiantRed,
    /// Small disc with a strong corona.
    SunBlueDwarf,
    /// Gray with dark seas.
    MoonRealistic,
    MoonCratered,
    MoonIce,
    MoonBlood,
    MoonRinged,
    /// Flat crescent.
    MoonStylized,
}

impl BodyStyle {
    pub const SUNS: [Self; 5] = [
        Self::SunDisc,
        Self::SunSoft,
        Self::SunStylized,
        Self::SunGiantRed,
        Self::SunBlueDwarf,
    ];
    pub const MOONS: [Self; 6] = [
        Self::MoonRealistic,
        Self::MoonCratered,
        Self::MoonIce,
        Self::MoonBlood,
        Self::MoonRinged,
        Self::MoonStylized,
    ];

    pub fn kind(self) -> SkyBodyKind {
        if Self::SUNS.contains(&self) {
            SkyBodyKind::Sun
        } else {
            SkyBodyKind::Moon
        }
    }
}

/// Path of a body across the sky.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OrbitDef {
    /// Leans the arc sideways, in radians. 0 passes straight overhead.
    pub tilt: f32,
    /// Turns the arc around the up axis, in radians. 0 rises at +X.
    pub heading: f32,
    /// Days one round takes, 0 pins the body to `offset`.
    pub period_days: f32,
    /// Shift along the arc in turns, 0.5 is opposite of a sun.
    pub offset: f32,
}

impl Default for OrbitDef {
    fn default() -> Self {
        Self {
            tilt: 0.5,
            heading: 0.0,
            period_days: 1.0,
            offset: 0.0,
        }
    }
}

impl OrbitDef {
    fn rotation(&self) -> Quat {
        Quat::from_rotation_y(self.heading) * Quat::from_rotation_x(self.tilt)
    }

    /// Unit vector towards the body, `turns` counts sky turns since the start.
    pub fn direction(&self, turns: f32) -> Vec3 {
        let turns = if self.period_days > 0.0 {
            turns / self.period_days
        } else {
            0.0
        };
        let angle = (turns + self.offset).rem_euclid(1.0) * TAU;
        self.rotation() * Vec3::new(angle.cos(), angle.sin(), 0.0)
    }
}

/// Lit share of a moon over time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhaseDef {
    /// Days from new moon to new moon, 0 keeps `start`.
    pub period_days: f32,
    /// Phase at day 0: 0 is new, 0.5 is full.
    pub start: f32,
}

impl Default for PhaseDef {
    fn default() -> Self {
        Self {
            period_days: 0.0,
            start: 0.5,
        }
    }
}

impl PhaseDef {
    pub fn at(&self, days: f32) -> f32 {
        let moved = if self.period_days > 0.0 {
            days / self.period_days
        } else {
            0.0
        };
        (self.start + moved).rem_euclid(1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BodyLightDef {
    pub illuminance: f32,
    pub color: Rgba,
    pub shadows: bool,
}

impl Default for BodyLightDef {
    fn default() -> Self {
        Self {
            illuminance: 10_000.0,
            color: Rgba::rgb(1.0, 0.96, 0.88),
            shadows: true,
        }
    }
}

/// How a body lights the scene.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum BodyLight {
    /// Only visible.
    #[default]
    None,
    /// The sky spawns a directional light of its own.
    Own(BodyLightDef),
    /// A directional light entity of the map follows the body.
    Linked {
        entity: EntityId,
        /// Fade the light out below the horizon.
        dim: bool,
        /// Color the light at sunset.
        tint: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkyBodyDef {
    pub name: String,
    pub style: BodyStyle,
    pub color: Rgba,
    /// Angular radius in radians.
    pub size: f32,
    pub glow: f32,
    /// Brightness of the disc.
    pub intensity: f32,
    pub orbit: OrbitDef,
    /// Only moons have phases.
    pub phase: PhaseDef,
    pub light: BodyLight,
}

impl Default for SkyBodyDef {
    fn default() -> Self {
        Self::sun()
    }
}

impl SkyBodyDef {
    pub fn sun() -> Self {
        Self {
            name: "sun".into(),
            style: BodyStyle::SunDisc,
            color: Rgba::rgb(1.0, 0.95, 0.85),
            size: 0.035,
            glow: 1.0,
            intensity: 12.0,
            orbit: OrbitDef::default(),
            phase: PhaseDef::default(),
            light: BodyLight::Own(BodyLightDef::default()),
        }
    }

    pub fn moon() -> Self {
        Self {
            name: "moon".into(),
            style: BodyStyle::MoonRealistic,
            color: Rgba::rgb(0.85, 0.88, 1.0),
            size: 0.045,
            glow: 0.6,
            intensity: 1.5,
            orbit: OrbitDef {
                tilt: 0.35,
                offset: 0.5,
                ..OrbitDef::default()
            },
            phase: PhaseDef {
                period_days: 8.0,
                start: 0.5,
            },
            light: BodyLight::Own(BodyLightDef {
                illuminance: 220.0,
                color: Rgba::rgb(0.6, 0.72, 1.0),
                shadows: true,
            }),
        }
    }

    pub fn kind(&self) -> SkyBodyKind {
        self.style.kind()
    }
}

/// Where a body stands at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BodyState {
    /// Unit vector from the viewer to the body.
    pub direction: Vec3,
    /// Sine of the height above the horizon.
    pub elevation: f32,
    /// 0 is new, 0.5 is full. Suns stay at 0.5.
    pub phase: f32,
    /// Share of its light that reaches the scene, 0 below the horizon.
    pub light_factor: f32,
    /// How much the sunset color applies to its light.
    pub tint: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogState {
    pub color: Rgba,
    /// Color of the glow towards the brightest body.
    pub light_color: Rgba,
    pub visibility: f32,
    pub sun_glow: f32,
}

/// Everything derived from a [`SkyDef`] at one moment.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SkyState {
    pub hour: f32,
    pub day: f32,
    /// 0 at night, 1 in full daylight.
    pub day_factor: f32,
    /// 1 while a sun crosses the horizon.
    pub twilight: f32,
    pub horizon_color: Rgba,
    pub ambient_color: Rgba,
    pub ambient_brightness: f32,
    /// Turns the star sphere into the world.
    pub stars: Quat,
    pub fog: Option<FogState>,
    /// Same order as [`SkyDef::bodies`].
    pub bodies: Vec<BodyState>,
}

impl SkyState {
    pub fn is_night(&self) -> bool {
        self.day_factor < 0.5
    }

    /// Index of the body whose light is the strongest right now.
    pub fn brightest(&self, sky: &SkyDef) -> Option<usize> {
        let strength = |i: usize| {
            let base = match sky.bodies[i].light {
                BodyLight::Own(light) => light.illuminance,
                BodyLight::Linked { .. } => 1.0,
                BodyLight::None => 0.0,
            };
            base * self.bodies[i].light_factor
        };
        (0..self.bodies.len().min(sky.bodies.len()))
            .filter(|i| strength(*i) > 0.0)
            .max_by(|a, b| strength(*a).total_cmp(&strength(*b)))
    }
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkyProblem {
    /// More bodies than a shader can draw, the rest is ignored.
    TooManyBodies,
    /// The linked entity of this body is gone.
    MissingLight(usize),
    /// The linked entity of this body has no directional light.
    NotDirectional(usize),
    /// This body links a light another body already drives.
    SharedLight(usize),
}

impl SkyDef {
    /// The sky at `hour` of the running `day`.
    pub fn sample(&self, hour: f32, day: f32) -> SkyState {
        let hour = hour.rem_euclid(24.0);
        let turns = day + self.cycle.turns(hour);
        let days = day + hour / 24.0;

        let mut sun_elevation = -1.0f32;
        let bodies: Vec<BodyState> = self
            .bodies
            .iter()
            .map(|body| {
                let direction = body.orbit.direction(turns);
                let elevation = direction.y;
                let above = smoothstep(-0.04, 0.12, elevation);
                match body.kind() {
                    SkyBodyKind::Sun => {
                        sun_elevation = sun_elevation.max(elevation);
                        BodyState {
                            direction,
                            elevation,
                            phase: 0.5,
                            light_factor: above,
                            tint: 1.0 - smoothstep(0.0, 0.35, elevation),
                        }
                    }
                    SkyBodyKind::Moon => {
                        let phase = body.phase.at(days);
                        let lit = 0.5 - 0.5 * (phase * TAU).cos();
                        BodyState {
                            direction,
                            elevation,
                            phase,
                            light_factor: above * lit,
                            tint: 0.0,
                        }
                    }
                }
            })
            .collect();

        let day_factor = smoothstep(-0.22, 0.12, sun_elevation);
        let twilight = smoothstep(0.0, 1.0, 1.0 - sun_elevation.abs() / 0.3);

        let horizon_color = self
            .night
            .horizon
            .mix(self.day.horizon.scaled(self.day.brightness), day_factor)
            .mix(self.day.sunset_tint, twilight * 0.6);
        let lighting = &self.lighting;
        let ambient_color = lighting.ambient_night.mix(lighting.ambient_day, day_factor);
        let ambient_brightness = mix(
            lighting.ambient_night_brightness,
            lighting.ambient_day_brightness,
            day_factor,
        );

        let stars = self
            .bodies
            .iter()
            .find(|body| body.kind() == SkyBodyKind::Sun)
            .map(|sun| sun.orbit)
            .unwrap_or_default()
            .rotation()
            * Quat::from_rotation_z(turns.rem_euclid(1.0) * TAU);

        let mut state = SkyState {
            hour,
            day,
            day_factor,
            twilight,
            horizon_color,
            ambient_color,
            ambient_brightness,
            stars,
            fog: None,
            bodies,
        };
        state.fog = self.fog.map(|fog| {
            let color = if fog.match_horizon {
                horizon_color
            } else {
                fog.night_color
                    .mix(fog.day_color, day_factor)
                    .mix(fog.sunset_color, twilight * 0.7)
            };
            let light_color = state
                .brightest(self)
                .map(|i| {
                    let body = &self.bodies[i];
                    body.color
                        .mix(self.day.sunset_tint, state.bodies[i].tint * 0.7)
                        .scaled(state.bodies[i].light_factor)
                })
                .unwrap_or(Rgba::BLACK);
            FogState {
                color,
                light_color,
                visibility: mix(fog.night_visibility, fog.day_visibility, day_factor),
                sun_glow: fog.sun_glow,
            }
        });
        state
    }

    /// What is wrong with the sky inside `map`, mostly broken light links.
    pub fn problems(&self, map: &MapDef) -> Vec<SkyProblem> {
        let mut problems = Vec::new();
        if self.bodies.len() > MAX_SKY_BODIES {
            problems.push(SkyProblem::TooManyBodies);
        }
        let mut linked = Vec::new();
        for (index, body) in self.bodies.iter().enumerate() {
            let BodyLight::Linked { entity, .. } = body.light else {
                continue;
            };
            if linked.contains(&entity) {
                problems.push(SkyProblem::SharedLight(index));
                continue;
            }
            linked.push(entity);
            match map.entities.iter().find(|e| e.id == entity) {
                None => problems.push(SkyProblem::MissingLight(index)),
                Some(target) if !is_directional(&target.components) => {
                    problems.push(SkyProblem::NotDirectional(index));
                }
                Some(_) => {}
            }
        }
        problems
    }

    pub fn preset(preset: SkyPreset) -> SkyDef {
        presets::build(preset)
    }
}

pub fn is_directional(components: &[ComponentDef]) -> bool {
    components.iter().any(|component| {
        matches!(
            component,
            ComponentDef::Light(light) if matches!(light.kind, LightKind::Directional { .. })
        )
    })
}

/// Ready made skies to start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkyPreset {
    ClearDay,
    GoldenHour,
    Overcast,
    StarryNight,
    MilkyWay,
    Universe,
    Aurora,
    TwinSuns,
    AlienWorld,
    Stylized,
}

impl SkyPreset {
    pub const ALL: [Self; 10] = [
        Self::ClearDay,
        Self::GoldenHour,
        Self::Overcast,
        Self::StarryNight,
        Self::MilkyWay,
        Self::Universe,
        Self::Aurora,
        Self::TwinSuns,
        Self::AlienWorld,
        Self::Stylized,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::ClearDay => "Clear Day",
            Self::GoldenHour => "Golden Hour",
            Self::Overcast => "Overcast",
            Self::StarryNight => "Starry Night",
            Self::MilkyWay => "Milky Way",
            Self::Universe => "Universe",
            Self::Aurora => "Aurora",
            Self::TwinSuns => "Twin Suns",
            Self::AlienWorld => "Alien World",
            Self::Stylized => "Stylized",
        }
    }
}

mod presets {
    use super::*;

    fn named(mut body: SkyBodyDef, name: &str) -> SkyBodyDef {
        body.name = name.into();
        body
    }

    pub fn build(preset: SkyPreset) -> SkyDef {
        let base = SkyDef::default();
        match preset {
            SkyPreset::ClearDay => base,
            SkyPreset::GoldenHour => SkyDef {
                cycle: CycleDef {
                    start_hour: 17.2,
                    ..base.cycle
                },
                day: DaySkyDef {
                    zenith: Rgba::rgb(0.1, 0.22, 0.55),
                    horizon: Rgba::rgb(0.75, 0.62, 0.5),
                    sunset_tint: Rgba::rgb(1.0, 0.36, 0.08),
                    haze: 0.85,
                    ..base.day
                },
                clouds: Some(CloudsDef {
                    coverage: 0.38,
                    softness: 0.5,
                    ..CloudsDef::default()
                }),
                fog: Some(SkyFogDef::default()),
                ..base
            },
            SkyPreset::Overcast => {
                let mut sun = SkyBodyDef::sun();
                sun.style = BodyStyle::SunSoft;
                sun.intensity = 3.0;
                sun.light = BodyLight::Own(BodyLightDef {
                    illuminance: 4_000.0,
                    color: Rgba::rgb(0.9, 0.92, 0.95),
                    shadows: true,
                });
                SkyDef {
                    day: DaySkyDef {
                        style: DayStyle::Gradient,
                        zenith: Rgba::rgb(0.32, 0.36, 0.42),
                        horizon: Rgba::rgb(0.6, 0.63, 0.67),
                        haze: 1.0,
                        brightness: 0.8,
                        ..base.day
                    },
                    stars: StarsDef {
                        density: 0.15,
                        ..base.stars
                    },
                    bodies: vec![sun, SkyBodyDef::moon()],
                    clouds: Some(CloudsDef {
                        coverage: 0.86,
                        softness: 0.6,
                        speed: 1.6,
                        color: Rgba::rgb(0.8, 0.82, 0.85),
                        ..CloudsDef::default()
                    }),
                    fog: Some(SkyFogDef {
                        day_visibility: 350.0,
                        night_visibility: 200.0,
                        sun_glow: 0.0,
                        ..SkyFogDef::default()
                    }),
                    ..base
                }
            }
            SkyPreset::StarryNight => SkyDef {
                cycle: CycleDef {
                    start_hour: 23.0,
                    ..base.cycle
                },
                night: NightSkyDef {
                    style: NightStyle::Clear,
                    ..base.night
                },
                stars: StarsDef {
                    density: 0.8,
                    twinkle: 0.7,
                    ..base.stars
                },
                meteors: Some(MeteorsDef {
                    rate: 3.0,
                    ..MeteorsDef::default()
                }),
                ..base
            },
            SkyPreset::MilkyWay => {
                let mut moon = SkyBodyDef::moon();
                moon.size = 0.03;
                moon.phase = PhaseDef {
                    period_days: 8.0,
                    start: 0.12,
                };
                SkyDef {
                    cycle: CycleDef {
                        start_hour: 0.0,
                        ..base.cycle
                    },
                    night: NightSkyDef {
                        style: NightStyle::MilkyWay,
                        intensity: 1.4,
                        detail: 0.8,
                        ..base.night
                    },
                    stars: StarsDef {
                        density: 0.9,
                        size: 0.9,
                        ..base.stars
                    },
                    bodies: vec![SkyBodyDef::sun(), moon],
                    ..base
                }
            }
            SkyPreset::Universe => {
                let mut ringed = named(SkyBodyDef::moon(), "ringed moon");
                ringed.style = BodyStyle::MoonRinged;
                ringed.size = 0.11;
                ringed.color = Rgba::rgb(0.95, 0.8, 0.65);
                ringed.orbit = OrbitDef {
                    tilt: 0.7,
                    heading: 0.8,
                    period_days: 3.0,
                    offset: 0.3,
                };
                let mut ice = named(SkyBodyDef::moon(), "ice moon");
                ice.style = BodyStyle::MoonIce;
                ice.size = 0.03;
                ice.color = Rgba::rgb(0.7, 0.9, 1.0);
                ice.orbit = OrbitDef {
                    tilt: -0.3,
                    heading: -0.5,
                    period_days: 0.7,
                    offset: 0.6,
                };
                ice.light = BodyLight::None;
                SkyDef {
                    cycle: CycleDef {
                        start_hour: 23.0,
                        ..base.cycle
                    },
                    night: NightSkyDef {
                        style: NightStyle::Universe,
                        zenith: Rgba::rgb(0.004, 0.003, 0.016),
                        horizon: Rgba::rgb(0.02, 0.012, 0.05),
                        tint_a: Rgba::rgb(0.55, 0.12, 0.7),
                        tint_b: Rgba::rgb(0.05, 0.45, 0.75),
                        intensity: 1.6,
                        scale: 1.0,
                        detail: 0.85,
                        seed: 7,
                        ..base.night
                    },
                    stars: StarsDef {
                        density: 0.85,
                        color_variation: 0.8,
                        ..base.stars
                    },
                    bodies: vec![SkyBodyDef::sun(), ringed, ice],
                    meteors: Some(MeteorsDef::default()),
                    camera: SkyCameraDef {
                        hdr: true,
                        bloom: Some(SkyBloomDef::default()),
                        tonemapping: SkyTonemapping::TonyMcMapface,
                    },
                    ..base
                }
            }
            SkyPreset::Aurora => {
                let mut moon = SkyBodyDef::moon();
                moon.style = BodyStyle::MoonIce;
                moon.color = Rgba::rgb(0.75, 0.92, 1.0);
                SkyDef {
                    cycle: CycleDef {
                        start_hour: 23.0,
                        sunrise: 8.0,
                        sunset: 16.0,
                        ..base.cycle
                    },
                    night: NightSkyDef {
                        style: NightStyle::Clear,
                        zenith: Rgba::rgb(0.002, 0.008, 0.016),
                        horizon: Rgba::rgb(0.006, 0.03, 0.04),
                        ..base.night
                    },
                    stars: StarsDef {
                        density: 0.7,
                        ..base.stars
                    },
                    bodies: vec![SkyBodyDef::sun(), moon],
                    aurora: Some(AuroraDef::default()),
                    lighting: SkyLightingDef {
                        ambient_night: Rgba::rgb(0.25, 0.55, 0.5),
                        ambient_night_brightness: 20.0,
                        ..base.lighting
                    },
                    ..base
                }
            }
            SkyPreset::TwinSuns => {
                let mut giant = named(SkyBodyDef::sun(), "red giant");
                giant.style = BodyStyle::SunGiantRed;
                giant.color = Rgba::rgb(1.0, 0.4, 0.2);
                giant.size = 0.09;
                giant.intensity = 5.0;
                giant.orbit = OrbitDef {
                    tilt: 0.62,
                    offset: -0.035,
                    ..OrbitDef::default()
                };
                giant.light = BodyLight::Own(BodyLightDef {
                    illuminance: 3_500.0,
                    color: Rgba::rgb(1.0, 0.5, 0.3),
                    shadows: false,
                });
                SkyDef {
                    day: DaySkyDef {
                        zenith: Rgba::rgb(0.16, 0.26, 0.6),
                        horizon: Rgba::rgb(0.78, 0.66, 0.55),
                        haze: 0.6,
                        ..base.day
                    },
                    bodies: vec![SkyBodyDef::sun(), giant, SkyBodyDef::moon()],
                    ..base
                }
            }
            SkyPreset::AlienWorld => {
                let mut dwarf = named(SkyBodyDef::sun(), "blue dwarf");
                dwarf.style = BodyStyle::SunBlueDwarf;
                dwarf.color = Rgba::rgb(0.6, 0.8, 1.0);
                dwarf.size = 0.02;
                dwarf.intensity = 20.0;
                dwarf.light = BodyLight::Own(BodyLightDef {
                    illuminance: 9_000.0,
                    color: Rgba::rgb(0.75, 0.88, 1.0),
                    shadows: true,
                });
                let mut blood = named(SkyBodyDef::moon(), "blood moon");
                blood.style = BodyStyle::MoonBlood;
                blood.color = Rgba::rgb(1.0, 0.3, 0.2);
                blood.size = 0.07;
                blood.light = BodyLight::Own(BodyLightDef {
                    illuminance: 260.0,
                    color: Rgba::rgb(1.0, 0.4, 0.3),
                    shadows: true,
                });
                let mut ringed = named(SkyBodyDef::moon(), "ringed moon");
                ringed.style = BodyStyle::MoonRinged;
                ringed.size = 0.13;
                ringed.color = Rgba::rgb(0.8, 0.95, 0.8);
                ringed.orbit = OrbitDef {
                    tilt: 0.9,
                    heading: 1.2,
                    period_days: 5.0,
                    offset: 0.2,
                };
                ringed.light = BodyLight::None;
                let mut cratered = named(SkyBodyDef::moon(), "small moon");
                cratered.style = BodyStyle::MoonCratered;
                cratered.size = 0.025;
                cratered.orbit = OrbitDef {
                    tilt: -0.2,
                    heading: -0.9,
                    period_days: 0.45,
                    offset: 0.75,
                };
                cratered.light = BodyLight::None;
                SkyDef {
                    day: DaySkyDef {
                        style: DayStyle::Alien,
                        zenith: Rgba::rgb(0.03, 0.3, 0.32),
                        horizon: Rgba::rgb(0.75, 0.8, 0.45),
                        ground: Rgba::rgb(0.12, 0.1, 0.16),
                        sunset_tint: Rgba::rgb(0.9, 0.2, 0.7),
                        haze: 0.7,
                        brightness: 1.0,
                    },
                    night: NightSkyDef {
                        style: NightStyle::Universe,
                        tint_a: Rgba::rgb(0.1, 0.7, 0.45),
                        tint_b: Rgba::rgb(0.7, 0.15, 0.5),
                        intensity: 1.3,
                        seed: 23,
                        ..base.night
                    },
                    bodies: vec![dwarf, blood, ringed, cratered],
                    lighting: SkyLightingDef {
                        ambient_day: Rgba::rgb(0.7, 1.0, 0.9),
                        ambient_night: Rgba::rgb(0.5, 0.3, 0.6),
                        ..base.lighting
                    },
                    ..base
                }
            }
            SkyPreset::Stylized => {
                let mut sun = SkyBodyDef::sun();
                sun.style = BodyStyle::SunStylized;
                sun.size = 0.06;
                sun.color = Rgba::rgb(1.0, 0.9, 0.55);
                sun.intensity = 4.0;
                let mut moon = SkyBodyDef::moon();
                moon.style = BodyStyle::MoonStylized;
                moon.size = 0.07;
                moon.color = Rgba::rgb(1.0, 0.97, 0.8);
                moon.phase = PhaseDef {
                    period_days: 0.0,
                    start: 0.22,
                };
                SkyDef {
                    day: DaySkyDef {
                        style: DayStyle::Stylized,
                        zenith: Rgba::rgb(0.12, 0.42, 0.85),
                        horizon: Rgba::rgb(0.65, 0.88, 0.98),
                        sunset_tint: Rgba::rgb(1.0, 0.5, 0.35),
                        haze: 0.2,
                        ..base.day
                    },
                    night: NightSkyDef {
                        style: NightStyle::Stylized,
                        zenith: Rgba::rgb(0.01, 0.015, 0.06),
                        horizon: Rgba::rgb(0.04, 0.05, 0.14),
                        ..base.night
                    },
                    stars: StarsDef {
                        density: 0.25,
                        size: 1.8,
                        twinkle: 0.8,
                        color_variation: 0.1,
                        ..base.stars
                    },
                    bodies: vec![sun, moon],
                    clouds: Some(CloudsDef {
                        coverage: 0.4,
                        softness: 0.08,
                        ..CloudsDef::default()
                    }),
                    ..base
                }
            }
        }
    }
}
