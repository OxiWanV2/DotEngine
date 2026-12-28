// Mêmes formules que dot_core::noise : une règle donne le même résultat sur les deux.
const FAR = 1.0e6;

fn corner(value: u32) -> vec3f {
    return vec3f(vec3u(value, value >> 10u, value >> 20u) & vec3u(1023u)) / 511.5 - 1.0;
}

fn noise(at: vec3f, seed: u32) -> f32 {
    let place = clamp(at, vec3f(-FAR), vec3f(FAR));
    let cell = vec3u(vec3i(floor(place)));
    let f = place - floor(place);
    let g = f - 1.0;
    let fade = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let back = hash(cell.z ^ seed);
    let front = hash((cell.z + 1u) ^ seed);
    let rows = vec4u(hash(cell.y ^ back), hash((cell.y + 1u) ^ back), hash(cell.y ^ front), hash((cell.y + 1u) ^ front));
    let near = cell.x;
    let far = cell.x + 1u;
    let a = mix(dot(corner(hash(near ^ rows.x)), f), dot(corner(hash(far ^ rows.x)), vec3f(g.x, f.yz)), fade.x);
    let b = mix(dot(corner(hash(near ^ rows.y)), vec3f(f.x, g.y, f.z)), dot(corner(hash(far ^ rows.y)), vec3f(g.xy, f.z)), fade.x);
    let c = mix(dot(corner(hash(near ^ rows.z)), vec3f(f.xy, g.z)), dot(corner(hash(far ^ rows.z)), vec3f(g.x, f.y, g.z)), fade.x);
    let d = mix(dot(corner(hash(near ^ rows.w)), vec3f(f.x, g.yz)), dot(corner(hash(far ^ rows.w)), g), fade.x);
    return 1.4 * mix(mix(a, b, fade.y), mix(c, d, fade.y), fade.z);
}

fn fbm(at: vec3f, octaves: u32, seed: u32) -> f32 {
    var total = 0.0;
    var weight = 0.0;
    var amplitude = 1.0;
    var place = at;
    for (var octave = 0u; octave < min(octaves, 8u); octave++) {
        total += amplitude * noise(place, seed + octave);
        weight += amplitude;
        amplitude *= 0.5;
        place = place * 2.0 + 17.3;
    }
    return total / max(weight, 1.0);
}

fn ridges(at: vec3f, octaves: u32, seed: u32) -> f32 {
    var total = 0.0;
    var weight = 0.0;
    var amplitude = 1.0;
    var place = at;
    for (var octave = 0u; octave < min(octaves, 8u); octave++) {
        let crest = max(1.0 - abs(noise(place, seed + octave)), 0.0);
        total += amplitude * crest * crest;
        weight += amplitude;
        amplitude *= 0.5;
        place = place * 2.0 + 17.3;
    }
    return min(total / max(weight, 1.0), 1.0);
}

fn cells(at: vec3f, seed: u32) -> vec3f {
    let place = clamp(at, vec3f(-FAR), vec3f(FAR));
    let cell = vec3u(vec3i(floor(place)));
    let inside = place - floor(place);
    var first = 64.0;
    var second = 64.0;
    var identity = 0u;
    for (var z = 0u; z < 3u; z++) {
        let layer = hash((cell.z + z - 1u) ^ seed);
        for (var y = 0u; y < 3u; y++) {
            let row = hash((cell.y + y - 1u) ^ layer);
            for (var x = 0u; x < 3u; x++) {
                let value = hash((cell.x + x - 1u) ^ row);
                let gap = vec3f(f32(x), f32(y), f32(z)) - 0.5 + corner(value) * 0.5 - inside;
                let square = dot(gap, gap);
                if square < first {
                    second = first;
                    first = square;
                    identity = value;
                } else {
                    second = min(second, square);
                }
            }
        }
    }
    return vec3f(sqrt(first), sqrt(second), unit(hash(identity)));
}
