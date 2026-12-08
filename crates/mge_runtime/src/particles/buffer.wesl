// particles: quads that face the camera, unlit. The mesh only says which
// corner of which particle a vertex is, see particles/mesh.rs for what the
// buffer carries.

import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::mesh_functions::get_world_from_local;
import bevy_pbr::render::view_transformations::position_world_to_clip;
@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping::tone_mapping;

struct Settings {
    // x: 1 when the particles add their light
    flags: vec4<f32>,
}

struct Particle {
    // xyz centre, w size
    place: vec4<f32>,
    color: vec4<f32>,
    // xyz velocity times the stretch, w rotation
    stretch: vec4<f32>,
    // left, top, right, bottom of the frame
    frame: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> settings: Settings;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var image: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var image_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<storage, read> particles: array<Particle>;

struct Vertex {
    @builtin(instance_index) instance: u32,
    // xy corner, z index of the particle
    @location(0) corner: vec3<f32>,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
}

@vertex
fn vertex(in: Vertex) -> VertexOutput {
    let particle = particles[u32(in.corner.z)];
    let world_from_local = get_world_from_local(in.instance);
    let center = (world_from_local * vec4(particle.place.xyz, 1.0)).xyz;
    let size = particle.place.w * length(world_from_local[0].xyz);
    let right = view.world_from_view[0].xyz;
    let up = view.world_from_view[1].xyz;
    let toward = view.world_from_view[2].xyz;

    var offset: vec3<f32>;
    let velocity = (world_from_local * vec4(particle.stretch.xyz, 0.0)).xyz;
    let speed = length(velocity);
    if speed > 0.00001 {
        // stretched along the velocity, still turned to the camera
        let along = velocity / speed;
        var side = cross(along, toward);
        let wide = length(side);
        if wide > 0.0001 {
            side = side / wide;
        } else {
            side = right;
        }
        offset = side * in.corner.x * size + along * in.corner.y * (size + speed);
    } else {
        let c = cos(particle.stretch.w);
        let s = sin(particle.stretch.w);
        let corner = in.corner.xy * size;
        offset = right * (corner.x * c - corner.y * s) + up * (corner.x * s + corner.y * c);
    }

    var out: VertexOutput;
    out.position = position_world_to_clip(center + offset);
    // the bottom of the frame is at the lower corners
    let across = in.corner.xy + 0.5;
    out.uv = vec2(
        mix(particle.frame.x, particle.frame.z, across.x),
        mix(particle.frame.w, particle.frame.y, across.y),
    );
    out.color = particle.color;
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
