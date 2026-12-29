use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use dot_core::Transform;
use dot_core::rng::{Rng, hash};
use dot_format::{CustomShape, Dot, FIRST_CUSTOM_SHAPE, Facing, Material, Model, Motion, Shape};
use dot_material::flatten;
use glam::{DVec2, DVec3, IVec2, Vec3};
use rayon::prelude::*;

use crate::pattern::Pattern;
use crate::plants::settle;
use crate::thin::{Thinned, thin};

/// Points d'une tuile de sol, par côté.
const SIDE: u32 = 320;
/// Écart entre deux points d'eau, en écarts entre points du sol.
const WATER_STRIDE: u32 = 4;
/// Diamètre d'un point du sol, en écarts : une grille déplacée au hasard couvre moins bien qu'une
/// répartition choisie.
const SOIL_COVER: f32 = 2.6;
/// Plantes fondues dans une tuile lointaine. Au-delà, une partie est remplacée par de plus grosses.
const MOST_PLANTS: f32 = 50_000.0;
/// Niveau à partir duquel les plantes font partie du sol au lieu d'être des objets.
pub const MERGED: u8 = 3;
/// Niveau à partir duquel l'herbe n'est plus que la couleur du sol.
const BARE: u8 = 2;
/// Dernier niveau pour lequel les plantes ont une version à part.
const FARTHEST: u8 = 11;
/// Une plante plus petite, en écarts entre points du sol, ne se voit plus de loin, sauf si elle
/// couvre le sol au-delà de la part donnée.
const LEAST: f32 = 2.0;
const DENSE: f32 = 0.5;

/// Endroit du sol, tel que le voient les règles d'un paysage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub place: DVec3,
    pub normal: Vec3,
}

impl Spot {
    /// 0 sur un sol plat, 1 sur une paroi.
    pub fn slope(&self) -> f32 {
        1.0 - self.normal.y
    }

    pub fn flat(&self) -> DVec2 {
        DVec2::new(self.place.x, self.place.z)
    }
}

/// Ce qui recouvre un endroit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Soil {
    /// Indice dans les matières du paysage.
    pub material: u8,
    pub color: [u8; 3],
    /// Vigueur de l'herbe, de 0 à 1.
    pub grass: f32,
}

type Height = dyn Fn(DVec2) -> f64 + Send + Sync;
type Dress = dyn Fn(&Spot) -> Soil + Send + Sync;
type Growth = dyn Fn(&Spot, &Soil, &mut Rng) -> Option<[u8; 3]> + Send + Sync;
type Chance = dyn Fn(&Spot, &Soil) -> f32 + Send + Sync;

/// Petite végétation serrée, dont chaque point est une touffe entière : herbe, fleurs, roseaux.
#[derive(Clone)]
pub struct Turf {
    pub shapes: Vec<CustomShape>,
    pub material: Material,
    /// Touffes par unité de surface.
    pub density: f32,
    /// Plus petite et plus grande hauteur.
    pub size: [f32; 2],
    /// Écart entre le sol et le bas des touffes.
    pub lift: f32,
    growth: Arc<Growth>,
}

impl Turf {
    /// Herbe de la couleur du sol, là où il en porte.
    pub fn grass(shapes: Vec<CustomShape>, density: f32, size: [f32; 2]) -> Self {
        let growth = |_: &Spot, soil: &Soil, rng: &mut Rng| {
            (rng.unit() < soil.grass).then(|| {
                let (tone, warm) = (rng.range(0.85, 1.25), rng.range(0.9, 1.15));
                let [r, g, b] = soil.color.map(|part| f32::from(part) * tone);
                [r * warm, g, b * 0.9].map(|part| part.min(255.0) as u8)
            })
        };
        Self::new(shapes, density, size, growth)
    }

    /// `growth` rend la couleur d'une touffe, ou rien là où elle ne pousse pas.
    pub fn new(
        shapes: Vec<CustomShape>,
        density: f32,
        size: [f32; 2],
        growth: impl Fn(&Spot, &Soil, &mut Rng) -> Option<[u8; 3]> + Send + Sync + 'static,
    ) -> Self {
        let material = Material {
            roughness: 0.85,
            translucency: 0.45,
            facing: Facing::Upright,
            motion: Motion::Sway,
            motion_strength: size[1] * 0.4,
            solid: false,
            ..Material::new("herbe")
        };
        Self { shapes, material, density, size, lift: 0.0, growth: Arc::new(growth) }
    }

