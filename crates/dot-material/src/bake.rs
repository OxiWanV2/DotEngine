use std::collections::BTreeMap;

use dot_core::pack::{FACES, Origin, dot_seed};
use dot_core::rng::{hash, unit};
use dot_core::voxel::Occupancy;
use dot_core::{COVER, PointIndex, cell_radii};
use dot_format::{Dot, MAX_DOT_SIZE, MAX_MATERIALS, Model, Node, Shape, Tree};
use glam::{IVec3, Vec2, Vec3, Vec3Swizzles};
use rayon::prelude::*;

use crate::error::MaterialError;
use crate::program::{Painted, Program, Site};

/// Règle compilée et déplacement maximal qu'elle produit sur le modèle.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub program: Program,
    pub relief: f32,
}

/// Modèle dont les points portent le résultat des règles.
#[derive(Clone, Debug)]
pub struct Baked {
    pub model: Model,
    pub rules: Vec<Rule>,
    /// Pour chaque matière du modèle obtenu, l'indice de sa règle.
    pub rule_of: Vec<Option<u16>>,
    /// Ce que sa règle a fait de chaque point.
    pub origins: Vec<Origin>,
}

/// Précision des propriétés de lumière, du plus fin au plus grossier : les points d'une même
/// matière qui se ressemblent partagent une surface.
const LIGHT_LEVELS: [f32; 5] = [31.0, 15.0, 7.0, 3.0, 1.0];
const EMISSION_OCTAVES: f32 = 14.0;
/// Points traités à la fois par [`flatten`].
const TOGETHER: usize = 8;
const CURVATURE_REACH: f32 = 3.0;
const CURVATURE_NEIGHBOURS: usize = 32;
/// Au-delà, le bord d'un relief abrupt baverait sur ce qui l'entoure.
const MAX_STRETCH: f32 = 1.6;
/// Prises dans un point : son centre, puis trois autour.
const AROUND: [Vec2; 4] =
    [Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(-0.5, 0.866_025_4), Vec2::new(-0.5, -0.866_025_4)];

/// Au-delà, la quantification ne distinguerait plus les cases.
const MOST_DOUBLED: f32 = 256.0;

/// Prises sur une face de cube.
const CORNERS: [Vec2; 4] =
    [Vec2::new(-0.5, -0.5), Vec2::new(0.5, -0.5), Vec2::new(-0.5, 0.5), Vec2::new(0.5, 0.5)];

/// Pour une matière percée, que quatre points jugeraient mal : ils passeraient tous à côté du cadre
/// d'une vitre. Suite de Roberts, bien répartie jusqu'aux bords.
const SCATTERED: [Vec2; 8] = {
    let mut spots = [Vec2::ZERO; 8];
    let mut index = 0;
    while index < spots.len() {
        let x = 0.5 + 0.754_877_7 * index as f32;
        let y = 0.5 + 0.569_840_3 * index as f32;
        spots[index] =
            Vec2::new((x - x as i32 as f32) * 2.0 - 1.0, (y - y as i32 as f32) * 2.0 - 1.0);
        index += 1;
    }
    spots
};

struct Surfaced {
    dot: Dot,
    light: [f32; 4],
    origin: Origin,
}

/// Applique les règles d'un modèle à ses points. Rend `None` si aucune matière n'en a.
///
/// Les points d'origine ne sont pas modifiés : la règle reste un réglage que l'on peut changer.
pub fn bake(model: &Model) -> Result<Option<Baked>, MaterialError> {
    bake_with(model, None)
}

/// Dit si la face entre une case et sa voisine est cachée.
pub type Hides<'a> = &'a (dyn Fn(IVec3, IVec3) -> bool + Sync);

/// Comme [`bake`], pour un morceau de grille dont les cases voisines sont ailleurs.
pub fn bake_among(model: &Model, hides: Hides<'_>) -> Result<Option<Baked>, MaterialError> {
    bake_with(model, Some(hides))
}

