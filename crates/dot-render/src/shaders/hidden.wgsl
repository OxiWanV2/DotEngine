// Ce que l'image précédente permet de croire caché. `pyramid` est déclarée par le shader qui
// inclut ce fichier.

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

// Le voisinage est élargi de ce que la caméra a pu découvrir depuis l'image précédente.
fn is_covered(low: vec2f, high: vec2f, nearest: f32) -> bool {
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
