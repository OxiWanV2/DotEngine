// Remplace un point proche de la caméra par des points plus fins, tirés de la règle de sa matière.
//
// Les détails sont calculés une fois, par paquets de 32, puis gardés d'une image à l'autre. Une
// clé tirée de tout ce dont ils dépendent les désigne : il n'y a jamais rien à invalider.

// Écart entre points, en multiples de l'écart visé, où les détails commencent à apparaître puis
// ont tous remplacé leur parent.
const START = 1.8;
const FULL = 3.0;
// Points nécessaires pour couvrir un disque, par carré du rapport des écarts.
const FILL = 2.2;
// Part du rayon occupée par les centres des détails.
const SPREAD = 0.96;
const PACK = 32u;
// Chaque niveau double le nombre de détails gardés pour un point.
const LEVELS = 7u;
const PROBES = 8u;
const NOWHERE = 0xffffffffu;
// Le numéro d'un paquet dans son point occupe les bits hauts de l'identifiant.
const PART_SHIFT = 26u;
// Un numéro de paquet ou de case, puis la face d'un cube, puis le niveau.
const FACE_SHIFT = 25u;
const LEVEL_SHIFT = 28u;
const PLACE_MASK = (1u << FACE_SHIFT) - 1u;
// Largeur à partir de laquelle un carré de cube est assez grand, en écarts visés.
const TILE = 0.6;
// Les carrés passent juste devant la face qu'ils recouvrent.
const TILE_LIFT = 1.004;

struct Entry {
    key: vec2u,
    // Premier paquet, dans une numérotation qui ne revient jamais en arrière.
    place: u32,
    used: atomic<u32>,
    claim: atomic<u32>,
    unused: u32,
}

struct Cache {
    head: u32,
    // Part des détails voulus que la place disponible permet.
    thrift: f32,
    unused: vec2u,
    entries: array<Entry>,
}

// Détails à montrer, demandes, puis calculs à faire, à la suite.
@group(2) @binding(4) var<storage, read_write> work: array<vec2u>;
@group(2) @binding(5) var<storage, read_write> generated: array<Loose>;
@group(2) @binding(6) var<storage, read_write> cache: Cache;
@group(2) @binding(7) var<storage, read_write> stored: array<vec4u>;

struct Parent {
    // Surface avant relief, dans le repère du modèle.
    place: vec3f,
    normal: vec3f,
    across: vec3f,
    along: vec3f,
    radius: f32,
    // Détails à montrer, et combien il en faudrait sans manque de place.
    count: f32,
    wanted: f32,
    base: vec3f,
    curvature: f32,
    seed: u32,
    surface: u32,
    instance: u32,
    key: vec2u,
    is_cube: bool,
    // Faces dégagées d'un cube.
    faces: u32,
}

const SMALLEST_GRAIN = 4u;

// Carrés le long du côté d'une face, selon le niveau. Il y en a toujours un nombre entier de
// paquets, sauf au premier.
fn grain_of(level: u32) -> u32 {
    return select(4u << (level + 1u) / 2u, SMALLEST_GRAIN, level == 0u);
}

fn axis_of(face: u32) -> vec3f {
    var axis = vec3f(0.0);
    axis[face % 3u] = select(1.0, -1.0, face >= 3u);
    return axis;
}

// Nul dans un cache qui n'a jamais servi.
fn thrift() -> f32 {
    return select(1.0, cache.thrift, cache.thrift > 0.0);
}

// Nombre de détails, fractionnaire : le dernier apparaît en grandissant. Quand la place manque,
// les détails sont plus gros et les points les plus petits n'en demandent plus.
fn child_count(pixels: f32, share: f32) -> f32 {
    let ratio = pixels * sqrt(share) / (1.1 * view.detail);
    let count = mix(1.0, FILL * ratio * ratio, smoothstep(START, FULL, ratio));
    return clamp(count, 1.0, f32(PACK << (LEVELS - 1u)));
}

