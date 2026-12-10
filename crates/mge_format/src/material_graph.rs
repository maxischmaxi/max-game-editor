//! Materials made of nodes. The graph is turned into the fragment shader of a
//! shader material: every value in it is a `vec4<f32>`, a number fills all
//! four lanes, so any output fits any input.

use std::fmt::Write;

use bevy_math::{Vec2, Vec4};
use serde::{Deserialize, Serialize};

use crate::{AssetRef, MAX_SHADER_PARAMS, MAX_SHADER_TEXTURES, Rgba, StandardMaterialDef};

/// What a node does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MaterialNodeKind {
    /// Where the graph ends: what it says of the surface.
    Output,
    /// Texture coordinates of the mesh.
    Uv,
    /// The point on the surface in the world.
    WorldPosition,
    /// The normal of the surface in the world.
    Normal,
    /// From the surface toward the camera.
    ViewDirection,
    /// Seconds since the game started, 0 in the pictures of an impostor.
    Time,
    Number(f32),
    Color(Rgba),
    Vector(Vec4),
    /// A value the material is given, changed without building the shader again.
    Parameter {
        name: String,
        value: Vec4,
    },
    /// Reads a texture at the uv given, the uv of the mesh if none.
    Texture {
        texture: Option<AssetRef>,
        /// Holds data such as normals or roughness, read linear.
        #[serde(default)]
        data: bool,
    },
    Add,
    Subtract,
    Multiply,
    Divide,
    /// From a to b by t.
    Lerp,
    Power,
    Min,
    Max,
    /// Between 0 and 1.
    Saturate,
    OneMinus,
    Abs,
    Sin,
    Cos,
    Fract,
    Floor,
    Dot,
    Length,
    Normalize,
    /// 1 where x is at least the edge, else 0.
    Step,
    Smoothstep,
    /// Bright where the surface turns away from the camera.
    Fresnel,
    /// Smooth noise over the first two lanes, between 0 and 1.
    Noise,
    /// Each lane of a vector on its own.
    Split,
    /// A vector of four numbers.
    Combine,
}

/// How a kind looks in the editor and what it takes.
pub struct NodeInfo {
    pub label: &'static str,
    pub inputs: &'static [(&'static str, f32)],
    pub outputs: &'static [&'static str],
}

const VALUE: &[&str] = &["value"];
const TWO: &[(&str, f32)] = &[("a", 0.0), ("b", 0.0)];
const ONE: &[(&str, f32)] = &[("x", 0.0)];

