//! Copie de secours du modèle, pour qu'un plantage ou une coupure ne fasse rien perdre.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::document::Document;

/// Attente entre deux copies, en secondes.
const PERIOD: f64 = 60.0;
/// Part du temps que les copies d'un très gros modèle peuvent prendre.
const EFFORT: f64 = 0.05;
const LOCK: &str = "verrou";

/// Copie de secours de cet éditeur. Un verrou, relâché même par un plantage, la distingue de celles
/// que plus personne n'utilise.
#[derive(Debug)]
pub struct Rescue {
    file: PathBuf,
    lock: File,
    /// État du document contenu dans la copie.
    written: Option<u64>,
    due: Option<f64>,
    work: Option<(u64, JoinHandle<Option<Duration>>)>,
    /// Copie reprise d'un autre éditeur, inutile dès que celle-ci existe.
    adopted: Option<PathBuf>,
}

impl Rescue {
    pub fn start(folder: &Path) -> io::Result<Self> {
        create_private(folder)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let name = format!("{}-{}", now.as_nanos(), std::process::id());
        let file = folder.join(name).with_extension(dot_format::EXTENSION);
        let lock = File::create_new(file.with_extension(LOCK))?;
        lock.lock()?;
        Ok(Self { file, lock, written: None, due: None, work: None, adopted: None })
    }

    /// Copie la plus récente laissée par un éditeur disparu, avec son âge.
    pub fn orphan(&self) -> Option<(PathBuf, Duration)> {
        let is_free = |path: &Path| match File::open(path.with_extension(LOCK)) {
            Ok(lock) => lock.try_lock().is_ok(),
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        };
        let entries = fs::read_dir(self.file.parent()?).ok()?;
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|end| end == dot_format::EXTENSION))
            .filter(|path| *path != self.file && is_free(path))
            .filter_map(|path| {
                let age = fs::metadata(&path).ok()?.modified().ok()?.elapsed().unwrap_or_default();
                Some((path, age))
            })
            .min_by_key(|(_, age)| *age)
    }

    pub fn adopt(&mut self, path: PathBuf) {
        self.adopted = Some(path);
    }

    /// Tient la copie à jour. Rend l'attente avant qu'il y ait de nouveau quelque chose à faire.
    pub fn tick(&mut self, document: &Document, time: f64) -> Option<f64> {
        if let Some((id, work)) = self.work.take_if(|(_, work)| work.is_finished()) {
            let spent = work.join().ok().flatten();
            if spent.is_some() {
                self.written = Some(id);
                self.adopted.take().inspect(|path| discard(path));
            }
            let rest = spent.unwrap_or_default().as_secs_f64() / EFFORT;
            self.due = Some(time + rest.max(PERIOD));
        }
        if self.work.is_some() {
            return Some(0.25);
        }
        if !document.is_modified() {
            self.forget();
            return None;
        }
        let state = document.state();
        if self.written == Some(state.id()) {
            return None;
        }
        let due = *self.due.get_or_insert(time + PERIOD);
        if time < due {
            return Some(due - time);
        }
        let (state, file) = (state.clone(), self.file.clone());
        let copy = move || {
            let start = Instant::now();
            state.to_model().save(&file).ok().map(|()| start.elapsed())
        };
        self.work = Some((document.state().id(), std::thread::spawn(copy)));
        Some(0.25)
    }

    fn forget(&mut self) {
        if self.written.take().is_some() {
            let _ = fs::remove_file(&self.file);
        }
        self.adopted.take().inspect(|path| discard(path));
        self.due = None;
    }

    /// À n'appeler que si l'éditeur se ferme normalement.
    pub fn close(mut self) {
        if let Some((id, work)) = self.work.take() {
            let _ = work.join();
            self.written = Some(id);
        }
        self.forget();
        drop(self.lock);
        let _ = fs::remove_file(self.file.with_extension(LOCK));
    }
}

/// Efface une copie et son verrou.
pub fn discard(path: &Path) {
    let _ = fs::remove_file(path);
    let _ = fs::remove_file(path.with_extension(LOCK));
}

/// Un modèle en cours peut être confidentiel : seul son auteur lit la copie.
fn create_private(folder: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(folder)
}

/// Dossier où ce système range ce genre de fichiers.
pub fn folder() -> Option<PathBuf> {
    let variable = |name| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let home = || std::env::home_dir().filter(|home| home.is_absolute());
    let base = if cfg!(windows) {
        variable("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        home().map(|home| home.join("Library/Application Support"))
    } else {
        variable("XDG_STATE_HOME").or_else(|| Some(home()?.join(".local/state")))
    };
    Some(base?.join("dot-editor"))
}

/// Durée en mots, pour situer une copie dans le temps.
pub fn age_text(age: Duration) -> String {
    let minutes = age.as_secs() / 60;
    match minutes {
        0 => "il y a moins d'une minute".into(),
        1..60 => format!("il y a {minutes} min"),
        60..1440 => format!("il y a {} h", minutes / 60),
        _ => format!("il y a {} j", minutes / 1440),
    }
}
