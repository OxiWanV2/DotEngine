use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use dot_core::{Joint, Primitive};
use dot_format::{Dot, Group, Material, Model};
use dot_import::Options;
use dot_material::RuleError;
use egui::{Key, KeyboardShortcut, Modifiers};
use glam::{Affine3A, Vec3};

use crate::document::Document;
use crate::files::{Answer, Browser, Purpose};
use crate::gizmo::Mode;
use crate::rescue::{self, Rescue};
use crate::stage::Light;
use crate::theme::Icon;
use crate::timeline::Timeline;
use crate::tools::{self, Dressing, Ink, Relief, Shift};
use crate::view::{Side, View};
use crate::viewport::Gesture;

/// Durée d'affichage d'un message, en secondes.
const NOTICE_TIME: f64 = 6.0;
const START_PALETTE: [[u8; 3]; 24] = [
    [244, 241, 234],
    [196, 196, 200],
    [128, 130, 138],
    [66, 68, 76],
    [28, 29, 33],
    [92, 60, 42],
    [142, 96, 62],
    [204, 156, 104],
    [240, 204, 160],
    [120, 34, 40],
    [204, 56, 48],
    [240, 112, 52],
    [250, 180, 60],
    [246, 226, 110],
    [190, 210, 80],
    [104, 160, 66],
    [46, 106, 62],
    [38, 128, 120],
    [92, 196, 196],
    [80, 146, 226],
    [46, 78, 168],
    [92, 66, 160],
    [168, 92, 190],
    [236, 140, 170],
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    Move,
    Choose,
    #[default]
    Lay,
    Cubes,
    Volume,
    Paint,
    Dress,
    Sculpt,
    Erase,
    Pick,
}

