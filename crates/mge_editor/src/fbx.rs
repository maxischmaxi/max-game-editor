//! Reads FBX and OBJ files with ufbx: nodes, skinned meshes, materials and animations.

use std::{collections::HashMap, path::Path};

use bevy::math::{Mat4, Quat, Vec3};
use mge_format::{
    AnimClipDef, BoneTrackDef, Interp, RotChannel, ScalarCurve, ScalarKey, Vec3Channel,
};

use crate::{
    glb_write::{Image, Imported, Material, Mesh, Node, Part, Skin, Target, mime_of},
    project::Result,
};

/// Difference up to which a key counts as the rest pose.
const SAME: f32 = 1e-5;
/// Targets a mesh may have, what bevy can weigh.
const MAX_TARGETS: usize = 256;

fn vec3(value: &ufbx::Vec3) -> Vec3 {
    Vec3::new(value.x as f32, value.y as f32, value.z as f32)
}

fn quat(value: &ufbx::Quat) -> Quat {
    Quat::from_xyzw(
        value.x as f32,
        value.y as f32,
        value.z as f32,
        value.w as f32,
    )
    .normalize()
}

fn mat4(m: &ufbx::Matrix) -> Mat4 {
    Mat4::from_cols_array(&[
        m.m00 as f32,
        m.m10 as f32,
        m.m20 as f32,
        0.0,
        m.m01 as f32,
        m.m11 as f32,
        m.m21 as f32,
        0.0,
        m.m02 as f32,
        m.m12 as f32,
        m.m22 as f32,
        0.0,
        m.m03 as f32,
        m.m13 as f32,
        m.m23 as f32,
        1.0,
    ])
}