impl MaterialNodeKind {
    pub fn info(&self) -> NodeInfo {
        let (label, inputs, outputs): (_, &[(&str, f32)], &[&str]) = match self {
            Self::Output => (
                "Output",
                &[
                    ("base color", 1.0),
                    ("alpha", 1.0),
                    ("emissive", 0.0),
                    ("metallic", 0.0),
                    ("roughness", 0.5),
                    ("occlusion", 1.0),
                ],
                &[],
            ),
            Self::Uv => ("UV", &[], VALUE),
            Self::WorldPosition => ("World position", &[], VALUE),
            Self::Normal => ("Normal", &[], VALUE),
            Self::ViewDirection => ("View direction", &[], VALUE),
            Self::Time => ("Time", &[], VALUE),
            Self::Number(_) => ("Number", &[], VALUE),
            Self::Color(_) => ("Color", &[], &["color", "alpha"]),
            Self::Vector(_) => ("Vector", &[], VALUE),
            Self::Parameter { .. } => ("Parameter", &[], VALUE),
            Self::Texture { .. } => ("Texture", &[("uv", 0.0)], &["color", "alpha"]),
            Self::Add => ("Add", TWO, VALUE),
            Self::Subtract => ("Subtract", TWO, VALUE),
            Self::Multiply => ("Multiply", &[("a", 1.0), ("b", 1.0)], VALUE),
            Self::Divide => ("Divide", &[("a", 1.0), ("b", 1.0)], VALUE),
            Self::Lerp => ("Lerp", &[("a", 0.0), ("b", 1.0), ("t", 0.5)], VALUE),
            Self::Power => ("Power", &[("x", 1.0), ("power", 2.0)], VALUE),
            Self::Min => ("Min", TWO, VALUE),
            Self::Max => ("Max", TWO, VALUE),
            Self::Saturate => ("Saturate", ONE, VALUE),
            Self::OneMinus => ("One minus", ONE, VALUE),
            Self::Abs => ("Abs", ONE, VALUE),
            Self::Sin => ("Sin", ONE, VALUE),
            Self::Cos => ("Cos", ONE, VALUE),
            Self::Fract => ("Fract", ONE, VALUE),
            Self::Floor => ("Floor", ONE, VALUE),
            Self::Dot => ("Dot", TWO, VALUE),
            Self::Length => ("Length", ONE, VALUE),
            Self::Normalize => ("Normalize", &[("x", 1.0)], VALUE),
            Self::Step => ("Step", &[("edge", 0.5), ("x", 0.0)], VALUE),
            Self::Smoothstep => (
                "Smoothstep",
                &[("low", 0.0), ("high", 1.0), ("x", 0.0)],
                VALUE,
            ),
            Self::Fresnel => ("Fresnel", &[("power", 5.0)], VALUE),
            Self::Noise => ("Noise", &[("at", 0.0), ("scale", 8.0)], VALUE),
            Self::Split => ("Split", &[("vector", 0.0)], &["x", "y", "z", "w"]),
            Self::Combine => (
                "Combine",
                &[("x", 0.0), ("y", 0.0), ("z", 0.0), ("w", 1.0)],
                VALUE,
            ),
        };
        NodeInfo {
            label,
            inputs,
            outputs,
        }
    }

    /// Every kind but the output, in the order a menu lists them, with the
    /// group each belongs to.
    pub fn all() -> Vec<(&'static str, Self)> {
        vec![
            ("Input", Self::Uv),
            ("Input", Self::WorldPosition),
            ("Input", Self::Normal),
            ("Input", Self::ViewDirection),
            ("Input", Self::Time),
            ("Value", Self::Number(1.0)),
            ("Value", Self::Color(Rgba::WHITE)),
            ("Value", Self::Vector(Vec4::ZERO)),
            (
                "Value",
                Self::Parameter {
                    name: "param".into(),
                    value: Vec4::ONE,
                },
            ),
            (
                "Value",
                Self::Texture {
                    texture: None,
                    data: false,
                },
            ),
            ("Math", Self::Add),
            ("Math", Self::Subtract),
            ("Math", Self::Multiply),
            ("Math", Self::Divide),
            ("Math", Self::Lerp),
            ("Math", Self::Power),
            ("Math", Self::Min),
            ("Math", Self::Max),
            ("Math", Self::Saturate),
            ("Math", Self::OneMinus),
            ("Math", Self::Abs),
            ("Math", Self::Sin),
            ("Math", Self::Cos),
            ("Math", Self::Fract),
            ("Math", Self::Floor),
            ("Vector", Self::Dot),
            ("Vector", Self::Length),
            ("Vector", Self::Normalize),
            ("Vector", Self::Split),
            ("Vector", Self::Combine),
            ("Shape", Self::Step),
            ("Shape", Self::Smoothstep),
            ("Shape", Self::Fresnel),
            ("Shape", Self::Noise),
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialNode {
    pub kind: MaterialNodeKind,
    /// Top left corner on the canvas of the editor.
    pub position: Vec2,
}

/// From an output of one node into an input of another. An input takes one
/// link, an output feeds any number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialLink {
    pub from: u32,
    pub output: u8,
    pub to: u32,
    pub input: u8,
}

/// A material whose surface is worked out by a graph of nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphMaterialDef {
    /// Alpha mode, sides and lighting, and what the output takes where no link
    /// comes in.
    pub base: StandardMaterialDef,
    pub nodes: Vec<MaterialNode>,
    pub links: Vec<MaterialLink>,
}

impl Default for GraphMaterialDef {
    fn default() -> Self {
        Self {
            base: StandardMaterialDef::default(),
            nodes: vec![MaterialNode {
                kind: MaterialNodeKind::Output,
                position: Vec2::new(400.0, 60.0),
            }],
            links: Vec::new(),
        }
    }
}

/// What the shader of a graph needs besides its source.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CompiledGraph {
    pub source: String,
    /// `params.values[i]`, in order.
    pub params: Vec<Vec4>,
    /// `texture_i`, in order.
    pub textures: Vec<AssetRef>,
    /// Whether `texture_i` holds data and is read linear.
    pub data: Vec<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GraphError {
    #[error("the graph has no output node")]
    NoOutput,
    #[error("the graph has more than one output node")]
    ManyOutputs,
    #[error("node {0} feeds itself through a loop")]
    Loop(u32),
    #[error("node {0} reads a texture but none is picked")]
    NoTexture(u32),
    #[error("more than {MAX_SHADER_TEXTURES} textures")]
    TooManyTextures,
    #[error("more than {MAX_SHADER_PARAMS} parameters")]
    TooManyParams,
}

const PREAMBLE: &str = r#"// made by the editor from a material graph, changes here are lost

import bevy_pbr::render::{
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
};
@if(PREPASS_PIPELINE)
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    deferred::functions::deferred_output,
};
@else
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::globals,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};
// the passes before the picture have the time elsewhere
@if(PREPASS_PIPELINE)
import bevy_render::globals::Globals;
@if(PREPASS_PIPELINE)
@group(0) @binding(1) var<uniform> globals: Globals;
@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;

