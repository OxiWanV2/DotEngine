use std::ops::{Index, IndexMut};

use dot_core::rng::Rng;
use dot_render::{FreeDot, Look};
use glam::{DVec3, Quat, Vec3};
use rayon::prelude::*;

/// Façon dont naissent et vivent des particules.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub look: Look,
    /// Durée de vie en secondes, tirée entre deux bornes.
    pub life: [f32; 2],
    pub speed: [f32; 2],
    /// Direction moyenne du jet, et son ouverture en degrés : 180 pour partir de tous les côtés.
    pub axis: Vec3,
    pub spread: f32,
    /// Rayon de la boule où naissent les particules.
    pub area: f32,
    /// Diamètres successifs, répartis sur la durée de vie.
    pub sizes: Vec<f32>,
    /// Couleurs successives, réparties sur la durée de vie.
    pub colors: Vec<[u8; 3]>,
    /// Accélération constante : pesanteur, poussée d'une fumée.
    pub pull: Vec3,
    /// Freinage de l'air, en part de vitesse perdue par seconde.
    pub drag: f32,
}

impl Default for Effect {
    fn default() -> Self {
        Self {
            look: Look::default(),
            life: [0.4, 0.8],
            speed: [1.0, 3.0],
            axis: Vec3::Y,
            spread: 180.0,
            area: 0.0,
            sizes: vec![0.08, 0.0],
            colors: vec![[255; 3]],
            pull: Vec3::new(0.0, -9.81, 0.0),
            drag: 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EffectId(u32);

#[derive(Clone, Copy, Debug)]
struct Particle {
    position: DVec3,
    velocity: Vec3,
    age: f32,
    life: f32,
    /// Taille propre, autour de celle de l'effet.
    scale: f32,
    effect: u32,
}

/// Particules, dessinées comme des points libres de la scène.
#[derive(Debug)]
pub struct Particles {
    /// Particules présentes au plus : les naissances en trop sont ignorées.
    pub limit: usize,
    effects: Vec<Effect>,
    alive: Vec<Particle>,
    rng: Rng,
}

impl Default for Particles {
    fn default() -> Self {
        Self { limit: 200_000, effects: Vec::new(), alive: Vec::new(), rng: Rng::new(7) }
    }
}

impl Particles {
    pub fn add(&mut self, effect: Effect) -> EffectId {
        self.effects.push(effect);
        EffectId(self.effects.len() as u32 - 1)
    }

    /// Fait naître des particules d'un seul coup.
    pub fn burst(&mut self, effect: EffectId, position: DVec3, count: u32) {
        self.burst_along(effect, position, Quat::IDENTITY, Vec3::ZERO, count);
    }

    /// Comme `burst`, en tournant le jet et en lui ajoutant la vitesse de ce qui l'émet.
    pub fn burst_along(
        &mut self,
        effect: EffectId,
        position: DVec3,
        rotation: Quat,
        velocity: Vec3,
        count: u32,
    ) {
        let Some(kind) = self.effects.get(effect.0 as usize) else {
            return;
        };
        let axis = rotation * kind.axis.try_normalize().unwrap_or(Vec3::Y);
        let room = self.limit.saturating_sub(self.alive.len());
        let rng = &mut self.rng;
        let closed = kind.spread.clamp(0.0, 180.0).to_radians().cos();
        self.alive.extend((0..count as usize).take(room).map(|_| {
            let direction = cone(rng, axis, closed);
            let spot = rng.direction() * kind.area * rng.unit().cbrt();
            Particle {
                position: position + spot.as_dvec3(),
                velocity: velocity + direction * rng.range(kind.speed[0], kind.speed[1]),
                age: 0.0,
                life: rng.range(kind.life[0], kind.life[1]).max(1.0e-3),
                scale: rng.range(0.7, 1.3),
                effect: effect.0,
            }
        }));
    }

    /// Fait naître des particules en continu, à appeler à chaque pas ou à chaque image avec la
    /// durée écoulée.
    pub fn stream(&mut self, effect: EffectId, position: DVec3, rate: f32, delta: f32) {
        let count = rate * delta + self.rng.unit();
        self.burst(effect, position, count as u32);
    }

    pub fn len(&self) -> usize {
        self.alive.len()
    }

    pub fn is_empty(&self) -> bool {
        self.alive.is_empty()
    }

    pub fn clear(&mut self) {
        self.alive.clear();
    }

    pub(crate) fn advance(&mut self, delta: f32) {
        let effects = &self.effects;
        self.alive.par_iter_mut().with_min_len(4096).for_each(|particle| {
            let effect = &effects[particle.effect as usize];
            let start = particle.velocity;
            particle.velocity += effect.pull * delta;
            particle.velocity *= (-effect.drag * delta).exp();
            particle.position += ((start + particle.velocity) * 0.5 * delta).as_dvec3();
            particle.age += delta;
        });
        self.alive.retain(|particle| particle.age < particle.life);
    }

    pub(crate) fn gather(&self, dots: &mut Vec<FreeDot>) {
        dots.extend(self.alive.iter().filter_map(|particle| {
            let effect = &self.effects[particle.effect as usize];
            let t = (particle.age / particle.life).clamp(0.0, 1.0);
            let size = along(&effect.sizes, t, |a, b, t| a + (b - a) * t)? * particle.scale;
            let color = along(&effect.colors, t, |a, b, t| {
                std::array::from_fn(|i| {
                    let (a, b) = (f32::from(a[i]), f32::from(b[i]));
                    (a + (b - a) * t).round() as u8
                })
            })?;
            (size > 0.0).then_some(FreeDot {
                position: particle.position,
                velocity: particle.velocity,
                size,
                color,
                normal: None,
                look: effect.look,
            })
        }));
    }
}

impl Index<EffectId> for Particles {
    type Output = Effect;

    fn index(&self, id: EffectId) -> &Effect {
        &self.effects[id.0 as usize]
    }
}

impl IndexMut<EffectId> for Particles {
    fn index_mut(&mut self, id: EffectId) -> &mut Effect {
        &mut self.effects[id.0 as usize]
    }
}

/// Direction tirée uniformément dans un cône, `closed` étant le cosinus de son demi-angle.
fn cone(rng: &mut Rng, axis: Vec3, closed: f32) -> Vec3 {
    let along = rng.range(closed, 1.0);
    let (sin, cos) = rng.range(0.0, std::f32::consts::TAU).sin_cos();
    let aside = (1.0 - along * along).max(0.0).sqrt();
    let (right, up) = axis.any_orthonormal_pair();
    axis * along + (right * cos + up * sin) * aside
}

/// Valeur à l'avancement `t` d'une suite de valeurs régulièrement espacées.
fn along<T: Copy>(values: &[T], t: f32, blend: impl Fn(T, T, f32) -> T) -> Option<T> {
    let place = t * values.len().checked_sub(1)? as f32;
    let index = (place as usize).min(values.len() - 1);
    let next = (index + 1).min(values.len() - 1);
    Some(blend(values[index], values[next], place - index as f32))
}

#[cfg(test)]
mod tests {
    use glam::{DVec3, Vec3};

    use super::{Effect, Particles};

    #[test]
    fn les_particules_suivent_la_pesanteur_puis_disparaissent() {
        let mut particles = Particles::default();
        let still = Effect {
            life: [1.0, 1.0],
            speed: [0.0, 0.0],
            drag: 0.0,
            pull: Vec3::NEG_Y * 10.0,
            ..Effect::default()
        };
        let effect = particles.add(still);
        particles.burst(effect, DVec3::ZERO, 10);
        (0..50).for_each(|_| particles.advance(0.01));
        let mut dots = Vec::new();
        particles.gather(&mut dots);
        assert_eq!(dots.len(), 10);
        assert!(dots.iter().all(|dot| (dot.position.y + 1.25).abs() < 1.0e-3));
        (0..60).for_each(|_| particles.advance(0.01));
        assert!(particles.is_empty());
    }

    #[test]
    fn un_jet_reste_dans_son_ouverture() {
        let mut particles = Particles::default();
        let jet = Effect { axis: Vec3::X, spread: 20.0, speed: [2.0, 2.0], ..Effect::default() };
        let effect = particles.add(jet);
        particles.burst(effect, DVec3::ZERO, 1000);
        let closed = 20f32.to_radians().cos() - 1.0e-4;
        assert!(particles.alive.iter().all(|p| p.velocity.normalize().x >= closed));
        assert!(particles.alive.iter().any(|p| p.velocity.normalize().x < 0.96));
    }

    #[test]
    fn le_nombre_de_particules_est_borne() {
        let mut particles = Particles { limit: 100, ..Default::default() };
        let effect = particles.add(Effect::default());
        particles.burst(effect, DVec3::ZERO, u32::MAX);
        assert_eq!(particles.len(), 100);
        particles.clear();
        (0..1000).for_each(|_| particles.stream(effect, DVec3::ZERO, 10.0, 0.001));
        assert!((2..25).contains(&particles.len()), "{}", particles.len());
    }

    #[test]
    fn tailles_et_couleurs_passent_par_chaque_etape() {
        let blend = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let steps = [0.0, 4.0, 2.0];
        for (t, expected) in [(0.0, 0.0), (0.25, 2.0), (0.5, 4.0), (0.75, 3.0), (1.0, 2.0)] {
            assert_eq!(super::along(&steps, t, blend), Some(expected));
        }
        assert_eq!(super::along(&[], 0.5, blend), None);
    }
}
