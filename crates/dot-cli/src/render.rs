use std::sync::Arc;
use std::time::Instant;

use dot_core::pose::{pose_matrices, rest_joints, sample_clip};
use dot_core::{Primitive, Transform};
use dot_format::{Bounds, Model};
use dot_render::{
    Camera, Canvas, Environment, Gpu, Image, Instance, Pose, Projection, Renderer, Scene, Settings,
    Sky, Smoothing, look_rotation,
};
use glam::{Vec2, Vec3};

use crate::arguments::{About, Argument, Arguments, Failure, Result, unknown};
use crate::convert::Source;
use crate::report::{count, decimal, print};

pub const HELP: &str = "\
Utilisation : dotengine render <fichier> [options]

Enregistre une image d'un modèle, ou de tout fichier que `convert` sait lire.

  -o, --output <image.png>      image à écrire, à côté du fichier par défaut
      --size <largeur>x<hauteur>   1280x720 par défaut
      --turn <degrés>           angle autour du modèle, 30 par défaut
      --tilt <degrés>           hauteur du regard, 20 par défaut
      --zoom <facteur>          rapproche la caméra
      --flat                    vue de face sans perspective, d'office pour un modèle plat
      --background <#rrvvbb>    fond uni à la place du ciel
      --sun <angle>,<hauteur>   place du soleil en degrés, 70,45 par défaut
      --floor                   ajoute un sol sous le modèle
      --clip <animation>        pose prise dans une animation
      --time <secondes>         instant de cette animation

Les options de lecture de `convert` sont aussi acceptées.";

const MAX_SIDE: u32 = 8192;
const STILL_FRAMES: u32 = 64;
const PREPARE_FRAMES: u32 = 400;

/// Rendu d'images immobiles, hors écran.
pub struct Studio {
    gpu: Gpu,
    pub renderer: Renderer,
}

impl Studio {
    pub fn open(shadow_distance: f32) -> Result<Self> {
        let gpu = Gpu::headless()?;
        let settings =
            Settings { smoothing: Smoothing::Still, shadow_distance, ..Settings::default() };
        let renderer = Renderer::new(&gpu, Canvas::FORMAT, settings);
        Ok(Self { gpu, renderer })
    }

    pub fn shoot(&mut self, scene: &Scene, size: (u32, u32)) -> Result<Image> {
        let canvas = Canvas::new(&self.gpu, size.0, size.1);
        self.renderer.prepare(scene, &canvas.view, size, PREPARE_FRAMES);
        for _ in 0..STILL_FRAMES {
            self.renderer.render(scene, &canvas.view, size);
        }
        Ok(canvas.read(&self.gpu)?)
    }
}

/// Direction d'un angle autour de la verticale et d'une hauteur, en degrés.
fn direction(turn: f32, tilt: f32) -> Vec3 {
    let (turn, tilt) = (turn.to_radians(), tilt.to_radians());
    Vec3::new(turn.sin() * tilt.cos(), tilt.sin(), turn.cos() * tilt.cos())
}

/// Couleur `#rrvvbb`, en lumière linéaire.
fn color(text: &str) -> Option<Vec3> {
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let part = |shift: u32| {
        let value = (value >> shift & 255) as f32 / 255.0;
        if value <= 0.040_45 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    };
    Some(Vec3::new(part(16), part(8), part(0)))
}

struct View {
    size: (u32, u32),
    turn: f32,
    tilt: f32,
    zoom: f32,
    flat: bool,
}

impl View {
    fn camera(&self, bounds: &Bounds) -> Camera {
        let (low, high) = (Vec3::from(bounds.min), Vec3::from(bounds.max));
        let centre = (low + high) * 0.5;
        let extent = high - low;
        let aspect = self.size.0 as f32 / self.size.1 as f32;
        if self.flat {
            let height = extent.y.max(extent.x / aspect).max(1.0e-3) * 1.08 / self.zoom;
            let reach = extent.z + 1.0;
            return Camera {
                position: centre.as_dvec3(),
                projection: Projection::Flat { height, reach },
                ..Camera::default()
            };
        }
        let fov = 32f32.to_radians();
        let back = direction(self.turn, self.tilt);
        let turn = look_rotation(-back);
        let reach = Vec2::new(aspect, 1.0) * (fov * 0.5).tan();
        // Distance à laquelle chaque coin de la boîte touche le bord de l'image.
        let corners = (0..8).map(|corner| {
            let side = Vec3::from_array([0, 1, 2].map(|axis| (corner >> axis & 1) as f32 - 0.5));
            let seen = turn.inverse() * (side * extent);
            seen.z + (seen.truncate().abs() / reach).max_element()
        });
        let radius = (extent.length() * 0.5).max(1.0e-3);
        let distance = corners.fold(radius * 0.1, f32::max) * 1.06 / self.zoom;
        let near = (distance - radius * 1.5).max(distance * 0.01);
        Camera {
            position: (centre + back * distance).as_dvec3(),
            rotation: turn,
            projection: Projection::Perspective { fov, near },
        }
    }
}

fn pose(model: &Model, clip: Option<&str>, time: f32) -> Result<Option<Arc<Pose>>> {
    let mut joints = rest_joints(&model.groups);
    if let Some(name) = clip {
        let clip = model.clips.iter().find(|clip| clip.name == name).ok_or_else(|| {
            let names: Vec<&str> = model.clips.iter().map(|clip| clip.name.as_str()).collect();
            Failure::Failed(format!("animation inconnue : {name} ({})", names.join(", ")))
        })?;
        sample_clip(clip, time, &mut joints);
    }
    let matrices = pose_matrices(&model.groups, &joints);
    Ok(Some(Arc::new(Pose { now: matrices.clone(), past: matrices })))
}