struct Params {
    values: array<vec4<f32>, 16>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: Params;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var texture_0: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var sampler_0: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var texture_1: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var sampler_1: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var texture_2: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var sampler_2: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var texture_3: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(108) var sampler_3: sampler;

fn hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(123.34, 456.21));
    let r = q + dot(q, q + 45.32);
    return fract(r.x * r.y);
}

fn noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash(cell);
    let b = hash(cell + vec2<f32>(1.0, 0.0));
    let c = hash(cell + vec2<f32>(0.0, 1.0));
    let d = hash(cell + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
@if(VISIBILITY_RANGE_DITHER) {
    visibility_range_dither(in.position, in.visibility_range_dither);
}
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    var uv = vec2<f32>(0.0);
@if(VERTEX_UVS_A) {
    uv = in.uv;
}
    var time = globals.time;
@if(MGE_BAKE) {
    time = 0.0;
}
    let normal = normalize(in.world_normal);
    let toward = normalize(view.world_position.xyz - in.world_position.xyz);
"#;

const ENDING: &str = r#"
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
    );
    // the deferred pass only fills the gbuffer, the light comes later
@if(PREPASS_PIPELINE) {
    return deferred_output(in, pbr_input);
}
@else {
    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
}
"#;

fn number(value: f32) -> String {
    // always with a point, wgsl reads 1 as an integer
    let text = format!("{value:?}");
    if text.contains(['.', 'e', 'N', 'i']) {
        if value.is_finite() {
            text
        } else {
            "0.0".into()
        }
    } else {
        format!("{text}.0")
    }
}

fn vector(value: Vec4) -> String {
    format!(
        "vec4<f32>({}, {}, {}, {})",
        number(value.x),
        number(value.y),
        number(value.z),
        number(value.w)
    )
}

impl GraphMaterialDef {
    pub fn output(&self) -> Result<u32, GraphError> {
        let mut outputs = (self.nodes.iter().enumerate())
            .filter(|(_, node)| node.kind == MaterialNodeKind::Output);
        let (index, _) = outputs.next().ok_or(GraphError::NoOutput)?;
        if outputs.next().is_some() {
            return Err(GraphError::ManyOutputs);
        }
        Ok(index as u32)
    }

    /// The link that comes into this input.
    /// The link into an input, a damaged one whose start is missing counts
    /// as none.
    pub fn link_into(&self, node: u32, input: u8) -> Option<&MaterialLink> {
        (self.links.iter())
            .find(|link| link.to == node && link.input == input)
            .filter(|link| {
                (self.nodes.get(link.from as usize))
                    .is_some_and(|from| usize::from(link.output) < from.kind.info().outputs.len())
            })
    }

