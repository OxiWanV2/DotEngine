use std::collections::HashMap;

use dot_format::{Dot, LOD_STEPS, Model, Node, Tree};
use glam::{IVec3, Vec3};
use rayon::prelude::*;

use crate::grid::cell_at;
use crate::layers::{LAYERS_PER_LEVEL, MAX_LEVEL, assign_layers, first_layer};
use crate::rng::Rng;
use crate::spacing::{SpacingField, extent};

/// Un sous-arbre plus petit est replié dans son parent.
const MERGE_BELOW: usize = 1024;
/// Taille d'une racine, en écarts entre points ou en tailles de point. Au-delà, sa quantification
/// sur 12 bits deviendrait visible.
const ROOT_CELLS: f32 = 1024.0;
/// Points par racine, en moyenne, dans un modèle éparpillé. Il perd de la précision au-delà de
/// `MANY_ROOTS` racines, qui coûteraient trop cher à parcourir.
const ROOT_DOTS: usize = 64;
const MANY_ROOTS: usize = 256;

struct Branch {
    level: u32,
    min: Vec3,
    size: f32,
    first_layer: u32,
    finest: f32,
    dots: Vec<u32>,
    lod: [u32; LOD_STEPS],
    lod_step: f32,
    children: Vec<Branch>,
}

/// Construit la hiérarchie du modèle et range ses points dans l'ordre correspondant.
pub fn build_tree(model: &mut Model) {
    let mut by_group: Vec<Vec<u32>> = vec![Vec::new(); model.groups.len()];
    for (index, dot) in model.dots.iter().enumerate() {
        by_group[usize::from(dot.group)].push(index as u32);
    }

    let cell = model.grid.map(|grid| (Vec3::from(grid.origin), grid.cell));
    let mut roots: Vec<(u16, Branch)> = Vec::new();
    for (group, indices) in by_group.iter().enumerate() {
        let branches = build_group(&model.dots, indices, cell);
        roots.extend(branches.into_iter().map(|branch| (group as u16, branch)));
    }
    let (tree, order) = flatten(roots);
    model.dots = order.iter().map(|&index| model.dots[index as usize]).collect();
    model.tree = Some(tree);
}

fn build_group(dots: &[Dot], indices: &[u32], cell: Option<(Vec3, f32)>) -> Vec<Branch> {
    if indices.is_empty() {
        return Vec::new();
    }
    let points: Vec<Vec3> =
        indices.iter().map(|&index| dots[index as usize].position.into()).collect();
    let field = SpacingField::new(&points);
    let (min, max) = extent(&points);
    let side = (max - min).max_element();
    let mut sizes: Vec<f32> = indices.iter().map(|&index| dots[index as usize].size).collect();
    let middle = sizes.len() / 2;
    let dot_size = *sizes.select_nth_unstable_by(middle, f32::total_cmp).1;

    let (origin, mut size) = match cell {
        // Une racine alignée sur la grille garde des positions exactes après quantification.
        Some((origin, cell)) => {
            let cells = ((side / cell).ceil() + 2.0).clamp(1.0, ROOT_CELLS) as u32;
            let size = cell * cells.next_power_of_two() as f32;
            (origin + ((min - origin) / cell).floor() * cell, size)
        }
        None => {
            let whole = (side * 1.001).max(dot_size * 0.5);
            let precise = field.typical().min(dot_size) * ROOT_CELLS;
            (min, whole.min(precise).max(1.0e-5))
        }
    };

    let mut cells: HashMap<IVec3, Vec<u32>> = HashMap::new();
    loop {
        for (local, point) in points.iter().enumerate() {
            let key = cell_at((point - origin) / size);
            cells.entry(key).or_default().push(local as u32);
        }
        if cells.len() <= (points.len() / ROOT_DOTS).max(MANY_ROOTS) {
            break;
        }
        cells.clear();
        size *= 2.0;
    }
    let mut cells: Vec<(IVec3, Vec<u32>)> = cells.into_iter().collect();
    cells.sort_unstable_by_key(|(key, _)| key.to_array());

    let mut branches: Vec<Branch> = cells
        .into_par_iter()
        .map(|(key, members)| {
            build_root(&points, members, origin + key.as_vec3() * size, size, &field)
        })
        .collect();
    branches.iter_mut().for_each(|branch| relabel(branch, indices));
    branches
}

