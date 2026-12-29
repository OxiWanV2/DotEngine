use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::OnceLock;

use glam::{Vec2, Vec3};
use rayon::prelude::*;

/// Dimensions de la carte du ciel : azimut par hauteur, resserrée autour de l'horizon.
pub(crate) const WIDTH: usize = 256;
pub(crate) const HEIGHT: usize = 128;
/// Le niveau `n` montre le ciel tel que le reflète une surface de rugosité `n / 6`.
pub(crate) const LEVELS: usize = 7;

const GROUND: f32 = 6360.0;
const TOP: f32 = 6460.0;
/// Coefficients par kilomètre, d'après Hillaire (2020).
const RAYLEIGH: Vec3 = Vec3::new(5.802e-3, 13.558e-3, 33.1e-3);
const MIE_SCATTER: f32 = 3.996e-3;
const MIE_ABSORB: f32 = 0.444e-3;
const OZONE: Vec3 = Vec3::new(0.650e-3, 1.881e-3, 0.085e-3);
const MIE_FORWARD: f32 = 0.8;
/// Altitude de l'observateur en kilomètres.
const EYE: f32 = 0.2;

const DEPTH_STEPS: usize = 32;
const SKY_STEPS: usize = 28;
const TABLE: usize = 48;
const SPREAD: usize = 24;

struct Medium {
    rayleigh: Vec3,
    mie: f32,
    extinction: Vec3,
}

fn medium(height: f32, haze: f32) -> Medium {
    let rayleigh = RAYLEIGH * (-height / 8.0).exp();
    let mie_density = haze * (-height / 1.2).exp();
    let ozone = OZONE * (1.0 - (height - 25.0).abs() / 15.0).max(0.0);
    let mie = MIE_SCATTER * mie_density;
    Medium { rayleigh, mie, extinction: rayleigh + mie + MIE_ABSORB * mie_density + ozone }
}

/// Distance à la sphère de rayon donné, depuis un point situé à la distance `r` du centre.
fn reach_sphere(r: f32, mu: f32, radius: f32) -> Option<f32> {
    // Les rayons de la Terre et de l'atmosphère sont trop proches pour la simple précision.
    let (r, mu, radius) = (f64::from(r), f64::from(mu), f64::from(radius));
    let root = (r * r * (mu * mu - 1.0) + radius * radius).sqrt();
    let (near, far) = (-r * mu - root, -r * mu + root);
    let distance = if near > 0.0 { near } else { far };
    (distance > 0.0).then_some(distance as f32)
}

fn exp(v: Vec3) -> Vec3 {
    Vec3::new(v.x.exp(), v.y.exp(), v.z.exp())
}

/// Tables propres à une quantité de brume : lumière transmise et diffusions multiples.
struct Atmosphere {
    haze: f32,
    transmittance: Vec<Vec3>,
    multiple: Vec<Vec3>,
}

impl Atmosphere {
    fn new(haze: f32) -> Self {
        let mut atmosphere = Self { haze, transmittance: Vec::new(), multiple: Vec::new() };
        atmosphere.transmittance = (0..TABLE * TABLE)
            .into_par_iter()
            .map(|index| {
                let (height, mu) = table_spot(index, TABLE);
                atmosphere.optical_depth(height, mu)
            })
            .collect();
        atmosphere.multiple = (0..SPREAD * SPREAD)
            .into_par_iter()
            .map(|index| {
                let (height, mu) = table_spot(index, SPREAD);
                atmosphere.scatter_again(height, mu)
            })
            .collect();
        atmosphere
    }

    fn optical_depth(&self, height: f32, mu: f32) -> Vec3 {
        let r = GROUND + height.max(0.01);
        if mu < 0.0 && reach_sphere(r, mu, GROUND).is_some() {
            return Vec3::ZERO;
        }
        let length = reach_sphere(r, mu, TOP).unwrap_or(0.0);
        let step = length / DEPTH_STEPS as f32;
        let total: Vec3 = (0..DEPTH_STEPS)
            .map(|i| {
                let t = (i as f32 + 0.5) * step;
                let height = (r * r + t * t + 2.0 * r * mu * t).sqrt() - GROUND;
                medium(height, self.haze).extinction * step
            })
            .sum();
        exp(-total)
    }

