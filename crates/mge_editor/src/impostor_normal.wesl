// draws the normals of a model instead of its colours, for the pictures of an impostor
//
// params: base alpha, alpha cutoff

import bevy_pbr::render::forward_io::{VertexOutput, FragmentOutput};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var mask_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var mask_sampler: sampler;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var alpha = params.x;
    @if(VERTEX_UVS_A) {
        alpha *= textureSample(mask_texture, mask_sampler, in.uv).a;
    }
    if alpha < params.y {
        discard;
    }
    var normal = normalize(in.world_normal);
    if !is_front {
        normal = -normal;
    }
    var out: FragmentOutput;
    out.color = vec4<f32>(normal * 0.5 + 0.5, 1.0);
    return out;
}
