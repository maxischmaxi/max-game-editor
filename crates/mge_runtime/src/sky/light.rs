//! The light of the sky from all around: what lies in the open is lit by the
//! colors above and below it and mirrors them, where the ambient light alone
//! is the same from everywhere.
//!
//! The colors of the sky are worked out here as its shader draws them,
//! without stars, clouds and bodies, and blurred into two small cubes. That
//! needs nothing of the device, so it is the same on the web.

use bevy::prelude::*;
use mge_format::SkyState;

use super::material::{SkyMotion, SkyUniform};
use super::{MapSky, SkyConfig, SkyStatus};
use crate::assets::linear_of;
use crate::cubemap::{filtered, image, levels, luminance};

/// Side of the cube that is mirrored, its smaller steps are for rougher
/// surfaces.
const SPECULAR: u32 = 16;
/// Side of the cube matte surfaces are lit by.
const DIFFUSE: u32 = 8;
/// How far a number of the sky has to move before the cubes are made anew.
const STEP: f32 = 0.01;

/// The light of the sky that is shown, for the cameras that take it.
#[derive(Resource, Debug, Clone, Default)]
pub struct SkyLight {
    /// Whether a sky lights the cameras right now.
    pub active: bool,
    pub diffuse: Handle<Image>,
    pub specular: Handle<Image>,
    /// What the cubes are multiplied by, they are kept at a brightness of one.
    pub intensity: f32,
    /// The numbers the cubes were made of.
    key: Vec<f32>,
}

fn mix(from: f32, to: f32, by: f32) -> f32 {
    from + (to - from) * by
}

