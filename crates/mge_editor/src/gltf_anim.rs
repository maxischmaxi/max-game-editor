//! Reads the animations of a glTF model as clips the editor can edit.

use std::path::Path;

use bevy::math::{Quat, Vec3};
use gltf::animation::Interpolation;
use gltf::animation::util::ReadOutputs;
use mge_anim::{BoneTransform, RetargetRig};
use mge_format::{
    AnimClipDef, AssetRef, Interp, RigBone, RotChannel, ScalarCurve, ScalarKey, Vec3Channel,
};

use crate::project::Result;

/// Keys that differ less than this from the pose of the model are dropped.
const SAME: f32 = 1e-5;
/// A stepped key holds its value until this long before the next one.
const STEP: f32 = 1e-4;

/// Name bevy gives the entity of a node, bones are found by it.
fn bone_name(node: &gltf::Node) -> String {
    node.name()
        .map_or_else(|| format!("GltfNode{}", node.index()), str::to_owned)
}

/// Names of the morph targets of a mesh, as bevy names them: those the file gives in
/// `extras.targetNames`, `target_2` for one without.
pub fn target_names(mesh: &gltf::Mesh) -> Vec<String> {
    let targets = mesh
        .primitives()
        .map(|primitive| primitive.morph_targets().len())
        .max()
        .unwrap_or(0)
        .max(mesh.weights().map_or(0, <[f32]>::len));
    let given: Vec<String> = mesh
        .extras()
        .as_deref()
        .and_then(|extras| serde_json::from_str::<serde_json::Value>(extras.get()).ok())
        .and_then(|extras| serde_json::from_value(extras.get("targetNames")?.clone()).ok())
        .unwrap_or_default();
    (0..targets)
        .map(|target| match given.get(target) {
            Some(name) => name.clone(),
            None => format!("target_{target}"),
        })
        .collect()
}

/// Middle values of a cubic spline, which stores a tangent before and after each.
fn values<T>(values: impl Iterator<Item = T>, interpolation: Interpolation) -> Vec<T> {
    match interpolation {
        Interpolation::CubicSpline => values.skip(1).step_by(3).collect(),
        _ => values.collect(),
    }
}

/// Pairs times with values. Stepped keys get a second key that holds the value.
fn keys<T: Copy>(times: &[f32], values: Vec<T>, interpolation: Interpolation) -> Vec<(f32, T)> {
    let mut keys = Vec::with_capacity(times.len());
    for (index, (&time, &value)) in times.iter().zip(&values).enumerate() {
        keys.push((time, value));
        if interpolation == Interpolation::Step
            && let Some(&next) = times.get(index + 1)
            && next - STEP > time
        {
            keys.push((next - STEP, value));
        }
    }
    keys
}

