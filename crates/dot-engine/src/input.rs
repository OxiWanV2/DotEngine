use std::collections::{HashMap, HashSet};

use glam::Vec2;
pub use winit::event::MouseButton as Button;
/// Touche désignée par sa place sur un clavier américain : `KeyW` est aussi le Z d'un AZERTY.
pub use winit::keyboard::KeyCode as Key;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Control {
    Key(Key),
    Button(Button),
}

impl From<Key> for Control {
    fn from(key: Key) -> Self {
        Self::Key(key)
    }
}

impl From<Button> for Control {
    fn from(button: Button) -> Self {
        Self::Button(button)
    }
}

/// État d'une action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Action {
    pub held: bool,
    pub pressed: bool,
    pub released: bool,
}

#[derive(Debug, Default)]
struct Recent {
    pressed: HashSet<Control>,
    released: HashSet<Control>,
    motion: Vec2,
    wheel: f32,
    typed: String,
}

impl Recent {
    fn clear(&mut self) {
        self.pressed.clear();
        self.released.clear();
        self.motion = Vec2::ZERO;
        self.wheel = 0.0;
        self.typed.clear();
    }
}

/// Clavier et souris.
///
/// Un appui bref est vu exactement une fois par `Game::step` et une fois par `Game::frame`, quels
/// que soient leurs rythmes respectifs.
#[derive(Debug, Default)]
pub struct Input {
    held: HashSet<Control>,
    since_step: Recent,
    since_frame: Recent,
    in_step: bool,
    mouse: Vec2,
    actions: HashMap<String, Vec<Control>>,
}

impl Input {
    pub fn held(&self, control: impl Into<Control>) -> bool {
        self.held.contains(&control.into())
    }

    pub fn pressed(&self, control: impl Into<Control>) -> bool {
        self.recent().pressed.contains(&control.into())
    }

    pub fn released(&self, control: impl Into<Control>) -> bool {
        self.recent().released.contains(&control.into())
    }

    /// De -1 à 1 selon laquelle des deux commandes est enfoncée.
    pub fn axis(&self, negative: impl Into<Control>, positive: impl Into<Control>) -> f32 {
        f32::from(self.held(positive)) - f32::from(self.held(negative))
    }

    /// Direction demandée au clavier (ZQSD ou flèches) : droite en X, avant en Y, longueur 1 au
    /// plus.
    pub fn direction(&self) -> Vec2 {
        let along = |negative: [Key; 2], positive: [Key; 2]| {
            let any = |keys: [Key; 2]| f32::from(keys.into_iter().any(|key| self.held(key)));
            any(positive) - any(negative)
        };
        let direction = Vec2::new(
            along([Key::KeyA, Key::ArrowLeft], [Key::KeyD, Key::ArrowRight]),
            along([Key::KeyS, Key::ArrowDown], [Key::KeyW, Key::ArrowUp]),
        );
        direction.clamp_length_max(1.0)
    }

    /// Associe des commandes à une action, en remplaçant les précédentes.
    pub fn bind<C: Into<Control>>(
        &mut self,
        action: impl Into<String>,
        controls: impl IntoIterator<Item = C>,
    ) {
        self.actions.insert(action.into(), controls.into_iter().map(Into::into).collect());
    }

    pub fn action(&self, name: &str) -> Action {
        let controls = self.actions.get(name).map_or(&[][..], Vec::as_slice);
        Action {
            held: controls.iter().any(|control| self.held(*control)),
            pressed: controls.iter().any(|control| self.pressed(*control)),
            released: controls.iter().any(|control| self.released(*control)),
        }
    }

    /// Position du pointeur en pixels, depuis le coin haut gauche.
    pub fn mouse(&self) -> Vec2 {
        self.mouse
    }

    /// Déplacement brut de la souris, valable même pointeur capturé.
    pub fn motion(&self) -> Vec2 {
        self.recent().motion
    }

