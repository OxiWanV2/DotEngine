@group(2) @binding(0) var<storage, read> list: array<u32>;
@group(2) @binding(1) var<storage, read> generated: array<Loose>;

struct Splat {
    @builtin(position) clip: vec4f,
    @location(0) spot: vec2f,
    @location(1) now: vec3f,
    @location(2) past: vec3f,
    @location(3) @interpolate(flat) normal: vec4f,
    @location(4) @interpolate(flat) id: u32,
    @location(5) @interpolate(flat) pixels: f32,
    @location(6) @interpolate(flat) radius: f32,
}

struct Buffers {
    @location(0) albedo: vec4f,
    @location(1) normal: vec4f,
    @location(2) surface: vec4f,
    @location(3) velocity: vec2f,
    @location(4) exact: f32,
}

struct Bulged {
    @location(0) albedo: vec4f,
    @location(1) normal: vec4f,
    @location(2) surface: vec4f,
    @location(3) velocity: vec2f,
    @location(4) exact: f32,
    @builtin(frag_depth) depth: f32,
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

fn drawn_dot(id: u32) -> Dot {
    if !is_generated(id) {
        return fetch(id);
    }
    let source = generated[id & ~GENERATED];
    var found: Dot;
    found.position = source.position;
    found.radius = source.radius;
    found.pixels = source.radius * pixels_per_unit(source.position);
    found.surface = source.surface;
    found.has_normal = true;
    found.normal = unpack_fine_normal(source.normal);
    found.axes = mat3x3f(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 1.0, 0.0), vec3f(0.0, 0.0, 1.0));
    found.kept = true;
    return found;
}

fn past_place(id: u32) -> vec3f {
    if is_generated(id) {
        return generated[id & ~GENERATED].velocity;
    }
    return past_position(id);
}

// Rayon du disque de même surface que la police, en rayons du point.
fn extent(flags: u32) -> f32 {
    return f32(flags >> 8u & 255u) / 128.0;
}

fn squash(p: vec4f) -> vec3f {
    return vec3f(p.xy, p.w);
}

fn emit(id: u32, found: Dot, corner: Corner) -> Splat {
    var out: Splat;
    let place = vec4f(found.position + corner.offset + corner.bend, 1.0);
    out.clip = view.clip * place;
    out.spot = corner.spot;
    out.now = squash(view.steady * place);
    out.past = squash(view.past * vec4f(past_place(id) + corner.offset + corner.past_bend, 1.0));
    out.normal = corner.normal;
    out.id = id;
    out.pixels = found.pixels;
    out.radius = found.radius;
    return out;
}

struct Corner {
    offset: vec3f,
    // Ce que le vent ajoute, à l'image courante et à la précédente.
    bend: vec3f,
    past_bend: vec3f,
    spot: vec2f,
    normal: vec4f,
}

fn still_corner(offset: vec3f, spot: vec2f, normal: vec4f) -> Corner {
    return Corner(offset, vec3f(0.0), vec3f(0.0), spot, normal);
}

