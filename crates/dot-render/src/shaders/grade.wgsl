@group(0) @binding(0) var color_map: texture_2d<f32>;
@group(0) @binding(1) var<uniform> grade: Grade;

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = vec2i(position.xy);
    var color = textureLoad(color_map, pixel, 0).rgb * grade.exposure;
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
