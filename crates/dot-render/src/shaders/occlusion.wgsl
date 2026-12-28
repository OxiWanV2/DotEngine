// Lecture à travers les trous comblés.
fn spot_at(pixel: vec2i) -> vec3f {
    let last = vec2i(view.size) - 1;
    let inside = clamp(pixel, vec2i(0), last);
    let depth = textureLoad(depth_map, inside, 0).r;
    return position_at(vec2f(inside) + 0.5, max(depth, 1.0e-7));
}

fn normal_at(pixel: vec2i, eye: vec3f) -> vec3f {
    let packed = textureLoad(normal_map, source_pixel(pixel), 0);
    return select(eye, normalize(packed.xyz * 2.0 - 1.0), packed.w > 0.5);
}

const STEPS = 5u;
const CONTACT_STEPS = 8u;

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec2f {
    let pixel = vec2i(position.xy);
    let depth = textureLoad(depth_map, pixel, 0).r;
    if depth <= 0.0 {
        return vec2f(1.0);
    }
    let flat_view = (view.flags & VIEW_FLAT) != 0u;
    let p = position_at(position.xy, depth);
    let along = dot(p, view.forward.xyz);
    let eye = select(-normalize(p), -view.forward.xyz, flat_view);
    let normal = normal_at(pixel, eye);
    let ratio = view.focal / select(max(along, view.near), 1.0, flat_view);
    let noise = frame_noise(position.xy);
    let shift = fract(noise * 7.13 + 0.37);

    // Horizons de part et d'autre du pixel, dans un plan qui tourne à chaque image.
    let turn = noise * PI;
    let spin = vec2f(cos(turn), sin(turn));
    let slice = view.right.xyz * spin.x + view.up.xyz * spin.y;
    let axis = normalize(cross(slice, eye));
    let flattened = normal - axis * dot(normal, axis);
    let weight = max(length(flattened), 1.0e-3);
    let ortho = slice - eye * dot(slice, eye);
    let lean = acos(clamp(dot(flattened, eye) / weight, 0.0, 1.0)) * sign(dot(ortho, flattened));
    let reach = clamp(ambiance.radius * ratio, 3.0, 96.0);
    let radius = reach / ratio;

    var open = 0.0;
    for (var side = 0u; side < 2u; side++) {
        let way = f32(side) * 2.0 - 1.0;
        var horizon = -1.0;
        for (var i = 0u; i < STEPS; i++) {
            let share = (f32(i) + shift) / f32(STEPS);
            let stride = max(share * share * reach, f32(i) + 1.0) * way;
            let other = spot_at(pixel + vec2i(round(vec2f(spin.x, -spin.y) * stride))) - p;
            let distance = max(length(other), 1.0e-6);
            let fade = clamp((1.0 - distance / radius) / 0.6, 0.0, 1.0);
            horizon = max(horizon, mix(-1.0, dot(other / distance, eye), fade));
        }
        let bend = lean + clamp(way * acos(clamp(horizon, -1.0, 1.0)) - lean, -0.5 * PI, 0.5 * PI);
        open += weight * (cos(lean) + 2.0 * bend * sin(lean) - cos(2.0 * bend - lean)) * 0.25;
    }

    // Ombre de contact : courte marche vers le soleil dans l'image.
    var lit = 1.0;
    let length_ = min(ambiance.radius * 0.4, 40.0 / ratio);
    if dot(normal, ambiance.sun.xyz) > 0.0 && (ambiance.flags & SUN_SHADOWS) != 0u {
        for (var i = 0u; i < CONTACT_STEPS; i++) {
            let share = (f32(i) + shift + 0.3) / f32(CONTACT_STEPS);
            let q = p + normal * 1.5 / ratio + ambiance.sun.xyz * length_ * share;
            let clip = view.clip * vec4f(q, 1.0);
            let ndc = clip.xy / clip.w;
            if any(abs(ndc) > vec2f(1.0)) {
                break;
            }
            let there = vec2i((ndc * vec2f(0.5, -0.5) + 0.5) * view.size);
            let gap = dot(q - spot_at(there), view.forward.xyz);
            if gap > 1.5 / ratio && gap < length_ * 0.6 {
                lit = share * 0.5;
                break;
            }
        }
    }
    return vec2f(clamp(open, 0.0, 1.0), lit);
}
