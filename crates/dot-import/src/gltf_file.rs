use std::borrow::Cow;
use std::collections::HashSet;

use dot_format::{Channel, Clip, Group, Interpolation, Key, Track};
use glam::{Mat2, Mat4, Quat, Vec2, Vec3, Vec4};
use rayon::prelude::*;

use crate::error::{ImportError, Result, check_limit, invalid};
use crate::files::Folder;
use crate::gltf_schema::{self as schema, Accessor, AlphaMode, Component, Document, Node, Shape};
use crate::surface::{Binding, Corner, Face, Map, NONE, Scene, Skin};
use crate::texture::{Texture, Wrap};
use crate::{Options, tidy_name};

const MAX_VALUES: u64 = 200_000_000;
const MAX_FACES: u64 = 50_000_000;
const MAX_DEPTH: u32 = 128;
/// Au-delà, seuls les nœuds animés deviennent des groupes : chacun a un coût à l'affichage.
const MAX_PARTS: usize = 256;
/// Clés ajoutées entre deux clés d'une courbe cubique.
const CURVE_STEPS: usize = 6;
const TRIANGLES: u32 = 4;
const TRIANGLE_STRIP: u32 = 5;
const TRIANGLE_FAN: u32 = 6;
/// Extensions qu'un fichier peut exiger sans être refusé, en plus de celles des matières.
const EXTENSIONS: [&str; 4] = [
    "KHR_texture_transform",
    "KHR_mesh_quantization",
    "KHR_lights_punctual",
    "KHR_animation_pointer",
];

struct Reader<'a> {
    file: &'a Document,
    buffers: Vec<Cow<'a, [u8]>>,
    warnings: &'a mut Vec<String>,
    scene: Scene,
    /// Matière par défaut, créée seulement si une surface n'en a pas.
    plain: Option<u32>,
    /// Place au repos de chaque nœud de la scène, et groupe auquel ses points appartiennent.
    nodes: Vec<Option<Posed>>,
}

#[derive(Clone, Copy)]
struct Posed {
    world: Mat4,
    parent: Mat4,
    group: u16,
}

pub(crate) fn read(
    bytes: &[u8],
    folder: &Folder,
    options: &Options,
    warnings: &mut Vec<String>,
) -> Result<Scene> {
    let (json, mut data) = schema::split(bytes)?;
    let file: Document = serde_json::from_slice(json)?;
    if !file.asset.version.starts_with("2.") {
        return Err(invalid("seule la version 2 du format glTF est lue"));
    }
    let unknown = file
        .extensions_required
        .iter()
        .find(|name| !name.starts_with("KHR_materials_") && !EXTENSIONS.contains(&name.as_str()));
    if let Some(name) = unknown {
        return Err(ImportError::Extension(name.clone()));
    }
    let buffers = file.buffers.iter().map(|buffer| match &buffer.uri {
        Some(uri) => folder.read_uri(uri).map(Cow::Owned),
        None => data.take().map(Cow::Borrowed).ok_or_else(|| invalid("données absentes")),
    });
    let buffers = buffers.collect::<Result<Vec<_>>>()?;
    let scene = Scene { groups: vec![Group::new("racine")], ..Default::default() };
    let nodes = vec![None; file.nodes.len()];
    let mut reader = Reader { file: &file, buffers, warnings, scene, plain: None, nodes };
    reader.textures(folder);
    reader.materials();
    reader.place(options)?;
    reader.meshes()?;
    reader.clips()?;
    reader.warnings.dedup();
    Ok(reader.scene)
}

fn at<T>(list: &[T], index: usize) -> Result<&T> {
    list.get(index).ok_or_else(|| invalid("le fichier cite un élément inexistant"))
}

fn local(node: &Node) -> Mat4 {
    match &node.matrix {
        Some(matrix) => Mat4::from_cols_array(matrix),
        None => {
            let (scale, turn, shift) = rest(node);
            Mat4::from_scale_rotation_translation(scale, turn, shift)
        }
    }
}

