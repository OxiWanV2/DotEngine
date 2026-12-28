@group(0) @binding(6) var<uniform> grade: Grade;

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = vec2i(position.xy);
    if textureLoad(depth_map, pixel, 0).r <= 0.0 {
        return vec4f(vec3f(0.02, 0.025, 0.035), 1.0);
    }
    let source = source_pixel(pixel);
    let albedo = textureLoad(albedo_map, source, 0).rgb;
    let packed = textureLoad(normal_map, source, 0);
    if packed.w < 0.5 && packed.w > 0.1 {
        let shown = select(albedo, untone(albedo), (grade.flags & GRADE_TONE) != 0u);
        return vec4f(shown / grade.exposure, 1.0);
    }
    let normal = normalize(packed.xyz * 2.0 - 1.0);
    let sun = max(dot(normal, normalize(vec3f(0.5, 0.8, 0.35))), 0.0);
    let sky = mix(vec3f(0.16, 0.14, 0.12), vec3f(0.32, 0.38, 0.48), normal.y * 0.5 + 0.5);
    return vec4f(albedo * (sun * vec3f(1.0, 0.94, 0.84) + sky), 1.0);
}
