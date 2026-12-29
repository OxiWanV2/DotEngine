use std::borrow::Cow;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use dot_core::pack::{PACKED_BYTES, PackedDot, SurfaceKey, SurfaceTable, pack_node, pack_origin};
use dot_core::pose::{pose_matrices, rest_joints};
use dot_format::{
    CustomShape, Dot, FIRST_CUSTOM_SHAPE, Facing, LOD_STEPS, Material, Model, Motion, Node, Shape,
};
use dot_material::{Baked, Hides, Rule};
use glam::{Affine3A, Vec3, Vec3A};

use crate::gpu::{Gpu, Result};
use crate::heap::{GpuHeap, Span};
use crate::rules::{RulePlace, Rules};
use crate::scene::ModelId;
use crate::shapes::ShapeAtlas;

const FACES_CAMERA: u32 = 1 << 16;
const SWAYS: u32 = 1 << 17;
const WAVES: u32 = 1 << 18;
const LIT: u32 = 1 << 19;
const SOLID: u32 = 1 << 20;
const CUBE: u32 = 1 << 21;
const SOFT: u32 = 1 << 22;
const ROUND: u32 = 1 << 23;
const WHOLE: u32 = 1 << 24;
const UPRIGHT: u32 = 1 << 25;
const PIERCED: u32 = 1 << 26;
const PACKED_WORDS: u32 = PACKED_BYTES as u32 / 4;
/// Rayon du disque de même surface que la silhouette moyenne d'un cube.
const CUBE_EXTENT: f32 = 1.38;
/// Plus grand écart d'un point que le vent ou la houle déplace, en amplitudes de sa matière.
const FARTHEST: f32 = 2.5;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GpuNode {
    low: Vec3,
    size: f32,
    first: u32,
    spacing: f32,
    lod_step: f32,
    finest: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuSurface {
    light: [f32; 4],
    strength: f32,
    alpha: f32,
    size: f32,
    flags: u32,
    rule: u32,
    rule_size: u32,
    relief: f32,
    rule_index: u32,
}

/// Version d'un nœud destinée au parcours sur le processeur.
#[derive(Clone, Debug)]
pub(crate) struct NodeInfo {
    pub centre: Vec3A,
    pub half: f32,
    /// Plus grand rayon des points du sous-arbre.
    pub pad: f32,
    pub spacing: f32,
    pub lod_step: f32,
    /// Espacement des premiers points des enfants, nul s'il n'y en a pas.
    pub next_spacing: f32,
    pub first_child: u32,
    pub child_count: u8,
    pub is_root: bool,
    pub lod: [u32; LOD_STEPS],
}

#[derive(Debug)]
pub(crate) struct ModelEntry {
    pub nodes: Vec<NodeInfo>,
    pub first_node: u32,
    /// Racines de chaque groupe visible.
    pub groups: Vec<(u16, Range<u32>)>,
    pub rest: Vec<Affine3A>,
    pub first_surface: u32,
    pub dot_count: u32,
    dots: Span,
    node_span: Span,
    surface_span: Span,
    rules: Vec<u32>,
    layers: Vec<u32>,
}

/// Modèle rangé et compressé, prêt à partir sur le GPU.
///
/// Sa préparation est la partie longue d'un chargement : elle se fait sur n'importe quel fil.
#[derive(Clone, Debug)]
pub struct Prepared {
    packed: Vec<PackedDot>,
    /// Le premier point de chaque nœud est compté depuis le début du modèle.
    nodes: Vec<GpuNode>,
    infos: Vec<NodeInfo>,
    groups: Vec<(u16, Range<u32>)>,
    rest: Vec<Affine3A>,
    surfaces: Vec<SurfaceKey>,
    materials: Vec<Material>,
    shapes: Vec<CustomShape>,
    rules: Vec<Rule>,
    rule_of: Vec<Option<u16>>,
    cell: Option<f32>,
    dot_count: u32,
}

impl Prepared {
    /// Construit la hiérarchie si elle manque, applique les règles des matières et compresse les
    /// points.
    pub fn new(model: &Model) -> Result<Self> {
        let mut source = Cow::Borrowed(model);
        if source.tree.is_none() {
            dot_core::build_tree(source.to_mut());
        }
        let baked = dot_material::bake(&source)?;
        Ok(Self::pack(&source, baked))
    }

    /// Comme `new`, pour un morceau de grille dont les cases voisines sont ailleurs.
    pub fn among(model: &Model, hides: Hides<'_>) -> Result<Self> {
        let mut source = Cow::Borrowed(model);
        if source.tree.is_none() {
            dot_core::build_tree(source.to_mut());
        }
        let baked = dot_material::bake_among(&source, hides)?;
        Ok(Self::pack(&source, baked))
    }

    /// `source` est le modèle tel que l'auteur l'a fait, `baked` le même après ses règles.
    fn pack(source: &Model, baked: Option<Baked>) -> Self {
        let model = baked.as_ref().map_or(source, |baked| &baked.model);
        let empty = Default::default();
        let tree = model.tree.as_ref().unwrap_or(&empty);
        let mut table = SurfaceTable::default();
        let mut packed = Vec::with_capacity(model.dots.len());
        let mut nodes = Vec::with_capacity(tree.nodes.len());
        for (index, node) in tree.nodes.iter().enumerate() {
            match &baked {
                Some(baked) => {
                    let is_root = index < tree.roots as usize;
                    packed.extend(pack_ruled(node, is_root, &source.dots, baked, &mut table));
                }
                None => packed.extend(pack_node(node, &model.dots[node.dots()], &mut table)),
            }
            nodes.push(GpuNode {
                low: node.min.into(),
                size: node.size,
                first: packed.len() as u32 - node.count,
                spacing: node.spacing,
                lod_step: node.lod_step,
                finest: node.finest,
            });
        }
        Self {
            packed,
            nodes,
            infos: describe_nodes(source, baked.as_ref()),
            groups: visible_roots(model),
            rest: pose_matrices(&model.groups, &rest_joints(&model.groups)),
            surfaces: table.keys().to_vec(),
            materials: model.materials.clone(),
            shapes: model.shapes.clone(),
            cell: model.grid.map(|grid| grid.cell),
            dot_count: model.dots.len() as u32,
            rules: baked.as_ref().map(|baked| baked.rules.clone()).unwrap_or_default(),
            rule_of: baked.map(|baked| baked.rule_of).unwrap_or_default(),
        }
    }

    pub fn dot_count(&self) -> u32 {
        self.dot_count
    }
}

/// Modèles présents sur le GPU.
#[derive(Debug)]
pub(crate) struct Library {
    pub points: GpuHeap,
    pub nodes: GpuHeap,
    pub surfaces: GpuHeap,
    pub shapes: ShapeAtlas,
    pub rules: Rules,
    entries: Vec<(u32, Option<ModelEntry>)>,
}

impl Library {
    pub fn new(gpu: &Gpu) -> Self {
        Self {
            points: GpuHeap::new(gpu, "points", PACKED_BYTES as u32, 1 << 20),
            nodes: GpuHeap::new(gpu, "nœuds", size_of::<GpuNode>() as u32, 1 << 12),
            surfaces: GpuHeap::new(gpu, "surfaces", size_of::<GpuSurface>() as u32, 1 << 10),
            shapes: ShapeAtlas::new(gpu),
            rules: Rules::new(gpu),
            entries: Vec::new(),
        }
    }

    pub fn get(&self, id: ModelId) -> Option<&ModelEntry> {
        let (generation, entry) = self.entries.get(id.index as usize)?;
        entry.as_ref().filter(|_| *generation == id.generation)
    }

    pub fn dot_count(&self) -> u64 {
        self.entries
            .iter()
            .filter_map(|(_, entry)| entry.as_ref())
            .map(|e| u64::from(e.dot_count))
            .sum()
    }

    pub fn add(&mut self, gpu: &Gpu, prepared: &Prepared) -> Result<ModelId> {
        let entry = self.upload(gpu, prepared)?;
        let free = self.entries.iter().position(|(_, entry)| entry.is_none());
        let index = free.unwrap_or_else(|| {
            self.entries.push((0, None));
            self.entries.len() - 1
        });
        let slot = &mut self.entries[index];
        slot.1 = Some(entry);
        Ok(ModelId { index: index as u32, generation: slot.0 })
    }

    pub fn remove(&mut self, id: ModelId) {
        if self.get(id).is_none() {
            return;
        }
        let slot = &mut self.entries[id.index as usize];
        slot.0 = slot.0.wrapping_add(1);
        if let Some(entry) = slot.1.take() {
            self.points.release(entry.dots);
            self.nodes.release(entry.node_span);
            self.surfaces.release(entry.surface_span);
            entry.rules.into_iter().for_each(|rule| self.rules.release(rule));
            entry.layers.into_iter().for_each(|layer| self.shapes.release(layer));
        }
    }

    fn upload(&mut self, gpu: &Gpu, prepared: &Prepared) -> Result<ModelEntry> {
        let dots = self.points.reserve(gpu, prepared.packed.len() as u32)?;
        self.points.write(gpu, dots.first, &prepared.packed);
        let node_span = self.nodes.reserve(gpu, prepared.nodes.len() as u32)?;
        let nodes: Vec<GpuNode> = prepared
            .nodes
            .iter()
            .map(|node| GpuNode { first: node.first + dots.first, ..*node })
            .collect();
        self.nodes.write(gpu, node_span.first, &nodes);

        let layers: Vec<u32> =
            prepared.shapes.iter().map_while(|shape| self.shapes.add(gpu, &shape.field)).collect();
        if layers.len() < prepared.shapes.len() {
            log::warn!("trop de polices chargées : certaines seront remplacées par des ronds");
        }
        let places: Vec<RulePlace> =
            prepared.rules.iter().map(|rule| self.rules.add(gpu, rule)).collect::<Result<_>>()?;
        let place_of = |material: u8| {
            let rule = prepared.rule_of.get(usize::from(material)).copied().flatten();
            rule.map_or_else(RulePlace::default, |rule| places[usize::from(rule)])
        };
        let surfaces: Vec<GpuSurface> = prepared
            .surfaces
            .iter()
            .map(|key| {
                let material = &prepared.materials[usize::from(key.material)];
                let (cell, place) = (prepared.cell, place_of(key.material));
                self.describe(material, key.shape, key.opacity(), &layers, cell, place)
            })
            .collect();
        let surface_span = self.surfaces.reserve(gpu, surfaces.len() as u32)?;
        self.surfaces.write(gpu, surface_span.first, &surfaces);

        Ok(ModelEntry {
            nodes: prepared.infos.clone(),
            first_node: node_span.first,
            groups: prepared.groups.clone(),
            rest: prepared.rest.clone(),
            first_surface: surface_span.first,
            dot_count: prepared.dot_count,
            dots,
            node_span,
            surface_span,
            rules: places.iter().map(|place| place.index).collect(),
            layers,
        })
    }

    pub fn describe(
        &self,
        material: &Material,
        shape: u8,
        opacity: f32,
        layers: &[u32],
        cell: Option<f32>,
        rule: RulePlace,
    ) -> GpuSurface {
        let known = Shape::from_id(shape);
        let layer = match shape.checked_sub(FIRST_CUSTOM_SHAPE) {
            Some(custom) => layers.get(usize::from(custom)).copied().unwrap_or(0),
            None => shape.into(),
        };
        let extent =
            if known == Some(Shape::Cube) { CUBE_EXTENT } else { self.shapes.extent(layer) };
        let flag = |condition, bit| if condition { bit } else { 0 };
        let flags = layer
            | ((extent * 128.0).round() as u32).min(255) << 8
            | flag(material.facing == Facing::Camera, FACES_CAMERA)
            | flag(material.facing == Facing::Upright, UPRIGHT)
            | flag(material.motion == Motion::Sway, SWAYS)
            | flag(material.motion == Motion::Wave, WAVES)
            | flag(material.lit, LIT)
            | flag(material.solid, SOLID)
            | flag(known == Some(Shape::Cube), CUBE)
            | flag(known == Some(Shape::Soft), SOFT)
            | flag(rule.draws_dots, WHOLE)
            | flag(rule.is_pierced && known == Some(Shape::Cube), PIERCED)
            | flag(known == Some(Shape::Round) || (known.is_none() && layer == 0), ROUND);
        GpuSurface {
            light: [
                material.roughness,
                material.metallic,
                material.emission,
                material.translucency,
            ],
            strength: material.motion_strength,
            alpha: opacity,
            // Les cubes d'une grille doivent se toucher exactement.
            size: if known == Some(Shape::Cube) { cell.unwrap_or(0.0) } else { 0.0 },
            flags,
            rule: rule.first,
            rule_size: rule.size,
            relief: rule.relief,
            rule_index: rule.index,
        }
    }
}

/// Place des états d'origine d'un nœud, comptée en points.
fn origin_room(count: u32) -> u32 {
    (count * 2).div_ceil(PACKED_WORDS)
}

/// Empaquette un nœud dont des matières ont une règle. L'état d'origine des points précède les
/// points eux-mêmes, du dernier au premier : le début du nœud suffit à le retrouver.
fn pack_ruled(
    node: &Node,
    is_root: bool,
    source: &[Dot],
    baked: &Baked,
    table: &mut SurfaceTable,
) -> Vec<PackedDot> {
    let mut order: Vec<usize> = node.dots().collect();
    let shown = order.iter().position(|&index| baked.model.dots[index].color[3] > 0);
    if let Some(shown) = shown.filter(|_| is_root) {
        // Le premier point représente à lui seul un objet lointain.
        order.swap(0, shown);
    }

    let mut words = vec![0; (origin_room(node.count) * PACKED_WORDS) as usize];
    for (slot, &index) in words.rchunks_exact_mut(2).zip(&order) {
        slot.copy_from_slice(&pack_origin(&source[index], baked.origins[index]));
    }
    let mut packed: Vec<PackedDot> =
        words.as_chunks().0.iter().map(|words| PackedDot(*words)).collect();
    let dots: Vec<Dot> = order
        .iter()
        .map(|&index| {
            let mut dot = baked.model.dots[index];
            if dot.color[3] == 0 {
                // Masqué par sa règle : ses détails gardent son opacité d'origine.
                dot.color[3] = source[index].color[3];
                dot.size = 0.0;
            }
            dot
        })
        .collect();
    packed.extend(pack_node(node, &dots, table));
    packed
}

fn describe_nodes(source: &Model, baked: Option<&Baked>) -> Vec<NodeInfo> {
    let model = baked.map_or(source, |baked| &baked.model);
    let Some(tree) = &model.tree else {
        return Vec::new();
    };
    // De près, les détails d'un point débordent de son disque d'origine.
    let relief = baked.iter().flat_map(|baked| &baked.rules).map(|rule| rule.relief);
    let relief = relief.fold(0.0, f32::max);
    let drift = |index: usize| {
        let material = &source.materials[usize::from(source.dots[index].material)];
        let is_still = material.motion == Motion::Still;
        if is_still { 0.0 } else { material.motion_strength * FARTHEST }
    };
    let reach = |index: usize| {
        let still = match baked {
            Some(baked) => source.dots[index].size.max(baked.model.dots[index].size) + relief,
            // Jusqu'au coin d'un cube.
            None => source.dots[index].size * 0.87,
        };
        still + drift(index)
    };
    let mut nodes: Vec<NodeInfo> = tree
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let half = node.size * 0.5;
            NodeInfo {
                centre: Vec3A::from(node.min) + half,
                half,
                pad: node.dots().map(reach).fold(0.0, f32::max),
                spacing: node.spacing,
                lod_step: node.lod_step,
                next_spacing: tree.nodes[node.children()]
                    .iter()
                    .map(|c| c.spacing)
                    .fold(0.0, f32::max),
                first_child: node.first_child,
                child_count: node.child_count,
                is_root: index < tree.roots as usize,
                lod: node.lod,
            }
        })
        .collect();
    // Les enfants suivent toujours leur parent : un parcours à rebours suffit.
    for index in (0..nodes.len()).rev() {
        let children = tree.nodes[index].children();
        let deepest = nodes[children].iter().map(|child| child.pad).fold(0.0, f32::max);
        nodes[index].pad = nodes[index].pad.max(deepest);
    }
    nodes
}

fn visible_roots(model: &Model) -> Vec<(u16, Range<u32>)> {
    let Some(tree) = &model.tree else {
        return Vec::new();
    };
    let mut visible: Vec<bool> = Vec::with_capacity(model.groups.len());
    for group in &model.groups {
        let parent = group.parent.is_none_or(|parent| visible[usize::from(parent)]);
        visible.push(group.visible && parent);
    }
    let mut groups: Vec<(u16, Range<u32>)> = Vec::new();
    for (index, node) in tree.nodes[..tree.roots as usize].iter().enumerate() {
        let index = index as u32;
        match groups.last_mut() {
            Some((group, range)) if *group == node.group => range.end = index + 1,
            _ => groups.push((node.group, index..index + 1)),
        }
    }
    groups.retain(|(group, _)| visible[usize::from(*group)]);
    groups
}
