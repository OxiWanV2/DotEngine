use dot_core::{COVER, PointIndex, Sampler, estimate_normals};
use dot_format::{Dot, MAX_DOT_SIZE, Model, Shape};
use glam::Vec3;
use rayon::prelude::*;

use crate::error::{ImportError, Result, check_limit};
use crate::{Density, Options};

const NEIGHBOURS: usize = 9;

/// Nuage de points brut. Les listes facultatives sont vides ou aussi longues que `positions`.
#[derive(Default)]
pub(crate) struct Cloud {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub colors: Vec<[u8; 4]>,
    /// Diamètres, sinon déduits de l'écart entre voisins.
    pub sizes: Vec<f32>,
    pub soft: bool,
}

impl Cloud {
    pub fn into_model(mut self, options: &Options) -> Result<Model> {
        if self.positions.is_empty() {
            return Err(ImportError::Empty);
        }
        check_limit(
            "nombre de points",
            self.positions.len() as u64,
            options.limits.max_dots.into(),
        )?;
        let placement = options.placement();
        for position in &mut self.positions {
            *position = placement.transform_point3(*position);
        }
        let mut sizes: Vec<f32> = match self.sizes.is_empty() {
            true => spacings(&self.positions).iter().map(|spacing| spacing * COVER).collect(),
            false => self.sizes.iter().map(|size| size * options.scale).collect(),
        };
        let normals = match self.normals.is_empty() {
            true if self.soft => vec![Vec3::ZERO; self.positions.len()],
            true => estimate_normals(&self.positions),
            false => {
                let turned = self.normals.iter().map(|n| placement.transform_vector3(*n));
                turned.map(Vec3::normalize_or_zero).collect()
            }
        };

        let kept = match self.target(options) {
            Some(spacing) => {
                sizes.iter_mut().for_each(|size| *size = size.max(spacing * COVER));
                thin(&self.positions, &normals, spacing, options.seed)
            }
            None => (0..self.positions.len()).collect(),
        };
        let dots = kept.into_iter().map(|index| {
            let color = self.colors.get(index).copied().unwrap_or([200, 200, 200, 255]);
            let size = sizes[index].clamp(1.0e-6, MAX_DOT_SIZE);
            let dot = Dot::new(self.positions[index].into(), size, color);
            let dot = if self.soft { dot.with_shape(Shape::Soft) } else { dot };
            match normals[index] {
                Vec3::ZERO => dot,
                normal => dot.with_normal(normal.into()),
            }
        });
        Ok(Model::from_dots(dots.collect()))
    }

    /// Écart à imposer entre les points, quand le nuage en a plus que demandé.
    fn target(&self, options: &Options) -> Option<f32> {
        match options.density? {
            Density::Spacing(spacing) => Some(spacing),
            Density::Count(count) if self.positions.len() > count as usize => {
                let mut all = spacings(&self.positions);
                let middle = all.len() / 2;
                let typical = *all.select_nth_unstable_by(middle, f32::total_cmp).1;
                Some(typical * (self.positions.len() as f32 / count.max(1) as f32).sqrt())
            }
            Density::Count(_) => None,
        }
    }
}

/// Écart entre chaque point et ses voisins, borné pour qu'un point isolé ne devienne pas énorme.
fn spacings(positions: &[Vec3]) -> Vec<f32> {
    let index = PointIndex::new(positions);
    let mut gaps: Vec<f32> = positions
        .par_iter()
        .map(|position| {
            let near = index.nearest(*position, NEIGHBOURS, f32::INFINITY);
            let far = near.last().map_or(0.0, |(_, square)| square.sqrt());
            far * (0.7 * std::f32::consts::PI / (NEIGHBOURS - 1) as f32).sqrt()
        })
        .collect();
    let mut sorted = gaps.clone();
    let middle = sorted.len() / 2;
    let typical = sorted.select_nth_unstable_by(middle, f32::total_cmp).1.max(1.0e-6);
    gaps.iter_mut().for_each(|gap| *gap = gap.clamp(typical * 0.1, typical * 4.0));
    gaps
}

/// Points à garder pour qu'ils soient tous à au moins `spacing` les uns des autres.
fn thin(positions: &[Vec3], normals: &[Vec3], spacing: f32, seed: u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..positions.len()).collect();
    dot_core::rng::Rng::new(seed).shuffle(&mut order);
    let mut sampler = Sampler::new(spacing.max(1.0e-6), seed);
    order.retain(|index| sampler.try_place(positions[*index], normals[*index]));
    order
}

/// Lit une liste de points écrite en texte, une ligne par point.
pub(crate) fn read_text(bytes: &[u8], options: &Options) -> Result<Model> {
    let text = String::from_utf8_lossy(bytes);
    let mut rows: Vec<Vec<f32>> = Vec::new();
    let mut width = 0;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        let words = line.split(|c: char| c.is_whitespace() || c == ',' || c == ';');
        let row: Option<Vec<f32>> =
            words.filter(|word| !word.is_empty()).map(|word| word.parse().ok()).collect();
        let Some(row) = row.filter(|row| row.iter().all(|value| value.is_finite())) else {
            // Un titre de colonnes ou un commentaire, tant qu'aucun point n'a été lu.
            if rows.is_empty() || line.starts_with(['#', '/']) {
                continue;
            }
            return Err(ImportError::Text { line: index + 1, message: "nombre illisible" });
        };
        // Le nombre de points est souvent annoncé seul en première ligne.
        if row.len() < 3 && rows.is_empty() || row.is_empty() {
            continue;
        }
        if rows.is_empty() {
            width = row.len();
        }
        if row.len() != width {
            let message = "nombre de colonnes différent des lignes précédentes";
            return Err(ImportError::Text { line: index + 1, message });
        }
        rows.push(row);
        check_limit("nombre de points", rows.len() as u64, options.limits.max_dots.into())?;
    }

    let vector = |row: &Vec<f32>, from: usize| Vec3::from_slice(&row[from..from + 3]);
    let is_unit = |from: usize| {
        rows.iter().take(1000).all(|row| (vector(row, from).length() - 1.0).abs() < 0.02)
    };
    // Trois colonnes en plus sont une couleur, sauf si toutes ont la longueur d'une normale.
    let (color, normal) = match width {
        0..=5 => (None, None),
        6..=8 if is_unit(3) => (None, Some(3)),
        6..=8 => (Some(3), None),
        _ if is_unit(3) => (Some(6), Some(3)),
        _ => (Some(3), Some(6)),
    };
    let scale = match color {
        Some(from) if rows.iter().all(|row| vector(row, from).max_element() <= 1.0) => 255.0,
        _ => 1.0,
    };
    let paint = |row: &Vec<f32>, from: usize| {
        let [r, g, b] = (vector(row, from) * scale).to_array().map(|v| v.round() as u8);
        [r, g, b, 255]
    };
    Cloud {
        positions: rows.iter().map(|row| vector(row, 0)).collect(),
        colors: color.map_or(Vec::new(), |from| rows.iter().map(|row| paint(row, from)).collect()),
        normals: normal
            .map_or(Vec::new(), |from| rows.iter().map(|row| vector(row, from)).collect()),
        ..Default::default()
    }
    .into_model(options)
}
