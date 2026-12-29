// Vent et houle. Tout se répète au bout de 1024 unités et d'une heure : les phases restent petites
// et précises, où que soit la caméra.
const CYCLE = 6.2831853 / 1024.0;
const TICK = 6.2831853 / 3600.0;
const GRAVITY = 9.81;
// Vagues, de la plus longue à la plus courte. Les premières soulèvent les points, toutes penchent
// la surface.
const SWELLS = 6u;
const RIPPLES = 14u;

// Vecteur d'onde le plus proche qui se répète exactement.
fn whole(wave: vec2f) -> vec2f {
    return round(wave / CYCLE) * CYCLE;
}

// Déplacement, au temps donné, d'un point que son vent pousse d'une unité.
fn sway(place: vec3f, time: f32) -> vec3f {
    let force = length(view.wind);
    if force <= 0.0 {
        return vec3f(0.0);
    }
    let along = view.wind / force;
    let around = dot(place.xz, whole(vec2f(-along.y, along.x) * 0.27)) + time * 229.0 * TICK;
    let front = dot(place.xz, whole(along * 0.17)) - time * 916.0 * TICK;
    let gust = 0.5 + 0.5 * sin(front + 1.2 * sin(around));
    let quick = vec3f(
        sin(dot(place, vec3f(613.0, 211.0, 407.0) * CYCLE) + time * 3495.0 * TICK),
        sin(dot(place, vec3f(-359.0, 487.0, 541.0) * CYCLE) + time * 2693.0 * TICK),
        sin(dot(place, vec3f(431.0, -313.0, 673.0) * CYCLE) + time * 3109.0 * TICK),
    );
    let lean = force * (0.35 + 0.9 * gust);
    let push = vec3f(along.x, -0.35 * min(lean, 1.5), along.y) * lean;
    return push + quick * vec3f(0.3, 0.12, 0.3) * view.agitation * force * (0.4 + 0.6 * gust);
}

struct Ripple {
    wave: vec2f,
    pace: f32,
    // Part de la hauteur totale.
    height: f32,
}

fn ripple(index: u32) -> Ripple {
    let step = f32(index);
    let wavelength = 19.0 * exp2(-0.62 * step);
    let heading = atan2(view.wind.y, view.wind.x) + 1.1 * sin(step * 2.4) + 0.35 * sin(step * 5.1);
    let wave = whole(vec2f(cos(heading), sin(heading)) * 6.2831853 / wavelength);
    let pace = round(sqrt(GRAVITY * length(wave)) / TICK) * TICK;
    return Ripple(wave, pace, 0.36 * exp2(-0.66 * step));
}

// Hauteur de la surface de l'eau, pour des vagues d'amplitude un.
fn swell(place: vec2f, time: f32) -> f32 {
    var height = 0.0;
    for (var i = 0u; i < SWELLS; i++) {
        let one = ripple(i);
        height += one.height * sin(dot(place, one.wave) - one.pace * time);
    }
    return height;
}

// Pente de l'eau, puis dispersion des pentes trop fines pour des pixels de la taille donnée.
fn water_slope(place: vec2f, time: f32, pixel: f32, strength: f32) -> vec3f {
    var slope = vec2f(0.0);
    var lost = 0.0;
    // Des vagues parfaitement droites dessineraient une trame : leurs fronts ondulent un peu.
    let bend = vec2f(
        sin(dot(place, vec2f(3.0, 11.0) * CYCLE)) + sin(dot(place, vec2f(-23.0, 17.0) * CYCLE) + 1.7),
        sin(dot(place, vec2f(13.0, -5.0) * CYCLE) + 0.6) + sin(dot(place, vec2f(19.0, 29.0) * CYCLE)),
    );
    for (var i = 0u; i < RIPPLES; i++) {
        let one = ripple(i);
        let steep = one.height * strength * length(one.wave);
        let clear = 1.0 - smoothstep(0.7, 2.6, pixel * length(one.wave));
        // Chaque vague va par groupes : elle s'éteint ici quand elle se lève ailleurs.
        let group = whole(vec2f(-one.wave.y, one.wave.x) * 0.13 + one.wave * 0.09);
        let crowd = 1.0 + 0.85 * sin(dot(place, group) + f32(i) * 2.1);
        slope += normalize(one.wave) * steep * clear * crowd * cos(dot(place + bend, one.wave) - one.pace * time);
        lost += 0.5 * steep * steep * (1.0 - clear * clear);
    }
    return vec3f(slope, lost);
}
