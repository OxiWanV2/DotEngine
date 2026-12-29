@group(0) @binding(14) var past_map: texture_2d<f32>;

const MIRROR_STEPS = 40.0;
// Au-delà, le reflet est trop flou pour être suivi à l'écran.
const MIRROR_ROUGHEST = 0.3;

// Éteint un reflet pris trop près du bord de l'image, où il disparaîtrait d'un coup.
fn inside_past(uv: vec2f) -> f32 {
    let edge = min(uv, 1.0 - uv);
    return smoothstep(0.0, 0.07, edge.x) * smoothstep(0.0, 0.05, edge.y);
}

// Suit un rayon dans l'image de profondeur. Rend la couleur, prise dans l'image précédente, de ce
// qu'il rencontre, et la confiance à lui accorder : zéro s'il sort de l'image ou n'atteint rien.
fn mirrored(p: vec3f, direction: vec3f, noise: f32) -> vec4f {
    if (view.flags & VIEW_PAST) == 0u || (view.flags & VIEW_FLAT) != 0u {
        return vec4f(0.0);
    }
    let start = view.clip * vec4f(p, 1.0);
    let ahead = dot(direction, view.forward.xyz);
    var end = view.clip * vec4f(direction, 0.0);
    if ahead <= 1.0e-4 {
        // Vers l'œil, le rayon s'arrête avant de passer derrière lui.
        let far = start.w * 0.8 / max(-ahead, 1.0e-4);
        end = view.clip * vec4f(p + direction * far, 1.0);
    }
    let half_size = view.size * vec2f(0.5, -0.5);
    let from_pixel = (start.xy / start.w + vec2f(1.0, -1.0)) * half_size;
    let to_pixel = (end.xy / end.w + vec2f(1.0, -1.0)) * half_size;
    // À l'écran, la profondeur inverse varie régulièrement le long d'une droite.
    let from_depth = view.near / start.w;
    let to_depth = select(view.near / end.w, 0.0, ahead > 1.0e-4);

    let path = to_pixel - from_pixel;
    let limits = select(vec2f(0.0), view.size, path > vec2f(0.0));
    let leave = (limits - from_pixel) / select(path, vec2f(1.0e-4), abs(path) < vec2f(1.0e-4));
    let share = clamp(min(leave.x, leave.y), 0.0, 1.0);
    let pixels = length(path) * share;
    if pixels < 1.0 {
        return vec4f(0.0);
    }
    let last = vec2i(view.size) - 1;
    let step = share / min(MIRROR_STEPS, pixels);
    var before = step * 0.1;
    var at = step * (0.2 + noise);
    for (var i = 0.0; i < MIRROR_STEPS && before < share; i += 1.0) {
        let here = min(at, share);
        let pixel = clamp(vec2i(from_pixel + path * here), vec2i(0), last);
        let found = textureLoad(depth_map, pixel, 0).r;
        // Le rayon vient de passer derrière cette surface : il était devant au pas précédent.
        if found > mix(from_depth, to_depth, here) && found < mix(from_depth, to_depth, before) * 1.03 {
            return past_color(from_pixel, path, before, here, from_depth, to_depth);
        }
        before = here;
        at += step;
    }
    return vec4f(0.0);
}

fn past_color(from_pixel: vec2f, path: vec2f, low: f32, high: f32, from_depth: f32, to_depth: f32) -> vec4f {
    let last = vec2i(view.size) - 1;
    var before = low;
    var after = high;
    for (var i = 0; i < 5; i++) {
        let middle = (before + after) * 0.5;
        let pixel = clamp(vec2i(from_pixel + path * middle), vec2i(0), last);
        if textureLoad(depth_map, pixel, 0).r > mix(from_depth, to_depth, middle) {
            after = middle;
        } else {
            before = middle;
        }
    }
    let spot = from_pixel + path * after;
    let depth = textureLoad(depth_map, clamp(vec2i(spot), vec2i(0), last), 0).r;
    let past = view.past * vec4f(position_at(spot, max(depth, 1.0e-7)) + view.shift, 1.0);
    if past.w <= 0.0 {
        return vec4f(0.0);
    }
    let uv = past.xy / past.w * vec2f(0.5, -0.5) + 0.5;
    return vec4f(textureSampleLevel(past_map, sky_sampler, uv, 0.0).rgb, inside_past(uv));
}

// Normale et rugosité de l'eau. Les vagues plus fines qu'un pixel deviennent de la rugosité.
fn water_skin(still: Skin, strength: f32, p: vec3f, eye: vec3f) -> Skin {
    var skin = still;
    let up = still.normal;
    let grazing = max(dot(up, eye), 0.03);
    let along = select(max(dot(p, view.forward.xyz), view.near), 1.0, (view.flags & VIEW_FLAT) != 0u);
    let pixel = along / (view.focal * sqrt(grazing));
    let slope = water_slope((p + view.anchor).xz, view.time, pixel, strength);
    let normal = normalize(up - vec3f(slope.x, 0.0, slope.y));
    // Une facette tournée à l'opposé de l'œil est cachée par la vague qui la précède.
    skin.normal = normalize(normal + eye * max(0.02 - dot(normal, eye), 0.0));
    skin.roughness = min(sqrt(sqrt(pow(still.roughness, 4.0) + 2.0 * slope.z)), 1.0);
    return skin;
}
