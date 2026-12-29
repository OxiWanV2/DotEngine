use glam::{DVec3, Vec3};

use crate::probe::Probe;
use crate::space::{ColliderId, Filter, Space, Touch};

/// Enfoncement ignoré, en part du rayon : le corriger ferait trembler un corps posé.
const SKIN: f32 = 1.0e-3;
const CORRECTIONS: u32 = 8;
/// Temps pendant lequel on peut encore sauter après avoir quitté le sol, en secondes.
const GRACE: f32 = 0.1;
/// Part verticale minimale d'un contact d'arête qui porte, en marchant puis en retombant.
const ROLLING: f32 = 0.05;
const LANDING: f32 = 0.5;

/// Ce qui porte un personnage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Support {
    pub collider: ColliderId,
    pub owner: u64,
    pub normal: Vec3,
}

/// Personnage debout : il marche, saute, glisse le long des murs, franchit les marches et suit ce
/// qui le porte.
#[derive(Clone, Debug, PartialEq)]
pub struct Walker {
    /// Point au sol, entre les pieds.
    pub position: DVec3,
    /// Une vitesse vers le haut décolle du sol, comme sur un tremplin ou dans l'eau.
    pub velocity: Vec3,
    /// Vitesse voulue, dont seule la partie horizontale est suivie.
    pub wish: Vec3,
    /// Force avec laquelle il pousse les corps contre lesquels il marche, en newtons.
    pub strength: f32,
    pub radius: f32,
    pub height: f32,
    /// Hauteur de la plus haute marche franchie sans sauter.
    pub stair: f32,
    /// Pente la plus raide où l'on tient debout, en degrés.
    pub slope: f32,
    /// Chute, plus forte que la pesanteur réelle pour des sauts qui répondent bien.
    pub gravity: f32,
    /// Accélération au sol et en l'air.
    pub grip: f32,
    pub steering: f32,
    pub filter: Filter,
    pub footing: Footing,
}

/// Ce qu'un personnage retient d'un pas à l'autre.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Footing {
    support: Option<Support>,
    /// Temps passé en l'air.
    aloft: f32,
    pressed: Vec<Pressed>,
}

/// Solide contre lequel on marche, point touché et vitesse voulue à travers lui.
type Pressed = (ColliderId, DVec3, Vec3);

impl Default for Walker {
    fn default() -> Self {
        Self {
            position: DVec3::ZERO,
            velocity: Vec3::ZERO,
            wish: Vec3::ZERO,
            strength: 300.0,
            radius: 0.3,
            height: 1.75,
            stair: 0.35,
            slope: 50.0,
            gravity: 20.0,
            grip: 60.0,
            steering: 20.0,
            filter: Filter::default(),
            footing: Footing::default(),
        }
    }
}

impl Walker {
    pub fn at(position: DVec3) -> Self {
        Self { position, ..Self::default() }
    }

    pub fn support(&self) -> Option<Support> {
        self.footing.support
    }

    pub(crate) fn pressed(&self) -> &[Pressed] {
        &self.footing.pressed
    }

    pub fn is_grounded(&self) -> bool {
        self.footing.support.is_some()
    }

    /// Saute jusqu'à la hauteur donnée. Rend faux si les pieds ne touchent rien.
    pub fn jump(&mut self, height: f32) -> bool {
        let can_jump = self.footing.support.is_some()
            || (self.footing.aloft < GRACE && self.velocity.y <= 0.0);
        if can_jump {
            self.velocity.y = (2.0 * self.gravity * height).sqrt();
            self.footing.support = None;
            self.footing.aloft = GRACE;
        }
        can_jump
    }

    /// Avance d'un pas, puis pousse les corps rencontrés.
    pub fn step(&mut self, space: &mut Space, delta: f32) {
        self.advance(space, delta);
        space.shove(self, delta);
    }