    /// Fleurs vues de face, posées au bout de tiges de la hauteur donnée.
    pub fn raised(mut self, lift: f32) -> Self {
        self.lift = lift;
        self.material.facing = Facing::Surface;
        self
    }
}

/// Grande plante ou rocher, semé çà et là. De près c'est un objet, de loin une partie du sol.
#[derive(Clone)]
pub struct Plant {
    pub models: Vec<Arc<Model>>,
    /// Plantes par unité de surface, là où leur chance vaut un.
    pub density: f32,
    pub scale: [f32; 2],
    /// Part de la pente suivie : 0 pour un arbre, 1 pour un rocher.
    pub lean: f32,
    pub sink: f32,
    chance: Arc<Chance>,
    far: Vec<Vec<Thinned>>,
    /// Plus grande dimension des modèles.
    extent: f32,
}

impl Plant {
    /// `chance` dit, de 0 à 1, si la plante peut pousser à un endroit.
    pub fn new(
        models: Vec<Model>,
        density: f32,
        chance: impl Fn(&Spot, &Soil) -> f32 + Send + Sync + 'static,
    ) -> Self {
        let extent = |model: &Model| {
            let bounds = model.bounds();
            bounds.map_or(0.0, |b| (Vec3::from(b.max) - Vec3::from(b.min)).max_element())
        };
        Self {
            extent: models.iter().map(extent).fold(0.0, f32::max),
            models: models.into_iter().map(Arc::new).collect(),
            density,
            scale: [0.8, 1.2],
            lean: 0.0,
            sink: 0.0,
            chance: Arc::new(chance),
            far: Vec::new(),
        }
    }

    pub fn scaled(self, low: f32, high: f32) -> Self {
        Self { scale: [low, high], ..self }
    }

    pub fn leaning(self, lean: f32, sink: f32) -> Self {
        Self { lean, sink, ..self }
    }
}

/// Nappe d'eau horizontale, partout où le sol passe sous son niveau.
#[derive(Clone, Debug, PartialEq)]
pub struct Water {
    pub level: f64,
    pub shallow: [u8; 3],
    pub deep: [u8; 3],
    /// Profondeur à laquelle le fond disparaît.
    pub clarity: f32,
    pub material: Material,
}

impl Water {
    pub fn at(level: f64) -> Self {
        let material = Material {
            roughness: 0.06,
            motion: Motion::Wave,
            motion_strength: 0.12,
            solid: false,
            ..Material::new("eau")
        };
        Self { level, shallow: [46, 88, 80], deep: [8, 28, 36], clarity: 2.2, material }
    }

    /// Hauteur des vagues, du creux à la crête.
    pub fn waves(mut self, height: f32) -> Self {
        self.material.motion_strength = height * 0.5;
        self
    }
}

/// Paysage sans bords, décrit par des règles et fabriqué morceau par morceau.
#[derive(Clone)]
pub struct Land {
    height: Arc<Height>,
    dress: Arc<Dress>,
    pub materials: Vec<Material>,
    pub turf: Vec<Turf>,
    pub plants: Vec<Plant>,
    pub water: Option<Water>,
    spacing: f32,
    pub seed: u32,
    pattern: Arc<Pattern>,
}

impl fmt::Debug for Land {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (turf, plants) = (self.turf.len(), self.plants.len());
        f.debug_struct("Land")
            .field("materials", &self.materials.len())
            .field("turf", &turf)
            .field("plants", &plants)
            .field("water", &self.water)
            .field("spacing", &self.spacing)
            .finish_non_exhaustive()
    }
}

/// Carré de sol. Chaque niveau double son côté et l'écart entre ses points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TileKey {
    pub level: u8,
    pub x: i32,
    pub z: i32,
}

impl TileKey {
    pub fn parent(self) -> Self {
        Self { level: self.level + 1, x: self.x.div_euclid(2), z: self.z.div_euclid(2) }
    }

