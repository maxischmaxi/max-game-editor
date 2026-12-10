//! Impostors: a model drawn as a few flat cards with pictures of it.
//!
//! The cards stand upright and cross each other in the middle of the model.
//! The pictures of all cards sit side by side in one texture.

use bevy_math::Vec3;
use mge_format::SourceStamp;

/// Cards an impostor can be made of.
pub const MAX_CARDS: u32 = 4;

/// How one card looks at the model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Card {
    /// Middle of the card, and of the model.
    pub center: Vec3,
    /// Direction from the model to whoever looks at the front of the card.
    pub facing: Vec3,
    /// Direction to the right edge, seen from the front.
    pub right: Vec3,
    /// Direction to the top edge.
    pub up: Vec3,
    pub half_width: f32,
    pub half_height: f32,
}

/// The cards for a model inside the box from `min` to `max`: `count` upright
/// ones and with `top` one that lies flat, for whoever looks down on the model.
pub fn cards(min: Vec3, max: Vec3, count: u32, top: bool) -> Vec<Card> {
    let count = count.clamp(1, MAX_CARDS);
    let center = (min + max) * 0.5;
    let half = ((max - min) * 0.5).max(Vec3::splat(1e-4));
    let flat = top.then_some(Card {
        center,
        facing: Vec3::Y,
        right: Vec3::X,
        up: Vec3::NEG_Z,
        half_width: half.x,
        half_height: half.z,
    });
    (0..count)
        .map(|index| {
            let angle = std::f32::consts::PI * index as f32 / count as f32;
            let (sin, cos) = angle.sin_cos();
            let right = Vec3::new(cos, 0.0, -sin);
            Card {
                center,
                facing: Vec3::new(sin, 0.0, cos),
                right,
                up: Vec3::Y,
                // the box seen from the side of the card
                half_width: right.x.abs() * half.x + right.z.abs() * half.z,
                half_height: half.y,
            }
        })
        .chain(flat)
        .collect()
}