/// Place au repos d'un nœud par rapport à son parent.
fn rest(node: &Node) -> (Vec3, Quat, Vec3) {
    if let Some(matrix) = &node.matrix {
        return Mat4::from_cols_array(matrix).to_scale_rotation_translation();
    }
    let turn = Quat::from_array(node.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]));
    let turn = if turn.length_squared() > 1.0e-12 { turn.normalize() } else { Quat::IDENTITY };
    (node.scale.map_or(Vec3::ONE, Vec3::from), turn, node.translation.unwrap_or_default().into())
}

impl Reader<'_> {
    fn bytes_of(&self, view: usize, offset: usize) -> Result<&[u8]> {
        let truncated = || invalid("données hors du fichier");
        let view = at(&self.file.buffer_views, view)?;
        let buffer = at(&self.buffers, view.buffer)?;
        let content = buffer.get(view.byte_offset..).and_then(|rest| rest.get(..view.byte_length));
        content.and_then(|content| content.get(offset..)).ok_or_else(truncated)
    }

    /// Valeurs d'un accesseur mises bout à bout, `width` par élément.
    fn values(&self, accessor: usize, width: usize) -> Result<Vec<f32>> {
        let accessor: &Accessor = at(&self.file.accessors, accessor)?;
        if accessor.shape.width() != width {
            return Err(invalid("attribut de dimension inattendue"));
        }
        let (count, kind) = (accessor.count, accessor.component()?);
        check_limit("nombre de valeurs", (count as u64).saturating_mul(width as u64), MAX_VALUES)?;
        let mut values = match accessor.buffer_view {
            Some(view) => {
                let bytes = self.bytes_of(view, accessor.byte_offset)?;
                let stride = at(&self.file.buffer_views, view)?.byte_stride;
                read_values(bytes, stride.unwrap_or(kind.size() * width), count, width, kind)?
            }
            None => vec![0.0; count * width],
        };
        if let Some(sparse) = &accessor.sparse {
            check_limit("nombre de valeurs", sparse.count as u64, count as u64)?;
            let index = Component::of(sparse.indices.component_type)?;
            let places = self.bytes_of(sparse.indices.buffer_view, sparse.indices.byte_offset)?;
            let places = read_indices(places, sparse.count, index)?;
            let news = self.bytes_of(sparse.values.buffer_view, sparse.values.byte_offset)?;
            let news = read_values(news, kind.size() * width, sparse.count, width, kind)?;
            for (place, new) in places.iter().zip(news.chunks_exact(width)) {
                let at = *place as usize * width;
                values
                    .get_mut(at..at + width)
                    .ok_or_else(|| invalid("indice inexistant"))?
                    .copy_from_slice(new);
            }
        }
        if accessor.normalized && kind != Component::F32 {
            values.iter_mut().for_each(|value| *value = (*value / kind.white()).max(-1.0));
        }
        Ok(values)
    }

    fn indices(&self, accessor: usize) -> Result<Vec<u32>> {
        let accessor = at(&self.file.accessors, accessor)?;
        check_limit("nombre d'indices", accessor.count as u64, MAX_FACES * 3)?;
        let view = accessor.buffer_view.ok_or_else(|| invalid("indices absents"))?;
        let bytes = self.bytes_of(view, accessor.byte_offset)?;
        read_indices(bytes, accessor.count, accessor.component()?)
    }

    fn textures(&mut self, folder: &Folder) {
        let decoded = self.file.images.par_iter().map(|image| {
            let bytes = match (&image.uri, image.buffer_view) {
                (Some(uri), _) => Cow::Owned(folder.read_uri(uri)?),
                (None, Some(view)) => Cow::Borrowed(self.bytes_of(view, 0)?),
                (None, None) => return Err(invalid("contenu absent")),
            };
            Texture::decode(&bytes)
        });
        for (index, texture) in decoded.collect::<Vec<_>>().into_iter().enumerate() {
            let texture = texture.unwrap_or_else(|error| {
                self.warnings.push(format!("image {} : {error}", index + 1));
                Texture::white()
            });
            self.scene.textures.push(texture);
        }
    }

    /// Une texture mal décrite est ignorée : la surface garde sa couleur unie.
    fn map(&self, info: &schema::TextureInfo) -> Option<Map> {
        let texture = self.file.textures.get(info.index)?;
        let mut map = Map::new(texture.source.filter(|image| *image < self.file.images.len())?);
        let sampler = texture.sampler.and_then(|index| self.file.samplers.get(index));
        let wrap = |mode: Option<u32>| match mode {
            Some(33_071) => Wrap::Clamp,
            Some(33_648) => Wrap::Mirror,
            _ => Wrap::Repeat,
        };
        map.wrap = sampler.map_or(map.wrap, |s| [wrap(s.wrap_s), wrap(s.wrap_t)]);
        if let Some(change) = &info.extensions.transform {
            let (sin, cos) = change.rotation.sin_cos();
            let scale = change.scale.map_or(Vec2::ONE, Vec2::from);
            map.turn =
                Mat2::from_cols(Vec2::new(cos, -sin) * scale.x, Vec2::new(sin, cos) * scale.y);
            map.shift = change.offset.into();
        }
        Some(map)
    }

    fn materials(&mut self) {
        for (index, material) in self.file.materials.iter().enumerate() {
            let light = &material.pbr_metallic_roughness;
            let map = |info: &Option<schema::TextureInfo>| self.map(info.as_ref()?);
            let name = tidy_name(material.name.as_deref(), || format!("matière {}", index + 1));
            let mut skin = Skin::new(&name);
            let color = light.base_color_factor;
            skin.color_map = map(&light.base_color_texture);
            skin.light_map = map(&light.metallic_roughness_texture);
            skin.material.roughness = light.roughness_factor.unwrap_or(1.0).clamp(0.0, 1.0);
            skin.material.metallic = light.metallic_factor.unwrap_or(1.0).clamp(0.0, 1.0);
            skin.color = color.map_or(Vec4::ONE, Vec4::from).max(Vec4::ZERO);
            if let Some(old) = &material.extensions.glossiness {
                skin.color_map = map(&old.diffuse_texture);
                skin.light_map = None;
                skin.material.roughness =
                    (1.0 - old.glossiness_factor.unwrap_or(1.0)).clamp(0.0, 1.0);
                skin.material.metallic = 0.0;
                skin.color = old.diffuse_factor.map_or(Vec4::ONE, Vec4::from).max(Vec4::ZERO);
            }
            let strength = material.extensions.strength.as_ref();
            let strength = strength.and_then(|s| s.emissive_strength).unwrap_or(1.0);
            skin.glow = Vec3::from(material.emissive_factor).max(Vec3::ZERO)
                * strength.clamp(0.0, 10_000.0);
            skin.glow_map = map(&material.emissive_texture);
            skin.relief_map = material.normal_texture.as_ref().and_then(|info| {
                Some((self.map(&info.texture)?, info.scale.unwrap_or(1.0).clamp(0.0, 4.0)))
            });
            skin.cutoff = match material.alpha_mode {
                AlphaMode::Opaque => Some(f32::NEG_INFINITY),
                AlphaMode::Mask => Some(material.alpha_cutoff.unwrap_or(0.5)),
                AlphaMode::Blend => None,
            };
            skin.material.lit = material.extensions.unlit.is_none();
            skin.material.solid = !material.double_sided;
            self.scene.skins.push(skin);
        }
    }

    /// Place chaque nœud et choisit ceux qui deviennent des groupes : les pièces et ce qui bouge.
    fn place(&mut self, options: &Options) -> Result<()> {
        let file = self.file;
        let targets = file.animations.iter().flat_map(|animation| &animation.channels);
        let moving = targets.filter(|channel| channel.target.path != "weights");
        let mut kept: HashSet<usize> = moving.filter_map(|channel| channel.target.node).collect();
        kept.extend(file.skins.iter().flat_map(|skin| &skin.joints));
        let parts = file.nodes.iter().enumerate();
        let parts = parts.filter(|(_, node)| node.mesh.is_some() && node.skin.is_none());
        let parts: Vec<usize> = parts.map(|(index, _)| index).collect();
        if parts.len() <= MAX_PARTS {
            kept.extend(parts);
        }

        let root = Mat4::from(options.placement());
        let roots = match file.scenes.get(file.scene.unwrap_or(0)) {
            Some(scene) => scene.nodes.clone(),
            None => {
                let children: HashSet<usize> =
                    file.nodes.iter().flat_map(|node| node.children.iter().copied()).collect();
                (0..file.nodes.len()).filter(|index| !children.contains(index)).collect()
            }
        };
        let mut stack: Vec<(usize, Mat4, u16, u32)> =
            roots.into_iter().rev().map(|node| (node, root, 0, 0)).collect();
        while let Some((index, parent, above, depth)) = stack.pop() {
            let node = at(&file.nodes, index)?;
            check_limit("profondeur de la scène", depth.into(), MAX_DEPTH.into())?;
            let world = parent * local(node);
            if !world.is_finite() {
                return Err(invalid("nœud mal placé"));
            }
            let mut group = above;
            if kept.contains(&index) {
                group = u16::try_from(self.scene.groups.len())
                    .map_err(|_| invalid("trop de nœuds animés"))?;
                let name = tidy_name(node.name.as_deref(), || format!("nœud {}", index + 1));
                self.scene.groups.push(Group {
                    parent: Some(above),
                    pivot: world.w_axis.truncate().into(),
                    ..Group::new(name)
                });
            }
            // Un nœud n'a qu'un parent : un fichier qui boucle est refusé ici.
            if self.nodes[index].replace(Posed { world, parent, group }).is_some() {
                return Err(invalid("un nœud est cité deux fois"));
            }
            let children = node.children.iter().rev();
            stack.extend(children.map(|child| (*child, world, group, depth + 1)));
        }
        check_limit(
            "nombre de groupes",
            self.scene.groups.len() as u64,
            options.limits.max_groups.into(),
        )
    }

    fn meshes(&mut self) -> Result<()> {
        let mut skipped = 0;
        for (index, node) in self.file.nodes.iter().enumerate() {
            let (Some(mesh), Some(posed)) = (node.mesh, self.nodes[index]) else {
                continue;
            };
            let bones = node.skin.map(|skin| self.bones(skin)).transpose()?;
            for primitive in &at(&self.file.meshes, mesh)?.primitives {
                if primitive.mode.unwrap_or(TRIANGLES) < TRIANGLES {
                    skipped += 1;
                    continue;
                }
                self.primitive(primitive, &posed, bones.as_deref())?;
            }
        }
        if skipped > 0 {
            self.warnings.push(format!("{skipped} tracés de points ou de lignes ignorés"));
        }
        Ok(())
    }

    /// Matrice au repos et groupe de chaque os.
    fn bones(&self, skin: usize) -> Result<Vec<(Mat4, u16)>> {
        let skin = at(&self.file.skins, skin)?;
        let inverse = match skin.inverse_bind_matrices {
            Some(accessor) => {
                let values = self.values(accessor, 16)?;
                values.as_chunks().0.iter().map(Mat4::from_cols_array).collect()
            }
            None => vec![Mat4::IDENTITY; skin.joints.len()],
        };
        if inverse.len() < skin.joints.len() {
            return Err(invalid("matrices d'os manquantes"));
        }
        let joints = skin.joints.iter().zip(inverse).map(|(joint, inverse)| {
            let posed = self.nodes.get(*joint).copied().flatten();
            let posed = posed.ok_or_else(|| invalid("os hors de la scène"))?;
            Ok((posed.world * inverse, posed.group))
        });
        joints.collect()
    }

    fn primitive(
        &mut self,
        primitive: &schema::Primitive,
        posed: &Posed,
        bones: Option<&[(Mat4, u16)]>,
    ) -> Result<()> {
        let positions = primitive.attributes.get("POSITION");
        let positions = *positions.ok_or_else(|| invalid("maillage sans position"))?;
        let positions = self.values(positions, 3)?;
        let count = positions.len() / 3;
        let read = |name: &str, width: usize| -> Result<Option<Vec<f32>>> {
            let Some(accessor) = primitive.attributes.get(name) else {
                return Ok(None);
            };
            let values = self.values(*accessor, width)?;
            if values.len() != count * width {
                return Err(invalid("attributs de longueurs différentes"));
            }
            Ok(Some(values))
        };
        let normals = read("NORMAL", 3)?;
        let material = primitive.material.map(|index| at(&self.file.materials, index));
        // Une seule série de coordonnées est gardée, celle de la couleur.
        let set = material.transpose()?.and_then(|material| {
            let old = material.extensions.glossiness.as_ref();
            let old = old.and_then(|old| old.diffuse_texture.as_ref());
            old.or(material.pbr_metallic_roughness.base_color_texture.as_ref())
        });
        let uvs = read(&format!("TEXCOORD_{}", set.map_or(0, schema::TextureInfo::set)), 2)?;
        let color_width = match primitive.attributes.get("COLOR_0") {
            Some(accessor) if at(&self.file.accessors, *accessor)?.shape == Shape::Vec3 => 3,
            _ => 4,
        };
        let colors = read("COLOR_0", color_width)?;
        let bindings = match bones {
            Some(bones) => {
                let pull = read("WEIGHTS_0", 4)?;
                let names = read("JOINTS_0", 4)?;
                pull.zip(names).map(|(pull, names)| bind(bones, &pull, &names)).transpose()?
            }
            None => None,
        };
        let indices = match primitive.indices {
            Some(accessor) => self.indices(accessor)?,
            None => (0..count as u32).collect(),
        };

        let scene = &mut self.scene;
        let first = scene.positions.len();
        let turn = posed.world.inverse().transpose();
        for index in 0..count {
            let bones = bindings.as_ref().map(|bindings: &Vec<Attached>| &bindings[index]);
            let place = bones.map_or(posed.world, |attached| attached.matrix);
            let turn = bones.map_or(turn, |attached| attached.matrix.inverse().transpose());
            let position = place.transform_point3(Vec3::from_slice(&positions[index * 3..]));
            if !position.is_finite() {
                return Err(invalid("position illisible"));
            }
            scene.positions.push(position);
            if let Some(normals) = &normals {
                let normal = turn.transform_vector3(Vec3::from_slice(&normals[index * 3..]));
                scene.normals.push(if normal.is_finite() { normal } else { Vec3::ZERO });
            }
            if let Some(uvs) = &uvs {
                scene.uvs.push(Vec2::from_slice(&uvs[index * 2..]));
            }
        }
        // Les listes facultatives ne commencent qu'au premier maillage qui s'en sert.
        if let Some(colors) = colors {
            scene.colors.resize(first, Vec4::ONE);
            scene.colors.extend(colors.chunks_exact(color_width).map(|color| {
                Vec3::from_slice(color).extend(color.get(3).copied().unwrap_or(1.0)).max(Vec4::ZERO)
            }));
        } else if !scene.colors.is_empty() {
            scene.colors.resize(scene.positions.len(), Vec4::ONE);
        }
        if let Some(bindings) = bindings {
            scene.bindings.resize(first, Binding::default());
            scene.bindings.extend(bindings.iter().map(|attached| attached.binding));
        } else if !scene.bindings.is_empty() {
            scene.bindings.resize(scene.positions.len(), Binding::default());
        }

        let normal = normals.is_some().then(|| scene.normals.len() - count);
        let uv = uvs.is_some().then(|| scene.uvs.len() - count);
        let material = match primitive.material {
            Some(index) => index as u32,
            None => *self.plain.get_or_insert_with(|| {
                scene.skins.push(Skin::new("défaut"));
                scene.skins.len() as u32 - 1
            }),
        };
        let shifted =
            |from: Option<usize>, index: u32| from.map_or(NONE, |from| from as u32 + index);
        let corner = |index: u32| Corner {
            position: first as u32 + index,
            normal: shifted(normal, index),
            uv: shifted(uv, index),
        };
        if indices.iter().any(|index| *index as usize >= count) {
            return Err(invalid("une face cite un sommet inexistant"));
        }
        let mut add = |a: u32, b: u32, c: u32| {
            let corners = [a, b, c].map(corner);
            scene.faces.push(Face { corners, material, group: posed.group });
        };
        match primitive.mode {
            Some(TRIANGLE_STRIP) => {
                for (turn, face) in indices.windows(3).enumerate() {
                    let (a, b) =
                        if turn % 2 == 0 { (face[0], face[1]) } else { (face[1], face[0]) };
                    add(a, b, face[2]);
                }
            }
            Some(TRIANGLE_FAN) => {
                let rest = indices.get(1..).unwrap_or_default();
                rest.windows(2).for_each(|pair| add(indices[0], pair[0], pair[1]));
            }
            _ => indices.as_chunks().0.iter().for_each(|[a, b, c]| add(*a, *b, *c)),
        }
        check_limit("nombre de faces", self.scene.faces.len() as u64, MAX_FACES)
    }

    fn clips(&mut self) -> Result<()> {
        for (index, animation) in self.file.animations.iter().enumerate() {
            let mut tracks: Vec<Track> = Vec::new();
            for channel in &animation.channels {
                let target = channel.target.node;
                let Some(target) = target.filter(|node| self.nodes.get(*node).is_some()) else {
                    continue;
                };
                let (Some(posed), node) = (self.nodes[target], &self.file.nodes[target]) else {
                    continue;
                };
                let movement = match channel.target.path.as_str() {
                    "translation" => Channel::Translation,
                    "rotation" => Channel::Rotation,
                    "scale" => Channel::Scale,
                    _ => {
                        self.warnings.push("déformations de surface ignorées".into());
                        continue;
                    }
                };
                let motion = Movement { posed, rest: rest(node), channel: movement };
                let curve = at(&animation.samplers, channel.sampler)?;
                let times = self.values(curve.input, 1)?;
                let values = self.values(curve.output, motion.width())?;
                tracks.extend(motion.track(&times, &values, curve.interpolation));
            }
            let ends = tracks.iter().filter_map(|track| track.keys.last()).map(|key| key.time);
            let duration = ends.fold(0.0, f32::max);
            if duration > 0.0 {
                let name =
                    tidy_name(animation.name.as_deref(), || format!("animation {}", index + 1));
                self.scene.clips.push(Clip { name, duration, looping: true, tracks });
            }
        }
        Ok(())
    }
}

