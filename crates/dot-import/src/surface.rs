use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};

use dot_core::{COVER, Place, cover_triangles};
use dot_format::{Clip, Dot, Group, MAX_DOT_SIZE, MAX_MATERIALS, Material, Model};
use glam::{Mat2, Vec2, Vec3, Vec4};
use rayon::prelude::*;

use crate::error::{ImportError, Result, check_limit};
use crate::texture::{Coverage, Texture, Wrap, to_color};
use crate::{Density, Options, tidy_name};

/// Points d'un semis régulier par carré d'un écart de côté.
const FILL: f32 = 0.62;
const DEFAULT_COUNT: u32 = 400_000;
/// En dessous, un point ne se verrait pas.
const FAINTEST: f32 = 0.02;
const DIMMEST: f32 = 1.0e-3;
/// Paliers de rugosité et de métal, du plus fin au plus grossier.
const SHADES: [[f32; 2]; 5] = [[15.0, 7.0], [7.0, 3.0], [7.0, 1.0], [3.0, 1.0], [1.0, 1.0]];
/// Matières qu'un modèle importé peut compter sans devenir pénible à modifier.
const MANY_MATERIALS: usize = 64;
/// Aspects comparés deux à deux pour choisir ces matières.
const MANY_SHADES: usize = 512;
/// Cosinus de la plus forte inclinaison donnée à un point par une carte de normales : au-delà, il
/// ne couvrirait plus la surface où il est posé.
const STEEPEST: f32 = 0.82;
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

    fn place(&self, uv: Vec2) -> Vec2 {
        self.turn * uv + self.shift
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
    /// Carte de normales et sa force.
    pub relief_map: Option<(Map, f32)>,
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
            relief_map: None,
            cutoff: None,
        }
    }

    fn maps(&self) -> impl Iterator<Item = &Map> {
        let relief = self.relief_map.as_ref().map(|(map, _)| map);
        [&self.color_map, &self.light_map, &self.glow_map].into_iter().flatten().chain(relief)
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

    fn perimeter(&self, face: &Face) -> f32 {
        let [a, b, c] = self.corners(face);
        a.distance(b) + b.distance(c) + c.distance(a)
    }

    /// Répartit des points sur toutes les faces.
    pub fn cover(mut self, options: &Options) -> Result<Model> {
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
        // Des aiguilles sans surface peuvent avoir des arêtes de n'importe quelle longueur.
        let length = self.faces.iter().map(|face| f64::from(self.perimeter(face))).sum::<f64>();
        let rows = length / f64::from(spacing);
        let most = (count * 32.0 + self.faces.len() as f64 * 64.0)
            .min(f64::from(options.limits.max_dots) / 3.0);

        self.reduce_textures();
        let mut by_group: BTreeMap<u16, Vec<&Face>> = BTreeMap::new();
        for face in &self.faces {
            by_group.entry(face.group).or_default().push(face);
        }
        let covered: Vec<Covered> = by_group
            .into_par_iter()
            .map(|(group, faces)| {
                let seed = options.seed.wrapping_add(group.into());
                self.cover_group(&faces, spacing, seed, rows <= most)
            })
            .collect();
        let (dots, lights): (Vec<_>, Vec<_>) = covered.into_iter().unzip();
        let (mut dots, lights) = (dots.concat(), lights.concat());
        let materials = share_materials(&self.skins, &lights, &mut dots);
        Ok(Model {
            groups: if self.groups.is_empty() { vec![Group::new("racine")] } else { self.groups },
            materials,
            clips: self.clips,
            ..Model::from_dots(dots)
        })
    }

    /// Prépare chaque image en ne gardant que ce que les faces en montrent.
    fn reduce_textures(&mut self) {
        let mut textures = std::mem::take(&mut self.textures);
        textures.par_iter_mut().enumerate().for_each(|(index, texture)| {
            let maps: Vec<Vec<&Map>> = self
                .skins
                .iter()
                .map(|skin| skin.maps().filter(|map| map.texture == index).collect())
                .collect();
            let mut coverage = Coverage::new(texture.size());
            for face in &self.faces {
                for map in &maps[face.material as usize] {
                    coverage.add(self.uvs_of(face).map(|uv| map.place(uv)), map.wrap);
                }
            }
            let is_color = |skin: &Skin| {
                let maps = [&skin.color_map, &skin.glow_map];
                maps.into_iter().flatten().any(|map| map.texture == index)
            };
            texture.reduce(coverage, self.skins.iter().any(is_color));
        });
        self.textures = textures;
    }

    fn uvs_of(&self, face: &Face) -> [Vec2; 3] {
        face.corners.map(|corner| self.uvs.get(corner.uv as usize).copied().unwrap_or_default())
    }

    fn cover_group(&self, faces: &[&Face], spacing: f32, seed: u64, is_aligned: bool) -> Covered {
        let triangles: Vec<[Vec3; 3]> = faces.iter().map(|face| self.corners(face)).collect();
        let normal = |index: usize, weights| {
            let [a, b, c] = triangles[index];
            smooth_normal(self, faces[index], weights, (b - a).cross(c - a).normalize_or_zero())
        };
        let dress = |place: &Place| {
            let face = faces[place.face];
            let skin = &self.skins[face.material as usize];
            let patch = Patch::new(self, face, skin, spacing);
            let look = patch.look(self, skin, place.weights)?;
            let normal = patch.relief(self, place.weights, place.normal);
            let mut dot = Place { normal, ..*place }.dot(look.color);
            dot.group = patch.group(self, place.weights);
            let light = Light {
                skin: face.material,
                roughness: look.roughness,
                metallic: look.metallic,
                emission: look.emission,
            };
            Some((dot, light))
        };
        cover_triangles(&triangles, spacing, seed, is_aligned, normal, dress).into_iter().unzip()
    }
}