impl Tool {
    pub const ALL: [Tool; 10] = [
        Tool::Move,
        Tool::Choose,
        Tool::Lay,
        Tool::Cubes,
        Tool::Volume,
        Tool::Paint,
        Tool::Dress,
        Tool::Sculpt,
        Tool::Erase,
        Tool::Pick,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tool::Move => "Déplacer",
            Tool::Choose => "Sélectionner",
            Tool::Lay => "Poser des points",
            Tool::Cubes => "Cubes",
            Tool::Volume => "Volumes",
            Tool::Paint => "Peindre",
            Tool::Dress => "Changer la matière",
            Tool::Sculpt => "Sculpter",
            Tool::Erase => "Gommer",
            Tool::Pick => "Pipette",
        }
    }

    pub fn key(self) -> Key {
        match self {
            Tool::Move => Key::V,
            Tool::Choose => Key::S,
            Tool::Lay => Key::B,
            Tool::Cubes => Key::C,
            Tool::Volume => Key::U,
            Tool::Paint => Key::P,
            Tool::Dress => Key::M,
            Tool::Sculpt => Key::R,
            Tool::Erase => Key::E,
            Tool::Pick => Key::I,
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Tool::Move => {
                "Tirer une poignée déplace la sélection, ou le groupe actif. Ctrl : valeurs rondes. Clic : choisir un groupe"
            }
            Tool::Choose => {
                "Clic : sélectionner. Maj : ajouter. Ctrl : retirer. Échap : tout désélectionner"
            }
            Tool::Lay => {
                "Clic : poser des points sur la surface visée. Ctrl : gommer. Alt : prendre une couleur"
            }
            Tool::Cubes => {
                "Clic : poser un cube contre la face visée. Ctrl : retirer. Alt : prendre une couleur"
            }
            Tool::Volume => "Clic : poser le volume. Glisser : régler sa taille",
            Tool::Paint => "Clic : peindre. Alt : prendre une couleur",
            Tool::Dress => "Clic : appliquer la matière, la police ou la taille choisies",
            Tool::Sculpt => "Clic : sculpter. Ctrl : dans l'autre sens. Maj : lisser",
            Tool::Erase => "Clic : retirer les points sous le pinceau",
            Tool::Pick => "Clic : reprendre la couleur, la taille et la matière du point visé",
        }
    }

    pub fn has_brush(self) -> bool {
        matches!(self, Tool::Lay | Tool::Paint | Tool::Dress | Tool::Sculpt | Tool::Erase)
    }

    pub fn icon(self) -> &'static Icon {
        match self {
            Tool::Move => &[
                "....#....",
                "...###...",
                "....#....",
                ".#..#..#.",
                "#########",
                ".#..#..#.",
                "....#....",
                "...###...",
                "....#....",
            ],
            Tool::Choose => &[
                "##.###.##",
                "#.......#",
                ".........",
                "#.......#",
                "#...o...#",
                "#.......#",
                ".........",
                "#.......#",
                "##.###.##",
            ],
            Tool::Lay => &[
                ".......##",
                "......###",
                ".....###.",
                "....###..",
                "...###...",
                ".o.##....",
                "..o......",
                "o..o..o..",
                ".o..o..oo",
            ],
            Tool::Cubes => &[
                "....#....",
                "..##.##..",
                "##.....##",
                "#.##.##.#",
                "#...#...#",
                "#...#...#",
                "##..#..##",
                "..#.#.#..",
                "...###...",
            ],
            Tool::Volume => &[
                "...###...",
                ".##...##.",
                ".#.....#.",
                "#.......#",
                "#o.o.o.o#",
                "#.......#",
                ".#.....#.",
                ".##...##.",
                "...###...",
            ],
            Tool::Paint => &[
                "....#....",
                "....#....",
                "...###...",
                "...###...",
                "..#####..",
                ".###.###.",
                ".##...##.",
                ".###.###.",
                "...###...",
            ],
            Tool::Dress => &[
                "...#.#...",
                "..#.#.#..",
                ".#.#.#.#.",
                "#.#.#.#.#",
                ".#.#.#.#.",
                "#.#.#.#.#",
                ".#.#.#.#.",
                "..#.#.#..",
                "...#.#...",
            ],
            Tool::Sculpt => &[
                "....o....",
                "...ooo...",
                "....o....",
                ".........",
                "....#....",
                "...###...",
                "..#####..",
                ".#######.",
                "#########",
            ],
            Tool::Erase => &[
                ".....###.",
                "....#####",
                "...#####.",
                "..#.###..",
                ".#...#...",
                "#...#....",
                "#..#.....",
                ".##......",
                "...oo.o.o",
            ],
            Tool::Pick => &[
                "......##.",
                ".....####",
                "...#.####",
                "....###..",
                "...#.##..",
                "..#.#.#..",
                ".#.#.....",
                "#.#......",
                "##.......",
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    pub radius: f32,
    pub hardness: f32,
    pub strength: f32,
    /// Hauteur au-dessus de la surface, en diamètres de point.
    pub rise: f32,
    pub symmetry: [bool; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CubeAct {
    Add,
    Remove,
    Paint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Brush,
    Rectangle,
    Group,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Solid {
    Cuboid,
    Sphere,
    Cylinder,
    Cone,
    Capsule,
    Torus,
    Plane,
}

impl Solid {
    pub const ALL: [Solid; 7] = [
        Solid::Cuboid,
        Solid::Sphere,
        Solid::Cylinder,
        Solid::Cone,
        Solid::Capsule,
        Solid::Torus,
        Solid::Plane,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Solid::Cuboid => "Pavé",
            Solid::Sphere => "Sphère",
            Solid::Cylinder => "Cylindre",
            Solid::Cone => "Cône",
            Solid::Capsule => "Capsule",
            Solid::Torus => "Anneau",
            Solid::Plane => "Plan",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub solid: Solid,
    /// Largeur, hauteur et profondeur.
    pub size: Vec3,
    /// À moitié enfoui dans la surface plutôt que posé dessus.
    pub is_sunk: bool,
}

impl Volume {
    pub fn primitive(&self, scale: f32) -> Primitive {
        let size = self.size * scale;
        let radius = size.x * 0.5;
        match self.solid {
            Solid::Cuboid => Primitive::Cuboid { size },
            Solid::Sphere => Primitive::Sphere { radius },
            Solid::Cylinder => Primitive::Cylinder { radius, height: size.y },
            Solid::Cone => Primitive::Cone { radius, height: size.y },
            Solid::Capsule => Primitive::Capsule { radius, height: (size.y - size.x).max(0.0) },
            Solid::Torus => {
                let tube = (size.y * 0.5).min(radius * 0.5);
                Primitive::Torus { radius: radius - tube, tube }
            }
            Solid::Plane => Primitive::Plane { size: glam::Vec2::new(size.x, size.z) },
        }
    }
}

/// Réglages propres à chaque outil.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choices {
    pub cubes: CubeAct,
    /// Côté des cubes d'un modèle qui n'a pas encore de grille.
    pub cube: f32,
    /// Largeur du pinceau, en cubes.
    pub cube_side: i32,
    pub reach: Reach,
    /// Le rectangle atteint aussi les points qui tournent le dos à l'œil.
    pub is_through: bool,
    pub volume: Volume,
    pub dressing: Dressing,
    pub relief: Relief,
    pub mode: Mode,
}

/// Règle en cours d'écriture : elle ne rejoint le document que quand elle se compile.
#[derive(Clone, Debug)]
pub struct Draft {
    pub material: u8,
    pub text: String,
    /// Règle du document quand le brouillon a commencé, pour voir s'il a changé ailleurs.
    pub known: Option<String>,
    pub error: Option<RuleError>,
}

#[derive(Debug)]
pub enum Dialog {
    /// Choix d'un fichier, puis ce qu'il reste à faire une fois celui-ci enregistré.
    Files(Box<Browser>, Option<Action>),
    /// Des changements seraient perdus par cette action.
    Unsaved(Action),
    /// Copie de secours laissée par un éditeur qui s'est mal terminé, et son âge.
    Rescue(PathBuf, Duration),
    Keys,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub text: String,
    pub is_error: bool,
    pub until: f64,
}

/// Commande du menu ou du clavier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    New,
    Open,
    Import,
    Save,
    SaveAs,
    Quit,
    Undo,
    Redo,
    ChooseAll,
    ChooseNone,
    Invert,
    Linked,
    Duplicate,
    Remove,
    Mirror(usize),
    Frame,
    Face(Side),
    Flatten,
    Floor,
    Timeline,
    Play,
    Hold,
    Take(Tool),
    Grow,
    Shrink,
    Keys,
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Action::New => "Nouveau",
            Action::Open => "Ouvrir…",
            Action::Import => "Importer…",
            Action::Save => "Enregistrer",
            Action::SaveAs => "Enregistrer sous…",
            Action::Quit => "Quitter",
            Action::Undo => "Annuler",
            Action::Redo => "Rétablir",
            Action::ChooseAll => "Tout sélectionner",
            Action::ChooseNone => "Ne rien sélectionner",
            Action::Invert => "Inverser la sélection",
            Action::Linked => "Étendre à la pièce entière",
            Action::Duplicate => "Dupliquer la sélection",
            Action::Remove => "Supprimer la sélection",
            Action::Mirror(0) => "Refléter de l'autre côté, gauche et droite",
            Action::Mirror(1) => "Refléter de l'autre côté, haut et bas",
            Action::Mirror(_) => "Refléter de l'autre côté, devant et derrière",
            Action::Frame => "Cadrer",
            Action::Face(side) => side.name(),
            Action::Flatten => "Sans perspective",
            Action::Floor => "Quadrillage",
            Action::Timeline => "Animations",
            Action::Play => "Lire ou arrêter l'animation",
            Action::Hold => "Poser une clé",
            Action::Take(tool) => tool.name(),
            Action::Grow => "Agrandir le pinceau",
            Action::Shrink => "Réduire le pinceau",
            Action::Keys => "Raccourcis",
        }
    }

    /// Ces actions remplacent le document.
    fn loses_document(self) -> bool {
        matches!(self, Action::New | Action::Open | Action::Quit)
    }

    pub fn shortcut(self) -> Option<KeyboardShortcut> {
        let key = |key| Some(KeyboardShortcut::new(Modifiers::NONE, key));
        let command = |key| Some(KeyboardShortcut::new(Modifiers::COMMAND, key));
        let shifted = |key| Some(KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, key));
        match self {
            Action::New => command(Key::N),
            Action::Open => command(Key::O),
            Action::Import => command(Key::I),
            Action::Save => command(Key::S),
            Action::SaveAs => shifted(Key::S),
            Action::Quit => command(Key::Q),
            Action::Undo => command(Key::Z),
            Action::Redo => command(Key::Y),
            Action::ChooseAll => command(Key::A),
            Action::ChooseNone => key(Key::Escape),
            Action::Invert => shifted(Key::I),
            Action::Linked => key(Key::L),
            Action::Duplicate => command(Key::D),
            Action::Remove => key(Key::Delete),
            Action::Mirror(_) => None,
            Action::Frame => key(Key::F),
            Action::Face(Side::Front) => key(Key::Num1),
            Action::Face(Side::Back) => key(Key::Num2),
            Action::Face(Side::Left) => key(Key::Num3),
            Action::Face(Side::Right) => key(Key::Num4),
            Action::Face(Side::Top) => key(Key::Num5),
            Action::Face(Side::Bottom) => key(Key::Num6),
            Action::Flatten => key(Key::O),
            Action::Floor => key(Key::G),
            Action::Timeline => key(Key::T),
            Action::Play => key(Key::Space),
            Action::Hold => key(Key::K),
            Action::Take(tool) => key(tool.key()),
            Action::Grow => key(Key::Plus),
            Action::Shrink => key(Key::Minus),
            Action::Keys => key(Key::F1),
        }
    }

    /// Toutes les actions qui ont un raccourci. Les plus précis d'abord : egui accepte une
    /// combinaison plus longue que celle demandée.
    pub fn with_shortcuts() -> Vec<(Action, KeyboardShortcut)> {
        let mut all = vec![
            Action::SaveAs,
            Action::Invert,
            Action::New,
            Action::Open,
            Action::Import,
            Action::Save,
            Action::Quit,
            Action::Undo,
            Action::Redo,
            Action::ChooseAll,
            Action::Duplicate,
            Action::ChooseNone,
            Action::Linked,
            Action::Remove,
            Action::Frame,
            Action::Flatten,
            Action::Floor,
            Action::Timeline,
            Action::Play,
            Action::Hold,
            Action::Grow,
            Action::Shrink,
            Action::Keys,
        ];
        all.extend(Side::ALL.map(Action::Face));
        all.extend(Tool::ALL.map(Action::Take));
        all.into_iter().filter_map(|action| Some((action, action.shortcut()?))).collect()
    }
}

