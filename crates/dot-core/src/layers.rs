use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use glam::{IVec3, Vec3};
use rayon::prelude::*;

use crate::grid::cell_at;

/// L'espacement diminue d'un quart d'octave d'une couche à la suivante.
pub(crate) const LAYERS_PER_LEVEL: u32 = 4;
/// La racine part de sa propre taille et descend à 1/64, chaque niveau suivant divise par deux.
pub(crate) const ROOT_LAYERS: u32 = 24;
pub(crate) const MAX_LEVEL: u32 = 12;
const LAST_LAYER: u32 = ROOT_LAYERS + MAX_LEVEL * LAYERS_PER_LEVEL - 1;
/// Côté d'un bloc, en rayons de la première couche traitée.
const BLOCK_RADII: f32 = 4.0;
/// Côté des cases où un seul candidat suffit, en rayons de la dernière couche traitée.
const THINNING: f32 = 0.3;

#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u64((*byte).into());
        }
    }

    fn write_u64(&mut self, value: u64) {
        let mixed = (self.0 ^ value).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = mixed ^ (mixed >> 32);
    }
}

type BlockIndex = HashMap<u64, u32, BuildHasherDefault<KeyHasher>>;

#[derive(Clone, Copy)]
struct Candidate {
    position: Vec3,
    index: u32,
}

#[derive(Clone, Copy)]
struct Tagged {
    key: u64,
    index: u32,
    layer: Option<u32>,
}

struct Block {
    cell: IVec3,
    accepted: Vec<(Vec3, u32, u32)>,
    waiting: Vec<Candidate>,
    spare: Vec<u32>,
}

fn block_key(cell: IVec3) -> u64 {
    let wrap = |value: i32| u64::from((value + (1 << 20)) as u32 & 0x1f_ffff);
    wrap(cell.x) | wrap(cell.y) << 21 | wrap(cell.z) << 42
}

pub(crate) fn layer_radius(size: f32, layer: u32) -> f32 {
    size * (-((layer + 1) as f32) / LAYERS_PER_LEVEL as f32).exp2()
}

pub(crate) fn first_layer(level: u32) -> u32 {
    if level == 0 { 0 } else { ROOT_LAYERS + (level - 1) * LAYERS_PER_LEVEL }
}

/// Attribue chaque point à une couche de plus en plus fine. L'union des premières couches
/// est toujours un semis de Poisson : n'importe quel début de liste est donc bien réparti.
pub(crate) fn assign_layers(
    points: &[Vec3],
    members: Vec<u32>,
    min: Vec3,
    size: f32,
) -> Vec<(u32, u32)> {
    let total = members.len();
    let mut accepted: Vec<(u32, u32)> = Vec::with_capacity(total);
    let mut waiting = members;
    let mut layer = 0;

    while !waiting.is_empty() {
        let count = if layer < ROOT_LAYERS { 8 } else { LAYERS_PER_LEVEL };
        (accepted, waiting) = refine(points, accepted, waiting, min, size, layer, count);
        layer += count;

        // Les derniers points sont des doublons ou presque : inutile de les départager.
        let exhausted = layer >= ROOT_LAYERS && waiting.len() * 200 < total;
        if exhausted || layer > LAST_LAYER {
            accepted.extend(waiting.drain(..).map(|index| (index, layer.min(LAST_LAYER))));
        }
    }
    accepted
}

