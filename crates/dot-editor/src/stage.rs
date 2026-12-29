use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dot_core::Transform;
use dot_format::{Dot, Group, Material, Model, Shape};
use dot_render::wgpu::{self, TextureFormat};
use dot_render::{
    Environment, Fog, FreeDot, Gpu, Grade, Instance, Look, ModelId, Renderer, Scene, Settings, Sun,
};
use glam::{Affine3A, Vec3};
use rayon::prelude::*;

use crate::document::{Chunk, Key, State};
use crate::view::View;

/// Images nécessaires pour que le lissage et les détails se posent après un changement.
const SETTLING: u32 = 40;
/// Temps accordé à l'envoi de points à chaque image.
const UPLOAD_TIME: Duration = Duration::from_millis(9);
const UPLOAD_BATCH: usize = 24;
/// Loin des teintes les plus courantes, pour que la sélection se voie sur presque tout.
const CHOSEN: [f32; 3] = [58.0, 196.0, 255.0];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Light {
    /// Éclairage neutre, sans ombre portée.
    #[default]
    Studio,
    /// Ciel et soleil, comme dans un jeu.
    Outside,
    /// Les couleurs telles qu'elles sont peintes.
    Flat,
}

impl Light {
    pub const ALL: [Light; 3] = [Light::Studio, Light::Outside, Light::Flat];

    pub fn name(self) -> &'static str {
        match self {
            Light::Studio => "Studio",
            Light::Outside => "Extérieur",
            Light::Flat => "Couleurs seules",
        }
    }

    fn environment(self, view: &View) -> Environment {
        let grey = Vec3::new(0.032, 0.033, 0.036);
        let plain = Environment::plain(grey);
        match self {
            // Le soleil suit l'œil, pour que la face regardée soit toujours bien éclairée.
            Light::Studio => Environment {
                sun: Sun {
                    direction: view.camera().rotation * Vec3::new(-0.45, 0.75, 0.6),
                    intensity: 0.75,
                    shadows: false,
                    ..Sun::default()
                },
                ambient: 0.45 / grey.y,
                occlusion: view.aim().distance * 0.12,
                ..plain
            },
            Light::Outside => Environment {
                fog: Fog::default(),
                occlusion: view.aim().distance * 0.2,
                ..Environment::default()
            },
            Light::Flat => Environment { ambient: 1.0 / grey.y, occlusion: 0.0, ..plain },
        }
    }

    fn grade(self) -> Grade {
        let is_real = self == Light::Outside;
        Grade { tone: is_real, bloom: if is_real { 0.04 } else { 0.0 }, ..Grade::default() }
    }
}

/// Ce qu'il faut montrer.
#[derive(Debug)]
pub struct Shot<'a> {
    pub state: &'a State,
    pub poses: &'a [Affine3A],
    pub view: &'a View,
    pub light: Light,
    pub floor: bool,
    /// Taille de l'image, en pixels.
    pub size: (u32, u32),
    pub time: f64,
}

/// Ce que montre une image. La refaire est inutile tant que rien n'y change.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    view: View,
    light: Light,
    floor: bool,
    size: (u32, u32),
    state: u64,
}

#[derive(Debug)]
struct Shown {
    chunk: Arc<Chunk>,
    /// Rien si le GPU n'a pas pu recevoir ce morceau.
    model: Option<ModelId>,
    past: Option<Transform>,
    is_stale: bool,
}

/// Image du modèle dans l'interface.
#[derive(Debug)]
struct Picture {
    target: wgpu::TextureView,
    /// La même image, telle que l'interface la lit.
    pub view: wgpu::TextureView,
    size: (u32, u32),
}

impl Picture {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vue"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[TextureFormat::Rgba8Unorm],
        });
        let view = |format| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(format),
                usage: (format == TextureFormat::Rgba8Unorm)
                    .then_some(wgpu::TextureUsages::TEXTURE_BINDING),
                ..Default::default()
            })
        };
        Self {
            target: view(TextureFormat::Rgba8UnormSrgb),
            view: view(TextureFormat::Rgba8Unorm),
            size,
        }
    }
}

/// Affiche le document. Seuls les morceaux qui changent sont renvoyés au GPU.
#[derive(Debug)]
pub struct Stage {
    renderer: Renderer,
    picture: Picture,
    shown: BTreeMap<Key, Shown>,
    frame: Arc<Model>,
    look: Look,
    past: Option<Seen>,
    settling: u32,
    /// Dernier ennui rencontré, à montrer.
    pub trouble: Option<String>,
}

impl Stage {
    pub fn new(gpu: &Gpu) -> Self {
        let settings = Settings { shadow_distance: 60.0, ..Settings::default() };
        let mut renderer = Renderer::new(gpu, TextureFormat::Rgba8UnormSrgb, settings);
        let plain = Material { lit: false, solid: false, ..Material::new("repères") };
        let look = renderer.add_look(&plain, Shape::Round, 1.0).unwrap_or_default();
        Self {
            renderer,
            picture: Picture::new(gpu, (1, 1)),
            shown: BTreeMap::new(),
            frame: Arc::default(),
            look,
            past: None,
            settling: SETTLING,
            trouble: None,
        }
    }

