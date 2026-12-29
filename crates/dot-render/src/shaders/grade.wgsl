@group(0) @binding(0) var color_map: texture_2d<f32>;
@group(0) @binding(1) var<uniform> grade: Grade;
@group(0) @binding(2) var bloom_map: texture_2d<f32>;
@group(0) @binding(3) var smooth_sampler: sampler;
@group(0) @binding(4) var gaze_map: texture_2d<f32>;

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = vec2i(position.xy);
    var color = textureLoad(color_map, pixel, 0).rgb;
    let uv = position.xy / vec2f(textureDimensions(color_map));
    if grade.bloom > 0.0 {
        color = mix(color, textureSampleLevel(bloom_map, smooth_sampler, uv, 0.0).rgb, grade.bloom);
    }
    color *= grade.exposure * exp2(textureLoad(gaze_map, vec2i(0), 0).r);
    let away = (uv - 0.5) * 1.4;
    color *= 1.0 - grade.vignette * dot(away, away);
    let grey = dot(color, vec3f(0.2126, 0.7152, 0.0722));
    color = max(mix(vec3f(grey), color, grade.saturation), vec3f(0.0));
    color = 0.18 * pow(color / 0.18, vec3f(grade.contrast));
    if (grade.flags & GRADE_TONE) != 0u {
        color = tone(color);
    }
    // Un peu de bruit efface les paliers visibles dans les dégradés sombres.
    let noise = fract(52.9829189 * fract(dot(position.xy, vec2f(0.06711056, 0.00583715))));
    color = to_srgb(clamp(color, vec3f(0.0), vec3f(1.0))) + (noise - 0.5) / 255.0;
    if (grade.flags & GRADE_ENCODE) == 0u {
        color = from_srgb(clamp(color, vec3f(0.0), vec3f(1.0)));
    }
    return vec4f(color, 1.0);
}