fn wants_detail(id: u32, found: Dot) -> bool {
    if view.detail <= 0.0 || (id & LOOSE) != 0u || id >> PART_SHIFT != 0u {
        return false;
    }
    let surface = surfaces[found.surface];
    if surface.rule_size == 0u || (surface.flags & UPRIGHT) != 0u {
        return false;
    }
    if (surface.flags & CUBE) != 0u {
        return found.pixels > f32(SMALLEST_GRAIN) * 0.5 * TILE * view.detail;
    }
    if !found.has_normal {
        return false;
    }
    let batch = batches[id / BATCH_DOTS];
    let draw = draws[batch.draw];
    let origin = read_origin(nodes[draw.node], batch.first + id % BATCH_DOTS);
    let radius = origin.size * 0.5 * instances[draw.instance].scale;
    return radius * pixels_per_unit(found.position) * sqrt(thrift()) > START * 1.1 * view.detail;
}

// `face` ne compte que pour un cube.
fn read_parent(id: u32, face: u32) -> Parent {
    let batch = batches[id / BATCH_DOTS];
    let draw = draws[batch.draw];
    let node = nodes[draw.node];
    let instance = instances[draw.instance];
    let offset = batch.first + id % BATCH_DOTS;
    let index = (node.first + offset) * 3u;
    let a = points[index];
    let b = points[index + 1u];
    let origin = read_origin(node, offset);

    var parent: Parent;
    parent.instance = draw.instance;
    parent.surface = instance.surfaces + (points[index + 2u] >> 24u);
    let surface = surfaces[parent.surface];
    let n = origin.normal;
    parent.normal = n;
    parent.place = local_position(node, a, b) - n * origin.height * surface.relief;
    let guide = select(vec3f(0.0, 1.0, 0.0), vec3f(0.0, 0.0, 1.0), abs(n.y) > 0.99);
    parent.across = normalize(cross(guide, n));
    parent.along = cross(n, parent.across);
    parent.radius = origin.size * 0.5;
    parent.base = origin.color;
    parent.curvature = origin.curvature;
    parent.is_cube = (surface.flags & CUBE) != 0u;
    if parent.is_cube {
        parent.faces = points[node.first * 3u - 2u * (offset + 1u)] & 63u;
        parent.radius = 0.5 * select(origin.size, surface.size, surface.size > 0.0);
        parent.normal = axis_of(face);
        parent.across = axis_of((face + 1u) % 3u);
        parent.along = axis_of((face + 2u) % 3u);
        parent.place = local_position(node, a, b) + parent.normal * parent.radius;
        parent.curvature = 0.0;
    } else {
        let position = move_point(instance.now, parent.place);
        let pixels = parent.radius * instance.scale * pixels_per_unit(position);
        parent.count = child_count(pixels, thrift());
        parent.wanted = child_count(pixels, 1.0);
    }
    // Même tirage que sur le processeur.
    let corner = bitcast<vec3u>(node.low);
    let place = hash(hash(hash(corner.x) ^ corner.y) ^ corner.z);
    parent.seed = hash(place ^ offset);
    let before = node.first * 3u - 2u * (offset + 1u);
    let whole = hash(hash(points[before]) ^ points[before + 1u]);
    parent.key = vec2u(
        hash(parent.seed ^ hash(surface.rule_index ^ hash(a))),
        hash(whole ^ hash(b ^ hash(bitcast<u32>(node.size) ^ place))),
    );
    if parent.is_cube {
        parent.key.x = hash(parent.key.x ^ (face + 1u) * 0x9e3779b9u);
    }
    return parent;
}

fn level_key(parent: Parent, level: u32) -> vec2u {
    return vec2u(hash(parent.key.x ^ level), parent.key.y | 1u);
}

fn packs() -> u32 {
    return arrayLength(&stored) / PACK;
}

// Les paquets que les calculs de cette image vont écraser sont déjà considérés comme perdus.
fn is_kept(place: u32) -> bool {
    return cache.head - place <= packs() - lists.budget;
}

fn find(key: vec2u) -> u32 {
    for (var probe = 0u; probe < PROBES; probe++) {
        let index = (key.x + probe) % arrayLength(&cache.entries);
        if all(cache.entries[index].key == key) && is_kept(cache.entries[index].place) {
            atomicStore(&cache.entries[index].used, view.frame);
            return cache.entries[index].place;
        }
    }
    return NOWHERE;
}

