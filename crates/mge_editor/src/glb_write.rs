//! Writes a model read from a foreign format as binary glTF, the one format the runtime loads.

use bevy::math::{Mat4, Quat, Vec3};
use mge_format::AnimClipDef;
use serde_json::{Value, json};

/// A model in the terms of glTF, however it was read.
#[derive(Default)]
pub struct Imported {
    pub nodes: Vec<Node>,
    pub meshes: Vec<Mesh>,
    pub skins: Vec<Skin>,
    pub materials: Vec<Material>,
    pub images: Vec<Image>,
    /// Animations by name. Their tracks name nodes.
    pub clips: Vec<(String, AnimClipDef)>,
}

impl Imported {
    /// Whether there is anything to see, not only bones and clips.
    pub fn has_geometry(&self) -> bool {
        self.meshes
            .iter()
            .any(|mesh| mesh.parts.iter().any(|part| !part.indices.is_empty()))
    }
}

pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
    pub mesh: Option<usize>,
    pub skin: Option<usize>,
}

#[derive(Default)]
pub struct Mesh {
    pub name: String,
    pub parts: Vec<Part>,
    /// Names of the morph targets, every part has one [`Target`] per name.
    pub target_names: Vec<String>,
    /// How much of each target the mesh shows when nothing animates it.
    pub target_weights: Vec<f32>,
}

/// A shape a part can be bent into: what it adds to every vertex.
#[derive(Default)]
pub struct Target {
    pub positions: Vec<[f32; 3]>,
    /// May be empty.
    pub normals: Vec<[f32; 3]>,
}

/// Triangles of one material. Lists other than the positions may be empty.
#[derive(Default)]
pub struct Part {
    pub material: Option<usize>,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
    pub targets: Vec<Target>,
}

pub struct Skin {
    /// Nodes the mesh is bound to.
    pub joints: Vec<usize>,
    /// From the space of the mesh to the one of every joint.
    pub inverse_binds: Vec<Mat4>,
}

pub struct Material {
    pub name: String,
    pub base_color: [f32; 4],
    pub base_texture: Option<usize>,
    pub normal_texture: Option<usize>,
    pub metallic: f32,
    pub roughness: f32,
}

pub struct Image {
    pub name: String,
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

/// Mime type of a picture glTF can hold, by its first bytes.
pub fn mime_of(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        Some("image/jpeg")
    } else {
        None
    }
}

const FLOAT: u32 = 5126;
const UNSIGNED_SHORT: u32 = 5123;
const UNSIGNED_INT: u32 = 5125;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;

/// Collects the binary part and the views and accessors into it.
#[derive(Default)]
struct Data {
    bytes: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Data {
    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        while !self.bytes.len().is_multiple_of(4) {
            self.bytes.push(0);
        }
        let mut view = json!({
            "buffer": 0,
            "byteOffset": self.bytes.len(),
            "byteLength": bytes.len(),
        });
        if let Some(target) = target {
            view["target"] = json!(target);
        }
        self.bytes.extend_from_slice(bytes);
        self.views.push(view);
        self.views.len() - 1
    }