fn refine(
    points: &[Vec3],
    accepted: Vec<(u32, u32)>,
    waiting: Vec<u32>,
    min: Vec3,
    size: f32,
    first: u32,
    count: u32,
) -> (Vec<(u32, u32)>, Vec<u32>) {
    let side = BLOCK_RADII * layer_radius(size, first);
    let cell_of = |index: u32| cell_at((points[index as usize] - min) / side);

    let mut tagged: Vec<Tagged> = Vec::with_capacity(accepted.len() + waiting.len());
    tagged.extend(accepted.iter().map(|&(index, layer)| Tagged {
        key: block_key(cell_of(index)),
        index,
        layer: Some(layer),
    }));
    tagged.extend(waiting.iter().map(|&index| Tagged {
        key: block_key(cell_of(index)),
        index,
        layer: None,
    }));
    // Le tri est stable : l'ordre aléatoire d'origine subsiste à l'intérieur de chaque bloc.
    tagged.par_sort_by_key(|entry| entry.key);

    let thinning = THINNING * layer_radius(size, first + count - 1);
    let runs: Vec<&[Tagged]> = tagged.chunk_by(|a, b| a.key == b.key).collect();
    let mut blocks: Vec<Block> = runs
        .into_par_iter()
        .map(|run| make_block(points, run, cell_of(run[0].index), min, side, thinning))
        .collect();
    let index: BlockIndex =
        blocks.iter().enumerate().map(|(i, block)| (block_key(block.cell), i as u32)).collect();

    // Deux blocs de même parité ne se touchent pas : ils se traitent en parallèle.
    let mut colours: [Vec<u32>; 8] = Default::default();
    for (position, block) in blocks.iter().enumerate() {
        let parity = block.cell & 1;
        colours[(parity.x | parity.y << 1 | parity.z << 2) as usize].push(position as u32);
    }
    for layer in first..first + count {
        let radius = layer_radius(size, layer);
        for colour in &colours {
            let settle = |&position: &u32| {
                let block = &blocks[position as usize];
                settle_block(block, &blocks, &index, min, side, radius, layer)
            };
            let results: Vec<_> = if colour.len() < 32 {
                colour.iter().map(settle).collect()
            } else {
                colour.par_iter().with_min_len(8).map(settle).collect()
            };
            for (&position, (accepted, waiting)) in colour.iter().zip(results) {
                let block = &mut blocks[position as usize];
                block.accepted.extend(accepted);
                block.waiting = waiting;
            }
        }
    }

    let mut accepted = Vec::with_capacity(tagged.len());
    let mut waiting = Vec::new();
    for block in blocks {
        accepted.extend(block.accepted.into_iter().map(|(_, index, layer)| (index, layer)));
        waiting.extend(block.waiting.into_iter().map(|candidate| candidate.index));
        waiting.extend(block.spare);
    }
    (accepted, waiting)
}

fn make_block(
    points: &[Vec3],
    run: &[Tagged],
    cell: IVec3,
    min: Vec3,
    side: f32,
    thinning: f32,
) -> Block {
    let mut block = Block { cell, accepted: Vec::new(), waiting: Vec::new(), spare: Vec::new() };
    let cells = (side / thinning).ceil() as usize + 1;
    let corner = min + cell.as_vec3() * side;
    let thin = run.len() > 64;
    let mut taken = vec![0u64; if thin { (cells * cells * cells).div_ceil(64) } else { 0 }];

    for entry in run {
        let position = points[entry.index as usize];
        if let Some(layer) = entry.layer {
            block.accepted.push((position, entry.index, layer));
            continue;
        }
        if thin {
            let local = ((position - corner) / thinning).max(Vec3::ZERO).as_uvec3();
            let [x, y, z] = local.to_array().map(|v| (v as usize).min(cells - 1));
            let bit = x + cells * (y + cells * z);
            if taken[bit / 64] >> (bit % 64) & 1 == 1 {
                block.spare.push(entry.index);
                continue;
            }
            taken[bit / 64] |= 1 << (bit % 64);
        }
        block.waiting.push(Candidate { position, index: entry.index });
    }
    block
}

type Settled = (Vec<(Vec3, u32, u32)>, Vec<Candidate>);

fn settle_block(
    block: &Block,
    blocks: &[Block],
    index: &BlockIndex,
    min: Vec3,
    side: f32,
    radius: f32,
    layer: u32,
) -> Settled {
    let limit = radius * radius;
    let corner = min + block.cell.as_vec3() * side;
    let mut accepted: Vec<(Vec3, u32, u32)> = Vec::new();
    let mut waiting = Vec::with_capacity(block.waiting.len());
    let near = |list: &[(Vec3, u32, u32)], position: Vec3| {
        list.iter().any(|(other, _, _)| other.distance_squared(position) < limit)
    };
    let near_neighbour = |position: Vec3| {
        let local = position - corner;
        let toward = |value: f32| i32::from(value > side - radius) - i32::from(value < radius);
        let step = IVec3::new(toward(local.x), toward(local.y), toward(local.z));
        (1..8).any(|mask| {
            let pick = IVec3::new(mask & 1, mask >> 1 & 1, mask >> 2 & 1);
            // Un axe sans voisin proche donnerait deux fois le même bloc.
            if (pick.cmpeq(IVec3::ONE) & step.cmpeq(IVec3::ZERO)).any() {
                return false;
            }
            index
                .get(&block_key(block.cell + pick * step))
                .is_some_and(|&other| near(&blocks[other as usize].accepted, position))
        })
    };

    for candidate in &block.waiting {
        let position = candidate.position;
        if near(&block.accepted, position) || near(&accepted, position) || near_neighbour(position)
        {
            waiting.push(*candidate);
        } else {
            accepted.push((position, candidate.index, layer));
        }
    }
    (accepted, waiting)
}
