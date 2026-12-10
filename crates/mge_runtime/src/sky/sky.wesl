// the built in sky: day and night styles, stars, suns, moons, clouds,
// aurora and shooting stars. The layout of `Sky` is shared with
// sky_template.wesl, the start for a sky shader of your own.

import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::utils::coords_to_viewport_uv;
@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping::{tone_mapping, screen_space_dither};

const TAU: f32 = 6.2831853;
const PI: f32 = 3.1415927;
// exposure of a camera left at its defaults, colors are authored for it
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

// hashes on integers, float hashes differ between call sites on some
// drivers and tear the noise apart at the cell walls
fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn hash_cell(p: vec3<f32>) -> u32 {
    let q = vec3<u32>(vec3<i32>(floor(p)));
    return pcg(q.x + pcg(q.y + pcg(q.z)));
}

fn unit(h: u32) -> f32 {
    return f32(h >> 8u) / 16777216.0;
}

fn hash31(p: vec3<f32>) -> f32 {
    return unit(hash_cell(p));
}

fn hash33(p: vec3<f32>) -> vec3<f32> {
    let a = hash_cell(p);
    let b = pcg(a);
    return vec3(unit(a), unit(b), unit(pcg(b)));
}

// The noise repeats after 256 cells along every axis and the octaves of fbm
// double exactly, so whatever moves the noise is handed over within that
// period and never has to jump back.
const LATTICE: u32 = 255u;
// sky.time.x starts over after this many seconds, all drawn from it repeats
const TIME_PERIOD: f32 = 51200.0;

// n hundredths of a drift handed over in fixed point (`fixed` in
// material.rs), within the period of the noise. u32 wraps where the noise
// repeats, it stays exact however far the drift went.
fn shifted(u: f32, n: u32) -> f32 {
    return f32((bitcast<u32>(u) * n) & 1073741823u) / 4194304.0;
}

fn shifted2(u: vec2<f32>, n: u32) -> vec2<f32> {
    return vec2(shifted(u.x, n), shifted(u.y, n));
}

// a drift of the gas along the ground plane
fn gas_shift(u: vec2<f32>, n: u32) -> vec3<f32> {
    return vec3(shifted(u.x, n), 0.0, shifted(u.y, n));
}

// the phase of a wave of about `rate` per second, whole turns of it fit into
// TIME_PERIOD
fn cycle(rate: f32) -> f32 {
    let turns = round(rate * TIME_PERIOD / TAU);
    return fract(sky.time.x / TIME_PERIOD * turns) * TAU;
}

// the hashes of the corners share their inner rounds
fn noise3(p: vec3<f32>) -> f32 {
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let q = vec3<u32>(vec3<i32>(floor(p)));
    let x0 = q.x & LATTICE;
    let x1 = (q.x + 1u) & LATTICE;
    let y0 = q.y & LATTICE;
    let y1 = (q.y + 1u) & LATTICE;
    let z0 = pcg(q.z & LATTICE);
    let z1 = pcg((q.z + 1u) & LATTICE);
    let a = pcg(y0 + z0);
    let b = pcg(y1 + z0);
    let c = pcg(y0 + z1);
    let d = pcg(y1 + z1);
    return mix(
        mix(
            mix(unit(pcg(x0 + a)), unit(pcg(x1 + a)), u.x),
            mix(unit(pcg(x0 + b)), unit(pcg(x1 + b)), u.x),
            u.y,
        ),
        mix(
            mix(unit(pcg(x0 + c)), unit(pcg(x1 + c)), u.x),
            mix(unit(pcg(x0 + d)), unit(pcg(x1 + d)), u.x),
            u.y,
        ),
        u.z,
    );
}

fn noise2(p: vec2<f32>) -> f32 {
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let q = vec2<u32>(vec2<i32>(floor(p)));
    let x0 = q.x & LATTICE;
    let x1 = (q.x + 1u) & LATTICE;
    let a = pcg(q.y & LATTICE);
    let b = pcg((q.y + 1u) & LATTICE);
    return mix(
        mix(unit(pcg(x0 + a)), unit(pcg(x1 + a)), u.x),
        mix(unit(pcg(x0 + b)), unit(pcg(x1 + b)), u.x),
        u.y,
    );
}

// three values out of the bits of one hash
fn triple(h: u32) -> vec3<f32> {
    return vec3(f32(h & 2047u), f32((h >> 11u) & 2047u), f32(h >> 22u)) / vec3(2047.0, 2047.0, 1023.0);
}