fn relabel(branch: &mut Branch, indices: &[u32]) {
    for dot in &mut branch.dots {
        *dot = indices[*dot as usize];
    }
    branch.children.iter_mut().for_each(|child| relabel(child, indices));
}

fn build_root(
    points: &[Vec3],
    mut members: Vec<u32>,
    min: Vec3,
    size: f32,
    field: &SpacingField,
) -> Branch {
    Rng::new(members.len() as u64).shuffle(&mut members);
    let layered = assign_layers(points, members, min, size);
    build_branch(points, layered, 0, min, size, field)
}

fn build_branch(
    points: &[Vec3],
    layered: Vec<(u32, u32)>,
    level: u32,
    min: Vec3,
    size: f32,
    field: &SpacingField,
) -> Branch {
    let next = first_layer(level + 1);
    let (own, deeper): (Vec<_>, Vec<_>) = if layered.len() <= MERGE_BELOW || level == MAX_LEVEL {
        (layered, Vec::new())
    } else {
        layered.into_iter().partition(|&(_, layer)| layer < next)
    };

    let half = size * 0.5;
    let middle = min + half;
    let mut octants: [Vec<(u32, u32)>; 8] = Default::default();
    for (index, layer) in deeper {
        let above = points[index as usize].cmpge(middle);
        octants[above.bitmask() as usize].push((index, layer));
    }
    let build_child = |(octant, members): (usize, Vec<(u32, u32)>)| {
        let bit = |axis: usize| if octant >> axis & 1 == 1 { half } else { 0.0 };
        let corner = min + Vec3::new(bit(0), bit(1), bit(2));
        build_branch(points, members, level + 1, corner, half, field)
    };
    let children: Vec<Branch> = octants
        .into_par_iter()
        .enumerate()
        .filter(|(_, members)| !members.is_empty())
        .map(build_child)
        .collect();

    let first = first_layer(level);
    let last = own.iter().map(|&(_, layer)| layer).max().unwrap_or(first).max(first);
    let span = (last - first + 1).max(LAYERS_PER_LEVEL);
    let steps = LOD_STEPS as u32;
    let step_of =
        |layer: u32| if span <= steps { layer - first } else { (layer - first) * steps / span };

    let mut own = own;
    own.sort_by_key(|&(_, layer)| layer);
    let mut lod = [0u32; LOD_STEPS];
    for &(_, layer) in &own {
        lod[step_of(layer) as usize] += 1;
    }
    for index in 1..LOD_STEPS {
        lod[index] += lod[index - 1];
    }
    let dots: Vec<u32> = own.into_iter().map(|(index, _)| index).collect();
    let finest = if dots.is_empty() { field.typical() } else { field.around(&dots) };

    Branch {
        level,
        min,
        size,
        first_layer: first,
        finest,
        dots,
        lod,
        lod_step: span.max(steps) as f32 / (steps * LAYERS_PER_LEVEL) as f32,
        children,
    }
}

fn flatten(roots: Vec<(u16, Branch)>) -> (Tree, Vec<u32>) {
    let mut tree = Tree { roots: roots.len() as u32, nodes: Vec::new() };
    let mut order = Vec::new();
    let mut row: Vec<(u16, f32, Branch)> =
        roots.into_iter().map(|(group, branch)| (group, branch.size, branch)).collect();
    let mut next_child = row.len() as u32;

    while !row.is_empty() {
        let mut next_row = Vec::new();
        for (group, root_size, branch) in row {
            let child_count = branch.children.len() as u8;
            tree.nodes.push(Node {
                min: branch.min.into(),
                size: branch.size,
                first: order.len() as u32,
                count: branch.dots.len() as u32,
                first_child: if child_count == 0 { 0 } else { next_child },
                child_count,
                level: branch.level as u8,
                group,
                spacing: root_size
                    * (-(branch.first_layer as f32) / LAYERS_PER_LEVEL as f32).exp2(),
                lod_step: branch.lod_step,
                finest: branch.finest,
                lod: branch.lod,
            });
            order.extend(branch.dots);
            next_child += u32::from(child_count);
            next_row.extend(branch.children.into_iter().map(|child| (group, root_size, child)));
        }
        row = next_row;
    }
    (tree, order)
}