    /// Lumière renvoyée par toutes les diffusions suivantes, supposées isotropes.
    fn scatter_again(&self, height: f32, sun_mu: f32) -> Vec3 {
        const DIRECTIONS: usize = 64;
        let r = GROUND + height.max(0.01);
        let sun = Vec3::new((1.0 - sun_mu * sun_mu).max(0.0).sqrt(), sun_mu, 0.0);
        let mut light = Vec3::ZERO;
        let mut again = Vec3::ZERO;
        for index in 0..DIRECTIONS {
            let y = 1.0 - (index as f32 + 0.5) * 2.0 / DIRECTIONS as f32;
            let turn = index as f32 * 2.399_963;
            let flat = (1.0 - y * y).sqrt();
            let direction = Vec3::new(turn.cos() * flat, y, turn.sin() * flat);
            let hit = reach_sphere(r, direction.y, GROUND).filter(|_| direction.y < 0.0);
            let length = hit.or_else(|| reach_sphere(r, direction.y, TOP)).unwrap_or(0.0);
            const STEPS: usize = 20;
            let step = length / STEPS as f32;
            let mut through = Vec3::ONE;
            for i in 0..STEPS {
                let place = Vec3::Y * r + direction * (i as f32 + 0.5) * step;
                let radius = place.length();
                let here = medium(radius - GROUND, self.haze);
                let scattered = here.rayleigh + here.mie;
                let kept = exp(-here.extinction * step);
                let weight = through * scattered * (Vec3::ONE - kept) / here.extinction;
                let sun_mu = place.dot(sun) / radius;
                light += weight * self.sunlight(radius - GROUND, sun_mu) / (4.0 * PI);
                again += weight;
                through *= kept;
            }
            if hit.is_some() {
                let place = Vec3::Y * r + direction * length;
                let sun_mu = place.normalize().dot(sun).max(0.0);
                light += through * self.sunlight(0.0, sun_mu) * sun_mu * 0.3 / PI;
            }
        }
        let count = DIRECTIONS as f32;
        light / count / (Vec3::ONE - again / count)
    }

    fn sunlight(&self, height: f32, mu: f32) -> Vec3 {
        lookup(&self.transmittance, TABLE, height, mu)
    }

    /// Luminance reçue d'une direction, pour un éclairement solaire unitaire.
    fn radiance(&self, direction: Vec3, sun: Vec3, ground: Vec3) -> Vec3 {
        let r = GROUND + EYE;
        let hit = reach_sphere(r, direction.y, GROUND).filter(|_| direction.y < 0.0);
        let length = hit.or_else(|| reach_sphere(r, direction.y, TOP)).unwrap_or(0.0);
        let cosine = direction.dot(sun);
        let rayleigh_phase = 3.0 / (16.0 * PI) * (1.0 + cosine * cosine);
        let g = MIE_FORWARD;
        let mie_phase = 3.0 / (8.0 * PI) * (1.0 - g * g) * (1.0 + cosine * cosine)
            / ((2.0 + g * g) * (1.0 + g * g - 2.0 * g * cosine).powf(1.5));

        let mut light = Vec3::ZERO;
        let mut through = Vec3::ONE;
        let mut before = 0.0;
        for i in 0..SKY_STEPS {
            // Des pas serrés près de l'observateur, où l'air est le plus dense.
            let share = (i + 1) as f32 / SKY_STEPS as f32;
            let after = share * share * length;
            let step = after - before;
            let place = Vec3::Y * r + direction * (before + step * 0.5);
            before = after;
            let radius = place.length();
            let height = radius - GROUND;
            let here = medium(height, self.haze);
            let mu = place.dot(sun) / radius;
            let direct = here.rayleigh * rayleigh_phase + here.mie * mie_phase;
            let scattered = direct * self.sunlight(height, mu)
                + (here.rayleigh + here.mie) * lookup(&self.multiple, SPREAD, height, mu);
            let kept = exp(-here.extinction * step);
            light += through * scattered * (Vec3::ONE - kept) / here.extinction;
            through *= kept;
        }
        if hit.is_some() {
            let up = (Vec3::Y * r + direction * length).normalize();
            let mu = up.dot(sun);
            let around = lookup(&self.multiple, SPREAD, 0.0, mu) * PI;
            light += through * ground / PI * (self.sunlight(0.0, mu) * mu.max(0.0) + around);
        }
        light
    }
}

fn table_spot(index: usize, side: usize) -> (f32, f32) {
    let (x, y) = ((index % side) as f32, (index / side) as f32);
    let last = (side - 1) as f32;
    let height = (y / last).powi(2) * (TOP - GROUND - 0.01);
    let mu = x / last * 2.0 - 1.0;
    // La lumière change vite près de l'horizon : on y resserre la table.
    (height, mu * mu.abs())
}