// three noises for the price of one
fn noise33(p: vec3<f32>) -> vec3<f32> {
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let q = vec3<u32>(vec3<i32>(floor(p)));
    let x0 = q.x & LATTICE;
    let x1 = (q.x + 1u) & LATTICE;
    let y0 = q.y & LATTICE;
    let y1 = (q.y + 1u) & LATTICE;
    let z0 = pcg(q.z & LATTICE);
    let z1 = pcg((q.z + 1u) & LATTICE);
    let a = pcg(y0 + z0);
    let b = pcg(y1 + z0);
    let c = pcg(y0 + z1);
    let d = pcg(y1 + z1);
    return mix(
        mix(
            mix(triple(pcg(x0 + a)), triple(pcg(x1 + a)), u.x),
            mix(triple(pcg(x0 + b)), triple(pcg(x1 + b)), u.x),
            u.y,
        ),
        mix(
            mix(triple(pcg(x0 + c)), triple(pcg(x1 + c)), u.x),
            mix(triple(pcg(x0 + d)), triple(pcg(x1 + d)), u.x),
            u.y,
        ),
        u.z,
    );
}

fn fbm33(p: vec3<f32>, octaves: i32) -> vec3<f32> {
    var sum = vec3(0.0);
    var weight = 0.5;
    var at = p;
    for (var i = 0; i < octaves; i++) {
        sum += noise33(at) * weight;
        at = at * 2.0 + vec3(17.1, 5.3, 11.7);
        weight *= 0.5;
    }
    return sum;
}

fn fbm(p: vec3<f32>, octaves: i32) -> f32 {
    var sum = 0.0;
    var weight = 0.5;
    var at = p;
    for (var i = 0; i < octaves; i++) {
        sum += noise3(at) * weight;
        at = at * 2.0 + vec3(17.1, 5.3, 11.7);
        weight *= 0.5;
    }
    return sum;
}

// one layer of stars, `cells` across the sphere
fn star_layer(ray: vec3<f32>, cells: f32, share: f32, radius: f32, pixel: f32, glint: f32) -> vec3<f32> {
    let p = ray * cells;
    let cell = floor(p);
    let seed = cell + vec3(sky.stars_b.z * 13.7 + cells);
    let random = hash33(seed);
    if random.x > share {
        return vec3(0.0);
    }
    // fades in, the crowd of a drifting nebula would pop it in otherwise
    let shown = smoothstep(share, share * 0.85, random.x);
    // kept away from the walls of the cell so no star is cut
    let margin = 0.15 + 0.15 * glint;
    let towards = normalize(cell + margin + (1.0 - 2.0 * margin) * hash33(seed + 7.3));
    let other = hash33(seed + 19.1);
    // most stars are faint, a few stand out
    let rank = pow(random.y, 5.0);
    let wanted = radius * (1.0 - sky.stars_a.z * (1.0 - rank) * 0.7);
    // never smaller than a pixel, dimmed instead
    let size = max(wanted, pixel);
    let offset = ray - towards;
    let apart = length(offset);
    let dim = min(1.0, wanted * wanted / (size * size));
    var light = exp(-apart * apart / (size * size)) * dim;
    // a faint halo around the bright ones
    light += exp(-apart / (size * 1.6)) * rank * 0.2 * dim;
    // nothing reaches over the walls of the cell
    let inside = min(fract(p), 1.0 - fract(p));
    // and the glow ends in a circle before it gets there
    let window = smoothstep(0.0, 0.1, min(inside.x, min(inside.y, inside.z)))
        * (1.0 - smoothstep(0.5 * margin, margin, apart * cells));
    if glint > 0.0 {
        // a cross through the star
        let side = normalize(cross(towards, vec3(0.0, 1.0, 0.001)));
        let up = cross(side, towards);
        let across = vec2(dot(offset, side), dot(offset, up)) / size;
        let arms = exp(-abs(across.x) * 5.0) * exp(-abs(across.y) * 0.35)
            + exp(-abs(across.y) * 5.0) * exp(-abs(across.x) * 0.35);
        light += arms * glint * (0.2 + rank);
    }
    let twinkle = 1.0 - sky.stars_b.x * (0.5 + 0.5 * sin(cycle(1.5 + other.y * 4.0) + other.z * 90.0));
    let warm = vec3(1.0, 0.6, 0.38);
    let cold = vec3(0.55, 0.72, 1.0);
    let tint = mix(vec3(1.0), mix(warm, cold, random.z), sky.stars_b.y);
    return tint * light * window * shown * twinkle * (0.12 + 3.0 * rank);
}

// turns a layer so the grids of the layers never line up
fn turned(ray: vec3<f32>, layer: f32) -> vec3<f32> {
    let a = layer * 2.4;
    let b = layer * 1.3 + 0.7;
    let first = vec3(ray.x * cos(a) - ray.y * sin(a), ray.x * sin(a) + ray.y * cos(a), ray.z);
    return vec3(first.x, first.y * cos(b) - first.z * sin(b), first.y * sin(b) + first.z * cos(b));
}