/// Normale d'une face en un point, adoucie si le fichier en donne une à chaque sommet.
fn smooth_normal(scene: &Scene, face: &Face, weights: Vec3, flat: Vec3) -> Vec3 {
    let normals = face.corners.map(|corner| scene.normals.get(corner.normal as usize));
    let [Some(a), Some(b), Some(c)] = normals else {
        return flat;
    };
    let normal = (*a * weights.x + *b * weights.y + *c * weights.z).normalize_or(flat);
    if normal.is_finite() { normal } else { flat }
}

/// Points d'un groupe, et ce que la lumière fait de chacun.
type Covered = (Vec<Dot>, Vec<Light>);

#[derive(Clone, Copy, Debug)]
struct Light {
    skin: u32,
    roughness: f32,
    metallic: f32,
    emission: f32,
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
    relief: Option<Relief<'a>>,
}

/// Carte de normales, et directions de la surface qui suivent ses deux axes.
struct Relief<'a> {
    map: &'a Map,
    strength: f32,
    right: Vec3,
    up: Vec3,
}

impl<'a> Patch<'a> {
    fn new(scene: &Scene, face: &'a Face, skin: &'a Skin, spacing: f32) -> Self {
        let uvs = scene.uvs_of(face);
        let flat = (uvs[1] - uvs[0]).perp_dot(uvs[2] - uvs[0]).abs() * 0.5;
        let stride = (flat / scene.area(face).max(1.0e-20)).sqrt() * spacing;
        let relief = skin.relief_map.as_ref().and_then(|(map, strength)| {
            let [a, b, c] = scene.corners(face);
            let [ua, ub, uc] = uvs.map(|uv| map.place(uv));
            let (du, dv) = (ub - ua, uc - ua);
            let area = du.perp_dot(dv);
            let right = ((b - a) * dv.y - (c - a) * du.y) / area;
            // L'axe vertical d'une carte de normales monte, celui des images descend.
            let up = ((b - a) * dv.x - (c - a) * du.x) / area;
            (right.is_finite() && up.is_finite() && area != 0.0).then_some(Relief {
                map,
                strength: *strength,
                right,
                up,
            })
        });
        Self { face, uvs, stride, relief }
    }

    fn mix<T>(weights: Vec3, values: [T; 3]) -> T
    where
        T: Copy + std::ops::Mul<f32, Output = T> + std::ops::Add<Output = T>,
    {
        values[0] * weights.x + values[1] * weights.y + values[2] * weights.z
    }

    fn read(
        &self,
        scene: &Scene,
        map: &Map,
        weights: Vec3,
        read: fn(&Texture, Vec2, [Wrap; 2], f32) -> Vec4,
    ) -> Vec4 {
        let texture = &scene.textures[map.texture];
        let zoom = map.turn.determinant().abs().sqrt();
        let width = self.stride * zoom * texture.size().max_element() as f32;
        read(texture, map.place(Self::mix(weights, self.uvs)), map.wrap, width)
    }