enum Done {
    Opened(PathBuf, Result<Box<Document>, String>),
    Rescued(PathBuf, Result<Box<Document>, String>),
    Imported(String, Result<(Box<Model>, Vec<String>), String>),
    Saved(PathBuf, u64, Result<(), String>),
}

/// Travail mené sur un autre fil, pour ne pas figer l'interface.
struct Job {
    label: String,
    /// Rien d'autre ne doit être fait en attendant.
    is_blocking: bool,
    receiver: Receiver<Done>,
    /// À faire une fois le travail réussi.
    after: Option<Action>,
}

/// L'éditeur entier, sans la fenêtre ni le GPU.
pub struct Editor {
    pub document: Document,
    pub view: View,
    pub tool: Tool,
    pub ink: Ink,
    pub brush: Brush,
    pub choices: Choices,
    pub palette: Vec<[u8; 3]>,
    pub light: Light,
    pub floor: bool,
    pub timeline: Timeline,
    pub dialog: Option<Dialog>,
    pub notice: Option<Notice>,
    pub draft: Option<Draft>,
    /// Groupe dont on change le nom.
    pub renaming: Option<u16>,
    pub is_closing: bool,
    /// Taille demandée pour l'image du modèle, en pixels.
    pub canvas: (u32, u32),
    pub time: f64,
    pub(crate) gesture: Option<Gesture>,
    job: Option<Job>,
    rescue: Option<Rescue>,
}