fn read_indices(bytes: &[u8], count: usize, kind: Component) -> Result<Vec<u32>> {
    let bytes = count.checked_mul(kind.size()).and_then(|size| bytes.get(..size));
    let bytes = bytes.ok_or_else(|| invalid("indices hors du fichier"))?;
    Ok(match kind {
        Component::U8 => bytes.iter().map(|value| u32::from(*value)).collect(),
        Component::U16 => {
            bytes.as_chunks().0.iter().map(|v| u16::from_le_bytes(*v).into()).collect()
        }
        Component::U32 => bytes.as_chunks().0.iter().map(|v| u32::from_le_bytes(*v)).collect(),
        _ => return Err(invalid("indices qui ne sont pas des entiers positifs")),
    })
}

fn read_values(
    bytes: &[u8],
    stride: usize,
    count: usize,
    width: usize,
    kind: Component,
) -> Result<Vec<f32>> {
    let size = kind.size() * width;
    let needed = count.saturating_sub(1).checked_mul(stride).and_then(|end| end.checked_add(size));
    if stride < size || count > 0 && needed.is_none_or(|needed| needed > bytes.len()) {
        return Err(invalid("valeurs hors du fichier"));
    }
    let mut values = Vec::with_capacity(count * width);
    for element in 0..count {
        let element = &bytes[element * stride..][..size];
        values.extend(element.chunks_exact(kind.size()).map(|value| match (kind, value) {
            (Component::I8, [a]) => f32::from(*a as i8),
            (Component::U8, [a]) => f32::from(*a),
            (Component::I16, [a, b]) => f32::from(i16::from_le_bytes([*a, *b])),
            (Component::U16, [a, b]) => f32::from(u16::from_le_bytes([*a, *b])),
            (Component::U32, [a, b, c, d]) => u32::from_le_bytes([*a, *b, *c, *d]) as f32,
            (Component::F32, [a, b, c, d]) => f32::from_le_bytes([*a, *b, *c, *d]),
            _ => 0.0,
        }));
    }
    Ok(values)
}

