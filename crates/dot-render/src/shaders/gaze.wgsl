@group(0) @binding(0) var halo_map: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;
@group(0) @binding(2) var<uniform> grade: Grade;
@group(0) @binding(3) var gaze_map: texture_2d<f32>;

const GRID = vec2u(24u, 14u);
// Luminance moyenne au-delà de laquelle l'œil renonce à éclaircir ce qu'il voit.
const COMFORT = 0.2;

// Correction d'exposition, en puissances de deux : elle suit la moyenne de l'image, surtout au centre.
@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    var total = 0.0;
    var weight = 0.0;
    for (var i = 0u; i < GRID.x * GRID.y; i++) {
        let uv = (vec2f(vec2u(i % GRID.x, i / GRID.x)) + 0.5) / vec2f(GRID);
        let color = textureSampleLevel(halo_map, smooth_sampler, uv, 0.0).rgb;
        let share = 1.0 - 0.7 * length(uv - 0.5);
        // Moyenne des racines : ni un ciel noir ni une flamme ne décident seuls.
        total += sqrt(max(dot(color, vec3f(0.2126, 0.7152, 0.0722)) * grade.exposure, 0.0)) * share;
        weight += share;
    }
    let seen = 2.0 * log2(max(total / weight, 1.0e-4));
    let wanted = clamp(log2(COMFORT) - seen, grade.dimmest, 0.0);
    return vec4f(mix(textureLoad(gaze_map, vec2i(0), 0).r, wanted, grade.haste), 0.0, 0.0, 1.0);
}