/// Reads a file ufbx understands, in meters, right handed and with y up.
pub fn read(path: &Path) -> Result<Imported> {
    let opts = ufbx::LoadOpts {
        target_axes: ufbx::CoordinateAxes::right_handed_y_up(),
        target_unit_meters: 1.0,
        // keeps bones free of a scale of 0.01, clips then move them in meters
        space_conversion: ufbx::SpaceConversion::ModifyGeometry,
        geometry_transform_handling: ufbx::GeometryTransformHandling::HelperNodes,
        inherit_mode_handling: ufbx::InheritModeHandling::Compensate,
        pivot_handling: ufbx::PivotHandling::AdjustToPivot,
        generate_missing_normals: true,
        clean_skin_weights: true,
        ..Default::default()
    };
    let file = path.to_str().ok_or("the path is not valid unicode")?;
    let scene = ufbx::load_file(file, opts)
        .map_err(|error| format!("{} {}", &*error.description, error.info()))?;
    let folder = path.parent().unwrap_or(Path::new(""));
    let mut model = Imported::default();

    // textures that could be read, by their id
    let mut images: HashMap<u32, usize> = HashMap::new();
    for texture in &scene.textures {
        let Some(bytes) = picture(texture, folder) else {
            continue;
        };
        let Some(mime) = mime_of(&bytes) else {
            continue;
        };
        images.insert(texture.element.typed_id, model.images.len());
        model.images.push(Image {
            name: texture.element.name.to_string(),
            mime,
            bytes,
        });
    }
    let image = |map: &ufbx::MaterialMap| {
        let texture = map.texture.as_ref().filter(|_| map.texture_enabled)?;
        images.get(&texture.element.typed_id).copied()
    };

    let mut materials: HashMap<u32, usize> = HashMap::new();
    for material in &scene.materials {
        let base_texture = image(&material.pbr.base_color);
        let color = &material.pbr.base_color;
        // a texture is shown as it is, files often tint it grey
        let base_color = if base_texture.is_none() && color.has_value {
            let value = &color.value_vec4;
            [value.x as f32, value.y as f32, value.z as f32, 1.0]
        } else {
            [1.0; 4]
        };
        let roughness = &material.pbr.roughness;
        materials.insert(material.element.typed_id, model.materials.len());
        model.materials.push(Material {
            name: material.element.name.to_string(),
            base_color,
            base_texture,
            normal_texture: image(&material.pbr.normal_map),
            metallic: 0.0,
            roughness: if roughness.has_value {
                (roughness.value_vec4.x as f32).clamp(0.05, 1.0)
            } else {
                0.8
            },
        });
    }

    // nodes by their id, the root only holds the others
    let mut nodes: HashMap<u32, usize> = HashMap::new();
    for node in &scene.nodes {
        if node.is_root {
            continue;
        }
        nodes.insert(node.element.typed_id, nodes.len());
    }
    let mut meshes: HashMap<u32, (usize, Option<usize>)> = HashMap::new();
    for node in &scene.nodes {
        let Some(index) = nodes.get(&node.element.typed_id).copied() else {
            continue;
        };
        let name = match &*node.element.name {
            // what bevy calls a node without a name
            "" => format!("GltfNode{index}"),
            name => name.to_owned(),
        };
        let mut mesh = None;
        let mut skin = None;
        if let Some(source) = &node.mesh {
            let id = source.element.typed_id;
            let known = meshes.get(&id).copied();
            let (mesh_index, skin_index) = known.unwrap_or_else(|| {
                let (mut made, bound) = convert(source, &materials, &nodes);
                if made.name.is_empty() {
                    made.name.clone_from(&name);
                }
                model.meshes.push(made);
                let skin_index = bound.map(|bound| {
                    model.skins.push(bound);
                    model.skins.len() - 1
                });
                (model.meshes.len() - 1, skin_index)
            });
            meshes.insert(id, (mesh_index, skin_index));
            mesh = Some(mesh_index);
            skin = skin_index;
        }
        let local = &node.local_transform;
        model.nodes.push(Node {
            name,
            parent: node
                .parent
                .as_ref()
                .and_then(|parent| nodes.get(&parent.element.typed_id).copied()),
            translation: vec3(&local.translation),
            rotation: quat(&local.rotation),
            scale: vec3(&local.scale),
            mesh,
            skin,
        });
    }

    let single = scene.anim_stacks.len() == 1;
    let file_name = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    for (index, stack) in scene.anim_stacks.iter().enumerate() {
        let opts = ufbx::BakeOpts {
            trim_start_time: true,
            key_reduction_enabled: true,
            key_reduction_rotation: true,
            ..Default::default()
        };
        let baked = ufbx::bake_anim(&scene, &stack.anim, opts)
            .map_err(|error| format!("{} {}", &*error.description, error.info()))?;
        let mut clip = AnimClipDef::new((baked.playback_duration as f32).max(0.0));
        let rate = scene.settings.frames_per_second as f32;
        if rate > 0.0 {
            clip.frame_rate = rate;
        }
        for node in &baked.nodes {
            let Some(target) = nodes.get(&node.typed_id).map(|index| &model.nodes[*index]) else {
                continue;
            };
            let translation: Vec<(f32, Vec3)> = node
                .translation_keys
                .iter()
                .map(|key| (key.time as f32, vec3(&key.value)))
                .collect();
            let scale: Vec<(f32, Vec3)> = node
                .scale_keys
                .iter()
                .map(|key| (key.time as f32, vec3(&key.value)))
                .collect();
            let rotation: Vec<(f32, Quat)> = node
                .rotation_keys
                .iter()
                .map(|key| (key.time as f32, quat(&key.value)))
                .collect();
            let track = BoneTrackDef {
                bone: target.name.clone(),
                translation: positions(translation, target.translation),
                rotation: rotations(rotation, target.rotation),
                scale: positions(scale, target.scale),
            };
            if !track.is_rest() {
                clip.tracks.push(track);
            }
        }
        // the shapes of meshes, a weight per frame
        let frames = (clip.duration * clip.frame_rate).ceil().max(1.0) as usize;
        let step = clip.duration / frames as f32;
        for node in &scene.nodes {
            let known = nodes.get(&node.element.typed_id);
            let (Some(at), Some(mesh)) = (known, &node.mesh) else {
                continue;
            };
            for channel in channels(mesh) {
                let values: Vec<f32> = (0..=frames)
                    .map(|frame| {
                        let time = stack.time_begin + (frame as f32 * step) as f64;
                        ufbx::evaluate_blend_weight(&stack.anim, channel, time) as f32
                    })
                    .collect();
                // a shape that stays as the model has it needs no track
                let rest = channel.weight as f32;
                if values.iter().all(|value| (value - rest).abs() < SAME) {
                    continue;
                }
                let name = &model.nodes[*at].name;
                clip.morph_mut(name, &channel.element.name).weight = weights(&values, step);
            }
        }
        // a take that moves nothing, like the pose a character is bound in
        if clip.tracks.is_empty() && clip.morphs.is_empty() {
            continue;
        }
        let name = match &*stack.element.name {
            // downloads name their one take after the site, not the motion
            _ if single && !file_name.is_empty() => file_name.clone(),
            "" => format!("clip{index}"),
            // blender puts the armature in front, "Armature|Walk"
            name => name.rsplit('|').next().unwrap_or(name).to_owned(),
        };
        model.clips.push((name, clip));
    }
    Ok(model)
}

