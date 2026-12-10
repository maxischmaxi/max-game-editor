//! The clouds of the sky as they are right now: blended between weathers,
//! drifting with the wind, hiding the sun and throwing their shadows.
//!
//! [`SkyClouds`] is what everything else reads, the sky shader, the sun, the
//! light of the sky and the shadows on the ground. A game that draws clouds of
//! its own, say real volumes, turns [`SkyClouds::draw_in_sky`] off and reads
//! [`SkyClouds::current`], [`SkyClouds::drift`] and [`SkyClouds::cover_at`]
//! to put them where the sky would have; it can also set the sun cover or
//! the shadow image itself.
//!
//! [`CloudWeather`] blends to other clouds over a while, from code or from
//! the editor, and back to those of the map.

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    math::DVec2,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use mge_format::{CloudPreset, CloudsDef};

use super::{MapSky, SkyStatus};

/// Cells after which the noise of the clouds repeats along each axis, in
/// `sky.wesl` as well. The drift and the change of shape are handed to the
/// shader within one period: they never wrap where it shows, and the numbers
/// stay small enough for f32 however long the game runs. A power of two, the
/// lattice wraps by a mask.
pub(crate) const CLOUD_PERIOD: u32 = 256;
/// How fast the shape changes per unit of `morph` and second.
const CLOUD_MORPH: f64 = 0.012;
/// Texels of the shadow tile along each side.
pub const SHADOW_TEXELS: u32 = 128;
/// Cells of noise along each side of the shadow tile.
pub(crate) const SHADOW_CELLS: u32 = 4;
/// The shadow tile is made anew once the shape moved this far.
const SHADOW_MORPH_STEP: f32 = 0.02;

/// The clouds as they are now, and how the game wants them handled.
#[derive(Resource, Debug, Clone)]
pub struct SkyClouds {
    /// The clouds after blending, `None` without any.
    pub current: Option<CloudsDef>,
    /// How far the wind moved them, in cloud tiles.
    pub drift: DVec2,
    /// How far their shape changed.
    pub morph: f64,
    /// How much of the brightest sun the clouds hide, 0 to 1.
    pub sun_cover: f32,
    /// The sky draws the clouds. Off for a game that draws its own: the sky
    /// leaves them out, everything else still follows them.
    pub draw_in_sky: bool,
    /// The clouds throw shadows on the ground where the platform can.
    pub shadows: bool,
    /// Takes the place of the computed sun cover, for clouds of the game.
    pub sun_cover_override: Option<f32>,
    /// Takes the place of the computed shadow tile: an image whose red
    /// channel is the light let through, tiled over `shadow_size` metres.
    pub shadow_image_override: Option<Handle<Image>>,
    /// The shadow tile made from [`Self::current`].
    pub(crate) shadow_image: Option<Handle<Image>>,
    /// What the shadow tile was made from.
    pub(crate) shadow_made: Option<(CloudsDef, f32)>,
}

impl Default for SkyClouds {
    fn default() -> Self {
        Self {
            current: None,
            drift: DVec2::ZERO,
            morph: 0.0,
            sun_cover: 0.0,
            draw_in_sky: true,
            shadows: true,
            sun_cover_override: None,
            shadow_image_override: None,
            shadow_image: None,
            shadow_made: None,
        }
    }
}

impl SkyClouds {
    /// How much cloud lies in the way looking along `ray`, 0 to 1, as the
    /// sky draws it.
    pub fn cover_at(&self, ray: Vec3) -> f32 {
        match &self.current {
            Some(clouds) => sky_cover(clouds, cloud_offset(clouds, self.drift, self.morph), ray),
            None => 0.0,
        }
    }

    /// How much of the sunlight reaches the ground, 0 to 1.
    pub fn sun_factor(&self) -> f32 {
        let dimming = self
            .current
            .map_or(0.0, |clouds| clouds.sun_dimming.clamp(0.0, 1.0));
        1.0 - self.sun_cover.clamp(0.0, 1.0) * dimming
    }

    /// The image the shadows of the clouds are drawn with, if any.
    pub fn shadow_image(&self) -> Option<&Handle<Image>> {
        self.shadow_image_override
            .as_ref()
            .or(self.shadow_image.as_ref())
    }
}

