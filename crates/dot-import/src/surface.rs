use std::collections::BTreeMap;

use dot_core::{COVER, Sampler};
use dot_format::{Clip, Dot, Group, MAX_DOT_SIZE, MAX_MATERIALS, Material, Model};
use glam::{Mat2, Vec2, Vec3, Vec4};

use crate::error::{ImportError, Result, check_limit};
use crate::texture::{Texture, Wrap, to_color};
use crate::{Density, Options};

/// Points d'un semis régulier par carré d'un écart de côté.
const FILL: f32 = 0.62;
const DEFAULT_COUNT: u32 = 400_000;
/// En dessous, un point ne se verrait pas.
const FAINTEST: f32 = 0.02;
const DIMMEST: f32 = 1.0e-3;
const ROUGHNESS_LEVELS: f32 = 15.0;
const METALLIC_LEVELS: f32 = 7.0;
pub(crate) const NONE: u32 = u32::MAX;

/// Sommet d'une face, repéré dans les listes de la scène. `NONE` quand l'attribut manque.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Corner {
    pub position: u32,
    pub normal: u32,
    pub uv: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Face {
    pub corners: [Corner; 3],
    pub material: u32,
    pub group: u16,
}

/// Groupes auxquels un sommet est attaché, avec leur poids.
pub(crate) type Binding = [(u16, f32); 4];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Map {
    pub texture: usize,
    pub wrap: [Wrap; 2],
    pub turn: Mat2,
    pub shift: Vec2,
}

impl Map {
    pub fn new(texture: usize) -> Self {
        Self { texture, wrap: [Wrap::Repeat; 2], turn: Mat2::IDENTITY, shift: Vec2::ZERO }
    }
}

/// Aspect d'une surface dans le fichier d'origine. Les couleurs sont en lumière linéaire.
#[derive(Clone, Debug)]
pub(crate) struct Skin {
    pub material: Material,
    pub color: Vec4,
    pub color_map: Option<Map>,
    /// Rugosité dans le vert, métal dans le bleu.
    pub light_map: Option<Map>,
    pub glow: Vec3,
    pub glow_map: Option<Map>,
    /// Opacité sous laquelle la surface est percée.
    pub cutoff: Option<f32>,
}

impl Skin {
    pub fn new(name: &str) -> Self {
        Self {
            material: Material::new(name),
            color: Vec4::ONE,
            color_map: None,
            light_map: None,
            glow: Vec3::ZERO,
            glow_map: None,
            cutoff: None,
        }
    }
}

/// Maillages d'un fichier, prêts à être couverts de points.
#[derive(Default)]
pub(crate) struct Scene {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub uvs: Vec<Vec2>,
    /// Une couleur linéaire par position, ou rien.
    pub colors: Vec<Vec4>,
    /// Une attache par position, ou rien.
    pub bindings: Vec<Binding>,
    pub faces: Vec<Face>,
    pub skins: Vec<Skin>,
    pub textures: Vec<Texture>,
    pub groups: Vec<Group>,
    pub clips: Vec<Clip>,
}

impl Scene {
    fn corners(&self, face: &Face) -> [Vec3; 3] {
        face.corners.map(|corner| self.positions[corner.position as usize])
    }

    fn area(&self, face: &Face) -> f32 {
        let [a, b, c] = self.corners(face);
        let area = (b - a).cross(c - a).length() * 0.5;
        if area.is_finite() { area } else { 0.0 }
    }

    /// Répartit des points sur toutes les faces.
    pub fn cover(self, options: &Options) -> Result<Model> {
        let area: f64 = self.faces.iter().map(|face| f64::from(self.area(face))).sum();
        if area <= 0.0 {
            return Err(ImportError::Empty);
        }
        let spacing = match options.density.unwrap_or(Density::Count(DEFAULT_COUNT)) {
            Density::Spacing(spacing) => spacing,
            Density::Count(count) => {
                (area * f64::from(FILL) / f64::from(count.max(1))).sqrt() as f32
            }
        };
        let spacing = spacing.clamp(1.0e-6, MAX_DOT_SIZE / COVER);
        let count = area / f64::from(spacing * spacing) * f64::from(FILL);
        check_limit("nombre de points", count as u64, options.limits.max_dots.into())?;

        let mut palette = Palette::default();
        let mut samplers: BTreeMap<u16, Sampler> = BTreeMap::new();
        for face in &self.faces {
            let skin = &self.skins[face.material as usize];
            let [a, b, c] = self.corners(face);
            let Some(flat) = (b - a).cross(c - a).try_normalize() else {
                continue;
            };
            let sampler = samplers.entry(face.group).or_insert_with(|| {
                Sampler::new(spacing, options.seed.wrapping_add(face.group.into()))
            });
            let patch = Patch::new(&self, face, spacing);
            sampler.triangle([a, b, c], |position, weights| {
                let look = patch.look(&self, skin, weights)?;
                let mut dot = Dot::new(position.into(), spacing * COVER, look.color)
                    .with_normal(patch.normal(&self, weights, flat).into())
                    .with_material(palette.index(face.material, skin, &look));
                dot.group = patch.group(&self, weights);
                Some(dot)
            });
        }

        let dots = samplers.into_values().flat_map(Sampler::into_dots).collect();
        Ok(Model {
            groups: if self.groups.is_empty() { vec![Group::new("racine")] } else { self.groups },
            materials: palette.materials,
            clips: self.clips,
            ..Model::from_dots(dots)
        })
    }
}

struct Look {
    color: [u8; 4],
    roughness: f32,
    metallic: f32,
    emission: f32,
}

/// Une face et ce qu'il faut pour en lire l'aspect en tout point.
struct Patch<'a> {
    face: &'a Face,
    uvs: [Vec2; 3],
    /// Écart entre deux points, dans l'espace des images.
    stride: f32,
}