/// Keys of a channel, or none when they only repeat the rest pose.
pub fn positions(mut keys: Vec<(f32, Vec3)>, rest: Vec3) -> Vec3Channel {
    if keys.iter().all(|(_, value)| value.abs_diff_eq(rest, SAME)) {
        return Vec3Channel::Rest;
    }
    if let Some(first) = keys.first().copied()
        && keys
            .iter()
            .all(|(_, value)| value.abs_diff_eq(first.1, SAME))
    {
        keys.truncate(1);
    }
    Vec3Channel::Sampled(keys)
}

pub fn rotations(mut keys: Vec<(f32, Quat)>, rest: Quat) -> RotChannel {
    // neighbours on the same side, so the short way is taken between them
    for at in 1..keys.len() {
        if keys[at - 1].1.dot(keys[at].1) < 0.0 {
            keys[at].1 = -keys[at].1;
        }
    }
    let same = |a: Quat, b: Quat| a.dot(b).abs() > 1.0 - SAME;
    if keys.iter().all(|(_, value)| same(*value, rest)) {
        return RotChannel::Rest;
    }
    if let Some(first) = keys.first().copied()
        && keys.iter().all(|(_, value)| same(*value, first.1))
    {
        keys.truncate(1);
    }
    RotChannel::Sampled(keys)
}

/// Bytes of a texture: stored in the file, or read from next to it.
fn picture(texture: &ufbx::Texture, folder: &Path) -> Option<Vec<u8>> {
    if !texture.content.is_empty() {
        return Some(texture.content.to_vec());
    }
    let named = [
        &*texture.absolute_filename,
        &*texture.relative_filename,
        &*texture.filename,
    ];
    for name in named.into_iter().filter(|name| !name.is_empty()) {
        let name = name.replace('\\', "/");
        let file = Path::new(&name);
        let last = file.file_name().map(|last| folder.join(last));
        let tries = [Some(file.to_path_buf()), Some(folder.join(file)), last];
        for path in tries.into_iter().flatten() {
            if path.is_file()
                && let Ok(bytes) = std::fs::read(&path)
            {
                return Some(bytes);
            }
        }
    }
    None
}

/// The shapes a mesh can blend into, those without a shape left out. No more than bevy takes.
fn channels(mesh: &ufbx::Mesh) -> impl Iterator<Item = &ufbx::BlendChannel> {
    mesh.blend_deformers
        .iter()
        .flat_map(|deformer| deformer.channels.iter())
        .map(|channel| &**channel)
        .filter(|channel| channel.target_shape.is_some())
        .take(MAX_TARGETS)
}

/// A weight per frame as a curve, keys on a straight line between their neighbours left out.
fn weights(values: &[f32], step: f32) -> ScalarCurve {
    let mut keys: Vec<ScalarKey> = Vec::new();
    for (frame, value) in values.iter().enumerate() {
        let last = frame + 1 == values.len();
        let flat = frame > 0
            && !last
            && ((values[frame - 1] + values[frame + 1]) * 0.5 - value).abs() < SAME;
        if !flat {
            let mut key = ScalarKey::new(frame as f32 * step, *value);
            key.interp = Interp::Linear;
            keys.push(key);
        }
    }
    ScalarCurve { keys }
}