impl std::fmt::Debug for Editor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Editor").field("tool", &self.tool).finish_non_exhaustive()
    }
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            document: Document::default(),
            view: View::default(),
            tool: Tool::default(),
            ink: Ink { color: [240, 112, 52], size: 0.03, shape: 0, material: 0, group: 0 },
            brush: Brush {
                radius: 0.12,
                hardness: 0.5,
                strength: 0.6,
                rise: 0.0,
                symmetry: [false; 3],
            },
            choices: Choices {
                cubes: CubeAct::Add,
                cube: 0.1,
                cube_side: 1,
                reach: Reach::Brush,
                is_through: true,
                volume: Volume { solid: Solid::Cuboid, size: Vec3::splat(0.5), is_sunk: false },
                dressing: Dressing { material: true, shape: false, size: false },
                relief: Relief::Raise,
                mode: Mode::Move,
            },
            palette: START_PALETTE.to_vec(),
            light: Light::default(),
            floor: true,
            timeline: Timeline::default(),
            dialog: None,
            notice: None,
            draft: None,
            renaming: None,
            is_closing: false,
            canvas: (1, 1),
            time: 0.0,
            gesture: None,
            job: None,
            rescue: None,
        }
    }
}

impl Editor {
    pub fn poses(&self) -> Vec<Affine3A> {
        self.timeline.poses(self.document.frame())
    }

    pub fn title(&self) -> String {
        let name = self.document.path.as_deref().and_then(Path::file_name);
        let name = name.map_or("sans titre".into(), |name| name.to_string_lossy());
        let mark = if self.document.is_modified() { "*" } else { "" };
        format!("{name}{mark} - DotEngine")
    }

    pub fn say(&mut self, text: impl Into<String>) {
        let until = self.time + NOTICE_TIME;
        self.notice = Some(Notice { text: text.into(), is_error: false, until });
    }

    pub fn complain(&mut self, text: impl Into<String>) {
        let until = self.time + NOTICE_TIME * 1.6;
        self.notice = Some(Notice { text: text.into(), is_error: true, until });
    }

    /// Travail en cours, et s'il faut l'attendre.
    pub fn busy(&self) -> Option<(&str, bool)> {
        self.job.as_ref().map(|job| (job.label.as_str(), job.is_blocking))
    }

    pub fn act(&mut self, action: Action) {
        // Un enregistrement en cours doit se terminer sur le document dont il vient.
        if action.loses_document()
            && let Some(job) = self.job.as_mut().filter(|job| !job.is_blocking)
        {
            job.after = Some(action);
            return;
        }
        if action.loses_document() && self.document.is_modified() {
            self.dialog = Some(Dialog::Unsaved(action));
            return;
        }
        self.act_anyway(action);
    }