/// Spreads the colors of the picture into the empty pixels around it, so the
/// cut out edges do not show the background when the texture is filtered.
///
/// `pixels` are rgba, row after row.
pub fn bleed(pixels: &mut [u8], width: usize, height: usize, steps: usize) {
    if pixels.len() != width * height * 4 {
        return;
    }
    let mut filled: Vec<bool> = pixels.chunks_exact(4).map(|pixel| pixel[3] > 0).collect();
    for _ in 0..steps {
        let before = filled.clone();
        let mut changed = false;
        for y in 0..height {
            for x in 0..width {
                let at = x + y * width;
                if before[at] {
                    continue;
                }
                let mut sum = [0u32; 3];
                let mut count = 0;
                let around = [
                    (x.wrapping_sub(1), y),
                    (x + 1, y),
                    (x, y.wrapping_sub(1)),
                    (x, y + 1),
                ];
                for (nx, ny) in around {
                    if nx < width && ny < height && before[nx + ny * width] {
                        let from = (nx + ny * width) * 4;
                        for (sum, value) in sum.iter_mut().zip(&pixels[from..from + 3]) {
                            *sum += *value as u32;
                        }
                        count += 1;
                    }
                }
                if count > 0 {
                    for (channel, sum) in sum.iter().enumerate() {
                        pixels[at * 4 + channel] = sum.checked_div(count).unwrap_or(0) as u8;
                    }
                    filled[at] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// How an impostor was baked, kept in its file to tell when it is out of date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Recipe {
    pub cards: u32,
    /// Pixels along one side of the picture of a card.
    pub size: u32,
    pub normals: bool,
    /// Whether there is a card that lies flat.
    pub top: bool,
    /// What it was baked from.
    pub stamp: SourceStamp,
}

/// Counts the changes to what the pictures of an impostor hold. 2: colours
/// as they are instead of darkened, no background behind later cards.
pub const VERSION: u32 = 2;

/// The recipe inside a file made by [`glb`].
pub fn recipe(glb: &[u8]) -> Option<Recipe> {
    let length = u32::from_le_bytes(glb.get(12..16)?.try_into().ok()?) as usize;
    let json = std::str::from_utf8(glb.get(20..20 + length)?).ok()?;
    let start = json.find(r#""mge_impostor":{"#)?;
    let body = &json[start..];
    let body = &body[..body.find('}')?];
    let value = |key: &str| {
        let rest = &body[body.find(&format!(r#""{key}":"#))? + key.len() + 3..];
        let end = rest.find([',', '}']).unwrap_or(rest.len());
        Some(rest[..end].trim_matches('"'))
    };
    // pictures of an older bake are not what this one draws: such a file
    // looks as if its source had changed and is baked again
    let current = value("v").and_then(|version| version.parse().ok()) == Some(VERSION);
    Some(Recipe {
        cards: value("cards")?.parse().ok()?,
        size: value("size")?.parse().ok()?,
        normals: value("normals")? == "true",
        // files baked before there was one
        top: value("top") == Some("true"),
        stamp: match current {
            true => SourceStamp {
                len: value("len")?.parse().ok()?,
                hash: value("hash")?.parse().ok()?,
            },
            false => SourceStamp::default(),
        },
    })
}

/// Turns pictures of world space normals into the normal map of the cards.
///
/// `pixels` are rgba with one square picture of `size` pixels per card side by
/// side, alpha tells where the model is.
pub fn normal_map(pixels: &mut [u8], size: usize, cards: &[Card], steps: usize) {
    let width = size * cards.len();
    if size == 0 || pixels.len() != width * size * 4 {
        return;
    }
    let mut cell = vec![0u8; size * size * 4];
    for (index, card) in cards.iter().enumerate() {
        for row in 0..size {
            let from = (row * width + index * size) * 4;
            cell[row * size * 4..(row + 1) * size * 4]
                .copy_from_slice(&pixels[from..from + size * 4]);
        }
        for pixel in cell.chunks_exact_mut(4).filter(|pixel| pixel[3] > 0) {
            let world =
                Vec3::new(pixel[0] as f32, pixel[1] as f32, pixel[2] as f32) / 127.5 - Vec3::ONE;
            // seen from the front nothing points away
            let normal = Vec3::new(
                world.dot(card.right),
                world.dot(card.up),
                world.dot(card.facing).max(0.05),
            )
            .normalize_or(Vec3::Z);
            for (channel, value) in normal.to_array().into_iter().enumerate() {
                pixel[channel] = ((value * 0.5 + 0.5) * 255.0).round() as u8;
            }
        }
        bleed(&mut cell, size, size, steps);
        for pixel in cell.chunks_exact_mut(4) {
            // what stayed empty points straight at the viewer
            if pixel[..3] == [0, 0, 0] {
                pixel[..3].copy_from_slice(&[128, 128, 255]);
            }
            pixel[3] = 255;
        }
        for row in 0..size {
            let to = (row * width + index * size) * 4;
            pixels[to..to + size * 4].copy_from_slice(&cell[row * size * 4..(row + 1) * size * 4]);
        }
    }
}

/// A binary gltf model of the cards, `png` is the texture with one picture per
/// card and `normal_png` the normal map made by [`normal_map`].
pub fn glb(cards: &[Card], png: &[u8], normal_png: Option<&[u8]>, recipe: &Recipe) -> Vec<u8> {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut tangents: Vec<[f32; 4]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u16> = Vec::new();
    let count = cards.len().max(1) as f32;
    for (index, card) in cards.iter().enumerate() {
        let side = card.right * card.half_width;
        let up = card.up * card.half_height;
        let corners = [
            card.center - side - up,
            card.center + side - up,
            card.center + side + up,
            card.center - side + up,
        ];
        let (left, right) = (index as f32 / count, (index + 1) as f32 / count);
        let corner_uvs = [[left, 1.0], [right, 1.0], [right, 0.0], [left, 0.0]];
        // one side for each direction
        for (facing, order, hand) in [
            (card.facing, [0, 1, 2, 0, 2, 3], 1.0),
            (-card.facing, [0, 2, 1, 0, 3, 2], -1.0),
        ] {
            let first = positions.len() as u16;
            let normal = match normal_png {
                Some(_) => facing,
                // without a normal map both are lit from above like the model
                None => (facing * 0.5 + Vec3::Y).normalize(),
            };
            let [x, y, z] = card.right.to_array();
            positions.extend(corners.map(|corner| corner.to_array()));
            normals.extend([normal.to_array(); 4]);
            tangents.extend([[x, y, z, hand]; 4]);
            uvs.extend(corner_uvs);
            indices.extend(order.map(|corner| first + corner));
        }
    }

    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for position in &positions {
        for axis in 0..3 {
            low[axis] = low[axis].min(position[axis]);
            high[axis] = high[axis].max(position[axis]);
        }
    }
    if positions.is_empty() {
        (low, high) = ([0.0; 3], [0.0; 3]);
    }

    let mut bin: Vec<u8> = Vec::new();
    let mut views: Vec<String> = Vec::new();
    let mut view = |bin: &mut Vec<u8>, bytes: &[u8], target: Option<u32>| {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let target = target.map_or(String::new(), |target| format!(r#","target":{target}"#));
        views.push(format!(
            r#"{{"buffer":0,"byteOffset":{},"byteLength":{}{target}}}"#,
            bin.len(),
            bytes.len()
        ));
        bin.extend_from_slice(bytes);
    };
    let floats = |values: &mut dyn Iterator<Item = f32>| -> Vec<u8> {
        values.flat_map(f32::to_le_bytes).collect()
    };
    view(
        &mut bin,
        &floats(&mut positions.iter().flatten().copied()),
        Some(34962),
    );
    view(
        &mut bin,
        &floats(&mut normals.iter().flatten().copied()),
        Some(34962),
    );
    view(
        &mut bin,
        &floats(&mut uvs.iter().flatten().copied()),
        Some(34962),
    );
    view(
        &mut bin,
        &floats(&mut tangents.iter().flatten().copied()),
        Some(34962),
    );
    let index_bytes: Vec<u8> = indices
        .iter()
        .flat_map(|index| index.to_le_bytes())
        .collect();
    view(&mut bin, &index_bytes, Some(34963));
    view(&mut bin, png, None);
    if let Some(normal_png) = normal_png {
        view(&mut bin, normal_png, None);
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }

    let vertices = positions.len();
    let (normal_texture, normal_image) = match normal_png {
        Some(_) => (
            r#""normalTexture":{"index":1},"#,
            r#",{"bufferView":6,"mimeType":"image/png"}"#,
        ),
        None => ("", ""),
    };
    let normal_source = match normal_png {
        Some(_) => r#",{"source":1,"sampler":0}"#,
        None => "",
    };
    let mut json = format!(
        concat!(
            r#"{{"asset":{{"version":"2.0","generator":"mge","extras":{{"mge_impostor":"#,
            r#"{{"cards":{cards},"size":{size},"normals":{baked},"top":{top},"v":{version},"len":"{stamp_len}","hash":"{stamp_hash}"}}}}}},"scene":0,"scenes":[{{"nodes":[0]}}],"#,
            r#""extensionsUsed":["KHR_materials_specular"],"nodes":[{{"mesh":0,"name":"impostor"}}],"#,
            r#""meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2,"TANGENT":3}},"indices":4,"material":0}}]}}],"#,
            r#""materials":[{{"name":"impostor","alphaMode":"MASK","alphaCutoff":0.5,{normal_texture}"#,
            // the pictures hold all a surface gives back, the card adds no shine
            r#""extensions":{{"KHR_materials_specular":{{"specularFactor":0.0}}}},"#,
            r#""pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}},"metallicFactor":0.0,"roughnessFactor":1.0}}}}],"#,
            r#""textures":[{{"source":0,"sampler":0}}{normal_source}],"#,
            r#""samplers":[{{"magFilter":9729,"minFilter":9987,"wrapS":33071,"wrapT":33071}}],"#,
            r#""images":[{{"bufferView":5,"mimeType":"image/png"}}{normal_image}],"#,
            r#""accessors":["#,
            r#"{{"bufferView":0,"componentType":5126,"count":{v},"type":"VEC3","min":{low:?},"max":{high:?}}},"#,
            r#"{{"bufferView":1,"componentType":5126,"count":{v},"type":"VEC3"}},"#,
            r#"{{"bufferView":2,"componentType":5126,"count":{v},"type":"VEC2"}},"#,
            r#"{{"bufferView":3,"componentType":5126,"count":{v},"type":"VEC4"}},"#,
            r#"{{"bufferView":4,"componentType":5123,"count":{i},"type":"SCALAR"}}],"#,
            r#""bufferViews":[{views}],"buffers":[{{"byteLength":{len}}}]}}"#,
        ),
        v = vertices,
        cards = recipe.cards,
        size = recipe.size,
        baked = recipe.normals,
        top = recipe.top,
        version = VERSION,
        stamp_len = recipe.stamp.len,
        stamp_hash = recipe.stamp.hash,
        normal_texture = normal_texture,
        normal_source = normal_source,
        normal_image = normal_image,
        i = indices.len(),
        low = low,
        high = high,
        views = views.join(","),
        len = bin.len(),
    )
    .into_bytes();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }

    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&bin);
    glb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_cross_in_the_middle_and_cover_the_box() {
        let made = cards(
            Vec3::new(-1.0, 0.0, -2.0),
            Vec3::new(1.0, 4.0, 2.0),
            2,
            false,
        );
        assert_eq!(made.len(), 2);
        for card in &made {
            assert_eq!(card.center, Vec3::new(0.0, 2.0, 0.0));
            assert_eq!(card.half_height, 2.0);
            assert!(card.facing.dot(card.right).abs() < 1e-6);
        }
        // the first one is seen from +z and spans x
        assert!((made[0].half_width - 1.0).abs() < 1e-5);
        assert!((made[1].half_width - 2.0).abs() < 1e-5);
        assert_eq!(
            cards(Vec3::ZERO, Vec3::ONE, 99, false).len(),
            MAX_CARDS as usize
        );
    }

    #[test]
    fn colors_spread_into_empty_pixels() {
        // one red pixel in the middle of three
        let mut pixels = vec![0, 0, 0, 0, 200, 10, 10, 255, 0, 0, 0, 0];
        bleed(&mut pixels, 3, 1, 1);
        assert_eq!(pixels, [200, 10, 10, 0, 200, 10, 10, 255, 200, 10, 10, 0]);
    }

    #[test]
    fn a_transparent_border_takes_the_neighbour_colour() {
        // a blue pixel at the left end of a row of five, a green one below it
        let mut pixels = vec![0u8; 5 * 2 * 4];
        pixels[..4].copy_from_slice(&[10, 20, 200, 255]);
        pixels[20..24].copy_from_slice(&[10, 200, 20, 255]);
        bleed(&mut pixels, 5, 2, 2);
        let pixel = |x: usize, y: usize| pixels[(y * 5 + x) * 4..][..4].to_vec();
        // what is covered stays, what is not stays empty but takes the colour
        assert_eq!(pixel(0, 0), [10, 20, 200, 255]);
        assert_eq!(pixel(0, 1), [10, 200, 20, 255]);
        assert_eq!(pixel(2, 0), [10, 20, 200, 0]);
        assert_eq!(pixel(2, 1), [10, 200, 20, 0]);
        // two steps reach two pixels far
        assert_eq!(pixel(3, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(4, 1), [0, 0, 0, 0]);
    }

    #[test]
    fn cards_look_at_the_model_from_evenly_spread_sides() {
        for count in 1..=MAX_CARDS {
            let made = cards(Vec3::NEG_ONE, Vec3::ONE, count, true);
            assert_eq!(made.len(), count as usize + 1);
            for card in &made {
                // right, up and facing are the axes of the picture
                assert!(card.right.cross(card.up).distance(card.facing) < 1e-5);
                assert!((card.facing.length() - 1.0).abs() < 1e-5);
            }
            let upright = &made[..count as usize];
            assert!(upright.iter().all(|card| card.up == Vec3::Y));
            // half a turn shared by all of them: the back of a card is its front mirrored
            for pair in upright.windows(2) {
                let angle = pair[0].facing.angle_between(pair[1].facing);
                assert!((angle - std::f32::consts::PI / count as f32).abs() < 1e-4);
            }
        }
        let two = cards(Vec3::NEG_ONE, Vec3::ONE, 2, false);
        assert!(two[0].facing.distance(Vec3::Z) < 1e-5);
        assert!(two[1].facing.distance(Vec3::X) < 1e-5);
    }

    #[test]
    fn normals_survive_the_way_through_the_map() {
        // what the bake shader writes for a world space normal
        let encode = |normal: Vec3| {
            let color = (normal * 0.5 + 0.5) * 255.0;
            [
                color.x.round() as u8,
                color.y.round() as u8,
                color.z.round() as u8,
                255,
            ]
        };
        let made = cards(Vec3::NEG_ONE, Vec3::ONE, 3, true);
        for (index, card) in made.iter().enumerate() {
            // normals on the side of the card that is seen
            for lean in [Vec3::ZERO, card.right, -card.right, card.up, -card.up] {
                let world = (card.facing + lean * 0.8).normalize();
                let mut pixels = vec![0u8; made.len() * 4];
                pixels[index * 4..][..4].copy_from_slice(&encode(world));
                normal_map(&mut pixels, 1, &made, 0);
                let found = &pixels[index * 4..][..4];
                // and what a material reads out of the map of that card
                let tangent = Vec3::new(found[0] as f32, found[1] as f32, found[2] as f32) / 127.5
                    - Vec3::ONE;
                let back = card.right * tangent.x + card.up * tangent.y + card.facing * tangent.z;
                assert!(
                    back.normalize().distance(world) < 0.03,
                    "{world} became {back}"
                );
            }
        }
    }

    #[test]
    fn world_normals_become_the_normal_map_of_a_card() {
        let made = cards(Vec3::NEG_ONE, Vec3::ONE, 2, false);
        // one pixel per card: the first looks along +x, the second is empty
        let mut pixels = vec![255, 128, 128, 255, 0, 0, 0, 0];
        normal_map(&mut pixels, 1, &made, 2);
        // the first card is seen from +z, so +x is its right
        assert!(pixels[0] > 250 && pixels[2] < 140, "{pixels:?}");
        assert_eq!(pixels[3], 255);
        assert_eq!(pixels[4..], [128, 128, 255, 255]);
    }

    #[test]
    fn the_file_is_a_well_formed_glb() {
        let made = cards(Vec3::NEG_ONE, Vec3::ONE, 2, false);
        let png = [1u8, 2, 3, 4, 5];
        let baked = Recipe {
            cards: 2,
            size: 256,
            normals: true,
            top: false,
            stamp: SourceStamp {
                len: 12,
                hash: u64::MAX,
            },
        };
        let file = glb(&made, &png, Some(&[9u8, 8, 7]), &baked);
        assert_eq!(recipe(&file), Some(baked));
        assert_eq!(recipe(&file[..40]), None);
        assert_eq!(&file[..4], b"glTF");
        let total = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
        assert_eq!(total, file.len());
        let json_len = u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
        assert_eq!(&file[16..20], b"JSON");
        let json = std::str::from_utf8(&file[20..20 + json_len]).unwrap();
        // two cards with a side for each direction
        assert!(json.contains(r#""count":16"#));
        assert!(json.contains(r#""count":24"#));
        assert!(json.contains(r#""alphaMode":"MASK""#));
        assert!(json.contains(r#""normalTexture""#));
        let plain = glb(&made, &png, None, &Recipe::default());
        assert!(!String::from_utf8_lossy(&plain).contains("normalTexture"));
        assert_eq!(recipe(&plain), Some(Recipe::default()));
        let bin = 20 + json_len;
        let bin_len = u32::from_le_bytes(file[bin..bin + 4].try_into().unwrap()) as usize;
        assert_eq!(&file[bin + 4..bin + 8], b"BIN\0");
        assert_eq!(bin + 8 + bin_len, file.len());
        assert!(file.windows(png.len()).any(|window| window == png));
    }

    #[test]
    fn the_flat_card_looks_up_and_covers_the_ground_of_the_model() {
        let made = cards(
            Vec3::new(-1.0, 0.0, -2.0),
            Vec3::new(1.0, 4.0, 2.0),
            2,
            true,
        );
        assert_eq!(made.len(), 3);
        let flat = made[2];
        assert_eq!(flat.facing, Vec3::Y);
        assert_eq!((flat.half_width, flat.half_height), (1.0, 2.0));
        for card in made {
            // what the camera of the bake sees as right and up
            assert!(card.facing.cross(card.right).distance(card.up) < 1e-5);
        }
    }

    #[test]
    fn a_file_remembers_its_flat_card() {
        let made = cards(Vec3::NEG_ONE, Vec3::ONE, 1, true);
        let baked = Recipe {
            cards: 1,
            size: 4,
            top: true,
            ..Default::default()
        };
        let file = glb(&made, &[1, 2, 3], None, &baked);
        assert_eq!(recipe(&file), Some(baked));
        let key = br#""top":true,"#;
        let at = file
            .windows(key.len())
            .position(|part| part == key)
            .unwrap();
        let mut old = file.clone();
        old[at..at + key.len()].fill(b' ');
        assert!(!recipe(&old).unwrap().top);
    }
}
