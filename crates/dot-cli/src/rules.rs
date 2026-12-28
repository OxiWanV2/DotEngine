use std::path::{Path, PathBuf};

use dot_core::{Primitive, Transform};
use dot_format::{Material, Model};
use dot_material::{Program, library};
use dot_render::{Camera, Environment, Instance, Scene};
use glam::{DVec3, Vec2, Vec3};

use crate::arguments::{About, Argument, Arguments, Failure, Result, unknown};
use crate::convert::rule_source;
use crate::render::Studio;
use crate::report::print;

pub const HELP: &str = "\
Utilisation : dotengine rules [action]

  dotengine rules                       liste les règles de la bibliothèque
  dotengine rules show <règle>          affiche le texte d'une règle, à copier et à modifier
  dotengine rules check <fichier>...    vérifie des fichiers .dotr
  dotengine rules preview <règle>       enregistre une image de la règle sur trois formes
      -o, --output <image.png>          `<règle>.png` par défaut
      --size <largeur>x<hauteur>        1280x720 par défaut
      --color <r>,<v>,<b>               couleur des points, de 0 à 255

Une règle est un nom de la bibliothèque ou un fichier .dotr. Le langage est décrit dans
docs/MATIERES.md.";

pub fn run(arguments: &mut Arguments) -> Result<()> {
    let action = match arguments.next()? {
        None => return list(),
        Some(Argument::Option(name)) => return Err(unknown(&name)),
        Some(Argument::Value(action)) => action,
    };
    let mut names: Vec<PathBuf> = Vec::new();
    let mut output = None;
    let mut size = (1280u32, 720u32);
    let mut color = [170u8, 165, 155, 255];
    while let Some(argument) = arguments.next()? {
        match argument {
            Argument::Value(name) => names.push(name),
            Argument::Option(name) => match name.as_str() {
                "o" | "output" => output = Some(arguments.path()?),
                "size" => size = arguments.pair('x')?,
                "color" => {
                    let text = arguments.text()?;
                    let parts: Vec<u8> =
                        text.split(',').filter_map(|part| part.trim().parse().ok()).collect();
                    let [r, g, b] = parts[..] else {
                        return Err(arguments.wrong(&text));
                    };
                    color = [r, g, b, 255];
                }
                name => return Err(unknown(name)),
            },
        }
    }
    if names.is_empty() {
        return Err(Failure::Usage("il manque le nom d'une règle".into()));
    }
    let names: Vec<String> = names.iter().map(|name| name.to_string_lossy().into_owned()).collect();
    match action.to_str() {
        Some("show") => names.iter().try_for_each(|name| print(rule_source(name)?.trim_end())),
        Some("check") => names.iter().try_for_each(|name| {
            let program = compile(name, &rule_source(name)?)?;
            print(&format!("{name} : valide, coût {}", program.cost()))
        }),
        Some("preview") => {
            let [name] = &names[..] else {
                return Err(Failure::Usage("une seule règle à la fois".into()));
            };
            let output = output.unwrap_or_else(|| {
                let stem = Path::new(name).file_stem().unwrap_or_default();
                Path::new(stem).with_extension("png")
            });
            preview(rule_source(name)?, color, size, &output)
        }
        _ => Err(Failure::Usage(format!("action inconnue : {}", action.display()))),
    }
}

fn compile(name: &str, source: &str) -> Result<Program> {
    Program::compile(source, &(&Material::new(name)).into()).about(Path::new(name))
}

fn list() -> Result<()> {
    let mut lines = Vec::new();
    for name in library::names() {
        let source = library::source(name).unwrap_or_default();
        let about = source.lines().next().unwrap_or_default().trim_start_matches(['/', ' ']);
        let cost = compile(name, source)?.cost();
        lines.push(format!("  {name:<12} coût {cost:>3}   {about}"));
    }
    print(&lines.join("\n"))
}

/// Une sphère, un cube et un pilier sur une dalle, tous couverts de la même matière.
fn preview(source: String, color: [u8; 4], size: (u32, u32), output: &Path) -> Result<()> {
    let mut studio = Studio::open(30.0)?;
    let solids = [
        (Primitive::Plane { size: Vec2::splat(14.0) }, 0.02, Vec3::ZERO),
        (Primitive::Sphere { radius: 1.0 }, 0.012, Vec3::new(-2.4, 1.0, 0.0)),
        (Primitive::Cuboid { size: Vec3::splat(1.7) }, 0.012, Vec3::new(0.0, 0.85, 0.0)),
        (Primitive::Cylinder { radius: 0.8, height: 2.0 }, 0.012, Vec3::new(2.3, 1.0, 0.0)),
    ];
    let mut scene = Scene {
        camera: Camera::looking_at(DVec3::new(1.2, 3.0, 8.5), DVec3::new(0.0, 0.8, 0.0))
            .with_fov(34.0),
        environment: Environment { occlusion: 0.6, ..Environment::default() },
        ..Scene::default()
    };
    scene.environment.sun.direction = Vec3::new(0.7, 0.75, 0.55);
    for (solid, spacing, place) in solids {
        let mut model = Model::from_dots(solid.sample(spacing, color, 1));
        model.materials[0].rule = Some(source.clone());
        let model = studio.renderer.add_model(&model)?;
        scene.instances.push(Instance::new(model, Transform::at(place.as_dvec3())));
    }
    studio.shoot(&scene, size)?.save(output).about(output)?;
    print(&output.display().to_string())
}