fn bake_with(model: &Model, hides: Option<Hides<'_>>) -> Result<Option<Baked>, MaterialError> {
    let mut rules = Vec::new();
    let mut rule_of = Vec::with_capacity(model.materials.len());
    let bounds = model.bounds();
    for material in &model.materials {
        let Some(source) = &material.rule else {
            rule_of.push(None);
            continue;
        };
        let program = Program::compile(source, &material.into())
            .map_err(|error| MaterialError { material: material.name.clone(), error })?;
        let relief = match &bounds {
            Some(bounds) if program.moves() => {
                program.max_height(bounds.min.into(), bounds.max.into())
            }
            _ => 0.0,
        };
        rule_of.push(Some(rules.len() as u16));
        rules.push(Rule { program, relief });
    }
    if rules.is_empty() {
        return Ok(None);
    }

    let known = match hides {
        None => opaque_cells(model, &rules, &rule_of),
        Some(_) => Vec::new(),
    };

    let mut moves = [false; MAX_MATERIALS];
    for dot in model.dots.iter().filter(|dot| !is_cube(dot)) {
        moves[usize::from(dot.material)] = true;
    }
    let moving = rule_of.iter().zip(moves).filter(|(_, moves)| *moves);
    let relief = moving
        .filter_map(|(rule, _)| rule.map(|rule| rules[usize::from(rule)].relief))
        .fold(0.0, f32::max);
    let mut baked = Model { tree: model.tree.clone(), ..without_dots(model) };
    if let Some(tree) = baked.tree.as_mut().filter(|_| relief > 0.0) {
        tree.nodes.iter_mut().for_each(|node| widen(node, relief, model.grid.is_some()));
    }

    let curvature = match rules.iter().any(|rule| rule.program.uses_curvature()) {
        true => curvature(&model.dots),
        false => Vec::new(),
    };
    let seeds = seeds(baked.tree.as_ref(), model.dots.len());
    let cells = cell_radii(&model.dots);
    let painted: Vec<Surfaced> = model
        .dots
        .par_iter()
        .zip(&seeds)
        .zip(&cells)
        .enumerate()
        .map(|(index, ((dot, seed), cell))| {
            let material = &model.materials[usize::from(dot.material)];
            let bend = curvature.get(index).copied().unwrap_or(0.0);
            match rule_of[usize::from(dot.material)] {
                Some(rule) if is_cube(dot) => {
                    let cells = known.get(usize::from(dot.group));
                    let among_known =
                        |_: IVec3, next: IVec3| cells.is_some_and(|cells| cells.contains(next));
                    let faces = open_faces(model, dot, hides.unwrap_or(&among_known));
                    apply_to_cube(dot, &rules[usize::from(rule)], unit(*seed), faces)
                }
                Some(rule) => {
                    let rule = &rules[usize::from(rule)];
                    let mut surfaced = apply(dot, rule, unit(*seed), bend);
                    surfaced.origin.size = match rule.program.draws_dots() {
                        _ if dot.color[3] == 0 => 0.0,
                        true => surfaced.dot.size,
                        false => cell * 2.0,
                    };
                    surfaced
                }
                None => Surfaced {
                    dot: *dot,
                    light: [
                        material.roughness,
                        material.metallic,
                        material.emission,
                        material.translucency,
                    ],
                    origin: Origin::default(),
                },
            }
        })
        .collect();

    let origins = painted.iter().map(|surfaced| surfaced.origin).collect();
    let rule_of = share_surfaces(&mut baked, painted, &rule_of);
    Ok(Some(Baked { model: baked, rules, rule_of, origins }))
}

/// Un point déplacé peut sortir du nœud qui le contenait. Sur une grille, seuls des doublements
/// gardent les cubes exactement à leur place.
fn widen(node: &mut Node, relief: f32, is_grid: bool) {
    let times = (2.0 * relief / node.size + 1.0).log2().ceil().exp2();
    let is_aligned = is_grid && times <= MOST_DOUBLED;
    let margin = if is_aligned { node.size * (times - 1.0) * 0.5 } else { relief };
    node.min = node.min.map(|low| low - margin);
    node.size += 2.0 * margin;
}

