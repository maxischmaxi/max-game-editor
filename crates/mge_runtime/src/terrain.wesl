// shader of terrain tiles, blends up to eight layers by the weights of the vertices
//
// color[i]:   tint of layer i, repeats per world unit
// surface[i]: roughness, metallic
//
// The texture arrays hold one slice per layer: base color, normal and
// occlusion (r) / roughness (g) / metallic (b). Layers are projected from above.

import bevy_pbr::render::{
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

const LAYERS: u32 = 8u;

struct Params {
    color: array<vec4<f32>, 8>,
    surface: array<vec4<f32>, 8>,
    // x: a layer has a normal map, y: a layer has a surface map, z: weight weak layers lose
    flags: vec4<f32>,
    // where the texture of a layer starts for the origin of the scene, two layers each
    shift: array<vec4<f32>, 4>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: Params;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var color_texture: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var color_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var normal_texture: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var normal_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var surface_texture: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var surface_sampler: sampler;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    // fades the mesh in and out between detail levels
@if(VISIBILITY_RANGE_DITHER) {
    visibility_range_dither(in.position, in.visibility_range_dither);
}
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    var weights: array<f32, 8>;
    weights[0] = 1.0;
@if(VERTEX_COLORS) {
    weights[0] = in.color.r;
    weights[1] = in.color.g;
    weights[2] = in.color.b;
    weights[3] = in.color.a;
}
@if(VERTEX_UVS_A) {
    weights[4] = in.uv.x;
    weights[5] = in.uv.y;
}
@if(VERTEX_UVS_B) {
    weights[6] = in.uv_b.x;
    weights[7] = in.uv_b.y;
}

    let position = in.world_position.xz;
    let ddx = dpdx(position);
    let ddy = dpdy(position);

    var total = 0.0;
    var color = vec3<f32>(0.0);
    var tangent_normal = vec3<f32>(0.0);
    var occlusion = 0.0;
    var roughness = 0.0;
    var metallic = 0.0;
    for (var layer = 0u; layer < LAYERS; layer++) {
        // flags.z trims weak layers, the rest takes over smoothly
        let weight = weights[layer] - params.flags.z;
        if weight < 0.004 {
            continue;
        }
        let scale = params.color[layer].a;
        let pair = params.shift[layer / 2u];
        let start = select(pair.zw, pair.xy, layer % 2u == 0u);
        let uv = position * scale + start;
        let albedo = textureSampleGrad(color_texture, color_sampler, uv, layer, ddx * scale, ddy * scale);
        color += albedo.rgb * params.color[layer].rgb * weight;
        if params.flags.w > 0.5 {
            // one read: the normal with roughness in blue and occlusion in alpha
            let data = textureSampleGrad(normal_texture, normal_sampler, uv, layer, ddx * scale, ddy * scale);
            tangent_normal += vec3<f32>(data.rg * 2.0 - 1.0, 1.0) * weight;
            occlusion += data.a * weight;
            roughness += data.b * params.surface[layer].x * weight;
            metallic += params.surface[layer].y * weight;
            total += weight;
            continue;
        }
        // arrays no layer fills are never read
        if params.flags.x > 0.5 {
            let bump = textureSampleGrad(normal_texture, normal_sampler, uv, layer, ddx * scale, ddy * scale);
            tangent_normal += (bump.rgb * 2.0 - 1.0) * weight;
        } else {
            tangent_normal += vec3<f32>(0.0, 0.0, 1.0) * weight;
        }
        var packed = vec3<f32>(1.0);
        if params.flags.y > 0.5 {
            packed = textureSampleGrad(surface_texture, surface_sampler, uv, layer, ddx * scale, ddy * scale).rgb;
        }
        occlusion += packed.r * weight;
        roughness += packed.g * params.surface[layer].x * weight;
        metallic += packed.b * params.surface[layer].y * weight;
        total += weight;
    }
    if total <= 0.0 {
        total = 1.0;
        color = params.color[0].rgb;
        tangent_normal = vec3<f32>(0.0, 0.0, 1.0);
        occlusion = 1.0;
        roughness = params.surface[0].x;
        metallic = params.surface[0].y;
    }
    let inverse = 1.0 / total;

    // u runs along x and v along z, the detail bends the normal of the ground
    let detail = tangent_normal * inverse;
    let ground = normalize(in.world_normal);
    pbr_input.N = normalize(vec3<f32>(ground.x + detail.x, ground.y, ground.z - detail.y));

    pbr_input.material.base_color = vec4<f32>(color * inverse, 1.0);
    pbr_input.material.perceptual_roughness = clamp(roughness * inverse, 0.089, 1.0);
    pbr_input.material.metallic = saturate(metallic * inverse);
    pbr_input.diffuse_occlusion = min(pbr_input.diffuse_occlusion, vec3<f32>(occlusion * inverse));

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
