use std::collections::BTreeMap;

use dot_core::COVER;
use dot_core::grid::PointGrid;
use dot_core::rng::{hash, unit};
use dot_format::{Dot, MAX_DOT_SIZE, MAX_MATERIALS, Model};
use glam::Vec3;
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
}

/// Précision des propriétés de lumière, du plus fin au plus grossier : les points d'une même
/// matière qui se ressemblent partagent une surface.
const LIGHT_LEVELS: [f32; 5] = [31.0, 15.0, 7.0, 3.0, 1.0];
const EMISSION_OCTAVES: f32 = 14.0;
const CURVATURE_REACH: f32 = 3.0;

struct Surfaced {
    dot: Dot,
    light: [f32; 4],
}

/// Applique les règles d'un modèle à ses points. Rend `None` si aucune matière n'en a.
///
/// Les points d'origine ne sont pas modifiés : la règle reste un réglage que l'on peut changer.
pub fn bake(model: &Model) -> Result<Option<Baked>, MaterialError> {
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

    let curvature = match rules.iter().any(|rule| rule.program.uses_curvature()) {
        true => curvature(&model.dots),
        false => Vec::new(),
    };
    let painted: Vec<Surfaced> = model
        .dots
        .par_iter()
        .enumerate()
        .map(|(index, dot)| {
            let material = &model.materials[usize::from(dot.material)];
            let bend = curvature.get(index).copied().unwrap_or(0.0);
            match rule_of[usize::from(dot.material)] {
                Some(rule) => {
                    let random = unit(hash(index as u32));
                    apply(dot, &rules[usize::from(rule)].program, random, bend)
                }
                None => Surfaced {
                    dot: *dot,
                    light: [
                        material.roughness,
                        material.metallic,
                        material.emission,
                        material.translucency,
                    ],
                },
            }
        })
        .collect();

    let mut baked = Model { dots: Vec::new(), tree: model.tree.clone(), ..without_dots(model) };
    let rule_of = share_surfaces(&mut baked, painted, &rule_of);
    let relief = rules.iter().map(|rule| rule.relief).fold(0.0, f32::max);
    if let Some(tree) = &mut baked.tree {
        // Un point déplacé peut sortir du nœud qui le contenait.
        for node in &mut tree.nodes {
            node.min = node.min.map(|low| low - relief);
            node.size += 2.0 * relief;
        }
    }
    Ok(Some(Baked { model: baked, rules, rule_of }))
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

fn apply(dot: &Dot, program: &Program, random: f32, curvature: f32) -> Surfaced {
    let [red, green, blue, alpha] = dot.color;
    let normal = dot.normal().map(Vec3::from);
    let site = Site {
        position: dot.position.into(),
        normal: normal.unwrap_or(Vec3::Y),
        base: Vec3::new(red.into(), green.into(), blue.into()) / 255.0,
        random,
        curvature,
    };
    let Painted { color, height, size, density, roughness, metallic, emission, translucency } =
        program.paint(&site);

    let mut result = *dot;
    let [red, green, blue] = (color * 255.0).round().to_array().map(|v| v as u8);
    // Un point écarté garde sa place dans la hiérarchie mais ne s'affiche pas.
    let shown = density >= 1.0 || random < density;
    result.color = [red, green, blue, if shown { alpha } else { 0 }];
    result.size = (dot.size * size).min(MAX_DOT_SIZE);
    if let Some(normal) = normal.filter(|_| program.moves()) {
        result.position = (site.position + normal * height).into();
        let step = dot.size / COVER * 0.5;
        let (across, along) = normal.any_orthonormal_pair();
        let slope = |axis: Vec3| {
            let moved = Site { position: site.position + axis * step, ..site };
            (program.height(&moved) - height) / step
        };
        let tilted = normal - across * slope(across) - along * slope(along);
        result = result.with_normal(tilted.normalize_or(normal).into());
    }
    Surfaced { dot: result, light: [roughness, metallic, emission, translucency] }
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
    if dots.is_empty() {
        return Vec::new();
    }
    let positions: Vec<Vec3> = dots.iter().map(|dot| dot.position.into()).collect();
    let mean = dots.iter().map(|dot| f64::from(dot.size)).sum::<f64>() / dots.len() as f64;
    let grid = PointGrid::new(&positions, (mean as f32 / COVER * CURVATURE_REACH).max(1.0e-6));
    dots.par_iter()
        .enumerate()
        .map(|(index, dot)| {
            let Some(normal) = dot.normal().map(Vec3::from) else {
                return 0.0;
            };
            let place = positions[index];
            let reach = (dot.size.min(mean as f32 * 4.0) / COVER * CURVATURE_REACH).max(1.0e-6);
            let (mut total, mut weight) = (0.0, 0.0);
            grid.for_each_within(place, reach, |other, square| {
                if square > 0.0 {
                    total += normal.dot(positions[other as usize] - place) / square.sqrt();
                    weight += 1.0;
                }
            });
            if weight > 0.0 { (-2.0 * total / weight).clamp(-1.0, 1.0) } else { 0.0 }
        })
        .collect()
}
