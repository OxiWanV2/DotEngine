/// Au-delà, le jeu ralentit au lieu de s'enfermer dans un retard qui grandit.
const MAX_STEPS: u32 = 8;
const MAX_ELAPSED: f64 = 0.25;

/// Temps du jeu, découpé en pas de durée fixe.
#[derive(Clone, Debug)]
pub struct Clock {
    /// 1 en temps réel, 0 en pause. Seuls les pas suivent cette vitesse.
    pub speed: f32,
    step: f64,
    reserve: f64,
    ticks: u64,
    elapsed: f32,
    in_step: bool,
}

impl Clock {
    pub(crate) fn new(rate: u32) -> Self {
        Self {
            speed: 1.0,
            step: 1.0 / f64::from(rate.max(1)),
            reserve: 0.0,
            ticks: 0,
            elapsed: 0.0,
            in_step: false,
        }
    }

    /// Durée du pas dans `Game::step`, temps réel écoulé depuis l'image précédente dans
    /// `Game::frame`.
    pub fn delta(&self) -> f32 {
        if self.in_step { self.step as f32 } else { self.elapsed }
    }

    /// Temps de jeu écoulé, en secondes.
    pub fn time(&self) -> f64 {
        self.ticks as f64 * self.step + self.reserve
    }

    /// Pas accomplis depuis le début.
    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    /// Avancement entre les deux derniers pas, de 0 à 1.
    pub fn blend(&self) -> f32 {
        (self.reserve / self.step) as f32
    }

    /// Temps de jeu qui reste à montrer avant d'atteindre l'état du dernier pas.
    pub(crate) fn lag(&self) -> f32 {
        (self.step - self.reserve) as f32
    }

    /// Prend en compte le temps réel écoulé et rend le nombre de pas à jouer.
    pub(crate) fn advance(&mut self, elapsed: f64) -> u32 {
        self.elapsed = elapsed.clamp(0.0, MAX_ELAPSED) as f32;
        self.reserve += f64::from(self.elapsed) * f64::from(self.speed.max(0.0));
        // Sans cette marge, un pas exact manquerait à cause des arrondis.
        let due = (self.reserve / self.step + 1.0e-6) as u32;
        if due > MAX_STEPS {
            self.reserve = self.step * f64::from(MAX_STEPS);
        }
        due.min(MAX_STEPS)
    }

    pub(crate) fn enter_step(&mut self) {
        self.in_step = true;
        self.reserve = (self.reserve - self.step).max(0.0);
        self.ticks += 1;
    }

    pub(crate) fn leave_step(&mut self) {
        self.in_step = false;
    }
}

#[cfg(test)]
mod tests {
    use super::Clock;

    fn play(clock: &mut Clock, elapsed: f64) -> u32 {
        let due = clock.advance(elapsed);
        for _ in 0..due {
            clock.enter_step();
            clock.leave_step();
        }
        due
    }

    #[test]
    fn les_pas_suivent_le_temps_reel_a_tous_les_rythmes() {
        for rate in [24.0, 59.94, 60.0, 144.0, 500.0] {
            let mut clock = Clock::new(60);
            let frames = (rate * 10.0) as u32;
            let steps: u32 = (0..frames).map(|_| play(&mut clock, 1.0 / rate)).sum();
            assert!(steps.abs_diff(600) <= 1, "{rate} : {steps}");
            assert!((clock.time() - f64::from(frames) / rate).abs() < 1.0e-3);
            assert!((0.0..=1.0).contains(&clock.blend()));
        }
    }

    #[test]
    fn un_long_blocage_ne_fait_pas_exploser_le_nombre_de_pas() {
        let mut clock = Clock::new(120);
        assert_eq!(play(&mut clock, 30.0), super::MAX_STEPS);
        assert_eq!(play(&mut clock, 1.0 / 120.0), 1);
    }

    #[test]
    fn la_pause_arrete_les_pas_mais_pas_les_images() {
        let mut clock = Clock::new(60);
        clock.speed = 0.0;
        assert_eq!(play(&mut clock, 0.1), 0);
        assert!((clock.delta() - 0.1).abs() < 1.0e-6);
        clock.speed = 0.5;
        assert_eq!(play(&mut clock, 0.1), 3);
    }
}
