// Une vignette : un parallélogramme autour d'un point, avec ce que le vent y ajoute.
struct Card {
    shift: vec3f,
    across: vec3f,
    along: vec3f,
    // Les mêmes à l'image précédente, si le vent les plie.
    past_shift: vec3f,
    past_along: vec3f,
    normal: vec4f,
    // Tirage au sort propre au point.
    grain: u32,
}

// L'identifiant d'un point change à chaque image avec l'ordre du tri : on part de sa place dans le
// modèle.
fn grain(id: u32) -> u32 {
    if (id & (LOOSE | GENERATED)) != 0u {
        return hash(id);
    }
    let seed = instances[draws[batches[id / BATCH_DOTS].draw].instance].seed;
    return hash(point_index(id) ^ hash(seed));
}

const NORMAL_NONE = 0.0;
const NORMAL_UNLIT = 1.0 / 3.0;
// Les vagues penchent la normale plus tard, une seule fois par pixel.
const NORMAL_WATER = 2.0 / 3.0;
const NORMAL_LIT = 1.0;
const STEEPEST = 5.0;

fn is_generated(id: u32) -> bool {
    return (id & (LOOSE | GENERATED)) == GENERATED;
}

// Rayon du disque de même surface que la police, en rayons du point.
fn extent(flags: u32) -> f32 {
    return f32(flags >> 8u & 255u) / 128.0;
}

// Normale de la surface avant que le relief ne penche le point.
fn flat_normal(id: u32) -> vec3f {
    if is_generated(id) {
        return unpack_fine_normal(generated[id & ~GENERATED].flat_normal);
    }
    let batch = batches[id / BATCH_DOTS];
    let draw = draws[batch.draw];
    let origin = read_origin(nodes[draw.node], batch.first + id % BATCH_DOTS);
    return normalize(turn(instances[draw.instance].now, origin.normal));
}

// Des points semés régulièrement s'écartent sur une pente : chacun s'étire dans le sens de la
// pente, juste assez pour rejoindre ses voisins.
fn stretching(normal: vec3f, flat_: vec3f) -> f32 {
    return clamp(0.7 / max(abs(dot(normal, flat_)), 0.01), 1.0, STEEPEST);
}

fn stretch(offset: vec3f, uphill: vec3f, most: f32) -> vec3f {
    return offset + uphill * dot(offset, uphill) * (most - 1.0);
}

// Un détail de cube est un carré posé sur une face.
fn is_tile(id: u32) -> bool {
    return is_generated(id) && (surfaces[generated[id & ~GENERATED].surface].flags & CUBE) != 0u;
}

fn still_card(id: u32, shift: vec3f, across: vec3f, along: vec3f, normal: vec4f) -> Card {
    return Card(shift, across, along, shift, along, normal, grain(id));
}

fn tile_card(id: u32, found: Dot) -> Card {
    let frame = generated[id & ~GENERATED].flat_normal;
    let instance = instances[frame >> 3u];
    let size = found.radius / instance.scale;
    var across = vec3f(0.0);
    var along = vec3f(0.0);
    across[((frame & 7u) + 1u) % 3u] = size;
    along[((frame & 7u) + 2u) % 3u] = size;
    let lit = (surfaces[found.surface].flags & LIT) != 0u;
    let normal = vec4f(found.normal, select(NORMAL_UNLIT, NORMAL_LIT, lit));
    return still_card(id, vec3f(0.0), turn(instance.now, across), turn(instance.now, along), normal);
}

// Un point debout garde son pied au sol : sa tête suit le vent et l'observateur en fait le tour.
fn upright_card(id: u32, found: Dot, normal: vec4f) -> Card {
    let surface = surfaces[found.surface];
    let direction = sight(found.position);
    let axis = found.axes[1];
    // Vu de dessus, il se couche peu à peu pour ne pas se réduire à un trait.
    let steep = dot(direction, axis);
    let along = normalize(mix(axis, view.up.xyz, steep * steep * steep * steep));
    let across = normalize(cross(direction, along)) * found.radius;
    var card = still_card(id, vec3f(0.0), across, along * found.radius, normal);
    if (card.grain & 1u) != 0u {
        card.across = -across;
    }
    if (surface.flags & SWAYS) != 0u && surface.strength > 0.0 {
        let place = found.position + view.anchor;
        let bend = sway(place, view.time) * surface.strength * 0.5;
        let past_bend = sway(place, view.past_time) * surface.strength * 0.5;
        card.shift += bend;
        card.along += bend;
        card.past_shift += past_bend;
        card.past_along += past_bend;
    }
    return card;
}

