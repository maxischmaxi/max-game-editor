// Vertex stage of what sways in the wind for the passes before the picture
// and for the shadows, see wind.wesl.

import bevy_pbr::{
    prepass::io::{Vertex, VertexOutput, decompress_vertex},
    render::{
        mesh_functions,
        mesh_view_bindings::view,
        view_transformations::position_world_to_clip,
    },
};
import bevy_render::globals::Globals;

// where these passes have the time
@group(0) @binding(1) var<uniform> globals: Globals;

struct Wind {
    // the height above the foot of the object, as a part of its whole height:
    // dot(plane.xyz, position) + plane.w, in the space of the mesh
    plane: vec4<f32>,
    // xy: where the wind blows to in x and z, z: the way of the top in a fresh
    // breeze as a part of the height, w: gusts
    blow: vec4<f32>,
    // x: strength of the wind, y: where the swaying starts to fade, z: where
    // it ends, w: 1 for grass, whose height and size each vertex carries in
    // its second uv: x the height of its blade, y how high up it is on it
    reach: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> wind: Wind;

// How far the wind pushes a vertex, `height` is how high up its object it is
// from 0 to 1, `world` where it stands still, `tall` how tall its object is
// in the world.
fn sway(height: f32, world: vec3<f32>, tall: f32, time: f32) -> vec3<f32> {
    let far = distance(view.lod_view_world_position, world);
    let near = 1.0 - smoothstep(wind.reach.y, wind.reach.z, far);
    let strength = wind.reach.x * near;
    if (strength <= 0.0 || height <= 0.0) {
        return vec3(0.0);
    }
    let heading = wind.blow.xy;
    let along = dot(world.xz, heading);
    let across = dot(world.xz, vec2(-heading.y, heading.x));
    // waves that run with the wind over the map
    let pace = 0.6 + 0.4 * strength;
    let wave = sin(along * 0.11 - time * 1.7 * pace + across * 0.05);
    let gust = sin(along * 0.023 - time * 0.43 * pace) * sin(across * 0.031 + time * 0.29);
    let push = 0.45 + 0.3 * wave + wind.blow.w * 0.6 * gust;
    // leaves and blades tremble
    let tremble = sin(time * 6.3 * pace + along * 1.9 + world.y * 2.3)
        * cos(time * 4.1 * pace + across * 2.3);
    // bends like a rod held at its foot
    let bend = height * height;
    let way = wind.blow.z * tall * strength * bend;
    let flat = heading * way * push + vec2(-heading.y, heading.x) * way * 0.12 * tremble;
    // what leans over gets lower
    let drop = -way * 0.25 * push * push * height;
    return vec3(flat.x, drop, flat.y);
}

@vertex
fn vertex(vertex_in: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let vertex = decompress_vertex(vertex_in, vertex_in.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(vertex_in.instance_index);
    // the plane is as long as one over the height of the object in its mesh
    let up = wind.plane.xyz / max(dot(wind.plane.xyz, wind.plane.xyz), 1.0e-12);
    var tall = length((world_from_local * vec4(up, 0.0)).xyz);
    var height = clamp(dot(wind.plane.xyz, vertex.position) + wind.plane.w, 0.0, 1.0);
@if(VERTEX_UVS_B) {
    if (wind.reach.w > 0.5) {
        tall = vertex.uv_b.x;
        height = vertex.uv_b.y;
    }
}

    let still = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    out.world_position = vec4(still.xyz + sway(height, still.xyz, tall, globals.time), still.w);
    out.position = position_world_to_clip(out.world_position.xyz);
@if(UNCLIPPED_DEPTH_ORTHO_EMULATION) {
    out.unclipped_depth = out.position.z;
    out.position.z = min(out.position.z, 1.0);
}

@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_UVS_B)
    out.uv_b = vertex.uv_b;

@if(NORMAL_PREPASS_OR_DEFERRED_PREPASS) {
@if(VERTEX_NORMALS)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex.normal,
        vertex_in.instance_index
    );
@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(
        world_from_local,
        vertex.tangent,
        vertex_in.instance_index
    );
}

@if(VERTEX_COLORS)
    out.color = vertex.color;

@if(MOTION_VECTOR_PREPASS) {
    let before = mesh_functions::mesh_position_local_to_world(
        mesh_functions::get_previous_world_from_local(vertex_in.instance_index),
        vec4<f32>(vertex.position, 1.0)
    );
    out.previous_world_position = vec4(
        before.xyz + sway(height, before.xyz, tall, globals.time - globals.delta_time),
        before.w
    );
}

@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = vertex_in.instance_index;

@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_in.instance_index, world_from_local[3]);

    return out;
}