fn stars(ray: vec3<f32>, pixel: f32, crowd: f32) -> vec3<f32> {
    let density = sky.stars_a.x * crowd;
    let size = sky.stars_a.y;
    var light = vec3(0.0);
    if sky.styles.y == 3.0 {
        light += star_layer(turned(ray, 1.0), 12.0, min(density * 0.5, 0.9), 0.0045 * size, pixel, 1.0);
        light += star_layer(turned(ray, 2.0), 34.0, min(density * 0.3, 0.9), 0.0016 * size, pixel, 0.0);
    } else {
        light += star_layer(turned(ray, 1.0), 38.0, min(density * 0.14, 0.9), 0.0013 * size, pixel, 0.0);
        light += star_layer(turned(ray, 2.0), 90.0, min(density * 0.2, 0.9), 0.0008 * size, pixel, 0.0);
        light += star_layer(turned(ray, 3.0), 210.0, min(density * 0.28, 0.9), 0.0005 * size, pixel, 0.0) * 0.7;
        light += star_layer(turned(ray, 4.0), 420.0, min(density * 0.36, 0.9), 0.0003 * size, pixel, 0.0) * 0.45;
    }
    return light * sky.stars_a.w;
}

struct Deep {
    // light of dust and nebulae
    glow: vec3<f32>,
    // more stars where the sky is dense
    crowd: f32,
}

fn deep_sky(ray: vec3<f32>) -> Deep {
    let style = sky.styles.y;
    let scale = max(sky.night.y, 0.05);
    let seed = vec3(sky.night.w * 3.17);
    let octaves = 2 + i32(clamp(sky.night.z, 0.0, 1.0) * 4.0);
    // the gas drifts in layers, the near ones faster
    // each place takes the drift of its layer as far as it scales it
    let far = sky.night_drift_a.xy;
    let near = sky.night_drift_a.zw;
    let between = sky.night_drift_b.xy;
    let turbulence = sky.night_drift_b.z;
    let churn = vec3(shifted(turbulence, 37u), shifted(turbulence, 100u), shifted(turbulence, 61u));
    var deep = Deep(vec3(0.0), 1.0);
    if style == 1.0 {
        // a band around the star sphere, split by dark dust
        let band = exp(-pow(ray.y * 3.2 / scale, 2.0));
        let wide = exp(-pow(ray.y * 1.4 / scale, 2.0));
        if wide > 0.002 {
            let warp = (noise33(ray * 1.3 * scale - gas_shift(far, 130u) + seed + churn) - 0.5) * 0.5;
            let gas = fbm(ray * 3.0 * scale - gas_shift(far, 300u) + seed + warp, octaves);
            let dust = smoothstep(0.35, 0.65, fbm(ray * vec3(5.0, 9.0, 5.0) * scale - gas_shift(near, 500u) + seed + 4.0 + warp, octaves));
            let core = 0.6 + 0.4 * dot(ray.xz, vec2(0.8, 0.6));
            let color = mix(sky.night_tint_b.rgb, sky.night_tint_a.rgb, gas * 1.6);
            deep.glow = color * (band * (0.35 + gas) * (1.0 - dust * 0.85) + wide * 0.06) * core * 0.5;
            deep.crowd = 1.0 + band * 2.5 * (1.0 - dust * 0.7);
        }
    } else if style == 2.0 {
        // warped clouds of gas in two colors, the warp slowly changes them
        let warp = fbm33(ray * 1.7 * scale - gas_shift(far, 170u) + seed + churn, 3) * 1.8;
        // the far, middle and near layer are this moved by their drift
        let place = ray * 2.2 * scale + warp;
        let first = fbm(place - gas_shift(far, 220u) + seed, octaves);
        let second = fbm(place * 1.3 - gas_shift(between, 286u) + seed + 31.0, octaves);
        let a = smoothstep(0.42, 0.78, first);
        let b = smoothstep(0.45, 0.8, second);
        let veins = pow(1.0 - abs(fbm(place * 2.6 - gas_shift(between, 572u) + seed, octaves) * 2.0 - 1.0), 6.0);
        let grain = 0.55 + 0.9 * fbm(place * 6.0 - gas_shift(far, 1320u) + seed + 3.0, octaves);
        // dark dust in front of it all
        let lanes = smoothstep(0.38, 0.6, fbm(place * 1.9 - gas_shift(near, 418u) + seed + 47.0, octaves));
        deep.glow = sky.night_tint_a.rgb * a * a * 1.3
            + sky.night_tint_b.rgb * b * b * 1.3
            + mix(sky.night_tint_a.rgb, sky.night_tint_b.rgb, 0.5) * veins * (a + b) * 0.5
            + vec3(1.0, 0.85, 0.8) * a * b * 0.6;
        deep.glow *= grain * (1.0 - lanes * 0.75);
        deep.crowd = 0.6 + (a + b) * 1.2 * (1.0 - lanes * 0.5);
    }
    deep.glow *= sky.night.x;
    return deep;
}

