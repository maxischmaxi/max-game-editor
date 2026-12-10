// shader of water surfaces
//
// shore: depth range, foam width, edge fade, whether the depth is read
// waves: scale, strength, speed, bob height
// flow:  x, y direction of the waves on the ground, z: there is a normal map
//
// The colour runs from shallow to deep by how much water lies in front of
// what is behind it. That needs the depth prepass of the camera, without it
// the water has its deep colour.
//
// With screen reflections the water is drawn in the transmissive pass, which
// hands it a copy of the lit scene: a ray along the reflection runs through
// the depth of the camera and takes the colour of what it meets.

import bevy_pbr::render::{
    mesh_functions,
    mesh_view_bindings::globals,
    forward_io::{Vertex, VertexOutput, FragmentOutput, decompress_vertex},
    view_transformations::{position_world_to_clip, depth_ndc_to_view_z},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};
@if(DEPTH_PREPASS)
import bevy_pbr::prepass::utils::prepass_depth;
@if(DEPTH_PREPASS && VIEW_TRANSMISSION_TEXTURE)
import mge_runtime::screen_reflection::{trace, mirrored};

struct Params {
    shallow: vec4<f32>,
    deep: vec4<f32>,
    foam: vec4<f32>,
    shore: vec4<f32>,
    waves: vec4<f32>,
    flow: vec4<f32>,
    // x, y: where the origin of the scene lies on the ground of the world
    origin: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: Params;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var normal_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var normal_sampler: sampler;

const TAU: f32 = 6.2831853;

// how far the surface is lifted at a place
fn bob(place: vec2<f32>) -> f32 {
    let reach = TAU / max(params.waves.x, 0.01) * 0.25;
    let time = globals.time * max(params.waves.z, 0.0) * 4.0;
    let swell = sin(place.x * reach + time) + sin(place.y * reach * 1.3 - time * 0.8);
    return params.waves.w * 0.5 * swell;
}

@vertex
fn vertex(vertex_in: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let vertex = decompress_vertex(vertex_in, vertex_in.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(vertex_in.instance_index);

@if(VERTEX_NORMALS)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(vertex.normal, vertex_in.instance_index);

    var world = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    world.y += bob(world.xz + params.origin.xy);
    out.world_position = world;
    out.position = position_world_to_clip(world.xyz);

@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = vertex_in.instance_index;
@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_in.instance_index, world_from_local[3]);

    return out;
}

// slope of one train of waves
fn train(place: vec2<f32>, pixel: f32, turn: f32, reach: f32, pace: f32, share: f32) -> vec2<f32> {
    let flow = params.flow.xy;
    let heading = normalize(flow + vec2<f32>(-flow.y, flow.x) * turn);
    let phase = (dot(heading, place) - globals.time * params.waves.z * pace) * reach;
    // waves finer than a pixel only flicker
    return heading * share * cos(phase) * saturate(1.5 - pixel * reach);
}

// slope of the surface along x and z
fn slope(place: vec2<f32>, pixel: f32) -> vec2<f32> {
    let scale = max(params.waves.x, 0.01);
    if params.flow.z > 0.5 {
        let drift = params.flow.xy * fract(globals.time * params.waves.z / scale);
        let first = textureSample(normal_texture, normal_sampler, place / scale - drift).xy;
        let second = textureSample(normal_texture, normal_sampler, place.yx / scale * 1.7 + drift).xy;
        return -(first + second - 1.0);
    }
    let reach = TAU / scale;
    var sum = train(place, pixel, 0.35, reach, 1.0, 0.4);
    sum += train(place, pixel, -0.6, reach * 1.9, 1.3, 0.3);
    sum += train(place, pixel, 1.2, reach * 3.7, 0.8, 0.2);
    sum += train(place, pixel, -1.7, reach * 6.1, 1.6, 0.1);
    return sum;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    let place = in.world_position.xz + params.origin.xy;

    let pixel = length(fwidth(place));
    let tilt = slope(place, pixel) * params.waves.y;
    let normal = normalize(vec3<f32>(-tilt.x, 1.0, -tilt.y));
    pbr_input.N = normal;
    pbr_input.world_normal = normal;

    // metres of water in front of what lies behind
    var thickness = -1.0;
@if(DEPTH_PREPASS) {
    let behind = depth_ndc_to_view_z(prepass_depth(in.position, 0u));
    thickness = max(depth_ndc_to_view_z(in.position.z) - behind, 0.0);
}

    var color = vec4<f32>(params.deep.rgb, 0.85);
    if thickness >= 0.0 && params.shore.w > 0.5 {
        let depth = saturate(thickness / max(params.shore.x, 0.001));
        color = mix(params.shallow, params.deep, depth);
        // bands that run to the shore
        let width = max(params.shore.y, 0.0001);
        let rim = 1.0 - smoothstep(0.0, width, thickness);
        let bands = sin(thickness / width * 9.0 + globals.time * 2.0 + sin(place.x * 1.3 + place.y * 1.7) * 2.0);
        let foam = rim * saturate(0.55 + 0.45 * bands + rim * 0.6) * params.foam.a * step(0.0001, params.shore.y);
        color = vec4<f32>(mix(color.rgb, params.foam.rgb, foam), max(color.a, foam));
        color.a *= smoothstep(0.0, max(params.shore.z, 0.0001), thickness);
    }
    pbr_input.material.base_color = color;

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);

@if(DEPTH_PREPASS && VIEW_TRANSMISSION_TEXTURE) {
    let found = trace(in.world_position.xyz, normal, in.position);
    out.color = mirrored(out.color, found, normal, pbr_input.V, pbr_input.material.perceptual_roughness, 0.02);
}
    return out;
}
