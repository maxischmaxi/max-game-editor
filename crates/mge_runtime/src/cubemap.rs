//! Cubes of light as bevy lights and mirrors with them, blurred on the cpu:
//! one for matte surfaces and one whose smaller steps are for rougher
//! mirrors. The sky and the probes of a map both make theirs here.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};

/// How bright a color is to the eye.
pub(crate) fn luminance(color: Vec3) -> f32 {
    color.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// Where a texel of a cube looks. The faces are +x -x +y -y +z -z of a cube
/// that is mirrored along z, as bevy reads them.
pub(crate) fn direction(face: usize, u: f32, v: f32) -> Vec3 {
    let (s, t) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
    let cube = match face {
        0 => Vec3::new(1.0, -t, -s),
        1 => Vec3::new(-1.0, -t, s),
        2 => Vec3::new(s, 1.0, t),
        3 => Vec3::new(s, -1.0, -t),
        4 => Vec3::new(s, -t, 1.0),
        _ => Vec3::new(-s, -t, -1.0),
    };
    Vec3::new(cube.x, cube.y, -cube.z).normalize()
}

/// Two numbers in 0..1 that spread evenly over `count` picks.
fn spread(index: u32, count: u32) -> (f32, f32) {
    (
        (index as f32 + 0.5) / count as f32,
        index.reverse_bits() as f32 * 2.328_306_4e-10,
    )
}

/// The light a matte surface facing `normal` gets.
pub(crate) fn matte(radiance: &dyn Fn(Vec3) -> Vec3, normal: Vec3) -> Vec3 {
    const PICKS: u32 = 64;
    let (side, other) = normal.any_orthonormal_pair();
    let mut sum = Vec3::ZERO;
    for index in 0..PICKS {
        let (a, b) = spread(index, PICKS);
        let (sin, cos) = (a * std::f32::consts::TAU).sin_cos();
        let out = b.sqrt();
        let ray = side * (out * cos) + other * (out * sin) + normal * (1.0 - b).sqrt();
        sum += radiance(ray);
    }
    sum / PICKS as f32
}

/// The light a surface of a roughness mirrors towards `normal`.
pub(crate) fn mirrored(radiance: &dyn Fn(Vec3) -> Vec3, normal: Vec3, roughness: f32) -> Vec3 {
    const PICKS: u32 = 48;
    if roughness <= 0.0 {
        return radiance(normal);
    }
    let alpha = roughness * roughness;
    let (side, other) = normal.any_orthonormal_pair();
    let (mut sum, mut weight) = (Vec3::ZERO, 0.0);
    for index in 0..PICKS {
        let (a, b) = spread(index, PICKS);
        let (sin, cos) = (a * std::f32::consts::TAU).sin_cos();
        let up = ((1.0 - b) / (1.0 + (alpha * alpha - 1.0) * b)).sqrt();
        let out = (1.0 - up * up).max(0.0).sqrt();
        let half = side * (out * cos) + other * (out * sin) + normal * up;
        let ray = half * (2.0 * normal.dot(half)) - normal;
        let facing = normal.dot(ray);
        if facing > 0.0 {
            sum += radiance(ray) * facing;
            weight += facing;
        }
    }
    if weight > 0.0 { sum / weight } else { sum }
}

/// How many steps a cube of a side has down to one texel.
pub(crate) fn levels(side: u32) -> u32 {
    side.ilog2() + 1
}

/// One cube, face after face and in each its steps from the largest.
pub(crate) fn cube(side: u32, steps: u32, texel: impl Fn(Vec3, u32) -> Vec3) -> Vec<Vec3> {
    let mut texels = Vec::new();
    for face in 0..6 {
        for step in 0..steps {
            let size = (side >> step).max(1);
            for y in 0..size {
                for x in 0..size {
                    let u = (x as f32 + 0.5) / size as f32;
                    let v = (y as f32 + 0.5) / size as f32;
                    texels.push(texel(direction(face, u, v), step));
                }
            }
        }
    }
    texels
}

/// The matte cube and the mirrored one with all its steps, of the light
/// that comes from a direction. `radiance` is also told how rough the
/// surface is it is asked for, to answer from something blurred.
///
/// `stretch` is for a cube that is read as a box of other sides: a texel
/// then holds the light around where it lies on that box.
pub(crate) fn filtered(
    diffuse: u32,
    specular: u32,
    stretch: Vec3,
    radiance: &dyn Fn(Vec3, f32) -> Vec3,
) -> (Vec<Vec3>, Vec<Vec3>) {
    let towards = |ray: Vec3| (ray * stretch).normalize_or(ray);
    let matte_light = cube(diffuse, 1, |ray, _| {
        matte(&|ray| radiance(ray, 1.0), towards(ray))
    });
    let steps = levels(specular);
    let mirrored_light = cube(specular, steps, |ray, step| {
        let roughness = step as f32 / (steps - 1).max(1) as f32;
        mirrored(&|ray| radiance(ray, roughness), towards(ray), roughness)
    });
    (matte_light, mirrored_light)
}

/// A number as the 16 bits a texture holds it in, nothing below zero.
pub(crate) fn half(value: f32) -> u16 {
    if value.is_nan() || value <= 0.0 {
        return 0;
    }
    let bits = value.min(65000.0).to_bits();
    let exponent = ((bits >> 23) & 0xff) as i32 - 112;
    let mantissa = bits & 0x7f_ffff;
    if exponent <= 0 {
        if exponent < -10 {
            return 0;
        }
        return ((((mantissa | 0x80_0000) >> (1 - exponent)) + 0x1000) >> 13) as u16;
    }
    (((exponent as u32) << 10) + ((mantissa + 0x1000) >> 13)) as u16
}

/// The number 16 bits of a texture stand for, what is not a number is zero.
pub(crate) fn unhalf(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = ((bits >> 10) & 0x1f) as i32;
    let mantissa = (bits & 0x3ff) as f32;
    let value = match exponent {
        0 => mantissa * 2.0_f32.powi(-24),
        31 if mantissa == 0.0 => f32::MAX,
        31 => return 0.0,
        _ => (1.0 + mantissa / 1024.0) * 2.0_f32.powi(exponent - 15),
    };
    sign * value
}

/// A cube of [`cube`] as the image bevy lights with.
pub(crate) fn image(side: u32, steps: u32, texels: &[Vec3]) -> Image {
    let mut data = Vec::with_capacity(texels.len() * 8);
    for texel in texels {
        for value in [texel.x, texel.y, texel.z, 1.0] {
            data.extend_from_slice(&half(value).to_le_bytes());
        }
    }
    let mut image = Image {
        data: Some(data),
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        ..default()
    };
    image.texture_descriptor.size = Extent3d {
        width: side,
        height: side,
        depth_or_array_layers: 6,
    };
    image.texture_descriptor.dimension = TextureDimension::D2;
    image.texture_descriptor.format = TextureFormat::Rgba16Float;
    image.texture_descriptor.mip_level_count = steps;
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mipmap_filter: ImageFilterMode::Linear,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_become_halves_and_back() {
        assert_eq!(half(0.0), 0);
        assert_eq!(half(-3.0), 0);
        assert_eq!(half(f32::NAN), 0);
        assert_eq!(half(1.0), 0x3c00);
        assert_eq!(half(0.5), 0x3800);
        assert_eq!(half(2.0), 0x4000);
        assert_eq!(half(65504.0), half(65000.0));
        // below the smallest whole step there are still parts of one
        assert_eq!(half(2.0_f32.powi(-15)), 0x0200);

        for value in [0.0, 1.0, 0.5, 2.0, 0.1, 37.25, 2.0_f32.powi(-15), 60000.0] {
            let back = unhalf(half(value));
            assert!(
                (back - value).abs() <= value * 0.001,
                "{value} came back as {back}"
            );
        }
        assert_eq!(unhalf(0xbc00), -1.0);
        assert_eq!(unhalf(0x7c00), f32::MAX);
        assert_eq!(unhalf(0x7e00), 0.0);
    }

    #[test]
    fn the_faces_look_where_bevy_reads_them() {
        let middle = |face| direction(face, 0.5, 0.5);
        assert_eq!(middle(0), Vec3::X);
        assert_eq!(middle(1), Vec3::NEG_X);
        assert_eq!(middle(2), Vec3::Y);
        assert_eq!(middle(3), Vec3::NEG_Y);
        // the cube is mirrored along z
        assert_eq!(middle(4), Vec3::NEG_Z);
        assert_eq!(middle(5), Vec3::Z);
        // the first row of a side face is its top
        assert!(direction(0, 0.5, 0.1).y > 0.0);
    }

    #[test]
    fn light_of_one_color_stays_that_color() {
        let color = Vec3::new(0.2, 0.5, 0.9);
        let (matte_light, mirrored_light) = filtered(4, 8, Vec3::ONE, &|_, _| color);
        assert_eq!(matte_light.len(), 6 * 16);
        assert_eq!(mirrored_light.len(), 6 * (64 + 16 + 4 + 1));
        for texel in matte_light.iter().chain(&mirrored_light) {
            assert!((*texel - color).length() < 1e-4, "{texel}");
        }
    }
}
