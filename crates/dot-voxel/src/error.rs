use std::io;

use dot_format::FormatError;
use dot_material::MaterialError;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum VoxelError {
    #[error("{0} sortes de blocs, pour un maximum de {max}", max = crate::MAX_KINDS)]
    TooManyKinds(usize),
    #[error("nom de bloc refusé : « {0} »")]
    Name(String),
    #[error("deux sortes de blocs s'appellent « {0} »")]
    Duplicate(String),
    #[error("les blocs utilisent trop de {0} différentes")]
    TooMany(&'static str),
    #[error("bloc « {name} » : {source}")]
    Model { name: String, source: FormatError },
    #[error(transparent)]
    Material(#[from] MaterialError),
    #[error("monde illisible : {0}")]
    Io(#[from] io::Error),
    #[error("ce n'est pas la sauvegarde d'un monde en blocs")]
    BadMagic,
    #[error("version {0} de la sauvegarde non prise en charge")]
    UnsupportedVersion(u16),
    #[error("sauvegarde corrompue : {0}")]
    Corrupt(&'static str),
    #[error("la sauvegarde contient un bloc inconnu : « {0} »")]
    UnknownKind(String),
}

pub type Result<T, E = VoxelError> = std::result::Result<T, E>;
