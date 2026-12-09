// particles moved on the graphics card. Each emitter keeps a ring of
// particles; this frame's births take the slots after `head`, every slot
// moves and writes the quad it is drawn with, see particles/gpu.rs.

struct Particle {
    // xyz place, w age
    place: vec4<f32>,
    // xyz velocity, w life, 0 for a free slot
    velocity: vec4<f32>,
    // size, rotation, spin, seed below 65536
    look: vec4<f32>,
}

struct Drawn {
    // xyz centre, w size
    place: vec4<f32>,
    color: vec4<f32>,
    // xyz velocity times the stretch, w rotation
    stretch: vec4<f32>,
    // left, top, right, bottom of the frame
    frame: vec4<f32>,
}

// see `Params` in gpu.rs for what each row holds
@group(0) @binding(0) var<uniform> params: array<vec4<f32>, 36>;
@group(0) @binding(1) var<storage, read_write> particles: array<Particle>;
@group(0) @binding(2) var<storage, read_write> drawn: array<Drawn>;

const TAU: f32 = 6.28318530718;

fn bits(row: u32, column: u32) -> u32 {
    return bitcast<u32>(params[row][column]);
}

// one random stream per particle
var<private> rng: u32;

fn hash(value: u32) -> u32 {
    var x = value * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    return (x >> 22u) ^ x;
}

fn unit() -> f32 {
    rng ^= rng << 13u;
    rng ^= rng >> 17u;
    rng ^= rng << 5u;
    return f32(rng >> 8u) / 16777216.0;
}

fn between(range: vec2<f32>) -> f32 {
    return mix(range.x, range.y, unit());
}

fn direction() -> vec3<f32> {
    let y = unit() * 2.0 - 1.0;
    let turn = unit() * TAU;
    let ring = sqrt(max(1.0 - y * y, 0.0));
    return vec3(ring * cos(turn), y, ring * sin(turn));
}

fn rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

// piecewise linear over 8 keys in 4 rows: t0 v0 t1 v1
fn curve(first: u32, count: u32, t: f32) -> f32 {
    if count == 0u {
        return 1.0;
    }
    var start = params[first].xy;
    if t <= start.x {
        return start.y;
    }
    for (var index = 1u; index < count; index++) {
        let row = params[first + index / 2u];
        var end = row.xy;
        if index % 2u == 1u {
            end = row.zw;
        }
        if t <= end.x {
            let span = end.x - start.x;
            var share = 1.0;
            if span > 0.0 {
                share = (t - start.x) / span;
            }
            return mix(start.y, end.y, share);
        }
        start = end;
    }
    return start.y;
}

fn stop_time(index: u32) -> f32 {
    return params[25u + index / 4u][index % 4u];
}

fn gradient(count: u32, t: f32) -> vec4<f32> {
    if count == 0u {
        return vec4(1.0);
    }
    if t <= stop_time(0u) {
        return params[27u];
    }
    for (var index = 1u; index < count; index++) {
        let end = stop_time(index);
        if t <= end {
            let start = stop_time(index - 1u);
            let span = end - start;
            var share = 1.0;
            if span > 0.0 {
                share = (t - start) / span;
            }
            return mix(params[27u + index - 1u], params[27u + index], share);
        }
    }
    return params[27u + count - 1u];
}