    /// Normale inclinée par la carte de normales.
    fn relief(&self, scene: &Scene, weights: Vec3, normal: Vec3) -> Vec3 {
        let Some(relief) = &self.relief else {
            return normal;
        };
        let slope = self.read(scene, relief.map, weights, Texture::data).truncate() * 2.0 - 1.0;
        let along = |axis: Vec3| (axis - normal * normal.dot(axis)).normalize_or_zero();
        let tilt = (along(relief.right) * slope.x + along(relief.up) * slope.y) * relief.strength;
        let tilted = (normal * slope.z.max(0.05) + tilt).normalize_or(normal);
        let rise = tilted.dot(normal);
        if rise >= STEEPEST {
            return tilted;
        }
        let side = (tilted - normal * rise).normalize_or_zero();
        normal * STEEPEST + side * (1.0 - STEEPEST * STEEPEST).sqrt()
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
        let read =
            |map: &Option<Map>, read| map.as_ref().map(|map| self.read(scene, map, weights, read));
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

/// Aspect ramené à des paliers : matière d'origine, rugosité, métal et lumière émise.
type Shade = (u32, [u8; 3]);

fn shade(light: &Light) -> Shade {
    let unit = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    // Quatre paliers par doublement de l'intensité.
    let emission = ((1.0 + light.emission).log2() * 4.0).ceil().min(63.0) as u8;
    (light.skin, [unit(light.roughness), unit(light.metallic), emission])
}

/// Aspects proches d'une même matière, et leur moyenne.
struct Blend {
    mean: Vec3,
    weight: f32,
    shades: Vec<Shade>,
}

impl Blend {
    /// Ce que coûte la fusion : plus il y a de points et plus leur aspect change, plus elle se voit.
    fn cost(&self, other: &Self) -> f32 {
        // Une surface éteinte ne partage pas la matière d'une surface qui éclaire.
        if (self.mean.z > 0.0) != (other.mean.z > 0.0) {
            return f32::INFINITY;
        }
        let shared = self.weight * other.weight / (self.weight + other.weight);
        self.mean.distance_squared(other.mean) * shared
    }

    fn merge(&mut self, other: Self) {
        let weight = self.weight + other.weight;
        self.mean = (self.mean * self.weight + other.mean * other.weight) / weight;
        self.weight = weight;
        self.shades.extend(other.shades);
    }
}

/// Regroupe les aspects en au plus `most` matières, sans jamais mélanger deux matières d'origine.
fn blend(uses: &BTreeMap<Shade, u32>, most: usize) -> BTreeMap<u32, Vec<Blend>> {
    let mut blends: BTreeMap<u32, Vec<Blend>> = BTreeMap::new();
    for steps in SHADES {
        let mut groups: BTreeMap<Shade, Blend> = BTreeMap::new();
        for ((skin, light), count) in uses {
            let mean = Vec3::from(light.map(f32::from)) / Vec3::new(255.0, 255.0, 16.0);
            let step = (mean * Vec3::new(steps[0], steps[1], 16.0)).round();
            let own = Blend { mean, weight: *count as f32, shades: vec![(*skin, *light)] };
            match groups.entry((*skin, step.to_array().map(|value| value as u8))) {
                Entry::Vacant(place) => drop(place.insert(own)),
                Entry::Occupied(mut group) => group.get_mut().merge(own),
            }
        }
        let is_enough = groups.len() <= MANY_SHADES;
        blends.clear();
        for ((skin, _), group) in groups {
            blends.entry(skin).or_default().push(group);
        }
        if is_enough {
            break;
        }
    }

    let mut count: usize = blends.values().map(Vec::len).sum();
    while count > most {
        let pairs = blends.iter().flat_map(|(skin, blends)| {
            (1..blends.len())
                .flat_map(move |b| (0..b).map(move |a| (*skin, a, b, blends[a].cost(&blends[b]))))
        });
        let Some((skin, a, b, cost)) = pairs.min_by(|x, y| x.3.total_cmp(&y.3)) else {
            break;
        };
        if cost == f32::INFINITY {
            break;
        }
        if let Some(blends) = blends.get_mut(&skin) {
            let other = blends.swap_remove(b);
            blends[a].merge(other);
        }
        count -= 1;
    }
    blends
}

/// Crée les matières du modèle et les distribue aux points. Quand un fichier règle la lumière par
/// une image, elle varie d'un point à l'autre : les aspects proches partagent une matière.
fn share_materials(skins: &[Skin], lights: &[Light], dots: &mut [Dot]) -> Vec<Material> {
    let mut uses: BTreeMap<Shade, u32> = BTreeMap::new();
    for light in lights {
        *uses.entry(shade(light)).or_default() += 1;
    }
    let mut materials: Vec<Material> = Vec::new();
    let mut index_of: HashMap<Shade, u8> = HashMap::new();
    for (skin, mut blends) in blend(&uses, MANY_MATERIALS) {
        blends.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        let source = &skins[skin as usize].material;
        for (rank, blend) in blends.into_iter().enumerate() {
            let material = Material {
                name: match rank {
                    0 => source.name.clone(),
                    _ => tidy_name(Some(&format!("{} {}", source.name, rank + 1)), String::new),
                },
                roughness: blend.mean.x,
                metallic: blend.mean.y,
                emission: (blend.mean.z * 4.0).exp2() - 1.0,
                ..source.clone()
            };
            let index = if materials.len() < MAX_MATERIALS {
                materials.push(material);
                materials.len() - 1
            } else {
                closest(&materials, &material)
            };
            index_of.extend(blend.shades.iter().map(|shade| (*shade, index as u8)));
        }
    }
    for (dot, light) in dots.iter_mut().zip(lights) {
        dot.material = index_of[&shade(light)];
    }
    materials
}

/// Un fichier peut avoir plus de matières que le format n'en permet.
fn closest(materials: &[Material], wanted: &Material) -> usize {
    let gap = |material: &Material| {
        let kind = f32::from(u8::from(material.lit != wanted.lit))
            + f32::from(u8::from(material.solid != wanted.solid));
        kind * 4.0
            + (material.roughness - wanted.roughness).abs()
            + (material.metallic - wanted.metallic).abs()
            + (material.emission - wanted.emission).abs().min(4.0)
    };
    let gaps = materials.iter().map(gap).enumerate();
    gaps.min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(index, _)| index)
}
