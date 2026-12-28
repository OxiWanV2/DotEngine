struct Counters {
    batches: u32,
    quads: atomic<u32>,
    cubes: atomic<u32>,
    unused: u32,
}

struct Lists {
    loose: u32,
    capacity: u32,
    unused: vec2u,
}

@group(2) @binding(0) var<storage, read_write> counters: Counters;
@group(2) @binding(1) var<storage, read_write> quads: array<u32>;
@group(2) @binding(2) var<storage, read_write> cubes: array<u32>;
@group(2) @binding(3) var<uniform> lists: Lists;

// En dessous, une police cube ne se distingue plus d'un disque de même surface.
const CUBE_PIXELS = 2.5;

var<workgroup> quad_count: atomic<u32>;
var<workgroup> cube_count: atomic<u32>;
var<workgroup> near_quads: array<u32, BATCH_DOTS>;
var<workgroup> near_cubes: array<u32, BATCH_DOTS>;
var<workgroup> first_quad: u32;
var<workgroup> first_cube: u32;

fn is_visible(dot_: Dot) -> bool {
    if !dot_.kept {
        return false;
    }
    let along = distance_along(dot_.position);
    let flat_view = (view.flags & VIEW_FLAT) != 0u;
    if !flat_view && along + dot_.radius < view.near {
        return false;
    }
    let clip = view.clip * vec4f(dot_.position, 1.0);
    let margin = clip.w + 2.0 * (dot_.pixels + 1.0) / view.size * clip.w;
    if any(abs(clip.xy) > margin) {
        return false;
    }
    let flags = surfaces[dot_.surface].flags;
    if (flags & SOLID) != 0u && (flags & CUBE) == 0u && dot_.has_normal {
        // Une marge garde les points de la silhouette malgré l'imprécision des normales.
        return dot(dot_.normal, sight(dot_.position)) < 0.2;
    }
    return true;
}

fn sort_dot(id: u32) {
    let found = fetch(id);
    if !is_visible(found) {
        return;
    }
    if (surfaces[found.surface].flags & CUBE) != 0u && found.pixels > CUBE_PIXELS {
        near_cubes[atomicAdd(&cube_count, 1u)] = id;
    } else {
        near_quads[atomicAdd(&quad_count, 1u)] = id;
    }
}

fn append(slot: u32) {
    workgroupBarrier();
    if slot == 0u {
        first_quad = atomicAdd(&counters.quads, atomicLoad(&quad_count));
        first_cube = atomicAdd(&counters.cubes, atomicLoad(&cube_count));
    }
    workgroupBarrier();
    if slot < atomicLoad(&quad_count) && first_quad + slot < lists.capacity {
        quads[first_quad + slot] = near_quads[slot];
    }
    if slot < atomicLoad(&cube_count) && first_cube + slot < lists.capacity {
        cubes[first_cube + slot] = near_cubes[slot];
    }
}

@compute @workgroup_size(128)
fn classify(
    @builtin(workgroup_id) group: vec3u,
    @builtin(local_invocation_index) slot: u32,
) {
    let index = group.y * 256u + group.x;
    if index < counters.batches {
        let batch = batches[index];
        if batch.first + slot < draws[batch.draw].count {
            sort_dot(index * BATCH_DOTS + slot);
        }
    }
    append(slot);
}

@compute @workgroup_size(128)
fn classify_loose(
    @builtin(workgroup_id) group: vec3u,
    @builtin(local_invocation_index) slot: u32,
) {
    let index = (group.y * 256u + group.x) * BATCH_DOTS + slot;
    if index < lists.loose {
        sort_dot(LOOSE | index);
    }
    append(slot);
}