/// Triangles of a mesh by material, and what it is bound to.
fn convert(
    mesh: &ufbx::Mesh,
    materials: &HashMap<u32, usize>,
    nodes: &HashMap<u32, usize>,
) -> (Mesh, Option<Skin>) {
    let deformer = mesh.skin_deformers.first();
    // joint of every cluster, clusters without a bone have none
    let mut cluster_joint: Vec<Option<u16>> = Vec::new();
    let mut skin = Skin {
        joints: Vec::new(),
        inverse_binds: Vec::new(),
    };
    if let Some(deformer) = deformer {
        for cluster in &deformer.clusters {
            let joint = cluster
                .bone_node
                .as_ref()
                .and_then(|bone| nodes.get(&bone.element.typed_id).copied())
                .filter(|_| skin.joints.len() < u16::MAX as usize);
            cluster_joint.push(joint.map(|_| skin.joints.len() as u16));
            if let Some(joint) = joint {
                skin.joints.push(joint);
                skin.inverse_binds.push(mat4(&cluster.geometry_to_bone));
            }
        }
    }
    let skinned = !skin.joints.is_empty();

    let has_normals = mesh.vertex_normal.exists;
    let has_uvs = mesh.vertex_uv.exists;
    let mut out = Mesh {
        name: mesh.element.name.to_string(),
        ..Default::default()
    };
    // one target per channel, the shape it is at when fully on
    let shapes: Vec<&ufbx::BlendShape> = channels(mesh)
        .filter_map(|channel| {
            out.target_names.push(channel.element.name.to_string());
            out.target_weights.push(channel.weight as f32);
            channel.target_shape.as_deref()
        })
        .collect();
    // what each shape adds, by vertex of the mesh
    let offsets: Vec<HashMap<u32, usize>> = shapes
        .iter()
        .map(|shape| {
            let vertices = shape.offset_vertices.iter().copied();
            vertices
                .enumerate()
                .map(|(at, vertex)| (vertex, at))
                .collect()
        })
        .collect();
    let mut corners: Vec<u32> = Vec::new();
    for source in &mesh.material_parts {
        let mut part = Part {
            material: mesh
                .materials
                .get(source.index as usize)
                .and_then(|material| materials.get(&material.element.typed_id).copied()),
            ..Default::default()
        };
        // corners that share position, normal and uv become one vertex
        let mut seen: HashMap<(u32, u32, u32), u32> = HashMap::new();
        part.targets.resize_with(shapes.len(), Target::default);
        for face in &source.face_indices {
            let Some(face) = mesh.faces.get(*face as usize).copied() else {
                continue;
            };
            let triangles = ufbx::triangulate_face_vec(&mut corners, mesh, face) as usize;
            for corner in corners.iter().take(triangles * 3) {
                let corner = *corner as usize;
                let Some(vertex) = mesh.vertex_indices.get(corner).copied() else {
                    continue;
                };
                let normal = mesh.vertex_normal.indices.get(corner).copied();
                let uv = mesh.vertex_uv.indices.get(corner).copied();
                let key = (
                    vertex,
                    normal.filter(|_| has_normals).unwrap_or(u32::MAX),
                    uv.filter(|_| has_uvs).unwrap_or(u32::MAX),
                );
                if let Some(index) = seen.get(&key) {
                    part.indices.push(*index);
                    continue;
                }
                let Some(position) = mesh.vertices.get(vertex as usize) else {
                    continue;
                };
                let index = part.positions.len() as u32;
                part.positions.push(vec3(position).to_array());
                if has_normals {
                    let value = normal.and_then(|at| mesh.vertex_normal.values.get(at as usize));
                    let value = value.map_or(Vec3::Y, vec3).normalize_or(Vec3::Y);
                    part.normals.push(value.to_array());
                }
                if has_uvs {
                    let value = uv.and_then(|at| mesh.vertex_uv.values.get(at as usize));
                    // glTF counts v from the top
                    part.uvs
                        .push(value.map_or([0.0; 2], |uv| [uv.x as f32, 1.0 - uv.y as f32]));
                }
                if skinned && let Some(deformer) = deformer {
                    let (joints, weights) = influences(deformer, vertex, &cluster_joint);
                    part.joints.push(joints);
                    part.weights.push(weights);
                }
                for ((shape, offsets), target) in shapes.iter().zip(&offsets).zip(&mut part.targets)
                {
                    let at = offsets.get(&vertex).copied();
                    let moved = at.and_then(|at| shape.position_offsets.get(at));
                    target
                        .positions
                        .push(moved.map_or([0.0; 3], |by| vec3(by).to_array()));
                    if has_normals && shape.normal_offsets.len() == shape.position_offsets.len() {
                        let turned = at.and_then(|at| shape.normal_offsets.get(at));
                        target
                            .normals
                            .push(turned.map_or([0.0; 3], |by| vec3(by).to_array()));
                    }
                }
                seen.insert(key, index);
                part.indices.push(index);
            }
        }
        // a triangle that lost a corner is dropped whole
        part.indices.truncate(part.indices.len() / 3 * 3);
        out.parts.push(part);
    }
    (out, skinned.then_some(skin))
}