fn was_covered(parent: Parent, radius: f32) -> bool {
    if lists.pyramid == 0u {
        return false;
    }
    let place = move_point(instances[parent.instance].past, parent.place);
    let clip = view.past * vec4f(place - sight(place) * radius, 1.0);
    if clip.w <= view.near {
        return false;
    }
    let pixel = (vec2f(clip.x, -clip.y) / clip.w * 0.5 + 0.5) * view.size;
    let reach = radius * view.focal / select(clip.w, 1.0, (view.flags & VIEW_FLAT) != 0u);
    return is_covered(pixel - reach, pixel + reach, clip.z / clip.w);
}

// Inscrit les paquets d'un point, déjà calculés à la place donnée.
fn show_packs(id: u32, face: u32, level: u32, place: u32, parts: u32) -> bool {
    let first = atomicAdd(&counters.packs, parts);
    let fits = first + parts <= lists.packs;
    for (var part = 0u; part < parts && first + part < lists.packs; part++) {
        let slot = (place + part) % packs() | face << FACE_SHIFT | level << LEVEL_SHIFT;
        work[first + part] = select(vec2u(NOWHERE), vec2u(id | part << PART_SHIFT, slot), fits);
    }
    return fits;
}

fn wish_for(id: u32, face: u32, level: u32) {
    let wish = atomicAdd(&counters.wishes, 1u);
    if wish < lists.wishes {
        work[lists.packs + wish] = vec2u(id, level | face << 4u);
    }
}

// Découpe les faces visibles d'un cube. Le cube reste dessiné derrière elles, sauf si l'on peut
// voir à travers. Rend vrai s'il n'a plus à l'être.
fn plant_cube(id: u32) -> bool {
    var is_whole = true;
    for (var face = 0u; face < 6u; face++) {
        let parent = read_parent(id, face);
        if (parent.faces >> face & 1u) == 0u {
            continue;
        }
        let instance = instances[parent.instance];
        let position = move_point(instance.now, parent.place);
        let radius = parent.radius * instance.scale;
        let outward = turn(instance.now, parent.normal);
        if dot(outward, sight(position)) >= 0.0 || !on_screen(position, radius * 1.42) {
            continue;
        }
        if was_covered(parent, radius) {
            is_whole = false;
            continue;
        }
        let across = 2.0 * radius * pixels_per_unit(position) / (TILE * view.detail);
        let most = min(across * sqrt(thrift()), f32(view.grain));
        atomicAdd(&counters.wanted, u32(pow(clamp(across, 1.0, f32(view.grain)), 2.0)));
        if most < f32(SMALLEST_GRAIN) {
            is_whole = false;
            continue;
        }
        let steps = u32(log2(most / f32(SMALLEST_GRAIN)));
        let wanted = select(2u * steps - 1u, 0u, steps == 0u);
        atomicAdd(&counters.held, 1u << wanted);
        var level = wanted;
        var place = find(level_key(parent, wanted));
        if place == NOWHERE {
            wish_for(id, face, wanted);
            level = select(wanted + 2u, 1u, wanted == 0u);
            place = find(level_key(parent, level));
            for (var lower = steps; place == NOWHERE && lower > 0u; lower--) {
                level = select(2u * lower - 3u, 0u, lower == 1u);
                place = find(level_key(parent, level));
            }
        }
        if place == NOWHERE || !show_packs(id, face, level, place, 1u << level) {
            is_whole = false;
        }
    }
    let surface = surfaces[read_parent(id, 0u).surface];
    return is_whole && (surface.alpha < 1.0 || (surface.flags & PIERCED) != 0u);
}

