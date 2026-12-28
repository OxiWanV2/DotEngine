use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use dot_core::pack::{PACKED_BYTES, SurfaceTable, pack_node};
use dot_core::pose::{pose_matrices, rest_joints};
use dot_format::{FIRST_CUSTOM_SHAPE, Facing, LOD_STEPS, Material, Model, Motion, Shape};
use glam::{Affine3A, Vec3, Vec3A};

use crate::gpu::{Gpu, Result};
use crate::heap::{GpuHeap, Span};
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
/// Rayon du disque de même surface que la silhouette moyenne d'un cube.
const CUBE_EXTENT: f32 = 1.38;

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
    layers: Vec<u32>,
}

/// Modèles présents sur le GPU.
#[derive(Debug)]
pub(crate) struct Library {
    pub points: GpuHeap,
    pub nodes: GpuHeap,
    pub surfaces: GpuHeap,
    pub shapes: ShapeAtlas,
    entries: Vec<(u32, Option<ModelEntry>)>,
}

impl Library {
    pub fn new(gpu: &Gpu) -> Self {
        Self {
            points: GpuHeap::new(gpu, "points", PACKED_BYTES as u32, 1 << 20),
            nodes: GpuHeap::new(gpu, "nœuds", size_of::<GpuNode>() as u32, 1 << 12),
            surfaces: GpuHeap::new(gpu, "surfaces", size_of::<GpuSurface>() as u32, 1 << 10),
            shapes: ShapeAtlas::new(gpu),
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

    pub fn add(&mut self, gpu: &Gpu, model: &Model) -> Result<ModelId> {
        if model.tree.is_none() {
            let mut sorted = model.clone();
            dot_core::build_tree(&mut sorted);
            return self.add(gpu, &sorted);
        }
        let entry = self.upload(gpu, model)?;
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
            entry.layers.into_iter().for_each(|layer| self.shapes.release(layer));
        }
    }

    fn upload(&mut self, gpu: &Gpu, model: &Model) -> Result<ModelEntry> {
        let empty = Default::default();
        let tree = model.tree.as_ref().unwrap_or(&empty);
        let dots = self.points.reserve(gpu, model.dots.len() as u32)?;
        let node_span = self.nodes.reserve(gpu, tree.nodes.len() as u32)?;

        let mut table = SurfaceTable::default();
        let mut packed = Vec::with_capacity(1 << 16);
        let mut written = dots.first;
        for node in &tree.nodes {
            packed.extend(pack_node(node, &model.dots[node.dots()], &mut table));
            if packed.len() >= 1 << 20 {
                self.points.write(gpu, written, &packed);
                written += packed.len() as u32;
                packed.clear();
            }
        }
        self.points.write(gpu, written, &packed);

        let layers: Vec<u32> =
            model.shapes.iter().map_while(|shape| self.shapes.add(gpu, &shape.field)).collect();
        if layers.len() < model.shapes.len() {
            log::warn!("trop de polices chargées : certaines seront remplacées par des ronds");
        }
        let cell = model.grid.map(|grid| grid.cell);
        let surfaces: Vec<GpuSurface> = table
            .keys()
            .iter()
            .map(|key| {
                let material = &model.materials[usize::from(key.material)];
                self.describe(material, key.shape, key.opacity(), &layers, cell)
            })
            .collect();
        let surface_span = self.surfaces.reserve(gpu, surfaces.len() as u32)?;
        self.surfaces.write(gpu, surface_span.first, &surfaces);

        let nodes: Vec<GpuNode> = tree
            .nodes
            .iter()
            .map(|node| GpuNode {
                low: node.min.into(),
                size: node.size,
                first: dots.first + node.first,
                spacing: node.spacing,
                lod_step: node.lod_step,
                finest: node.finest,
            })
            .collect();
        self.nodes.write(gpu, node_span.first, &nodes);

        Ok(ModelEntry {
            nodes: describe_nodes(model),
            first_node: node_span.first,
            groups: visible_roots(model),
            rest: pose_matrices(&model.groups, &rest_joints(&model.groups)),
            first_surface: surface_span.first,
            dot_count: model.dots.len() as u32,
            dots,
            node_span,
            surface_span,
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
            | flag(material.motion == Motion::Sway, SWAYS)
            | flag(material.motion == Motion::Wave, WAVES)
            | flag(material.lit, LIT)
            | flag(material.solid, SOLID)
            | flag(known == Some(Shape::Cube), CUBE)
            | flag(known == Some(Shape::Soft), SOFT)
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
        }
    }
}

fn describe_nodes(model: &Model) -> Vec<NodeInfo> {
    let Some(tree) = &model.tree else {
        return Vec::new();
    };
    let mut nodes: Vec<NodeInfo> = tree
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let half = node.size * 0.5;
            let largest = model.dots[node.dots()].iter().map(|dot| dot.size).fold(0.0, f32::max);
            NodeInfo {
                centre: Vec3A::from(node.min) + half,
                half,
                pad: largest * 0.5,
                spacing: node.spacing,
                lod_step: node.lod_step,
                next_spacing: tree.nodes[node.children()].first().map_or(0.0, |c| c.spacing),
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
