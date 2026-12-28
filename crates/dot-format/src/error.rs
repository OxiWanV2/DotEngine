use std::{fmt, io};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tag(pub [u8; 4]);

impl Tag {
    pub const META: Tag = Tag(*b"META");
    pub const GROUPS: Tag = Tag(*b"GRUP");
    pub const MATERIALS: Tag = Tag(*b"MATL");
    pub const SHAPES: Tag = Tag(*b"SHAP");
    pub const CLIPS: Tag = Tag(*b"CLIP");
    pub const GRID: Tag = Tag(*b"GRID");
    pub const TREE: Tag = Tag(*b"TREE");
    pub const DOTS: Tag = Tag(*b"DOTS");

    /// Un bloc dont le nom commence par une minuscule peut être ignoré par un lecteur
    /// qui ne le connaît pas.
    pub fn is_optional(self) -> bool {
        self.0[0].is_ascii_lowercase()
    }

    pub(crate) fn is_well_formed(self) -> bool {
        self.0.iter().all(u8::is_ascii_alphabetic)
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.escape_ascii().fmt(f)
    }
}

impl fmt::Debug for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Tag({self})")
    }
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FormatError {
    #[error("erreur d'entrée/sortie : {0}")]
    Io(#[from] io::Error),
    #[error("ce n'est pas un fichier DOTM")]
    BadMagic,
    #[error("version {0} du format non prise en charge")]
    UnsupportedVersion(u16),
    #[error("fichier tronqué")]
    Truncated,
    #[error("fichier corrompu : {0}")]
    Corrupt(&'static str),
    #[error("somme de contrôle incorrecte dans le bloc {0}")]
    Checksum(Tag),
    #[error("{what} : {value} dépasse la limite de {max}")]
    Limit { what: &'static str, value: u64, max: u64 },
    #[error("bloc obligatoire inconnu : {0}")]
    UnknownChunk(Tag),
    #[error("bloc en double : {0}")]
    DuplicateChunk(Tag),
    #[error("bloc obligatoire absent : {0}")]
    MissingChunk(Tag),
    #[error("{kind} n°{index} invalide : {reason}")]
    Invalid { kind: &'static str, index: usize, reason: &'static str },
}

pub type Result<T> = std::result::Result<T, FormatError>;

pub(crate) fn check_limit(what: &'static str, value: u64, max: u64) -> Result<()> {
    if value > max { Err(FormatError::Limit { what, value, max }) } else { Ok(()) }
}
