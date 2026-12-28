struct Step {
    texel: vec2f,
    // Écarte les pixels isolés trop brillants, à la première réduction seulement.
    tame: u32,
    unused: u32,
}

@group(0) @binding(0) var finer: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;
@group(0) @binding(2) var<uniform> step: Step;

fn tap(uv: vec2f, offset: vec2f) -> vec3f {
    return textureSampleLevel(finer, smooth_sampler, uv + offset * step.texel, 0.0).rgb;
}

fn tamed(color: vec3f) -> vec4f {
    let weight = 1.0 / (1.0 + max(color.r, max(color.g, color.b)));
    return vec4f(color * weight, weight);
}