fn day_sky(ray: vec3<f32>) -> vec3<f32> {
    let style = sky.styles.x;
    let up = max(ray.y, 0.0);
    let haze = clamp(sky.day_zenith.w, 0.0, 1.0);
    let sun = sky.sun.xyz;
    let sunward = max(dot(ray, sun), 0.0) * sky.sun.w;
    var t = pow(up, mix(0.75, 0.3, haze));
    if style == 2.0 {
        // soft terraces instead of a plain ramp
        let x = t * 5.0;
        t = (floor(x) + smoothstep(0.15, 0.85, fract(x))) / 5.0;
    }
    var color = mix(sky.day_horizon.rgb, sky.day_zenith.rgb, t);
    if style == 1.0 {
        // darker straight above, a bright veil towards the sun
        color *= 1.0 - 0.25 * up * up;
        let forward = pow(sunward, 8.0) * 0.25 + pow(sunward, 64.0) * 0.5;
        color += sky.day_horizon.rgb * forward * (0.4 + haze);
        color = mix(color, sky.day_horizon.rgb * 1.15, exp(-up * 9.0) * haze);
    } else if style == 3.0 {
        // a second glow opposite of the sun
        let away = max(dot(ray, -sun), 0.0) * sky.sun.w;
        color += sky.sunset_tint.bgr * pow(away, 3.0) * 0.5;
        color += sky.sunset_tint.rgb * pow(sunward, 6.0) * 0.35;
    }
    // the low sun colors the horizon, strongest on its side
    let twilight = sky.time.w;
    let tint = sky.sunset_tint.rgb;
    let side = 0.3 + 0.7 * pow(sunward, 2.0);
    let band = exp(-up * mix(11.0, 5.0, haze));
    let veil = exp(-up * mix(4.0, 2.0, haze));
    // the sky above goes deeper while the band below burns
    color *= mix(vec3(1.0), vec3(0.55, 0.6, 0.85), twilight * (1.0 - band));
    color = mix(color, tint.rgb * vec3(1.0, 0.55, 0.75), clamp(twilight * veil * side * 0.55, 0.0, 1.0));
    color = mix(color, tint * 1.35, clamp(twilight * band * side, 0.0, 1.0));
    color += tint * twilight * pow(sunward, 24.0) * 0.6;
    return color * sky.styles.w;
}

fn night_sky(ray: vec3<f32>) -> vec3<f32> {
    let up = max(ray.y, 0.0);
    return mix(sky.night_horizon.rgb, sky.night_zenith.rgb, pow(up, 0.45));
}

fn aurora(ray: vec3<f32>) -> vec3<f32> {
    if ray.y < 0.03 {
        return vec3(0.0);
    }
    let height = max(sky.aurora_b.w, 0.1);
    let reach = smoothstep(0.05, 0.28, ray.y) * (1.0 - smoothstep(0.55, 0.95, ray.y / height));
    if reach <= 0.0 {
        return vec3(0.0);
    }
    let scale = max(sky.aurora_c.y, 0.05);
    // the drift and the phase of the waves, as far as each place scales them
    let wave = sky.aurora_c.x;
    let moved = sky.aurora_d.xy;
    let bend_at = vec3(shifted2(moved, 35u), -shifted(wave, 6u));
    let ripple_at = shifted2(moved, 50u).yx - vec2(shifted(wave, 15u), 0.0);
    let fold_at = shifted(moved.x, 22u);
    let flicker_at = vec2(shifted(moved.x, 700u), shifted(moved.y, 60u) + shifted(wave, 50u));
    let swell_at = shifted2(moved, 25u) + vec2(shifted(wave, 20u), -shifted(wave, 7u));
    let shimmer = sky.aurora_c.z;
    let plane = ray.xz / ray.y;
    var light = vec3(0.0);
    // curtains stacked upwards
    // every pixel starts at another height, hides the steps between the layers
    let grain = fract(sin(dot(plane, vec2(12.9898, 78.233))) * 43758.5453);
    for (var i = 0; i < 12; i++) {
        let level = (f32(i) + grain) / 12.0;
        let at = plane * (1.0 + level * 0.35 * height) * scale;
        let bend = noise3(vec3(at * 0.35, 0.0) - bend_at) * 5.0;
        let ripple = noise2(at.yx * 0.5 - ripple_at);
        let fold = abs(fract(at.x * 0.22 - fold_at + bend * 0.3 + ripple) * 2.0 - 1.0);
        let curtain = pow(1.0 - fold, 9.0);
        if curtain < 0.003 {
            continue;
        }
        // the flicker runs up the rays
        let flicker = noise2(vec2(at.x * 7.0, at.y * 0.6 + level * 1.5) - flicker_at);
        let rays = 1.0 - (0.35 + 0.5 * shimmer) * (1.0 - flicker);
        let fade = (1.0 - level) * (1.0 - level);
        // a bright hem at the lower edge
        let hem = exp(-level * 14.0);
        let color = mix(sky.aurora_a.rgb, sky.aurora_b.rgb, level) + vec3(0.8, 1.0, 0.9) * hem * 0.5;
        light += color * curtain * rays * mix(fade, 1.0, 0.25);
    }
    // waves of light running through all of it
    let swell = smoothstep(0.2, 0.8, noise2(plane * scale * 0.25 - swell_at));
    let pulse = mix(1.0, swell * 1.8, sky.aurora_c.w);
    let distant = exp(-length(plane) * 0.12);
    return light * reach * distant * pulse * sky.aurora_a.w * 0.19;
}

