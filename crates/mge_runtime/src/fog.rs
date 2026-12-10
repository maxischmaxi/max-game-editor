//! Fog that is thicker in some places than in others: the fog of the map
//! thinning out going up, and boxes of fog of their own.
//!
//! Both are drawn by bevy's volumetric fog, whose shader is replaced by one
//! that dims the light by the fog between a point and its light, see
//! `volumetric_fog.wesl`.

use bevy::{
    asset::{RenderAssetUsages, io::embedded::EmbeddedAssetRegistry},
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    light::FogVolume,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use mge_format::FogVolumeDef;

use crate::look::{LookSettings, LookSystems};

/// How much brighter than one scattering fog is lit. Real fog scatters the
/// light many times, what is drawn only once.
pub(crate) const FOG_LIGHT: f32 = 4.0;

/// Texels of the height profile of the fog of the map.
const PROFILE: u32 = 256;
/// Texels of a box of fog across and up.
const ACROSS: u32 = 16;
const UP: u32 = 32;

/// A box of fog. The fog itself is a child, made anew when the box changes.
#[derive(Component, Debug, Clone)]
#[require(Transform, Visibility)]
pub struct MgeFogVolume {
    pub def: FogVolumeDef,
    /// The child that is drawn and what it was made from.
    made: Option<(Entity, FogVolumeDef)>,
}

impl MgeFogVolume {
    pub fn new(def: FogVolumeDef) -> Self {
        Self { def, made: None }
    }
}

/// The fog a [`MgeFogVolume`] is drawn by.
#[derive(Component, Debug, Clone, Copy)]
pub struct FogVolumePart;

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(PostUpdate, local_volumes.in_set(LookSystems));
}

/// Draws the fog with the shader of this crate, for apps that draw.
pub(crate) fn render_plugin(app: &mut App) {
    let Some(embedded) = app.world().get_resource::<EmbeddedAssetRegistry>() else {
        return;
    };
    // the path bevy_pbr registers its shader at, which this one takes over
    embedded.insert_asset(
        std::path::PathBuf::from(file!()).with_file_name("volumetric_fog.wesl"),
        std::path::Path::new("bevy_pbr/volumetric_fog/volumetric_fog.wesl"),
        include_bytes!("volumetric_fog.wesl").as_slice(),
    );
}

fn local_volumes(
    mut commands: Commands,
    settings: Res<LookSettings>,
    mut volumes: Query<(Entity, &mut MgeFogVolume)>,
    mut images: Option<ResMut<Assets<Image>>>,
) {
    let shown = settings.enabled && settings.volumetric_fog;
    for (entity, mut volume) in &mut volumes {
        let def = volume.def.clamped();
        let wanted = shown && def.density > 0.0;
        let fresh = volume.made.is_some_and(|(_, made)| made == def);
        if wanted == volume.made.is_some() && (fresh || !wanted) {
            continue;
        }
        if let Some((old, _)) = volume.made.take() {
            commands.entity(old).try_despawn();
        }
        if !wanted {
            continue;
        }
        let texture = images.as_mut().map(|images| images.add(box_texture(&def)));
        let part = commands
            .spawn((
                Name::new("Fog"),
                FogVolumePart,
                FogVolume {
                    fog_color: color(def.color),
                    density_factor: def.density,
                    density_texture: texture,
                    absorption: 0.0,
                    scattering: 1.0,
                    light_intensity: FOG_LIGHT * def.glow,
                    ..default()
                },
                Transform::from_scale(def.size),
                ChildOf(entity),
            ))
            .id();
        volume.made = Some((part, def));
    }
}

pub(crate) fn color(color: mge_format::Rgba) -> Color {
    let [red, green, blue, _] = color.0;
    Color::linear_rgb(red, green, blue)
}

/// How thick a box of fog is at a point, `at` from 0 to 1 along each side.
pub fn box_density(def: &FogVolumeDef, at: Vec3) -> f32 {
    // from a side inwards it fades in over `edge` of the half side
    let inwards = (at.min(Vec3::ONE - at) * 2.0).clamp(Vec3::ZERO, Vec3::ONE);
    let fade = |inwards: f32| {
        if def.edge <= 0.0 {
            1.0
        } else {
            let t = (inwards / def.edge).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        }
    };
    // going up it thins from the bottom on, without a hard top
    let height = at.y * def.size.y;
    let thin = (-def.falloff * height).exp();
    // fog that thins going up lies on the ground, it fades at its top only
    let up = if def.falloff > 0.0 {
        ((1.0 - at.y) * 2.0).clamp(0.0, 1.0)
    } else {
        inwards.y
    };
    fade(inwards.x) * fade(inwards.z) * fade(up) * thin
}

