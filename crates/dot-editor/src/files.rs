//! Choix d'un fichier à ouvrir, à importer ou à enregistrer.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use dot_import::{Density, Kind, Options, Up};
use egui::{Align, Key, Layout, RichText, ScrollArea, TextEdit, Ui};

use crate::theme;

/// Entrées affichées au plus : un dossier peut en contenir des centaines de milliers.
const MOST_ENTRIES: usize = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Open,
    Import,
    Save,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    path: PathBuf,
    name: String,
    is_folder: bool,
    bytes: u64,
}

#[derive(Debug)]
pub struct Browser {
    pub purpose: Purpose,
    folder: PathBuf,
    entries: Vec<Entry>,
    name: String,
    trouble: Option<String>,
    /// Fichier existant qu'il faut accepter de remplacer.
    doubt: Option<PathBuf>,
    pub options: Options,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Cancel,
    Pick(PathBuf),
}

impl Browser {
    pub fn new(purpose: Purpose, from: Option<&Path>) -> Self {
        let home = || std::env::home_dir().filter(|home| home.is_dir());
        let folder = from.and_then(Path::parent).filter(|folder| folder.is_dir());
        let folder = folder.map(Path::to_path_buf).or_else(home).unwrap_or_else(|| "/".into());
        let name = match (purpose, from.and_then(Path::file_name)) {
            (Purpose::Save, Some(name)) => name.to_string_lossy().into_owned(),
            (Purpose::Save, None) => format!("modele.{}", dot_format::EXTENSION),
            _ => String::new(),
        };
        let mut browser = Self {
            purpose,
            folder: PathBuf::new(),
            entries: Vec::new(),
            name,
            trouble: None,
            doubt: None,
            options: Options { ground: true, ..Options::default() },
        };
        browser.enter(folder);
        browser
    }

    fn accepts(&self, path: &Path) -> bool {
        match self.purpose {
            Purpose::Import => Kind::of(path).is_some(),
            _ => {
                path.extension().is_some_and(|end| end.eq_ignore_ascii_case(dot_format::EXTENSION))
            }
        }
    }

    fn enter(&mut self, folder: PathBuf) {
        let listing = match std::fs::read_dir(&folder) {
            Ok(listing) => listing,
            Err(error) => {
                self.trouble = Some(format!("{} : {error}", folder.display()));
                return;
            }
        };
        let mut entries: Vec<Entry> = listing
            .flatten()
            .filter_map(|entry| {
                let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
                // Suit les liens : un raccourci vers un dossier s'ouvre comme un dossier.
                let about = std::fs::metadata(&path).ok()?;
                let is_kept = !name.starts_with('.') && (about.is_dir() || self.accepts(&path));
                let (is_folder, bytes) = (about.is_dir(), about.len());
                is_kept.then_some(Entry { path, name, is_folder, bytes })
            })
            .take(MOST_ENTRIES)
            .collect();
        entries.sort_by(|a, b| b.is_folder.cmp(&a.is_folder).then(by_name(&a.name, &b.name)));
        (self.folder, self.entries) = (folder, entries);
        (self.trouble, self.doubt) = (None, None);
    }

    /// Fichier désigné par le nom saisi, avec l'extension du moteur quand on enregistre.
    fn target(&self) -> Option<PathBuf> {
        let name = self.name.trim();
        if name.is_empty() {
            return None;
        }
        let path = self.folder.join(name);
        Some(if self.purpose == Purpose::Save && !self.accepts(&path) {
            let mut whole = path.into_os_string();
            whole.push(".");
            whole.push(dot_format::EXTENSION);
            whole.into()
        } else {
            path
        })
    }