    fn accessor(
        &mut self,
        bytes: &[u8],
        target: Option<u32>,
        component: u32,
        kind: &str,
        count: usize,
    ) -> usize {
        let view = self.view(bytes, target);
        self.accessors.push(json!({
            "bufferView": view,
            "componentType": component,
            "count": count,
            "type": kind,
        }));
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(&mut self, values: &[[f32; N]], kind: &str, vertex: bool) -> usize {
        let bytes: Vec<u8> = values
            .iter()
            .flatten()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let target = vertex.then_some(ARRAY_BUFFER);
        self.accessor(&bytes, target, FLOAT, kind, values.len())
    }
}

/// Smallest and largest value per axis, glTF asks for them on positions.
fn bounds(data: &mut Data, accessor: usize, values: &[[f32; 3]]) {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for value in values {
        for axis in 0..3 {
            min[axis] = min[axis].min(value[axis]);
            max[axis] = max[axis].max(value[axis]);
        }
    }
    data.accessors[accessor]["min"] = json!(min);
    data.accessors[accessor]["max"] = json!(max);
}

fn part(data: &mut Data, part: &Part, targets: usize) -> Value {
    let count = part.positions.len();
    let mut attributes = serde_json::Map::new();

    let positions = data.floats(&part.positions, "VEC3", true);
    bounds(data, positions, &part.positions);
    attributes.insert("POSITION".into(), json!(positions));

    if part.normals.len() == count {
        attributes.insert(
            "NORMAL".into(),
            json!(data.floats(&part.normals, "VEC3", true)),
        );
    }
    if part.uvs.len() == count {
        attributes.insert(
            "TEXCOORD_0".into(),
            json!(data.floats(&part.uvs, "VEC2", true)),
        );
    }
    if part.joints.len() == count && part.weights.len() == count {
        let bytes: Vec<u8> = part
            .joints
            .iter()
            .flatten()
            .flat_map(|joint| joint.to_le_bytes())
            .collect();
        let joints = data.accessor(&bytes, Some(ARRAY_BUFFER), UNSIGNED_SHORT, "VEC4", count);
        attributes.insert("JOINTS_0".into(), json!(joints));
        attributes.insert(
            "WEIGHTS_0".into(),
            json!(data.floats(&part.weights, "VEC4", true)),
        );
    }

    let bytes: Vec<u8> = part
        .indices
        .iter()
        .flat_map(|index| index.to_le_bytes())
        .collect();
    let indices = data.accessor(
        &bytes,
        Some(ELEMENT_ARRAY_BUFFER),
        UNSIGNED_INT,
        "SCALAR",
        part.indices.len(),
    );

    let mut primitive = json!({ "attributes": attributes, "indices": indices });
    if let Some(material) = part.material {
        primitive["material"] = json!(material);
    }
    // every part of a mesh has to list the same targets, one that lacks a shape stands still
    if targets > 0 {
        let still = vec![[0.0f32; 3]; count];
        let mut list = Vec::new();
        for index in 0..targets {
            let target = part.targets.get(index);
            let moved = match target {
                Some(target) if target.positions.len() == count => &target.positions,
                _ => &still,
            };
            let at = data.floats(moved, "VEC3", true);
            bounds(data, at, moved);
            let mut entry = json!({ "POSITION": at });
            if let Some(target) = target.filter(|target| target.normals.len() == count) {
                entry["NORMAL"] = json!(data.floats(&target.normals, "VEC3", true));
            }
            list.push(entry);
        }
        primitive["targets"] = Value::Array(list);
    }
    primitive
}

/// The model as a `.glb` file. Clips are not part of it.
pub fn write(model: &Imported) -> Vec<u8> {
    let mut data = Data::default();

    // meshes without triangles are left out
    let mut mesh_index: Vec<Option<usize>> = Vec::new();
    let mut meshes = Vec::new();
    for mesh in &model.meshes {
        let primitives: Vec<Value> = mesh
            .parts
            .iter()
            .filter(|part| !part.indices.is_empty() && !part.positions.is_empty())
            .map(|each| part(&mut data, each, mesh.target_names.len()))
            .collect();
        if primitives.is_empty() {
            mesh_index.push(None);
            continue;
        }
        mesh_index.push(Some(meshes.len()));
        let mut out = json!({ "name": mesh.name, "primitives": primitives });
        if !mesh.target_names.is_empty() {
            let mut weights = mesh.target_weights.clone();
            weights.resize(mesh.target_names.len(), 0.0);
            out["weights"] = json!(weights);
            // where the names of targets go by convention
            out["extras"] = json!({ "targetNames": mesh.target_names });
        }
        meshes.push(out);
    }

    let skins: Vec<Value> = model
        .skins
        .iter()
        .map(|skin| {
            let matrices: Vec<[f32; 16]> =
                skin.inverse_binds.iter().map(Mat4::to_cols_array).collect();
            let binds = data.floats(&matrices, "MAT4", false);
            json!({ "joints": skin.joints, "inverseBindMatrices": binds })
        })
        .collect();

    let mut nodes: Vec<Value> = model
        .nodes
        .iter()
        .map(|node| {
            let mut out = json!({
                "name": node.name,
                "translation": node.translation.to_array(),
                "rotation": node.rotation.normalize().to_array(),
                "scale": node.scale.to_array(),
            });
            let mesh = node
                .mesh
                .and_then(|mesh| mesh_index.get(mesh).copied().flatten());
            if let Some(mesh) = mesh {
                out["mesh"] = json!(mesh);
                if let Some(skin) = node.skin.filter(|skin| *skin < skins.len()) {
                    out["skin"] = json!(skin);
                }
            }
            out
        })
        .collect();
    let mut roots = Vec::new();
    for (index, node) in model.nodes.iter().enumerate() {
        match node.parent {
            Some(parent) if parent < nodes.len() && parent != index => {
                let children = &mut nodes[parent]["children"];
                if children.is_null() {
                    *children = json!([]);
                }
                if let Some(children) = children.as_array_mut() {
                    children.push(json!(index));
                }
            }
            _ => roots.push(index),
        }
    }

    let images: Vec<Value> = model
        .images
        .iter()
        .map(|image| {
            let view = data.view(&image.bytes, None);
            json!({ "name": image.name, "mimeType": image.mime, "bufferView": view })
        })
        .collect();
    let textures: Vec<Value> = (0..images.len())
        .map(|index| json!({ "source": index }))
        .collect();
    let texture = |index: Option<usize>| index.filter(|index| *index < images.len());
    let materials: Vec<Value> = model
        .materials
        .iter()
        .map(|material| {
            let mut pbr = json!({
                "baseColorFactor": material.base_color,
                "metallicFactor": material.metallic,
                "roughnessFactor": material.roughness,
            });
            if let Some(index) = texture(material.base_texture) {
                pbr["baseColorTexture"] = json!({ "index": index });
            }
            let mut out = json!({ "name": material.name, "pbrMetallicRoughness": pbr });
            if let Some(index) = texture(material.normal_texture) {
                out["normalTexture"] = json!({ "index": index });
            }
            out
        })
        .collect();

    while !data.bytes.len().is_multiple_of(4) {
        data.bytes.push(0);
    }
    let mut root = json!({
        "asset": { "version": "2.0", "generator": "mge_editor" },
        "scene": 0,
        "scenes": [{ "nodes": roots }],
        "nodes": nodes,
    });
    // glTF does not allow empty lists
    let mut put = |key: &str, values: Vec<Value>| {
        if !values.is_empty() {
            root[key] = Value::Array(values);
        }
    };
    put("meshes", meshes);
    put("skins", skins);
    put("materials", materials);
    put("textures", textures);
    put("images", images);
    put("accessors", std::mem::take(&mut data.accessors));
    put("bufferViews", std::mem::take(&mut data.views));
    if !data.bytes.is_empty() {
        root["buffers"] = json!([{ "byteLength": data.bytes.len() }]);
    }

    let mut text = root.to_string().into_bytes();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let binary = if data.bytes.is_empty() {
        0
    } else {
        8 + data.bytes.len()
    };
    let total = 12 + 8 + text.len() + binary;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    if binary > 0 {
        out.extend_from_slice(&(data.bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&data.bytes);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, parent: Option<usize>) -> Node {
        Node {
            name: name.to_owned(),
            parent,
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            mesh: None,
            skin: None,
        }
    }

    fn skinned() -> Imported {
        let mut body = node("body", None);
        body.mesh = Some(0);
        body.skin = Some(0);
        let mut tip = node("tip", Some(1));
        tip.translation = Vec3::Y;
        Imported {
            nodes: vec![body, node("hip", None), tip],
            meshes: vec![Mesh {
                name: "body".to_owned(),
                parts: vec![Part {
                    material: Some(0),
                    positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
                    normals: vec![[0.0, 0.0, 1.0]; 3],
                    uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                    joints: vec![[0, 0, 0, 0], [0, 0, 0, 0], [1, 0, 0, 0]],
                    weights: vec![[1.0, 0.0, 0.0, 0.0]; 3],
                    indices: vec![0, 1, 2],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            skins: vec![Skin {
                joints: vec![1, 2],
                inverse_binds: vec![Mat4::IDENTITY, Mat4::from_translation(-Vec3::Y)],
            }],
            materials: vec![Material {
                name: "skin".to_owned(),
                base_color: [1.0, 0.5, 0.25, 1.0],
                base_texture: None,
                normal_texture: None,
                metallic: 0.0,
                roughness: 0.8,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn the_shapes_of_a_mesh_are_written_as_targets() {
        let mut model = skinned();
        let mesh = &mut model.meshes[0];
        mesh.target_names = vec!["smile".to_owned(), "frown".to_owned()];
        mesh.target_weights = vec![0.0, 0.5];
        mesh.parts[0].targets = vec![
            Target {
                positions: vec![[0.0, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.0]],
                normals: vec![[0.0, 0.1, 0.0]; 3],
            },
            // the part has nothing of the second shape
            Target::default(),
        ];
        let bytes = write(&model);
        let (document, buffers, _) = gltf::import_slice(&bytes).unwrap();
        let mesh = document.meshes().next().unwrap();
        assert_eq!(mesh.weights(), Some(&[0.0, 0.5][..]));
        assert_eq!(crate::gltf_anim::target_names(&mesh), ["smile", "frown"]);
        let primitive = mesh.primitives().next().unwrap();
        assert_eq!(primitive.morph_targets().count(), 2);
        let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()]));
        let targets: Vec<_> = reader.read_morph_targets().collect();
        let (positions, normals, _) = targets.into_iter().next().unwrap();
        let positions: Vec<[f32; 3]> = positions.unwrap().collect();
        assert_eq!(positions[1], [0.0, 0.5, 0.0]);
        assert_eq!(normals.unwrap().count(), 3);
        let second = primitive.morph_targets().nth(1).unwrap();
        assert_eq!(second.positions().unwrap().count(), 3);
        assert!(second.normals().is_none());
    }

    #[test]
    fn a_written_model_reads_back() {
        let bytes = write(&skinned());
        let (document, buffers, _) = gltf::import_slice(&bytes).unwrap();

        let names: Vec<_> = document.nodes().filter_map(|node| node.name()).collect();
        assert_eq!(names, ["body", "hip", "tip"]);
        let scene = document.default_scene().unwrap();
        let roots: Vec<_> = scene.nodes().map(|node| node.index()).collect();
        assert_eq!(roots, [0, 1]);
        let hip = document.nodes().nth(1).unwrap();
        assert_eq!(
            hip.children().map(|node| node.index()).collect::<Vec<_>>(),
            [2]
        );

        let skin = document.skins().next().unwrap();
        let joints: Vec<_> = skin.joints().map(|node| node.index()).collect();
        assert_eq!(joints, [1, 2]);
        let binds: Vec<_> = skin
            .reader(|buffer| Some(&buffers[buffer.index()].0[..]))
            .read_inverse_bind_matrices()
            .unwrap()
            .collect();
        assert_eq!(binds[1][3], [0.0, -1.0, 0.0, 1.0]);

        let primitive = document
            .meshes()
            .next()
            .unwrap()
            .primitives()
            .next()
            .unwrap();
        let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()].0[..]));
        assert_eq!(reader.read_positions().unwrap().count(), 3);
        assert_eq!(reader.read_normals().unwrap().count(), 3);
        let joints: Vec<_> = reader.read_joints(0).unwrap().into_u16().collect();
        assert_eq!(joints[2], [1, 0, 0, 0]);
        let indices: Vec<_> = reader.read_indices().unwrap().into_u32().collect();
        assert_eq!(indices, [0, 1, 2]);
        let bounds = primitive.bounding_box();
        assert_eq!(bounds.max, [1.0, 2.0, 0.0]);
        let color = primitive
            .material()
            .pbr_metallic_roughness()
            .base_color_factor();
        assert_eq!(color, [1.0, 0.5, 0.25, 1.0]);
    }

    #[test]
    fn bones_alone_make_a_valid_file() {
        let model = Imported {
            nodes: vec![node("hip", None), node("knee", Some(0))],
            ..Default::default()
        };
        assert!(!model.has_geometry());
        let (document, buffers, _) = gltf::import_slice(write(&model)).unwrap();
        assert_eq!(document.nodes().count(), 2);
        assert!(buffers.is_empty());
    }

    #[test]
    fn a_mesh_without_triangles_is_left_out() {
        let mut model = skinned();
        model.meshes.insert(0, Mesh::default());
        model.nodes[0].mesh = Some(1);
        let mut empty = node("empty", None);
        empty.mesh = Some(0);
        model.nodes.push(empty);

        let (document, _, _) = gltf::import_slice(write(&model)).unwrap();
        assert_eq!(document.meshes().count(), 1);
        let nodes: Vec<_> = document.nodes().collect();
        assert_eq!(nodes[0].mesh().map(|mesh| mesh.index()), Some(0));
        assert!(nodes[3].mesh().is_none());
    }
}