/// Applique les règles une fois pour toutes à un modèle qui ne sera jamais vu de près : une seule
/// prise par point, sans relief. Le modèle obtenu n'a plus de règles.
pub fn flatten(mut model: Model) -> Result<Model, MaterialError> {
    let seeds = seeds(model.tree.as_ref(), model.dots.len());
    let mut members: Vec<Vec<u32>> = vec![Vec::new(); model.materials.len()];
    for (index, dot) in model.dots.iter().enumerate() {
        members[usize::from(dot.material)].push(index as u32);
    }
    let mut lights = vec![[0.0; 4]; model.dots.len()];
    for (material, members) in model.materials.iter().zip(&members) {
        let light =
            [material.roughness, material.metallic, material.emission, material.translucency];
        members.iter().for_each(|index| lights[*index as usize] = light);
        let Some(source) = &material.rule else { continue };
        let program = Program::compile(source, &material.into())
            .map_err(|error| MaterialError { material: material.name.clone(), error })?;
        for group in members.chunks(TOGETHER) {
            // Le dernier groupe se complète avec des points déjà faits, sans effet sur eux.
            let sites: [Site; TOGETHER] = std::array::from_fn(|place| {
                let index = group.get(place).unwrap_or(&group[0]);
                site(&model.dots[*index as usize], unit(seeds[*index as usize]))
            });
            for (index, painted) in group.iter().zip(program.paint_many(&sites)) {
                let (index, random) = (*index as usize, unit(seeds[*index as usize]));
                let dot = &mut model.dots[index];
                dot.color = painted.tint(random, dot.color[3]);
                dot.size = (dot.size * painted.size).min(MAX_DOT_SIZE);
                lights[index] = painted.light();
            }
        }
    }
    let rule_of = vec![None; model.materials.len()];
    let painted = std::mem::take(&mut model.dots).into_iter().zip(lights);
    let painted = painted.map(|(dot, light)| Surfaced { dot, light, origin: Origin::default() });
    share_surfaces(&mut model, painted.collect(), &rule_of);
    model.materials.iter_mut().for_each(|material| material.rule = None);
    Ok(model)
}

/// Tirage de chaque point. Une fois la hiérarchie construite, le GPU sait le retrouver.
fn seeds(tree: Option<&Tree>, count: usize) -> Vec<u32> {
    let nodes = tree.map(|tree| tree.nodes.as_slice()).unwrap_or_default();
    let known = nodes.iter().flat_map(|node| (0..node.count).map(|index| dot_seed(node, index)));
    let mut seeds: Vec<u32> = known.take(count).collect();
    seeds.extend((seeds.len() as u32..count as u32).map(hash));
    seeds
}

fn without_dots(model: &Model) -> Model {
    Model {
        meta: model.meta.clone(),
        groups: model.groups.clone(),
        materials: model.materials.clone(),
        shapes: model.shapes.clone(),
        clips: model.clips.clone(),
        grid: model.grid,
        dots: Vec::new(),
        tree: None,
    }
}

fn site(dot: &Dot, random: f32) -> Site {
    let [red, green, blue, _] = dot.color;
    Site {
        position: dot.position.into(),
        normal: dot.normal().map_or(Vec3::Y, Vec3::from),
        base: Vec3::new(red.into(), green.into(), blue.into()) / 255.0,
        random,
        curvature: 0.0,
        piece: random,
        spot: Vec3::ZERO,
    }
}

impl Painted {
    /// Couleur d'un point. Un point écarté garde sa place dans la hiérarchie mais ne s'affiche
    /// pas.
    fn tint(&self, random: f32, alpha: u8) -> [u8; 4] {
        let [red, green, blue] = (self.color * 255.0).round().to_array().map(|part| part as u8);
        let is_shown = self.density >= 1.0 || random < self.density;
        [red, green, blue, if is_shown { alpha } else { 0 }]
    }

    fn light(&self) -> [f32; 4] {
        [self.roughness, self.metallic, self.emission, self.translucency]
    }
}