/// Blends the clouds towards others over a while. Without a blend going on
/// the clouds are those of the map.
#[derive(Resource, Debug, Clone, Default)]
pub struct CloudWeather {
    blend: Option<Blend>,
}

#[derive(Debug, Clone)]
struct Blend {
    /// Where the blend started, taken from the clouds then.
    from: Option<Option<CloudsDef>>,
    /// `None` blends back to the clouds of the map.
    to: Option<Option<CloudsDef>>,
    seconds: f32,
    done: f32,
}

impl CloudWeather {
    /// Blends to `clouds` over `seconds`, `None` clears the sky.
    pub fn blend_to(&mut self, clouds: Option<CloudsDef>, seconds: f32) {
        self.start(Some(clouds), seconds);
    }

    /// Blends to the clouds of a preset.
    pub fn blend_to_preset(&mut self, preset: CloudPreset, seconds: f32) {
        let clouds = (preset != CloudPreset::Clear).then(|| CloudsDef::preset(preset));
        self.blend_to(clouds, seconds);
    }

    /// Blends back to the clouds of the map.
    pub fn back_to_map(&mut self, seconds: f32) {
        self.start(None, seconds);
    }

    /// The share of the blend done, 0 to 1, `None` without one.
    pub fn progress(&self) -> Option<f32> {
        self.blend.as_ref().map(|blend| blend.share())
    }

    /// Whether the clouds are others than those of the map.
    pub fn is_away(&self) -> bool {
        self.blend.as_ref().is_some_and(|blend| blend.to.is_some())
    }

    fn start(&mut self, to: Option<Option<CloudsDef>>, seconds: f32) {
        self.blend = Some(Blend {
            from: None,
            to,
            seconds: seconds.max(0.0),
            done: 0.0,
        });
    }
}

impl Blend {
    fn share(&self) -> f32 {
        if self.seconds <= 0.0 {
            1.0
        } else {
            (self.done / self.seconds).clamp(0.0, 1.0)
        }
    }
}