fn meteors(ray: vec3<f32>) -> vec3<f32> {
    let rate = sky.meteors.x;
    if rate <= 0.0 || ray.y < 0.0 {
        return vec3(0.0);
    }
    let period = 60.0 / rate;
    let lifetime = 0.9 / max(sky.meteors.z, 0.05);
    // whole spans fit into the period of the time, it starts over between two
    let span = TIME_PERIOD / max(round(TIME_PERIOD / (period * 2.0)), 1.0);
    var light = 0.0;
    for (var slot = 0; slot < 2; slot++) {
        let at = sky.time.x / span + f32(slot) * 0.5;
        let id = floor(at) * 2.0 + f32(slot);
        let life = fract(at) * span / lifetime;
        if life >= 1.0 {
            continue;
        }
        let random = hash33(vec3(id, id * 1.7 + 3.0, 5.0 + f32(slot)));
        let other = hash33(vec3(id * 0.37, 11.0, id + 2.0));
        let angle = random.x * TAU;
        let rise = 0.25 + random.y * 0.7;
        let start = normalize(vec3(cos(angle) * (1.0 - rise), rise, sin(angle) * (1.0 - rise)));
        let fall = normalize(cross(start, normalize(other - 0.5)) - vec3(0.0, 0.35, 0.0));
        let reach = 0.35 * sky.meteors.y;
        let head = normalize(start + fall * reach * life);
        let tail = normalize(start + fall * reach * max(life - 0.35, 0.0));
        // distance to the trail between tail and head
        let along = head - tail;
        let part = clamp(dot(ray - tail, along) / max(dot(along, along), 1e-6), 0.0, 1.0);
        let apart = length(ray - (tail + along * part));
        let width = 0.0012 + 0.0015 * part;
        light += exp(-apart * apart / (width * width)) * part * part * sin(life * PI);
    }
    return vec3(0.85, 0.93, 1.0) * light * sky.meteors.w * 2.5;
}

struct Drawn {
    // light added to the sky
    light: vec3<f32>,
    // how much of the sky behind is hidden
    cover: f32,
}

