struct Lamp {
    position: vec3f,
    reach: f32,
    color: vec3f,
    size: f32,
    direction: vec3f,
    // Cosinus du bord d'un projecteur, -1 pour une lampe qui éclaire partout.
    edge: f32,
}

@group(0) @binding(7) var<storage, read> lamps: array<Lamp>;
@group(0) @binding(8) var sky_map: texture_2d<f32>;
@group(0) @binding(9) var sky_sampler: sampler;
@group(0) @binding(10) var shadow_map: texture_depth_2d_array;
@group(0) @binding(11) var shadow_sampler: sampler_comparison;
@group(0) @binding(15) var openness_map: texture_3d<f32>;
@group(0) @binding(16) var<storage, read> lamp_masks: array<u32>;

// Grille des lampes, comme dans `lamps.rs`.
const LAMP_TILE = 64u;
const LAMP_SLICES = 64.0;
const LAMP_WORDS = 8u;

fn sky_at(direction: vec3f, level: f32) -> vec3f {
    let turn = atan2(direction.z, direction.x) / (2.0 * PI);
    let height = asin(clamp(direction.y, -1.0, 1.0)) / (0.5 * PI);
    let v = 0.5 - 0.5 * sign(height) * sqrt(abs(height));
    return textureSampleLevel(sky_map, sky_sampler, vec2f(turn, v), level).rgb * ambiance.sky_gain;
}

fn ambient_at(n: vec3f) -> vec3f {
    let h = &ambiance.harmonics;
    let light = (*h)[0].rgb * 0.282095
        + 0.488603 * ((*h)[1].rgb * n.y + (*h)[2].rgb * n.z + (*h)[3].rgb * n.x)
        + 1.092548 * ((*h)[4].rgb * n.x * n.y + (*h)[5].rgb * n.y * n.z + (*h)[7].rgb * n.x * n.z)
        + 0.315392 * (*h)[6].rgb * (3.0 * n.z * n.z - 1.0)
        + 0.546274 * (*h)[8].rgb * (n.x * n.x - n.y * n.y);
    return max(light, vec3f(0.0)) * ambiance.sky_gain;
}

fn shadow_depth(cascade: u32, p: vec3f) -> vec3f {
    let clip = ambiance.cascades[cascade].clip * vec4f(p, 1.0);
    return vec3f(clip.x * 0.5 + 0.5, 0.5 - clip.y * 0.5, clip.z);
}

// Part du soleil visible, avec une pénombre qui s'élargit avec la distance à l'obstacle.
fn sun_visibility(p: vec3f, n: vec3f, pixel: vec2f) -> f32 {
    if (ambiance.flags & SUN_SHADOWS) == 0u {
        return 1.0;
    }
    let slope = 1.0 - clamp(dot(n, ambiance.sun.xyz), 0.0, 1.0);
    let noise = frame_noise(pixel);
    for (var i = 0u; i < 4u; i++) {
        let texel = ambiance.cascades[i].texel;
        let reach = ambiance.cascades[i].reach;
        let spot = shadow_depth(i, p + n * texel * (1.0 + 2.0 * slope));
        let margin = 0.02;
        if any(spot.xy < vec2f(margin)) || any(spot.xy > vec2f(1.0 - margin)) || spot.z <= 0.0 {
            continue;
        }
        let side = f32(textureDimensions(shadow_map).x);
        let bias = texel * (0.6 + 1.5 * slope) / reach;
        let depth = min(spot.z + bias, 1.0);
        let turn = noise * 6.2831853;

        var blocked = 0.0;
        var gap = 0.0;
        let search = clamp(ambiance.sun_color.w * 40.0 / texel, 2.0, 12.0) / side;
        for (var k = 0u; k < 6u; k++) {
            let angle = turn + f32(k) * 2.3999632;
            let offset = vec2f(cos(angle), sin(angle)) * sqrt((f32(k) + 0.5) / 6.0) * search;
            let texel_spot = vec2i((spot.xy + offset) * side);
            let nearest = textureLoad(shadow_map, texel_spot, i, 0);
            if nearest > depth {
                blocked += 1.0;
                gap += nearest - depth;
            }
        }
        if blocked == 0.0 {
            return 1.0;
        }
        let distance = gap / blocked * reach;
        let blur = clamp(distance * ambiance.sun_color.w / texel, 1.0, 14.0) / side;
        var lit = 0.0;
        for (var k = 0u; k < 10u; k++) {
            let angle = turn + f32(k) * 2.3999632;
            let offset = vec2f(cos(angle), sin(angle)) * sqrt((f32(k) + 0.5) / 10.0) * blur;
            lit += textureSampleCompareLevel(shadow_map, shadow_sampler, spot.xy + offset, i, depth);
        }
        lit /= 10.0;
        if i == 3u {
            // Au bout de la zone couverte, l'ombre s'efface au lieu d'être coupée.
            let edge = abs(spot.xy * 2.0 - 1.0);
            lit = mix(lit, 1.0, smoothstep(0.75, 0.94, max(edge.x, edge.y)));
        }
        return lit;
    }
    return 1.0;
}

// Part du ciel que voit une surface, prise dans la case qui la touche. Le bord de la boîte s'efface.
fn openness_at(p: vec3f, n: vec3f) -> f32 {
    let scale = ambiance.openness.w;
    if scale == 0.0 {
        return 1.0;
    }
    let size = ambiance.openness_size.xyz;
    let spot = (p - ambiance.openness.xyz) * scale + n * 0.5;
    let inside = min(spot, size - spot);
    let edge = min(inside.x, min(inside.y, inside.z));
    if edge <= 0.0 {
        return 1.0;
    }
    let value = textureSampleLevel(openness_map, sky_sampler, (spot / size).xzy, 0.0).r;
    return mix(1.0, value, smoothstep(0.0, 8.0, edge));
}