pub fn run(arguments: &mut Arguments) -> Result<()> {
    let mut source = Source::default();
    let mut view = View { size: (1280, 720), turn: 30.0, tilt: 20.0, zoom: 1.0, flat: false };
    let mut environment = Environment::default();
    environment.sun.direction = direction(70.0, 45.0);
    let (mut output, mut floor, mut clip, mut time) = (None, false, None, 0.0);
    while let Some(argument) = arguments.next()? {
        match argument {
            Argument::Value(path) => arguments.set_once(&mut source.path, path)?,
            Argument::Option(name) => match name.as_str() {
                "o" | "output" => output = Some(arguments.path()?),
                "size" => view.size = arguments.pair('x')?,
                "turn" => view.turn = arguments.number()?,
                "tilt" => view.tilt = arguments.number()?,
                "zoom" => view.zoom = arguments.positive()?,
                "flat" => view.flat = true,
                "background" => {
                    let text = arguments.text()?;
                    let color = color(&text).ok_or_else(|| arguments.wrong(&text))?;
                    environment.sky = Sky::Plain { color };
                }
                "sun" => {
                    let (turn, height) = arguments.pair(',')?;
                    environment.sun.direction = direction(turn, height);
                }
                "floor" => floor = true,
                "clip" => clip = Some(arguments.text()?),
                "time" => time = arguments.number()?,
                name if source.accept(name, arguments)? => {}
                name => return Err(unknown(name)),
            },
        }
    }
    if view.size.0 == 0 || view.size.1 == 0 || view.size.0.max(view.size.1) > MAX_SIDE {
        return Err(Failure::Usage(format!("la taille d'une image va de 1 à {MAX_SIDE} pixels")));
    }

    let (model, warnings) = source.read()?;
    warnings.iter().for_each(|warning| eprintln!("attention : {warning}"));
    let empty = || Failure::Failed("ce modèle n'a aucun point".into());
    let bounds = model.bounds().ok_or_else(empty)?;
    view.flat |= bounds.min[2] == bounds.max[2];
    let camera = view.camera(&bounds);

    let start = Instant::now();
    let radius = (Vec3::from(bounds.max) - Vec3::from(bounds.min)).length() * 0.5;
    let mut studio = Studio::open(radius * 12.0)?;
    let main = studio.renderer.add_model(&model)?;
    let mut subject = Instance::new(main, Transform::IDENTITY);
    subject.pose = pose(&model, clip.as_deref(), time)?;
    let mut scene = Scene { camera, environment, instances: vec![subject], ..Scene::default() };
    scene.environment.occlusion = radius * 0.25;
    if floor && !view.flat {
        let side = radius * 24.0;
        let plane = Primitive::Plane { size: Vec2::splat(side) };
        let plane = Model::from_dots(plane.sample(side / 1200.0, [142, 140, 134, 255], 1));
        let plane = studio.renderer.add_model(&plane)?;
        let centre = (Vec3::from(bounds.min) + Vec3::from(bounds.max)) * 0.5;
        let place = centre.with_y(bounds.min[1]).as_dvec3();
        scene.instances.push(Instance::new(plane, Transform::at(place)));
    }
    let image = studio.shoot(&scene, view.size)?;
    let output = output.unwrap_or_else(|| {
        source.path.as_deref().map(|path| path.with_extension("png")).unwrap_or_default()
    });
    if source.path.as_ref() == Some(&output) {
        return Err(Failure::Failed("l'image remplacerait le fichier lu, précisez -o".into()));
    }
    image.save(&output).about(&output)?;
    let time = decimal(start.elapsed().as_secs_f64(), 1);
    let drawn = count(studio.renderer.measure().drawn.into());
    print(&format!("{} : {drawn} points dessinés, {time} s", output.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_couleur_se_lit_en_hexadecimal() {
        assert_eq!(color("#ffffff"), Some(Vec3::ONE));
        assert_eq!(color("000000"), Some(Vec3::ZERO));
        assert!(color("#808080").is_some_and(|c| (c.x - 0.2158).abs() < 1.0e-3));
        assert_eq!(color("#fff"), None);
        assert_eq!(color("#12345é"), None);
    }

    #[test]
    fn le_modele_tient_dans_l_image() {
        let bounds = Bounds { min: [-1.0, 0.0, -3.0], max: [2.0, 5.0, 1.0] };
        for (size, flat) in [((1280, 720), false), ((300, 900), false), ((400, 300), true)] {
            let view = View { size, turn: 40.0, tilt: 25.0, zoom: 1.0, flat };
            let camera = view.camera(&bounds);
            let screen = Vec2::new(size.0 as f32, size.1 as f32);
            for corner in 0..8 {
                let pick = |axis: usize| [bounds.min, bounds.max][corner >> axis & 1][axis];
                let point = Vec3::new(pick(0), pick(1), pick(2)).as_dvec3();
                let place = camera.project(point, screen).unwrap_or(Vec2::NAN);
                let inside = place.cmpge(Vec2::ZERO).all() && place.cmple(screen).all();
                assert!(inside, "{size:?} : {place}");
            }
        }
    }
}
