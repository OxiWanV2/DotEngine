use std::collections::BTreeMap;

use crate::error::{FormatError, Result};
use crate::model::{
    Channel, Clip, CustomShape, Facing, Grid, Group, Interpolation, Key, Material, Motion,
    SHAPE_RESOLUTION, Track,
};
use crate::tree::{LOD_STEPS, Node, Tree};

const NO_PARENT: u16 = u16::MAX;
const LIT: u8 = 1;
const SOLID: u8 = 2;

#[derive(Default)]
pub(crate) struct Encoder(pub Vec<u8>);

impl Encoder {
    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    fn u16(&mut self, value: u16) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn floats(&mut self, values: &[f32]) {
        for value in values {
            self.0.extend_from_slice(&value.to_le_bytes());
        }
    }

    fn name(&mut self, value: &str) {
        self.u8(value.len() as u8);
        self.0.extend_from_slice(value.as_bytes());
    }

    fn text(&mut self, value: &str) {
        self.u32(value.len() as u32);
        self.0.extend_from_slice(value.as_bytes());
    }
}

pub(crate) struct Decoder<'a>(&'a [u8]);

impl<'a> Decoder<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (head, tail) =
            self.0.split_at_checked(count).ok_or(FormatError::Corrupt("bloc trop court"))?;
        self.0 = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn f32(&mut self) -> Result<f32> {
        self.array().map(f32::from_le_bytes)
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut out = [0.0; N];
        for value in &mut out {
            *value = self.f32()?;
        }
        Ok(out)
    }

    fn string(&mut self, length: usize) -> Result<String> {
        std::str::from_utf8(self.take(length)?)
            .map(str::to_owned)
            .map_err(|_| FormatError::Corrupt("texte qui n'est pas en UTF-8"))
    }

    fn name(&mut self) -> Result<String> {
        let length = self.u8()?;
        self.string(length.into())
    }

    fn text(&mut self) -> Result<String> {
        let length = self.u32()?;
        self.string(length as usize)
    }

    fn flag(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(FormatError::Corrupt("booléen invalide")),
        }
    }

    pub fn finish(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(FormatError::Corrupt("octets en trop à la fin d'un bloc"))
        }
    }
}

pub(crate) fn encode_meta(meta: &BTreeMap<String, String>) -> Vec<u8> {
    let mut out = Encoder::default();
    out.u16(meta.len() as u16);
    for (key, value) in meta {
        out.name(key);
        out.text(value);
    }
    out.0
}

pub(crate) fn decode_meta(input: &mut Decoder) -> Result<BTreeMap<String, String>> {
    let mut meta = BTreeMap::new();
    for _ in 0..input.u16()? {
        if meta.insert(input.name()?, input.text()?).is_some() {
            return Err(FormatError::Corrupt("métadonnée en double"));
        }
    }
    Ok(meta)
}

pub(crate) fn encode_groups(groups: &[Group]) -> Vec<u8> {
    let mut out = Encoder::default();
    out.u16(groups.len() as u16);
    for group in groups {
        out.name(&group.name);
        out.u16(group.parent.unwrap_or(NO_PARENT));
        out.u8(group.visible.into());
        out.floats(&group.pivot);
        out.floats(&group.translation);
        out.floats(&group.rotation);
        out.floats(&[group.scale]);
    }
    out.0
}

pub(crate) fn decode_groups(input: &mut Decoder) -> Result<Vec<Group>> {
    let mut groups = Vec::new();
    for _ in 0..input.u16()? {
        groups.push(Group {
            name: input.name()?,
            parent: Some(input.u16()?).filter(|parent| *parent != NO_PARENT),
            visible: input.flag()?,
            pivot: input.floats()?,
            translation: input.floats()?,
            rotation: input.floats()?,
            scale: input.f32()?,
        });
    }
    Ok(groups)
}

pub(crate) fn encode_materials(materials: &[Material]) -> Vec<u8> {
    let mut out = Encoder::default();
    out.u16(materials.len() as u16);
    for material in materials {
        out.name(&material.name);
        out.floats(&[
            material.roughness,
            material.metallic,
            material.emission,
            material.translucency,
            material.motion_strength,
        ]);
        out.u8(material.facing as u8);
        out.u8(material.motion as u8);
        out.u8(if material.lit { LIT } else { 0 } | if material.solid { SOLID } else { 0 });
        out.text(material.rule.as_deref().unwrap_or_default());
    }
    out.0
}

pub(crate) fn decode_materials(input: &mut Decoder) -> Result<Vec<Material>> {
    let mut materials = Vec::new();
    for _ in 0..input.u16()? {
        let name = input.name()?;
        let [roughness, metallic, emission, translucency, motion_strength] = input.floats()?;
        let facing = match input.u8()? {
            0 => Facing::Surface,
            1 => Facing::Camera,
            2 => Facing::Upright,
            _ => return Err(FormatError::Corrupt("orientation inconnue")),
        };
        let motion = match input.u8()? {
            0 => Motion::Still,
            1 => Motion::Sway,
            2 => Motion::Wave,
            _ => return Err(FormatError::Corrupt("mouvement inconnu")),
        };
        let flags = input.u8()?;
        if flags & !(LIT | SOLID) != 0 {
            return Err(FormatError::Corrupt("option de matière inconnue"));
        }
        materials.push(Material {
            name,
            roughness,
            metallic,
            emission,
            translucency,
            facing,
            motion,
            motion_strength,
            lit: flags & LIT != 0,
            solid: flags & SOLID != 0,
            rule: Some(input.text()?).filter(|rule| !rule.is_empty()),
        });
    }
    Ok(materials)
}