    pub fn picture(&self) -> &wgpu::TextureView {
        &self.picture.view
    }

    /// Met l'image à jour. Rend vrai s'il faut encore d'autres images pour qu'elle soit finie.
    pub fn draw(&mut self, shot: &Shot<'_>) -> (bool, bool) {
        let size = (shot.size.0.max(1), shot.size.1.max(1));
        let is_resized = self.picture.size != size;
        if is_resized {
            self.picture = Picture::new(self.renderer.gpu(), size);
        }
        let (is_changed, is_complete) = self.sync(shot.state);
        let is_moved = self.is_moved(shot);
        let seen = Seen {
            view: *shot.view,
            light: shot.light,
            floor: shot.floor,
            size,
            state: shot.state.id(),
        };
        if is_changed || is_moved || self.past != Some(seen) {
            self.settling = SETTLING;
            self.past = Some(seen);
        }
        if self.settling == 0 {
            return (is_resized, false);
        }
        self.settling -= 1;
        let scene = self.scene(shot);
        self.renderer.render(&scene, &self.picture.target, size);
        (is_resized, self.settling > 0 || !is_complete)
    }

    fn is_moved(&self, shot: &Shot<'_>) -> bool {
        self.shown.iter().any(|(key, shown)| {
            let pose = shot.poses.get(usize::from(key.0));
            pose.is_some_and(|pose| shown.past.is_some_and(|past| past != place(pose)))
        })
    }

    fn scene(&mut self, shot: &Shot<'_>) -> Scene {
        let mut instances = Vec::with_capacity(self.shown.len());
        for (key, shown) in &mut self.shown {
            let (Some(model), Some(pose)) = (shown.model, shot.poses.get(usize::from(key.0)))
            else {
                continue;
            };
            let transform = place(pose);
            let past = shown.past.replace(transform).unwrap_or(transform);
            if shot.state.is_shown(key.0) {
                instances.push(Instance { past, ..Instance::new(model, transform) });
            }
        }
        let dots = if shot.floor { floor(shot.view, self.look) } else { Vec::new() };
        Scene {
            camera: shot.view.camera(),
            instances,
            dots,
            marks: Vec::new(),
            lamps: Vec::new(),
            environment: shot.light.environment(shot.view),
            grade: shot.light.grade(),
            time: shot.time,
        }
    }

    /// Envoie ce qui a changé. Rend si quelque chose a changé, et si tout est à jour.
    fn sync(&mut self, state: &State) -> (bool, bool) {
        self.adopt(&state.frame);
        let gone: Vec<Key> =
            self.shown.keys().filter(|key| !state.chunks.contains_key(key)).copied().collect();
        let mut is_changed = !gone.is_empty();
        for key in gone {
            if let Some(model) = self.shown.remove(&key).and_then(|shown| shown.model) {
                self.renderer.remove_model(model);
            }
        }

        let is_late = |(key, chunk): &(&Key, &Arc<Chunk>)| {
            let shown = self.shown.get(key);
            shown.is_none_or(|shown| shown.is_stale || !Arc::ptr_eq(&shown.chunk, chunk))
        };
        let late: Vec<(Key, Arc<Chunk>)> =
            state.chunks.iter().filter(is_late).map(|(key, chunk)| (*key, chunk.clone())).collect();
        let start = Instant::now();
        let mut done = 0;
        for batch in late.chunks(UPLOAD_BATCH) {
            if done > 0 && start.elapsed() > UPLOAD_TIME {
                break;
            }
            let frame = &self.frame;
            let models: Vec<Model> =
                batch.par_iter().map(|(_, chunk)| model_of(chunk, frame)).collect();
            for ((key, chunk), model) in batch.iter().zip(models) {
                self.send(*key, chunk.clone(), model);
            }
            done += batch.len();
        }
        is_changed |= done > 0;
        (is_changed, done == late.len())
    }

    fn send(&mut self, key: Key, chunk: Arc<Chunk>, mut model: Model) {
        let mut sent = self.renderer.add_model(&model);
        if let Err(dot_render::RenderError::Material(_)) = &sent {
            // Une règle fautive ne doit pas faire disparaître les points.
            model.materials.iter_mut().for_each(|material| material.rule = None);
            let retried = self.renderer.add_model(&model);
            if let Err(error) = std::mem::replace(&mut sent, retried) {
                self.trouble = Some(error.to_string());
            }
        }
        let model = sent.inspect_err(|error| self.trouble = Some(error.to_string())).ok();
        let old = self.shown.remove(&key);
        let past = old.as_ref().and_then(|old| old.past);
        if let Some(old) = old.and_then(|old| old.model) {
            self.renderer.remove_model(old);
        }
        self.shown.insert(key, Shown { chunk, model, past, is_stale: false });
    }

