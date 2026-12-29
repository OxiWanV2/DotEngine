use std::time::Instant;

use dot_core::rng::Rng;
use dot_core::{Primitive, Transform, build_tree};
use dot_format::Model;
use dot_render::{Camera, Canvas, Gpu, Instance, ModelId, Renderer, Scene, Settings};
use glam::{DVec3, Quat, Vec2, Vec3};

use crate::arguments::{Argument, Arguments, Failure, Result, unknown};
use crate::convert::Source;
use crate::report::{count, decimal, print};

pub const HELP: &str = "\
Utilisation : dotengine bench [modèle] [options]

Fait tourner la caméra autour d'une foule d'objets posés sur un sol, avec l'éclairage complet, et
mesure le temps de chaque image. Sans modèle, trois formes lisses de près de 750 000 points.

      --count <nombre>             objets à afficher, 100, 1 000, 10 000 puis 50 000 par défaut
      --size <largeur>x<hauteur>   1920x1080 par défaut
      --frames <nombre>            images mesurées, 100 par défaut
      --spacing-px <pixels>        écart visé entre deux points à l'écran, 1 par défaut
      --budget <ms>                écarte les points pour tenir ce temps de calcul du GPU
      --passes                     détaille le temps de chaque passe du GPU

À lancer sur une version compilée avec `--release`.";

const WARMUP: u32 = 20;

fn solid(primitive: Primitive, spacing: f32, color: [u8; 4]) -> Model {
    let mut model = Model::from_dots(primitive.sample(spacing, color, 1));
    build_tree(&mut model);
    model
}

/// Objet répété dans la scène, et facteur qui le ramène à un mètre de rayon.
struct Subject {
    model: ModelId,
    scale: f32,
    rise: f32,
}

fn subjects(renderer: &mut Renderer, source: &Source) -> Result<Vec<Subject>> {
    if source.path.is_some() {
        let (model, _) = source.read()?;
        let empty = || Failure::Failed("ce modèle n'a aucun point".into());
        let bounds = model.bounds().ok_or_else(empty)?;
        let extent = Vec3::from(bounds.max) - Vec3::from(bounds.min);
        let scale = 2.0 / extent.max_element().max(1.0e-6);
        let model = renderer.add_model(&model)?;
        return Ok(vec![Subject { model, scale, rise: -bounds.min[1] * scale }]);
    }
    let solids = [
        solid(Primitive::Sphere { radius: 1.0 }, 0.003, [200, 90, 70, 255]),
        solid(Primitive::Torus { radius: 0.8, tube: 0.35 }, 0.003, [80, 130, 210, 255]),
        solid(Primitive::Capsule { radius: 0.5, height: 1.0 }, 0.003, [210, 190, 90, 255]),
    ];
    let mut subjects = Vec::new();
    for solid in &solids {
        subjects.push(Subject { model: renderer.add_model(solid)?, scale: 1.0, rise: 1.0 });
    }
    Ok(subjects)
}

pub fn run(arguments: &mut Arguments) -> Result<()> {
    let mut source = Source::default();
    let mut counts = vec![100, 1_000, 10_000, 50_000];
    let (mut size, mut frames, mut detailed) = ((1920u32, 1080u32), 100u32, false);
    let mut settings = Settings::default();
    while let Some(argument) = arguments.next()? {
        match argument {
            Argument::Value(path) => arguments.set_once(&mut source.path, path)?,
            Argument::Option(name) => match name.as_str() {
                "count" => counts = vec![arguments.number()?],
                "size" => size = arguments.pair('x')?,
                "frames" => frames = arguments.number()?,
                "spacing-px" => settings.spacing = arguments.positive()?,
                "budget" => settings.gpu_budget = arguments.positive()?,
                "passes" => detailed = true,
                name if source.accept(name, arguments)? => {}
                name => return Err(unknown(name)),
            },
        }
    }
    let frames = frames.clamp(1, 100_000);

    let gpu = Gpu::headless()?;
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT, settings);
    let ground = Primitive::Plane { size: Vec2::splat(200.0) };
    let ground = renderer.add_model(&solid(ground, 0.2, [110, 130, 90, 255]))?;
    let subjects = subjects(&mut renderer, &source)?;
    renderer.finish_loading();
    let canvas = Canvas::new(&gpu, size.0, size.1);

    print(&format!("{}, {} x {}", gpu.name(), size.0, size.1))?;
    let titles = ["objets", "points en scène", "points affichés", "GPU (ms)", "image (ms)"];
    let row = |cells: [String; 5], rate: &str| {
        let [a, b, c, d, e] = cells;
        format!("{a:>8} {b:>18} {c:>16} {d:>9} {e:>11} {rate:>10}")
    };
    print(&row(titles.map(String::from), "images/s"))?;
    for number in counts {
        let mut scene = crowd(number, &subjects);
        let total: u64 = (scene.instances.iter())
            .map(|instance| u64::from(renderer.model_dots(instance.model)))
            .sum();
        scene.instances.push(Instance::new(ground, Transform::IDENTITY));

        renderer.cut();
        let (mut busy, mut drawn) = (0.0, 0u64);
        let mut start = Instant::now();
        for index in 0..WARMUP + frames {
            if index == WARMUP {
                (busy, drawn, start) = (0.0, 0, Instant::now());
            }
            let angle = f64::from(index) * 0.004;
            let eye = DVec3::new(angle.sin() * 9.0, 3.5, angle.cos() * 9.0);
            scene.camera = Camera::looking_at(eye, DVec3::new(0.0, 1.0, 0.0));
            renderer.render(&scene, &canvas.view, size);
            let stats = renderer.measure();
            busy += stats.gpu_time();
            drawn += u64::from(stats.drawn);
        }
        let each = start.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);
        let cells = [
            count(number.into()),
            count(total),
            count(drawn / u64::from(frames)),
            decimal(f64::from(busy) / f64::from(frames), 2),
            decimal(each, 2),
        ];
        print(&row(cells, &decimal(1000.0 / each, 0)))?;
        if detailed {
            for (name, time) in &renderer.stats().passes {
                print(&format!("{name:>45} {:>8} ms", decimal(f64::from(*time), 3)))?;
            }
        }
    }
    Ok(())
}

/// Objets répartis au hasard autour de l'origine, d'autant plus loin qu'ils sont nombreux.
fn crowd(number: u32, subjects: &[Subject]) -> Scene {
    let mut rng = Rng::new(number.into());
    let spread = 6.0 + (number as f32).sqrt() * 1.2;
    let instances = (0..number as usize).map(|index| {
        let subject = &subjects[index % subjects.len()];
        let place = Vec3::new(rng.range(-spread, spread), subject.rise, rng.range(-spread, spread));
        let turn = Quat::from_rotation_y(rng.range(0.0, std::f32::consts::TAU));
        let place = Transform::at(place.as_dvec3()).rotated(turn).scaled(subject.scale);
        Instance::new(subject.model, place)
    });
    Scene { instances: instances.collect(), ..Scene::default() }
}
