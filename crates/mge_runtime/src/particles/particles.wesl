// particles: quads that face the camera, unlit, see particles/mesh.rs for
// what the vertices carry.

import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::mesh_functions::get_world_from_local;
import bevy_pbr::render::view_transformations::position_world_to_clip;
@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping::tone_mapping;

struct Settings {
    // x: 1 when the particles add their light
    flags: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> settings: Settings;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var image: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var image_sampler: sampler;

struct Vertex {
    @builtin(instance_index) instance: u32,
    // centre of the particle
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    // xy corner, z size, w rotation
    @location(3) particle: vec4<f32>,
    @location(4) stretch: vec3<f32>,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
}

@vertex
fn vertex(in: Vertex) -> VertexOutput {
    let world_from_local = get_world_from_local(in.instance);
    let center = (world_from_local * vec4(in.position, 1.0)).xyz;
    let size = in.particle.z * length(world_from_local[0].xyz);
    let right = view.world_from_view[0].xyz;
    let up = view.world_from_view[1].xyz;
    let toward = view.world_from_view[2].xyz;

    var offset: vec3<f32>;
    let velocity = (world_from_local * vec4(in.stretch, 0.0)).xyz;
    let speed = length(velocity);
    if speed > 0.00001 {
        // long along the way it flies
        let along = velocity / speed;
        var side = cross(along, toward);
        let width = length(side);
        if width > 0.0001 {
            side = side / width;
        } else {
            side = right;
        }
        offset = side * in.particle.x * size + along * in.particle.y * (size + speed);
    } else {
        let c = cos(in.particle.w);
        let s = sin(in.particle.w);
        let corner = in.particle.xy * size;
        offset = right * (corner.x * c - corner.y * s) + up * (corner.x * s + corner.y * c);
    }

    var out: VertexOutput;
    out.position = position_world_to_clip(center + offset);
    out.uv = in.uv;
    out.color = in.color;
    return out;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    var color = textureSample(image, image_sampler, in.uv) * in.color;
@if(TONEMAP_IN_SHADER) {
    color = tone_mapping(color, view.color_grading);
}
    // added light is premultiplied with no cover of its own
    let add = settings.flags.x;
    return vec4(color.rgb * mix(1.0, color.a, add), color.a * (1.0 - add));
}