// Inscrit un point à remplacer. Rend faux si ses détails ne sont pas prêts : il reste tel quel.
fn plant(id: u32) -> bool {
    let parent = read_parent(id, 0u);
    if parent.is_cube {
        return plant_cube(id);
    }
    let instance = instances[parent.instance];
    let surface = surfaces[parent.surface];
    let position = move_point(instance.now, parent.place);
    let radius = (parent.radius + surface.relief) * instance.scale;
    if !on_screen(position, radius) {
        return true;
    }
    let outward = normalize(turn(instance.now, parent.normal));
    if (surface.flags & SOLID) != 0u && dot(outward, sight(position)) > 0.35 {
        return true;
    }
    // Un point caché ne prend pas la place de détails visibles.
    if was_covered(parent, radius) {
        return false;
    }
    atomicAdd(&counters.wanted, u32(ceil(parent.wanted)));

    let wanted = u32(ceil(log2(max(parent.count / f32(PACK), 1.0))));
    atomicAdd(&counters.held, 1u << wanted);
    var level = wanted;
    var place = find(level_key(parent, wanted));
    if place == NOWHERE {
        wish_for(id, 0u, wanted);
        // En attendant, un niveau voisin fait l'affaire.
        level = min(wanted + 1u, LEVELS - 1u);
        place = find(level_key(parent, level));
        for (var lower = wanted; place == NOWHERE && lower > 0u; lower--) {
            level = lower - 1u;
            place = find(level_key(parent, level));
        }
        if place == NOWHERE {
            return false;
        }
    }

    let parts = u32(ceil(min(parent.count, f32(PACK << level)) / f32(PACK)));
    return show_packs(id, 0u, level, place, parts);
}

// Case à prendre pour une nouvelle clé : une case vide ou périmée, sinon la moins utile.
fn vacancy(key: vec2u) -> u32 {
    var best = NOWHERE;
    var oldest = 2u;
    for (var probe = 0u; probe < PROBES; probe++) {
        let index = (key.x + probe) % arrayLength(&cache.entries);
        let is_empty = cache.entries[index].key.y == 0u || !is_kept(cache.entries[index].place);
        let age = view.frame - atomicLoad(&cache.entries[index].used);
        if is_empty {
            return index;
        }
        if age > oldest {
            oldest = age;
            best = index;
        }
    }
    return best;
}

// Chaque demande vise une case ; `admit` tranche entre celles qui visent la même.
@compute @workgroup_size(64)
fn claim(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) slot: u32) {
    let index = (group.y * 256u + group.x) * 64u + slot;
    if index >= min(atomicLoad(&counters.wishes), lists.wishes) {
        return;
    }
    let wish = work[lists.packs + index];
    let level = wish.y & 15u;
    let face = wish.y >> 4u;
    let target_ = vacancy(level_key(read_parent(wish.x, face), level));
    if target_ != NOWHERE {
        atomicMax(&cache.entries[target_].claim, index + 1u);
        work[lists.packs + index].y = target_ | face << FACE_SHIFT | level << LEVEL_SHIFT;
    } else {
        work[lists.packs + index].x = NOWHERE;
    }
}

@compute @workgroup_size(64)
fn admit(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) slot: u32) {
    let index = (group.y * 256u + group.x) * 64u + slot;
    if index >= min(atomicLoad(&counters.wishes), lists.wishes) {
        return;
    }
    let wish = work[lists.packs + index];
    let entry = wish.y & PLACE_MASK;
    let face = wish.y >> FACE_SHIFT & 7u;
    if wish.x == NOWHERE || atomicLoad(&cache.entries[entry].claim) != index + 1u {
        return;
    }
    atomicStore(&cache.entries[entry].claim, 0u);
    let level = wish.y >> LEVEL_SHIFT;
    let parts = 1u << level;
    let first = atomicAdd(&counters.fresh, parts);
    let fits = first + parts <= lists.budget;
    let chores = lists.packs + lists.wishes;
    for (var part = 0u; part < parts && first + part < lists.budget; part++) {
        let to = (cache.head + first + part) % packs() | face << FACE_SHIFT | level << LEVEL_SHIFT;
        let chore = vec2u(wish.x | part << PART_SHIFT, to);
        work[chores + first + part] = select(vec2u(NOWHERE), chore, fits);
    }
    if fits {
        cache.entries[entry].key = level_key(read_parent(wish.x, face), level);
        cache.entries[entry].place = cache.head + first;
        atomicStore(&cache.entries[entry].used, view.frame);
    }
}