/// Sommet attaché à des os : sa place au repos et le poids de chacun.
struct Attached {
    matrix: Mat4,
    binding: Binding,
}

fn bind(bones: &[(Mat4, u16)], pull: &[f32], names: &[f32]) -> Result<Vec<Attached>> {
    let vertices = pull.as_chunks::<4>().0.iter().zip(names.as_chunks::<4>().0);
    vertices
        .map(|(pull, names)| {
            let total: f32 = pull.iter().sum();
            let mut attached = Attached { matrix: Mat4::ZERO, binding: Binding::default() };
            for ((slot, pull), name) in attached.binding.iter_mut().zip(pull).zip(names) {
                if *pull <= 0.0 {
                    continue;
                }
                let bone = bones.get(*name as usize).ok_or_else(|| invalid("os inexistant"))?;
                attached.matrix += bone.0 * (pull / total);
                *slot = (bone.1, pull / total);
            }
            if attached.matrix == Mat4::ZERO {
                return Err(invalid("sommet sans os"));
            }
            Ok(attached)
        })
        .collect()
}

/// Mouvement d'un nœud, exprimé autour de sa place au repos dans le modèle.
struct Movement {
    posed: Posed,
    rest: (Vec3, Quat, Vec3),
    channel: Channel,
}

impl Movement {
    /// Nombre de valeurs par clé dans le fichier.
    fn width(&self) -> usize {
        if self.channel == Channel::Rotation { 4 } else { 3 }
    }

