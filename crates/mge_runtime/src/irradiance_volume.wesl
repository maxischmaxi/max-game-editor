// bevy's irradiance volume shader, with the points behind a wall left out:
// the alpha of each side of a point is how far it sees along that axis of
// the volume (`voxels` in `volume.rs`), a surface further away than that is
// not lit by the point.

import package::light_probe::{light_probe_iterator_new, light_probe_iterator_next};
import package::render::mesh_view_bindings::{
    irradiance_volumes,
    irradiance_volume,
    irradiance_volume_sampler,
    light_probes,
};
import package::render::clustered_forward::ClusterableObjectIndexRanges;

@if(LIGHTMAP) import package::render::mesh_view_types::LIGHT_PROBE_FLAG_AFFECTS_LIGHTMAPPED_MESH_DIFFUSE;

@if(IRRADIANCE_VOLUMES_ARE_USABLE)

/// See:
/// https://advances.realtimerendering.com/s2006/Mitchell-ShadingInValvesSourceEngine.pdf
/// Slide 28, "Ambient Cube Basis"
fn irradiance_volume_light(
    world_position: vec3<f32>,
    N: vec3<f32>,
    clusterable_object_index_ranges: ptr<function, ClusterableObjectIndexRanges>,
) -> vec3<f32> {
    // Find all irradiance volumes that contain the fragment. We're going to
    // accumulate all the irradiance from them in a weighted sum.
    var iterator = light_probe_iterator_new(
        world_position,
        /*is_irradiance_volume=*/ true,
        clusterable_object_index_ranges,
    );

    var total_weight = 0.0;
    var total_irradiance = vec3(0.0);

    while (true) {
        var query_result = light_probe_iterator_next(&iterator);

        // If there was no irradiance volume found, we're done.
        if (query_result.texture_index < 0) {
            break;
        }

        // If we're lightmapped, and the irradiance volume contributes no diffuse
        // light, then bail out.
        @if(LIGHTMAP)
        if ((query_result.flags & LIGHT_PROBE_FLAG_AFFECTS_LIGHTMAPPED_MESH_DIFFUSE) == 0u) {
            continue;
        }

        @if(MULTIPLE_LIGHT_PROBES_IN_ARRAY)
        let irradiance_volume_texture = irradiance_volumes[query_result.texture_index];
        @else
        let irradiance_volume_texture = irradiance_volume;

        let atlas_resolution = vec3<f32>(textureDimensions(irradiance_volume_texture));
        let cells = textureDimensions(irradiance_volume_texture) / vec3(1u, 2u, 3u);
        let resolution = vec3<f32>(cells);

        // metres between two points along each axis of the volume
        let m = query_result.light_from_world;
        let size = 1.0 / vec3(
            length(vec3(m[0].x, m[1].x, m[2].x)),
            length(vec3(m[0].y, m[1].y, m[2].y)),
            length(vec3(m[0].z, m[1].z, m[2].z)),
        );
        let cell = size / resolution;

        // a little off the surface, so a wall is lit by the points before it
        let lifted = world_position + N * (0.25 * min(cell.x, min(cell.y, cell.z)));

        // Make sure to clamp to the edges to avoid texture bleed.
        var unit_pos = (m * vec4(lifted, 1.0f)).xyz;
        let stp = clamp((unit_pos + 0.5) * resolution, vec3(0.5f), resolution - vec3(0.5f));

        // The bottom half of each cube slice is the negative part, so choose it if applicable on each
        // slice.
        let negative = vec3<u32>(N < vec3(0.0f));
        let NN = N * N;

        let grid = stp - 0.5;
        let base = vec3<i32>(floor(grid));
        let along = grid - floor(grid);
        let last = vec3<i32>(cells) - 1;
        let n = vec3<i32>(cells);

        var seen_weight = 0.0;
        var seen = vec3(0.0);
        for (var corner = 0u; corner < 8u; corner += 1u) {
            let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
            let point = min(base + vec3<i32>(step), last);
            let trilinear = mix(1.0 - along, along, vec3<f32>(step));

            // how far the surface lies from the point, against how far the
            // point sees that way
            let apart = (stp - (vec3<f32>(point) + 0.5)) * cell;
            let away = vec3<i32>(apart < vec3(0.0f));
            let reach = vec3(
                textureLoad(irradiance_volume_texture, vec3(point.x, point.y + away.x * n.y, point.z), 0).a,
                textureLoad(irradiance_volume_texture, vec3(point.x, point.y + away.y * n.y, point.z + n.z), 0).a,
                textureLoad(irradiance_volume_texture, vec3(point.x, point.y + away.z * n.y, point.z + 2 * n.z), 0).a,
            );
            let edge = reach + 0.02;
            let visible = vec3(1.0) - smoothstep(edge, edge + 0.15 * cell, abs(apart));
            let weight = trilinear.x * trilinear.y * trilinear.z * visible.x * visible.y * visible.z;
            if (weight <= 0.0) {
                continue;
            }

            let side = vec3<i32>(negative) * n.y;
            let rgb_x = textureLoad(irradiance_volume_texture, vec3(point.x, point.y + side.x, point.z), 0).rgb;
            let rgb_y = textureLoad(irradiance_volume_texture, vec3(point.x, point.y + side.y, point.z + n.z), 0).rgb;
            let rgb_z = textureLoad(irradiance_volume_texture, vec3(point.x, point.y + side.z, point.z + 2 * n.z), 0).rgb;
            seen += (rgb_x * NN.x + rgb_y * NN.y + rgb_z * NN.z) * weight;
            seen_weight += weight;
        }

        var irradiance = vec3(0.0);
        if (seen_weight > 1e-4) {
            irradiance = seen / seen_weight;
        } else {
            // every point is behind a wall: as bevy, through all of them
            let uvw = stp / atlas_resolution;
            let neg_offset = vec3<f32>(negative) * 0.5;
            let uvw_x = uvw + vec3(0.0f, neg_offset.x, 0.0f);
            let uvw_y = uvw + vec3(0.0f, neg_offset.y, 1.0f / 3.0f);
            let uvw_z = uvw + vec3(0.0f, neg_offset.z, 2.0f / 3.0f);
            let rgb_x = textureSampleLevel(irradiance_volume_texture, irradiance_volume_sampler, uvw_x, 0.0).rgb;
            let rgb_y = textureSampleLevel(irradiance_volume_texture, irradiance_volume_sampler, uvw_y, 0.0).rgb;
            let rgb_z = textureSampleLevel(irradiance_volume_texture, irradiance_volume_sampler, uvw_z, 0.0).rgb;
            irradiance = rgb_x * NN.x + rgb_y * NN.y + rgb_z * NN.z;
        }

        total_irradiance += irradiance * query_result.intensity * query_result.weight;
        total_weight += query_result.weight;
    }

    if (total_weight != 0.0) {
        total_irradiance /= total_weight;
    }

    return total_irradiance;
}