// Place d'un détail dans son parent, en rayons. Le premier est au centre.
fn child_spot(parent: Parent, index: u32) -> vec2f {
    let pair = bitcast<vec4f>(code[index / 2u]);
    let spot = select(pair.xy, pair.zw, index % 2u == 1u) * SPREAD;
    let angle = unit(hash(parent.seed)) * 6.2831853;
    let axis = vec2f(cos(angle), sin(angle));
    return vec2f(spot.x * axis.x - spot.y * axis.y, spot.x * axis.y + spot.y * axis.x);
}

fn site_at(parent: Parent, spot: vec2f, random: f32) -> Site {
    let place = parent.place + (parent.across * spot.x + parent.along * spot.y) * parent.radius;
    let chance = vec3f(random, parent.curvature, unit(parent.seed));
    return Site(place, parent.normal, parent.base, chance, vec3f(spot, 0.0));
}

// Mots : hauteur sur 16 bits, taille sur 8, translucidité ; normale ; couleur et rugosité ;
// métal, émission. Une taille nulle désigne un détail absent.
fn paint_child(parent: Parent, index: u32, share: f32) -> vec4u {
    let surface = surfaces[parent.surface];
    let spot = child_spot(parent, index);
    let seed = select(hash(parent.seed ^ index), parent.seed, index == 0u);
    let random = unit(seed);
    // Trois prises en triangle autour du détail : la première donne tout, les deux autres
    // seulement la hauteur, d'où l'on tire la pente.
    let angle = unit(hash(seed)) * 6.2831853;
    let first = vec2f(cos(angle), sin(angle)) * share / 2.2;
    let side = vec2f(-first.y, first.x) * 0.8660254;
    let painted = paint_rule(surface, site_at(parent, spot + first, random));
    let shape = painted.shape;
    if shape.z < 1.0 && random >= shape.z {
        return vec4u(0u);
    }

    var normal = parent.normal;
    var height = shape.x;
    if surface.relief > 0.0 {
        let left = rule_height(surface, site_at(parent, spot + side - first * 0.5, random));
        let right = rule_height(surface, site_at(parent, spot - side - first * 0.5, random));
        let step = share * parent.radius / 2.2;
        let slope = (first * (2.0 * shape.x - left - right) + side * (left - right) * 2.0)
            * parent.radius / (3.0 * step * step);
        normal = normalize(normal - parent.across * slope.x - parent.along * slope.y);
        height = (shape.x + left + right) / 3.0;
        // Un détail penché ne doit pas dépasser du relief qu'il représente.
        let lean = max(dot(normal, parent.normal), 0.14);
        let rise = share * parent.radius * max(1.0, 0.7 / lean) * sqrt(max(1.0 - lean * lean, 0.0));
        let top = max(shape.x, max(left, right));
        height -= max(height + rise - top, 0.0) * smoothstep(0.8, 0.5, lean);
        height = clamp(height, -surface.relief, surface.relief) / surface.relief;
    }
    // Pour une règle qui dessine dans le point, la taille est déjà celle du point entier.
    let size = select(shape.y, 1.0, (surface.flags & WHOLE) != 0u);
    let light = painted.light;
    let steps = max(u32(clamp(log2(size) * 24.0 + 128.0, 1.0, 255.0)), 1u);
    return vec4u(
        (u32(i32(round(height * 32767.0))) & 0xffffu) | steps << 16u | u32(painted.last.x * 255.0) << 24u,
        pack_fine_normal(normal),
        pack4x8unorm(vec4f(painted.color, light.x)),
        pack4x8unorm(vec4f(light.y, log2(1.0 + light.z) / 14.0, 0.0, 0.0)),
    );
}

fn tile_spot(index: u32, grain: u32) -> vec2f {
    return (vec2f(vec2u(index % grain, index / grain)) + 0.5) / f32(grain) * 2.0 - 1.0;
}