fn lookup(table: &[Vec3], side: usize, height: f32, mu: f32) -> Vec3 {
    let last = (side - 1) as f32;
    let y = (height.max(0.0) / (TOP - GROUND - 0.01)).sqrt().min(1.0) * last;
    let x = (mu.abs().sqrt().copysign(mu) * 0.5 + 0.5).clamp(0.0, 1.0) * last;
    let (x0, y0) = (x.min(last - 1.0) as usize, y.min(last - 1.0) as usize);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let at = |x: usize, y: usize| table[y * side + x];
    at(x0, y0).lerp(at(x0 + 1, y0), fx).lerp(at(x0, y0 + 1).lerp(at(x0 + 1, y0 + 1), fx), fy)
}

/// Aspect du ciel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sky {
    /// Fond uni, rendu exactement dans la couleur demandée.
    Plain { color: Vec3 },
    /// Dégradé libre, pour un univers stylisé.
    Gradient { top: Vec3, horizon: Vec3, bottom: Vec3 },
    /// Atmosphère terrestre, qui suit la hauteur du soleil.
    Atmosphere { haze: f32, ground: Vec3 },
}

/// Ciel échantillonné dans toutes les directions, avec son éclairage diffus.
#[derive(Debug)]
pub(crate) struct SkyMap {
    pub levels: Vec<Vec<Vec3>>,
    /// Éclairement en harmoniques sphériques d'ordre deux, déjà convolué par le cosinus.
    pub harmonics: [Vec3; 9],
}

/// Astre qui éclaire l'atmosphère.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Glow {
    pub direction: Vec3,
    pub weight: Vec3,
}

/// Part de la lumière d'un astre qui atteint le sol.
pub(crate) fn sunlight(sky: &Sky, direction: Vec3) -> Vec3 {
    match sky {
        Sky::Atmosphere { haze, .. } => atmosphere(*haze).sunlight(EYE, direction.y),
        _ => Vec3::ONE,
    }
}

pub(crate) fn direction_of(uv: Vec2) -> Vec3 {
    let (sin, cos) = (uv.x * TAU).sin_cos();
    let v = 1.0 - uv.y * 2.0;
    let height = v * v.abs() * FRAC_PI_2;
    Vec3::new(cos * height.cos(), height.sin(), sin * height.cos())
}

fn each_direction(color: impl Fn(Vec3) -> Vec3 + Sync) -> Vec<Vec3> {
    let at = |index: usize| {
        let x = (index % WIDTH) as f32 + 0.5;
        let y = (index / WIDTH) as f32 + 0.5;
        color(direction_of(Vec2::new(x / WIDTH as f32, y / HEIGHT as f32)))
    };
    (0..WIDTH * HEIGHT).into_par_iter().map(at).collect()
}

/// Ciel d'un seul astre, symétrique de part et d'autre de lui : on n'en calcule qu'une moitié, sur
/// quelques azimuts resserrés autour de l'astre.
struct Half {
    texels: Vec<Vec3>,
    /// Azimuts calculés qui encadrent chaque colonne de la carte.
    columns: Vec<(usize, f32)>,
}

impl Half {
    const TURNS: usize = 56;

    fn new(air: &Atmosphere, glow: &Glow, ground: Vec3) -> Self {
        let last = (Self::TURNS - 1) as f32;
        let heading = glow.direction.z.atan2(glow.direction.x);
        let texels = (0..Self::TURNS * HEIGHT)
            .into_par_iter()
            .map(|index| {
                let turn = heading + PI * ((index % Self::TURNS) as f32 / last).powi(2);
                let v = ((index / Self::TURNS) as f32 + 0.5) / HEIGHT as f32;
                let direction = direction_of(Vec2::new(turn / TAU, v));
                // Un éclairement de π donne une luminance de un sur une surface blanche.
                air.radiance(direction, glow.direction, ground) * glow.weight * PI
            })
            .collect();
        let columns = (0..WIDTH)
            .map(|column| {
                let turn = (column as f32 + 0.5) / WIDTH as f32 * TAU - heading;
                let apart = (turn + PI).rem_euclid(TAU) - PI;
                let place = (apart.abs() / PI).sqrt() * last;
                let first = place.min(last - 1.0) as usize;
                (first, place - first as f32)
            })
            .collect();
        Self { texels, columns }
    }

    fn at(&self, row: usize, column: usize) -> Vec3 {
        let (first, share) = self.columns[column];
        let start = row * Self::TURNS + first;
        self.texels[start].lerp(self.texels[start + 1], share)
    }
}

impl SkyMap {
    /// Lumière que le ciel seul envoie sur une surface tournée vers le haut.
    pub fn light_on_ground(&self) -> Vec3 {
        self.harmonics.iter().zip(basis(Vec3::Y)).map(|(sum, weight)| *sum * weight).sum()
    }

