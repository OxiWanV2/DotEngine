//! DOTM, le format de modèle de DotEngine.
//!
//! Le même fichier est écrit par l'éditeur et lu par le moteur. Un fichier est une entrée
//! non fiable : chaque taille est bornée par [`Limits`], chaque bloc porte une somme de
//! contrôle et chaque valeur est vérifiée. Un fichier malformé donne une [`FormatError`],
//! jamais une panique. La spécification complète se trouve dans `docs/FORMAT.md`.

mod codec;
mod dot;
mod error;
mod limits;
mod model;
mod read;
mod tree;
mod write;

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Cursor, Write};
use std::path::Path;

pub use dot::{
    DOT_BYTES, Dot, FIRST_CUSTOM_SHAPE, MAX_COORDINATE, MAX_DOT_SIZE, NO_NORMAL, Shape,
    decode_normal, encode_normal,
};
pub use error::{FormatError, Result, Tag};
pub use limits::Limits;
pub use model::{
    Bounds, Channel, Clip, CustomShape, Facing, Grid, Group, Interpolation, Key, MAX_MATERIALS,
    Material, Model, Motion, SHAPE_RESOLUTION, Track, bounds_of,
};
pub use read::ModelFile;
pub use tree::{LOD_STEPS, Node, Tree};

pub const EXTENSION: &str = "dotm";

impl Model {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        ModelFile::open(path, &Limits::default())?.read_all()
    }

    pub fn from_bytes(bytes: &[u8], limits: &Limits) -> Result<Self> {
        ModelFile::new(Cursor::new(bytes), limits)?.read_all()
    }

    pub fn write_to(&self, writer: impl Write) -> Result<()> {
        write::write_model(self, writer)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.write_to(&mut bytes)?;
        Ok(bytes)
    }

    /// Écrit dans un fichier voisin puis le renomme : une interruption ne laisse jamais un
    /// modèle à moitié enregistré.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let mut name = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "nom de fichier absent"))?
            .to_os_string();
        name.push(format!(".{}.tmp", std::process::id()));
        let temporary = path.with_file_name(name);

        let file = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
        let result = self.write_file(file).and_then(|()| Ok(fs::rename(&temporary, path)?));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    fn write_file(&self, file: File) -> Result<()> {
        let mut writer = BufWriter::new(file);
        self.write_to(&mut writer)?;
        writer.into_inner().map_err(io::IntoInnerError::into_error)?.sync_all()?;
        Ok(())
    }
}
