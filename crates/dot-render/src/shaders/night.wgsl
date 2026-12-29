// Étoiles réparties sur un cube autour de l'observateur : une au plus par case.
const STAR_CELLS = 110.0;
const GALAXY = vec3f(0.62, 0.31, -0.72);

fn shuffle(seed: vec3u) -> vec4f {
    var v = vec4u(seed, seed.x ^ (seed.y << 8u) ^ (seed.z << 16u)) * 1664525u + 1013904223u;
    v += v.yzxy * v.wxyz;
    v ^= v >> vec4u(16u);
    v += v.yzxy * v.wxyz;
    return vec4f(v >> vec4u(8u)) / 16777216.0;
}

fn haze_noise(p: vec3f) -> f32 {
    let cell = floor(p);
    let t = p - cell;
    let s = t * t * (3.0 - 2.0 * t);
    let base = vec3u(vec3i(cell) + 4096);
    var layers = vec2f(0.0);
    for (var z = 0u; z < 2u; z++) {
        let a = shuffle(base + vec3u(0u, 0u, z)).x;
        let b = shuffle(base + vec3u(1u, 0u, z)).x;
        let c = shuffle(base + vec3u(0u, 1u, z)).x;
        let d = shuffle(base + vec3u(1u, 1u, z)).x;
        layers[z] = mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
    }
    return mix(layers.x, layers.y, s.z);
}

// Densité de la voie lactée dans une direction, assombrie par ses nuages de poussière.
fn galaxy(direction: vec3f) -> f32 {
    let height = dot(direction, normalize(GALAXY));
    let band = exp(-height * height * 22.0);
    if band < 0.01 {
        return 0.0;
    }
    let coarse = haze_noise(direction * 5.0) * 0.6 + haze_noise(direction * 13.0) * 0.4;
    let fine = haze_noise(direction * 34.0) * 0.6 + haze_noise(direction * 80.0) * 0.4;
    let dust = smoothstep(0.4, 0.75, coarse * 0.7 + fine * 0.3) * exp(-height * height * 160.0);
    return band * (0.25 + 1.1 * coarse * (0.55 + 0.9 * fine)) * (1.0 - 0.8 * dust);
}

fn stars(direction: vec3f) -> vec3f {
    let size = abs(direction);
    var face = 2u;
    if size.x >= size.y && size.x >= size.z {
        face = 0u;
    } else if size.y >= size.z {
        face = 1u;
    }
    let depth = direction[face];
    let flat_place = vec2f(direction[(face + 1u) % 3u], direction[(face + 2u) % 3u]) / abs(depth);
    let place = (flat_place * 0.5 + 0.5) * STAR_CELLS;
    let cell = floor(place);
    let side = face * 2u + select(0u, 1u, depth < 0.0);
    let random = shuffle(vec3u(vec2u(cell), side));
    let nature = shuffle(vec3u(vec2u(cell) + 977u, side));

    let around = galaxy(direction);
    var light = vec3f(0.62, 0.68, 0.85) * around * around * 0.009;
    if nature.x < 0.2 + 0.4 * around {
        let spot = (cell + 0.12 + 0.76 * random.xy) / STAR_CELLS * 2.0 - 1.0;
        var toward = vec3f(0.0);
        toward[face] = sign(depth);
        toward[(face + 1u) % 3u] = spot.x;
        toward[(face + 2u) % 3u] = spot.y;
        // Une étoile est plus petite qu'un pixel : son éclat seul la distingue.
        let gap = length(cross(direction, normalize(toward))) * view.focal;
        let shine = 0.006 + 0.5 * pow(random.z, 14.0) + 0.035 * random.z * random.z;
        let tint = mix(vec3f(1.0, 0.78, 0.55), vec3f(0.7, 0.82, 1.0), smoothstep(0.05, 0.6, random.w));
        light += tint * shine * exp(-gap * gap / (0.55 + 1.2 * shine));
    }
    // Près de l'horizon, l'air les éteint.
    return light * smoothstep(0.0, 0.22, direction.y);
}

// Couleur du disque de la lune, éclairé par le soleil, puis part du regard qu'il occupe.
fn moon_face(direction: vec3f) -> vec4f {
    let axis = ambiance.moon.xyz;
    let edge = ambiance.moon.w;
    let along = dot(direction, axis);
    if along < edge || all(ambiance.moon_color.rgb == vec3f(0.0)) {
        return vec4f(0.0);
    }
    let radius = sqrt(1.0 - edge * edge);
    let across = (direction - axis * along) / radius;
    let gone = min(dot(across, across), 1.0);
    let normal = across - axis * sqrt(1.0 - gone);
    let seas = haze_noise(normal * 2.3 + 7.0) * 0.65 + haze_noise(normal * 6.0 + 3.0) * 0.35;
    let ground = mix(0.45, 1.0, smoothstep(0.36, 0.6, seas));
    let lit = smoothstep(-0.05, 0.25, dot(normal, ambiance.day.xyz));
    let cover = 1.0 - smoothstep(0.93, 1.0, sqrt(gone));
    return vec4f(ambiance.moon_color.rgb * ground * (lit + 0.015), cover);
}
