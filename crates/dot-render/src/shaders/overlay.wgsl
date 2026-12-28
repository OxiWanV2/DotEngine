struct Overlay {
    size: vec2f,
    encode: u32,
    unused: u32,
}

struct Mark {
    centre: vec2f,
    half_size: vec2f,
    color: u32,
    shape: u32,
}

struct Painted {
    @builtin(position) clip: vec4f,
    @location(0) spot: vec2f,
    @location(1) @interpolate(flat) index: u32,
}

@group(0) @binding(0) var<uniform> overlay: Overlay;
@group(0) @binding(1) var<storage, read> marks: array<Mark>;
@group(0) @binding(2) var shape_fields: texture_2d_array<f32>;
@group(0) @binding(3) var field_sampler: sampler;

const SHAPE_ROUND = 0u;
const SHAPE_SQUARE = 1u;
const SHAPE_SOFT = 8u;
const SHAPE_CUBE = 9u;

@vertex
fn corner(@builtin(vertex_index) index: u32, @builtin(instance_index) instance: u32) -> Painted {
    let mark = marks[instance];
    let side = vec2f(vec2u(index & 1u, index >> 1u)) * 2.0 - 1.0;
    // Un pixel de marge laisse la place au bord adouci.
    let reach = mark.half_size + 1.0;
    let pixel = mark.centre + side * reach;
    let clip = pixel / overlay.size * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    return Painted(vec4f(clip, 0.0, 1.0), side * reach / mark.half_size, instance);
}

fn covered(spot: vec2f, mark: Mark) -> f32 {
    if mark.shape == SHAPE_SOFT {
        return max(exp(-3.0 * dot(spot, spot)) - 0.05, 0.0) / 0.95;
    }
    if mark.shape == SHAPE_SQUARE || mark.shape == SHAPE_CUBE {
        let inside = clamp((1.0 - abs(spot)) * mark.half_size + 0.5, vec2f(0.0), vec2f(1.0));
        return inside.x * inside.y;
    }
    var edge = 1.0 - length(spot);
    if mark.shape != SHAPE_ROUND {
        let uv = spot * vec2f(0.5, 0.5) + 0.5;
        edge = textureSampleLevel(shape_fields, field_sampler, uv, mark.shape, 0.0).r - 128.0 / 255.0;
    }
    return clamp(edge * min(mark.half_size.x, mark.half_size.y) + 0.5, 0.0, 1.0);
}

@fragment
fn paint(in: Painted) -> @location(0) vec4f {
    let mark = marks[in.index];
    let color = unpack4x8unorm(mark.color);
    let shade = select(from_srgb(color.rgb), color.rgb, overlay.encode != 0u);
    return vec4f(shade, color.a * covered(in.spot, mark));
}