    pub fn children(self) -> [Self; 4] {
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, z)| Self {
            level: self.level.saturating_sub(1),
            x: self.x * 2 + x,
            z: self.z * 2 + z,
        })
    }
}

/// Points d'un carré de sol, dans le repère du monde.
#[derive(Clone, Debug)]
pub struct Tile {
    pub ground: Model,
    /// Herbe, et plantes trop lointaines pour être des objets.
    pub cover: Option<Model>,
    pub water: Option<Model>,
}

/// Plante à poser dans le monde.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rooted {
    pub plant: usize,
    pub model: usize,
    pub transform: Transform,
    pub tint: [u8; 3],
}

impl Land {
    /// `dress` rend ce qui recouvre chaque endroit, dont la matière est prise dans `materials`.
    pub fn new(
        height: impl Fn(DVec2) -> f64 + Send + Sync + 'static,
        materials: Vec<Material>,
        dress: impl Fn(&Spot) -> Soil + Send + Sync + 'static,
    ) -> Self {
        Self {
            height: Arc::new(height),
            dress: Arc::new(dress),
            materials,
            turf: Vec::new(),
            plants: Vec::new(),
            water: None,
            spacing: 0.1,
            seed: 1,
            pattern: Arc::new(Pattern::new(SIDE)),
        }
    }

