use std::fs::File;
use std::io::{BufWriter, Write};

use dot_format::Limits;
use dot_import::export_ply;

use crate::arguments::{About, Argument, Arguments, Failure, Result, unknown};
use crate::info::load;
use crate::report::{plural, print};

pub const HELP: &str = "\
Utilisation : dotengine export <modèle.dotm> [options]

Écrit les points d'un modèle dans un nuage PLY, lisible par les logiciels de nuages de points :
position, normale, couleur et rayon. Les règles de matière et les animations n'y sont pas.

  -o, --output <nuage.ply>   fichier à écrire, à côté du modèle par défaut
      --force                remplace un fichier existant";

pub fn run(arguments: &mut Arguments) -> Result<()> {
    let (mut input, mut output, mut force) = (None, None, false);
    while let Some(argument) = arguments.next()? {
        match argument {
            Argument::Value(path) => arguments.set_once(&mut input, path)?,
            Argument::Option(name) => match name.as_str() {
                "o" | "output" => output = Some(arguments.path()?),
                "force" => force = true,
                name => return Err(unknown(name)),
            },
        }
    }
    let input = input.ok_or_else(|| Failure::Usage("il manque le nom du modèle".into()))?;
    let output = output.unwrap_or_else(|| input.with_extension("ply"));
    let model = load(&input, &Limits::default())?;
    if output.exists() && !force {
        let message = format!("{} existe déjà, --force le remplace", output.display());
        return Err(Failure::Failed(message));
    }
    let mut writer = BufWriter::new(File::create(&output).about(&output)?);
    export_ply(&model, &mut writer).about(&output)?;
    writer.flush().about(&output)?;
    print(&format!("{} : {}", output.display(), plural(model.dots.len(), "point", "points")))
}