    /// Garde désormais une copie de secours dans ce dossier, et propose celle qui y attendrait.
    pub fn guard(&mut self, folder: &Path) {
        self.rescue = Rescue::start(folder).ok();
        let orphan = self.rescue.as_ref().and_then(Rescue::orphan);
        if let Some((path, age)) = orphan {
            self.dialog = Some(Dialog::Rescue(path, age));
        }
    }

    /// Met à jour la copie de secours. Rend l'attente avant la prochaine fois, en secondes.
    pub fn keep_safe(&mut self) -> Option<f64> {
        let rescue = self.rescue.as_mut().filter(|_| self.gesture.is_none())?;
        rescue.tick(&self.document, self.time)
    }

    /// Reprend une copie de secours, ou l'efface.
    pub fn answer_rescue(&mut self, path: PathBuf, is_wanted: bool) {
        self.dialog = None;
        if !is_wanted {
            return rescue::discard(&path);
        }
        self.start("Reprise du modèle".into(), true, None, move || {
            let model = Model::load(&path).map_err(|error| error.to_string());
            Done::Rescued(path, model.map(|model| Box::new(Document::new(model))))
        });
    }

    /// Dernière chose à faire quand l'éditeur se ferme normalement.
    pub fn close(&mut self) {
        if let Some(rescue) = self.rescue.take() {
            rescue.close();
        }
    }

    /// Répond à « voulez-vous enregistrer ? ».
    pub fn answer_unsaved(&mut self, action: Action, saves: bool) {
        self.dialog = None;
        if saves {
            self.save(Some(action));
        } else {
            self.act_anyway(action);
        }
    }

    fn act_anyway(&mut self, action: Action) {
        let poses = self.poses();
        let document = &mut self.document;
        match action {
            Action::New => self.show_document(Document::default()),
            Action::Open => self.browse(Purpose::Open, None),
            Action::Import => self.browse(Purpose::Import, None),
            Action::Save => self.save(None),
            Action::SaveAs => self.browse(Purpose::Save, None),
            Action::Quit => self.is_closing = true,
            Action::Undo => {
                document.undo();
            }
            Action::Redo => {
                document.redo();
            }
            Action::ChooseAll => {
                tools::choose_all(document, true);
            }
            Action::ChooseNone => {
                tools::choose_all(document, false);
            }
            Action::Invert => {
                tools::invert_chosen(document);
            }
            Action::Linked => {
                tools::choose_linked(document);
            }
            Action::Duplicate => {
                if tools::duplicate_chosen(document) > 0 {
                    self.tool = Tool::Move;
                }
            }
            Action::Remove => {
                if !(self.timeline.is_open && self.timeline.remove_key(document)) {
                    tools::remove_chosen(document);
                }
            }
            Action::Mirror(axis) => {
                tools::mirror_copy(document, &poses, axis);
            }
            Action::Frame => self.frame_all(),
            Action::Face(side) => self.view.face(side),
            Action::Flatten => self.view.flat = !self.view.flat,
            Action::Floor => self.floor = !self.floor,
            Action::Timeline => self.timeline.is_open = !self.timeline.is_open,
            Action::Play => {
                if self.timeline.is_animating(document.frame()) {
                    self.timeline.is_playing = !self.timeline.is_playing;
                }
            }
            Action::Hold => {
                if self.timeline.is_animating(document.frame()) {
                    self.timeline.hold(document, self.ink.group);
                }
            }
            Action::Take(tool) => self.tool = tool,
            Action::Grow => self.resize_brush(1.15),
            Action::Shrink => self.resize_brush(1.0 / 1.15),
            Action::Keys => self.dialog = Some(Dialog::Keys),
        }
        self.settle();
    }

    pub fn resize_brush(&mut self, factor: f32) {
        self.brush.radius = (self.brush.radius * factor).clamp(1.0e-4, 1.0e4);
    }

    fn browse(&mut self, purpose: Purpose, after: Option<Action>) {
        let browser = Browser::new(purpose, self.document.path.as_deref());
        self.dialog = Some(Dialog::Files(Box::new(browser), after));
    }

    /// Suite donnée au choix d'un fichier.
    pub fn answer_files(&mut self, answer: Answer) {
        let Some(Dialog::Files(browser, after)) = self.dialog.take() else { return };
        let Answer::Pick(path) = answer else { return };
        match browser.purpose {
            Purpose::Open => self.open(path),
            Purpose::Import => self.import(path, browser.options),
            Purpose::Save => self.save_to(path, after),
        }
    }

    /// Ouvre ou importe un fichier d'après son extension.
    pub fn receive(&mut self, path: PathBuf) {
        let is_model =
            path.extension().is_some_and(|end| end.eq_ignore_ascii_case(dot_format::EXTENSION));
        if !is_model {
            self.import(path, Options { ground: true, ..Options::default() });
        } else if self.document.is_modified() {
            self.complain("Enregistrez ou annulez vos changements avant d'ouvrir un autre modèle");
        } else {
            self.open(path);
        }
    }

