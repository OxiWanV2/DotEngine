/// Les ombres lointaines se redessinent toutes les quatre images : une décision en regarde autant.
const FRAMES: u32 = 4;
/// Au-delà, on perd en netteté sans gagner de temps : le reste de l'image a son propre coût.
const MOST: f32 = 3.0;
/// En dessous de cette part du budget, il reste de la place pour des points plus serrés.
const ROOMY: f32 = 0.8;
const AIM: f32 = 0.9;

/// Écarte les points quand une image coûte plus que prévu, puis les resserre dès que possible.
#[derive(Debug)]
pub(crate) struct Governor {
    ease: f32,
    /// Dernière image prise en compte, ou dessinée avant le dernier changement.
    seen: u64,
    total: f32,
    count: u32,
}

impl Default for Governor {
    fn default() -> Self {
        Self { ease: 1.0, seen: 0, total: 0.0, count: 0 }
    }
}

impl Governor {
    /// Facteur à appliquer à l'écart entre les points.
    pub fn ease(&self) -> f32 {
        self.ease
    }

    /// Reçoit la charge d'une image, un pour une image qui tient tout juste dans son budget.
    /// `latest` est le numéro de la dernière image envoyée au GPU.
    pub fn learn(&mut self, frame: u64, latest: u64, load: f32) {
        if frame <= self.seen || !load.is_finite() {
            return;
        }
        self.seen = frame;
        self.total += load;
        self.count += 1;
        if self.count < FRAMES {
            return;
        }
        let load = self.total / self.count as f32;
        (self.total, self.count) = (0.0, 0);
        // Le nombre de points suit l'inverse du carré de leur écart.
        let step = match load {
            load if load > 1.0 => (load / AIM).sqrt().min(1.5),
            load if load < ROOMY && self.ease > 1.0 => (load / AIM).sqrt().max(0.92),
            _ => return,
        };
        self.ease = (self.ease * step).clamp(1.0, MOST);
        self.seen = latest;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une carte qui met `fixed` millisecondes par image, plus `dots` à écart normal, et dont les
    /// mesures arrivent trois images plus tard.
    fn play(governor: &mut Governor, frames: std::ops::Range<u64>, budget: f32, cost: (f32, f32)) {
        let mut waiting = std::collections::VecDeque::new();
        for frame in frames {
            let time = cost.0 + cost.1 / (governor.ease() * governor.ease());
            waiting.push_back((frame, time));
            if waiting.len() > 3
                && let Some((measured, time)) = waiting.pop_front()
            {
                governor.learn(measured, frame, time / budget);
            }
        }
    }

    #[test]
    fn le_budget_est_tenu_sans_va_et_vient() {
        let mut governor = Governor::default();
        play(&mut governor, 1..120, 10.0, (3.0, 25.0));
        let settled = governor.ease();
        let time = 3.0 + 25.0 / (settled * settled);
        assert!((7.0..=10.0).contains(&time), "{time} ms");
        play(&mut governor, 120..400, 10.0, (3.0, 25.0));
        assert_eq!(governor.ease(), settled, "plus rien ne doit bouger");
    }

    #[test]
    fn les_points_se_resserrent_quand_la_scene_s_allege() {
        let mut governor = Governor::default();
        play(&mut governor, 1..120, 10.0, (3.0, 40.0));
        assert!(governor.ease() > 1.5);
        play(&mut governor, 120..600, 10.0, (3.0, 4.0));
        assert_eq!(governor.ease(), 1.0);
    }

    #[test]
    fn une_scene_impossible_garde_une_borne() {
        let mut governor = Governor::default();
        play(&mut governor, 1..500, 10.0, (30.0, 40.0));
        assert_eq!(governor.ease(), MOST);
        governor.learn(1000, 1000, f32::NAN);
        assert_eq!(governor.ease(), MOST);
    }
}