/// The clips of a model, named like its animations. `model` is the path the
/// clips remember the model by.
pub fn clips(file: &Path, model: &AssetRef) -> Result<Vec<(String, AnimClipDef)>> {
    let gltf::Gltf { document, blob } = gltf::Gltf::open(file)?;
    if document.animations().len() == 0 {
        return Ok(Vec::new());
    }
    let buffers = gltf::import_buffers(&document, file.parent(), blob)?;

    let mut clips = Vec::new();
    for animation in document.animations() {
        let mut clip = AnimClipDef::new(0.0);
        clip.model = Some(model.clone());
        for channel in animation.channels() {
            let node = channel.target().node();
            let interpolation = channel.sampler().interpolation();
            let reader = channel.reader(|buffer| Some(&buffers[buffer.index()].0[..]));
            let Some(times) = reader.read_inputs() else {
                continue;
            };
            let times: Vec<f32> = times.collect();
            let (rest_translation, rest_rotation, rest_scale) = node.transform().decomposed();
            let Some(&end) = times.last() else {
                continue;
            };
            let outputs = reader.read_outputs();
            if let Some(ReadOutputs::MorphTargetWeights(outputs)) = outputs {
                let Some(mesh) = node.mesh() else { continue };
                let names = target_names(&mesh);
                if names.is_empty() {
                    continue;
                }
                // a row of weights per key, three rows for a spline
                let rows: Vec<f32> = outputs.into_f32().collect();
                let rows: Vec<&[f32]> = values(rows.chunks(names.len()), interpolation);
                let interp = match interpolation {
                    Interpolation::Step => Interp::Step,
                    _ => Interp::Linear,
                };
                for (target, name) in names.iter().enumerate() {
                    let rest = mesh.weights().and_then(|weights| weights.get(target));
                    let rest = rest.copied().unwrap_or(0.0);
                    let weight = |row: &&[f32]| row.get(target).copied().unwrap_or(rest);
                    if rows.iter().all(|row| (weight(row) - rest).abs() <= SAME) {
                        continue;
                    }
                    let keys = times.iter().zip(&rows).map(|(&time, row)| ScalarKey {
                        interp,
                        ..ScalarKey::new(time, weight(row))
                    });
                    clip.morph_mut(&bone_name(&node), name).weight = ScalarCurve {
                        keys: keys.collect(),
                    };
                }
                clip.duration = clip.duration.max(end);
                continue;
            }
            let track = clip.track_mut(&bone_name(&node));
            match outputs {
                Some(ReadOutputs::Translations(outputs)) => {
                    let outputs = values(outputs.map(Vec3::from), interpolation);
                    let rest = Vec3::from(rest_translation);
                    if outputs.iter().any(|value| value.distance(rest) > SAME) {
                        track.translation =
                            Vec3Channel::Sampled(keys(&times, outputs, interpolation));
                    }
                }
                Some(ReadOutputs::Scales(outputs)) => {
                    let outputs = values(outputs.map(Vec3::from), interpolation);
                    let rest = Vec3::from(rest_scale);
                    if outputs.iter().any(|value| value.distance(rest) > SAME) {
                        track.scale = Vec3Channel::Sampled(keys(&times, outputs, interpolation));
                    }
                }
                Some(ReadOutputs::Rotations(outputs)) => {
                    let outputs = outputs
                        .into_f32()
                        .map(|value| Quat::from_array(value).normalize());
                    let mut outputs = values(outputs, interpolation);
                    // neighbours on the same side, the short way between them
                    for index in 1..outputs.len() {
                        if outputs[index].dot(outputs[index - 1]) < 0.0 {
                            outputs[index] = -outputs[index];
                        }
                    }
                    let rest = Quat::from_array(rest_rotation);
                    if outputs
                        .iter()
                        .any(|value| value.angle_between(rest) > SAME * 10.0)
                    {
                        track.rotation = RotChannel::Sampled(keys(&times, outputs, interpolation));
                    }
                }
                Some(ReadOutputs::MorphTargetWeights(_)) | None => continue,
            }
            clip.duration = clip.duration.max(end);
        }
        clip.tracks.retain(|track| !track.is_rest());
        if (clip.tracks.is_empty() && clip.morphs.is_empty()) || clip.duration <= 0.0 {
            continue;
        }
        let name = animation
            .name()
            .filter(|name| !name.trim().is_empty())
            .map_or_else(|| format!("clip{}", animation.index()), str::to_owned);
        clips.push((name, clip));
    }
    Ok(clips)
}

/// The nodes of a scene of a model as the bones a clip moves, parents first. What the bones
/// mean is left open.
pub fn skeleton(file: &Path, scene: u32) -> Result<RetargetRig> {
    let document = gltf::Gltf::open(file)?.document;
    let scene = document
        .scenes()
        .nth(scene as usize)
        .or_else(|| document.default_scene())
        .or_else(|| document.scenes().next());
    let mut rig = RetargetRig::default();
    let mut open: Vec<(gltf::Node, Option<usize>)> = scene
        .map(|scene| scene.nodes().map(|node| (node, None)).collect())
        .unwrap_or_default();
    open.reverse();
    while let Some((node, parent)) = open.pop() {
        let (translation, rotation, scale) = node.transform().decomposed();
        rig.names.push(bone_name(&node));
        rig.parents.push(parent);
        rig.rest.push(BoneTransform {
            translation: Vec3::from(translation),
            rotation: Quat::from_array(rotation).normalize(),
            scale: Vec3::from(scale),
        });
        let index = rig.names.len() - 1;
        let below: Vec<gltf::Node> = node.children().collect();
        open.extend(below.into_iter().rev().map(|child| (child, Some(index))));
    }
    Ok(rig)
}

/// The bones of a model as its rig file keeps them, for games that play clips of other models.
pub fn rig_bones(file: &Path, scene: u32) -> Result<Vec<RigBone>> {
    let rig = skeleton(file, scene)?;
    let bones = rig.names.into_iter().zip(rig.parents).zip(rig.rest);
    Ok(bones
        .map(|((name, parent), rest)| RigBone {
            name,
            parent: parent.map(|parent| parent as u32),
            translation: rest.translation,
            rotation: rest.rotation,
            scale: rest.scale,
        })
        .collect())
}