/// The four strongest joints of a vertex, their weights adding up to one.
fn influences(
    deformer: &ufbx::SkinDeformer,
    vertex: u32,
    cluster_joint: &[Option<u16>],
) -> ([u16; 4], [f32; 4]) {
    let mut found: Vec<(u16, f32)> = Vec::new();
    if let Some(entry) = deformer.vertices.get(vertex as usize) {
        let begin = entry.weight_begin as usize;
        let end = begin + entry.num_weights as usize;
        for weight in deformer.weights.get(begin..end).unwrap_or_default() {
            let joint = cluster_joint.get(weight.cluster_index as usize).copied();
            if let Some(joint) = joint.flatten()
                && weight.weight > 0.0
            {
                found.push((joint, weight.weight as f32));
            }
        }
    }
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found.truncate(4);
    let total: f32 = found.iter().map(|(_, weight)| weight).sum();
    if total <= 0.0 {
        // an unbound vertex follows the first joint instead of collapsing
        return ([0; 4], [1.0, 0.0, 0.0, 0.0]);
    }
    let mut joints = [0; 4];
    let mut weights = [0.0; 4];
    for (slot, (joint, weight)) in found.into_iter().enumerate() {
        joints[slot] = joint;
        weights[slot] = weight / total;
    }
    (joints, weights)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glb_write;

    #[test]
    fn an_obj_file_becomes_a_model() {
        let dir = std::env::temp_dir().join("mge_fbx_obj");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("quad.obj");
        let text = "o quad\nv 0 0 0\nv 1 0 0\nv 1 2 0\nv 0 2 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
                    vn 0 0 1\nf 1/1/1 2/2/1 3/3/1 4/4/1\n";
        std::fs::write(&file, text).unwrap();

        let model = read(&file).unwrap();
        assert!(model.has_geometry());
        assert!(model.clips.is_empty());
        let part = &model.meshes[0].parts[0];
        // the quad is split in two, its corners are shared
        assert_eq!(part.positions.len(), 4);
        assert_eq!(part.indices.len(), 6);
        assert_eq!(part.normals.len(), 4);
        // v counts from the top
        assert_eq!(part.uvs[0], [0.0, 1.0]);

        let (document, _, _) = gltf::import_slice(glb_write::write(&model)).unwrap();
        let bounds = document
            .meshes()
            .next()
            .unwrap()
            .primitives()
            .next()
            .unwrap()
            .bounding_box();
        assert_eq!(bounds.max, [1.0, 2.0, 0.0]);
    }

    /// A cube out of blender: "smile" goes 0, 1, 0.5 within a second, "frown" stays at 0.25.
    #[test]
    fn blend_shapes_of_a_file_become_targets_and_curves() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/face.fbx");
        let model = read(&file).unwrap();
        let mesh = &model.meshes[0];
        assert_eq!(mesh.target_names, ["smile", "frown"]);
        assert_eq!(mesh.target_weights, [0.0, 0.25]);
        for part in &mesh.parts {
            assert_eq!(part.targets.len(), 2);
            assert_eq!(part.targets[0].positions.len(), part.positions.len());
        }

        let (_, clip) = &model.clips[0];
        // the shape that stands still has no track
        assert_eq!(clip.morphs.len(), 1);
        let smile = clip.morph("Face", "smile").unwrap();
        let at = |time| mge_anim::eval(&smile.weight, time).unwrap();
        assert!(at(0.0).abs() < 1e-3);
        assert!((at(0.5) - 1.0).abs() < 1e-3, "{}", at(0.5));
        assert!((at(1.0) - 0.5).abs() < 1e-3, "{}", at(1.0));
    }

    /// Prints what a file of your own becomes, to look at by hand.
    ///
    /// `MGE_FBX=/path/to.fbx cargo test -p mge_editor fbx::tests::look -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn look_at_a_file() {
        let file = std::env::var("MGE_FBX").expect("MGE_FBX names the file");
        let model = read(Path::new(&file)).unwrap();
        let world = |mut node: usize| {
            let mut matrix = Mat4::IDENTITY;
            loop {
                let at = &model.nodes[node];
                matrix =
                    Mat4::from_scale_rotation_translation(at.scale, at.rotation, at.translation)
                        * matrix;
                match at.parent {
                    Some(parent) => node = parent,
                    None => return matrix,
                }
            }
        };
        println!(
            "{} nodes, {} meshes, {} skins, {} materials, {} images",
            model.nodes.len(),
            model.meshes.len(),
            model.skins.len(),
            model.materials.len(),
            model.images.len()
        );
        for (index, node) in model.nodes.iter().enumerate().take(8) {
            println!(
                "  node {index} {:?} parent {:?} t {:.3} s {:.3} mesh {:?} skin {:?}",
                node.name, node.parent, node.translation, node.scale, node.mesh, node.skin
            );
        }
        for mesh in &model.meshes {
            if !mesh.target_names.is_empty() {
                println!(
                    "  mesh {:?} blends into {:?}, at rest {:?}",
                    mesh.name, mesh.target_names, mesh.target_weights
                );
            }
        }
        for (name, clip) in &model.clips {
            println!(
                "  clip {name:?} {:.2}s, {} tracks, {} shapes",
                clip.duration,
                clip.tracks.len(),
                clip.morphs.len()
            );
        }
        let odd = model
            .nodes
            .iter()
            .filter(|node| !node.scale.abs_diff_eq(Vec3::ONE, 1e-3))
            .count();
        println!("  {odd} nodes with a scale that is not one");
        for (index, node) in model.nodes.iter().enumerate() {
            let (Some(mesh), Some(skin)) = (node.mesh, node.skin) else {
                continue;
            };
            let skin = &model.skins[skin];
            let joints: Vec<Mat4> = skin
                .joints
                .iter()
                .zip(&skin.inverse_binds)
                .map(|(joint, inverse)| world(*joint) * *inverse)
                .collect();
            let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
            let (mut bind_low, mut bind_high) = (Vec3::MAX, Vec3::MIN);
            let mut worst = 0.0f32;
            let mut count = 0;
            for part in &model.meshes[mesh].parts {
                for (at, position) in part.positions.iter().enumerate() {
                    let position = Vec3::from_array(*position);
                    let mut skinned = Vec3::ZERO;
                    for slot in 0..4 {
                        let joint = joints[part.joints[at][slot] as usize];
                        skinned += joint.transform_point3(position) * part.weights[at][slot];
                    }
                    low = low.min(skinned);
                    high = high.max(skinned);
                    bind_low = bind_low.min(position);
                    bind_high = bind_high.max(position);
                    worst = worst.max(skinned.distance(position));
                    count += 1;
                }
            }
            println!(
                "  mesh node {index}: {count} vertices, {} joints, stored {bind_low:.3}..{bind_high:.3}, \
                 skinned at rest {low:.3}..{high:.3}, rest moves a vertex by up to {worst:.4}",
                skin.joints.len()
            );
        }
        for (name, clip) in &model.clips {
            let keys: usize = clip
                .tracks
                .iter()
                .map(|track| mge_anim::key_times(track).len())
                .sum();
            println!(
                "  clip {name:?}: {:.3}s at {} fps, {} tracks, {keys} keys",
                clip.duration,
                clip.frame_rate,
                clip.tracks.len()
            );
            for track in clip.tracks.iter().take(3) {
                if let Vec3Channel::Sampled(keys) = &track.translation {
                    let low = keys.iter().fold(Vec3::MAX, |low, key| low.min(key.1));
                    let high = keys.iter().fold(Vec3::MIN, |high, key| high.max(key.1));
                    println!("    {} moves within {low:.3}..{high:.3}", track.bone);
                }
            }
        }
        let bytes = glb_write::write(&model);
        let (document, _, _) = gltf::import_slice(&bytes).unwrap();
        println!(
            "  glb of {} bytes reads back with {} nodes and {} skins",
            bytes.len(),
            document.nodes().len(),
            document.skins().len()
        );
    }

    #[test]
    fn a_file_that_is_no_model_is_an_error() {
        let dir = std::env::temp_dir().join("mge_fbx_broken");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("broken.fbx");
        std::fs::write(&file, b"not a model").unwrap();
        assert!(read(&file).is_err());
    }
}