// Un cube réduit à un disque prend l'orientation d'une de ses faces visibles, tirée au sort selon
// la place qu'elle occupe à l'écran : vus ensemble, ils reçoivent la même lumière que de près.
fn cube_normal(id: u32, found: Dot, direction: vec3f) -> vec3f {
    let shares = face_shares(id, found);
    let all = shares.x + shares.y + shares.z;
    if all <= 0.0 {
        return -direction;
    }
    let pick = unit(grain(id)) * all;
    let axis = select(select(2u, 1u, pick < shares.x + shares.y), 0u, pick < shares.x);
    return found.axes[axis] * -sign(dot(found.axes[axis], direction));
}

fn quad_card(id: u32, found: Dot) -> Card {
    let flags = surfaces[found.surface].flags;
    if is_tile(id) {
        return tile_card(id, found);
    }
    let direction = sight(found.position);

    var normal = vec4f(-direction, NORMAL_NONE);
    if (flags & CUBE) != 0u {
        normal = vec4f(cube_normal(id, found, direction), NORMAL_LIT);
    } else if found.has_normal {
        // Une surface ouverte se regarde des deux côtés.
        let facing = dot(found.normal, direction) > 0.0 && (flags & SOLID) == 0u;
        normal = vec4f(select(found.normal, -found.normal, facing), NORMAL_LIT);
    }
    if (flags & LIT) == 0u {
        normal.w = NORMAL_UNLIT;
    }
    if (flags & UPRIGHT) != 0u {
        let own = select(-direction, found.normal, found.has_normal);
        return upright_card(id, found, vec4f(own, normal.w));
    }

    var across = view.right.xyz;
    var along = view.up.xyz;
    if (flags & (FACES_CAMERA | CUBE)) == 0u && found.has_normal {
        // Vu par la tranche, un disque tomberait entre deux pixels : on le redresse un peu.
        let tilt = abs(dot(normal.xyz, direction));
        let least = min(0.75 / max(found.pixels, 0.75), 1.0);
        let up = normalize(normal.xyz - direction * max(least - tilt, 0.0));
        let guide = select(found.axes[1], found.axes[0], abs(dot(normal.xyz, found.axes[1])) > 0.98);
        across = normalize(cross(guide, up));
        along = cross(up, across);
    }
    let radius = found.radius * select(1.0, extent(flags), (flags & CUBE) != 0u);
    across *= radius;
    along *= radius;
    // Au centre du cube, le disque serait sous les faces éclairées, donc dans leur ombre.
    let shift = -direction * select(0.0, found.radius, (flags & CUBE) != 0u);
    if surfaces[found.surface].relief > 0.0 && found.has_normal && (id & LOOSE) == 0u {
        let flat_ = flat_normal(id);
        let most = stretching(normal.xyz, flat_);
        let slope = flat_ - normal.xyz * dot(flat_, normal.xyz);
        let uphill = slope / max(length(slope), 1.0e-4);
        across = stretch(across, uphill, most);
        along = stretch(along, uphill, most);
    }
    return still_card(id, shift, across, along, normal);
}

// Opacité de la police en un point de la vignette.
fn coverage(spot: vec2f, flags: u32, pixels: f32) -> f32 {
    let away = dot(spot, spot);
    if (flags & SOFT) != 0u {
        return max(exp(-3.0 * away) - 0.05, 0.0) / 0.95;
    }
    let disc = extent(flags) - sqrt(away);
    if (flags & (ROUND | CUBE)) != 0u || pixels < 2.0 {
        return select(0.0, 1.0, disc >= 0.0);
    }
    let layer = flags & LAYER_MASK;
    let field = textureSampleLevel(shapes, shape_sampler, spot * vec2f(0.5, -0.5) + 0.5, layer, 0.0).r;
    let edge = field - 128.0 / 255.0;
    return select(0.0, 1.0, mix(disc, edge, smoothstep(2.0, 4.0, pixels)) >= 0.0);
}

