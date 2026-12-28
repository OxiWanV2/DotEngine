//! Conversion de modèles, de nuages de points, de volumes et d'images vers les modèles de
//! DotEngine.
//!
//! Un fichier importé est une entrée non fiable : ses tailles sont vérifiées avant toute
//! réservation, et il ne peut citer que des fichiers de son propre dossier.

mod cloud;
mod error;
mod files;
mod gltf_file;
mod gltf_schema;
mod obj;
mod picture;
mod ply;
mod shape;
mod surface;
mod texture;
mod voxels;

use std::f32::consts::{FRAC_PI_2, PI};
use std::path::Path;

use dot_format::{Limits, Model};
use files::Folder;
use glam::{Affine3A, Quat, Vec3};

pub use error::{ImportError, Result};
pub use ply::export_ply;
pub use shape::read_shape;

/// Quantité de points à produire pour couvrir une surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Density {
    /// Écart entre deux points voisins, en mètres.
    Spacing(f32),
    /// Nombre approximatif de points.
    Count(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Up {
    #[default]
    Y,
    /// Logiciels de dessin industriel et relevés de terrain.
    Z,
    /// Captures photographiques, dont l'axe Y descend.
    MinusY,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Sans précision, une surface reçoit une quantité raisonnable de points et un nuage garde
    /// tous les siens.
    pub density: Option<Density>,
    /// Facteur appliqué aux dimensions du fichier.
    pub scale: f32,
    /// Axe vertical du fichier.
    pub up: Up,
    /// Pose le modèle sur le sol, centré sur l'origine.
    pub ground: bool,
    /// Hauteur du blanc d'une carte de hauteur, en mètres.
    pub height: f32,
    /// Côté d'un pixel ou d'un voxel, en mètres.
    pub cell: f32,
    /// Laisse de côté les voxels enterrés, que rien ne montre tant que le volume reste entier.
    pub hollow: bool,
    pub seed: u64,
    pub limits: Limits,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            density: None,
            scale: 1.0,
            up: Up::Y,
            ground: false,
            height: 10.0,
            cell: 0.1,
            hollow: false,
            seed: 1,
            limits: Limits::default(),
        }
    }
}

impl Options {
    /// Passage des axes et des dimensions du fichier à ceux du moteur.
    fn placement(&self) -> Affine3A {
        let turn = Quat::from_rotation_x(match self.up {
            Up::Y => 0.0,
            Up::Z => -FRAC_PI_2,
            Up::MinusY => PI,
        });
        Affine3A::from_scale_rotation_translation(Vec3::splat(self.scale), turn, Vec3::ZERO)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Obj,
    Gltf,
    Ply,
    /// Une ligne par point : position, puis couleur et normale facultatives.
    Text,
    /// Volume de MagicaVoxel.
    Voxels,
    /// Un point par pixel, pour un jeu en 2D.
    Picture,
    /// Terrain dont l'altitude suit la clarté de l'image.
    Heights,
}

impl Kind {
    /// Format d'un fichier d'après son extension.
    pub fn of(path: &Path) -> Option<Self> {
        Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "obj" => Self::Obj,
            "gltf" | "glb" => Self::Gltf,
            "ply" => Self::Ply,
            "xyz" | "txt" | "csv" | "pts" | "asc" => Self::Text,
            "vox" => Self::Voxels,
            "png" | "jpg" | "jpeg" => Self::Picture,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Imported {
    pub model: Model,
    /// Ce qui a été laissé de côté, par exemple une image introuvable.
    pub warnings: Vec<String>,
}

/// Convertit un fichier d'après son extension.
pub fn import(path: impl AsRef<Path>, options: &Options) -> Result<Imported> {
    let path = path.as_ref();
    import_as(path, Kind::of(path).ok_or(ImportError::UnknownFormat)?, options)
}

/// Convertit un fichier dont le format est connu. Le modèle obtenu n'a pas encore de hiérarchie.
pub fn import_as(path: impl AsRef<Path>, kind: Kind, options: &Options) -> Result<Imported> {
    let path = path.as_ref();
    convert(&files::read(path)?, kind, &Folder::of(path)?, options)
}

/// Convertit un fichier déjà en mémoire. Les fichiers voisins qu'il cite sont laissés de côté.
pub fn import_bytes(bytes: &[u8], kind: Kind, options: &Options) -> Result<Imported> {
    convert(bytes, kind, &Folder::default(), options)
}

fn convert(bytes: &[u8], kind: Kind, folder: &Folder, options: &Options) -> Result<Imported> {
    if !(options.scale.is_finite() && options.scale > 0.0 && options.cell > 0.0) {
        return Err(error::invalid("l'échelle doit être positive"));
    }
    let mut warnings = Vec::new();
    let mut model = match kind {
        Kind::Obj => obj::read(bytes, folder, options, &mut warnings)?.cover(options)?,
        Kind::Gltf => gltf_file::read(bytes, folder, options, &mut warnings)?.cover(options)?,
        Kind::Ply => ply::read(bytes, options)?,
        Kind::Text => cloud::read_text(bytes, options)?,
        Kind::Voxels => voxels::read(bytes, options)?,
        Kind::Picture => picture::sprite(bytes, options)?,
        Kind::Heights => picture::heights(bytes, options)?,
    };
    if model.dots.is_empty() {
        return Err(ImportError::Empty);
    }
    if options.ground {
        settle(&mut model);
    }
    model.validate(&options.limits)?;
    Ok(Imported { model, warnings })
}

/// Pose le modèle sur le sol, centré sur l'origine.
fn settle(model: &mut Model) {
    let Some(bounds) = model.bounds() else {
        return;
    };
    let (low, high) = (Vec3::from(bounds.min), Vec3::from(bounds.max));
    let shift = -Vec3::new((low.x + high.x) * 0.5, low.y, (low.z + high.z) * 0.5);
    let shifted = |place: [f32; 3]| (Vec3::from(place) + shift).to_array();
    model.dots.iter_mut().for_each(|dot| dot.position = shifted(dot.position));
    model.groups.iter_mut().for_each(|group| group.pivot = shifted(group.pivot));
    if let Some(grid) = &mut model.grid {
        grid.origin = shifted(grid.origin);
    }
}

/// Nom accepté par le format : ni vide, ni trop long, sans caractère de contrôle.
fn tidy_name(name: Option<&str>, fallback: impl Fn() -> String) -> String {
    let name: String = name.unwrap_or_default().chars().filter(|c| !c.is_control()).collect();
    let mut end = name.len().min(255);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    match name[..end].trim() {
        "" => fallback(),
        name => name.to_owned(),
    }
}
