struct Counters {
    batches: atomic<u32>,
    quads: atomic<u32>,
    cubes: atomic<u32>,
    unused: u32,
}

struct Cull {
    draws: u32,
    capacity: u32,
    // Taille du premier niveau de la pyramide, zéro si elle n'est pas utilisable.
    pyramid: vec2u,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> nodes: array<Node>;
@group(0) @binding(2) var<storage, read> instances: array<Instance>;
@group(0) @binding(3) var<storage, read> draws: array<Draw>;
@group(0) @binding(4) var<storage, read_write> batches: array<Batch>;
@group(0) @binding(5) var<storage, read_write> counters: Counters;
@group(0) @binding(6) var<uniform> cull: Cull;
@group(0) @binding(7) var pyramid: texture_2d<f32>;

// Le voisinage est élargi de ce que la caméra a pu découvrir depuis l'image précédente.
fn is_hidden(node: Node, instance: Instance, pad: f32) -> bool {
    if cull.pyramid.x == 0u {
        return false;
    }
    var low = vec2f(1.0e9);
    var high = vec2f(-1.0e9);
    var nearest = 0.0;
    for (var i = 0u; i < 8u; i++) {
        let corner = vec3f(vec3u(i & 1u, i >> 1u & 1u, i >> 2u));
        let spot = node.low - pad + corner * (node.size + 2.0 * pad);
        let clip = view.past * vec4f(vec4f(spot, 1.0) * instance.past, 1.0);
        if clip.w <= view.near {
            return false;
        }
        let ndc = clip.xyz / clip.w;
        let pixel = (vec2f(ndc.x, -ndc.y) * 0.5 + 0.5) * view.size;
        low = min(low, pixel);
        high = max(high, pixel);
        nearest = max(nearest, ndc.z);
    }
    let farthest = farthest_depth(low - 2.0, high + 2.0);
    if nearest >= farthest {
        return false;
    }
    if (view.flags & VIEW_FLAT) != 0u {
        return true;
    }
    let slide = 4.0 * length(view.shift) * view.focal * farthest / view.near;
    return slide < 1.0 || nearest < farthest_depth(low - slide - 2.0, high + slide + 2.0);
}

fn farthest_depth(low: vec2f, high: vec2f) -> f32 {
    if any(low < vec2f(0.0)) || any(high >= view.size) {
        return 0.0;
    }
    let extent = max(high.x - low.x, high.y - low.y) * 0.5;
    let level = u32(clamp(ceil(log2(max(extent, 1.0) / 2.0)), 0.0, f32(textureNumLevels(pyramid) - 1u)));
    let from_texel = vec2u(low * 0.5) >> vec2u(level);
    let to_texel = min(vec2u(high * 0.5) >> vec2u(level), textureDimensions(pyramid, level) - 1u);
    var farthest = 1.0;
    for (var y = from_texel.y; y <= to_texel.y; y++) {
        for (var x = from_texel.x; x <= to_texel.x; x++) {
            farthest = min(farthest, textureLoad(pyramid, vec2u(x, y), level).r);
        }
    }
    return farthest;
}

@compute @workgroup_size(64)
fn cull_draws(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= cull.draws {
        return;
    }
    let draw = draws[id.x];
    let pad = exp2(f32(draw.flags >> 16u) / 512.0 - 32.0);
    if is_hidden(nodes[draw.node], instances[draw.instance], pad) {
        return;
    }
    let count = (draw.count + BATCH_DOTS - 1u) / BATCH_DOTS;
    let start = atomicAdd(&counters.batches, count);
    for (var i = 0u; i < count && start + i < cull.capacity; i++) {
        batches[start + i] = Batch(id.x, i * BATCH_DOTS);
    }
}
