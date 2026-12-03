// diagonal stripes in world space, lit like a standard material
//
// params: 0 = color a, 1 = color b, 2.x = stripes per meter

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
};
@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;

struct Params {
    values: array<vec4<f32>, 16>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: Params;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    // fades the mesh in and out between detail levels
@if(VISIBILITY_RANGE_DITHER) {
    visibility_range_dither(in.position, in.visibility_range_dither);
}
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    let position = in.world_position.xyz;
    let band = fract((position.y + position.x * 0.5) * params.values[2].x);
    let color = mix(params.values[0], params.values[1], step(0.5, band));
    pbr_input.material.base_color = vec4<f32>(color.rgb, 1.0);

    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
    );

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
