use crate::error::{FormatError, Result, check_limit};
use crate::{Limits, MAX_COORDINATE};

pub const LOD_STEPS: usize = 16;

/// Nœud d'un octree additif : ses points complètent ceux de ses ancêtres.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub min: [f32; 3],
    pub size: f32,
    pub first: u32,
    pub count: u32,
    pub first_child: u32,
    pub child_count: u8,
    pub level: u8,
    pub group: u16,
    /// Espacement des premiers points du nœud.
    pub spacing: f32,
    /// Octaves d'espacement couvertes par chacun des [`LOD_STEPS`] paliers.
    pub lod_step: f32,
    /// Espacement des points une fois tout le sous-arbre affiché.
    pub finest: f32,
    /// Nombre de points cumulé à la fin de chaque palier.
    pub lod: [u32; LOD_STEPS],
}

impl Node {
    pub fn children(&self) -> std::ops::Range<usize> {
        let first = self.first_child as usize;
        first..first + usize::from(self.child_count)
    }

    pub fn dots(&self) -> std::ops::Range<usize> {
        self.first as usize..self.first as usize + self.count as usize
    }

    /// Espacement des derniers points du nœud.
    pub fn end_spacing(&self) -> f32 {
        self.spacing * (-self.lod_step * LOD_STEPS as f32).exp2()
    }
}

/// Forêt rangée en largeur : les racines d'abord, puis chaque fratrie d'un seul tenant.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    pub roots: u32,
    pub nodes: Vec<Node>,
}

pub(crate) fn validate_tree(
    tree: &Tree,
    dot_count: usize,
    group_count: usize,
    limits: &Limits,
) -> Result<()> {
    check_limit("nombre de nœuds", tree.nodes.len() as u64, limits.max_nodes.into())?;
    let mut next_child = tree.roots as usize;
    let mut next_dot = 0u64;

    for (index, node) in tree.nodes.iter().enumerate() {
        let fail = |reason| Err(FormatError::Invalid { kind: "nœud", index, reason });
        if u64::from(node.first) != next_dot {
            return fail("les points des nœuds doivent se suivre");
        }
        next_dot += u64::from(node.count);
        if node.child_count > 8 {
            return fail("plus de huit enfants");
        }
        if node.child_count > 0 {
            if node.first_child as usize != next_child || next_child <= index {
                return fail("enfants mal rangés");
            }
            next_child += usize::from(node.child_count);
        }
        if usize::from(node.group) >= group_count {
            return fail("groupe inexistant");
        }
        if !node.lod.is_sorted() || node.lod[LOD_STEPS - 1] != node.count {
            return fail("paliers de détail incohérents");
        }
        let positive = |value: f32| value > 0.0 && value <= 4.0 * MAX_COORDINATE;
        if !positive(node.size) || !positive(node.spacing) || !positive(node.finest) {
            return fail("dimensions hors limites");
        }
        if !(node.lod_step > 0.0 && node.lod_step <= 4.0) {
            return fail("palier de détail hors limites");
        }
        if node.min.iter().any(|v| v.is_nan() || v.abs() > 4.0 * MAX_COORDINATE) {
            return fail("position hors limites");
        }
    }
    if next_child != tree.nodes.len() || next_dot != dot_count as u64 {
        return Err(FormatError::Corrupt("la hiérarchie ne couvre pas tous les points"));
    }
    Ok(())
}
