// Pour chaque pixel, la profondeur puis l'identifiant du point le plus proche.
@group(2) @binding(9) var<storage, read_write> canvas: array<atomic<u64>>;

// Au-delà, le circuit de tracé du GPU va plus vite.
const SPECK_PIXELS = 2.6;
const SPECK_AREA = 64.0;

// Trace un petit point directement dans l'image. Rend faux s'il doit suivre le chemin des grands.
fn splash(id: u32, found: Dot) -> bool {
    // Pour les ombres, sans couleur à écrire, le circuit du GPU va aussi vite.
    if found.pixels > SPECK_PIXELS || (view.flags & VIEW_SHADOW) != 0u {
        return false;
    }
    let card = quad_card(id, found);
    let print = print_of(found, card);
    let surface = surfaces[found.surface];
    let reach = max(extent(surface.flags), 1.0);
    let half = reach * sqrt(print.across * print.across + print.along * print.along);
    let first = max(ceil(print.centre - half - 0.5), vec2f(0.0));
    let last = min(floor(print.centre + half - 0.5), view.size - 1.0);
    let span = last - first + 1.0;
    if any(span <= vec2f(0.0)) {
        return true;
    }
    if span.x * span.y > SPECK_AREA {
        return false;
    }
    for (var y = first.y; y <= last.y; y += 1.0) {
        for (var x = first.x; x <= last.x; x += 1.0) {
            let pixel = vec2f(x, y) + 0.5;
            let spot = spot_under(pixel, print);
            if any(abs(spot) > vec2f(1.0)) {
                continue;
            }
            let cover = coverage(spot, surface.flags, found.pixels);
            let place = found.position + card.shift + card.across * spot.x + card.along * spot.y;
            if cover <= 0.0 || !is_inked(pixel, card.grain, surface, cover, card.normal, place) {
                continue;
            }
            let exact = dot(print.depth, vec3f(1.0, spot));
            let depth = bulged_depth(exact, surface.flags, pixel, card.grain, spot, found.radius);
            if exact > 0.0 && exact <= 1.0 && depth > 0.0 {
                let mark = (u64(bitcast<u32>(depth)) << 32u) | u64(id);
                atomicMax(&canvas[u32(y) * u32(view.size.x) + u32(x)], mark);
            }
        }
    }
    return true;
}
