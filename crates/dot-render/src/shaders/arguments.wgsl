struct Counters {
    batches: u32,
    quads: u32,
    cubes: u32,
    generated: u32,
    packs: u32,
    wishes: u32,
    fresh: u32,
    wanted: u32,
    held: u32,
    specks: u32,
}

struct Arguments {
    classify: vec3u,
    batches: u32,
    quads: vec4u,
    cubes: vec4u,
    wishes: vec3u,
    evaluate: vec3u,
    expand: vec3u,
}

struct Room {
    batches: u32,
    dots: u32,
    packs: u32,
    wishes: u32,
    budget: u32,
    // Détails que l'image peut contenir, et paquets que le cache peut garder sans s'épuiser.
    detail: u32,
    kept: u32,
}

struct Cache {
    head: u32,
    thrift: f32,
}

@group(0) @binding(0) var<storage, read_write> counters: Counters;
@group(0) @binding(1) var<storage, read_write> arguments: Arguments;
@group(0) @binding(2) var<uniform> room: Room;
@group(0) @binding(3) var<storage, read_write> cache: Cache;

// Une dimension d'appel est limitée à 65535 : on étale sur deux.
fn spread(groups: u32) -> vec3u {
    return vec3u(min(groups, 256u), (groups + 255u) / 256u, 1u);
}

@compute @workgroup_size(1)
fn prepare_classify() {
    let count = min(counters.batches, room.batches);
    arguments.batches = count;
    arguments.classify = spread(count);
}

@compute @workgroup_size(1)
fn prepare_detail() {
    arguments.expand = spread((min(counters.packs, room.packs) + 3u) / 4u);
    arguments.wishes = spread((min(counters.wishes, room.wishes) + 63u) / 64u);
    // Vaut pour l'image suivante. Quand la place manque, chaque point reçoit moins de détails,
    // plus gros. Un niveau de plus double la mémoire occupée : on ne remonte que s'il tient.
    let load = f32(counters.held) / f32(room.kept);
    let easing = select(select(1.0, 1.1, load < 0.45), max(1.0 / load, 0.5), load > 1.0);
    let shown = f32(room.detail) / f32(max(counters.wanted, 1u));
    let before = select(1.0, cache.thrift, cache.thrift > 0.0);
    cache.thrift = clamp(min(before * easing, shown), 0.02, 1.0);
}

@compute @workgroup_size(1)
fn prepare_evaluate() {
    let fresh = min(counters.fresh, room.budget);
    arguments.evaluate = spread((fresh + 3u) / 4u);
    cache.head += fresh;
}

@compute @workgroup_size(1)
fn prepare_draws() {
    arguments.quads = vec4u(4u, min(counters.quads, room.dots), 0u, 0u);
    arguments.cubes = vec4u(4u, min(counters.cubes, room.dots), 0u, 0u);
}