pub(crate) fn encode_shapes(shapes: &[CustomShape]) -> Vec<u8> {
    let mut out = Encoder::default();
    out.u16(shapes.len() as u16);
    for shape in shapes {
        out.name(&shape.name);
        out.0.extend_from_slice(&shape.field);
    }
    out.0
}

pub(crate) fn decode_shapes(input: &mut Decoder) -> Result<Vec<CustomShape>> {
    let mut shapes = Vec::new();
    for _ in 0..input.u16()? {
        let name = input.name()?;
        let field = input.take(SHAPE_RESOLUTION * SHAPE_RESOLUTION)?.to_vec();
        shapes.push(CustomShape { name, field });
    }
    Ok(shapes)
}

pub(crate) fn encode_clips(clips: &[Clip]) -> Vec<u8> {
    let mut out = Encoder::default();
    out.u16(clips.len() as u16);
    for clip in clips {
        out.name(&clip.name);
        out.floats(&[clip.duration]);
        out.u8(clip.looping.into());
        out.u16(clip.tracks.len() as u16);
        for track in &clip.tracks {
            out.u16(track.group);
            out.u8(track.channel as u8);
            out.u8(track.interpolation as u8);
            out.u32(track.keys.len() as u32);
            for key in &track.keys {
                out.floats(&[key.time]);
                out.floats(&key.value);
            }
        }
    }
    out.0
}

pub(crate) fn decode_clips(input: &mut Decoder) -> Result<Vec<Clip>> {
    let mut clips = Vec::new();
    for _ in 0..input.u16()? {
        let mut clip = Clip {
            name: input.name()?,
            duration: input.f32()?,
            looping: input.flag()?,
            tracks: Vec::new(),
        };
        for _ in 0..input.u16()? {
            clip.tracks.push(decode_track(input)?);
        }
        clips.push(clip);
    }
    Ok(clips)
}

fn decode_track(input: &mut Decoder) -> Result<Track> {
    let group = input.u16()?;
    let channel = match input.u8()? {
        0 => Channel::Translation,
        1 => Channel::Rotation,
        2 => Channel::Scale,
        _ => return Err(FormatError::Corrupt("canal d'animation inconnu")),
    };
    let interpolation = match input.u8()? {
        0 => Interpolation::Step,
        1 => Interpolation::Linear,
        2 => Interpolation::Smooth,
        _ => return Err(FormatError::Corrupt("interpolation inconnue")),
    };
    let mut keys = Vec::new();
    for _ in 0..input.u32()? {
        keys.push(Key { time: input.f32()?, value: input.floats()? });
    }
    Ok(Track { group, channel, interpolation, keys })
}

pub(crate) fn encode_grid(grid: &Grid) -> Vec<u8> {
    let mut out = Encoder::default();
    out.floats(&grid.origin);
    out.floats(&[grid.cell]);
    out.0
}

pub(crate) fn decode_grid(input: &mut Decoder) -> Result<Grid> {
    Ok(Grid { origin: input.floats()?, cell: input.f32()? })
}

pub(crate) fn encode_tree(tree: &Tree, checksums: &[u32]) -> Vec<u8> {
    let mut out = Encoder::default();
    out.u32(tree.roots);
    out.u32(tree.nodes.len() as u32);
    for (node, checksum) in tree.nodes.iter().zip(checksums) {
        out.floats(&node.min);
        out.floats(&[node.size]);
        out.u32(node.first);
        out.u32(node.count);
        out.u32(node.first_child);
        out.u8(node.child_count);
        out.u8(node.level);
        out.u16(node.group);
        out.floats(&[node.spacing, node.lod_step, node.finest]);
        for count in node.lod {
            out.u32(count);
        }
        out.u32(*checksum);
    }
    out.0
}

pub(crate) fn decode_tree(input: &mut Decoder) -> Result<(Tree, Vec<u32>)> {
    let mut tree = Tree { roots: input.u32()?, nodes: Vec::new() };
    let mut checksums = Vec::new();
    for _ in 0..input.u32()? {
        let min = input.floats()?;
        let size = input.f32()?;
        let first = input.u32()?;
        let count = input.u32()?;
        let first_child = input.u32()?;
        let child_count = input.u8()?;
        let level = input.u8()?;
        let group = input.u16()?;
        let [spacing, lod_step, finest] = input.floats()?;
        let mut lod = [0; LOD_STEPS];
        for value in &mut lod {
            *value = input.u32()?;
        }
        checksums.push(input.u32()?);
        tree.nodes.push(Node {
            min,
            size,
            first,
            count,
            first_child,
            child_count,
            level,
            group,
            spacing,
            lod_step,
            finest,
            lod,
        });
    }
    Ok((tree, checksums))
}
