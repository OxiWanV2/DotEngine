struct Cascade {
    clip: mat4x4f,
    // Taille d'un texel et profondeur couverte, dans l'unité du monde.
    texel: f32,
    reach: f32,
    unused: vec2f,
}

struct Ambiance {
    // Astre qui éclaire, soleil ou lune, puis cosinus de son rayon apparent.
    sun: vec4f,
    // Couleur au niveau du sol, puis tangente du rayon apparent.
    sun_color: vec4f,
    harmonics: array<vec4f, 9>,
    // Densité, décroissance avec la hauteur, hauteur de la caméra, éclat autour du soleil.
    fog: vec4f,
    background: vec4f,
    cascades: array<Cascade, 4>,
    lamps: u32,
    flags: u32,
    sky_gain: f32,
    radius: f32,
    // Soleil et lune tels qu'on les voit dans le ciel.
    day: vec4f,
    day_color: vec4f,
    moon: vec4f,
    // Luminance du disque, puis éclat des étoiles.
    moon_color: vec4f,
    fog_tint: vec4f,
    // Coin de la boîte et cases par unité, zéro sans boîte, puis nombre de cases.
    openness: vec4f,
    openness_size: vec4f,
}

const PLAIN_SKY = 1u;
const SUN_SHADOWS = 2u;

@group(0) @binding(6) var<uniform> ambiance: Ambiance;

const PI = 3.14159265;

fn frame_noise(pixel: vec2f) -> f32 {
    let frame = f32(view.frame % 64u * (view.flags >> 1u & 1u));
    return fract(52.9829189 * fract(dot(pixel + 5.588238 * frame, vec2f(0.06711056, 0.00583715))));
}