fn sun_body(body: Body, ray: vec3<f32>, pixel: f32) -> Drawn {
    let style = body.shape.x;
    let towards = body.direction.xyz;
    let radius = body.direction.w;
    let angle = acos(clamp(dot(ray, towards), -1.0, 1.0));
    let d = angle / radius;
    // reddens towards the horizon
    let low = 1.0 - smoothstep(0.0, 0.35, towards.y);
    let color = mix(body.color.rgb, body.color.rgb * sky.sunset_tint.rgb * 1.3, low * 0.85) * body.color.w;
    let glow = body.shape.z;
    var drawn = Drawn(vec3(0.0), 0.0);
    let edge = smoothstep(1.0, 0.94, d);
    if style == 1.0 {
        // only a glow
        drawn.light = color * exp(-d * d * 0.25) * 0.6;
        drawn.light += color * glow * exp(-d * 0.35) * 0.08;
        return drawn;
    }
    let side = normalize(cross(towards, vec3(0.0, 1.0, 0.001)));
    let up = cross(side, towards);
    let offset = ray - towards;
    let across = vec2(dot(offset, side), dot(offset, up)) / radius;
    if style == 2.0 {
        // a soft disc with a hot middle, wide rays, long and short in turns
        let soft = max(pixel / radius, 0.01);
        let disc = 1.0 - smoothstep(1.0 - soft, 1.0 + soft, d);
        let out = max(d - 1.0, 0.0);
        let turn = atan2(across.y, across.x) + cycle(0.02);
        let fan = pow(0.5 + 0.5 * cos(turn * 8.0), 3.0);
        let reach = mix(0.7, 1.5, 0.5 + 0.5 * cos(turn * 4.0)) * (1.0 + 0.06 * sin(cycle(0.6)));
        let rays = fan * exp(-out / reach) * 0.3;
        let halo = exp(-out * 1.4) * 0.4 + exp(-d * 0.3) * 0.07;
        // painted, not blinding: the color survives whatever the intensity is
        let peak = max(color.r, max(color.g, color.b));
        let paint = color * min(1.0, 1.3 / max(peak, 0.001));
        let rim = paint * mix(vec3(1.0), vec3(1.0, 0.82, 0.6), smoothstep(0.35, 1.0, d));
        let middle = mix(rim, vec3(1.2), 0.3 * (1.0 - smoothstep(0.0, 0.7, d)));
        drawn.light = middle * disc + paint * glow * (rays + halo) * (1.0 - disc);
        drawn.cover = disc;
        return drawn;
    }
    let limb = sqrt(max(1.0 - d * d, 0.0));
    var disc = color * (0.55 + 0.45 * limb);
    var corona = exp(-max(d - 1.0, 0.0) * 1.6) * 0.3 + exp(-d * 0.25) * 0.06;
    if style == 3.0 {
        // a boiling surface
        let boil = fbm(vec3(across * 3.0, sky.time.x * 0.08), 4);
        let spots = smoothstep(0.55, 0.3, fbm(vec3(across * 1.4 + 7.0, sky.time.x * 0.03), 3));
        disc = color * (0.35 + 1.1 * boil) * (0.45 + 0.55 * limb) * (1.0 - spots * 0.5);
        corona = exp(-max(d - 1.0, 0.0) * 2.5) * 0.4 + exp(-d * 0.4) * 0.05;
    } else if style == 4.0 {
        // small and hard, with a wide corona
        disc = mix(color, vec3(body.color.w), 0.5) * 1.5;
        let turn = atan2(across.y, across.x);
        let streaks = 0.7 + 0.3 * noise3(vec3(turn * 8.0, d * 0.3, sky.time.x * 0.2));
        corona = (exp(-max(d - 1.0, 0.0) * 0.5) * 0.5 + exp(-d * 0.12) * 0.12) * streaks;
    }
    drawn.light = disc * edge + color * corona * glow * (1.0 - edge);
    drawn.cover = edge;
    return drawn;
}

fn craters(at: vec3<f32>, cells: f32) -> f32 {
    let p = at * cells;
    let cell = floor(p);
    let random = hash33(cell + 3.1);
    if random.z > 0.45 {
        return 0.0;
    }
    let center = cell + 0.3 + 0.4 * random;
    let size = 0.12 + 0.16 * hash31(cell + 9.0);
    let d = length(p - center) / size;
    // dark floor, bright rim
    return smoothstep(1.0, 0.7, d) * -0.35 + smoothstep(0.25, 0.0, abs(d - 1.0)) * 0.3;
}