    fn advance(&mut self, space: &Space, delta: f32) {
        if let Some(support) = self.footing.support {
            self.position += space.carry(support.collider, self.position).as_dvec3();
        }
        if self.velocity.y > 0.0 {
            self.footing.support = None;
        }
        let wish = Vec3::new(self.wish.x, 0.0, self.wish.z);
        let flat = Vec3::new(self.velocity.x, 0.0, self.velocity.z);
        let agility = if self.footing.support.is_some() { self.grip } else { self.steering };
        let flat = flat + (wish - flat).clamp_length_max(agility * delta);
        self.velocity = Vec3::new(flat.x, self.velocity.y, flat.z);

        let mover = self.mover(space);
        self.footing.pressed.clear();
        if self.footing.support.is_some() {
            let moved = mover.walk(self.position, flat * delta);
            self.position = moved.position;
            self.lean(&moved.walls, wish);
            self.velocity.y = 0.0;
            self.footing.support = mover.land(&mut self.position, self.stair);
        } else {
            let fall = self.velocity.y;
            self.velocity.y -= self.gravity * delta;
            let motion = Vec3::new(flat.x, (fall + self.velocity.y) * 0.5, flat.z) * delta;
            let moved = mover.push(self.position, motion);
            self.position = moved.position;
            self.lean(&moved.walls, wish);
            if let Some(ground) = moved.ground.filter(|_| self.velocity.y <= 0.0) {
                self.velocity.y = 0.0;
                self.footing.support = Some(ground);
            }
        }
        self.footing.aloft =
            if self.footing.support.is_some() { 0.0 } else { self.footing.aloft + delta };
    }

    fn mover<'a>(&self, space: &'a Space) -> Mover<'a> {
        let reach = (self.height - self.radius).max(self.radius);
        Mover {
            space,
            probe: Probe { a: Vec3::Y * self.radius, b: Vec3::Y * reach, radius: self.radius },
            filter: self.filter,
            steepest: self.slope.to_radians().cos(),
            stair: self.stair,
            feet: self.position.y,
            edge: if self.footing.support.is_some() { ROLLING } else { LANDING },
        }
    }

    /// Retire de la vitesse ce que les obstacles arrêtent.
    fn lean(&mut self, walls: &[Wall], wish: Vec3) {
        for wall in walls {
            self.velocity -= wall.way * self.velocity.dot(wall.way).min(0.0);
            let into = wish.dot(wall.way);
            if into < 0.0 && self.footing.pressed.iter().all(|pressed| pressed.0 != wall.collider) {
                self.footing.pressed.push((wall.collider, wall.point, wall.way * into));
            }
        }
    }
}

struct Mover<'a> {
    space: &'a Space,
    probe: Probe,
    filter: Filter,
    steepest: f32,
    stair: f32,
    /// Hauteur des pieds au début du pas.
    feet: f64,
    edge: f32,
}

/// Obstacle rencontré, et direction dans laquelle il a repoussé.
#[derive(Clone, Copy)]
struct Wall {
    collider: ColliderId,
    point: DVec3,
    way: Vec3,
}

/// Résultat d'un déplacement.
struct Moved {
    position: DVec3,
    walls: Vec<Wall>,
    ground: Option<Support>,
}