// Mots : translucidité ; normale ; couleur et rugosité ; métal, émission, densité. Un carré a une
// seule teinte et ne bouge pas : son relief ne se voit que dans la lumière.
fn paint_tile(parent: Parent, index: u32, grain: u32) -> vec4u {
    if index >= grain * grain {
        return vec4u(0u);
    }
    let surface = surfaces[parent.surface];
    let step = 2.0 / f32(grain);
    let spot = tile_spot(index, grain);
    // Sur la face même, les motifs qui comptent les cases hésiteraient entre deux.
    var inner = parent;
    inner.place -= parent.normal * parent.radius * step * 0.5;
    let random = unit(hash(parent.seed ^ hash(index + 1u) ^ parent.key.x));

    // De loin, un carré fait la moyenne de ceux qu'il remplace.
    let takes = select(4u, 1u, grain >= view.grain);
    var color = vec3f(0.0);
    var light = vec3f(0.0);
    var rest = vec2f(0.0);
    for (var take = 0u; take < takes; take++) {
        let corner = vec2f(vec2u(take & 1u, take >> 1u)) - 0.5;
        let nudge = select(corner * step * 0.5, vec2f(0.0), takes == 1u);
        let painted = paint_rule(surface, site_at(inner, spot + nudge, random));
        color += painted.color / f32(takes);
        light += painted.light / f32(takes);
        rest += vec2f(painted.last.x, painted.shape.z) / f32(takes);
    }
    var normal = parent.normal;
    if surface.relief > 0.0 {
        let right = rule_height(surface, site_at(inner, spot + vec2f(step, 0.0), random));
        let left = rule_height(surface, site_at(inner, spot - vec2f(step, 0.0), random));
        let up = rule_height(surface, site_at(inner, spot + vec2f(0.0, step), random));
        let down = rule_height(surface, site_at(inner, spot - vec2f(0.0, step), random));
        let slope = vec2f(right - left, up - down) / (2.0 * step * parent.radius);
        normal = normalize(normal - parent.across * slope.x - parent.along * slope.y);
    }
    return vec4u(
        select(0u, 128u, rest.y > 0.0) << 16u | u32(rest.x * 255.0) << 24u,
        pack_fine_normal(normal),
        pack4x8unorm(vec4f(color, light.x)),
        pack4x8unorm(vec4f(light.y, log2(1.0 + light.z) / 14.0, rest.y, 0.0)),
    );
}

// Calcule les détails admis dans le cache.
@compute @workgroup_size(128)
fn evaluate(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) slot: u32) {
    let index = (group.y * 256u + group.x) * 4u + slot / PACK;
    if index >= min(atomicLoad(&counters.fresh), lists.budget) {
        return;
    }
    let chore = work[lists.packs + lists.wishes + index];
    if chore.x == NOWHERE {
        return;
    }
    let parent = read_parent(chore.x & ((1u << PART_SHIFT) - 1u), chore.y >> FACE_SHIFT & 7u);
    let child = (chore.x >> PART_SHIFT) * PACK + slot % PACK;
    let level = chore.y >> LEVEL_SHIFT;
    let to = (chore.y & PLACE_MASK) * PACK + slot % PACK;
    if parent.is_cube {
        stored[to] = paint_tile(parent, child, grain_of(level));
        return;
    }
    let share = sqrt(FILL / (0.7 * f32(PACK << level)));
    stored[to] = paint_child(parent, child, share);
}

fn show_tile(parent: Parent, face: u32, index: u32, grain: u32, data: vec4u, child: ptr<function, Loose>) {
    let instance = instances[parent.instance];
    let spot = tile_spot(index, grain) * parent.radius;
    let centre = parent.place - parent.normal * parent.radius;
    let local = centre + parent.normal * parent.radius * TILE_LIFT
        + parent.across * spot.x + parent.along * spot.y;
    (*child).position = move_point(instance.now, local);
    (*child).radius = parent.radius / f32(grain) * instance.scale;
    (*child).velocity = move_point(instance.past, local);
    (*child).color |= u32(unpack4x8unorm(data.w).z * 255.0) << 24u;
    (*child).normal = pack_fine_normal(normalize(turn(instance.now, unpack_fine_normal(data.y))));
    // Un carré garde l'orientation de sa face, que sa normale penchée ne dit pas.
    (*child).flat_normal = parent.instance << 3u | face;
}

