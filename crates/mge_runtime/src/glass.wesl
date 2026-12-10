// shader of blended surfaces that mirror the screen, see glass.rs
//
// The standard surface, with the reflection of what is on screen laid over it
// where the camera has screen reflections.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};
@if(DEPTH_PREPASS && VIEW_TRANSMISSION_TEXTURE)
import mge_runtime::screen_reflection::{trace, mirrored};

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);

@if(DEPTH_PREPASS && VIEW_TRANSMISSION_TEXTURE) {
    let found = trace(in.world_position.xyz, pbr_input.N, in.position);
    out.color = mirrored(out.color, found, pbr_input.N, pbr_input.V, pbr_input.material.perceptual_roughness, 0.04);
}
    return out;
}