fn moon_body(body: Body, ray: vec3<f32>, pixel: f32) -> Drawn {
    let style = body.shape.x;
    let towards = body.direction.xyz;
    let radius = body.direction.w;
    let phase = body.shape.y * TAU;
    let lit_share = 0.5 - 0.5 * cos(phase);
    let color = body.color.rgb * body.color.w;
    let glow = body.shape.z * lit_share;
    let seed = body.shape.w * 7.31;
    let side = normalize(cross(towards, vec3(0.0, 1.0, 0.001)));
    let up = cross(side, towards);
    let offset = ray - towards;
    let across = vec2(dot(offset, side), dot(offset, up)) / radius;
    let d = length(across);
    var drawn = Drawn(vec3(0.0), 0.0);
    let halo = color * glow * (exp(-max(d - 1.0, 0.0) * 1.3) * 0.12 + exp(-d * 0.3) * 0.03);

    if style == 10.0 {
        // a flat crescent, the shadow is a second disc
        let soft = max(pixel / radius, 0.01);
        let shift = lit_share * 2.2 * sign(sin(phase) + 0.0001);
        let shade = 1.0 - smoothstep(1.0 - soft, 1.0 + soft, length(across - vec2(shift, 0.0)));
        let disc = 1.0 - smoothstep(1.0 - soft, 1.0 + soft, d);
        drawn.light = color * disc * (1.0 - shade) + halo * (1.0 - disc);
        drawn.cover = disc * (1.0 - shade);
        return drawn;
    }

    var ring = vec4(0.0);
    if style == 9.0 {
        let tilt = vec2(across.x * 0.92 + across.y * 0.39, (across.y * 0.92 - across.x * 0.39) / 0.3);
        let reach = length(tilt);
        let bands = 0.6 + 0.4 * sin(reach * 22.0) * sin(reach * 7.0 + 1.0);
        let on = smoothstep(1.35, 1.45, reach) * (1.0 - smoothstep(2.15, 2.25, reach));
        // the far half hides behind the moon
        let front = step(tilt.y, 0.0);
        let shown = on * max(front, step(1.0, d));
        ring = vec4(color * bands * (0.25 + 0.6 * lit_share), shown * 0.85);
    }

    let disc = smoothstep(1.0, 0.96, d);
    if disc <= 0.0 {
        drawn.light = mix(halo, ring.rgb, ring.a);
        drawn.cover = ring.a;
        return drawn;
    }
    let normal = vec3(across, sqrt(max(1.0 - d * d, 0.0)));
    let light = vec3(sin(phase), 0.0, -cos(phase));
    let shade = smoothstep(-0.04, 0.16, dot(normal, light));
    let at = normal + vec3(seed);
    var surface = 1.0;
    var tint = vec3(1.0);
    if style == 5.0 {
        let seas = smoothstep(0.42, 0.6, fbm(at * 1.6, 4));
        surface = mix(1.0, 0.5, seas) * (0.9 + 0.2 * fbm(at * 7.0, 3));
    } else if style == 6.0 {
        surface = 0.75 + 0.25 * fbm(at * 4.0, 4) + craters(at, 3.0) + craters(at + 5.0, 7.0) * 0.6;
    } else if style == 7.0 {
        let cracks = pow(1.0 - abs(fbm(at * 3.0, 4) * 2.0 - 1.0), 12.0);
        surface = 0.9 + 0.2 * fbm(at * 2.0, 3) - cracks * 0.5;
        tint = mix(vec3(1.0), vec3(0.75, 0.9, 1.0), fbm(at * 1.3 + 4.0, 3));
    } else if style == 8.0 {
        let stain = smoothstep(0.35, 0.65, fbm(at * 2.1, 4));
        surface = mix(1.0, 0.45, stain);
        tint = mix(vec3(1.0, 0.32, 0.18), vec3(0.75, 0.1, 0.06), stain);
    } else if style == 9.0 {
        // bands of a gas planet
        surface = 0.75 + 0.25 * sin(normal.y * 14.0 + fbm(at * 3.0, 3) * 4.0);
    }
    // a little light on the dark side
    let lit = shade * (0.4 + 0.6 * normal.z) + 0.015;
    drawn.light = color * tint * max(surface, 0.0) * lit * disc + halo * (1.0 - disc);
    drawn.cover = disc;
    drawn.light = mix(drawn.light, ring.rgb, ring.a);
    drawn.cover = max(drawn.cover, ring.a);
    return drawn;
}

struct Clouds {
    color: vec3<f32>,
    cover: f32,
}

// the plane of the clouds drawn out along the wind by their stretch
fn cloud_plane(at: vec2<f32>) -> vec2<f32> {
    let stretch = clamp(sky.clouds_d.y, 0.0, 1.0);
    let wind = vec2(cos(sky.clouds_c.w), sin(sky.clouds_c.w));
    let along = dot(at, wind) * (1.0 - stretch * 0.85);
    let across = dot(at, vec2(-wind.y, wind.x)) * (1.0 + stretch * 1.5);
    return vec2(along, across);
}

// fbm whose small octaves weigh as much as the detail wants, scaled to
// reach what plain fbm reaches. The octaves double exactly, each repeats
// where the first does.
fn cloud_fbm(p: vec3<f32>, octaves: i32) -> f32 {
    let gain = mix(0.3, 0.7, clamp(sky.clouds_d.z, 0.0, 1.0));
    var sum = 0.0;
    var total = 0.0;
    var plain = 0.0;
    var weight = 0.5;
    var reference = 0.5;
    var at = p;
    for (var i = 0; i < octaves; i++) {
        sum += noise3(at) * weight;
        total += weight;
        plain += reference;
        at = at * 2.0 + vec3(17.1, 5.3, 11.7);
        weight *= gain;
        reference *= 0.5;
    }
    return sum / total * plain;
}

