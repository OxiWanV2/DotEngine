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
    @location(7) @interpolate(flat) grain: u32,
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

fn squash(p: vec4f) -> vec3f {
    return vec3f(p.xy, p.w);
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

fn emit(id: u32, found: Dot, card: Card, spot: vec2f) -> Splat {
    var out: Splat;
    let place = vec4f(found.position + card.shift + card.across * spot.x + card.along * spot.y, 1.0);
    let past = past_place(id) + card.past_shift + card.across * spot.x + card.past_along * spot.y;
    out.clip = view.clip * place;
    out.spot = spot;
    out.now = squash(view.steady * place);
    out.past = squash(view.past * vec4f(past, 1.0));
    out.normal = card.normal;
    out.id = id;
    out.pixels = found.pixels;
    out.radius = found.radius;
    out.grain = card.grain;
    return out;
}

// Une face d'un cube, numérotée comme dans `open_faces`.
fn face_card(id: u32, found: Dot, face: u32) -> Card {
    let outward = found.axes[face % 3u] * select(1.0, -1.0, face >= 3u);
    let across = found.axes[(face + 1u) % 3u] * found.radius;
    let along = found.axes[(face + 2u) % 3u] * found.radius;
    let lit = (surfaces[found.surface].flags & LIT) != 0u;
    let normal = vec4f(outward, select(NORMAL_UNLIT, NORMAL_LIT, lit));
    return still_card(id, outward * found.radius, across, along, normal);
}

fn corner_spot(corner: u32) -> vec2f {
    return vec2f(vec2u(corner & 1u, corner >> 1u)) * 2.0 - 1.0;
}

@vertex
fn quad(@builtin(vertex_index) corner: u32, @builtin(instance_index) index: u32) -> Splat {
    let id = list[index];
    let found = drawn_dot(id);
    return emit(id, found, quad_card(id, found), corner_spot(corner));
}

@vertex
fn cube(@builtin(vertex_index) corner: u32, @builtin(instance_index) index: u32) -> Splat {
    let id = list[index] & ~SIDE_MASK;
    let found = fetch(id);
    let card = face_card(id, found, (list[index] & SIDE_MASK) >> SIDE_SHIFT);
    return emit(id, found, card, corner_spot(corner));
}

@vertex
fn cover(@builtin(vertex_index) corner: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(vec2u(corner & 1u, corner >> 1u)) * 4.0 - 1.0, 0.0, 1.0);
}

// Position relative à la caméra, retrouvée depuis l'image.
fn place_of(in: Splat) -> vec3f {
    return view.right.xyz * view.right.w * in.now.x + view.up.xyz * view.up.w * in.now.y
        + view.forward.xyz * in.now.z;
}

fn finish(in: Splat, surface: Surface, depth: f32) -> Bulged {
    var buffers = fill_buffers(in);
    if is_wavy(surface, in.normal) {
        buffers.normal.w = NORMAL_WATER;
        // L'eau n'est pas un métal : la place porte la force des vagues, plus fine près de zéro.
        buffers.surface.y = sqrt(surface.strength / (1.0 + surface.strength));
    }
    if (surface.flags & (UPRIGHT | SWAYS)) == (UPRIGHT | SWAYS) {
        // Au pied d'une touffe, les brins voisins cachent le ciel.
        buffers.albedo = vec4f(buffers.albedo.rgb * mix(0.4, 1.15, in.spot.y * 0.5 + 0.5), buffers.albedo.a);
    }
    return Bulged(buffers.albedo, buffers.normal, buffers.surface, buffers.velocity, buffers.exact, depth);
}

@fragment
fn paint(in: Splat) -> Bulged {
    let surface = surfaces[surface_of(in.id)];
    let is_square = is_tile(in.id);
    var cover: f32;
    if is_square {
        // L'opacité d'une surface percée est déjà la moyenne de ses vides.
        let own = unpack4x8unorm(generated[in.id & ~GENERATED].color).a;
        cover = own / select(1.0, surface.alpha, (surface.flags & PIERCED) != 0u);
    } else {
        cover = coverage(in.spot, surface.flags, in.pixels);
    }
    if !is_inked(in.clip.xy, in.grain, surface, cover, in.normal, place_of(in)) {
        discard;
    }
    var depth = in.clip.z;
    if !is_square {
        depth = bulged_depth(depth, surface.flags, in.clip.xy, in.grain, in.spot, in.radius);
    }
    return finish(in, surface, depth);
}

// Remplit les pixels gagnés par un petit point, que le tri a déjà tracé.
@fragment
fn reveal(@builtin(position) pixel: vec4f) -> Bulged {
    let at = (u32(pixel.y) * u32(view.size.x) + u32(pixel.x)) * 2u;
    let depth = list[at + 1u];
    if depth == 0u {
        discard;
    }
    let id = list[at];
    let found = fetch(id);
    let card = quad_card(id, found);
    let print = print_of(found, card);
    let spot = spot_under(pixel.xy, print);
    var in = emit(id, found, card, spot);
    in.clip = vec4f(pixel.xy, dot(print.depth, vec3f(1.0, spot)), 1.0);
    return finish(in, surfaces[found.surface], bitcast<f32>(depth));
}

@fragment
fn paint_cube(in: Splat) -> Buffers {
    let surface = surfaces[surface_of(in.id)];
    if !is_opaque(in.clip.xy, in.grain, surface.alpha) {
        discard;
    }
    return fill_buffers(in);
}

struct Shade {
    @builtin(position) clip: vec4f,
    @location(0) spot: vec2f,
    @location(1) @interpolate(flat) id: u32,
    @location(2) @interpolate(flat) pixels: f32,
    @location(3) @interpolate(flat) grain: u32,
}

fn shadow_corner(id: u32, found: Dot, card: Card, corner: u32) -> Shade {
    let spot = corner_spot(corner);
    let place = found.position + card.shift + card.across * spot.x + card.along * spot.y;
    var clip = view.clip * vec4f(place, 1.0);
    // Un obstacle situé avant le volume couvert projette quand même son ombre.
    clip.z = min(clip.z, clip.w);
    return Shade(clip, spot, id, found.pixels, card.grain);
}

@vertex
fn quad_shadow(@builtin(vertex_index) corner: u32, @builtin(instance_index) index: u32) -> Shade {
    let id = list[index];
    var found = fetch(id);
    let card = quad_card(id, found);
    if surfaces[found.surface].relief > 0.0 && found.has_normal && (id & LOOSE) == 0u {
        // Un point penché dépasse de la surface : enfoncé, il ne fait pas d'ombre à ses voisins.
        let flat_ = flat_normal(id);
        let lean = dot(found.normal, flat_);
        let rise = stretching(found.normal, flat_) * sqrt(max(1.0 - lean * lean, 0.0));
        found.position -= flat_ * found.radius * rise;
    }
    return shadow_corner(id, found, card, corner);
}

@vertex
fn cube_shadow(@builtin(vertex_index) corner: u32, @builtin(instance_index) index: u32) -> Shade {
    let id = list[index] & ~SIDE_MASK;
    let found = fetch(id);
    return shadow_corner(id, found, face_card(id, found, (list[index] & SIDE_MASK) >> SIDE_SHIFT), corner);
}

@fragment
fn paint_shadow(in: Shade) {
    let surface = surfaces[surface_of(in.id)];
    var opacity = surface.alpha;
    if (surface.flags & CUBE) == 0u || in.pixels <= CUBE_PIXELS {
        opacity *= coverage(in.spot, surface.flags, in.pixels);
    }
    if !is_opaque(in.clip.xy, in.grain, opacity) {
        discard;
    }
}