    fn convert(&self, value: &[f32]) -> [f32; 4] {
        let (_, turn, _) = self.posed.parent.to_scale_rotation_translation();
        let (scale, rest_turn, shift) = self.rest;
        match self.channel {
            Channel::Translation => {
                let moved = Vec3::from_slice(value) - shift;
                self.posed.parent.transform_vector3(moved).extend(0.0).into()
            }
            Channel::Rotation => {
                let own = Quat::from_slice(value).normalize();
                (turn * own * rest_turn.inverse() * turn.inverse()).normalize().to_array()
            }
            Channel::Scale => {
                let mean = |v: Vec3| v.abs().element_product().cbrt();
                let rest = mean(scale).max(1.0e-6);
                let factor = (mean(Vec3::from_slice(value)) / rest).clamp(1.0e-6, 1.0e6);
                [factor, 0.0, 0.0, 0.0]
            }
        }
    }

    fn track(
        &self,
        times: &[f32],
        values: &[f32],
        interpolation: schema::Interpolation,
    ) -> Option<Track> {
        let width = self.width();
        let cubic = interpolation == schema::Interpolation::CubicSpline;
        let per_key = if cubic { width * 3 } else { width };
        let count = times.len().min(values.len() / per_key);
        let mut keys: Vec<Key> = Vec::with_capacity(count);
        let mut push = |time: f32, value: &[f32]| {
            let value = self.convert(value);
            let is_next = keys.last().is_none_or(|last| time > last.time);
            if is_next && time >= 0.0 && value.iter().all(|v| v.is_finite()) {
                keys.push(Key { time, value });
            }
        };
        for index in 0..count {
            let value = &values[index * per_key..][..per_key];
            if !cubic {
                push(times[index], value);
                continue;
            }
            push(times[index], &value[width..width * 2]);
            let Some(next) = values.get((index + 1) * per_key..(index + 2) * per_key) else {
                continue;
            };
            let Some(span) = times.get(index + 1).map(|end| end - times[index]) else {
                continue;
            };
            for step in 1..CURVE_STEPS {
                let t = step as f32 / CURVE_STEPS as f32;
                let (t2, t3) = (t * t, t * t * t);
                let point: Vec<f32> = (0..width)
                    .map(|i| {
                        let (start, end) = (value[width + i], next[width + i]);
                        let (leave, arrive) = (value[width * 2 + i] * span, next[i] * span);
                        (2.0 * t3 - 3.0 * t2 + 1.0) * start
                            + (t3 - 2.0 * t2 + t) * leave
                            + (3.0 * t2 - 2.0 * t3) * end
                            + (t3 - t2) * arrive
                    })
                    .collect();
                push(times[index] + span * t, &point);
            }
        }
        (!keys.is_empty()).then_some(Track {
            group: self.posed.group,
            channel: self.channel,
            interpolation: match interpolation {
                schema::Interpolation::Step => Interpolation::Step,
                _ => Interpolation::Linear,
            },
            keys,
        })
    }
}