    pub fn new(sky: &Sky, glows: &[Glow]) -> Self {
        let texels = match sky {
            Sky::Plain { color } => vec![*color; WIDTH * HEIGHT],
            Sky::Gradient { top, horizon, bottom } => each_direction(|direction| {
                let height = direction.y;
                let edge = if height > 0.0 { *top } else { *bottom };
                horizon.lerp(edge, height.abs().sqrt())
            }),
            Sky::Atmosphere { haze, ground } => {
                let air = atmosphere(*haze);
                // Un astre trop bas n'éclaire même plus le haut de l'atmosphère.
                let is_useful =
                    |glow: &&Glow| glow.direction.y > -0.35 && glow.weight.max_element() > 0.0;
                let halves: Vec<Half> = glows
                    .iter()
                    .filter(is_useful)
                    .map(|glow| Half::new(&air, glow, *ground))
                    .collect();
                (0..WIDTH * HEIGHT)
                    .map(|index| {
                        let (row, column) = (index / WIDTH, index % WIDTH);
                        halves.iter().map(|half| half.at(row, column)).sum()
                    })
                    .collect()
            }
        };
        let harmonics = project(&texels);
        let mut levels = vec![texels];
        levels.extend((1..LEVELS).map(|level| blur(&levels[0], level)).collect::<Vec<_>>());
        Self { levels, harmonics }
    }
}

fn sample(texels: &[Vec3], direction: Vec3) -> Vec3 {
    let height = direction.y.clamp(-1.0, 1.0).asin() / FRAC_PI_2;
    let v = (1.0 - height.abs().sqrt().copysign(height)) * 0.5;
    let x = (direction.z.atan2(direction.x) / TAU).rem_euclid(1.0) * WIDTH as f32 - 0.5;
    let y = (v * HEIGHT as f32 - 0.5).clamp(0.0, HEIGHT as f32 - 1.0);
    let (left, top) = (x.floor(), y.floor());
    let at = |dx: usize, dy: usize| {
        let column = (left as isize + dx as isize).rem_euclid(WIDTH as isize) as usize;
        texels[(top as usize + dy).min(HEIGHT - 1) * WIDTH + column]
    };
    let across = x - left;
    at(0, 0).lerp(at(1, 0), across).lerp(at(0, 1).lerp(at(1, 1), across), y - top)
}

/// Moyenne du ciel dans le lobe de réflexion GGX de chaque direction.
fn blur(texels: &[Vec3], level: usize) -> Vec<Vec3> {
    // Un reflet net se contente de peu d'échantillons, et c'est lui qui remplit la plus grande image.
    let samples = [24, 48, 96][(level - 1).min(2)];
    let roughness = level as f32 / (LEVELS - 1) as f32;
    let spread = roughness.powi(4);
    let lobe: Vec<(Vec3, f32)> = (0..samples)
        .filter_map(|index| {
            let share = (index as f32 + 0.5) / samples as f32;
            let cos = ((1.0 - share) / (1.0 + (spread - 1.0) * share)).sqrt();
            let sin = (1.0 - cos * cos).max(0.0).sqrt();
            let turn = index as f32 * 2.399_963;
            let half = Vec3::new(turn.cos() * sin, turn.sin() * sin, cos);
            let light = 2.0 * cos * half - Vec3::Z;
            (light.z > 0.0).then_some((light, light.z))
        })
        .collect();
    let total: f32 = lobe.iter().map(|(_, weight)| weight).sum();
    let (width, height) = (WIDTH >> level, HEIGHT >> level);
    (0..width * height)
        .into_par_iter()
        .map(|index| {
            let (x, y) = ((index % width) as f32 + 0.5, (index / width) as f32 + 0.5);
            let axis = direction_of(Vec2::new(x / width as f32, y / height as f32));
            let (across, along) = axis.any_orthonormal_pair();
            let light = |(d, weight): &(Vec3, f32)| {
                sample(texels, across * d.x + along * d.y + axis * d.z) * *weight
            };
            lobe.iter().map(light).sum::<Vec3>() / total
        })
        .collect()
}

/// Les tables ne dépendent que de la brume : on garde les dernières calculées.
fn atmosphere(haze: f32) -> std::sync::Arc<Atmosphere> {
    let haze = haze.clamp(0.0, 20.0);
    use std::sync::{Arc, Mutex, PoisonError};
    static CACHE: OnceLock<Mutex<Option<Arc<Atmosphere>>>> = OnceLock::new();
    let mut cached =
        CACHE.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner);
    match &*cached {
        Some(atmosphere) if atmosphere.haze == haze => atmosphere.clone(),
        _ => cached.insert(Arc::new(Atmosphere::new(haze))).clone(),
    }
}

