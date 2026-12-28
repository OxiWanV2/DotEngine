@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var albedo_map: texture_2d<f32>;
@group(0) @binding(2) var normal_map: texture_2d<f32>;
@group(0) @binding(3) var surface_map: texture_2d<f32>;
@group(0) @binding(4) var depth_map: texture_depth_2d;

struct Screen {
    @builtin(position) clip: vec4f,
}

@vertex
fn fullscreen(@builtin(vertex_index) index: u32) -> Screen {
    let corner = vec2f(vec2u(index & 1u, index >> 1u)) * 4.0 - 1.0;
    return Screen(vec4f(corner, 0.0, 1.0));
}

@fragment
fn shade(in: Screen) -> @location(0) vec4f {
    let pixel = vec2u(in.clip.xy);
    if textureLoad(depth_map, pixel, 0) <= 0.0 {
        return vec4f(vec3f(0.02, 0.025, 0.035), 1.0);
    }
    let albedo = textureLoad(albedo_map, pixel, 0).rgb;
    let packed = textureLoad(normal_map, pixel, 0);
    if packed.w < 0.5 && packed.w > 0.1 {
        return vec4f(albedo, 1.0);
    }
    let normal = normalize(packed.xyz * 2.0 - 1.0);
    let sun = max(dot(normal, normalize(vec3f(0.5, 0.8, 0.35))), 0.0);
    let sky = mix(vec3f(0.16, 0.14, 0.12), vec3f(0.32, 0.38, 0.48), normal.y * 0.5 + 0.5);
    return vec4f(albedo * (sun * vec3f(1.0, 0.94, 0.84) + sky), 1.0);
}