    /// Links `from` into `to`, the link that came into that input before is
    /// dropped. Gives back false when that would make a loop or a pin is
    /// missing.
    pub fn connect(&mut self, from: u32, output: u8, to: u32, input: u8) -> bool {
        let (Some(start), Some(end)) = (self.nodes.get(from as usize), self.nodes.get(to as usize))
        else {
            return false;
        };
        if usize::from(output) >= start.kind.info().outputs.len()
            || usize::from(input) >= end.kind.info().inputs.len()
            || self.reaches(to, from)
        {
            return false;
        }
        self.links
            .retain(|link| !(link.to == to && link.input == input));
        self.links.push(MaterialLink {
            from,
            output,
            to,
            input,
        });
        true
    }

    /// Whether `from` feeds `to`, or is it.
    fn reaches(&self, from: u32, to: u32) -> bool {
        let mut stack = vec![to];
        let mut seen = vec![false; self.nodes.len()];
        while let Some(node) = stack.pop() {
            if node == from {
                return true;
            }
            // a link of a damaged file may lead nowhere
            let Some(seen) = seen.get_mut(node as usize) else {
                continue;
            };
            if std::mem::replace(seen, true) {
                continue;
            }
            stack.extend(
                (self.links.iter())
                    .filter(|link| link.to == node)
                    .map(|link| link.from),
            );
        }
        false
    }

    /// Takes a node away with its links, the nodes after it move down one.
    pub fn remove(&mut self, node: u32) {
        if node as usize >= self.nodes.len() {
            return;
        }
        self.nodes.remove(node as usize);
        self.links
            .retain(|link| link.from != node && link.to != node);
        for link in &mut self.links {
            if link.from > node {
                link.from -= 1;
            }
            if link.to > node {
                link.to -= 1;
            }
        }
    }