fn smoothstep(from: f32, to: f32, at: f32) -> f32 {
    let t = ((at - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The color of the sky in a direction, as `sky.wesl` draws its ground and
/// its day and night without what moves over them.
fn radiance(sky: &SkyUniform, ray: Vec3) -> Vec3 {
    let (day, twilight) = (sky.time.z, sky.time.w);
    let (haze, style, brightness) = (sky.day_zenith.w, sky.styles.x, sky.styles.w);
    let horizon = sky.day_horizon.truncate();
    let tint = sky.sunset_tint.truncate();
    let up = ray.y.max(0.0);
    let sunward = ray.dot(sky.sun.truncate()).max(0.0) * sky.sun.w;

    let mut color = horizon.lerp(sky.day_zenith.truncate(), up.powf(mix(0.75, 0.3, haze)));
    if style == 1.0 {
        color *= 1.0 - 0.25 * up * up;
        let forward = sunward.powi(8) * 0.25 + sunward.powi(64) * 0.5;
        color += horizon * forward * (0.4 + haze);
        color = color.lerp(horizon * 1.15, (-up * 9.0).exp() * haze);
    }
    if twilight > 0.0 {
        let side = 0.3 + 0.7 * sunward * sunward;
        let band = (-up * mix(11.0, 5.0, haze)).exp();
        let veil = (-up * mix(4.0, 2.0, haze)).exp();
        color *= Vec3::ONE.lerp(Vec3::new(0.55, 0.6, 0.85), twilight * (1.0 - band));
        let low = (twilight * veil * side * 0.55).clamp(0.0, 1.0);
        color = color.lerp(tint * Vec3::new(1.0, 0.55, 0.75), low);
        color = color.lerp(tint * 1.35, (twilight * band * side).clamp(0.0, 1.0));
        color += tint * twilight * sunward.powi(24) * 0.6;
    }
    let night_horizon = sky.night_horizon.truncate();
    let night = night_horizon.lerp(sky.night_zenith.truncate(), up.powf(0.45));
    let color = night.lerp(color * brightness, day);

    let ground = (night_horizon * 0.5).lerp(sky.day_ground.truncate() * brightness, day);
    let ground = ground.lerp(ground * tint * 2.0, twilight * 0.5);
    color.lerp(ground, smoothstep(0.0, -0.12, ray.y) * 0.9)
}

/// The two cubes of a sky, matte and mirrored, at a brightness of one.
fn cubes(sky: &SkyUniform) -> (Vec<Vec3>, Vec<Vec3>) {
    let (mut diffuse, mut specular) = filtered(DIFFUSE, SPECULAR, Vec3::ONE, &|ray, _| radiance(sky, ray));
    let mean = diffuse.iter().map(|color| luminance(*color)).sum::<f32>() / diffuse.len() as f32;
    if mean > 1e-6 {
        for texel in diffuse.iter_mut().chain(&mut specular) {
            *texel /= mean;
        }
    }
    (diffuse, specular)
}

/// The numbers of a sky its light depends on.
fn key(sky: &SkyUniform) -> Vec<f32> {
    let mut key = vec![sky.time.z, sky.time.w, sky.styles.x, sky.styles.w];
    for part in [
        sky.sun,
        sky.day_zenith,
        sky.day_horizon,
        sky.day_ground,
        sky.sunset_tint,
        sky.night_zenith,
        sky.night_horizon,
    ] {
        key.extend(part.to_array());
    }
    key
}

/// How bright the light of the sky is: as the ambient light it stands in for.
fn intensity(state: &SkyState) -> f32 {
    let color = linear_of(state.ambient_color);
    let luminance = color.red * 0.2126 + color.green * 0.7152 + color.blue * 0.0722;
    (state.ambient_brightness * luminance).max(0.0)
}

/// Keeps the cubes of the sky that is shown, after its state is known.
pub(crate) fn update(
    config: Res<SkyConfig>,
    status: Res<SkyStatus>,
    skies: Query<&MapSky>,
    mut light: ResMut<SkyLight>,
    images: Option<ResMut<Assets<Image>>>,
) {
    let sky = (status.map)
        .filter(|_| config.enabled && config.drive_ambient && config.cameras.light)
        .and_then(|map| skies.get(map).ok())
        // it stands in for the ambient light of the sky, not for the map's own
        .filter(|sky| sky.0.lighting.drive_ambient && sky.0.lighting.sky_light);
    let (Some(sky), Some(mut images)) = (sky, images) else {
        if light.active {
            light.active = false;
        }
        return;
    };
    let uniform = SkyUniform::new(&sky.0, &status.state, &SkyMotion::default());
    let now = key(&uniform);
    let moved = now.len() != light.key.len()
        || (now.iter().zip(&light.key)).any(|(now, before)| (now - before).abs() > STEP);
    let lost = !images.contains(&light.diffuse) || !images.contains(&light.specular);
    if moved || lost {
        let (diffuse, specular) = cubes(&uniform);
        let diffuse = image(DIFFUSE, 1, &diffuse);
        let specular = image(SPECULAR, levels(SPECULAR), &specular);
        if lost {
            light.diffuse = images.add(diffuse);
            light.specular = images.add(specular);
        } else {
            let _ = images.insert(&light.diffuse, diffuse);
            let _ = images.insert(&light.specular, specular);
        }
        light.key = now;
    }
    let intensity = intensity(&status.state);
    if !light.active || light.intensity != intensity {
        light.active = true;
        light.intensity = intensity;
    }
}

#[cfg(test)]
mod tests {
    use mge_format::SkyDef;

    use super::*;

    fn noon() -> SkyUniform {
        let sky = SkyDef::default();
        let state = sky.sample(12.0, 0.0);
        SkyUniform::new(&sky, &state, &SkyMotion::default())
    }

    #[test]
    fn the_cubes_hold_the_sky_above_and_the_ground_below() {
        let sky = noon();
        let (diffuse, specular) = cubes(&sky);
        assert_eq!(diffuse.len(), (6 * DIFFUSE * DIFFUSE) as usize);
        let per_face: u32 = (0..levels(SPECULAR))
            .map(|step| (SPECULAR >> step).pow(2))
            .sum();
        assert_eq!(specular.len(), (6 * per_face) as usize);
        assert!(
            diffuse
                .iter()
                .chain(&specular)
                .all(|c| c.is_finite() && c.min_element() >= 0.0)
        );

        let mean = diffuse.iter().map(|c| luminance(*c)).sum::<f32>() / diffuse.len() as f32;
        assert!((mean - 1.0).abs() < 1e-3);

        // sharp: straight up is the zenith, straight down the ground
        let side = SPECULAR as usize;
        let face = per_face as usize;
        let up = specular[2 * face + side * side / 2 + side / 2];
        let down = specular[3 * face + side * side / 2 + side / 2];
        let zenith = sky.day_zenith.truncate();
        assert!(up.normalize().dot(zenith.normalize()) > 0.99);
        assert!(up.z > up.x, "the day sky is blue: {up}");
        assert_ne!(up, down);
        // the roughest step is one texel a face and close to the matte light
        let rough = specular[2 * face + face - 1];
        let matte_up = crate::cubemap::matte(&|ray| radiance(&sky, ray), Vec3::Y).normalize();
        assert!(rough.normalize().dot(matte_up) > 0.98);

        let image = image(SPECULAR, levels(SPECULAR), &specular);
        assert_eq!(image.data.as_ref().unwrap().len(), specular.len() * 8);
        assert_eq!(image.texture_descriptor.mip_level_count, 5);
    }

    #[test]
    fn night_is_darker_than_day() {
        let sky = SkyDef::default();
        assert!(intensity(&sky.sample(0.0, 0.0)) < intensity(&sky.sample(12.0, 0.0)));
    }
}
