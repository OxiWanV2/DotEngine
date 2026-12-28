@group(0) @binding(0) var<storage, read> points: array<u32>;
@group(0) @binding(1) var<storage, read> nodes: array<Node>;
@group(0) @binding(2) var<storage, read> surfaces: array<Surface>;
@group(0) @binding(3) var shapes: texture_2d_array<f32>;
@group(0) @binding(4) var shape_sampler: sampler;
@group(0) @binding(5) var<storage, read> code: array<vec4u>;

@group(1) @binding(0) var<uniform> view: View;
@group(1) @binding(1) var<storage, read> instances: array<Instance>;
@group(1) @binding(2) var<storage, read> draws: array<Draw>;
@group(1) @binding(3) var<storage, read> batches: array<Batch>;
@group(1) @binding(4) var<storage, read> loose: array<Loose>;

// En dessous, une police cube ne se distingue plus d'un disque de même surface.
const CUBE_PIXELS = 2.5;

// État d'un point avant la règle de sa matière.
struct Origin {
    normal: vec3f,
    // Rapportée au relief de la matière.
    height: f32,
    color: vec3f,
    curvature: f32,
    size: f32,
}

struct Dot {
    // Relatif à la caméra.
    position: vec3f,
    // Rayon affiché, élargi quand le niveau de détail écarte des voisins.
    radius: f32,
    normal: vec3f,
    // Rayon en pixels.
    pixels: f32,
    axes: mat3x3f,
    surface: u32,
    has_normal: bool,
    kept: bool,
}

fn move_point(rows: mat3x4f, p: vec3f) -> vec3f {
    return vec4f(p, 1.0) * rows;
}

fn turn(rows: mat3x4f, v: vec3f) -> vec3f {
    return vec4f(v, 0.0) * rows;
}

fn distance_along(p: vec3f) -> f32 {
    return dot(view.forward, vec4f(p, 1.0));
}

fn pixels_per_unit(p: vec3f) -> f32 {
    if (view.flags & VIEW_FLAT) != 0u {
        return view.focal;
    }
    return view.focal / max(distance_along(p), view.near);
}

// Direction de l'observateur vers le point.
fn sight(p: vec3f) -> vec3f {
    if (view.flags & VIEW_FLAT) != 0u {
        return view.forward.xyz;
    }
    return normalize(p);
}

fn point_index(id: u32) -> u32 {
    let batch = batches[id / BATCH_DOTS];
    return nodes[draws[batch.draw].node].first + batch.first + id % BATCH_DOTS;
}

fn local_position(node: Node, a: u32, b: u32) -> vec3f {
    let steps = vec3u(a & 4095u, a >> 12u & 4095u, a >> 24u | (b & 15u) << 8u);
    return node.low + vec3f(steps) * (node.size / 4096.0);
}

// Zéro désigne un point masqué par sa règle.
fn unpack_size(level: u32) -> f32 {
    return select(exp2((f32(level) - 160.0) / 12.0), 0.0, level == 0u);
}

// Rangé juste avant les points du nœud, du dernier au premier.
fn read_origin(node: Node, offset: u32) -> Origin {
    let at = node.first * 3u - 2u * (offset + 1u);
    let a = points[at];
    let b = points[at + 1u];
    var origin: Origin;
    origin.normal = unpack_normal(a >> 16u);
    origin.height = f32(a & 2047u) / 1023.0 - 1.0;
    origin.curvature = f32(a >> 11u & 31u) / 15.0 - 1.0;
    origin.color = unpack4x8unorm(b).rgb;
    origin.size = unpack_size(b >> 24u);
    return origin;
}

fn fetch(id: u32) -> Dot {
    if (id & LOOSE) != 0u {
        return fetch_loose(id & ~LOOSE);
    }
    let batch = batches[id / BATCH_DOTS];
    let draw = draws[batch.draw];
    let node = nodes[draw.node];
    let instance = instances[draw.instance];
    let offset = batch.first + id % BATCH_DOTS;
    let index = node.first + offset;
    let a = points[index * 3u];
    let b = points[index * 3u + 1u];
    let c = points[index * 3u + 2u];

    var found: Dot;
    found.surface = instance.surfaces + (c >> 24u);
    let surface = surfaces[found.surface];
    found.position = move_point(instance.now, local_position(node, a, b));

    let size = unpack_size(b >> 8u & 255u);
    let exact = select(size, surface.size, min(surface.size, size) > 0.0);
    let ratio = pixels_per_unit(found.position);
    let spacing = view.spacing / (ratio * instance.scale);
    let own = node.spacing * exp2(-(f32(b >> 4u & 15u) + unit(hash(index))) * node.lod_step);
    found.kept = own >= spacing;
    if !found.kept && offset == 0u && (draw.flags & DRAW_ROOT) != 0u {
        // Un objet plus petit qu'un pixel n'en remplit qu'une partie.
        let share = max(node.spacing, exact) / spacing;
        let chance = unit(hash(draw.instance * 7919u + view.frame * (view.flags >> 1u & 1u)));
        found.kept = chance < share * share;
    }

    // Les points gardés couvrent la place de ceux qui manquent, sans dépasser la densité
    // voulue par l'auteur du modèle.
    let fill = min(exact * 0.5 / node.finest, 1.0);
    let gap = select(0.0, spacing + 0.7 * node.finest, spacing > 0.8 * node.finest);
    found.radius = max(exact * 0.5, fill * gap) * instance.scale;
    found.pixels = found.radius * ratio;

    found.has_normal = (b >> 16u) != NO_NORMAL;
    if found.has_normal {
        found.normal = normalize(turn(instance.now, unpack_normal(b >> 16u)));
    }
    let scale = 1.0 / instance.scale;
    found.axes = mat3x3f(
        turn(instance.now, vec3f(scale, 0.0, 0.0)),
        turn(instance.now, vec3f(0.0, scale, 0.0)),
        turn(instance.now, vec3f(0.0, 0.0, scale)),
    );
    return found;
}

fn fetch_loose(index: u32) -> Dot {
    let source = loose[index];
    var found: Dot;
    found.position = source.position;
    found.radius = source.radius;
    found.pixels = source.radius * pixels_per_unit(source.position);
    found.surface = source.surface;
    found.has_normal = source.normal != NO_NORMAL;
    if found.has_normal {
        found.normal = unpack_normal(source.normal);
    }
    found.axes = mat3x3f(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 1.0, 0.0), vec3f(0.0, 0.0, 1.0));
    found.kept = true;
    return found;
}

// Position à l'image précédente, relative à la caméra d'alors.
fn past_position(id: u32) -> vec3f {
    if (id & LOOSE) != 0u {
        let source = loose[id & ~LOOSE];
        return source.position + view.shift - source.velocity * (view.time - view.past_time);
    }
    let batch = batches[id / BATCH_DOTS];
    let draw = draws[batch.draw];
    let node = nodes[draw.node];
    let index = node.first + batch.first + id % BATCH_DOTS;
    let place = local_position(node, points[index * 3u], points[index * 3u + 1u]);
    return move_point(instances[draw.instance].past, place);
}

fn dot_color(id: u32) -> vec3f {
    if (id & LOOSE) != 0u {
        return from_srgb(unpack4x8unorm(loose[id & ~LOOSE].color).rgb);
    }
    let tint = unpack4x8unorm(instances[draws[batches[id / BATCH_DOTS].draw].instance].tint);
    let color = unpack4x8unorm(points[point_index(id) * 3u + 2u]);
    return from_srgb(color.rgb) * from_srgb(tint.rgb);
}