    /// Note les morceaux dont une matière ou une police a changé.
    fn adopt(&mut self, frame: &Arc<Model>) {
        if Arc::ptr_eq(&self.frame, frame) {
            return;
        }
        let (old, new) = (&self.frame.materials, &frame.materials);
        let changed: Vec<bool> =
            (0..old.len().max(new.len())).map(|index| old.get(index) != new.get(index)).collect();
        let is_reshaped = self.frame.shapes != frame.shapes || self.frame.grid != frame.grid;
        for shown in self.shown.values_mut() {
            let is_concerned = |dot: &Dot| changed.get(usize::from(dot.material)) == Some(&true);
            shown.is_stale |= is_reshaped
                || (changed.contains(&true) && shown.chunk.dots.iter().any(is_concerned));
        }
        self.frame = frame.clone();
    }
}

fn place(pose: &Affine3A) -> Transform {
    let (scale, rotation, position) = pose.to_scale_rotation_translation();
    Transform { position: position.as_dvec3(), rotation, scale: scale.x }
}

/// Modèle d'un seul groupe, où les points sélectionnés se distinguent des autres.
fn model_of(chunk: &Chunk, frame: &Model) -> Model {
    let mut model = Model {
        groups: vec![Group::new("")],
        materials: frame.materials.clone(),
        shapes: frame.shapes.clone(),
        grid: frame.grid,
        dots: chunk.dots.clone(),
        ..Model::default()
    };
    let mut is_used = [false; 256];
    chunk.dots.iter().for_each(|dot| is_used[usize::from(dot.material)] = true);
    for (material, is_used) in model.materials.iter_mut().zip(is_used) {
        if !is_used {
            material.rule = None;
        }
    }
    let first = model.materials.len();
    let has_room = first + 2 <= 256;
    if chunk.chosen.contains(&true) && has_room {
        for solid in [false, true] {
            let glow = Material { emission: 0.55, solid, ..Material::new("sélection") };
            model.materials.push(glow);
        }
    }
    for (dot, chosen) in model.dots.iter_mut().zip(&chunk.chosen) {
        dot.group = 0;
        if *chosen {
            for (value, glow) in dot.color.iter_mut().zip(CHOSEN) {
                *value = (f32::from(*value) * 0.3 + glow * 0.7) as u8;
            }
            if has_room {
                let is_solid =
                    frame.materials.get(usize::from(dot.material)).is_some_and(|m| m.solid);
                dot.material = (first + usize::from(is_solid)) as u8;
            }
        }
    }
    dot_core::build_tree(&mut model);
    model
}

/// Quadrillage du plan de travail, plus fin quand on s'approche.
fn floor(view: &View, look: Look) -> Vec<FreeDot> {
    const LINES: i32 = 24;
    const PER_CELL: i32 = 8;
    let aim = view.aim();
    let step = floor_step(view);
    let axes = plane_axes(view);
    let centre = axes.map(|axis| (aim.focus.dot(axis) / step).round() as i32);
    let size = aim.distance * 0.0017;
    let grey = Vec3::new(128.0, 131.0, 139.0);
    let tones = [
        Vec3::new(214.0, 82.0, 84.0),
        Vec3::new(126.0, 186.0, 84.0),
        Vec3::new(78.0, 134.0, 224.0),
    ];
    let back = Vec3::splat(50.0);
    // Juste derrière le plan : ce qu'on y pose le cache.
    let normal = axes[0].cross(axes[1]);
    let eye = view.camera().position.as_vec3() - aim.focus;
    let sunk = -normal * normal.dot(eye).signum() * size;
    let mut dots = Vec::with_capacity((4 * LINES * LINES * PER_CELL) as usize);
    for (along, across) in [(0, 1), (1, 0)] {
        let axis = axes[along];
        for line in centre[across] - LINES..=centre[across] + LINES {
            let tone = match line {
                0 => tones[axis.abs().max_position()],
                _ if line % 10 == 0 => grey * 0.95,
                _ => grey * 0.62,
            };
            for index in 0..=2 * LINES * PER_CELL {
                let at = (index - LINES * PER_CELL) as f32 / PER_CELL as f32 + centre[along] as f32;
                let place = (axis * at + axes[across] * line as f32) * step;
                let flat = axes[0] * aim.focus.dot(axes[0]) + axes[1] * aim.focus.dot(axes[1]);
                let fade = 1.0 - place.distance(flat) / (step * LINES as f32);
                if fade <= 0.03 {
                    continue;
                }
                let color = back.lerp(tone, (fade * 1.6).min(1.0));
                dots.push(FreeDot {
                    position: (place + sunk).as_dvec3(),
                    velocity: Vec3::ZERO,
                    size,
                    color: color.to_array().map(|value| value as u8),
                    normal: None,
                    look,
                });
            }
        }
    }
    dots
}

/// Côté des carreaux affichés, une puissance de dix.
pub fn floor_step(view: &View) -> f32 {
    10f32.powf((view.aim().distance * 0.12).log10().floor())
}

/// Les deux axes du plan de travail : le sol, ou le plan qui fait face à une vue alignée.
pub fn plane_axes(view: &View) -> [Vec3; 2] {
    let side = view.side().filter(|_| view.flat).map_or(Vec3::Y, |side| side.way().abs());
    match side.max_position() {
        0 => [Vec3::Z, Vec3::Y],
        1 => [Vec3::X, Vec3::Z],
        _ => [Vec3::X, Vec3::Y],
    }
}