    /// The fragment shader of the graph and what it reads.
    pub fn compile(&self) -> Result<CompiledGraph, GraphError> {
        let output = self.output()?;
        let mut compiled = CompiledGraph {
            source: PREAMBLE.to_string(),
            ..Default::default()
        };
        // nodes before the ones they feed, only what reaches the output
        let mut order = Vec::new();
        let mut state = vec![0u8; self.nodes.len()];
        self.visit(output, &mut state, &mut order)?;

        let mut slots: Vec<Option<usize>> = vec![None; self.nodes.len()];
        for &node in &order {
            match &self.nodes[node as usize].kind {
                MaterialNodeKind::Parameter { value, .. } => {
                    if compiled.params.len() >= MAX_SHADER_PARAMS {
                        return Err(GraphError::TooManyParams);
                    }
                    slots[node as usize] = Some(compiled.params.len());
                    compiled.params.push(*value);
                }
                MaterialNodeKind::Texture { texture, data } => {
                    let texture = texture.clone().ok_or(GraphError::NoTexture(node))?;
                    let same = |(t, d): (&AssetRef, &bool)| *t == texture && d == data;
                    let slot = match (compiled.textures.iter().zip(&compiled.data)).position(same) {
                        Some(slot) => slot,
                        None if compiled.textures.len() >= MAX_SHADER_TEXTURES => {
                            return Err(GraphError::TooManyTextures);
                        }
                        None => {
                            compiled.textures.push(texture);
                            compiled.data.push(*data);
                            compiled.textures.len() - 1
                        }
                    };
                    slots[node as usize] = Some(slot);
                }
                _ => {}
            }
        }

        let source = &mut compiled.source;
        for &node in &order {
            let kind = &self.nodes[node as usize].kind;
            let info = kind.info();
            let input = |index: usize| -> String {
                match self.link_into(node, index as u8) {
                    Some(link) => format!("n{}_{}", link.from, link.output),
                    None => {
                        let fallback = info.inputs.get(index).map_or(0.0, |(_, value)| *value);
                        format!("vec4<f32>({})", number(fallback))
                    }
                }
            };
            let a = || input(0);
            let b = || input(1);
            let c = || input(2);
            let out = |value: String| format!("    let n{node}_0 = {value};\n");
            let line = match kind {
                MaterialNodeKind::Output => {
                    let base =
                        |index: usize| self.link_into(node, index as u8).map(|_| input(index));
                    let mut text = String::new();
                    if let Some(color) = base(0) {
                        let _ = writeln!(
                            text,
                            "    pbr_input.material.base_color = vec4<f32>({color}.rgb, pbr_input.material.base_color.a);"
                        );
                    }
                    if let Some(alpha) = base(1) {
                        let _ = writeln!(text, "    pbr_input.material.base_color.a = {alpha}.x;");
                    }
                    if let Some(emissive) = base(2) {
                        let _ = writeln!(
                            text,
                            "    pbr_input.material.emissive = vec4<f32>({emissive}.rgb, 1.0);"
                        );
                    }
                    if let Some(metallic) = base(3) {
                        let _ = writeln!(
                            text,
                            "    pbr_input.material.metallic = saturate({metallic}.x);"
                        );
                    }
                    if let Some(roughness) = base(4) {
                        let _ = writeln!(
                            text,
                            "    pbr_input.material.perceptual_roughness = clamp({roughness}.x, 0.089, 1.0);"
                        );
                    }
                    if let Some(occlusion) = base(5) {
                        let _ = writeln!(
                            text,
                            "    pbr_input.diffuse_occlusion = vec3<f32>(saturate({occlusion}.x));"
                        );
                    }
                    text
                }
                MaterialNodeKind::Uv => out("vec4<f32>(uv, 0.0, 0.0)".into()),
                MaterialNodeKind::WorldPosition => {
                    out("vec4<f32>(in.world_position.xyz, 1.0)".into())
                }
                MaterialNodeKind::Normal => out("vec4<f32>(normal, 0.0)".into()),
                MaterialNodeKind::ViewDirection => out("vec4<f32>(toward, 0.0)".into()),
                MaterialNodeKind::Time => out("vec4<f32>(time)".into()),
                MaterialNodeKind::Number(value) => out(format!("vec4<f32>({})", number(*value))),
                MaterialNodeKind::Color(color) => {
                    let [r, g, b, alpha] = color.0;
                    format!(
                        "    let n{node}_0 = {};\n    let n{node}_1 = vec4<f32>({});\n",
                        vector(Vec4::new(r, g, b, alpha)),
                        number(alpha)
                    )
                }
                MaterialNodeKind::Vector(value) => out(vector(*value)),
                MaterialNodeKind::Parameter { .. } => out(format!(
                    "params.values[{}]",
                    slots[node as usize].unwrap_or(0)
                )),
                MaterialNodeKind::Texture { .. } => {
                    let slot = slots[node as usize].unwrap_or(0);
                    let at = match self.link_into(node, 0) {
                        Some(_) => format!("{}.xy", a()),
                        None => "uv".into(),
                    };
                    format!(
                        "    let n{node}_0 = textureSample(texture_{slot}, sampler_{slot}, {at});\n    let n{node}_1 = vec4<f32>(n{node}_0.a);\n"
                    )
                }
                MaterialNodeKind::Add => out(format!("{} + {}", a(), b())),
                MaterialNodeKind::Subtract => out(format!("{} - {}", a(), b())),
                MaterialNodeKind::Multiply => out(format!("{} * {}", a(), b())),
                MaterialNodeKind::Divide => {
                    // no infinities from a zero
                    out(format!(
                        "{} / select({1}, vec4<f32>(0.0001), abs({1}) < vec4<f32>(0.0001))",
                        a(),
                        b()
                    ))
                }
                MaterialNodeKind::Lerp => out(format!("mix({}, {}, {})", a(), b(), c())),
                MaterialNodeKind::Power => out(format!("pow(abs({}), {})", a(), b())),
                MaterialNodeKind::Min => out(format!("min({}, {})", a(), b())),
                MaterialNodeKind::Max => out(format!("max({}, {})", a(), b())),
                MaterialNodeKind::Saturate => out(format!("saturate({})", a())),
                MaterialNodeKind::OneMinus => out(format!("vec4<f32>(1.0) - {}", a())),
                MaterialNodeKind::Abs => out(format!("abs({})", a())),
                MaterialNodeKind::Sin => out(format!("sin({})", a())),
                MaterialNodeKind::Cos => out(format!("cos({})", a())),
                MaterialNodeKind::Fract => out(format!("fract({})", a())),
                MaterialNodeKind::Floor => out(format!("floor({})", a())),
                MaterialNodeKind::Dot => out(format!("vec4<f32>(dot({}, {}))", a(), b())),
                MaterialNodeKind::Length => out(format!("vec4<f32>(length({}))", a())),
                MaterialNodeKind::Normalize => out(format!("{0} / max(length({0}), 0.0001)", a())),
                MaterialNodeKind::Step => out(format!("step({}, {})", a(), b())),
                MaterialNodeKind::Smoothstep => {
                    out(format!("smoothstep({}, {}, {})", a(), b(), c()))
                }
                MaterialNodeKind::Fresnel => out(format!(
                    "vec4<f32>(pow(1.0 - saturate(dot(normal, toward)), max({}.x, 0.0)))",
                    a()
                )),
                MaterialNodeKind::Noise => {
                    let at = match self.link_into(node, 0) {
                        Some(_) => format!("{}.xy", a()),
                        None => "uv".into(),
                    };
                    out(format!("vec4<f32>(noise({at} * {}.x))", b()))
                }
                MaterialNodeKind::Split => {
                    let v = a();
                    format!(
                        "    let n{node}_0 = vec4<f32>({v}.x);\n    let n{node}_1 = vec4<f32>({v}.y);\n    let n{node}_2 = vec4<f32>({v}.z);\n    let n{node}_3 = vec4<f32>({v}.w);\n"
                    )
                }
                MaterialNodeKind::Combine => out(format!(
                    "vec4<f32>({}.x, {}.x, {}.x, {}.x)",
                    a(),
                    b(),
                    c(),
                    input(3)
                )),
            };
            source.push_str(&line);
        }
        source.push_str(ENDING);
        Ok(compiled)
    }