fn apply(dot: &Dot, rule: &Rule, random: f32, curvature: f32) -> Surfaced {
    let normal = dot.normal().map(Vec3::from);
    let site = Site { curvature, ..site(dot, random) };
    let mut slope = Vec3::ZERO;
    let painted = match normal {
        None => rule.program.paint(&site),
        Some(normal) => {
            // Un point représente un morceau de surface. Sans moyenne, les détails plus fins que
            // l'écart entre points deviendraient du bruit.
            let reach = dot.size / COVER * 0.5;
            let (across, along) = normal.any_orthonormal_pair();
            let axes = AROUND.map(|spot| across * spot.x + along * spot.y);
            let taken = rule.program.paint_many(
                &axes.map(|axis| Site { position: site.position + axis * reach, ..site }),
            );
            for (axis, taken) in axes.iter().zip(&taken) {
                slope += *axis * taken.height * 2.0 / (3.0 * reach);
            }
            average(&taken)
        }
    };

    let mut result = *dot;
    result.color = painted.tint(random, dot.color[3]);
    result.size = dot.size * painted.size;
    let mut origin = Origin { curvature, ..Origin::default() };
    if let Some(normal) = normal.filter(|_| rule.relief > 0.0) {
        result.position = (site.position + normal * painted.height).into();
        result = result.with_normal((normal - slope).normalize_or(normal).into());
        origin.height = painted.height / rule.relief;
        // Vu de face, un point penché ne couvre plus l'écart jusqu'à ses voisins.
        result.size *= (1.0 + slope.length_squared()).sqrt().min(MAX_STRETCH);
    }
    result.size = result.size.min(MAX_DOT_SIZE);
    Surfaced { dot: result, light: painted.light(), origin }
}

fn is_cube(dot: &Dot) -> bool {
    dot.shape == Shape::Cube.id()
}

/// Cases à travers lesquelles on ne voit pas, groupe par groupe : deux groupes peuvent s'écarter.
fn opaque_cells(model: &Model, rules: &[Rule], rule_of: &[Option<u16>]) -> Vec<Occupancy> {
    let Some(grid) = model.grid else { return Vec::new() };
    let mut cells = vec![Occupancy::new(grid); model.groups.len()];
    let is_opaque = |dot: &&Dot| {
        let rule = rule_of[usize::from(dot.material)].map(|rule| &rules[usize::from(rule)]);
        is_cube(dot) && dot.color[3] == u8::MAX && !rule.is_some_and(|rule| rule.program.pierces())
    };
    for dot in model.dots.iter().filter(is_opaque) {
        if let Some(cells) = cells.get_mut(usize::from(dot.group)) {
            cells.insert(cells.cell_of(dot.position.into()));
        }
    }
    cells
}

fn open_faces(model: &Model, dot: &Dot, hides: Hides<'_>) -> u8 {
    let Some(grid) = model.grid else { return 0b11_1111 };
    let cell = ((Vec3::from(dot.position) - Vec3::from(grid.origin)) / grid.cell).floor();
    let cell = cell.clamp(Vec3::splat(-1.0e9), Vec3::splat(1.0e9)).as_ivec3();
    let open = |(bit, face): (usize, &IVec3)| u8::from(!hides(cell, cell + *face)) << bit;
    FACES.iter().enumerate().map(open).sum()
}

fn paint_face<const N: usize>(
    rule: &Rule,
    site: &Site,
    face: Vec3,
    size: f32,
    spots: &[Vec2; N],
) -> [Painted; N] {
    let (across, along) = (face.yzx(), face.zxy());
    let place = |spot: Vec2| (face * 0.95 + across * spot.x + along * spot.y) * size * 0.5;
    rule.program.paint_many(&spots.map(|spot| Site {
        position: site.position + place(spot),
        normal: face,
        ..*site
    }))
}

/// Un cube reste à sa place et prend la couleur moyenne de ses faces dégagées.
fn apply_to_cube(dot: &Dot, rule: &Rule, piece: f32, faces: u8) -> Surfaced {
    let site = site(dot, piece);
    let shown = (0..FACES.len()).filter(|bit| faces >> bit & 1 == 1);
    let mut taken = Vec::with_capacity(FACES.len() * 4);
    for face in shown.map(|bit| FACES[bit].as_vec3()) {
        if rule.program.pierces() {
            taken.extend(paint_face(rule, &site, face, dot.size, &SCATTERED));
        } else {
            taken.extend(paint_face(rule, &site, face, dot.size, &CORNERS));
        }
    }
    if taken.is_empty() {
        taken.push(rule.program.paint(&site));
    }
    let painted = average(&taken);
    let alpha = (f32::from(dot.color[3]) * painted.density).round() as u8;
    let color = Painted { density: 1.0, ..painted }.tint(piece, alpha);
    Surfaced {
        dot: Dot { color, ..*dot },
        light: painted.light(),
        origin: Origin { size: dot.size, faces, ..Origin::default() },
    }
}

