#![allow(dead_code)]

use std::path::Path;
use std::sync::{Condvar, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use dot_editor::editor::Editor;
use dot_editor::workbench::Workbench;
use dot_render::{Canvas, Gpu};
use egui::{
    Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Vec2, pos2,
};

pub const SIZE: (u32, u32) = (1440, 900);

/// Partagé par tous les tests : le pilote de NVIDIA se bloque parfois quand un fil ferme son GPU
/// pendant qu'un autre se termine.
static GPU: LazyLock<Option<Gpu>> = LazyLock::new(|| {
    Gpu::headless().inspect_err(|error| eprintln!("tests ignorés : {error}")).ok()
});

/// Éditeurs ouverts en même temps : chacun occupe plus de cent mégaoctets de mémoire graphique.
static SEATS: (Mutex<u32>, Condvar) = (Mutex::new(5), Condvar::new());

struct Seat;

impl Seat {
    fn take() -> Self {
        let free = SEATS.0.lock().unwrap_or_else(PoisonError::into_inner);
        let free = SEATS.1.wait_while(free, |free| *free == 0);
        *free.unwrap_or_else(PoisonError::into_inner) -= 1;
        Self
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        *SEATS.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        SEATS.1.notify_one();
    }
}

/// Utilise l'éditeur comme le ferait quelqu'un, sans fenêtre.
pub struct Robot {
    pub bench: Workbench,
    gpu: Gpu,
    canvas: Canvas,
    time: f64,
    modifiers: Modifiers,
    pub delay: Duration,
    /// Ce qu'un lecteur d'écran lirait, et où.
    texts: Vec<(String, Rect)>,
    _seat: Seat,
}

impl Robot {
    /// Rien sur une machine sans aucun pilote graphique.
    pub fn new() -> Option<Self> {
        let (gpu, _seat) = (GPU.clone()?, Seat::take());
        let canvas = Canvas::new(&gpu, SIZE.0, SIZE.1);
        let bench = Workbench::new(&gpu, Canvas::FORMAT);
        bench.context.enable_accesskit();
        let (modifiers, delay, texts) = (Modifiers::NONE, Duration::ZERO, Vec::new());
        let mut robot = Self { bench, gpu, canvas, time: 0.0, modifiers, delay, texts, _seat };
        robot.rest(2);
        Some(robot)
    }

    pub fn editor(&mut self) -> &mut Editor {
        &mut self.bench.editor
    }

    pub fn step(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(SIZE.0 as f32, SIZE.1 as f32),
            )),
            time: Some(self.time),
            events,
            ..RawInput::default()
        };
        let report = self.bench.frame(input, &self.canvas.view, SIZE);
        self.delay = report.delay;
        let nodes = report.platform.accesskit_update.map(|update| update.nodes);
        self.texts = nodes
            .into_iter()
            .flatten()
            .filter_map(|(_, node)| {
                let (text, area) = (node.label().or(node.value())?, node.bounds()?);
                let [left, top, right, bottom] =
                    [area.x0, area.y0, area.x1, area.y1].map(|value| value as f32);
                Some((text.to_owned(), Rect::from_min_max(pos2(left, top), pos2(right, bottom))))
            })
            .collect();
    }

    /// Endroit où un texte ou un bouton est affiché. Un bouton peut finir par une précision, comme
    /// son raccourci.
    pub fn seek(&self, text: &str) -> Option<Rect> {
        let longer = format!("{text} ");
        let whole = self.texts.iter().find(|(known, _)| known == text);
        let found = whole.or_else(|| self.texts.iter().find(|(t, _)| t.starts_with(&longer)));
        found.map(|(_, area)| *area)
    }

    /// Clique sur le bouton qui porte ce nom.
    pub fn push(&mut self, text: &str) {
        let area = self.seek(text);
        let area = area.unwrap_or_else(|| panic!("« {text} » absent de {:#?}", self.texts));
        self.click(area.center());
        self.rest(1);
    }

    pub fn write(&mut self, text: &str) {
        self.step(vec![Event::Text(text.to_owned())]);
    }

    /// Attend la fin du travail mené sur un autre fil.
    pub fn wait(&mut self) {
        while self.editor().busy().is_some() {
            std::thread::sleep(Duration::from_millis(2));
            self.rest(1);
        }
    }

    pub fn hold(&mut self, modifiers: Modifiers) {
        self.modifiers = modifiers;
        self.step(vec![Event::ModifiersChanged(modifiers)]);
    }

    pub fn rest(&mut self, frames: u32) {
        (0..frames).for_each(|_| self.step(Vec::new()));
    }

    /// Laisse passer du temps sans rien faire.
    pub fn skip(&mut self, seconds: f64) {
        self.time += seconds;
        self.rest(1);
    }

    pub fn hover(&mut self, spot: Pos2) {
        self.step(vec![Event::PointerMoved(spot)]);
    }

    fn button(&mut self, spot: Pos2, button: PointerButton, pressed: bool) {
        let modifiers = self.modifiers;
        self.step(vec![Event::PointerButton { pos: spot, button, pressed, modifiers }]);
    }

    pub fn click(&mut self, spot: Pos2) {
        self.drag(&[spot], PointerButton::Primary);
    }

    pub fn drag(&mut self, path: &[Pos2], button: PointerButton) {
        self.hover(path[0]);
        self.button(path[0], button, true);
        path[1..].iter().for_each(|spot| self.hover(*spot));
        self.button(path[path.len() - 1], button, false);
        self.rest(1);
    }

    pub fn wheel(&mut self, spot: Pos2, lines: f32) {
        self.hover(spot);
        let modifiers = self.modifiers;
        self.step(vec![Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: Vec2::new(0.0, lines),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers,
        }]);
        self.rest(12);
    }

    pub fn press(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            let physical_key = Some(key);
            self.step(vec![Event::Key { key, physical_key, pressed, repeat: false, modifiers }]);
        }
    }

    pub fn save_image(&mut self, path: impl AsRef<Path>) {
        self.canvas.read(&self.gpu).unwrap().save(path).unwrap();
    }

    pub fn image(&mut self) -> dot_render::Image {
        self.canvas.read(&self.gpu).unwrap()
    }
}

/// Points réguliers d'un segment, pour un glissement.
pub fn line(from: Pos2, to: Pos2, steps: usize) -> Vec<Pos2> {
    (0..=steps).map(|step| from + (to - from) * (step as f32 / steps as f32)).collect()
}

/// Milieu de la vue du modèle.
pub fn middle() -> Pos2 {
    pos2(720.0, 460.0)
}