/// Between two clouds, either of them none.
pub fn blend(from: Option<&CloudsDef>, to: Option<&CloudsDef>, t: f32) -> Option<CloudsDef> {
    let t = t.clamp(0.0, 1.0);
    match (from, to) {
        (None, None) => None,
        (Some(_), None) if t >= 1.0 => None,
        (Some(from), None) => Some(from.lerp(&from.none_like(), t)),
        (None, Some(to)) => Some(to.none_like().lerp(to, t)),
        (Some(from), Some(to)) => Some(from.lerp(to, t)),
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<SkyClouds>()
        .init_resource::<CloudWeather>();
}

/// Blends, moves and measures the clouds, before the lights follow the sky.
pub(crate) fn update(
    time: Res<Time>,
    status: Res<SkyStatus>,
    skies: Query<&MapSky>,
    mut weather: ResMut<CloudWeather>,
    mut clouds: ResMut<SkyClouds>,
    mut images: Option<ResMut<Assets<Image>>>,
) {
    let map = status
        .map
        .and_then(|map| skies.get(map).ok())
        .and_then(|sky| sky.0.clouds);
    let step = time.delta_secs();

    let current = match weather.blend.as_mut() {
        None => map,
        Some(blend) => {
            let from = *blend.from.get_or_insert(clouds.current);
            blend.done += step;
            let to = blend.to.unwrap_or(map);
            let now = self::blend(from.as_ref(), to.as_ref(), blend.share());
            if blend.share() >= 1.0 && blend.to.is_none() {
                weather.blend = None;
            }
            now
        }
    };
    if clouds.current != current {
        clouds.current = current;
    }

    if let Some(def) = current {
        let step = f64::from(step);
        let heading = DVec2::new(
            f64::from(def.direction.cos()),
            f64::from(def.direction.sin()),
        );
        // f64 keeps the sums exact for centuries, they are never wrapped here
        let drift = clouds.drift + heading * f64::from(def.speed) * step / 60.0;
        let morph = clouds.morph + f64::from(def.morph) * CLOUD_MORPH * step;
        clouds.drift = drift;
        clouds.morph = morph;
    }

    let cover = match (clouds.sun_cover_override, current) {
        (Some(cover), _) => cover,
        (None, None) => 0.0,
        (None, Some(_)) => sun_direction(&status, &skies).map_or(0.0, |sun| clouds.cover_at(sun)),
    };
    if clouds.sun_cover != cover {
        clouds.sun_cover = cover;
    }

    // the shadow tile, made anew when the clouds change their shape
    let wanted = current.filter(|def| clouds.shadows && def.shadows > 0.0);
    let Some(images) = images.as_mut() else {
        return;
    };
    match wanted {
        None => {
            if clouds.shadow_image.is_some() {
                clouds.shadow_image = None;
                clouds.shadow_made = None;
            }
        }
        Some(def) => {
            // within one period, the noise repeats along it
            let morph = clouds.morph.rem_euclid(f64::from(CLOUD_PERIOD)) as f32;
            let fresh = clouds.shadow_made.is_some_and(|(made, at)| {
                shape_of(&made) == shape_of(&def) && (morph - at).abs() < SHADOW_MORPH_STEP
            });
            if !fresh || clouds.shadow_image.is_none() {
                let image = shadow_tile(&def, morph);
                let kept = clouds
                    .shadow_image
                    .as_ref()
                    .and_then(|handle| images.get_mut(handle).map(|mut old| *old = image.clone()));
                if kept.is_none() {
                    clouds.shadow_image = Some(images.add(image));
                }
                clouds.shadow_made = Some((def, morph));
            }
        }
    }
}

/// The direction to the brightest sun above the horizon.
fn sun_direction(status: &SkyStatus, skies: &Query<&MapSky>) -> Option<Vec3> {
    let sky = skies.get(status.map?).ok()?;
    let index = status.state.brightest(&sky.0)?;
    let body = status.state.bodies.get(index)?;
    (body.direction.y > 0.0).then_some(body.direction)
}

/// What the shadow tile depends on, all but the drift.
fn shape_of(def: &CloudsDef) -> [f32; 4] {
    [def.coverage, def.softness, def.detail, def.shadows]
}

/// The red channel is the light let through: 1 open sky, less under a cloud.
fn shadow_tile(def: &CloudsDef, morph: f32) -> Image {
    let size = SHADOW_TEXELS;
    let mut data = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let at = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / size as f32;
            let cover = ground_cover(def, at, morph);
            let light = 1.0 - cover * def.shadows.clamp(0.0, 1.0);
            data.push((light * 255.0).round() as u8);
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// How much cloud covers a point of the shadow tile, `at` from 0 to 1. The
/// tile wraps: the noise repeats every `PERIOD` cells.
pub fn ground_cover(def: &CloudsDef, at: Vec2, morph: f32) -> f32 {
    const PERIOD: u32 = SHADOW_CELLS;
    let shape = fbm(
        Vec3::new(at.x * PERIOD as f32, at.y * PERIOD as f32, morph),
        4,
        def.detail,
        Some(PERIOD),
    );
    threshold(def, shape)
}

/// Where the noise of the sky's clouds stands after drifting by `drift` and
/// changing shape by `morph`: the drift seen in the plane of the clouds and
/// the morph, both within one period of the noise. As the noise repeats
/// every period, this is the same as the unwrapped sums.
pub fn cloud_offset(def: &CloudsDef, drift: DVec2, morph: f64) -> Vec3 {
    let period = f64::from(CLOUD_PERIOD);
    let stretch = f64::from(def.stretch.clamp(0.0, 1.0));
    let (sin, cos) = f64::from(def.direction).sin_cos();
    let along = drift.dot(DVec2::new(cos, sin)) * (1.0 - stretch * 0.85);
    let across = drift.dot(DVec2::new(-sin, cos)) * (1.0 + stretch * 1.5);
    let wrap = |v: f64| v.rem_euclid(period) as f32;
    Vec3::new(wrap(along), wrap(across), wrap(morph))
}

/// How much cloud the sky shows along `ray`, the same as `clouds()` in
/// `sky.wesl`. `offset` comes from [`cloud_offset`].
pub fn sky_cover(def: &CloudsDef, offset: Vec3, ray: Vec3) -> f32 {
    if ray.y <= 0.0 {
        return 0.0;
    }
    let ray = ray.normalize();
    let scale = def.scale.max(0.05);
    let at = plane(def, Vec2::new(ray.x, ray.z) / (ray.y + 0.12) * 0.7 * scale) - offset.truncate();
    let shape = fbm(at.extend(offset.z), 5, def.detail, None);
    let fade = smoothstep(0.0, 0.16, ray.y);
    threshold(def, shape) * fade
}

fn threshold(def: &CloudsDef, shape: f32) -> f32 {
    let need = 1.0 - def.coverage.clamp(0.0, 1.0);
    let soft = def.softness.max(0.01) * 0.5;
    let limit = 0.25 + (0.75 - 0.25) * need;
    smoothstep(limit - soft * 0.5, limit + soft * 0.5, shape)
}

fn plane(def: &CloudsDef, at: Vec2) -> Vec2 {
    let stretch = def.stretch.clamp(0.0, 1.0);
    let wind = Vec2::new(def.direction.cos(), def.direction.sin());
    let along = at.dot(wind) * (1.0 - stretch * 0.85);
    let across = at.dot(Vec2::new(-wind.y, wind.x)) * (1.0 + stretch * 1.5);
    Vec2::new(along, across)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn pcg(v: u32) -> u32 {
    let state = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / 16_777_216.0
}

/// Value noise as `cloud_noise` in `sky.wesl`: the lattice repeats every
/// `period` cells along x and y and every [`CLOUD_PERIOD`] along z.
fn noise3(p: Vec3, period: u32) -> f32 {
    let f = p - p.floor();
    let u = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let q = p.floor().as_ivec3();
    let wrap = |v: i32, plus: i32, period: u32| (v + plus).rem_euclid(period as i32) as u32;
    let (x0, x1) = (wrap(q.x, 0, period), wrap(q.x, 1, period));
    let (y0, y1) = (wrap(q.y, 0, period), wrap(q.y, 1, period));
    let z0 = pcg(wrap(q.z, 0, CLOUD_PERIOD));
    let z1 = pcg(wrap(q.z, 1, CLOUD_PERIOD));
    let a = pcg(y0.wrapping_add(z0));
    let b = pcg(y1.wrapping_add(z0));
    let c = pcg(y0.wrapping_add(z1));
    let d = pcg(y1.wrapping_add(z1));
    let corner = |x: u32, h: u32| unit(pcg(x.wrapping_add(h)));
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(
            mix(corner(x0, a), corner(x1, a), u.x),
            mix(corner(x0, b), corner(x1, b), u.x),
            u.y,
        ),
        mix(
            mix(corner(x0, c), corner(x1, c), u.x),
            mix(corner(x0, d), corner(x1, d), u.x),
            u.y,
        ),
        u.z,
    )
}

fn fbm(p: Vec3, octaves: u32, detail: f32, tile: Option<u32>) -> f32 {
    let gain = 0.3 + 0.4 * detail.clamp(0.0, 1.0);
    let (mut sum, mut total, mut plain) = (0.0, 0.0, 0.0);
    let (mut weight, mut reference) = (0.5, 0.5);
    let mut at = p;
    // octaves double exactly, so each repeats where the first does
    let mut period = tile.unwrap_or(CLOUD_PERIOD);
    for _ in 0..octaves {
        sum += noise3(at, period) * weight;
        total += weight;
        plain += reference;
        match tile {
            // a tile that wraps is not shifted along x, y, its lattice grows
            Some(_) => {
                at = Vec3::new(at.x * 2.0, at.y * 2.0, at.z * 2.0 + 11.7);
                period *= 2;
            }
            None => at = at * 2.0 + Vec3::new(17.1, 5.3, 11.7),
        }
        weight *= gain;
        reference *= 0.5;
    }
    sum / total * plain
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::SkyDef;

    #[test]
    fn the_clouds_repeat_after_a_period_and_never_jump() {
        let def = CloudsDef::default();
        let period = CLOUD_PERIOD as f32;
        for (x, z) in [(0.3, 0.6), (-0.5, 0.2), (0.1, -0.7)] {
            let ray = Vec3::new(x, 0.5, z).normalize();
            let at = Vec3::new(17.3, 201.9, 4.2);
            let here = sky_cover(&def, at, ray);
            for shift in [Vec3::X, Vec3::Y, Vec3::Z] {
                let there = sky_cover(&def, at + shift * period, ray);
                assert!((here - there).abs() < 1e-3, "{shift}: {here} {there}");
            }
        }
        // after 100 days of strong wind the offset is still small and exact
        let far = cloud_offset(&def, DVec2::new(3.0e5, -2.0e5), 9.0e4);
        assert!(far.abs().max_element() < period, "{far}");
    }

    #[test]
    fn the_cpu_noise_matches_the_hash_of_the_shader() {
        // pcg(0) as the shader computes it
        assert_eq!(pcg(0), {
            let state = 2_891_336_453u32;
            let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
            (word >> 22) ^ word
        });
        let n = noise3(Vec3::new(1.5, 2.25, 0.5), CLOUD_PERIOD);
        assert!((0.0..=1.0).contains(&n));
    }

    #[test]
    fn more_coverage_covers_more_of_the_sky() {
        let mut covered = Vec::new();
        for coverage in [0.1, 0.5, 0.9] {
            let def = CloudsDef {
                coverage,
                ..default()
            };
            let mut sum = 0.0;
            for i in 0..200 {
                let angle = i as f32 * 0.37;
                let ray = Vec3::new(angle.cos(), 0.5 + (i % 7) as f32 * 0.07, angle.sin());
                sum += sky_cover(&def, Vec3::ZERO, ray);
            }
            covered.push(sum);
        }
        assert!(
            covered[0] < covered[1] && covered[1] < covered[2],
            "{covered:?}"
        );
        // nothing below the horizon
        assert_eq!(
            sky_cover(&CloudsDef::default(), Vec3::ZERO, Vec3::NEG_Y),
            0.0
        );
    }

    #[test]
    fn the_shadow_tile_wraps() {
        let def = CloudsDef {
            coverage: 0.6,
            ..default()
        };
        for y in [0.1, 0.4, 0.8] {
            let left = ground_cover(&def, Vec2::new(0.0, y), 0.3);
            let right = ground_cover(&def, Vec2::new(1.0, y), 0.3);
            assert!((left - right).abs() < 1e-4, "{left} {right}");
        }
        let image = shadow_tile(&def, 0.0);
        let data = image.data.unwrap();
        assert_eq!(data.len(), (SHADOW_TEXELS * SHADOW_TEXELS) as usize);
        assert!(data.iter().any(|&v| v < 255) && data.contains(&255));
    }

    #[test]
    fn blends_run_between_none_and_clouds() {
        let storm = CloudsDef::preset(CloudPreset::Storm);
        assert_eq!(blend(None, None, 0.5), None);
        assert_eq!(blend(None, Some(&storm), 0.0).unwrap().coverage, 0.0);
        assert_eq!(blend(None, Some(&storm), 1.0), Some(storm));
        assert_eq!(blend(Some(&storm), None, 1.0), None);
        let half = blend(Some(&storm), None, 0.5).unwrap();
        assert!((half.coverage - storm.coverage * 0.5).abs() < 1e-5);
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<SkyStatus>();
        plugin(&mut app);
        app.add_systems(Update, update);
        app
    }

    #[test]
    fn the_weather_blends_away_from_the_map_and_back() {
        let mut app = app();
        let sky = SkyDef {
            clouds: Some(CloudsDef::preset(CloudPreset::Fair)),
            ..default()
        };
        let map = app.world_mut().spawn(MapSky(sky)).id();
        app.world_mut().resource_mut::<SkyStatus>().map = Some(map);
        app.update();
        let fair = CloudsDef::preset(CloudPreset::Fair);
        assert_eq!(app.world().resource::<SkyClouds>().current, Some(fair));

        // a blend of no time is there at once
        app.world_mut()
            .resource_mut::<CloudWeather>()
            .blend_to_preset(CloudPreset::Overcast, 0.0);
        app.update();
        let overcast = CloudsDef::preset(CloudPreset::Overcast);
        assert_eq!(app.world().resource::<SkyClouds>().current, Some(overcast));
        assert!(app.world().resource::<CloudWeather>().is_away());

        app.world_mut()
            .resource_mut::<CloudWeather>()
            .back_to_map(0.0);
        app.update();
        assert_eq!(app.world().resource::<SkyClouds>().current, Some(fair));
        assert!(app.world().resource::<CloudWeather>().progress().is_none());
    }

    #[test]
    fn a_game_can_take_the_sun_cover_over() {
        let mut app = app();
        app.world_mut()
            .resource_mut::<SkyClouds>()
            .sun_cover_override = Some(0.75);
        app.update();
        let clouds = app.world().resource::<SkyClouds>();
        assert_eq!(clouds.sun_cover, 0.75);
        // without clouds nothing dims the sun
        assert_eq!(clouds.sun_factor(), 1.0);
    }
}