fn clouds(ray: vec3<f32>, night: f32) -> Clouds {
    if sky.clouds_a.w == 0.0 || ray.y <= 0.0 {
        return Clouds(vec3(0.0), 0.0);
    }
    if sky.clouds_d.w == 0.0 {
        // someone else draws the clouds
        return Clouds(vec3(0.0), 0.0);
    }
    let scale = max(sky.clouds_a.z, 0.05);
    // clouds_c.xy is the drift already in the plane, wrapped by the period
    let at = cloud_plane(ray.xz / (ray.y + 0.12) * 0.7 * scale) - sky.clouds_c.xy;
    let morph = sky.clouds_c.z;
    let shape = cloud_fbm(vec3(at, morph), 5);
    let need = 1.0 - clamp(sky.clouds_a.x, 0.0, 1.0);
    let soft = max(sky.clouds_a.y, 0.01) * 0.5;
    // fbm stays around 0.5, spread the threshold over what it reaches
    let limit = mix(0.25, 0.75, need);
    let cover = smoothstep(limit - soft * 0.5, limit + soft * 0.5, shape);
    if cover <= 0.0 {
        return Clouds(vec3(0.0), 0.0);
    }
    // thinner towards the light means brighter
    let sun = sky.sun.xyz;
    let lit = cloud_fbm(vec3(at + sun.xz * 0.25, morph), 3);
    let shade = clamp(0.75 + (shape - lit) * -2.2, 0.35, 1.2);
    let sunward = pow(max(dot(ray, sun), 0.0), 6.0) * sky.sun.w;
    let day = sky.time.z;
    let base = mix(sky.night_horizon.rgb * 1.8 + vec3(0.001), vec3(1.0) * sky.styles.w, day);
    var color = sky.clouds_b.rgb * base * shade;
    // thin edges burn in the low sun, the thick middle goes dark
    let thick = smoothstep(0.15, 0.9, cover);
    let burning = mix(sky.sunset_tint.rgb * 1.5, color * vec3(0.5, 0.42, 0.62), thick);
    color = mix(color, burning, sky.time.w * 0.85);
    color += sky.sunset_tint.rgb * sunward * sky.time.w * 0.8 * (1.0 - thick * 0.7);
    color += sky.day_horizon.rgb * sunward * day * 0.3;
    // rain and storm clouds are dark in their thick middle
    color *= 1.0 - clamp(sky.clouds_d.x, 0.0, 1.0) * 0.85 * thick;
    let fade = smoothstep(0.0, 0.16, ray.y);
    return Clouds(color, cover * fade);
}

// what the built in sky draws along `ray`, in linear colors
fn sky_color(ray: vec3<f32>, pixel: f32) -> vec3<f32> {
    let day = sky.time.z;
    let night = 1.0 - day;
    var color = mix(night_sky(ray), day_sky(ray), day);

    let overcast = clouds(ray, night);
    let above = smoothstep(-0.02, 0.06, ray.y);
    // nothing of the night shows through thick clouds
    if night > 0.01 && above > 0.0 && overcast.cover < 0.995 {
        // the haze at the horizon swallows the faint light
        let clear = smoothstep(0.55, 1.0, night) * above * smoothstep(0.0, 0.3, ray.y + 0.08);
        if clear > 0.0 {
            let turned = (sky.celestial * vec4(ray, 0.0)).xyz;
            let deep = deep_sky(turned);
            color += (deep.glow + stars(turned, pixel, deep.crowd)) * clear;
        }
        if sky.aurora_a.w > 0.0 {
            color += aurora(ray) * night;
        }
        color += meteors(ray) * night;
    }

    let count = i32(sky.styles.z);
    for (var i = 0; i < count; i++) {
        let body = sky.bodies[i];
        if dot(ray, body.direction.xyz) < 0.2 {
            continue;
        }
        var drawn: Drawn;
        if body.shape.x < 5.0 {
            drawn = sun_body(body, ray, pixel);
        } else {
            drawn = moon_body(body, ray, pixel);
            // the dark side takes the color of the day sky
            drawn.cover *= mix(1.0, clamp(length(drawn.light) * 4.0, 0.0, 1.0), day);
        }
        let risen = smoothstep(-0.004, 0.004, ray.y);
        color = mix(color, vec3(0.0), drawn.cover * night * risen) + drawn.light * risen;
    }

    color = mix(color, overcast.color, overcast.cover);

    // below the horizon
    var ground = mix(sky.night_horizon.rgb * 0.5, sky.day_ground.rgb * sky.styles.w, day);
    ground = mix(ground, ground * sky.sunset_tint.rgb * 2.0, sky.time.w * 0.5);
    let below = smoothstep(0.0, -0.12, ray.y);
    return mix(color, ground, below * 0.9);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let ray = view_ray(in.position.xy);
    let pixel = length(fwidth(ray)) * 0.9;
    var out = vec4(sky_color(ray, pixel) * view.exposure / BASE_EXPOSURE, 1.0);
@if(TONEMAP_IN_SHADER) {
    out = tone_mapping(out, view.color_grading);
@if(DEBAND_DITHER) {
    let dithered = pow(max(out.rgb, vec3(0.0)), vec3(1.0 / 2.2)) + screen_space_dither(in.position.xy);
    out = vec4(pow(max(dithered, vec3(0.0)), vec3(2.2)), 1.0);
}
}
    return out;
}
