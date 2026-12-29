use std::collections::{HashMap, HashSet};

use glam::Vec2;
pub use winit::event::MouseButton as Button;
/// Touche désignée par sa place sur un clavier américain : `KeyW` est aussi le Z d'un AZERTY.
pub use winit::keyboard::KeyCode as Key;

/// Inclinaison en dessous de laquelle un stick est au repos.
const DEAD_ZONE: f32 = 0.18;

/// Commande d'une manette. Les quatre boutons de droite sont nommés par leur place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pad {
    South,
    East,
    West,
    North,
    LeftBumper,
    RightBumper,
    LeftTrigger,
    RightTrigger,
    LeftStick,
    RightStick,
    Select,
    Start,
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Control {
    Key(Key),
    /// Touche désignée par ce qui est écrit dessus, en minuscule, quelle que soit sa place.
    Letter(char),
    Button(Button),
    Pad(Pad),
}

impl From<char> for Control {
    fn from(letter: char) -> Self {
        Self::Letter(letter.to_lowercase().next().unwrap_or(letter))
    }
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

impl From<Pad> for Control {
    fn from(pad: Pad) -> Self {
        Self::Pad(pad)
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

/// Clavier, souris et manette.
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
    sticks: [Vec2; 2],
    triggers: [f32; 2],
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

    /// Direction demandée au clavier (ZQSD ou flèches) ou au stick gauche : droite en X, avant en Y,
    /// longueur 1 au plus.
    pub fn direction(&self) -> Vec2 {
        let along = |negative: [Key; 2], positive: [Key; 2]| {
            let any = |keys: [Key; 2]| f32::from(keys.into_iter().any(|key| self.held(key)));
            any(positive) - any(negative)
        };
        let keys = Vec2::new(
            along([Key::KeyA, Key::ArrowLeft], [Key::KeyD, Key::ArrowRight]),
            along([Key::KeyS, Key::ArrowDown], [Key::KeyW, Key::ArrowUp]),
        );
        (keys + self.stick(Side::Left)).clamp_length_max(1.0)
    }

    /// Inclinaison d'un stick : droite en X, haut en Y, longueur 1 au plus.
    pub fn stick(&self, side: Side) -> Vec2 {
        let tilt = self.sticks[side as usize];
        let reach = ((tilt.length() - DEAD_ZONE) / (1.0 - DEAD_ZONE)).clamp(0.0, 1.0);
        tilt.normalize_or_zero() * reach
    }

    /// Enfoncement d'une gâchette, de 0 à 1.
    pub fn trigger(&self, side: Side) -> f32 {
        self.triggers[side as usize]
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

    pub fn tilt(&mut self, side: Side, tilt: Vec2) {
        self.sticks[side as usize] = tilt;
    }

    pub fn pull(&mut self, side: Side, depth: f32) {
        self.triggers[side as usize] = depth.clamp(0.0, 1.0);
    }

    pub fn release_pad(&mut self) {
        let is_pad = |control: &&Control| matches!(control, Control::Pad(_));
        let held: Vec<Control> = self.held.iter().filter(is_pad).copied().collect();
        held.into_iter().for_each(|control| self.release(control));
        self.sticks = Default::default();
        self.triggers = Default::default();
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

    use super::{Input, Key, Side};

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
    fn un_stick_a_une_zone_morte_puis_monte_jusqu_a_un() {
        let mut input = Input::default();
        input.tilt(Side::Left, Vec2::new(0.1, -0.1));
        assert_eq!(input.direction(), Vec2::ZERO);
        input.tilt(Side::Left, Vec2::new(0.0, 0.2));
        assert!((0.01..0.05).contains(&input.direction().y));
        input.tilt(Side::Left, Vec2::new(0.8, 0.8));
        assert!((input.stick(Side::Left).length() - 1.0).abs() < 1.0e-6);
        input.press(Key::KeyD);
        assert!(input.direction().length() <= 1.0 + 1.0e-6);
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
    fn une_lettre_se_reconnait_quelle_que_soit_sa_casse() {
        let mut input = Input::default();
        input.press('M');
        assert!(input.held('m') && input.pressed('M') && !input.held(Key::KeyM));
        input.release('m');
        assert!(!input.held('M'));
    }

    #[test]
    fn le_texte_saisi_ecarte_les_caracteres_de_controle() {
        let mut input = Input::default();
        input.type_text("é\u{8}a\r\n");
        assert_eq!(input.typed(), "éa");
    }
}
