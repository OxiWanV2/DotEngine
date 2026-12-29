use std::fmt::Write;
use std::path::{Path, PathBuf};

use dot_format::{Facing, Limits, Model, ModelFile, Motion, Shape};

use crate::arguments::{About, Argument, Arguments, Failure, Result, unknown};
use crate::report::{bytes, count, decimal, length, plural, print};

pub const HELP: &str = "\
Utilisation : dotengine info <modèle.dotm>...

Décrit le contenu d'un modèle : points, matières, polices, groupes et animations.";

pub const CHECK_HELP: &str = "\
Utilisation : dotengine check <modèle.dotm>... [options]

Lit chaque modèle en entier et vérifie ses sommes de contrôle, ses tailles et ses références.
Rend un code d'erreur si l'un d'eux est invalide.

  --untrusted   applique les limites prévues pour un fichier de provenance inconnue";

const MAX_LINES: usize = 40;

pub fn load(path: &Path, limits: &Limits) -> Result<Model> {
    ModelFile::open(path, limits).and_then(ModelFile::read_all).about(path)
}

fn paths(arguments: &mut Arguments, untrusted: &mut bool) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    while let Some(argument) = arguments.next()? {
        match argument {
            Argument::Value(path) => paths.push(path),
            Argument::Option(name) if name == "untrusted" => *untrusted = true,
            Argument::Option(name) => return Err(unknown(&name)),
        }
    }
    if paths.is_empty() {
        return Err(Failure::Usage("il manque le nom d'un modèle".into()));
    }
    Ok(paths)
}

pub fn check(arguments: &mut Arguments) -> Result<()> {
    let mut untrusted = false;
    let paths = paths(arguments, &mut untrusted)?;
    let limits = if untrusted { Limits::untrusted() } else { Limits::default() };
    let mut invalid = 0;
    for path in &paths {
        match load(path, &limits) {
            Ok(model) => {
                let dots = plural(model.dots.len(), "point", "points");
                print(&format!("{} : valide, {dots}", path.display()))?;
            }
            Err(Failure::Usage(message) | Failure::Failed(message)) => {
                invalid += 1;
                eprintln!("{message}");
            }
        }
    }
    if invalid > 0 {
        let message = format!("{} sur {}", plural(invalid, "invalide", "invalides"), paths.len());
        return Err(Failure::Failed(message));
    }
    Ok(())
}

pub fn describe(arguments: &mut Arguments) -> Result<()> {
    for path in paths(arguments, &mut false)? {
        let model = load(&path, &Limits::default())?;
        let size = std::fs::metadata(&path).about(&path)?.len();
        print(&format!("{}\n{}", path.display(), description(&model, size)))?;
    }
    Ok(())
}

fn description(model: &Model, size: u64) -> String {
    let mut text = String::new();
    let mut line = |name: &str, value: String| {
        let _ = writeln!(text, "  {name:<12} {value}");
    };

    let dots = model.dots.len() as u64;
    let detail = model.tree.as_ref().map(|tree| {
        let levels = tree.nodes.iter().map(|node| node.level).max().map_or(0, |level| level + 1);
        format!(", {} niveaux de détail, {} nœuds", levels, count(tree.nodes.len() as u64))
    });
    let detail = detail.unwrap_or_else(|| ", sans niveaux de détail".into());
    line("points", format!("{}{detail}", count(dots)));
    if let Some(bounds) = model.bounds() {
        let side = |axis: usize| length(bounds.max[axis] - bounds.min[axis]);
        let corner = |place: [f32; 3]| place.map(length).join(" ; ");
        line("dimensions", format!("{} x {} x {} m", side(0), side(1), side(2)));
        line("étendue", format!("de ({}) à ({})", corner(bounds.min), corner(bounds.max)));
    }
    let each = decimal(size as f64 / dots.max(1) as f64, 1);
    line("taille", format!("{}, {each} octets par point", bytes(size)));
    if let Some(grid) = model.grid {
        line("grille", format!("cases de {} m", length(grid.cell)));
    }

    let mut used = [0u64; 256];
    model.dots.iter().for_each(|dot| used[usize::from(dot.shape)] += 1);
    let shapes = used.iter().enumerate().filter(|(_, used)| **used > 0).map(|(id, used)| {
        let own = || model.shapes.get(id - usize::from(dot_format::FIRST_CUSTOM_SHAPE));
        let name = match Shape::from_id(id as u8) {
            Some(shape) => shape.name().to_lowercase(),
            None => own().map_or_else(|| id.to_string(), |shape| format!("« {} »", shape.name)),
        };
        format!("{name} ({})", count(*used))
    });
    line("polices", shapes.collect::<Vec<_>>().join(", "));

    let mut of_material = vec![0u64; model.materials.len()];
    model.dots.iter().for_each(|dot| of_material[usize::from(dot.material)] += 1);
    list(
        &mut line,
        "matières",
        model.materials.iter().zip(&of_material).map(|(material, used)| {
            let mut traits = vec![plural(*used as usize, "point", "points")];
            if material.lit {
                traits.push(format!("rugosité {}", decimal(material.roughness.into(), 2)));
            } else {
                traits.push("sans éclairage".into());
            }
            if material.metallic > 0.0 {
                traits.push(format!("métal {}", decimal(material.metallic.into(), 2)));
            }
            if material.emission > 0.0 {
                traits.push(format!("lumière {}", decimal(material.emission.into(), 1)));
            }
            if material.translucency > 0.0 {
                traits.push(format!("translucidité {}", decimal(material.translucency.into(), 2)));
            }
            match material.motion {
                Motion::Still => {}
                Motion::Sway => traits.push("bouge au vent".into()),
                Motion::Wave => traits.push("ondule".into()),
            }
            match material.facing {
                Facing::Surface => {}
                Facing::Camera => traits.push("face à la caméra".into()),
                Facing::Upright => traits.push("debout".into()),
            }
            if let Some(rule) = &material.rule {
                traits.push(format!("règle de {} lignes", rule.lines().count()));
            }
            format!("{} : {}", material.name, traits.join(", "))
        }),
    );
    if model.groups.len() > 1 {
        let depth = |mut index: usize| {
            let mut depth = 0;
            while let Some(parent) = model.groups[index].parent {
                (index, depth) = (parent.into(), depth + 1);
            }
            depth
        };
        list(
            &mut line,
            "groupes",
            model
                .groups
                .iter()
                .enumerate()
                .map(|(index, group)| format!("{}{}", "  ".repeat(depth(index)), group.name)),
        );
    }
    list(
        &mut line,
        "animations",
        model.clips.iter().map(|clip| {
            let duration = decimal(clip.duration.into(), 2);
            let ending = if clip.looping { "en boucle" } else { "une fois" };
            let tracks = plural(clip.tracks.len(), "piste", "pistes");
            format!("{} : {duration} s {ending}, {tracks}", clip.name)
        }),
    );
    list(
        &mut line,
        "infos",
        model.meta.iter().map(|(name, value)| {
            let value: String = value.chars().filter(|c| !c.is_control()).take(80).collect();
            format!("{name} : {value}")
        }),
    );
    text.trim_end().to_owned()
}

fn list(
    line: &mut impl FnMut(&str, String),
    title: &str,
    items: impl ExactSizeIterator<Item = String>,
) {
    let more = items.len().saturating_sub(MAX_LINES);
    for (index, item) in items.take(MAX_LINES).enumerate() {
        line(if index == 0 { title } else { "" }, item);
    }
    if more > 0 {
        line("", format!("et {more} de plus"));
    }
}
