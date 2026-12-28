use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Instant;

use dot_core::build_tree;
use dot_format::{CustomShape, EXTENSION, FIRST_CUSTOM_SHAPE, Limits, Model, Shape};
use dot_import::{Density, Kind, Options, Up, import_as, read_shape};
use dot_material::{Program, library};

use crate::arguments::{About, Argument, Arguments, Failure, Result, unknown};
use crate::info::load;
use crate::report::{bytes, decimal, print, summary};

pub const HELP: &str = "\
Utilisation : dotengine convert <fichier> [options]

Formats lus : OBJ, glTF, GLB, PLY, XYZ, CSV, VOX, PNG, JPEG et DOTM.

  -o, --output <fichier>     modèle à écrire, à côté du fichier d'origine par défaut
      --force                remplace un modèle existant

Répartition des points :
      --dots <nombre>        nombre approximatif de points
      --spacing <mètres>     écart entre deux points voisins
      --cell <mètres>        côté d'un pixel ou d'un voxel, 0,1 par défaut
      --hollow               retire les voxels enterrés
      --seed <nombre>        change le tirage des points

Dimensions :
      --scale <facteur>      agrandit ou réduit
      --up <y|z|-y>          axe vertical du fichier, y par défaut
      --ground               pose le modèle sur le sol, centré sur l'origine
      --heights              lit une image comme une carte de hauteur
      --height <mètres>      altitude du blanc d'une carte de hauteur, 10 par défaut

Aspect :
      --rule [matière=]<règle>   règle de la bibliothèque ou fichier .dotr
      --shape <police>           nom d'une police ou image à prendre pour tous les points

      --untrusted            limites prévues pour un fichier de provenance inconnue";

/// Fichier d'où vient un modèle, et façon de le lire.
#[derive(Default)]
pub struct Source {
    pub path: Option<PathBuf>,
    options: Options,
    heights: bool,
    rules: Vec<String>,
    shape: Option<String>,
}

impl Source {
    /// Traite une option de lecture. Rend faux si elle n'en est pas une.
    pub fn accept(&mut self, name: &str, arguments: &mut Arguments) -> Result<bool> {
        let options = &mut self.options;
        match name {
            "dots" => options.density = Some(Density::Count(arguments.number()?)),
            "spacing" => options.density = Some(Density::Spacing(arguments.positive()?)),
            "cell" => options.cell = arguments.positive()?,
            "hollow" => options.hollow = true,
            "seed" => options.seed = arguments.number()?,
            "scale" => options.scale = arguments.positive()?,
            "up" => {
                let axis = arguments.text()?;
                options.up = match axis.as_str() {
                    "y" => Up::Y,
                    "z" => Up::Z,
                    "-y" => Up::MinusY,
                    _ => return Err(arguments.wrong(&axis)),
                };
            }
            "ground" => options.ground = true,
            "heights" => self.heights = true,
            "height" => options.height = arguments.positive()?,
            "rule" => self.rules.push(arguments.text()?),
            "shape" => self.shape = Some(arguments.text()?),
            "untrusted" => options.limits = Limits::untrusted(),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Lit le modèle, quel que soit son format, et rend ce qui a été laissé de côté.
    pub fn read(&self) -> Result<(Model, Vec<String>)> {
        let missing = || Failure::Usage("il manque le nom du fichier à lire".into());
        let path = self.path.as_ref().ok_or_else(missing)?;
        let (mut model, warnings) = if path.extension() == Some(OsStr::new(EXTENSION)) {
            (load(path, &self.options.limits)?, Vec::new())
        } else {
            let kind = if self.heights { Some(Kind::Heights) } else { Kind::of(path) };
            let unknown = || Failure::Failed(format!("{} : format inconnu", path.display()));
            let kind = kind.ok_or_else(unknown)?;
            let imported = import_as(path, kind, &self.options).about(path)?;
            (imported.model, imported.warnings)
        };
        for rule in &self.rules {
            apply_rule(&mut model, rule)?;
        }
        if let Some(shape) = &self.shape {
            apply_shape(&mut model, shape)?;
        }
        if model.tree.is_none() {
            build_tree(&mut model);
        }
        Ok((model, warnings))
    }
}

/// Texte d'une règle, prise dans la bibliothèque ou dans un fichier, et vérifiée.
pub fn rule_source(name: &str) -> Result<String> {
    let source = match library::source(name) {
        Some(source) => source.to_owned(),
        None if Path::new(name).extension().is_some() => {
            std::fs::read_to_string(name).about(Path::new(name))?
        }
        None => return Err(Failure::Failed(format!("règle inconnue : {name}"))),
    };
    let defaults = (&dot_format::Material::new(name)).into();
    Program::compile(&source, &defaults).about(Path::new(name))?;
    Ok(source)
}

fn apply_rule(model: &mut Model, rule: &str) -> Result<()> {
    let (target, rule) = match rule.split_once('=') {
        Some((target, rule)) => (Some(target), rule),
        None => (None, rule),
    };
    let source = rule_source(rule)?;
    let mut changed = false;
    for material in &mut model.materials {
        if target.is_none_or(|target| target == material.name) {
            material.rule = Some(source.clone());
            changed = true;
        }
    }
    if changed {
        return Ok(());
    }
    Err(Failure::Failed(format!("matière inconnue : {}", target.unwrap_or_default())))
}

fn apply_shape(model: &mut Model, name: &str) -> Result<()> {
    let known = Shape::ALL.iter().find(|shape| shape.name().to_lowercase() == name.to_lowercase());
    let id = match known {
        Some(shape) => shape.id(),
        None => {
            let path = Path::new(name);
            if path.extension().is_none() {
                let names = Shape::ALL.map(|shape| shape.name().to_lowercase()).join(", ");
                let message = format!("police inconnue : {name} ({names}, ou une image)");
                return Err(Failure::Failed(message));
            }
            let title = path.file_stem().unwrap_or_default().to_string_lossy();
            let shape: CustomShape =
                read_shape(&std::fs::read(path).about(path)?, &title).about(path)?;
            model.shapes = vec![shape];
            FIRST_CUSTOM_SHAPE
        }
    };
    model.dots.iter_mut().for_each(|dot| dot.shape = id);
    Ok(())
}

pub fn run(arguments: &mut Arguments) -> Result<()> {
    let mut source = Source::default();
    let (mut output, mut force) = (None, false);
    while let Some(argument) = arguments.next()? {
        match argument {
            Argument::Value(path) => arguments.set_once(&mut source.path, path)?,
            Argument::Option(name) => match name.as_str() {
                "o" | "output" => output = Some(arguments.path()?),
                "force" => force = true,
                name if source.accept(name, arguments)? => {}
                name => return Err(unknown(name)),
            },
        }
    }
    let start = Instant::now();
    let (model, warnings) = source.read()?;
    let output = output.unwrap_or_else(|| {
        source.path.as_deref().unwrap_or(Path::new("modele")).with_extension(EXTENSION)
    });
    if output.exists() && !force {
        let message = format!("{} existe déjà, --force le remplace", output.display());
        return Err(Failure::Failed(message));
    }
    model.save(&output).about(&output)?;
    let size = std::fs::metadata(&output).about(&output)?.len();
    warnings.iter().for_each(|warning| eprintln!("attention : {warning}"));
    let time = decimal(start.elapsed().as_secs_f64(), 1);
    print(&format!("{} : {}, {} en {time} s", output.display(), summary(&model), bytes(size)))
}
