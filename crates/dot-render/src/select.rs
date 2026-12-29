use bytemuck::{Pod, Zeroable};
use dot_format::LOD_STEPS;
use glam::{Affine3A, DVec3, Vec3A, Vec4, Vec4Swizzles};
use rayon::prelude::*;

use crate::library::{Library, ModelEntry};
use crate::scene::Instance;
use crate::view::{Frustum, VIEW_FLAT, ViewUniform};

pub(crate) const BATCH_DOTS: u32 = 128;
const DRAW_ROOT: u32 = 1;
/// Instances traitées par tâche.
const CHUNK: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuInstance {
    now: [Vec4; 3],
    past: [Vec4; 3],
    scale: f32,
    tint: [u8; 4],
    seed: u32,
    surfaces: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuDraw {
    node: u32,
    instance: u32,
    count: u32,
    flags: u32,
}

/// Nœuds à afficher pour une vue, avec le nombre de points utiles de chacun.
#[derive(Debug, Default)]
pub(crate) struct Selection {
    pub instances: Vec<GpuInstance>,
    pub draws: Vec<GpuDraw>,
    pub batches: u32,
    pub dots: u64,
}

/// Paramètres d'une vue utiles au choix des nœuds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lens {
    frustum: Frustum,
    forward: Vec4,
    near: f32,
    focal: f32,
    flat: bool,
    /// Vue du soleil : les objets sans ombre n'y sont pas.
    is_shadow: bool,
    spacing: f32,
    /// Origine des positions relatives, à l'image courante et à la précédente.
    origin: DVec3,
    past_origin: DVec3,
}

impl Lens {
    pub fn new(view: &ViewUniform, origin: DVec3, past_origin: DVec3) -> Self {
        Self {
            frustum: Frustum::new(&view.clip),
            forward: view.forward,
            near: view.near,
            focal: view.focal,
            flat: view.flags & VIEW_FLAT != 0,
            is_shadow: false,
            spacing: view.spacing,
            origin,
            past_origin,
        }
    }

    /// Vue d'une source d'ombre, qui doit voir les obstacles placés avant le volume qu'elle couvre.
    pub fn casting(mut self) -> Self {
        self.is_shadow = true;
        self.frustum.planes[4] = Vec4::W;
        self
    }
}

/// Rayon des points sur seize bits, en échelle logarithmique et arrondi au-dessus.
fn pack_pad(pad: f32) -> u32 {
    ((pad.log2() + 32.0) * 512.0).ceil().clamp(0.0, 65535.0) as u32
}

fn rows(matrix: &Affine3A) -> [Vec4; 3] {
    let transposed = matrix.matrix3.transpose();
    let shift = matrix.translation;
    [
        transposed.x_axis.extend(shift.x),
        transposed.y_axis.extend(shift.y),
        transposed.z_axis.extend(shift.z),
    ]
}

impl Selection {
    pub fn new(library: &Library, instances: &[Instance], lens: &Lens) -> Self {
        let parts: Vec<Selection> = instances
            .par_chunks(CHUNK)
            .map(|chunk| {
                let mut part = Selection::default();
                let mut stack = Vec::new();
                let shown = |instance: &&Instance| instance.shadow || !lens.is_shadow;
                for instance in chunk.iter().filter(shown) {
                    if let Some(model) = library.get(instance.model) {
                        part.visit(model, instance, lens, &mut stack);
                    }
                }
                part
            })
            .collect();

        let mut whole = Selection::default();
        for part in parts {
            let shift = whole.instances.len() as u32;
            whole.instances.extend(part.instances);
            whole.draws.extend(
                part.draws.into_iter().map(|d| GpuDraw { instance: d.instance + shift, ..d }),
            );
            whole.batches += part.batches;
            whole.dots += part.dots;
        }
        whole
    }

    fn visit(
        &mut self,
        model: &ModelEntry,
        instance: &Instance,
        lens: &Lens,
        stack: &mut Vec<u32>,
    ) {
        let placed = instance.transform.relative_to(lens.origin);
        let placed_before = instance.past.relative_to(lens.past_origin);
        let (now, past) = match &instance.pose {
            Some(pose)
                if pose.now.len() == model.rest.len() && pose.past.len() == model.rest.len() =>
            {
                (&pose.now, &pose.past)
            }
            _ => (&model.rest, &model.rest),
        };

        for (group, roots) in &model.groups {
            let group = usize::from(*group);
            let matrix = placed * now[group];
            let axes = matrix.matrix3;
            let scale = axes.x_axis.length();
            // Demi-largeur, le long de chaque plan, d'un cube de demi-côté 1.
            let spread = |axis: Vec3A| {
                axes.x_axis.dot(axis).abs()
                    + axes.y_axis.dot(axis).abs()
                    + axes.z_axis.dot(axis).abs()
            };
            let spreads = lens.frustum.planes.map(|plane| spread(plane.xyz().into()));
            let deep = spread(lens.forward.xyz().into());
            let mut slot = None;

            stack.extend(roots.clone());
            while let Some(index) = stack.pop() {
                let node = &model.nodes[index as usize];
                let centre = matrix.transform_point3a(node.centre).extend(1.0);
                let pad = node.pad * scale;
                let outside =
                    |(plane, spread): (&Vec4, f32)| plane.dot(centre) < -(spread * node.half + pad);
                if lens.frustum.planes.iter().zip(spreads).any(outside) {
                    continue;
                }

                let nearest = lens.forward.dot(centre) - deep * node.half - pad;
                let unit = if lens.flat { 1.0 } else { nearest.max(lens.near) };
                let spacing = lens.spacing * unit / (lens.focal * scale);
                let steps = (node.spacing / spacing).log2() / node.lod_step;
                let mut count = match steps {
                    steps if steps < 0.0 => 0,
                    steps => node.lod[(steps as usize).min(LOD_STEPS - 1)],
                };
                if node.is_root {
                    count = count.max(node.lod[LOD_STEPS - 1].min(1));
                }
                if count > 0 {
                    let instance_index = *slot.get_or_insert_with(|| {
                        let [r, g, b] = instance.tint;
                        self.instances.push(GpuInstance {
                            now: rows(&matrix),
                            past: rows(&(placed_before * past[group])),
                            scale,
                            tint: [r, g, b, 255],
                            seed: instance.seed,
                            surfaces: model.first_surface,
                        });
                        self.instances.len() as u32 - 1
                    });
                    self.draws.push(GpuDraw {
                        node: model.first_node + index,
                        instance: instance_index,
                        count,
                        flags: (pack_pad(node.pad) << 16) | (u32::from(node.is_root) * DRAW_ROOT),
                    });
                    self.batches += count.div_ceil(BATCH_DOTS);
                    self.dots += u64::from(count);
                }
                if node.next_spacing > spacing {
                    stack.extend(node.first_child..node.first_child + u32::from(node.child_count));
                }
            }
        }
    }
}