// Tramage : bruit de gradient entrelacé, décalé à chaque image et pour chaque point.
fn threshold(pixel: vec2f, grain: u32) -> f32 {
    let frame = f32(view.frame % 64u * (view.flags >> 1u & 1u));
    let noise = fract(52.9829189 * fract(dot(pixel, vec2f(0.06711056, 0.00583715))));
    return fract(noise + 0.618034 * frame + unit(grain));
}

fn is_opaque(pixel: vec2f, grain: u32, opacity: f32) -> bool {
    return opacity >= 1.0 || opacity > threshold(pixel, grain);
}

fn is_wavy(surface: Surface, normal: vec4f) -> bool {
    return (surface.flags & WAVES) != 0u && normal.w == NORMAL_LIT;
}

// Vrai si un pixel couvert reçoit bien de l'encre, une fois l'opacité de la matière tramée.
fn is_inked(pixel: vec2f, grain: u32, surface: Surface, cover: f32, normal: vec4f, place: vec3f) -> bool {
    if !is_wavy(surface, normal) {
        return is_opaque(pixel, grain, cover * surface.alpha);
    }
    // Une eau rasante renvoie la lumière au lieu de la laisser traverser.
    let grazing = max(-dot(normal.xyz, sight(place)), 0.0);
    let opacity = cover * mix(surface.alpha, 1.0, 0.02 + 0.98 * pow(1.0 - grazing, 5.0));
    // Deux gouttes qui se chevauchent ne rendent pas l'eau plus opaque : elles partagent leur tramage.
    return is_opaque(pixel, 0u, opacity);
}

// Éloigne le bord d'une vignette : entre deux points voisins, celui dont le centre est le plus
// proche l'emporte, et une surface devient une mosaïque au lieu d'un empilement.
fn bulge(depth: f32, away: f32, radius: f32) -> f32 {
    let push = 0.6 * radius * away;
    if (view.flags & VIEW_FLAT) != 0u {
        return depth - push * 0.5 / view.reach;
    }
    return view.near / (view.near / depth + push);
}

// Profondeur d'une surface pleine en un point de sa vignette.
fn bulged_depth(depth: f32, flags: u32, pixel: vec2f, grain: u32, spot: vec2f, radius: f32) -> f32 {
    if (flags & SOLID) == 0u {
        return depth;
    }
    var away = dot(spot, spot);
    if (flags & ROUND) != 0u && (view.flags & VIEW_STOCHASTIC) != 0u {
        // Les bords tramés se fondent une fois plusieurs images accumulées.
        away += 0.9 * threshold(pixel, grain);
    }
    return bulge(depth, away, radius);
}

// Une vignette aplatie sur l'image, en pixels. La profondeur vaut au centre, puis change d'autant
// en allant au bout de chaque côté.
struct Print {
    centre: vec2f,
    across: vec2f,
    along: vec2f,
    depth: vec3f,
}

fn on_image(place: vec3f) -> vec3f {
    let clip = view.clip * vec4f(place, 1.0);
    let spot = clip.xyz / clip.w;
    return vec3f((spot.xy * vec2f(0.5, -0.5) + 0.5) * view.size, spot.z);
}

fn print_of(found: Dot, card: Card) -> Print {
    let middle = found.position + card.shift;
    let centre = on_image(middle);
    let across = on_image(middle + card.across) - centre;
    let along = on_image(middle + card.along) - centre;
    return Print(centre.xy, across.xy, along.xy, vec3f(centre.z, across.z, along.z));
}

// Place d'un pixel sur la vignette.
fn spot_under(pixel: vec2f, print: Print) -> vec2f {
    let away = pixel - print.centre;
    let area = print.across.x * print.along.y - print.across.y * print.along.x;
    let inside = vec2f(
        away.x * print.along.y - away.y * print.along.x,
        print.across.x * away.y - print.across.y * away.x,
    );
    return inside / area;
}