    fn confirm(&mut self) -> Option<Answer> {
        let path = self.target()?;
        if path.is_dir() {
            self.name.clear();
            self.enter(path);
            return None;
        }
        if self.purpose == Purpose::Save {
            if path.exists() && self.doubt.as_ref() != Some(&path) {
                self.doubt = Some(path);
                return None;
            }
        } else if !path.is_file() {
            self.trouble = Some(format!("« {} » n'existe pas", self.name.trim()));
            return None;
        } else if !self.accepts(&path) {
            self.trouble = Some("ce type de fichier n'est pas pris en charge".into());
            return None;
        }
        Some(Answer::Pick(path))
    }

    pub fn show(&mut self, ui: &mut Ui) -> Option<Answer> {
        ui.set_width(620.0);
        let title = match self.purpose {
            Purpose::Open => "Ouvrir un modèle",
            Purpose::Import => "Importer un modèle, un nuage de points, des voxels ou une image",
            Purpose::Save => "Enregistrer le modèle",
        };
        ui.label(RichText::new(title).size(16.0).strong());
        ui.add_space(4.0);
        let mut destination = None;
        ui.horizontal(|ui| {
            if ui.button("Dossier parent").clicked() {
                destination = self.folder.parent().map(Path::to_path_buf);
            }
            if ui.button("Accueil").clicked() {
                destination = std::env::home_dir();
            }
            ui.label(RichText::new(self.folder.to_string_lossy()).color(theme::FAINT));
        });
        let mut answer = None;
        egui::Frame::new().fill(theme::DEEP).corner_radius(4.0).inner_margin(6.0).show(ui, |ui| {
            let height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
            let list = ScrollArea::vertical().auto_shrink(false).max_height(300.0);
            list.show_rows(ui, height, self.entries.len().max(1), |ui, rows| {
                if self.entries.is_empty() {
                    ui.weak("Rien à afficher dans ce dossier");
                }
                for index in rows {
                    let Some(entry) = self.entries.get(index) else { continue };
                    let is_chosen = !entry.is_folder && entry.name == self.name;
                    let response = row(ui, entry, is_chosen);
                    if entry.is_folder && response.clicked() {
                        destination = Some(entry.path.clone());
                    } else if response.clicked() {
                        self.name.clone_from(&entry.name);
                        (self.trouble, self.doubt) = (None, None);
                    }
                    if !entry.is_folder && response.double_clicked() {
                        answer = Some(());
                    }
                }
            });
        });
        if self.purpose == Purpose::Import {
            self.show_options(ui);
        }
        ui.horizontal(|ui| {
            ui.label("Nom");
            let field = ui.add(TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY));
            if field.changed() {
                (self.trouble, self.doubt) = (None, None);
            }
            if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                answer = Some(());
            }
        });
        if let Some(trouble) = &self.trouble {
            ui.colored_label(theme::ERROR, trouble);
        }
        if let Some(doubt) = &self.doubt {
            let name = doubt.file_name().unwrap_or_default().to_string_lossy();
            ui.colored_label(theme::ACCENT, format!("« {name} » existe déjà. Le remplacer ?"));
        }
        let mut outcome = None;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = match self.purpose {
                _ if self.doubt.is_some() => "Remplacer",
                Purpose::Open => "Ouvrir",
                Purpose::Import => "Importer",
                Purpose::Save => "Enregistrer",
            };
            if ui.add_enabled(!self.name.trim().is_empty(), egui::Button::new(label)).clicked() {
                answer = Some(());
            }
            if ui.button("Annuler").clicked() {
                outcome = Some(Answer::Cancel);
            }
        });
        if let Some(folder) = destination {
            self.enter(folder);
        }
        if answer.is_some() {
            outcome = self.confirm().or(outcome);
        }
        outcome
    }

    fn show_options(&mut self, ui: &mut Ui) {
        let options = &mut self.options;
        let kind = Kind::of(Path::new(&self.name));
        ui.horizontal(|ui| {
            let mut is_free = options.density.is_none();
            ui.checkbox(&mut is_free, "Quantité automatique")
                .on_hover_text("Décoché, le nombre de points est celui demandé");
            let mut count = match options.density {
                Some(Density::Count(count)) => count,
                _ => 200_000,
            };
            ui.add_enabled(
                !is_free,
                egui::DragValue::new(&mut count)
                    .range(100..=20_000_000)
                    .speed(2000)
                    .suffix(" points"),
            );
            options.density = (!is_free).then_some(Density::Count(count));
            ui.checkbox(&mut options.ground, "Poser au sol");
        });
        ui.horizontal(|ui| {
            ui.label("Échelle");
            ui.add(egui::DragValue::new(&mut options.scale).range(1.0e-4..=1.0e4).speed(0.01));
            ui.label("Haut du fichier");
            for (up, name) in [(Up::Y, "Y"), (Up::Z, "Z"), (Up::MinusY, "-Y")] {
                ui.selectable_value(&mut options.up, up, name);
            }
            if matches!(kind, Some(Kind::Voxels | Kind::Picture | Kind::Heights)) {
                ui.label("Côté d'une case");
                let cell = egui::DragValue::new(&mut options.cell);
                ui.add(cell.range(1.0e-4..=100.0).speed(0.005).suffix(" m"));
            }
        });
    }
}