fn spawn(slot: u32, order: u32, count: u32) -> Particle {
    let translation = params[0].xyz;
    let scale = params[0].w;
    let rotation = params[1];
    let shape = params[4];
    let world = bits(12u, 1u) == 1u;

    var offset = vec3(0.0);
    var heading = vec3(0.0, 1.0, 0.0);
    let kind = u32(shape.x);
    if kind == 0u {
        heading = direction();
    } else if kind == 1u {
        // cone: y lowest, z radius
        let y = 1.0 - unit() * (1.0 - shape.y);
        let turn = unit() * TAU;
        let ring = sqrt(max(1.0 - y * y, 0.0));
        heading = vec3(ring * cos(turn), y, ring * sin(turn));
        let around = unit() * TAU;
        let out = sqrt(unit()) * shape.z;
        offset = vec3(cos(around) * out, 0.0, sin(around) * out);
    } else if kind == 2u {
        // sphere: y radius, z 1 on the surface
        heading = direction();
        var out = 1.0;
        if shape.z < 0.5 {
            out = pow(unit(), 1.0 / 3.0);
        }
        offset = heading * out * shape.y;
    } else if kind == 3u {
        offset = (vec3(unit(), unit(), unit()) - 0.5) * params[5].xyz;
    } else {
        // circle: y radius
        let turn = unit() * TAU;
        heading = vec3(cos(turn), 0.0, sin(turn));
        offset = heading * shape.y;
    }

    var place = offset * scale;
    if world {
        // spread along the way the emitter went, or a fast one leaves gaps
        let share = f32(order + 1u) / f32(count);
        let at = mix(params[2].xyz, translation, share);
        place = at + rotate(rotation, place);
        heading = rotate(rotation, heading);
    }
    let lives = params[6];
    let looks = params[7];
    let speed = between(lives.zw) * scale;
    var particle: Particle;
    particle.place = vec4(place, 0.0);
    particle.velocity = vec4(heading * speed, max(between(lives.xy), 0.01));
    particle.look = vec4(
        between(looks.xy) * scale,
        between(looks.zw),
        between(params[8].xy),
        f32(hash(rng) & 0xffffu),
    );
    return particle;
}

@compute @workgroup_size(64)
fn simulate(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x;
    let limit = bits(11u, 3u);
    if slot >= arrayLength(&drawn) {
        return;
    }
    if slot >= limit {
        drawn[slot] = Drawn();
        return;
    }
    let head = bits(11u, 0u);
    let born = bits(11u, 1u);
    rng = hash(bits(11u, 2u) ^ hash(slot)) | 1u;

    var particle = particles[slot];
    if bits(12u, 0u) == 1u {
        particle.velocity.w = 0.0;
    }
    // the slots after the head are this frame's births
    let order = (slot + limit - head) % limit;
    if order < born {
        particle = spawn(slot, order, born);
    } else if particle.velocity.w > 0.0 {
        let dt = params[2].w;
        let life = particle.velocity.w;
        // the origin of the scene moved
        particle.place = vec4(particle.place.xyz - params[35].xyz, particle.place.w + dt);
        if particle.place.w >= life {
            particle.velocity.w = 0.0;
        } else {
            let t = clamp(particle.place.w / life, 0.0, 1.0);
            let keep = max(1.0 - params[3].w * dt, 0.0);
            let velocity = (particle.velocity.xyz + params[3].xyz * dt) * keep;
            let pace = curve(21u, (bits(12u, 3u) >> 8u) & 15u, t);
            particle.velocity = vec4(velocity, life);
            particle.place = vec4(particle.place.xyz + velocity * pace * dt, particle.place.w);
            particle.look.y += particle.look.z * dt;
        }
    }
    particles[slot] = particle;

    if particle.velocity.w <= 0.0 {
        drawn[slot] = Drawn();
        return;
    }
    let t = clamp(particle.place.w / particle.velocity.w, 0.0, 1.0);
    let counts = bits(12u, 3u);
    let shade = gradient((counts >> 12u) & 15u, t);
    var color = params[9] * shade;
    color.a *= curve(17u, (counts >> 4u) & 15u, t);
    let size = particle.look.x * curve(13u, counts & 15u, t);

    let columns = max(params[8].z, 1.0);
    let rows = max(params[8].w, 1.0);
    let frames = u32(columns * rows);
    let mode = u32(params[10].w);
    var frame = min(bits(12u, 2u), frames - 1u);
    if mode == 0u {
        frame = min(u32(t * f32(frames)), frames - 1u);
    } else if mode == 1u {
        frame = u32(particle.look.w) % frames;
    }
    let left = f32(frame % u32(columns)) / columns;
    let top = f32(frame / u32(columns)) / rows;

    var out: Drawn;
    out.place = vec4(particle.place.xyz - params[10].xyz, size);
    out.color = color;
    out.stretch = vec4(particle.velocity.xyz * params[5].w, particle.look.y);
    out.frame = vec4(left, top, left + 1.0 / columns, top + 1.0 / rows);
    drawn[slot] = out;
}