    /// Depth first, 1 while a node is being visited, 2 once done.
    fn visit(&self, node: u32, state: &mut [u8], order: &mut Vec<u32>) -> Result<(), GraphError> {
        match state[node as usize] {
            1 => return Err(GraphError::Loop(node)),
            2 => return Ok(()),
            _ => {}
        }
        state[node as usize] = 1;
        let inputs = self.nodes[node as usize].kind.info().inputs.len();
        for input in 0..inputs {
            if let Some(link) = self.link_into(node, input as u8) {
                self.visit(link.from, state, order)?;
            }
        }
        state[node as usize] = 2;
        order.push(node);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(kind: MaterialNodeKind) -> MaterialNode {
        MaterialNode {
            kind,
            position: Vec2::ZERO,
        }
    }

    /// Output 0, a texture tinted by a parameter into the base color.
    fn tinted() -> GraphMaterialDef {
        let mut graph = GraphMaterialDef::default();
        graph.nodes.push(node(MaterialNodeKind::Texture {
            texture: Some(AssetRef::new("textures/a.png")),
            data: false,
        }));
        graph.nodes.push(node(MaterialNodeKind::Parameter {
            name: "tint".into(),
            value: Vec4::new(1.0, 0.5, 0.5, 1.0),
        }));
        graph.nodes.push(node(MaterialNodeKind::Multiply));
        assert!(graph.connect(1, 0, 3, 0));
        assert!(graph.connect(2, 0, 3, 1));
        assert!(graph.connect(3, 0, 0, 0));
        graph
    }

    #[test]
    fn a_graph_becomes_a_shader_with_its_params_and_textures() {
        let compiled = tinted().compile().unwrap();
        assert_eq!(compiled.params, vec![Vec4::new(1.0, 0.5, 0.5, 1.0)]);
        assert_eq!(compiled.textures, vec![AssetRef::new("textures/a.png")]);
        assert!(
            compiled
                .source
                .contains("textureSample(texture_0, sampler_0, uv)")
        );
        assert!(compiled.source.contains("let n3_0 = n1_0 * n2_0;"));
        assert!(
            compiled
                .source
                .contains("pbr_input.material.base_color = vec4<f32>(n3_0.rgb")
        );
    }

    #[test]
    fn nodes_that_reach_nothing_are_left_out() {
        let mut graph = tinted();
        graph.nodes.push(node(MaterialNodeKind::Sin));
        let compiled = graph.compile().unwrap();
        assert!(!compiled.source.contains("sin("));
    }

    #[test]
    fn loops_are_refused() {
        let mut graph = tinted();
        assert!(!graph.connect(3, 0, 3, 1), "a node into itself");
        graph.nodes.push(node(MaterialNodeKind::Add));
        assert!(graph.connect(3, 0, 4, 0));
        assert!(!graph.connect(4, 0, 3, 0), "round through another");
        // one written by hand is found when compiled
        graph.links.push(MaterialLink {
            from: 4,
            output: 0,
            to: 2,
            input: 0,
        });
        graph
            .links
            .retain(|link| !(link.to == 3 && link.input == 1) || link.from != 2);
        graph.links.push(MaterialLink {
            from: 4,
            output: 0,
            to: 3,
            input: 1,
        });
        assert!(matches!(graph.compile(), Err(GraphError::Loop(_))));
    }

    #[test]
    fn a_new_link_replaces_the_one_into_the_same_input() {
        let mut graph = tinted();
        graph.nodes.push(node(MaterialNodeKind::Number(2.0)));
        assert!(graph.connect(4, 0, 3, 1));
        assert_eq!(graph.links.iter().filter(|link| link.to == 3).count(), 2);
        assert_eq!(graph.link_into(3, 1).unwrap().from, 4);
        let compiled = graph.compile().unwrap();
        assert!(
            compiled.params.is_empty(),
            "the parameter feeds nothing now"
        );
        assert!(compiled.source.contains("vec4<f32>(2.0)"));
    }

    #[test]
    fn a_link_from_a_missing_node_counts_as_none() {
        let mut graph = tinted();
        graph.links.retain(|link| link.to != 3);
        for (from, output) in [(99, 0), (2, 9)] {
            graph.links.push(MaterialLink {
                from,
                output,
                to: 3,
                input: 0,
            });
        }
        let compiled = graph.compile().unwrap();
        assert!(!compiled.source.contains("n99_0"));
        assert!(!compiled.source.contains("n2_9"));
    }

    #[test]
    fn removing_a_node_renumbers_the_links() {
        let mut graph = tinted();
        graph.remove(1);
        assert_eq!(graph.nodes.len(), 3);
        assert_eq!(
            graph.links,
            vec![
                MaterialLink {
                    from: 1,
                    output: 0,
                    to: 2,
                    input: 1
                },
                MaterialLink {
                    from: 2,
                    output: 0,
                    to: 0,
                    input: 0
                },
            ]
        );
        graph.compile().unwrap();
    }

    #[test]
    fn missing_textures_and_outputs_are_errors() {
        let mut graph = tinted();
        graph.nodes[1].kind = MaterialNodeKind::Texture {
            texture: None,
            data: false,
        };
        assert_eq!(graph.compile(), Err(GraphError::NoTexture(1)));
        graph.nodes.remove(0);
        assert_eq!(graph.compile(), Err(GraphError::NoOutput));
    }

    #[test]
    fn numbers_are_written_as_floats() {
        assert_eq!(number(1.0), "1.0");
        assert_eq!(number(-0.5), "-0.5");
        assert_eq!(number(1e20), "1e20");
        assert_eq!(number(f32::NAN), "0.0");
    }

    #[test]
    fn a_data_texture_is_marked_as_such() {
        let mut graph = tinted();
        if let MaterialNodeKind::Texture { data, .. } = &mut graph.nodes[1].kind {
            *data = true;
        }
        let compiled = graph.compile().unwrap();
        assert_eq!(compiled.data, vec![true]);
        assert_eq!(tinted().compile().unwrap().data, vec![false]);
    }
}
