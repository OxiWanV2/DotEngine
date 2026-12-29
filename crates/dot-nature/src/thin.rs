use std::collections::HashMap;

use dot_format::{FIRST_CUSTOM_SHAPE, Model};
use glam::{IVec3, Vec3};

/// Point d'une version lointaine : la moyenne de tous ceux d'une case.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Thin {
    pub position: Vec3,
    pub normal: Vec3,
    pub color: [u8; 3],
    pub size: f32,
}

pub(crate) type Thinned = Vec<Thin>;

#[derive(Default)]
struct Heap {
    place: Vec3,
    normal: Vec3,
    light: Vec3,
    area: f32,
}

/// Résume un modèle, dont les règles sont déjà appliquées, par un point par case de côté `cell`.
pub(crate) fn thin(model: &Model, cell: f32) -> Thinned {
    let shares: Vec<f32> = model
        .shapes
        .iter()
        .map(|shape| {
            let inside = shape.field.iter().filter(|value| **value >= 128).count();
            inside as f32 / shape.field.len().max(1) as f32
        })
        .collect();
    let mut heaps: HashMap<IVec3, Heap> = HashMap::new();
    for dot in &model.dots {
        if dot.color[3] == 0 {
            continue;
        }
        let custom = dot.shape.checked_sub(FIRST_CUSTOM_SHAPE);
        let share = custom.and_then(|shape| shares.get(usize::from(shape))).unwrap_or(&0.785);
        let (place, area) = (Vec3::from(dot.position), dot.size * dot.size * share);
        let color = Vec3::new(dot.color[0].into(), dot.color[1].into(), dot.color[2].into());
        let heap = heaps.entry((place / cell).floor().as_ivec3()).or_default();
        heap.place += place * area;
        heap.normal += dot.normal().map_or(Vec3::Y, Vec3::from) * area;
        heap.light += color * color * area;
        heap.area += area;
    }
    let mut heaps: Vec<_> = heaps.into_iter().collect();
    heaps.sort_unstable_by_key(|(key, _)| key.to_array());
    let summary = |(_, heap): (IVec3, Heap)| {
        let color = (heap.light / heap.area).to_array().map(|part| part.sqrt().min(255.0) as u8);
        // Les points d'une même case se cachent les uns les autres : leur surface s'ajoute mal.
        let seen = 1.0 - (-heap.area / (cell * cell)).exp();
        Thin {
            position: heap.place / heap.area,
            normal: heap.normal.normalize_or(Vec3::Y),
            color,
            size: cell * 1.6 * seen.sqrt(),
        }
    };
    heaps.into_iter().map(summary).filter(|thin| thin.size > cell * 0.12).collect()
}