fn show_child(id: u32, face: u32, index: u32, level: u32, data: vec4u, child: ptr<function, Loose>) -> bool {
    let steps = data.x >> 16u & 255u;
    if steps == 0u {
        return false;
    }
    let parent = read_parent(id, face);
    let instance = instances[parent.instance];
    let tint = from_srgb(unpack4x8unorm(instance.tint).rgb);
    let color = unpack4x8unorm(data.z);
    let light = unpack4x8unorm(data.w);
    (*child).color = pack4x8unorm(vec4f(to_srgb(from_srgb(color.rgb) * tint), 0.0));
    (*child).surface = parent.surface;
    (*child).light = pack4x8unorm(vec4f(color.a, light.x, light.y, f32(data.x >> 24u) / 255.0));
    if parent.is_cube {
        show_tile(parent, face, index, grain_of(level), data, child);
        return on_screen((*child).position, (*child).radius * 1.42);
    }
    let count = min(parent.count, f32(PACK << level));
    if f32(index) >= count {
        return false;
    }
    let surface = surfaces[parent.surface];
    let spot = child_spot(parent, index) * parent.radius;
    let height = f32(i32(data.x << 16u) >> 16u) / 32767.0 * surface.relief;
    let local = parent.place + parent.across * spot.x + parent.along * spot.y + parent.normal * height;
    let flat_ = normalize(turn(instance.now, parent.normal));
    let rest = move_point(instance.now, local);
    let foot = local.y * instance.scale;
    let position = rest + displacement(surface, rest, flat_, foot, view.time);
    let normal = normalize(turn(instance.now, unpack_fine_normal(data.y)));
    if (surface.flags & SOLID) != 0u && dot(normal, sight(position)) > 0.25 {
        return false;
    }
    let grown = min(count - f32(index), 1.0) * exp2((f32(steps) - 128.0) / 24.0);
    let radius = parent.radius * min(1.0, sqrt(FILL / count)) * grown * instance.scale;
    if !on_screen(position, radius) {
        return false;
    }
    (*child).position = position;
    (*child).radius = radius;
    let past = move_point(instance.past, local);
    (*child).velocity = past + displacement(surface, past - view.shift, flat_, foot, view.past_time);
    (*child).normal = pack_fine_normal(normal);
    (*child).flat_normal = pack_fine_normal(flat_);
    return true;
}

var<workgroup> kept: atomic<u32>;
var<workgroup> first_child: u32;
var<workgroup> first_child_quad: u32;
var<workgroup> room: u32;

// Place les détails gardés dans l'image.
@compute @workgroup_size(128)
fn expand(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) slot: u32) {
    let index = (group.y * 256u + group.x) * 4u + slot / PACK;
    var child: Loose;
    var shown = false;
    if index < min(atomicLoad(&counters.packs), lists.packs) {
        let pack = work[index];
        if pack.x != NOWHERE {
            let data = stored[(pack.y & PLACE_MASK) * PACK + slot % PACK];
            let face = pack.y >> FACE_SHIFT & 7u;
            let number = (pack.x >> PART_SHIFT) * PACK + slot % PACK;
            let id = pack.x & ((1u << PART_SHIFT) - 1u);
            shown = show_child(id, face, number, pack.y >> LEVEL_SHIFT, data, &child);
        }
    }
    var mine = 0u;
    if shown {
        mine = atomicAdd(&kept, 1u);
    }
    workgroupBarrier();
    if slot == 0u {
        let count = atomicLoad(&kept);
        first_child = atomicAdd(&counters.generated, count);
        room = min(lists.detail - min(first_child, lists.detail), count);
        first_child_quad = atomicAdd(&counters.quads, room);
    }
    workgroupBarrier();
    if shown && mine < room && first_child_quad + mine < lists.capacity {
        generated[first_child + mine] = child;
        quads[first_child_quad + mine] = GENERATED | (first_child + mine);
    }
}