impl<'a> Patch<'a> {
    fn new(scene: &Scene, face: &'a Face, spacing: f32) -> Self {
        let uvs = face.corners.map(|corner| scene.uvs.get(corner.uv as usize).copied());
        let uvs = uvs.map(|uv| uv.unwrap_or_default());
        let flat = (uvs[1] - uvs[0]).perp_dot(uvs[2] - uvs[0]).abs() * 0.5;
        Self { face, uvs, stride: (flat / scene.area(face).max(1.0e-20)).sqrt() * spacing }
    }

    fn mix<T>(weights: Vec3, values: [T; 3]) -> T
    where
        T: Copy + std::ops::Mul<f32, Output = T> + std::ops::Add<Output = T>,
    {
        values[0] * weights.x + values[1] * weights.y + values[2] * weights.z
    }

    fn normal(&self, scene: &Scene, weights: Vec3, flat: Vec3) -> Vec3 {
        let normals = self.face.corners.map(|corner| scene.normals.get(corner.normal as usize));
        let [Some(a), Some(b), Some(c)] = normals else {
            return flat;
        };
        let normal = Self::mix(weights, [*a, *b, *c]).normalize_or(flat);
        if normal.is_finite() { normal } else { flat }
    }

    /// Le groupe qui pèse le plus à cet endroit : un point n'est attaché qu'à un seul.
    fn group(&self, scene: &Scene, weights: Vec3) -> u16 {
        if scene.bindings.is_empty() {
            return self.face.group;
        }
        let mut best = (self.face.group, 0.0);
        let bindings = self.face.corners.map(|corner| scene.bindings[corner.position as usize]);
        for (group, _) in bindings.iter().flatten() {
            let pull = |binding: &Binding| {
                binding.iter().filter(|(other, _)| other == group).map(|(_, w)| w).sum::<f32>()
            };
            let total = Self::mix(weights, bindings.each_ref().map(pull));
            if total > best.1 {
                best = (*group, total);
            }
        }
        best.0
    }

    fn look(&self, scene: &Scene, skin: &Skin, weights: Vec3) -> Option<Look> {
        let uv = Self::mix(weights, self.uvs);
        let read = |map: &Option<Map>, read: fn(&Texture, Vec2, [Wrap; 2], f32) -> Vec4| {
            map.as_ref().map(|map| {
                let texture = &scene.textures[map.texture];
                let zoom = map.turn.determinant().abs().sqrt();
                let width = self.stride * zoom * texture.size().max_element();
                read(texture, map.turn * uv + map.shift, map.wrap, width)
            })
        };
        let mut color = skin.color * read(&skin.color_map, Texture::color).unwrap_or(Vec4::ONE);
        if !scene.colors.is_empty() {
            let colors = self.face.corners.map(|corner| scene.colors[corner.position as usize]);
            color *= Self::mix(weights, colors);
        }
        let opacity = match skin.cutoff {
            Some(cutoff) if color.w < cutoff => return None,
            Some(_) => 1.0,
            None => color.w,
        };
        if opacity < FAINTEST {
            return None;
        }
        let light = read(&skin.light_map, Texture::data).unwrap_or(Vec4::ONE);
        let glow =
            skin.glow * read(&skin.glow_map, Texture::color).map_or(Vec3::ONE, Vec4::truncate);
        let strength = glow.max_element();
        // Un point brille de sa propre couleur : là où la surface éclaire, il prend la teinte de
        // cette lumière.
        let (shown, emission) = if strength > color.truncate().max_element().max(DIMMEST) {
            (glow / strength, strength)
        } else {
            (color.truncate(), 0.0)
        };
        Some(Look {
            color: to_color(shown, opacity),
            roughness: skin.material.roughness * light.y,
            metallic: skin.material.metallic * light.z,
            emission,
        })
    }
}

/// Matières du modèle obtenu. Celles d'un fichier varient d'un endroit à l'autre quand elles
/// viennent d'une image : elles sont ramenées à quelques niveaux.
#[derive(Default)]
struct Palette {
    materials: Vec<Material>,
    known: BTreeMap<(u32, [u8; 3]), u8>,
}

impl Palette {
    fn index(&mut self, source: u32, skin: &Skin, look: &Look) -> u8 {
        let light = [
            (look.roughness.clamp(0.0, 1.0) * ROUGHNESS_LEVELS).round() as u8,
            (look.metallic.clamp(0.0, 1.0) * METALLIC_LEVELS).round() as u8,
            // Quatre niveaux par doublement de l'intensité.
            ((1.0 + look.emission).log2() * 4.0).ceil().min(50.0) as u8,
        ];
        if let Some(index) = self.known.get(&(source, light)) {
            return *index;
        }
        let index = if self.materials.len() < MAX_MATERIALS {
            self.materials.push(Material {
                roughness: f32::from(light[0]) / ROUGHNESS_LEVELS,
                metallic: f32::from(light[1]) / METALLIC_LEVELS,
                emission: (f32::from(light[2]) / 4.0).exp2() - 1.0,
                ..skin.material.clone()
            });
            (self.materials.len() - 1) as u8
        } else {
            self.nearest(source, light)
        };
        self.known.insert((source, light), index);
        index
    }

    fn nearest(&self, source: u32, light: [u8; 3]) -> u8 {
        let gap = |key: &(u32, [u8; 3])| {
            let gaps = key.1.iter().zip(light).map(|(a, b)| u32::from(a.abs_diff(b)));
            u32::from(key.0 != source) * 1000 + gaps.sum::<u32>()
        };
        self.known.iter().min_by_key(|(key, _)| gap(key)).map_or(0, |(_, index)| *index)
    }
}