    /// Écart entre deux points du sol, là où il est le plus fin.
    pub fn with_spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing.clamp(1.0e-3, 1.0e3);
        // La version lointaine des plantes suit la finesse du sol.
        std::mem::take(&mut self.plants).into_iter().fold(self, Self::with_plant)
    }

    pub fn with_turf(mut self, turf: Turf) -> Self {
        self.turf.push(turf);
        self
    }

    /// Prépare aussi les versions lointaines de la plante.
    pub fn with_plant(mut self, mut plant: Plant) -> Self {
        let far = |model: &Arc<Model>| {
            // Une règle invalide sera signalée au chargement du modèle lui-même.
            let model = flatten(Model::clone(model)).unwrap_or_default();
            let levels = (MERGED..=FARTHEST).into_par_iter();
            levels.map(|level| thin(&model, self.far_cell(level))).collect()
        };
        plant.far = plant.models.par_iter().map(far).collect();
        self.plants.push(plant);
        self
    }

    pub fn with_water(self, water: Water) -> Self {
        Self { water: Some(water), ..self }
    }

    pub fn height(&self, place: DVec2) -> f64 {
        let height = (self.height)(place);
        if height.is_finite() { height } else { 0.0 }
    }

    pub fn spot(&self, place: DVec2, reach: f64) -> Spot {
        let slope = |axis: DVec2| {
            (self.height(place + axis * reach) - self.height(place - axis * reach)) / (2.0 * reach)
        };
        let normal = DVec3::new(-slope(DVec2::X), 1.0, -slope(DVec2::Y)).normalize();
        Spot { place: DVec3::new(place.x, self.height(place), place.y), normal: normal.as_vec3() }
    }

    pub fn soil(&self, spot: &Spot) -> Soil {
        (self.dress)(spot)
    }

    /// Côté d'une tuile.
    pub fn side(&self, level: u8) -> f64 {
        f64::from(self.step(level)) * f64::from(SIDE)
    }

    fn step(&self, level: u8) -> f32 {
        self.spacing * f32::from(level.min(30)).exp2()
    }

    fn far_cell(&self, level: u8) -> f32 {
        self.step(level) * 1.4
    }

    pub fn tile(&self, key: TileKey) -> Tile {
        let step = f64::from(self.step(key.level));
        let lattice = Lattice::new(self, self.corner(key), step, SIDE);
        let mut ground = self.ground(key, &lattice);
        if key.level > 0 {
            // De si loin, le GPU n'ajoutera jamais de détails. Une règle invalide sera signalée au
            // chargement.
            ground = flatten(ground.clone()).unwrap_or(ground);
        }
        let mut cover = self.cover(key, &lattice);
        if key.level >= MERGED {
            self.merge_plants(key, &lattice, &mut cover);
        }
        let water = self.water.as_ref().and_then(|water| self.flood(key, water, &lattice));
        Tile { ground, cover: (!cover.dots.is_empty()).then_some(cover), water }
    }

    fn corner(&self, key: TileKey) -> DVec2 {
        DVec2::new(f64::from(key.x), f64::from(key.z)) * self.side(key.level)
    }

    fn ground(&self, key: TileKey, lattice: &Lattice) -> Model {
        let step = self.step(key.level);
        // Rien ne se voit au fond d'une eau profonde.
        let floor = self.water.as_ref().map(|water| water.level - f64::from(water.clarity) * 3.5);
        let grow = |(cell, shift): &(IVec2, DVec2)| {
            let spot = lattice.spot(*cell, *shift);
            if floor.is_some_and(|floor| spot.place.y < floor) {
                return None;
            }
            let soil = self.soil(&spot);
            let [r, g, b] = soil.color;
            // Une pente étire l'écart entre deux points voisins de la grille.
            let size = step * SOIL_COVER * (1.0 / spot.normal.y.max(0.35)).sqrt();
            let dot = Dot::new(spot.place.as_vec3().into(), size, [r, g, b, 255]);
            Some(dot.with_normal(spot.normal.into()).with_material(soil.material))
        };
        let dots: Vec<Option<Dot>> = self.pattern.spots.iter().map(grow).collect();
        let corner = self.corner(key).as_vec2().to_array();
        let (dots, tree) = self.pattern.arrange(&dots, corner, step);
        Model { dots, tree: Some(tree), materials: self.materials.clone(), ..Model::new() }
    }

    /// Tirages propres à une case du monde : les mêmes à chaque visite.
    fn rng(&self, cell: IVec2, kind: u32) -> Rng {
        let place = hash(cell.x as u32 ^ hash(cell.y as u32));
        Rng::new(u64::from(hash(kind ^ hash(self.seed))) << 32 | u64::from(place))
    }

    fn cover(&self, key: TileKey, lattice: &Lattice) -> Model {
        let mut model = Model { materials: Vec::new(), ..Model::new() };
        if key.level < BARE {
            for (kind, turf) in self.turf.iter().enumerate() {
                self.sow(key, kind as u32, turf, lattice, &mut model);
            }
        }
        model
    }

    /// Cases du monde, de côté fixe, dont le coin est dans une tuile. Leurs tirages ne dépendent
    /// pas du niveau : une touffe ou un arbre est au même endroit vu de près ou de loin.
    fn cells(&self, key: TileKey, density: f32) -> (f64, impl Iterator<Item = IVec2> + use<>) {
        let cell = f64::from(density.clamp(1.0e-9, 1.0e3)).sqrt().recip();
        let corner = self.corner(key);
        let first = (corner / cell).ceil().as_ivec2();
        let last = ((corner + self.side(key.level)) / cell).ceil().as_ivec2();
        let all = (first.y..last.y).flat_map(move |z| (first.x..last.x).map(move |x| (x, z)));
        (cell, all.map(IVec2::from))
    }

    fn sow(&self, key: TileKey, kind: u32, turf: &Turf, lattice: &Lattice, model: &mut Model) {
        if turf.shapes.is_empty() || turf.density <= 0.0 {
            return;
        }
        // Au niveau le plus lointain, une touffe sur trois, plus large, remplace les autres.
        let thrift = if key.level + 1 == BARE { 3.0f32 } else { 1.0 };
        let first = FIRST_CUSTOM_SHAPE + model.shapes.len() as u8;
        let material = model.materials.len() as u8;
        model.shapes.extend(turf.shapes.iter().cloned());
        model.materials.push(turf.material.clone());
        let shore = self.water.as_ref().map(|water| water.level);
        let is_upright = turf.material.facing == Facing::Upright;
        let (side, cells) = self.cells(key, turf.density);
        for cell in cells {
            let mut rng = self.rng(cell, 100 + kind);
            if rng.unit() * thrift >= 1.0 {
                continue;
            }
            let shift = DVec2::new(rng.unit().into(), rng.unit().into());
            let spot = lattice.around((cell.as_dvec2() + shift) * side);
            if shore.is_some_and(|shore| spot.place.y < shore - 0.4) {
                continue;
            }
            let soil = self.soil(&spot);
            let Some([r, g, b]) = (turf.growth)(&spot, &soil, &mut rng) else {
                continue;
            };
            let size = rng.range(turf.size[0], turf.size[1]) * thrift.powf(0.35);
            let rise = if is_upright { size * 0.46 } else { turf.lift * rng.range(0.8, 1.15) };
            let place = spot.place + DVec3::Y * f64::from(rise);
            let normal = if is_upright {
                spot.normal + Vec3::Y * 0.5
            } else {
                Vec3::Y + rng.direction() * 0.6
            };
            let mut dot = Dot::new(place.as_vec3().into(), size, [r, g, b, 255])
                .with_normal(normal.normalize_or(Vec3::Y).into())
                .with_material(material);
            dot.shape = first + rng.below(turf.shapes.len() as u32) as u8;
            model.dots.push(dot);
        }
    }

    fn merge_plants(&self, key: TileKey, lattice: &Lattice, model: &mut Model) {
        let material = model.materials.len() as u8;
        model.materials.push(Material {
            roughness: 0.9,
            translucency: 0.3,
            solid: false,
            ..Material::new("lointain")
        });
        let (area, step) = (self.side(key.level).powi(2) as f32, self.step(key.level));
        for (index, plant) in self.plants.iter().enumerate() {
            let crowd = (area * plant.density / MOST_PLANTS).max(1.0);
            let size = plant.extent * (plant.scale[0] + plant.scale[1]) * 0.5;
            if size * crowd.sqrt() < step * LEAST && size * size * plant.density < DENSE {
                continue;
            }
            for rooted in self.root(key, index, crowd, |place| lattice.around(place)) {
                let version = usize::from(key.level.min(FARTHEST) - MERGED);
                let Some(far) = plant.far.get(rooted.model).and_then(|far| far.get(version)) else {
                    continue;
                };
                let grow = crowd.sqrt();
                let turn = rooted.transform.rotation;
                for thin in far {
                    let place = rooted.transform.apply(thin.position.as_dvec3());
                    let [r, g, b] = thin.color;
                    let size = thin.size * rooted.transform.scale * grow;
                    let dot = Dot::new(place.as_vec3().into(), size, [r, g, b, 255])
                        .with_normal((turn * thin.normal).into())
                        .with_shape(Shape::Round);
                    model.dots.push(dot.with_material(material));
                }
            }
        }
    }

    /// Plantes d'un carré de sol, à poser comme des objets.
    pub fn rooted(&self, key: TileKey) -> Vec<Rooted> {
        let spot = |place| self.spot(place, 0.4);
        (0..self.plants.len()).flat_map(|index| self.root(key, index, 1.0, spot)).collect()
    }

    fn root(
        &self,
        key: TileKey,
        index: usize,
        crowd: f32,
        spot: impl Fn(DVec2) -> Spot,
    ) -> Vec<Rooted> {
        let plant = &self.plants[index];
        if plant.models.is_empty() || plant.density <= 0.0 {
            return Vec::new();
        }
        let (side, cells) = self.cells(key, plant.density);
        let grow = |cell: IVec2| {
            let mut rng = self.rng(cell, 200 + index as u32);
            if rng.unit() * crowd >= 1.0 {
                return None;
            }
            let shift = DVec2::new(rng.unit().into(), rng.unit().into());
            let spot = spot((cell.as_dvec2() + shift * 0.9) * side);
            let shore = self.water.as_ref().map(|water| water.level + 0.05);
            if shore.is_some_and(|shore| spot.place.y < shore)
                || rng.unit() >= (plant.chance)(&spot, &self.soil(&spot))
            {
                return None;
            }
            let scale = rng.range(plant.scale[0], plant.scale[1]);
            let turn = settle(spot.normal, plant.lean, rng.range(0.0, 7.0));
            let (tone, warm) = (rng.range(0.86, 1.0) * 255.0, rng.range(0.94, 1.0));
            let place = spot.place - DVec3::Y * f64::from(plant.sink * scale);
            Some(Rooted {
                plant: index,
                model: rng.below(plant.models.len() as u32) as usize,
                transform: Transform::at(place).rotated(turn).scaled(scale),
                tint: [tone as u8, (tone * warm) as u8, (tone * warm * warm) as u8],
            })
        };
        cells.filter_map(grow).collect()
    }

    fn flood(&self, key: TileKey, water: &Water, lattice: &Lattice) -> Option<Model> {
        let count = SIDE / WATER_STRIDE;
        let step = self.side(key.level) / f64::from(count);
        let (corner, origin) = (self.corner(key), IVec2::new(key.x, key.z) * count as i32);
        let mut dots = Vec::new();
        for index in 0..count * count {
            let cell = IVec2::new((index % count) as i32, (index / count) as i32);
            let mut rng = self.rng(origin + cell, 300 + u32::from(key.level));
            let shift = DVec2::new(rng.range(0.2, 0.8).into(), rng.range(0.2, 0.8).into());
            // Un point d'eau dont le bord atteint le rivage doit exister.
            let lowest = lattice.lowest(cell * WATER_STRIDE as i32, WATER_STRIDE as i32);
            if lowest > water.level + f64::from(water.material.motion_strength) {
                continue;
            }
            let spot = lattice.around(corner + (cell.as_dvec2() + shift) * step);
            let depth = (water.level - spot.place.y).max(0.0) as f32;
            let murk = 1.0 - (-depth / water.clarity.max(0.01)).exp();
            let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * murk) as u8;
            let color = [0, 1, 2].map(|part| mix(water.shallow[part], water.deep[part]));
            let alpha = (0.3 + 0.7 * murk) * 255.0;
            let place = DVec3::new(spot.place.x, water.level, spot.place.z).as_vec3();
            let color = [color[0], color[1], color[2], alpha as u8];
            let dot = Dot::new(place.into(), step as f32 * SOIL_COVER, color);
            dots.push(dot.with_normal(Vec3::Y.into()));
        }
        (!dots.is_empty()).then(|| Model {
            dots,
            materials: vec![water.material.clone()],
            ..Model::new()
        })
    }
}

