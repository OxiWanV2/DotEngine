use std::fmt;
use std::path::PathBuf;

use dot_audio::SoundError;
use dot_format::FormatError;
use dot_render::RenderError;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EngineError {
    #[error(transparent)]
    Render(#[from] RenderError),
    #[error("modèle « {path} » illisible : {source}", path = path.display())]
    Model { path: PathBuf, source: FormatError },
    #[error("son « {path} » illisible : {source}", path = path.display())]
    Sound { path: PathBuf, source: SoundError },
    #[error("chemin « {} » refusé : il doit rester dans le dossier des ressources", .0.display())]
    Path(PathBuf),
    #[error("fenêtre impossible à ouvrir : {0}")]
    Window(#[from] winit::error::OsError),
    #[error("boucle d'événements interrompue : {0}")]
    EventLoop(#[from] winit::error::EventLoopError),
    #[error("cet écran n'accepte aucun format d'image connu")]
    NoFormat,
}

/// N'importe quelle erreur d'un jeu, affichée en clair quand elle sort de `main`.
pub struct Failure(Box<dyn std::error::Error + Send + Sync>);

impl<E: Into<Box<dyn std::error::Error + Send + Sync>>> From<E> for Failure {
    fn from(error: E) -> Self {
        Self(error.into())
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Debug for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

pub type Result<T, E = EngineError> = std::result::Result<T, E>;