struct Skin {
    albedo: vec3f,
    normal: vec3f,
    roughness: f32,
    metallic: f32,
    translucency: f32,
}

// Lumière renvoyée vers l'œil par une source d'éclairement unitaire, au facteur π près.
fn reflect_light(skin: Skin, eye: vec3f, light: vec3f) -> vec3f {
    let facing = dot(skin.normal, light);
    let through = skin.translucency * (max(-facing, 0.0) * 0.6 + 0.4 * pow(max(-dot(eye, light), 0.0), 6.0));
    var result = skin.albedo * (1.0 - skin.metallic) * through;
    if facing <= 0.0 {
        return result;
    }
    let half_way = normalize(eye + light);
    let nh = max(dot(skin.normal, half_way), 0.0);
    let nv = max(dot(skin.normal, eye), 1.0e-3);
    let a = max(skin.roughness * skin.roughness, 0.003);
    let shape = nh * nh * (a * a - 1.0) + 1.0;
    let spread = a * a / (shape * shape);
    let shade = 0.5 / mix(2.0 * facing * nv, facing + nv, a);
    let base = mix(vec3f(0.04), skin.albedo, skin.metallic);
    let fresnel = base + (1.0 - base) * pow(1.0 - max(dot(half_way, light), 0.0), 5.0);
    result += skin.albedo * (1.0 - skin.metallic) * (1.0 - 0.6 * skin.translucency) * (1.0 - fresnel);
    return (result + spread * shade * fresnel) * facing;
}

// Part de l'environnement qui se reflète, d'après l'approximation analytique de Karis.
fn sky_gain(skin: Skin, eye: vec3f, direction: vec3f, occlusion: f32) -> vec3f {
    let nv = max(dot(skin.normal, eye), 0.0);
    let base = mix(vec3f(0.04), skin.albedo, skin.metallic);
    let r = skin.roughness * vec4f(-1.0, -0.0275, -0.572, 0.022) + vec4f(1.0, 0.0425, 1.04, -0.04);
    let a = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let scale = vec2f(-1.04, 1.04) * a + r.zw;
    // Un creux ne voit pas le ciel : le reflet s'éteint avec l'occlusion.
    let open = clamp(pow(nv + occlusion, exp2(-16.0 * skin.roughness - 1.0)) - 1.0 + occlusion, 0.0, 1.0);
    return (base * scale.x + scale.y) * open * smoothstep(-0.25, 0.1, dot(direction, skin.normal));
}

fn lamp_light(lamp: Lamp, p: vec3f, skin: Skin, eye: vec3f) -> vec3f {
    let toward = lamp.position - p;
    let square = dot(toward, toward);
    if square > lamp.reach * lamp.reach {
        return vec3f(0.0);
    }
    let light = toward * inverseSqrt(max(square, 1.0e-8));
    let edge = square / (lamp.reach * lamp.reach);
    let window = (1.0 - edge * edge) * (1.0 - edge * edge);
    var strength = window / max(square, lamp.size * lamp.size);
    if lamp.edge > -1.0 {
        strength *= smoothstep(lamp.edge, mix(lamp.edge, 1.0, 0.4), dot(-light, lamp.direction));
    }
    return lamp.color * strength * reflect_light(skin, eye, light);
}

fn light_of_lamps(pixel: vec2u, along: f32, p: vec3f, skin: Skin, eye: vec3f) -> vec3f {
    let grid = (vec2u(view.size) + LAMP_TILE - 1u) / LAMP_TILE;
    let tile = pixel / LAMP_TILE;
    let slice = u32(clamp(log2(max(along, 1.0e-6)) * 4.0 + 16.0, 0.0, LAMP_SLICES - 1.0));
    let across = (tile.y * grid.x + tile.x) * LAMP_WORDS;
    let deep = (grid.x * grid.y + slice) * LAMP_WORDS;
    var total = vec3f(0.0);
    for (var word = 0u; word * 32u < ambiance.lamps; word++) {
        var mask = lamp_masks[across + word] & lamp_masks[deep + word];
        while mask != 0u {
            total += lamp_light(lamps[word * 32u + firstTrailingBit(mask)], p, skin, eye);
            mask &= mask - 1u;
        }
    }
    return total;
}

// Brouillard exponentiel intégré le long du regard, teinté par le ciel à l'horizon. `open` est la
// part du ciel qui l'éclaire.
fn add_fog(color: vec3f, direction: vec3f, distance: f32, open: f32) -> vec3f {
    let density = ambiance.fog.x;
    if density <= 0.0 {
        return color;
    }
    let falloff = max(ambiance.fog.y, 1.0e-5);
    let slope = direction.y * falloff;
    let rise = min(distance, 1.0e6) * slope;
    let along = select((1.0 - exp(-clamp(rise, -40.0, 60.0))) / slope, min(distance, 1.0e6), abs(rise) < 1.0e-3);
    let thickness = density * exp(-clamp(ambiance.fog.z * falloff, -20.0, 60.0)) * along;
    let through = exp(-max(thickness, 0.0));
    let level = normalize(vec3f(direction.x, max(direction.y, 0.02) * 0.4 + 0.02, direction.z));
    let toward_sun = max(dot(direction, ambiance.sun.xyz), 0.0);
    let glow = ambiance.sun_color.rgb * ambiance.fog.w * pow(toward_sun, 8.0) * 0.25;
    let light = (sky_at(level, 0.0) + glow) * ambiance.fog_tint.rgb * open;
    return color * through + light * (1.0 - through);
}