    fn start(
        &mut self,
        label: String,
        is_blocking: bool,
        after: Option<Action>,
        work: impl FnOnce() -> Done + Send + 'static,
    ) {
        if self.job.is_some() {
            self.complain("Un autre travail est en cours");
            return;
        }
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            // L'éditeur peut avoir été fermé entre-temps.
            let _ = sender.send(work());
        });
        self.job = Some(Job { label, is_blocking, receiver, after });
    }

    pub fn open(&mut self, path: PathBuf) {
        self.start(format!("Ouverture de {}", name_of(&path)), true, None, move || {
            let model = Model::load(&path).map_err(|error| error.to_string());
            let document = model.map(|model| {
                let mut document = Document::new(model);
                document.path = Some(path.clone());
                Box::new(document)
            });
            Done::Opened(path, document)
        });
    }

    pub fn import(&mut self, path: PathBuf, options: Options) {
        self.start(format!("Import de {}", name_of(&path)), true, None, move || {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let result = dot_import::import(&path, &options);
            let result = result.map(|done| (Box::new(done.model), done.warnings));
            Done::Imported(name, result.map_err(|error| error.to_string()))
        });
    }

    fn save(&mut self, after: Option<Action>) {
        match self.document.path.clone() {
            Some(path) => self.save_to(path, after),
            None => self.browse(Purpose::Save, after),
        }
    }

    fn save_to(&mut self, path: PathBuf, after: Option<Action>) {
        self.document.commit();
        let state = self.document.state().clone();
        self.start(format!("Enregistrement de {}", name_of(&path)), false, after, move || {
            let saved = state.to_model().save(&path).map_err(|error| error.to_string());
            Done::Saved(path, state.id(), saved)
        });
    }

    /// Recueille le travail terminé. Rend vrai s'il y en a encore en cours.
    pub fn poll(&mut self) -> bool {
        let Some(job) = &self.job else { return false };
        let done = match job.receiver.try_recv() {
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => None,
            Ok(done) => Some(done),
        };
        let after = self.job.take().and_then(|job| job.after);
        match done {
            None => self.complain("Le travail s'est interrompu : ce fichier est peut-être abîmé"),
            Some(Done::Opened(_, Ok(document))) => self.show_document(*document),
            Some(Done::Rescued(path, Ok(mut document))) => {
                document.mark_saved(u64::MAX);
                self.show_document(*document);
                if let Some(rescue) = &mut self.rescue {
                    rescue.adopt(path);
                }
                self.say("Modèle repris. Il reste à l'enregistrer");
            }
            Some(Done::Opened(path, Err(error)) | Done::Rescued(path, Err(error))) => {
                self.complain(format!("{} : {error}", name_of(&path)));
            }
            Some(Done::Imported(name, Ok((model, warnings)))) => {
                self.adopt(&name, *model, warnings)
            }
            Some(Done::Imported(name, Err(error))) => self.complain(format!("{name} : {error}")),
            Some(Done::Saved(path, id, Ok(()))) => {
                self.say(format!("Enregistré dans {}", path.display()));
                self.document.path = Some(path);
                self.document.mark_saved(id);
                if let Some(action) = after {
                    self.act(action);
                }
            }
            Some(Done::Saved(path, _, Err(error))) => {
                self.complain(format!("{} : {error}", name_of(&path)));
            }
        }
        false
    }

    fn adopt(&mut self, name: &str, model: Model, warnings: Vec<String>) {
        let count = model.dots.len();
        let is_first = self.document.state().is_empty() && !self.document.is_modified();
        if is_first {
            self.show_document(Document::new(model));
            self.document.edit_frame(|frame| {
                if let Some(root) = frame.groups.first_mut() {
                    root.name = name.to_owned();
                }
            });
        } else {
            match self.document.merge(name, model) {
                Some(group) => self.ink.group = group,
                None => return self.complain("Trop de groupes ou de matières pour tout réunir"),
            }
        }
        match warnings.first() {
            Some(warning) => self.complain(format!("{name} : {warning}")),
            None => self.say(format!("{name} : {} points ajoutés", spaced(count))),
        }
    }

    pub fn show_document(&mut self, document: Document) {
        self.document = document;
        self.gesture = None;
        self.draft = None;
        self.timeline = Timeline::opened(self.timeline.is_open);
        (self.ink.group, self.ink.material) = (0, 0);
        self.suit();
        self.frame_all();
        self.view.arrive();
    }

    /// Accorde les réglages à la taille du modèle.
    fn suit(&mut self) {
        let mut sizes: Vec<f32> = self.document.state().dots().map(|(dot, _)| dot.size).collect();
        if sizes.is_empty() {
            let fresh = Self::default();
            (self.ink.size, self.brush.radius) = (fresh.ink.size, fresh.brush.radius);
            return;
        }
        let middle = sizes.len() / 2;
        self.ink.size = *sizes.select_nth_unstable_by(middle, f32::total_cmp).1;
        if let Some((low, high)) = self.extent() {
            self.brush.radius = (low.distance(high) * 0.04).max(self.ink.size);
            self.choices.volume.size = Vec3::splat(round_length(low.distance(high) * 0.2));
        }
    }

    /// Boîte qui contient tous les points visibles, posés.
    pub fn extent(&self) -> Option<(Vec3, Vec3)> {
        let (state, poses) = (self.document.state(), self.poses());
        let has_chosen = state.chosen() > 0;
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for (key, chunk) in state.chunks.iter().filter(|(key, _)| state.is_shown(key.0)) {
            let pose = &poses[usize::from(key.0)];
            for (dot, chosen) in chunk.iter() {
                if chosen || !has_chosen {
                    let place = pose.transform_point3(dot.position.into());
                    (low, high) = (low.min(place), high.max(place));
                }
            }
        }
        (low.x <= high.x).then_some((low, high))
    }

    fn frame_all(&mut self) {
        match self.extent() {
            Some((low, high)) => self.view.frame(low, high),
            None => self.view.reset(),
        }
    }

    /// Ramène les choix de l'interface dans ce que le document contient encore.
    pub fn settle(&mut self) {
        let frame = self.document.frame();
        self.ink.group = self.ink.group.min(frame.groups.len() as u16 - 1);
        self.ink.material = self.ink.material.min((frame.materials.len() - 1) as u8);
        if self.timeline.clip >= frame.clips.len() {
            (self.timeline.clip, self.timeline.is_playing) = (0, false);
            self.timeline.key = None;
        }
        let rule = frame.materials[usize::from(self.ink.material)].rule.as_ref();
        let is_current =
            |draft: &Draft| draft.material == self.ink.material && draft.known.as_ref() == rule;
        if !self.draft.as_ref().is_some_and(is_current) {
            self.draft = None;
        }
    }

    pub fn material(&self) -> &Material {
        &self.document.frame().materials[usize::from(self.ink.material)]
    }

    pub fn group(&self) -> &Group {
        &self.document.frame().groups[usize::from(self.ink.group)]
    }

    /// Reprend l'aspect d'un point.
    pub fn sample(&mut self, dot: &Dot) {
        let [red, green, blue, _] = dot.color;
        self.ink.color = [red, green, blue];
        self.ink.material = dot.material;
        self.remember_color();
    }

    /// Garde la couleur actuelle en tête de la palette.
    pub fn remember_color(&mut self) {
        let color = self.ink.color;
        if !self.palette.contains(&color) {
            self.palette.insert(0, color);
            self.palette.truncate(48);
        }
    }

    /// Endroit autour duquel les poignées agissent.
    pub fn pivot(&self, poses: &[Affine3A]) -> Vec3 {
        tools::chosen_centre(self.document.state(), poses).unwrap_or_else(|| {
            let group = usize::from(self.ink.group);
            poses[group].transform_point3(self.group().pivot.into())
        })
    }

    /// Applique un mouvement à la sélection, ou au groupe actif s'il n'y en a pas.
    pub fn shift(&mut self, shift: &Shift) {
        let poses = self.poses();
        if self.document.state().chosen() > 0 {
            tools::shift_chosen(&mut self.document, &poses, shift);
            return;
        }
        let index = usize::from(self.ink.group);
        let group = self.group();
        let parent = group.parent.map_or(Affine3A::IDENTITY, |parent| poses[usize::from(parent)]);
        let joint = self.timeline.joints(self.document.frame())[index];
        let joint = moved_joint(group, &joint, &parent, shift);
        self.set_joint(joint);
    }

    /// Change la pose du groupe actif, à l'instant affiché si une animation est ouverte.
    pub fn set_joint(&mut self, joint: Joint) {
        let group = self.ink.group;
        if self.timeline.is_animating(self.document.frame()) {
            self.timeline.record(&mut self.document, group, &joint);
        } else {
            self.document.edit_frame(|frame| {
                let group = &mut frame.groups[usize::from(group)];
                group.translation = joint.translation.into();
                group.rotation = joint.rotation.into();
                group.scale = joint.scale;
            });
        }
    }

    /// Déplace le pivot du groupe actif sans que rien ne bouge à l'écran.
    pub fn set_pivot(&mut self, pivot: Vec3) {
        let index = usize::from(self.ink.group);
        self.document.edit_frame(|frame| {
            let group = &mut frame.groups[index];
            let joint = Joint::rest(group);
            let step = pivot - Vec3::from(group.pivot);
            let translation = joint.translation + joint.rotation * step * joint.scale - step;
            (group.pivot, group.translation) = (pivot.into(), translation.into());
        });
    }

    /// Centre des points d'un groupe, dans son repère.
    pub fn middle_of(&self, group: u16) -> Option<Vec3> {
        let state = self.document.state();
        let chunks = state.chunks.iter().filter(|(key, _)| key.0 == group);
        let (low, high) = chunks
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), (_, c)| {
                (low.min(c.low), high.max(c.high))
            });
        (low.x <= high.x).then(|| (low + high) * 0.5)
    }
}

