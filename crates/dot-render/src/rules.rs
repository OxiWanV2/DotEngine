use dot_core::grid::PoissonSet;
use dot_material::{Instruction, Program, Rule};
use glam::{Vec2, Vec3};

use crate::gpu::{Gpu, Result};
use crate::heap::{GpuHeap, Span};

/// Points de détail générés au plus par point de base. Les shaders comptent dessus.
const CHILDREN: usize = 2048;
const PATTERN: u32 = CHILDREN as u32 / 2;

#[derive(Debug)]
struct Known {
    index: u32,
    program: Program,
    code: Span,
    uses: u32,
}

/// Règles de matière présentes sur le GPU, précédées du motif des points de détail. Les modèles
/// qui ont une règle en commun la partagent.
#[derive(Debug)]
pub(crate) struct Rules {
    pub heap: GpuHeap,
    known: Vec<Known>,
    next: u32,
}

/// Emplacement d'une règle, tel que le lisent les shaders.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RulePlace {
    pub first: u32,
    pub size: u32,
    pub relief: f32,
    /// Jamais réutilisé : il désigne la règle dans une traduction faite plus tôt.
    pub index: u32,
    pub draws_dots: bool,
    pub is_pierced: bool,
}

impl Rules {
    pub fn new(gpu: &Gpu) -> Self {
        let mut heap = GpuHeap::new(gpu, "règles", size_of::<Instruction>() as u32, 1 << 12);
        // Première réservation d'un tampon vide : le motif est toujours au début.
        let span = heap.reserve(gpu, PATTERN).unwrap_or_default();
        heap.write(gpu, span.first, &pattern());
        Self { heap, known: Vec::new(), next: 1 }
    }

    pub fn add(&mut self, gpu: &Gpu, rule: &Rule) -> Result<RulePlace> {
        let (full, relief) = rule.program.instructions();
        let index = match self.known.iter().position(|known| known.program == rule.program) {
            Some(index) => index,
            None => {
                let code = self.heap.reserve(gpu, (full.len() + relief.len()) as u32)?;
                self.heap.write(gpu, code.first, full);
                self.heap.write(gpu, code.first + full.len() as u32, relief);
                let program = rule.program.clone();
                self.known.push(Known { index: self.next, program, code, uses: 0 });
                self.next += 1;
                self.known.len() - 1
            }
        };
        let known = &mut self.known[index];
        known.uses += 1;
        Ok(RulePlace {
            first: known.code.first,
            size: full.len() as u32 | (relief.len() as u32) << 16,
            relief: rule.relief,
            index: known.index,
            draws_dots: rule.program.draws_dots(),
            is_pierced: rule.program.pierces(),
        })
    }

    pub fn release(&mut self, index: u32) {
        let Some(place) = self.known.iter().position(|known| known.index == index) else {
            return;
        };
        self.known[place].uses -= 1;
        if self.known[place].uses == 0 {
            self.heap.release(self.known.remove(place).code);
        }
    }

    /// Règles présentes, dans l'ordre de leurs numéros.
    pub fn programs(&self) -> impl Iterator<Item = (u32, &Program)> {
        self.known.iter().map(|known| (known.index, &known.program))
    }
}

/// Points répartis dans un disque de rayon un, de sorte que n'importe quel début de la suite soit
/// déjà bien réparti. Le premier est au centre.
fn pattern() -> Vec<Vec2> {
    let mut rng = dot_core::rng::Rng::new(5);
    let mut spots = vec![Vec3::ZERO];
    let mut gap = 0.7;
    while spots.len() < CHILDREN {
        let mut set = PoissonSet::new(gap, CHILDREN);
        spots.iter().for_each(|spot| set.insert(*spot, Vec3::Z));
        for _ in 0..(24.0 / (gap * gap)) as u32 {
            let spot = Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), 0.0);
            // Le bord compte comme un voisin, sinon la suite s'y accumule.
            let inside = spot.length() < 1.0 - 0.35 * gap;
            if inside && spots.len() < CHILDREN && set.is_free(spot, Vec3::Z, gap) {
                set.insert(spot, Vec3::Z);
                spots.push(spot);
            }
        }
        gap *= 0.9;
    }
    spots.into_iter().map(Vec3::truncate).collect()
}
