// reflections of what is on screen for blended surfaces: water and glass
//
// They are drawn in the transmissive pass, which hands them a copy of the lit
// scene. A ray along the reflection runs through the depth of the camera and
// takes the colour of what it meets. Only for cameras with a depth prepass
// and the transmissive pass, the importer asks for both.

import bevy_pbr::render::{
    mesh_view_bindings::{view, globals, view_transmission_texture, view_transmission_sampler},
    view_transformations::{depth_ndc_to_view_z, position_world_to_view},
    utils::interleaved_gradient_noise,
};
import bevy_pbr::prepass::utils::prepass_depth;

// steps of the ray through the screen, and how far it reaches at most
const REFLECTION_STEPS: u32 = 40u;
const REFLECTION_REACH: f32 = 200.0;

// colour of what the reflection meets and how surely it met it, from the
// lit scene behind the surface
fn trace(world: vec3<f32>, normal: vec3<f32>, frag_coord: vec4<f32>) -> vec4<f32> {
    let eye = normalize(world - view.world_position);
    let ray = reflect(eye, normal);
    // the ray stays in front of the camera
    let start_z = position_world_to_view(world).z;
    let ray_z = (view.view_from_world * vec4<f32>(ray, 0.0)).z;
    var reach = REFLECTION_REACH;
    if ray_z > 0.0 {
        reach = min(reach, (-start_z * 0.95) / ray_z);
    }
    if reach < 0.01 {
        return vec4<f32>(0.0);
    }
    let start = view.clip_from_world * vec4<f32>(world, 1.0);
    let end = view.clip_from_world * vec4<f32>(world + ray * reach, 1.0);
    let size = view.viewport.zw;
    let jitter = interleaved_gradient_noise(frag_coord.xy, globals.frame_count);

    var before = 0.0;
    for (var step = 1u; step <= REFLECTION_STEPS; step += 1u) {
        // steps grow with the distance, close by the ray needs to be finer
        let share = (f32(step) - jitter) / f32(REFLECTION_STEPS);
        let along = share * share;
        let clip = mix(start, end, along);
        let ndc = clip.xyz / clip.w;
        let uv = ndc.xy * vec2<f32>(0.5, -0.5) + 0.5;
        if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) {
            break;
        }
        let pixel = uv * size;
        let scene = depth_ndc_to_view_z(prepass_depth(vec4<f32>(pixel, 0.0, 0.0), 0u));
        let here = depth_ndc_to_view_z(ndc.z);
        // the ray went behind what the camera sees
        let gap = scene - here;
        let thickness = 0.3 + abs(here) * 0.03 + (along - before) * reach;
        if gap > 0.0 && gap < thickness {
            // fades where the screen ends and the ray runs out
            let edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
            let sure = saturate(edge * 12.0) * (1.0 - share * share);
            let color = textureSampleLevel(view_transmission_texture, view_transmission_sampler, uv, 0.0).rgb;
            return vec4<f32>(color, sure);
        }
        before = along;
    }
    return vec4<f32>(0.0);
}

// the colour of a blended surface with the reflection over it: smooth
// surfaces mirror, rough ones scatter it; seen flat they mirror the most
fn mirrored(color: vec4<f32>, found: vec4<f32>, normal: vec3<f32>, to_eye: vec3<f32>, roughness: f32, f0: f32) -> vec4<f32> {
    let calm = 1.0 - smoothstep(0.3, 0.7, roughness);
    let facing = saturate(dot(normal, to_eye));
    let fresnel = f0 + (1.0 - f0) * pow(1.0 - facing, 5.0);
    let mirror = saturate(fresnel * found.a * calm);
    // the reflection covers what lies behind where it shows
    let alpha = mirror + color.a * (1.0 - mirror);
    let lit = found.rgb * mirror + color.rgb * color.a * (1.0 - mirror);
    return vec4<f32>(lit / max(alpha, 0.0001), alpha);
}