/// Réglage d'un groupe après un mouvement exprimé dans le monde.
pub fn moved_joint(group: &Group, joint: &Joint, parent: &Affine3A, shift: &Shift) -> Joint {
    let pivot = Vec3::from(group.pivot);
    let place = parent.transform_point3(pivot + joint.translation);
    let moved = shift.centre + shift.turn * (place - shift.centre) * shift.scale + shift.offset;
    let (_, turn, _) = parent.to_scale_rotation_translation();
    Joint {
        translation: parent.inverse().transform_point3(moved) - pivot,
        rotation: (turn.inverse() * shift.turn * turn * joint.rotation).normalize(),
        scale: joint.scale * shift.scale,
    }
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// Longueur ronde voisine : un chiffre significatif.
fn round_length(length: f32) -> f32 {
    let unit = 10f32.powf(length.max(1.0e-4).log10().floor());
    (length / unit).round() * unit
}

/// Nombre dont les milliers sont séparés.
pub fn spaced(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() * 2);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push('\u{202f}');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dot_core::Joint;
    use dot_core::pose::{pose_matrices, rest_joints};
    use dot_format::{Dot, Group, Model};
    use glam::{Affine3A, Quat, Vec3};

    use super::{Action, Editor, moved_joint, spaced};
    use crate::document::Document;
    use crate::tools::Shift;

    fn arm() -> Model {
        let mut model =
            Model::from_dots(vec![Dot::new([1.0, 2.0, 0.5], 0.1, [9; 4]).with_group(1)]);
        model.groups[0].rotation = Quat::from_rotation_z(0.8).to_array();
        model.groups[0].scale = 1.5;
        model.groups[0].pivot = [0.3, 0.0, 0.0];
        model.groups.push(Group {
            parent: Some(0),
            pivot: [1.0, 1.0, 0.0],
            rotation: Quat::from_rotation_y(-0.4).to_array(),
            ..Group::new("bras")
        });
        model
    }

    fn close(a: Affine3A, b: Affine3A) -> bool {
        a.abs_diff_eq(b, 1.0e-5)
    }

    #[test]
    fn un_mouvement_du_monde_se_retrouve_dans_le_groupe() {
        let model = arm();
        let before = pose_matrices(&model.groups, &rest_joints(&model.groups));
        let shift = Shift {
            centre: Vec3::new(0.5, -1.0, 2.0),
            offset: Vec3::new(0.1, 0.2, 0.3),
            turn: Quat::from_rotation_x(0.9),
            scale: 0.7,
        };
        let group = &model.groups[1];
        let joint = moved_joint(group, &Joint::rest(group), &before[0], &shift);
        let mut joints = rest_joints(&model.groups);
        joints[1] = joint;
        let after = pose_matrices(&model.groups, &joints)[1];
        let world = Affine3A::from_translation(shift.centre + shift.offset)
            * Affine3A::from_scale_rotation_translation(Vec3::splat(0.7), shift.turn, Vec3::ZERO)
            * Affine3A::from_translation(-shift.centre);
        assert!(close(after, world * before[1]));
    }

    #[test]
    fn changer_de_pivot_ne_deplace_rien() {
        let mut editor = Editor::default();
        editor.show_document(Document::new(arm()));
        editor.ink.group = 1;
        let before = editor.poses();
        editor.set_pivot(Vec3::new(-2.0, 0.5, 3.0));
        assert_eq!(editor.group().pivot, [-2.0, 0.5, 3.0]);
        assert!(editor.poses().iter().zip(before).all(|(new, old)| close(*new, old)));
    }

    #[test]
    fn chaque_raccourci_ne_sert_qu_une_fois() {
        let all = Action::with_shortcuts();
        for (index, (action, shortcut)) in all.iter().enumerate() {
            let twin = all[..index].iter().find(|(_, other)| other == shortcut);
            assert!(twin.is_none(), "{action:?} et {twin:?}");
        }
    }

    #[test]
    fn les_milliers_sont_separes() {
        assert_eq!(spaced(7), "7");
        assert_eq!(spaced(1_234_567), "1\u{202f}234\u{202f}567");
    }
}
