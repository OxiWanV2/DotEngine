use dot_core::build_tree;
use dot_core::rng::Rng;
use dot_format::{Dot, LOD_STEPS, Model, Node, Tree};
use glam::{DVec2, IVec2, Vec3};

/// Au-delà, une falaise ne reçoit pas plus de points.
const STEEPEST: f32 = 0.2;

/// Répartition des points d'une tuile de sol, la même pour toutes. Sa hiérarchie, longue à
/// construire, ne l'est qu'une fois.
#[derive(Debug)]
pub(crate) struct Pattern {
    /// Case de chaque point et place dans cette case, dans l'ordre de la hiérarchie.
    pub spots: Vec<(IVec2, DVec2)>,
    tree: Tree,
}

/// Points d'un nœud, puis de tout ce qu'il contient.
#[derive(Clone, Copy)]
struct Content {
    own: u32,
    all: u32,
    low: f32,
    high: f32,
    /// Surface réelle de ses points, rapportée à celle qu'ils occupent vus de dessus.
    area: f32,
}

impl Pattern {
    pub fn new(side: u32) -> Self {
        let mut rng = Rng::new(u64::from(side));
        let shifts: Vec<DVec2> = (0..side * side)
            .map(|_| DVec2::new(rng.range(0.1, 0.9).into(), rng.range(0.1, 0.9).into()))
            .collect();
        let cell = |index: u32| IVec2::new((index % side) as i32, (index / side) as i32);
        let dots = (0..).zip(&shifts).map(|(index, shift)| {
            let place = (cell(index).as_dvec2() + *shift).as_vec2();
            // La couleur porte le rang du point à travers le tri.
            let dot = Dot::new([place.x, 0.0, place.y], 1.0, index.to_le_bytes());
            dot.with_normal(Vec3::Y.into())
        });
        let mut flat = Model { dots: dots.collect(), ..Model::new() };
        build_tree(&mut flat);
        let spot = |dot: &Dot| {
            let index = u32::from_le_bytes(dot.color);
            (cell(index), shifts[index as usize])
        };
        Self { spots: flat.dots.iter().map(spot).collect(), tree: flat.tree.unwrap_or_default() }
    }

    /// Range des points posés selon ce motif. `dots` suit l'ordre de `spots`, `None` là où il n'y
    /// a rien ; `step` est l'écart entre deux cases et `corner` la place de la première.
    pub fn arrange(&self, dots: &[Option<Dot>], corner: [f32; 2], step: f32) -> (Vec<Dot>, Tree) {
        let nodes = &self.tree.nodes;
        let mut contents: Vec<Content> = nodes
            .iter()
            .map(|node| {
                let own = dots.get(node.dots()).unwrap_or_default().iter().flatten();
                let start = Content { own: 0, all: 0, low: f32::MAX, high: f32::MIN, area: 0.0 };
                own.fold(start, |content, dot| Content {
                    own: content.own + 1,
                    all: content.all + 1,
                    low: content.low.min(dot.position[1]),
                    high: content.high.max(dot.position[1]),
                    area: content.area + 1.0 / dot.normal().map_or(1.0, |n| n[1]).max(STEEPEST),
                })
            })
            .collect();
        // Un nœud est toujours rangé avant ceux qu'il contient.
        for index in (0..nodes.len()).rev() {
            for child in nodes[index].children() {
                let below = contents[child];
                let content = &mut contents[index];
                content.all += below.all;
                content.low = content.low.min(below.low);
                content.high = content.high.max(below.high);
            }
        }

        let full = |index: &usize| contents[*index].all > 0;
        let mut row: Vec<usize> = (0..self.tree.roots as usize).filter(full).collect();
        let mut tree = Tree { roots: row.len() as u32, nodes: Vec::with_capacity(nodes.len()) };
        let mut kept = Vec::with_capacity(dots.len());
        while !row.is_empty() {
            let mut next_child = (tree.nodes.len() + row.len()) as u32;
            let mut next_row = Vec::new();
            for index in row {
                let (node, content) = (&nodes[index], contents[index]);
                let children = next_row.len();
                next_row.extend(node.children().filter(full));
                let child_count = (next_row.len() - children) as u8;
                let own = dots.get(node.dots()).unwrap_or_default();
                let count = |until: u32| own.iter().take(until as usize).flatten().count() as u32;
                let lod: [u32; LOD_STEPS] = match content.own == node.count {
                    true => node.lod,
                    false => node.lod.map(count),
                };
                // Une pente écarte ses points : sans cela, on en retirerait trop de loin.
                let stretch = (content.area / content.own.max(1) as f32).max(1.0).sqrt();
                tree.nodes.push(Node {
                    min: [
                        corner[0] + node.min[0] * step,
                        content.low,
                        corner[1] + node.min[2] * step,
                    ],
                    // Une pente raide est plus haute que large.
                    size: (node.size * step).max((content.high - content.low) * 1.001),
                    first: kept.len() as u32,
                    count: content.own,
                    first_child: if child_count == 0 { 0 } else { next_child },
                    child_count,
                    spacing: node.spacing * step * stretch,
                    finest: node.finest * step * stretch,
                    lod,
                    ..*node
                });
                kept.extend(own.iter().flatten());
                next_child += u32::from(child_count);
            }
            row = next_row;
        }
        (kept, tree)
    }
}
