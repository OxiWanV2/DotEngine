@group(0) @binding(0) var depth: texture_2d<f32>;
@group(0) @binding(1) var finer: texture_2d<f32>;
@group(0) @binding(2) var coarser: texture_storage_2d<r32float, write>;

// La profondeur est inversée : le plus lointain est le minimum.
@compute @workgroup_size(8, 8)
fn first_level(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= textureDimensions(coarser)) {
        return;
    }
    let last = textureDimensions(depth) - 1u;
    var farthest = 1.0;
    for (var i = 0u; i < 4u; i++) {
        let texel = min(id.xy * 2u + vec2u(i & 1u, i >> 1u), last);
        farthest = min(farthest, textureLoad(depth, texel, 0).r);
    }
    textureStore(coarser, id.xy, vec4f(farthest));
}

@compute @workgroup_size(8, 8)
fn next_level(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= textureDimensions(coarser)) {
        return;
    }
    // Une dimension impaire laisse une rangée de plus au dernier texel.
    let size = textureDimensions(finer);
    let last = size - 1u;
    let span = select(vec2u(1u), vec2u(2u), (id.xy + 1u) * 2u + 1u == size);
    var farthest = 1.0;
    for (var y = 0u; y <= span.y; y++) {
        for (var x = 0u; x <= span.x; x++) {
            farthest = min(farthest, textureLoad(finer, min(id.xy * 2u + vec2u(x, y), last), 0).r);
        }
    }
    textureStore(coarser, id.xy, vec4f(farthest));
}