// Un point debout garde son pied au sol : sa tête suit le vent et l'observateur en fait le tour.
fn upright_corner(id: u32, found: Dot, spot: vec2f, normal: vec4f) -> Corner {
    let surface = surfaces[found.surface];
    let direction = sight(found.position);
    let axis = found.axes[1];
    // Vu de dessus, il se couche peu à peu pour ne pas se réduire à un trait.
    let steep = dot(direction, axis);
    let along = normalize(mix(axis, view.up.xyz, steep * steep * steep * steep));
    let across = normalize(cross(direction, along)) * select(1.0, -1.0, (hash(id) & 1u) != 0u);
    let offset = (across * spot.x + along * spot.y) * found.radius;
    var corner = still_corner(offset, spot, normal);
    if (surface.flags & SWAYS) != 0u && surface.strength > 0.0 {
        let place = found.position + view.anchor;
        let share = surface.strength * (spot.y * 0.5 + 0.5);
        corner.bend = sway(place, view.time) * share;
        corner.past_bend = sway(place, view.past_time) * share;
    }
    return corner;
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

fn stretch(offset: vec3f, normal: vec3f, flat_: vec3f) -> vec3f {
    let most = stretching(normal, flat_);
    let uphill = flat_ - normal * dot(flat_, normal);
    let along = uphill / max(length(uphill), 1.0e-4);
    return offset + along * dot(offset, along) * (most - 1.0);
}

// Un détail de cube est un carré posé sur une face.
fn is_tile(id: u32) -> bool {
    return is_generated(id) && (surfaces[generated[id & ~GENERATED].surface].flags & CUBE) != 0u;
}

fn tile_corner(id: u32, found: Dot, spot: vec2f) -> Corner {
    let frame = generated[id & ~GENERATED].flat_normal;
    let instance = instances[frame >> 3u];
    var across = vec3f(0.0);
    var along = vec3f(0.0);
    across[((frame & 7u) + 1u) % 3u] = 1.0 / instance.scale;
    along[((frame & 7u) + 2u) % 3u] = 1.0 / instance.scale;
    let offset = turn(instance.now, across * spot.x + along * spot.y) * found.radius;
    let lit = (surfaces[found.surface].flags & LIT) != 0u;
    return still_corner(offset, spot, vec4f(found.normal, select(NORMAL_UNLIT, NORMAL_LIT, lit)));
}

// Un cube réduit à un disque prend l'orientation d'une de ses faces visibles, tirée au sort selon
// la place qu'elle occupe à l'écran : vus ensemble, ils reçoivent la même lumière que de près.
fn cube_normal(id: u32, found: Dot, direction: vec3f) -> vec3f {
    let shares = face_shares(id, found);
    let all = shares.x + shares.y + shares.z;
    if all <= 0.0 {
        return -direction;
    }
    let pick = unit(hash(id)) * all;
    let axis = select(select(2u, 1u, pick < shares.x + shares.y), 0u, pick < shares.x);
    return found.axes[axis] * -sign(dot(found.axes[axis], direction));
}

fn quad_corner(id: u32, found: Dot, corner: u32) -> Corner {
    let flags = surfaces[found.surface].flags;
    let spot = vec2f(vec2u(corner & 1u, corner >> 1u)) * 2.0 - 1.0;
    if is_tile(id) {
        return tile_corner(id, found, spot);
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
        return upright_corner(id, found, spot, vec4f(select(-direction, found.normal, found.has_normal), normal.w));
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
    var offset = (across * spot.x + along * spot.y) * radius;
    if (flags & CUBE) != 0u {
        // Au centre du cube, le disque serait sous les faces éclairées, donc dans leur ombre.
        offset -= direction * found.radius;
    }
    if surfaces[found.surface].relief > 0.0 && found.has_normal && (id & LOOSE) == 0u {
        offset = stretch(offset, normal.xyz, flat_normal(id));
    }
    return still_corner(offset, spot, normal);
}

// Une face d'un cube, numérotée comme dans `open_faces`.
fn cube_corner(found: Dot, face: u32, corner: u32) -> Corner {
    let spot = vec2f(vec2u(corner & 1u, corner >> 1u)) * 2.0 - 1.0;
    let outward = found.axes[face % 3u] * select(1.0, -1.0, face >= 3u);
    let offset = outward + found.axes[(face + 1u) % 3u] * spot.x + found.axes[(face + 2u) % 3u] * spot.y;
    let lit = (surfaces[found.surface].flags & LIT) != 0u;
    let normal = vec4f(outward, select(NORMAL_UNLIT, NORMAL_LIT, lit));
    return still_corner(offset * found.radius, spot, normal);
}

@vertex
fn quad(@builtin(vertex_index) corner: u32, @builtin(instance_index) index: u32) -> Splat {
    let id = list[index];
    let found = drawn_dot(id);
    return emit(id, found, quad_corner(id, found, corner));
}

@vertex
fn cube(@builtin(vertex_index) corner: u32, @builtin(instance_index) index: u32) -> Splat {
    let id = list[index] & ~SIDE_MASK;
    let found = fetch(id);
    return emit(id, found, cube_corner(found, (list[index] & SIDE_MASK) >> SIDE_SHIFT, corner));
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
fn threshold(pixel: vec2f, id: u32) -> f32 {
    let frame = f32(view.frame % 64u * (view.flags >> 1u & 1u));
    let noise = fract(52.9829189 * fract(dot(pixel, vec2f(0.06711056, 0.00583715))));
    return fract(noise + 0.618034 * frame + unit(hash(id)));
}

fn is_opaque(pixel: vec2f, id: u32, opacity: f32) -> bool {
    return opacity >= 1.0 || opacity > threshold(pixel, id);
}

fn velocity(now: vec3f, past: vec3f) -> vec2f {
    return (now.xy / now.z - past.xy / past.z) * vec2f(0.5, -0.5);
}

fn encode_emission(value: f32) -> f32 {
    return log2(1.0 + value) / 14.0;
}

fn fill_buffers(in: Splat) -> Buffers {
    let id = in.id;
    let surface = surfaces[surface_of(id)];
    var out: Buffers;
    // L'opacité retient si la surface est fermée, ce qui autorise à combler ses trous.
    let closed = (surface.flags & (SOLID | SOFT | PIERCED)) == SOLID && surface.alpha >= 1.0;
    var color: vec3f;
    out.surface = vec4f(surface.light.xy, encode_emission(surface.light.z), surface.light.w);
    if is_generated(id) {
        let source = generated[id & ~GENERATED];
        color = from_srgb(unpack4x8unorm(source.color).rgb);
        out.surface = unpack4x8unorm(source.light);
    } else {
        color = dot_color(id);
    }
    out.albedo = vec4f(color, select(0.5, 1.0, closed));
    out.normal = vec4f(in.normal.xyz * 0.5 + 0.5, in.normal.w);
    out.velocity = velocity(in.now, in.past);
    out.exact = in.clip.z;
    return out;
}

fn surface_of(id: u32) -> u32 {
    if is_generated(id) {
        return generated[id & ~GENERATED].surface;
    }
    if (id & LOOSE) != 0u {
        return loose[id & ~LOOSE].surface;
    }
    let base = instances[draws[batches[id / BATCH_DOTS].draw].instance].surfaces;
    return base + (points[point_index(id) * 3u + 2u] >> 24u);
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

// Position relative à la caméra, retrouvée depuis l'image.
fn place_of(in: Splat) -> vec3f {
    return view.right.xyz * view.right.w * in.now.x + view.up.xyz * view.up.w * in.now.y
        + view.forward.xyz * in.now.z;
}

@fragment
fn paint(in: Splat) -> Bulged {
    let surface = surfaces[surface_of(in.id)];
    let is_square = is_tile(in.id);
    var opacity: f32;
    if is_square {
        // L'opacité d'une surface percée est déjà la moyenne de ses vides.
        let own = unpack4x8unorm(generated[in.id & ~GENERATED].color).a;
        opacity = own / select(1.0, surface.alpha, (surface.flags & PIERCED) != 0u);
    } else {
        opacity = coverage(in.spot, surface.flags, in.pixels);
    }
    let is_water = (surface.flags & WAVES) != 0u && in.normal.w == NORMAL_LIT;
    if is_water {
        // Une eau rasante renvoie la lumière au lieu de la laisser traverser.
        let grazing = max(-dot(in.normal.xyz, sight(place_of(in))), 0.0);
        opacity *= mix(surface.alpha, 1.0, 0.02 + 0.98 * pow(1.0 - grazing, 5.0));
    } else {
        opacity *= surface.alpha;
    }
    // Deux gouttes qui se chevauchent ne rendent pas l'eau plus opaque : elles partagent leur tramage.
    if !is_opaque(in.clip.xy, select(in.id, 0u, is_water), opacity) {
        discard;
    }
    var buffers = fill_buffers(in);
    if is_water {
        buffers.normal.w = NORMAL_WATER;
        // L'eau n'est pas un métal : la place porte la force des vagues, plus fine près de zéro.
        buffers.surface.y = sqrt(surface.strength / (1.0 + surface.strength));
    }
    if (surface.flags & (UPRIGHT | SWAYS)) == (UPRIGHT | SWAYS) {
        // Au pied d'une touffe, les brins voisins cachent le ciel.
        buffers.albedo = vec4f(buffers.albedo.rgb * mix(0.4, 1.15, in.spot.y * 0.5 + 0.5), buffers.albedo.a);
    }
    var depth = in.clip.z;
    if (surface.flags & SOLID) != 0u && !is_square {
        var away = dot(in.spot, in.spot);
        if (surface.flags & ROUND) != 0u && (view.flags & VIEW_STOCHASTIC) != 0u {
            // Les bords tramés se fondent une fois plusieurs images accumulées.
            away += 0.9 * threshold(in.clip.xy, in.id);
        }
        depth = bulge(depth, away, in.radius);
    }
    return Bulged(buffers.albedo, buffers.normal, buffers.surface, buffers.velocity, buffers.exact, depth);
}

@fragment
fn paint_cube(in: Splat) -> Buffers {
    let surface = surfaces[surface_of(in.id)];
    if !is_opaque(in.clip.xy, in.id, surface.alpha) {
        discard;
    }
    return fill_buffers(in);
}

struct Shade {
    @builtin(position) clip: vec4f,
    @location(0) spot: vec2f,
    @location(1) @interpolate(flat) id: u32,
    @location(2) @interpolate(flat) pixels: f32,
}

fn shadow_corner(id: u32, found: Dot, place: Corner) -> Shade {
    var clip = view.clip * vec4f(found.position + place.offset + place.bend, 1.0);
    // Un obstacle situé avant le volume couvert projette quand même son ombre.
    clip.z = min(clip.z, clip.w);
    return Shade(clip, place.spot, id, found.pixels);
}

@vertex
fn quad_shadow(@builtin(vertex_index) corner: u32, @builtin(instance_index) index: u32) -> Shade {
    let id = list[index];
    var found = fetch(id);
    let place = quad_corner(id, found, corner);
    if surfaces[found.surface].relief > 0.0 && found.has_normal && (id & LOOSE) == 0u {
        // Un point penché dépasse de la surface : enfoncé, il ne fait pas d'ombre à ses voisins.
        let flat_ = flat_normal(id);
        let lean = dot(found.normal, flat_);
        let rise = stretching(found.normal, flat_) * sqrt(max(1.0 - lean * lean, 0.0));
        found.position -= flat_ * found.radius * rise;
    }
    return shadow_corner(id, found, place);
}

@vertex
fn cube_shadow(@builtin(vertex_index) corner: u32, @builtin(instance_index) index: u32) -> Shade {
    let id = list[index] & ~SIDE_MASK;
    let found = fetch(id);
    let face = (list[index] & SIDE_MASK) >> SIDE_SHIFT;
    return shadow_corner(id, found, cube_corner(found, face, corner));
}

@fragment
fn paint_shadow(in: Shade) {
    let surface = surfaces[surface_of(in.id)];
    var opacity = surface.alpha;
    if (surface.flags & CUBE) == 0u || in.pixels <= CUBE_PIXELS {
        opacity *= coverage(in.spot, surface.flags, in.pixels);
    }
    if !is_opaque(in.clip.xy, in.id, opacity) {
        discard;
    }
}
