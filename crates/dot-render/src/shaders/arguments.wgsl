struct Counters {
    batches: u32,
    quads: u32,
    cubes: u32,
    unused: u32,
}

struct Arguments {
    classify: vec3u,
    batches: u32,
    quads: vec4u,
    cubes: vec4u,
}

struct Capacity {
    batches: u32,
    quads: u32,
    cubes: u32,
    unused: u32,
}

@group(0) @binding(0) var<storage, read> counters: Counters;
@group(0) @binding(1) var<storage, read_write> arguments: Arguments;
@group(0) @binding(2) var<uniform> capacity: Capacity;

@compute @workgroup_size(1)
fn prepare_classify() {
    let count = min(counters.batches, capacity.batches);
    arguments.batches = count;
    arguments.classify = vec3u(256u, (count + 255u) / 256u, 1u);
}

@compute @workgroup_size(1)
fn prepare_draws() {
    arguments.quads = vec4u(4u, min(counters.quads, capacity.quads), 0u, 0u);
    arguments.cubes = vec4u(18u, min(counters.cubes, capacity.cubes), 0u, 0u);
}
