// shader of standard materials with variation, triplanar mapping or detail textures
//
// It samples the textures itself, the standard material below it has none.
//
// values[0]: stochastic on, patches per tile, macro strength, macro frequency
// values[1]: uv matrix
// values[2]: uv translation, stochastic blend exponent, dithered on
// values[3]: triplanar on, triplanar blend exponent, detail color strength, detail normal strength
// values[4]: detail tiling, detail fade distance, bits of the textures that are set
//
// textures: base color, emissive, metallic roughness, occlusion, normal, detail color, detail normal

import bevy_pbr::render::{
    mesh_view_bindings::view,
    pbr_types,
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
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};
@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;

struct Params {
    values: array<vec4<f32>, 16>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: Params;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var base_color_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var base_color_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var emissive_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var emissive_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var metallic_roughness_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var metallic_roughness_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var occlusion_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(108) var occlusion_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(109) var normal_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(110) var normal_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(111) var detail_color_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(112) var detail_color_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(113) var detail_normal_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(114) var detail_normal_sampler: sampler;

const HAS_BASE_COLOR: u32 = 1u;
const HAS_EMISSIVE: u32 = 2u;
const HAS_METALLIC_ROUGHNESS: u32 = 4u;
const HAS_OCCLUSION: u32 = 8u;
const HAS_NORMAL: u32 = 16u;
const HAS_DETAIL_COLOR: u32 = 32u;
const HAS_DETAIL_NORMAL: u32 = 64u;

// linear value of the mid gray that leaves the base color unchanged
const DETAIL_NEUTRAL: f32 = 0.21404;

// what the textures say about one point, the normal is in tangent space
struct Texel {
    color: vec4<f32>,
    emissive: vec3<f32>,
    roughness: f32,
    metallic: f32,
    occlusion: f32,
    normal: vec3<f32>,
}

fn hash2(p: vec2<f32>) -> vec2<f32> {
    let q = vec2<f32>(dot(p, vec2<f32>(127.1, 311.7)), dot(p, vec2<f32>(269.5, 183.3)));
    return fract(sin(q) * 43758.5453);
}

fn hash3(p: vec3<f32>) -> f32 {
    return fract(sin(dot(p, vec3<f32>(127.1, 311.7, 74.7))) * 43758.5453);
}

fn value_noise(p: vec3<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let t = f * f * (3.0 - 2.0 * f);
    let x00 = mix(hash3(cell), hash3(cell + vec3<f32>(1.0, 0.0, 0.0)), t.x);
    let x10 = mix(hash3(cell + vec3<f32>(0.0, 1.0, 0.0)), hash3(cell + vec3<f32>(1.0, 1.0, 0.0)), t.x);
    let x01 = mix(hash3(cell + vec3<f32>(0.0, 0.0, 1.0)), hash3(cell + vec3<f32>(1.0, 0.0, 1.0)), t.x);
    let x11 = mix(hash3(cell + vec3<f32>(0.0, 1.0, 1.0)), hash3(cell + vec3<f32>(1.0, 1.0, 1.0)), t.x);
    return mix(mix(x00, x10, t.y), mix(x01, x11, t.y), t.z);
}

// noise that turns blend weights into a pick per pixel
fn dither(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

// index of the weight a random number between 0 and 1 falls on
fn pick(weights: vec3<f32>, random: f32) -> u32 {
    let sum = weights.x + weights.y + weights.z;
    let at = random * sum;
    if at < weights.x {
        return 0u;
    }
    if at < weights.x + weights.y {
        return 1u;
    }
    return 2u;
}

fn has(bit: u32) -> bool {
    return (u32(params.values[4].w) & bit) != 0u;
}

// one read of every main texture, the gradients keep the mip level
// independent of the shift
fn read(uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> Texel {
    var texel: Texel;
    texel.color = vec4<f32>(1.0);
    texel.emissive = vec3<f32>(1.0);
    texel.roughness = 1.0;
    texel.metallic = 1.0;
    texel.occlusion = 1.0;
    texel.normal = vec3<f32>(0.0, 0.0, 1.0);
    if has(HAS_BASE_COLOR) {
        texel.color = textureSampleGrad(base_color_texture, base_color_sampler, uv, ddx, ddy);
    }
    if has(HAS_EMISSIVE) {
        texel.emissive = textureSampleGrad(emissive_texture, emissive_sampler, uv, ddx, ddy).rgb;
    }
    if has(HAS_METALLIC_ROUGHNESS) {
        let packed = textureSampleGrad(
            metallic_roughness_texture, metallic_roughness_sampler, uv, ddx, ddy,
        );
        texel.roughness = packed.g;
        texel.metallic = packed.b;
    }
    if has(HAS_OCCLUSION) {
        texel.occlusion = textureSampleGrad(occlusion_texture, occlusion_sampler, uv, ddx, ddy).r;
    }
    if has(HAS_NORMAL) {
        texel.normal = textureSampleGrad(normal_texture, normal_sampler, uv, ddx, ddy).rgb * 2.0 - 1.0;
    }
    return texel;
}

fn scaled(texel: Texel, weight: f32) -> Texel {
    var out: Texel;
    out.color = texel.color * weight;
    out.emissive = texel.emissive * weight;
    out.roughness = texel.roughness * weight;
    out.metallic = texel.metallic * weight;
    out.occlusion = texel.occlusion * weight;
    out.normal = texel.normal * weight;
    return out;
}

// Drops parts that barely show, so their textures need not be read.
fn trimmed(weights: vec3<f32>) -> vec3<f32> {
    let kept = max(weights - vec3<f32>(0.02), vec3<f32>(0.0));
    return kept / (kept.x + kept.y + kept.z);
}

fn sum(a: Texel, b: Texel) -> Texel {
    var out: Texel;
    out.color = a.color + b.color;
    out.emissive = a.emissive + b.emissive;
    out.roughness = a.roughness + b.roughness;
    out.metallic = a.metallic + b.metallic;
    out.occlusion = a.occlusion + b.occlusion;
    out.normal = a.normal + b.normal;
    return out;
}

// the textures at `uv`, with the repetition hidden and the detail laid over it
fn surface(uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>, fade: f32, random: f32) -> Texel {
    var texel: Texel;
    if params.values[0].x > 0.5 {
        // every corner of a triangle grid shifts the textures by its own random amount
        let skewed = mat2x2<f32>(1.0, 0.0, -0.57735027, 1.15470054) * (uv * params.values[0].y);
        let base = floor(skewed);
        let f = fract(skewed);
        let z = 1.0 - f.x - f.y;
        var weights: vec3<f32>;
        var corners: array<vec2<f32>, 3>;
        if z > 0.0 {
            weights = vec3<f32>(z, f.y, f.x);
            corners[0] = base;
            corners[1] = base + vec2<f32>(0.0, 1.0);
            corners[2] = base + vec2<f32>(1.0, 0.0);
        } else {
            weights = vec3<f32>(-z, 1.0 - f.y, 1.0 - f.x);
            corners[0] = base + vec2<f32>(1.0, 1.0);
            corners[1] = base + vec2<f32>(1.0, 0.0);
            corners[2] = base + vec2<f32>(0.0, 1.0);
        }
        weights = pow(weights, vec3<f32>(params.values[2].z));
        weights = weights / (weights.x + weights.y + weights.z);
        if params.values[2].w > 0.5 {
            texel = read(uv + hash2(corners[pick(weights, random)]), ddx, ddy);
        } else {
            weights = trimmed(weights);
            for (var corner = 0u; corner < 3u; corner++) {
                if weights[corner] > 0.0 {
                    let part = read(uv + hash2(corners[corner]), ddx, ddy);
                    texel = sum(texel, scaled(part, weights[corner]));
                }
            }
        }
    } else {
        texel = read(uv, ddx, ddy);
    }

    if fade > 0.0 {
        let tiling = params.values[4].xy;
        let detail_uv = uv * tiling;
        if has(HAS_DETAIL_COLOR) {
            let detail = textureSampleGrad(
                detail_color_texture, detail_color_sampler, detail_uv, ddx * tiling, ddy * tiling,
            ).rgb;
            let strength = params.values[3].z * fade;
            texel.color = vec4<f32>(
                texel.color.rgb * mix(vec3<f32>(1.0), detail / DETAIL_NEUTRAL, strength),
                texel.color.a,
            );
        }
        if has(HAS_DETAIL_NORMAL) {
            let detail = textureSampleGrad(
                detail_normal_texture, detail_normal_sampler, detail_uv, ddx * tiling, ddy * tiling,
            ).rgb * 2.0 - 1.0;
            let strength = params.values[3].w * fade;
            texel.normal = vec3<f32>(texel.normal.xy + detail.xy * strength, texel.normal.z);
        }
    }
    return texel;
}

// uv of a world position seen along one axis
fn projected(p: vec3<f32>, axis: u32) -> vec2<f32> {
    if axis == 0u {
        return vec2<f32>(p.z, -p.y);
    }
    if axis == 1u {
        return vec2<f32>(p.x, p.z);
    }
    return vec2<f32>(p.x, -p.y);
}

// bends the surface normal by a tangent space normal of that projection
fn projected_normal(n: vec3<f32>, t: vec3<f32>, axis: u32) -> vec3<f32> {
    if axis == 0u {
        return vec3<f32>(n.x, n.y + t.y, n.z + t.x);
    }
    if axis == 1u {
        return vec3<f32>(n.x + t.x, n.y, n.z - t.y);
    }
    return vec3<f32>(n.x + t.x, n.y + t.y, n.z);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    // fades the mesh in and out between detail levels
@if(VISIBILITY_RANGE_DITHER) {
    visibility_range_dither(in.position, in.visibility_range_dither);
}
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    let matrix = mat2x2<f32>(params.values[1].xy, params.values[1].zw);
    let translation = params.values[2].xy;
    let dithered = params.values[2].w > 0.5;
    let random = dither(in.position.xy);
    // a second, unrelated number for the second pick
    let random_b = dither(in.position.yx + vec2<f32>(47.0, 17.0));

    var normal = normalize(in.world_normal);
    let double_sided =
        (pbr_input.material.flags & pbr_types::STANDARD_MATERIAL_FLAGS_DOUBLE_SIDED_BIT) != 0u;
    if double_sided && !is_front {
        normal = -normal;
    }

    var fade = 1.0;
    if params.values[4].z > 0.0 {
        let distance = length(view.world_position.xyz - in.world_position.xyz);
        fade = saturate(1.0 - distance / params.values[4].z);
    }

    var texel: Texel;
    var bent = normal;
    if params.values[3].x > 0.5 {
        let p = in.world_position.xyz;
        let dpdx = dpdx(p);
        let dpdy = dpdy(p);
        var weights = pow(abs(normal), vec3<f32>(params.values[3].y));
        weights = weights / (weights.x + weights.y + weights.z);
        if dithered {
            let axis = pick(weights, random_b);
            texel = surface(
                matrix * projected(p, axis) + translation,
                matrix * projected(dpdx, axis),
                matrix * projected(dpdy, axis),
                fade,
                random,
            );
            bent = projected_normal(normal, texel.normal, axis);
        } else {
            bent = vec3<f32>(0.0);
            weights = trimmed(weights);
            for (var axis = 0u; axis < 3u; axis++) {
                if weights[axis] <= 0.0 {
                    continue;
                }
                let side = surface(
                    matrix * projected(p, axis) + translation,
                    matrix * projected(dpdx, axis),
                    matrix * projected(dpdy, axis),
                    fade,
                    random,
                );
                texel = sum(texel, scaled(side, weights[axis]));
                bent += projected_normal(normal, side.normal, axis) * weights[axis];
            }
        }
    } else {
        var uv = vec2<f32>(0.0);
@if(VERTEX_UVS_A) {
        uv = matrix * in.uv + translation;
}
        texel = surface(uv, dpdx(uv), dpdy(uv), fade, random);
@if(VERTEX_TANGENTS) {
        // the same frame bevy builds for its own normal maps
        let tangent = in.world_tangent.xyz;
        let bitangent = in.world_tangent.w * cross(in.world_normal, tangent);
        var t = texel.normal;
        if double_sided && !is_front {
            t = vec3<f32>(-t.xy, t.z);
        }
        bent = t.x * tangent + t.y * bitangent + t.z * normal;
}
    }
    pbr_input.N = normalize(bent);

    pbr_input.material.base_color *= texel.color;
    pbr_input.material.emissive = vec4<f32>(
        pbr_input.material.emissive.rgb * texel.emissive,
        pbr_input.material.emissive.a,
    );
    pbr_input.material.perceptual_roughness *= texel.roughness;
    pbr_input.material.metallic *= texel.metallic;
    pbr_input.diffuse_occlusion = min(pbr_input.diffuse_occlusion, vec3<f32>(texel.occlusion));

    // large patches of slightly different brightness
    if params.values[0].z > 0.0 {
        let p = in.world_position.xyz * params.values[0].w;
        let noise = value_noise(p) * 0.65 + value_noise(p * 2.7 + 13.0) * 0.35;
        let factor = mix(1.0, 0.5 + noise, params.values[0].z);
        pbr_input.material.base_color = vec4<f32>(
            pbr_input.material.base_color.rgb * factor,
            pbr_input.material.base_color.a,
        );
    }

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