fn box_texture(def: &FogVolumeDef) -> Image {
    let mut data = Vec::with_capacity((ACROSS * ACROSS * UP) as usize);
    for z in 0..ACROSS {
        for y in 0..UP {
            for x in 0..ACROSS {
                let at = (Vec3::new(x as f32, y as f32, z as f32) + 0.5)
                    / Vec3::new(ACROSS as f32, UP as f32, ACROSS as f32);
                data.push((box_density(def, at) * 255.0).round() as u8);
            }
        }
    }
    texture(
        Extent3d {
            width: ACROSS,
            height: UP,
            depth_or_array_layers: ACROSS,
        },
        data,
    )
}

/// How thick the fog of the map is `above` metres over its floor.
pub fn height_density(falloff: f32, above: f32) -> f32 {
    (-falloff.max(0.0) * above.max(0.0)).exp()
}

/// The height profile of the fog of the map: up through `span` metres from
/// its floor, a texel in the middle of each step.
pub(crate) fn profile_texture(falloff: f32, span: f32) -> Image {
    let data = (0..PROFILE)
        .map(|y| {
            let above = (y as f32 + 0.5) / PROFILE as f32 * span;
            (height_density(falloff, above) * 255.0).round() as u8
        })
        .collect();
    texture(
        Extent3d {
            width: 1,
            height: PROFILE,
            depth_or_array_layers: 1,
        },
        data,
    )
}

/// Where in the profile the bottom of a box of fog lies that is `span`
/// metres high, as the box reaches from `bottom` and the fog lies on `floor`.
pub(crate) fn profile_offset(bottom: f32, floor: f32, span: f32) -> f32 {
    (bottom - floor) / span
}

fn texture(size: Extent3d, data: Vec<u8>) -> Image {
    let mut image = Image::new(
        size,
        TextureDimension::D3,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        address_mode_w: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_of_fog_fades_at_its_sides_and_thins_going_up() {
        let def = FogVolumeDef {
            size: Vec3::new(10.0, 10.0, 10.0),
            falloff: 0.2,
            edge: 0.5,
            ..default()
        };
        let middle = box_density(&def, Vec3::new(0.5, 0.0, 0.5));
        assert!((middle - 1.0).abs() < 1e-5);
        // half way up it is exp(-0.2 * 5)
        let up = box_density(&def, Vec3::new(0.5, 0.5, 0.5));
        assert!((up - (-1.0f32).exp()).abs() < 1e-4, "{up}");
        assert_eq!(box_density(&def, Vec3::new(0.0, 0.0, 0.5)), 0.0);
        assert_eq!(box_density(&def, Vec3::new(0.5, 1.0, 0.5)), 0.0);
        let near_side = box_density(&def, Vec3::new(0.1, 0.0, 0.5));
        assert!(near_side > 0.0 && near_side < 1.0);
        // fog as thick everywhere fades at its bottom too
        let even = FogVolumeDef {
            falloff: 0.0,
            ..def
        };
        assert_eq!(box_density(&even, Vec3::new(0.5, 0.0, 0.5)), 0.0);
        assert!((box_density(&even, Vec3::splat(0.5)) - 1.0).abs() < 1e-5);
        // a hard edge does not fade
        let hard = FogVolumeDef {
            edge: 0.0,
            falloff: 0.0,
            ..def
        };
        assert_eq!(box_density(&hard, Vec3::new(0.01, 0.01, 0.01)), 1.0);
    }

    #[test]
    fn the_profile_of_the_map_fog_falls_from_its_floor() {
        assert_eq!(height_density(0.5, -3.0), 1.0);
        assert!((height_density(0.5, 2.0) - (-1.0f32).exp()).abs() < 1e-6);
        let image = profile_texture(0.05, 100.0);
        let data = image.data.as_ref().unwrap();
        assert_eq!(data.len(), PROFILE as usize);
        assert!(data[0] >= 250 && data.windows(2).all(|pair| pair[0] >= pair[1]));
        // a box from 20 below to 80 above the floor
        assert!((profile_offset(-20.0, 0.0, 100.0) + 0.2).abs() < 1e-6);
    }

    #[test]
    fn the_shader_is_bevys_with_light_dimmed_by_the_fog_before_it() {
        let shader = include_str!("volumetric_fog.wesl");
        assert_eq!(shader.matches("exp(-light_depth(P_world").count(), 2);
        assert!(!shader.contains("density * bounding_radius"));
    }
}