fn average(taken: &[Painted]) -> Painted {
    let count = taken.len() as f32;
    let density = taken.iter().map(|one| one.density).sum::<f32>() / count;
    // Ce qui manque ne compte pas dans l'aspect de ce qui reste.
    let weight = |one: &Painted| if density > 0.0 { one.density / density } else { 1.0 } / count;
    let mean = |value: fn(&Painted) -> f32| -> f32 {
        taken.iter().map(|one| value(one) * weight(one)).sum()
    };
    // Les couleurs se mélangent en lumière, approchée ici par le carré.
    let light: Vec3 = taken.iter().map(|one| one.color * one.color * weight(one)).sum();
    Painted {
        color: light.map(f32::sqrt),
        height: mean(|one| one.height),
        size: mean(|one| one.size),
        density,
        roughness: mean(|one| one.roughness),
        metallic: mean(|one| one.metallic),
        emission: mean(|one| one.emission),
        translucency: mean(|one| one.translucency),
    }
}

/// Regroupe les points de même lumière sous une matière commune, sans dépasser la limite du
/// format.
fn share_surfaces(
    model: &mut Model,
    painted: Vec<Surfaced>,
    rule_of: &[Option<u16>],
) -> Vec<Option<u16>> {
    type Key = (u8, [u8; 4]);
    let key = |surfaced: &Surfaced, levels: f32| -> Key {
        let [roughness, metallic, emission, translucency] = surfaced.light;
        let light = [roughness, metallic, squeeze(emission), translucency];
        (surfaced.dot.material, light.map(|value| (value * levels).round() as u8))
    };
    for levels in LIGHT_LEVELS {
        let mut keys: Vec<Key> = painted
            .par_chunks(1 << 14)
            .flat_map_iter(|chunk| {
                let mut keys: Vec<Key> = chunk.iter().map(|dot| key(dot, levels)).collect();
                keys.sort_unstable();
                keys.dedup();
                keys
            })
            .collect();
        keys.sort_unstable();
        keys.dedup();
        if keys.len() > MAX_MATERIALS && levels > 1.0 {
            continue;
        }
        keys.truncate(MAX_MATERIALS);
        let index: BTreeMap<Key, u8> =
            keys.iter().enumerate().map(|(index, key)| (*key, index as u8)).collect();
        let materials = keys.iter().map(|(material, light)| {
            let mut material = model.materials[usize::from(*material)].clone();
            if material.rule.is_some() {
                let [roughness, metallic, emission, translucency] =
                    light.map(|value| f32::from(value) / levels);
                material.roughness = roughness;
                material.metallic = metallic;
                material.emission = expand(emission);
                material.translucency = translucency;
            }
            material
        });
        let rules = keys.iter().map(|(material, _)| rule_of[usize::from(*material)]).collect();
        model.dots = painted
            .par_iter()
            .map(|surfaced| {
                let material = index.get(&key(surfaced, levels)).copied().unwrap_or(0);
                Dot { material, ..surfaced.dot }
            })
            .collect();
        model.materials = materials.collect();
        return rules;
    }
    rule_of.to_vec()
}

fn squeeze(emission: f32) -> f32 {
    (1.0 + emission).log2() / EMISSION_OCTAVES
}

fn expand(squeezed: f32) -> f32 {
    (squeezed * EMISSION_OCTAVES).exp2() - 1.0
}

/// Courbure de chaque point : ses voisins sont sous son plan tangent sur une arête, au-dessus
/// dans un creux.
fn curvature(dots: &[Dot]) -> Vec<f32> {
    let positions: Vec<Vec3> = dots.iter().map(|dot| dot.position.into()).collect();
    let index = PointIndex::new(&positions);
    dots.par_iter()
        .zip(&positions)
        .map(|(dot, place)| {
            let Some(normal) = dot.normal().map(Vec3::from) else {
                return 0.0;
            };
            let reach = dot.size / COVER * CURVATURE_REACH;
            let (mut total, mut weight) = (0.0, 0.0);
            for (other, square) in index.nearest(*place, CURVATURE_NEIGHBOURS, reach) {
                if square > 0.0 {
                    total += normal.dot(positions[other as usize] - place) / square.sqrt();
                    weight += 1.0;
                }
            }
            if weight > 0.0 { (-2.0 * total / weight).clamp(-1.0, 1.0) } else { 0.0 }
        })
        .collect()
}
