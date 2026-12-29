struct Settle {
    // Part de l'image courante, un pour ignorer le passé.
    fresh: f32,
    // Moyenne sans rejet, pour une image fixe.
    still: u32,
    unused: vec2u,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var color_map: texture_2d<f32>;
@group(0) @binding(2) var depth_map: texture_2d<f32>;
@group(0) @binding(3) var velocity_map: texture_2d<f32>;
@group(0) @binding(4) var source_map: texture_2d<u32>;
@group(0) @binding(5) var history_map: texture_2d<f32>;
@group(0) @binding(6) var smooth_sampler: sampler;
@group(0) @binding(7) var<uniform> settle: Settle;

fn luminance(color: vec3f) -> f32 {
    return dot(color, vec3f(0.2126, 0.7152, 0.0722));
}

// Comprime les hautes lumières pendant la moyenne : un point très brillant ne scintille plus.
fn compress(color: vec3f) -> vec3f {
    return color / (1.0 + luminance(color));
}

fn expand(color: vec3f) -> vec3f {
    return color / max(1.0 - luminance(color), 1.0e-3);
}

fn to_chroma(c: vec3f) -> vec3f {
    return vec3f(dot(c, vec3f(0.25, 0.5, 0.25)), dot(c, vec3f(0.5, 0.0, -0.5)), dot(c, vec3f(-0.25, 0.5, -0.25)));
}

fn from_chroma(c: vec3f) -> vec3f {
    return vec3f(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

fn motion_at(pixel: vec2i) -> vec2f {
    // Le mouvement du voisin le plus proche garde nets les bords des objets.
    let last = vec2i(view.size) - 1;
    var nearest = -1.0;
    var closest = pixel;
    for (var i = 0; i < 9; i++) {
        let other = clamp(pixel + vec2i(i % 3 - 1, i / 3 - 1), vec2i(0), last);
        let depth = textureLoad(depth_map, other, 0).r;
        if depth > nearest {
            nearest = depth;
            closest = other;
        }
    }
    if nearest <= 0.0 {
        // Le fond est à l'infini : seule la rotation de la caméra le déplace.
        let ndc = (vec2f(pixel) + 0.5) / view.size * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
        let ray = view.forward.xyz + view.right.xyz * view.right.w * ndc.x + view.up.xyz * view.up.w * ndc.y;
        let past = view.past * vec4f(ray, 0.0);
        if (view.flags & VIEW_FLAT) != 0u || past.w <= 0.0 {
            return vec2f(0.0);
        }
        return (ndc - past.xy / past.w) * vec2f(0.5, -0.5);
    }
    let code = i32(textureLoad(source_map, closest, 0).r);
    return textureLoad(velocity_map, closest + vec2i(code % 5 - 2, code / 5 - 2), 0).xy;
}

// Filtre de Catmull-Rom en neuf lectures ramenées à cinq : le passé reste net malgré des
// rééchantillonnages successifs.
fn sample_history(uv: vec2f) -> vec3f {
    let spot = uv * view.size;
    let centre = floor(spot - 0.5) + 0.5;
    let f = spot - centre;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let near = (centre - 1.0) / view.size;
    let middle = (centre + w2 / w12) / view.size;
    let far = (centre + 2.0) / view.size;
    let taps = array(
        vec3f(middle, w12.x * w12.y),
        vec3f(near.x, middle.y, w0.x * w12.y),
        vec3f(far.x, middle.y, w3.x * w12.y),
        vec3f(middle.x, near.y, w12.x * w0.y),
        vec3f(middle.x, far.y, w12.x * w3.y),
    );
    var total = vec3f(0.0);
    var weight = 0.0;
    for (var i = 0; i < 5; i++) {
        total += textureSampleLevel(history_map, smooth_sampler, taps[i].xy, 0.0).rgb * taps[i].z;
        weight += taps[i].z;
    }
    return max(total / weight, vec3f(0.0));
}

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = vec2i(position.xy);
    let last = vec2i(view.size) - 1;
    var mean = vec3f(0.0);
    var square = vec3f(0.0);
    var fresh = vec3f(0.0);
    var weight = 0.0;
    var is_wet = false;
    for (var i = 0; i < 9; i++) {
        let offset = vec2i(i % 3 - 1, i / 3 - 1);
        let sample = textureLoad(color_map, clamp(pixel + offset, vec2i(0), last), 0);
        let color = to_chroma(compress(sample.rgb));
        is_wet |= sample.a < 0.5;
        mean += color;
        square += color * color;
        // Distance entre le centre du pixel et l'endroit réellement échantillonné.
        let away = vec2f(offset) - view.jitter;
        let share = exp(-2.29 * dot(away, away));
        fresh += color * share;
        weight += share;
    }
    fresh /= weight;
    if settle.fresh >= 1.0 {
        return vec4f(expand(from_chroma(fresh)), 1.0);
    }

    let motion = motion_at(pixel);
    let uv = position.xy / view.size - motion;
    if any(uv < vec2f(0.0)) || any(uv > vec2f(1.0)) {
        return vec4f(expand(from_chroma(fresh)), 1.0);
    }
    if settle.still != 0u {
        let past = to_chroma(compress(textureLoad(history_map, pixel, 0).rgb));
        return vec4f(expand(from_chroma(mix(past, fresh, settle.fresh))), 1.0);
    }

    var past = to_chroma(compress(sample_history(uv)));
    var count = 9.0;
    if is_wet {
        // Neuf pixels peuvent tous tomber sur l'eau et faire oublier le fond : on regarde plus loin.
        for (var i = 0; i < 25; i++) {
            let offset = vec2i(i % 5 - 2, i / 5 - 2);
            if max(abs(offset.x), abs(offset.y)) == 2 {
                let sample = textureLoad(color_map, clamp(pixel + offset, vec2i(0), last), 0).rgb;
                let color = to_chroma(compress(sample));
                mean += color;
                square += color * color;
            }
        }
        count = 25.0;
    }
    mean /= count;
    let spread = sqrt(max(square / count - mean * mean, vec3f(0.0))) * 1.25 + 1.0e-4;
    let offset = past - mean;
    let excess = max(max(abs(offset.x / spread.x), abs(offset.y / spread.y)), abs(offset.z / spread.z));
    past = mean + offset / max(excess, 1.0);

    // Un mouvement rapide estompe le passé un peu plus vite.
    let speed = length(motion * view.size);
    let share = mix(settle.fresh, min(settle.fresh * 2.5, 1.0), clamp(speed / 24.0, 0.0, 1.0));
    return vec4f(expand(from_chroma(mix(past, fresh, share))), 1.0);
}
