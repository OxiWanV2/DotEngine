@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var depth_map: texture_2d<f32>;
@group(0) @binding(2) var albedo_map: texture_2d<f32>;

struct Filled {
    @location(0) depth: f32,
    @location(1) source: u32,
}

const RING = array(
    vec2i(1, 0), vec2i(1, 1), vec2i(0, 1), vec2i(-1, 1),
    vec2i(-1, 0), vec2i(-1, -1), vec2i(0, -1), vec2i(1, -1),
);
const REACH = 2;

fn far_distance(depth: f32) -> f32 {
    if (view.flags & VIEW_FLAT) != 0u {
        return (1.0 - depth) * 2.0 * view.reach;
    }
    return select(1.0e12, view.near / depth, depth > 0.0);
}

// Un pixel presque entouré par une même surface fermée, plus proche que lui, est un trou
// entre deux points : il reprend le contenu du voisin.
@fragment
fn main(@builtin(position) position: vec4f) -> Filled {
    let pixel = vec2i(position.xy);
    let last = vec2i(textureDimensions(depth_map)) - 1;
    let own = textureLoad(depth_map, pixel, 0).r;
    let limit = far_distance(own);
    let threshold = limit - max(limit * 0.02, 1.5 / view.focal);

    var closer = 0u;
    var nearest = 1.0e12;
    var farthest = 0.0;
    var best = vec2i(0);
    var best_depth = own;
    var best_step = 9;
    for (var i = 0u; i < 8u; i++) {
        for (var step = 1; step <= REACH; step++) {
            let other = pixel + RING[i] * step;
            if any(other < vec2i(0)) || any(other > last) {
                break;
            }
            let depth = textureLoad(depth_map, other, 0).r;
            let distance = far_distance(depth);
            if distance < threshold && textureLoad(albedo_map, other, 0).a > 0.75 {
                closer |= 1u << i;
                nearest = min(nearest, distance);
                farthest = max(farthest, distance);
                if step < best_step {
                    best_step = step;
                    best = other - pixel;
                    best_depth = depth;
                }
                break;
            }
        }
    }

    // Plus longue ouverture : le coin d'un objet laisse au moins trois directions libres.
    let twice = closer | closer << 8u;
    let open = ~twice & 0xffffu;
    let is_hole = closer != 0u && (open & open >> 1u & open >> 2u & 0xffu) == 0u;
    if !is_hole || farthest > nearest * 1.1 + 6.0 / view.focal {
        return Filled(own, 12u);
    }
    return Filled(best_depth, u32((best.y + 2) * 5 + best.x + 2));
}
