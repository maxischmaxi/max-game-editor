// template for custom material shaders
//
// params.values[i] is the i-th parameter of the material (up to 16),
// texture_0..texture_3 are its textures in the order of the material.
//
// MGE_BAKE is defined while the editor draws the pictures of an impostor.
// Leave out what moves with time there, the pictures show the model at rest:
//
// @if(!MGE_BAKE) {
//     color *= 0.5 + 0.5 * sin(globals.time);
// }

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

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    // fades the mesh in and out between detail levels
@if(VISIBILITY_RANGE_DITHER) {
    visibility_range_dither(in.position, in.visibility_range_dither);
}
    // the standard material the shader sits on
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    // example: tint the base color with the first parameter
    pbr_input.material.base_color *= vec4<f32>(params.values[0].rgb, 1.0);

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