/// A name that is safe as part of a file name.
pub fn file_stem(name: &str) -> String {
    let stem: String = name
        .trim()
        .chars()
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || c == '-' || c == '_' => c.to_ascii_lowercase(),
            _ => '_',
        })
        .collect();
    let stem = stem.trim_matches('_').to_owned();
    if stem.is_empty() {
        "clip".to_owned()
    } else {
        stem
    }
}

/// What a model holds for animation: scenes, meshes with their morph targets,
/// skins with their bones and the animations with how long they play.
pub fn about(file: &Path) -> Result<serde_json::Value> {
    let document = gltf::Gltf::open(file)?.document;
    let meshes: Vec<serde_json::Value> = (document.meshes())
        .map(|mesh| {
            serde_json::json!({
                "name": mesh.name().unwrap_or_default(),
                "targets": target_names(&mesh),
            })
        })
        .collect();
    let skins: Vec<serde_json::Value> = (document.skins())
        .map(|skin| {
            let bones: Vec<String> = skin.joints().map(|node| bone_name(&node)).collect();
            serde_json::json!({"name": skin.name().unwrap_or_default(), "bones": bones})
        })
        .collect();
    let animations: Vec<serde_json::Value> = (document.animations())
        .map(|animation| {
            let seconds = (animation.channels())
                .filter_map(|channel| channel.sampler().input().max())
                .filter_map(|max| max.get(0).and_then(serde_json::Value::as_f64))
                .fold(0.0, f64::max);
            serde_json::json!({
                "name": animation.name().unwrap_or_default(),
                "seconds": (seconds * 1000.0).round() / 1000.0,
                "channels": animation.channels().count(),
            })
        })
        .collect();
    let scenes: Vec<&str> = document
        .scenes()
        .map(|scene| scene.name().unwrap_or_default())
        .collect();
    Ok(serde_json::json!({
        "scenes": scenes,
        "nodes": document.nodes().count(),
        "meshes": meshes,
        "materials": document.materials().count(),
        "skins": skins,
        "animations": animations,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floats(values: &[f32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    /// A model with two nodes and two animations, written next to the test binary.
    fn model(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mge_gltf_anim_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // times 0, 1, 2 · translations · step times 0, 1 · rotations · a still translation
        let mut buffer = floats(&[0.0, 1.0, 2.0]);
        buffer.extend(floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
        buffer.extend(floats(&[0.0, 1.0]));
        let turned = Quat::from_rotation_y(1.0);
        buffer.extend(floats(&[0.0, 0.0, 0.0, 1.0]));
        buffer.extend(floats(&(-turned).to_array()));
        buffer.extend(floats(&[0.0, 5.0, 0.0, 0.0, 5.0, 0.0, 0.0, 5.0, 0.0]));
        std::fs::write(dir.join("model.bin"), &buffer).unwrap();
        let gltf = format!(
            r#"{{
            "asset": {{"version": "2.0"}},
            "scenes": [{{"nodes": [0, 1]}}],
            "nodes": [{{"name": "hip"}}, {{"translation": [0, 5, 0]}}],
            "buffers": [{{"uri": "model.bin", "byteLength": {}}}],
            "bufferViews": [
                {{"buffer": 0, "byteOffset": 0, "byteLength": 12}},
                {{"buffer": 0, "byteOffset": 12, "byteLength": 36}},
                {{"buffer": 0, "byteOffset": 48, "byteLength": 8}},
                {{"buffer": 0, "byteOffset": 56, "byteLength": 32}},
                {{"buffer": 0, "byteOffset": 88, "byteLength": 36}}
            ],
            "accessors": [
                {{"bufferView": 0, "componentType": 5126, "count": 3, "type": "SCALAR", "min": [0], "max": [2]}},
                {{"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3"}},
                {{"bufferView": 2, "componentType": 5126, "count": 2, "type": "SCALAR", "min": [0], "max": [1]}},
                {{"bufferView": 3, "componentType": 5126, "count": 2, "type": "VEC4"}},
                {{"bufferView": 4, "componentType": 5126, "count": 3, "type": "VEC3"}}
            ],
            "animations": [
                {{"name": "Walk Cycle", "samplers": [
                    {{"input": 0, "output": 1}},
                    {{"input": 0, "output": 4}}],
                  "channels": [
                    {{"sampler": 0, "target": {{"node": 0, "path": "translation"}}}},
                    {{"sampler": 1, "target": {{"node": 1, "path": "translation"}}}}]}},
                {{"samplers": [{{"input": 2, "output": 3, "interpolation": "STEP"}}],
                  "channels": [{{"sampler": 0, "target": {{"node": 1, "path": "rotation"}}}}]}}
            ]
        }}"#,
            buffer.len()
        );
        let file = dir.join("model.gltf");
        std::fs::write(&file, gltf).unwrap();
        file
    }

    #[test]
    fn animations_become_clips_without_tracks_that_stand_still() {
        let file = model("clips");
        let clips = clips(&file, &AssetRef::new("assets/models/model.gltf")).unwrap();
        assert_eq!(clips.len(), 2);

        let (name, walk) = &clips[0];
        assert_eq!(name, "Walk Cycle");
        assert_eq!(walk.duration, 2.0);
        assert_eq!(walk.model, Some(AssetRef::new("assets/models/model.gltf")));
        // the unnamed node only repeats where the model has it
        assert_eq!(walk.tracks.len(), 1);
        let hip = walk.track("hip").unwrap();
        let Vec3Channel::Sampled(keys) = &hip.translation else {
            panic!("no translation");
        };
        assert_eq!(keys.len(), 3);
        assert_eq!(keys[2], (2.0, Vec3::X * 2.0));
        assert_eq!(hip.rotation, RotChannel::Rest);
    }

    #[test]
    fn stepped_keys_hold_and_rotations_take_the_short_way() {
        let file = model("steps");
        let clips = clips(&file, &AssetRef::new("m.gltf")).unwrap();
        let (name, turn) = &clips[1];
        assert_eq!(name, "clip1");
        let RotChannel::Sampled(keys) = &turn.track("GltfNode1").unwrap().rotation else {
            panic!("no rotation");
        };
        assert_eq!(keys.len(), 3);
        assert_eq!(keys[1].1, Quat::IDENTITY);
        assert!(keys[1].0 > 0.99 && keys[1].0 < 1.0);
        // stored on the other side of the sphere
        assert!(keys[2].1.dot(keys[1].1) > 0.0);
    }

    #[test]
    fn the_weights_of_morph_targets_become_a_curve_each() {
        let dir = std::env::temp_dir().join(format!("mge_gltf_anim_face_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // times 0, 1 · three weights per key, the last one stays · a triangle
        let mut buffer = floats(&[0.0, 1.0]);
        buffer.extend(floats(&[0.0, 0.25, 0.0, 1.0, 0.5, 0.0]));
        buffer.extend(floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]));
        std::fs::write(dir.join("face.bin"), &buffer).unwrap();
        let gltf = r#"{
            "asset": {"version": "2.0"},
            "scenes": [{"nodes": [0]}],
            "nodes": [{"name": "face", "mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 2},
                "targets": [{"POSITION": 2}, {"POSITION": 2}, {"POSITION": 2}]}],
                "extras": {"targetNames": ["smile"]}}],
            "buffers": [{"uri": "face.bin", "byteLength": 68}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 8},
                {"buffer": 0, "byteOffset": 8, "byteLength": 24},
                {"buffer": 0, "byteOffset": 32, "byteLength": 36}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR",
                 "min": [0], "max": [1]},
                {"bufferView": 1, "componentType": 5126, "count": 6, "type": "SCALAR"},
                {"bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC3",
                 "min": [0, 0, 0], "max": [1, 1, 0]}
            ],
            "animations": [{"name": "talk", "samplers": [{"input": 0, "output": 1}],
                "channels": [{"sampler": 0, "target": {"node": 0, "path": "weights"}}]}]
        }"#;
        let file = dir.join("face.gltf");
        std::fs::write(&file, gltf).unwrap();

        let clips = clips(&file, &AssetRef::new("face.gltf")).unwrap();
        let (name, talk) = &clips[0];
        assert_eq!(name, "talk");
        assert_eq!(talk.duration, 1.0);
        assert!(talk.tracks.is_empty());
        // the target that stays where the mesh has it is left out
        assert_eq!(talk.morphs.len(), 2);
        let smile = &talk.morph("face", "smile").unwrap().weight;
        assert_eq!(smile.keys.len(), 2);
        assert_eq!((smile.keys[1].t, smile.keys[1].v), (1.0, 1.0));
        assert_eq!(smile.keys[1].interp, Interp::Linear);
        let other = &talk.morph("face", "target_1").unwrap().weight;
        assert_eq!((other.keys[0].v, other.keys[1].v), (0.25, 0.5));
    }

    #[test]
    fn clip_names_become_file_names() {
        assert_eq!(file_stem("Walk Cycle"), "walk_cycle");
        assert_eq!(file_stem("mixamo.com"), "mixamo_com");
        assert_eq!(file_stem("  "), "clip");
    }
}