fn row(ui: &mut Ui, entry: &Entry, is_chosen: bool) -> egui::Response {
    let label = if entry.is_folder { format!("{}/", entry.name) } else { entry.name.clone() };
    let mut text = RichText::new(label);
    if entry.is_folder {
        text = text.color(theme::ACCENT);
    }
    let right = if entry.is_folder { String::new() } else { size_text(entry.bytes) };
    let button = egui::Button::selectable(is_chosen, text)
        .right_text(RichText::new(right).color(theme::FAINT))
        .min_size(egui::vec2(ui.available_width(), 0.0));
    ui.add(button)
}

fn size_text(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} o"),
        1024..1_048_576 => format!("{:.0} Kio", bytes as f64 / 1024.0),
        _ => format!("{:.1} Mio", bytes as f64 / 1_048_576.0),
    }
}

/// Ordre alphabétique sans tenir compte des majuscules, les nombres rangés par valeur.
fn by_name(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (left.peek().copied(), right.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let number = |chars: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut value = 0u64;
                    while let Some(digit) = chars.peek().and_then(|c| c.to_digit(10)) {
                        value = value.saturating_mul(10).saturating_add(digit.into());
                        chars.next();
                    }
                    value
                };
                let order = number(&mut left).cmp(&number(&mut right));
                if order.is_ne() {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order.is_ne() {
                    return order;
                }
                left.next();
                right.next();
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::cmp::Ordering;
    use std::path::Path;

    use super::{Answer, Browser, Purpose, by_name};

    #[test]
    fn les_noms_se_rangent_comme_on_les_lit() {
        assert_eq!(by_name("mur 2", "mur 10"), Ordering::Less);
        assert_eq!(by_name("Arbre", "arbuste"), Ordering::Less);
        assert_eq!(by_name("a", "a"), Ordering::Equal);
        assert_ne!(by_name("a1", "a01"), Ordering::Equal);
    }

    #[test]
    fn remplacer_un_fichier_demande_un_accord() {
        let folder = std::env::temp_dir().join(format!("dot-editor-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let old = folder.join("maison.dotm");
        std::fs::write(&old, b"x").unwrap();
        let mut browser = Browser::new(Purpose::Save, Some(&old));
        assert_eq!(browser.name, "maison.dotm");
        assert_eq!(browser.confirm(), None);
        assert_eq!(browser.confirm(), Some(Answer::Pick(old)));

        browser.name = "neuf".into();
        assert_eq!(browser.confirm(), Some(Answer::Pick(folder.join("neuf.dotm"))));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn un_fichier_absent_ou_inconnu_est_refuse() {
        let mut browser = Browser::new(Purpose::Open, Some(Path::new("/nulle/part.dotm")));
        for name in ["absent.dotm", "", "   "] {
            browser.name = name.into();
            assert_eq!(browser.confirm(), None);
        }
    }
}
