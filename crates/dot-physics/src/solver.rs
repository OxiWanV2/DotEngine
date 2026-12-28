use dot_core::Transform;
use glam::{Mat3, Quat, Vec3};

use crate::bodies::Body;
use crate::manifold::Build;
use crate::space::ColliderId;

const SUBSTEPS: u32 = 4;
/// Raideur et amortissement des contacts, traités comme des ressorts très vite amortis.
const HERTZ: f32 = 30.0;
const DAMPING: f32 = 10.0;
/// Vitesse à laquelle deux corps enfoncés l'un dans l'autre se séparent.
const PARTING: f32 = 3.0;
/// Vitesse d'impact à partir de laquelle un corps rebondit.
const BOUNCING: f32 = 1.0;

/// État d'un corps pendant la résolution d'un pas.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Motion {
    pub velocity: Vec3,
    pub spin: Vec3,
    pub shift: Vec3,
    pub turn: Quat,
    /// Inverse de la masse, nul le long d'un axe bloqué.
    pub lightness: Vec3,
    pub looseness: Mat3,
    gravity: f32,
    drag: f32,
    spin_drag: f32,
}

/// Corps endormi : rien ne le déplace.
pub(crate) const HELD: Motion = Motion {
    velocity: Vec3::ZERO,
    spin: Vec3::ZERO,
    shift: Vec3::ZERO,
    turn: Quat::IDENTITY,
    lightness: Vec3::ZERO,
    looseness: Mat3::ZERO,
    gravity: 0.0,
    drag: 0.0,
    spin_drag: 0.0,
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Contact {
    pub a: usize,
    /// L'autre corps, s'il est libre et éveillé.
    pub b: Option<usize>,
    /// Direction qui va du second vers le premier.
    pub normal: Vec3,
    pub arm_a: Vec3,
    pub arm_b: Vec3,
    pub gap: f32,
    /// Vitesse propre d'un décor qui bouge.
    pub carrier: Vec3,
    pub friction: f32,
    pub bounce: f32,
    /// Résistance au roulement, en longueur de bras de levier.
    pub rolling: f32,
    /// Efforts le long de la normale, en travers et contre la rotation, par fraction de pas.
    pub push: f32,
    pub rub: Vec3,
    pub brake: Vec3,
    pub hardest: f32,
    pub approach: f32,
    /// Vrai si les deux solides ne se pressaient pas à cet endroit au pas précédent.
    pub is_new: bool,
    pub key: (ColliderId, ColliderId),
    pub mark: u32,
}

struct Softness {
    bias: f32,
    mass: f32,
    impulse: f32,
}

/// Résout les contacts d'un pas par petites fractions, chaque contact étant un ressort dur.
pub(crate) fn solve(motions: &mut [Motion], contacts: &mut [Contact], gravity: Vec3, delta: f32) {
    let step = delta / SUBSTEPS as f32;
    let soft = Softness::new(HERTZ.min(0.25 / step), step);
    for contact in contacts.iter_mut() {
        contact.approach = contact.normal.dot(contact.slip(motions));
    }
    for _ in 0..SUBSTEPS {
        for motion in motions.iter_mut() {
            if motion.lightness != Vec3::ZERO {
                let fall = gravity * motion.gravity * step;
                motion.velocity +=
                    Vec3::select(motion.lightness.cmpgt(Vec3::ZERO), fall, Vec3::ZERO);
                motion.velocity /= 1.0 + motion.drag * step;
                motion.spin /= 1.0 + motion.spin_drag * step;
            }
        }
        for contact in contacts.iter() {
            contact.apply(motions, contact.normal * contact.push + contact.rub);
            contact.twist(motions, contact.brake);
        }
        contacts.iter_mut().for_each(|contact| contact.solve(motions, step, Some(&soft)));
        for motion in motions.iter_mut() {
            motion.shift += motion.velocity * step;
            motion.turn = (Quat::from_scaled_axis(motion.spin * step) * motion.turn).normalize();
        }
        contacts.iter_mut().for_each(|contact| contact.solve(motions, step, None));
    }
    for contact in contacts.iter().filter(|contact| contact.hardest > 0.0) {
        if contact.approach < -BOUNCING && contact.bounce > 0.0 {
            let speed = contact.normal.dot(contact.slip(motions));
            let missing = -contact.bounce * contact.approach - speed;
            let mass = contact.weight(motions, contact.normal);
            contact.apply(motions, contact.normal * (missing.max(0.0) * mass));
        }
    }
}

impl Softness {
    fn new(hertz: f32, step: f32) -> Self {
        let omega = std::f32::consts::TAU * hertz;
        let a = 2.0 * DAMPING + step * omega;
        let b = step * omega * a;
        let impulse = (1.0 + b).recip();
        Self { bias: omega / a, mass: b * impulse, impulse }
    }
}

impl Motion {
    pub fn of(body: &Body, build: &Build, place: &Transform) -> Self {
        let lightness = body.mass.max(1.0e-6).recip();
        let turn = Mat3::from_quat(place.rotation);
        let ease = lightness / (place.scale * place.scale);
        let looseness = turn * build.looseness * turn.transpose() * ease;
        let motion = Self {
            velocity: body.velocity,
            spin: body.spin,
            shift: Vec3::ZERO,
            turn: Quat::IDENTITY,
            lightness: Vec3::splat(lightness),
            looseness,
            gravity: body.gravity,
            drag: body.drag.max(0.0),
            spin_drag: body.spin_drag.max(0.0),
        };
        if !body.is_flat {
            return motion;
        }
        Self {
            velocity: body.velocity.with_z(0.0),
            spin: Vec3::Z * body.spin.z,
            lightness: motion.lightness.with_z(0.0),
            looseness: Mat3::from_diagonal(Vec3::Z * looseness.z_axis.z),
            ..motion
        }
    }

    fn at(&self, arm: Vec3) -> Vec3 {
        self.velocity + self.spin.cross(arm)
    }

    fn give(&mut self, arm: Vec3, impulse: Vec3) {
        self.velocity += self.lightness * impulse;
        self.spin += self.looseness * arm.cross(impulse);
    }

    fn yielding(&self, arm: Vec3, way: Vec3) -> f32 {
        let twist = arm.cross(way);
        way.dot(self.lightness * way) + twist.dot(self.looseness * twist)
    }

    /// Déplacement d'un point du corps depuis le début du pas.
    fn drift(&self, arm: Vec3) -> Vec3 {
        self.shift + self.turn * arm - arm
    }
}

impl Contact {
    /// Vitesse du premier corps par rapport au second, au point de contact.
    fn slip(&self, motions: &[Motion]) -> Vec3 {
        let other = self.b.map_or(self.carrier, |b| motions[b].at(self.arm_b));
        motions[self.a].at(self.arm_a) - other
    }

    fn apply(&self, motions: &mut [Motion], impulse: Vec3) {
        motions[self.a].give(self.arm_a, impulse);
        if let Some(b) = self.b {
            motions[b].give(self.arm_b, -impulse);
        }
    }

    fn twist(&self, motions: &mut [Motion], impulse: Vec3) {
        let a = &mut motions[self.a];
        a.spin += a.looseness * impulse;
        if let Some(b) = self.b {
            let b = &mut motions[b];
            b.spin -= b.looseness * impulse;
        }
    }

    /// Masse ressentie dans une direction.
    fn weight(&self, motions: &[Motion], way: Vec3) -> f32 {
        let other = self.b.map_or(0.0, |b| motions[b].yielding(self.arm_b, way));
        let yielding = motions[self.a].yielding(self.arm_a, way) + other;
        if yielding > 1.0e-12 { yielding.recip() } else { 0.0 }
    }

    fn solve(&mut self, motions: &mut [Motion], step: f32, soft: Option<&Softness>) {
        let other = self.b.map_or(Vec3::ZERO, |b| motions[b].drift(self.arm_b));
        let gap = self.gap + (motions[self.a].drift(self.arm_a) - other).dot(self.normal);
        let (mut bias, mut mass, mut fading) = (0.0, 1.0, 0.0);
        if gap > 0.0 {
            bias = gap / step;
        } else if let Some(soft) = soft {
            bias = (soft.bias * gap).max(-PARTING);
            (mass, fading) = (soft.mass, soft.impulse);
        }
        let speed = self.normal.dot(self.slip(motions));
        let weight = self.weight(motions, self.normal);
        let change = -weight * mass * (speed + bias) - fading * self.push;
        let push = (self.push + change).max(0.0);
        self.apply(motions, self.normal * (push - self.push));
        self.push = push;
        self.hardest = self.hardest.max(push);

        let slide = self.slip(motions).reject_from(self.normal);
        if let Some(way) = slide.try_normalize() {
            let wanted = self.rub - slide * self.weight(motions, way);
            let rub = wanted.clamp_length_max(self.friction * self.push);
            self.apply(motions, rub - self.rub);
            self.rub = rub;
        }
        if self.rolling > 0.0 {
            let other = self.b.map_or((Vec3::ZERO, Mat3::ZERO), |b| {
                let b = &motions[b];
                (b.spin, b.looseness)
            });
            let turning = motions[self.a].spin - other.0;
            if let Some(way) = turning.try_normalize() {
                let loose = way.dot((motions[self.a].looseness + other.1) * way);
                let wanted = self.brake - turning * loose.max(1.0e-9).recip();
                let brake = wanted.clamp_length_max(self.rolling * self.push);
                self.twist(motions, brake - self.brake);
                self.brake = brake;
            }
        }
    }
}
