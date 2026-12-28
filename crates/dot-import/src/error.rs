use std::io;

pub type Result<T, E = ImportError> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ImportError {
    #[error("accès au fichier impossible : {0}")]
    Io(#[from] io::Error),
    #[error("format de fichier inconnu")]
    UnknownFormat,
    #[error("fichier invalide : {0}")]
    Invalid(String),
    #[error("ligne {line} : {message}")]
    Text { line: usize, message: &'static str },
    #[error("description glTF illisible : {0}")]
    Json(#[from] serde_json::Error),
    #[error("ce fichier exige l'extension {0}, qui n'est pas prise en charge")]
    Extension(String),
    #[error("image illisible : {0}")]
    Image(#[from] image::ImageError),
    #[error("{what} : {value} dépasse la limite de {max}")]
    Limit { what: &'static str, value: u64, max: u64 },
    #[error("ce fichier ne contient rien à convertir en points")]
    Empty,
    #[error("chemin refusé, il sort du dossier du modèle : {0}")]
    Outside(String),
    #[error(transparent)]
    Format(#[from] dot_format::FormatError),
}

pub(crate) fn invalid(message: impl Into<String>) -> ImportError {
    ImportError::Invalid(message.into())
}

pub(crate) fn check_limit(what: &'static str, value: u64, max: u64) -> Result<()> {
    if value > max { Err(ImportError::Limit { what, value, max }) } else { Ok(()) }
}