fn basis(d: Vec3) -> [f32; 9] {
    [
        0.282_095,
        0.488_603 * d.y,
        0.488_603 * d.z,
        0.488_603 * d.x,
        1.092_548 * d.x * d.y,
        1.092_548 * d.y * d.z,
        0.315_392 * (3.0 * d.z * d.z - 1.0),
        1.092_548 * d.x * d.z,
        0.546_274 * (d.x * d.x - d.y * d.y),
    ]
}

fn project(texels: &[Vec3]) -> [Vec3; 9] {
    // Convolution par le cosinus, divisée par π : une surface blanche sous un ciel uniforme
    // de luminance un renvoie exactement un.
    const COSINE: [f32; 9] = [1.0, 2.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 0.25, 0.25, 0.25, 0.25, 0.25];
    let mut total = [Vec3::ZERO; 9];
    for (row, line) in texels.chunks(WIDTH).enumerate() {
        let edge = |y: usize| direction_of(Vec2::new(0.0, y as f32 / HEIGHT as f32)).y;
        let solid = (edge(row) - edge(row + 1)) * TAU / WIDTH as f32;
        for (column, color) in line.iter().enumerate() {
            let uv =
                Vec2::new((column as f32 + 0.5) / WIDTH as f32, (row as f32 + 0.5) / HEIGHT as f32);
            for (sum, weight) in total.iter_mut().zip(basis(direction_of(uv))) {
                *sum += *color * weight * solid;
            }
        }
    }
    std::array::from_fn(|index| total[index] * COSINE[index])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn under(sky: &Sky, sun: Vec3) -> SkyMap {
        SkyMap::new(sky, &[Glow { direction: sun, weight: Vec3::ONE }])
    }

    fn irradiance(map: &SkyMap, normal: Vec3) -> Vec3 {
        map.harmonics.iter().zip(basis(normal)).map(|(sum, weight)| *sum * weight).sum()
    }

    #[test]
    fn un_ciel_uniforme_eclaire_uniformement() {
        let map = under(&Sky::Plain { color: Vec3::ONE }, Vec3::Y);
        for normal in [Vec3::X, Vec3::Y, Vec3::NEG_Y, Vec3::new(0.6, 0.0, 0.8)] {
            assert!(irradiance(&map, normal).distance(Vec3::ONE) < 0.02, "{normal}");
        }
    }

    #[test]
    fn le_ciel_est_bleu_a_midi_et_rouge_au_couchant() {
        let sky = Sky::Atmosphere { haze: 1.0, ground: Vec3::splat(0.3) };
        let at = |map: &SkyMap, direction: Vec3| sample(&map.levels[0], direction);
        let high = Vec3::new(0.3, 0.9, 0.1).normalize();
        let noon = under(&sky, high);
        let zenith = at(&noon, Vec3::new(-0.3, 0.9, 0.0).normalize());
        assert!(zenith.z > zenith.x * 2.0, "{zenith}");
        assert!((0.03..0.6).contains(&zenith.z), "{zenith}");
        assert!(sunlight(&sky, high).min_element() > 0.6);

        let west = Vec3::new(1.0, 0.03, 0.0).normalize();
        let dusk = under(&sky, west);
        let glow = at(&dusk, Vec3::new(1.0, 0.06, 0.05).normalize());
        assert!(glow.x > glow.z * 1.5, "{glow}");
        let red = sunlight(&sky, west);
        assert!(red.x > red.z * 4.0, "{red}");

        let night = under(&sky, Vec3::new(0.5, -0.5, 0.0).normalize());
        assert!(irradiance(&night, Vec3::Y).max_element() < 1.0e-3);
        for texel in noon.levels.iter().chain(&night.levels).flatten() {
            assert!(texel.is_finite() && texel.min_element() >= 0.0);
        }
    }

    #[test]
    fn une_surface_rugueuse_reflete_un_horizon_flou() {
        let sky = Sky::Gradient { top: Vec3::ONE, horizon: Vec3::ONE, bottom: Vec3::ZERO };
        let map = under(&sky, Vec3::Y);
        let step = |level: usize| {
            let width = WIDTH >> level;
            let column = |row: usize| map.levels[level][row * width].x;
            let rows = HEIGHT >> level;
            column(rows / 2 - 1) - column(rows - 1)
        };
        assert!(step(0) > 0.9);
        assert!((0.3..0.99).contains(&step(4)), "{}", step(4));
        assert!(step(6) < step(4));
    }
}
