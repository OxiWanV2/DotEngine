@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    // Le pixel de destination couvre quatre pixels de la source.
    let uv = position.xy * 2.0 * step.texel;
    let corners = array(tap(uv, vec2f(-1.0, -1.0)), tap(uv, vec2f(1.0, -1.0)), tap(uv, vec2f(-1.0, 1.0)), tap(uv, vec2f(1.0, 1.0)));
    let centre = tap(uv, vec2f(0.0));
    if step.tame != 0u {
        var total = tamed(centre) * 2.0;
        for (var i = 0; i < 4; i++) {
            total += tamed(corners[i]);
        }
        return vec4f(total.rgb / total.a, 1.0);
    }
    let edges = tap(uv, vec2f(-2.0, 0.0)) + tap(uv, vec2f(2.0, 0.0)) + tap(uv, vec2f(0.0, -2.0)) + tap(uv, vec2f(0.0, 2.0));
    let inner = corners[0] + corners[1] + corners[2] + corners[3];
    return vec4f(centre * 0.2 + inner * 0.15 + edges * 0.05, 1.0);
}