impl Mover<'_> {
    /// Vrai si un contact peut porter le corps : une pente douce, ou l'arête d'une surface plate
    /// pas plus haute qu'une marche, sur laquelle le bas arrondi du corps roule.
    fn holds(&self, touch: &Touch) -> bool {
        if touch.normal.y >= self.steepest {
            return true;
        }
        let is_high = touch.point.y > self.feet + f64::from(self.stair) + 1.0e-3;
        if touch.normal.y < self.edge || is_high {
            return false;
        }
        let inward = -Vec3::new(touch.normal.x, 0.0, touch.normal.z).normalize_or_zero();
        let nudge = self.probe.radius * 0.1;
        let above = touch.point + ((inward + Vec3::Y) * nudge).as_dvec3();
        let face = self.space.raycast(above, Vec3::NEG_Y, nudge * 2.0, &self.filter);
        face.is_some_and(|face| face.normal.y >= self.steepest)
    }

    fn deepest(&self, position: DVec3, wanted: impl Fn(&Touch) -> bool) -> Option<Touch> {
        let mut found: Option<Touch> = None;
        self.space.touch(position, &self.probe, 0.0, &self.filter, &mut |touch| {
            let is_deeper = found.is_none_or(|best| touch.depth > best.depth);
            if touch.depth > self.probe.radius * SKIN && is_deeper && wanted(&touch) {
                found = Some(touch);
            }
        });
        found
    }

    /// Avance en glissant le long des obstacles.
    fn push(&self, position: DVec3, motion: Vec3) -> Moved {
        // Jamais plus d'un demi-rayon à la fois : rien ne peut être traversé.
        let count = (motion.length() / (self.probe.radius * 0.5)).ceil().clamp(1.0, 256.0);
        let mut part = motion / count;
        let mut moved = Moved { position, walls: Vec::new(), ground: None };
        for _ in 0..count as u32 {
            moved.position += part.as_dvec3();
            for _ in 0..CORRECTIONS {
                let Some(touch) = self.deepest(moved.position, |_| true) else {
                    break;
                };
                let way = if self.holds(&touch) {
                    moved.ground = Some(support(&touch));
                    Vec3::Y
                } else {
                    let way = aside(touch.normal);
                    let wall = Wall { collider: touch.collider, point: touch.point, way };
                    moved.walls.push(wall);
                    way
                };
                let length = touch.depth / way.dot(touch.normal).max(0.1);
                moved.position += (way * length.min(self.probe.radius)).as_dvec3();
                part -= way * part.dot(way).min(0.0);
            }
        }
        moved
    }

    /// Avance au sol, en montant sur ce qui n'est pas plus haut qu'une marche.
    fn walk(&self, position: DVec3, motion: Vec3) -> Moved {
        let direct = self.push(position, motion);
        let asked = motion.length();
        let progress = |end: DVec3| (end - position).as_vec3().dot(motion.normalize_or_zero());
        let done = progress(direct.position);
        if self.stair <= 0.0 || direct.walls.is_empty() || done > asked * 0.99 {
            return direct;
        }
        let raised = self.push(position, Vec3::Y * self.stair).position;
        let climbed = (raised.y - position.y) as f32;
        let mut stepped = self.push(raised, motion);
        let is_better = climbed > 0.0 && progress(stepped.position) > done + asked * 0.01;
        if is_better && self.land(&mut stepped.position, climbed + self.stair).is_some() {
            return stepped;
        }
        direct
    }

    /// Descend jusqu'à un sol assez plat, s'il y en a un à moins de `reach`.
    fn land(&self, position: &mut DVec3, reach: f32) -> Option<Support> {
        let count = (reach / (self.probe.radius * 0.5)).ceil().max(1.0);
        let part = f64::from(reach / count);
        for index in 1..=count as u32 {
            let mut place = *position - DVec3::Y * part * f64::from(index);
            let mut ground = None;
            for _ in 0..CORRECTIONS {
                let Some(touch) = self.deepest(place, |touch| self.holds(touch)) else {
                    break;
                };
                place.y += f64::from((touch.depth / touch.normal.y).min(self.probe.radius));
                ground = Some(support(&touch));
            }
            if ground.is_some() {
                // Un mur frôlé en descendant ne doit pas laisser le corps enfoncé.
                *position = self.push(place, Vec3::ZERO).position;
                return ground;
            }
        }
        None
    }
}

/// Direction dans laquelle un mur repousse : de côté même s'il est incliné, afin qu'une pente trop
/// raide ne se gravisse pas en forçant.
fn aside(normal: Vec3) -> Vec3 {
    let side = Vec3::new(normal.x, 0.0, normal.z);
    if normal.y > 0.0 && side.length() > 0.2 { side.normalize() } else { normal }
}

fn support(touch: &Touch) -> Support {
    Support { collider: touch.collider, owner: touch.owner, normal: touch.normal }
}
