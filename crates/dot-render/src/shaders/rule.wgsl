// Évalue la règle d'une matière : par sa traduction si elle est prête, sinon avec l'interprète.
struct Site {
    position: vec3f,
    normal: vec3f,
    base: vec3f,
    // Tirage du point, courbure, tirage du point d'origine.
    chance: vec3f,
    spot: vec3f,
}

struct Painted {
    color: vec3f,
    // Hauteur, taille, densité.
    shape: vec3f,
    // Rugosité, métal, émission.
    light: vec3f,
    // Translucidité.
    last: vec3f,
}

fn nonzero(v: vec3f) -> vec3f {
    return select(v, select(vec3f(1.0e-6), vec3f(-1.0e-6), v < vec3f(0.0)), abs(v) < vec3f(1.0e-6));
}

fn modulo(a: vec3f, b: vec3f) -> vec3f {
    let d = nonzero(b);
    return clamp(a - d * floor(a / d), -abs(d), abs(d));
}

fn ease(a: vec3f, b: vec3f, x: vec3f) -> vec3f {
    let t = clamp((x - a) / nonzero(b - a), vec3f(0.0), vec3f(1.0));
    return t * t * (3.0 - 2.0 * t);
}

fn gaps(found: vec3f) -> vec3f {
    return vec3f(found.x, found.y - found.x, found.z);
}

fn tidy(value: f32, low: f32, high: f32) -> f32 {
    let finite = (bitcast<u32>(value) & 0x7f800000u) != 0x7f800000u;
    return select(max(low, 0.0), clamp(value, low, high), finite);
}

fn paint_rule(surface: Surface, site: Site) -> Painted {
    var painted: Painted;
    if !paint_known(surface.rule_index, site, &painted) {
        painted = interpret(site, surface.rule, surface.rule_size & 0xffffu);
    }
    let color = painted.color;
    let shape = painted.shape;
    let light = painted.light;
    return Painted(
        vec3f(tidy(color.x, 0.0, 1.0), tidy(color.y, 0.0, 1.0), tidy(color.z, 0.0, 1.0)),
        vec3f(
            tidy(shape.x, -surface.relief, surface.relief),
            tidy(shape.y, 0.05, 8.0),
            tidy(shape.z, 0.0, 1.0),
        ),
        vec3f(tidy(light.x, 0.0, 1.0), tidy(light.y, 0.0, 1.0), tidy(light.z, 0.0, 10000.0)),
        vec3f(tidy(painted.last.x, 0.0, 1.0)),
    );
}

fn rule_height(surface: Surface, site: Site) -> f32 {
    var painted: Painted;
    if !height_known(surface.rule_index, site, &painted) {
        let first = surface.rule + (surface.rule_size & 0xffffu);
        painted = interpret(site, first, surface.rule_size >> 16u);
    }
    return tidy(painted.shape.x, -surface.relief, surface.relief);
}
