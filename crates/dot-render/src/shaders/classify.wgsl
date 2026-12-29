struct Counters {
    batches: u32,
    quads: atomic<u32>,
    cubes: atomic<u32>,
    generated: atomic<u32>,
    // Paquets de détails à montrer, puis demandés, puis à calculer.
    packs: atomic<u32>,
    wishes: atomic<u32>,
    fresh: atomic<u32>,
    // Détails souhaités sans limite de place, et paquets occupés dans le cache.
    wanted: atomic<u32>,
    held: atomic<u32>,
    // Petits points tracés dès le tri.
    specks: atomic<u32>,
}

// Places disponibles dans les listes.
struct Lists {
    loose: u32,
    capacity: u32,
    detail: u32,
    packs: u32,
    wishes: u32,
    budget: u32,
    // Nul si l'image précédente ne dit rien de celle-ci.
    pyramid: u32,
}

@group(2) @binding(0) var<storage, read_write> counters: Counters;
@group(2) @binding(1) var<storage, read_write> quads: array<u32>;
@group(2) @binding(2) var<storage, read_write> cubes: array<u32>;
@group(2) @binding(3) var<uniform> lists: Lists;
@group(2) @binding(8) var pyramid: texture_2d<f32>;

var<workgroup> quad_count: atomic<u32>;
var<workgroup> cube_count: atomic<u32>;
var<workgroup> speck_count: atomic<u32>;
var<workgroup> near_quads: array<u32, BATCH_DOTS>;
// Trois faces au plus se voient d'un cube.
var<workgroup> near_cubes: array<u32, BATCH_DOTS * 3u>;
var<workgroup> first_quad: u32;
var<workgroup> first_cube: u32;

// Vrai si une boule touche l'image, à un pixel près.
fn on_screen(position: vec3f, radius: f32) -> bool {
    let along = distance_along(position);
    if (view.flags & VIEW_FLAT) == 0u && along + radius < view.near {
        return false;
    }
    let clip = view.clip * vec4f(position, 1.0);
    let pixel = 2.0 / view.size;
    let scale = pixel * view.focal;
    // Les bords d'une image en perspective s'écartent : une boule les touche de biais.
    let reach = select(sqrt(1.0 + scale * scale), scale, (view.flags & VIEW_FLAT) != 0u);
    return !any(abs(clip.xy) > clip.w * (1.0 + pixel) + radius * reach);
}

fn is_visible(found: Dot) -> bool {
    let surface = surfaces[found.surface];
    // Distance du centre aux coins d'un cube, ou d'un carré.
    let corner = found.radius * select(1.42, 1.74, (surface.flags & CUBE) != 0u);
    if found.radius <= 0.0 || surface.alpha <= 0.0 || !on_screen(found.position, corner) {
        return false;
    }
    if (surface.flags & WAVES) != 0u && (view.flags & VIEW_SHADOW) != 0u {
        // L'eau laisse passer le soleil jusqu'au fond.
        return false;
    }
    if (surface.flags & SOLID) != 0u && (surface.flags & CUBE) == 0u && found.has_normal {
        // Une marge garde les points de la silhouette malgré l'imprécision des normales.
        return dot(found.normal, sight(found.position)) < 0.2;
    }
    return true;
}

fn sort_dot(id: u32) {
    let found = fetch(id);
    if !found.kept || (wants_detail(id, found) && plant(id)) || !is_visible(found) {
        return;
    }
    let is_cube = (surfaces[found.surface].flags & CUBE) != 0u;
    if is_cube && found.pixels > CUBE_PIXELS && (id & SIDE_MASK) == 0u {
        let shares = face_shares(id, found);
        let along = sight(found.position) * found.axes;
        for (var axis = 0u; axis < 3u; axis++) {
            if shares[axis] > 0.0 {
                let face = select(axis, axis + 3u, along[axis] > 0.0);
                near_cubes[atomicAdd(&cube_count, 1u)] = id | face << SIDE_SHIFT;
            }
        }
    } else if splash(id, found) {
        atomicAdd(&speck_count, 1u);
    } else {
        near_quads[atomicAdd(&quad_count, 1u)] = id;
    }
}

fn append(slot: u32) {
    workgroupBarrier();
    if slot == 0u {
        first_quad = atomicAdd(&counters.quads, atomicLoad(&quad_count));
        first_cube = atomicAdd(&counters.cubes, atomicLoad(&cube_count));
        atomicAdd(&counters.specks, atomicLoad(&speck_count));
    }
    workgroupBarrier();
    if slot < atomicLoad(&quad_count) && first_quad + slot < lists.capacity {
        quads[first_quad + slot] = near_quads[slot];
    }
    for (var index = slot; index < atomicLoad(&cube_count); index += BATCH_DOTS) {
        if first_cube + index < lists.capacity {
            cubes[first_cube + index] = near_cubes[index];
        }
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