/// Hauteurs du sol aux coins d'une grille, assez serrée pour interpoler entre elles.
struct Lattice {
    corner: DVec2,
    step: f64,
    count: usize,
    heights: Vec<f64>,
}

impl Lattice {
    fn new(land: &Land, corner: DVec2, step: f64, count: u32) -> Self {
        // Une rangée de plus de chaque côté donne les pentes jusqu'au bord.
        let count = count as usize + 3;
        let height = |index: usize| {
            let cell = DVec2::new((index % count) as f64 - 1.0, (index / count) as f64 - 1.0);
            land.height(corner + cell * step)
        };
        Self { corner, step, count, heights: (0..count * count).map(height).collect() }
    }

    fn at(&self, x: i32, z: i32) -> f64 {
        self.heights[(z + 1) as usize * self.count + (x + 1) as usize]
    }

    fn spot(&self, cell: IVec2, shift: DVec2) -> Spot {
        let blend = |value: &dyn Fn(i32, i32) -> f64| {
            let row = |z: i32| {
                let (a, b) = (value(cell.x, z), value(cell.x + 1, z));
                a + (b - a) * shift.x
            };
            let (a, b) = (row(cell.y), row(cell.y + 1));
            a + (b - a) * shift.y
        };
        let height = blend(&|x, z| self.at(x, z));
        let east = blend(&|x, z| self.at(x + 1, z) - self.at(x - 1, z));
        let south = blend(&|x, z| self.at(x, z + 1) - self.at(x, z - 1));
        let normal = DVec3::new(-east, 2.0 * self.step, -south).normalize();
        let flat = self.corner + (cell.as_dvec2() + shift) * self.step;
        Spot { place: DVec3::new(flat.x, height, flat.y), normal: normal.as_vec3() }
    }

    fn around(&self, place: DVec2) -> Spot {
        let spot = (place - self.corner) / self.step;
        let cell = spot.floor().clamp(DVec2::ZERO, DVec2::splat(self.count as f64 - 4.0));
        self.spot(cell.as_ivec2(), spot - cell)
    }

    fn lowest(&self, cell: IVec2, side: i32) -> f64 {
        let around: Range<i32> = -1..side + 2;
        let corners = around.clone().flat_map(|z| around.clone().map(move |x| (x, z)));
        let heights = corners.map(|(x, z)| {
            let last = self.count as i32 - 2;
            self.at((cell.x + x).min(last), (cell.y + z).min(last))
        });
        heights.fold(f64::MAX, f64::min)
    }
}