    /// Crans de molette, positifs vers l'avant.
    pub fn wheel(&self) -> f32 {
        self.recent().wheel
    }

    /// Texte saisi, dans la disposition du clavier.
    pub fn typed(&self) -> &str {
        &self.recent().typed
    }

    pub fn press(&mut self, control: impl Into<Control>) {
        let control = control.into();
        if self.held.insert(control) {
            self.since_step.pressed.insert(control);
            self.since_frame.pressed.insert(control);
        }
    }

    pub fn release(&mut self, control: impl Into<Control>) {
        let control = control.into();
        if self.held.remove(&control) {
            self.since_step.released.insert(control);
            self.since_frame.released.insert(control);
        }
    }

    /// Relâche tout, par exemple quand la fenêtre perd le clavier.
    pub fn release_all(&mut self) {
        for control in std::mem::take(&mut self.held) {
            self.since_step.released.insert(control);
            self.since_frame.released.insert(control);
        }
    }

    pub fn point(&mut self, position: Vec2) {
        self.mouse = position;
    }

    pub fn push_mouse(&mut self, motion: Vec2) {
        self.since_step.motion += motion;
        self.since_frame.motion += motion;
    }

    pub fn scroll(&mut self, notches: f32) {
        self.since_step.wheel += notches;
        self.since_frame.wheel += notches;
    }

    pub fn type_text(&mut self, text: &str) {
        let printable = text.chars().filter(|letter| !letter.is_control());
        self.since_step.typed.extend(printable.clone());
        self.since_frame.typed.extend(printable);
    }

    pub(crate) fn enter_step(&mut self) {
        self.in_step = true;
    }

    pub(crate) fn leave_step(&mut self) {
        self.in_step = false;
        self.since_step.clear();
    }

    pub(crate) fn leave_frame(&mut self) {
        self.since_frame.clear();
    }

    fn recent(&self) -> &Recent {
        if self.in_step { &self.since_step } else { &self.since_frame }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::{Input, Key};

    #[test]
    fn un_appui_bref_est_vu_une_fois_par_chaque_rythme() {
        let mut input = Input::default();
        input.press(Key::Space);
        input.release(Key::Space);
        assert!(!input.held(Key::Space));
        for _ in 0..3 {
            assert!(input.pressed(Key::Space));
            input.leave_frame();
            assert!(!input.pressed(Key::Space));
            input.enter_step();
            let seen = input.pressed(Key::Space) && input.released(Key::Space);
            assert!(seen);
            input.leave_step();
            input.enter_step();
            assert!(!input.pressed(Key::Space));
            input.leave_step();
            input.press(Key::Space);
            input.release(Key::Space);
        }
    }

    #[test]
    fn une_touche_repetee_ne_compte_que_pour_un_appui() {
        let mut input = Input::default();
        input.press(Key::KeyW);
        input.leave_frame();
        input.press(Key::KeyW);
        assert!(input.held(Key::KeyW) && !input.pressed(Key::KeyW));
        input.press(Key::ArrowRight);
        assert!((input.direction().length() - 1.0).abs() < 1.0e-6);
        input.release_all();
        assert_eq!(input.direction(), Vec2::ZERO);
        assert!(input.released(Key::KeyW));
    }

    #[test]
    fn une_action_repond_a_chacune_de_ses_commandes() {
        let mut input = Input::default();
        input.bind("sauter", [Key::Space, Key::ArrowUp]);
        assert_eq!(input.action("sauter"), Default::default());
        input.press(Key::ArrowUp);
        assert!(input.action("sauter").pressed && input.action("sauter").held);
        assert!(!input.action("inconnue").held);
    }

    #[test]
    fn le_texte_saisi_ecarte_les_caracteres_de_controle() {
        let mut input = Input::default();
        input.type_text("é\u{8}a\r\n");
        assert_eq!(input.typed(), "éa");
    }
}
