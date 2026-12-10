// template for a sky shader of your own
//
// drawn behind everything on a triangle covering the screen. `sky` holds what
// the map defines and where suns and moons stand right now, sky.params[i] is
// the i-th parameter of the sky shader (up to 8), texture_0 and texture_1 are
// its textures.

import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::utils::coords_to_viewport_uv;
@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping::{tone_mapping, screen_space_dither};

// exposure of a camera left at its defaults
const BASE_EXPOSURE: f32 = 0.001002;

struct Body {
    // xyz towards the body, w angular radius
    direction: vec4<f32>,
    // rgb color, w brightness of the disc
    color: vec4<f32>,
    // x style, y phase, z glow, w index
    shape: vec4<f32>,
}

struct Sky {
    // x seconds, starting over every 51200, y hour, z day factor, w twilight
    time: vec4<f32>,
    // xyz towards the first sun, w 1 if there is one
    sun: vec4<f32>,
    // x day style, y night style, z number of bodies, w brightness of the day
    styles: vec4<f32>,
    // w haze
    day_zenith: vec4<f32>,
    day_horizon: vec4<f32>,
    day_ground: vec4<f32>,
    sunset_tint: vec4<f32>,
    night_zenith: vec4<f32>,
    night_horizon: vec4<f32>,
    night_tint_a: vec4<f32>,
    night_tint_b: vec4<f32>,
    // x intensity, y scale, z detail, w seed
    night: vec4<f32>,
    // how far the gas of the night drifted, xy the far and zw the near layer
    // (x and z of the ground): the bits of hundredths of drift times scale,
    // within 256, in fixed point with 22 bits behind it (`shifted` in sky.wesl)
    night_drift_a: vec4<f32>,
    // xy drift of the gas between both layers, z phase of its turbulence, the
    // same fixed point
    night_drift_b: vec4<f32>,
    // x density, y size, z size variation, w brightness
    stars_a: vec4<f32>,
    // x twinkle, y color variation, z seed
    stars_b: vec4<f32>,
    // x coverage, y softness, z scale, w 1 if on
    clouds_a: vec4<f32>,
    // rgb color
    clouds_b: vec4<f32>,
    // xy drift in the plane of the noise and z phase of the changing shapes,
    // both within the 256 cells after which the cloud noise repeats; w wind
    // direction
    clouds_c: vec4<f32>,
    // darkness, stretch, detail, 1 when the sky draws them itself
    clouds_d: vec4<f32>,
    // rgb lower color, w intensity, 0 is off
    aurora_a: vec4<f32>,
    // rgb upper color, w height
    aurora_b: vec4<f32>,
    // x phase of the waves in the fixed point of night_drift_a, y scale,
    // z shimmer, w pulse
    aurora_c: vec4<f32>,
    // xy drift, the same fixed point
    aurora_d: vec4<f32>,
    // x per minute, 0 is off, y length, z speed, w brightness
    meteors: vec4<f32>,
    // world to the turning star sphere
    celestial: mat4x4<f32>,
    bodies: array<Body, 8>,
    // free values of a custom shader
    params: array<vec4<f32>, 8>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> sky: Sky;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var texture_0: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var sampler_0: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var texture_1: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var sampler_1: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
}

@vertex
fn vertex(@location(0) position: vec3<f32>) -> VertexOutput {
    // on the far plane, behind everything
    return VertexOutput(vec4(position.xy, 0.0, 1.0));
}

fn view_ray(position: vec2<f32>) -> vec3<f32> {
    let uv = coords_to_viewport_uv(position, view.main_pass_viewport);
    let clip = vec4(uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 1.0, 1.0);
    let at = view.view_from_clip * clip;
    let direction = at.xyz / at.w;
    return normalize((view.world_from_view * vec4(direction, 0.0)).xyz);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // world direction this pixel looks along
    let ray = view_ray(in.position.xy);
    let up = max(ray.y, 0.0);

    let day = mix(sky.day_horizon.rgb, sky.day_zenith.rgb, pow(up, 0.5)) * sky.styles.w;
    let night = mix(sky.night_horizon.rgb, sky.night_zenith.rgb, pow(up, 0.5));
    var color = mix(night, day, sky.time.z);

    // a plain disc for every sun and moon
    let count = i32(sky.styles.z);
    for (var i = 0; i < count; i++) {
        let body = sky.bodies[i];
        let angle = acos(clamp(dot(ray, body.direction.xyz), -1.0, 1.0));
        color += body.color.rgb * body.color.w * smoothstep(body.direction.w, body.direction.w * 0.9, angle);
    }

    var out = vec4(color * view.exposure / BASE_EXPOSURE, 1.0);
@if(TONEMAP_IN_SHADER) {
    out = tone_mapping(out, view.color_grading);
@if(DEBAND_DITHER) {
    let dithered = pow(max(out.rgb, vec3(0.0)), vec3(1.0 / 2.2)) + screen_space_dither(in.position.xy);
    out = vec4(pow(max(dithered, vec3(0.0)), vec3(2.2)), 1.0);
}
}
    return out;
}
