struct View {
    clip: mat4x4f,
    steady: mat4x4f,
    past: mat4x4f,
    right: vec4f,
    up: vec4f,
    // La distance le long de la vue est dot(forward, vec4(p, 1)).
    forward: vec4f,
    size: vec2f,
    focal: f32,
    near: f32,
    spacing: f32,
    time: f32,
    past_time: f32,
    frame: u32,
    eye: vec3f,
    flags: u32,
    shift: vec3f,
    reach: f32,
    jitter: vec2f,
    past_jitter: vec2f,
}

struct Node {
    low: vec3f,
    size: f32,
    first: u32,
    spacing: f32,
    lod_step: f32,
    finest: f32,
}

struct Instance {
    now: mat3x4f,
    past: mat3x4f,
    scale: f32,
    tint: u32,
    seed: u32,
    surfaces: u32,
}

struct Draw {
    node: u32,
    instance: u32,
    count: u32,
    flags: u32,
}

struct Batch {
    draw: u32,
    first: u32,
}

struct Surface {
    // Rugosité, métal, émission, translucidité.
    light: vec4f,
    strength: f32,
    alpha: f32,
    size: f32,
    flags: u32,
}

struct Loose {
    position: vec3f,
    radius: f32,
    velocity: vec3f,
    color: u32,
    normal: u32,
    surface: u32,
    seed: u32,
    unused: u32,
}

const VIEW_FLAT = 1u;
const VIEW_STOCHASTIC = 2u;
const DRAW_ROOT = 1u;

const LAYER_MASK = 255u;
const FACES_CAMERA = 1u << 16u;
const SWAYS = 1u << 17u;
const WAVES = 1u << 18u;
const LIT = 1u << 19u;
const SOLID = 1u << 20u;
const CUBE = 1u << 21u;
const SOFT = 1u << 22u;
const ROUND = 1u << 23u;

const LOOSE = 0x80000000u;
const BATCH_DOTS = 128u;
const NO_NORMAL = 0xffffu;

fn hash(value: u32) -> u32 {
    let state = value * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn unit(value: u32) -> f32 {
    return f32(value >> 8u) / 16777216.0;
}

fn unpack_normal(packed: u32) -> vec3f {
    var p = vec2f(f32(packed & 255u), f32(packed >> 8u & 255u)) / 127.0 - 1.0;
    let z = 1.0 - abs(p.x) - abs(p.y);
    let fold = max(-z, 0.0);
    p += select(vec2f(fold), vec2f(-fold), p >= vec2f(0.0));
    return normalize(vec3f(p, z));
}

fn from_srgb(color: vec3f) -> vec3f {
    let low = color / 12.92;
    let high = pow((color + 0.055) / 1.055, vec3f(2.4));
    return select(high, low, color <= vec3f(0.04045));
}

fn to_srgb(color: vec3f) -> vec3f {
    let low = color * 12.92;
    let high = 1.055 * pow(max(color, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055;
    return select(high, low, color <= vec3f(0.0031308));
}
