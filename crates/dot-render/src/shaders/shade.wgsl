@group(0) @binding(12) var occlusion_map: texture_2d<f32>;
@group(0) @binding(13) var<uniform> grade: Grade;
@group(0) @binding(17) var gaze_map: texture_2d<f32>;

fn exposure() -> f32 {
    return grade.exposure * exp2(textureLoad(gaze_map, vec2i(0), 0).r);
}

// Moyenne de l'occlusion sur les pixels voisins de la même surface.
fn smooth_occlusion(pixel: vec2i, along: f32) -> vec2f {
    let last = vec2i(view.size) - 1;
    var total = vec2f(0.0);
    var weight = 0.0;
    for (var i = 0; i < 9; i++) {
        let other = clamp(pixel + vec2i(i % 3 - 1, i / 3 - 1) * 2, vec2i(0), last);
        let depth = textureLoad(depth_map, other, 0).r;
        let there = dot(position_at(vec2f(other) + 0.5, max(depth, 1.0e-7)), view.forward.xyz);
        let share = max(1.0 - abs(there - along) / (0.03 * along + 4.0 * along / view.focal), 1.0e-3);
        total += textureLoad(occlusion_map, other, 0).rg * share;
        weight += share;
    }
    return total / weight;
}

// Relief tiré de la seule profondeur, pour les nuages de points sans normale.
fn depth_relief(pixel: vec2i, along: f32) -> f32 {
    let last = vec2i(view.size) - 1;
    let ring = array(vec2i(2, 0), vec2i(-2, 0), vec2i(0, 2), vec2i(0, -2),
        vec2i(1, 1), vec2i(-1, 1), vec2i(1, -1), vec2i(-1, -1));
    var drop = 0.0;
    for (var i = 0; i < 8; i++) {
        let other = clamp(pixel + ring[i], vec2i(0), last);
        let depth = textureLoad(depth_map, other, 0).r;
        let there = dot(position_at(vec2f(other) + 0.5, max(depth, 1.0e-7)), view.forward.xyz);
        drop += clamp(log2(max(along, 1.0e-4) / max(there, 1.0e-4)), 0.0, 0.2);
    }
    return exp(-drop * 6.0);
}

fn background(direction: vec3f) -> vec3f {
    if (ambiance.flags & PLAIN_SKY) != 0u {
        let color = ambiance.background.rgb;
        return select(color, untone(color), (grade.flags & GRADE_TONE) != 0u) / exposure();
    }
    var color = sky_at(direction, 0.0);
    if direction.y < -0.02 {
        return color;
    }
    let moon = moon_face(direction);
    let dark = 1.0 - smoothstep(0.004, 0.06, max(color.r, max(color.g, color.b)));
    if dark > 0.0 && ambiance.moon_color.w > 0.0 {
        color += stars(direction) * dark * ambiance.moon_color.w * (1.0 - moon.a);
    }
    color += moon.rgb * moon.a;
    let edge = ambiance.day.w;
    let disc = smoothstep(edge - (1.0 - edge) * 0.15, edge, dot(direction, ambiance.day.xyz));
    return color + ambiance.day_color.rgb * disc;
}

// Reflet de ce qui entoure la surface : l'image si elle le montre, sinon le ciel.
fn reflect_around(skin: Skin, eye: vec3f, open: f32, sky: f32, p: vec3f, noise: f32) -> vec3f {
    let direction = reflect(-eye, skin.normal);
    let gain = sky_gain(skin, eye, direction, open);
    var around = sky_at(direction, skin.roughness * 6.0) * sky;
    if skin.roughness < MIRROR_ROUGHEST && direction.y > -0.9 {
        let found = mirrored(p, direction, noise);
        let trust = found.a * smoothstep(MIRROR_ROUGHEST, MIRROR_ROUGHEST * 0.6, skin.roughness);
        around = mix(around, found.rgb, trust);
    }
    return around * gain;
}

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = vec2i(position.xy);
    let flat_view = (view.flags & VIEW_FLAT) != 0u;
    let ray = normalize(view_ray(position.xy));
    let depth = textureLoad(depth_map, pixel, 0).r;
    if depth <= 0.0 {
        let sky = background(ray);
        if (ambiance.flags & PLAIN_SKY) != 0u {
            return vec4f(sky, 1.0);
        }
        return vec4f(add_fog(sky, ray, 1.0e6, 1.0), 1.0);
    }

    let source = source_pixel(pixel);
    let albedo = textureLoad(albedo_map, source, 0).rgb;
    let packed = textureLoad(normal_map, source, 0);
    let surface = textureLoad(surface_map, source, 0);
    let emission = albedo * (exp2(surface.z * 14.0) - 1.0);
    let p = position_at(position.xy, depth);
    let away = select(length(p), 0.0, flat_view);
    if packed.w > 0.1 && packed.w < 0.5 {
        let shown = select(albedo, untone(albedo), (grade.flags & GRADE_TONE) != 0u);
        let sky = openness_at(p, -ray);
        return vec4f(add_fog(shown / exposure() + emission, ray, away, sky), 1.0);
    }

    let along = dot(p, view.forward.xyz);
    let eye = select(-ray, -view.forward.xyz, flat_view);
    let shaded = smooth_occlusion(pixel, along);
    var skin = Skin(albedo, eye, max(surface.x, 0.045), surface.y, surface.w);
    var color = emission;
    let is_water = packed.w > 0.5 && packed.w < 0.8;
    if packed.w > 0.5 {
        skin.normal = normalize(packed.xyz * 2.0 - 1.0);
    }
    let sky = openness_at(p, skin.normal);
    if packed.w > 0.5 {
        if is_water {
            let force = surface.y * surface.y;
            skin.metallic = 0.0;
            skin = water_skin(skin, force / max(1.0 - force, 0.01), p, eye);
        }
        let sun = sun_visibility(p, skin.normal, position.xy) * shaded.g;
        color += ambiance.sun_color.rgb * sun * reflect_light(skin, eye, ambiance.sun.xyz);
        // Les recoins clairs renvoient plus de lumière que les recoins sombres.
        let open = shaded.r;
        let bounced = max(vec3f(open), ((open * (2.0404 * albedo - 0.3324) - 4.7951 * albedo + 0.6417) * open + 2.7552 * albedo + 0.6903) * open);
        let through = ambient_at(-skin.normal) * skin.translucency * 0.5;
        let soft = ambient_at(skin.normal) * (1.0 - 0.5 * skin.translucency) + through;
        color += albedo * (1.0 - skin.metallic) * soft * sky * bounced;
        color += reflect_around(skin, eye, open, sky, p, frame_noise(position.xy));
    } else {
        let relief = depth_relief(pixel, along);
        let sun = sun_visibility(p, eye, position.xy);
        let around = 0.5 * (ambient_at(vec3f(0.0, 1.0, 0.0)) + ambient_at(eye));
        color += albedo * relief * (around * sky + ambiance.sun_color.rgb * sun * 0.45);
    }
    color += light_of_lamps(vec2u(position.xy), along, p, skin, eye);
    // L'accumulation doit savoir où l'eau tramée laisse passer le fond.
    return vec4f(add_fog(color, ray, away, sky), select(1.0, 0.0, is_water));
}
