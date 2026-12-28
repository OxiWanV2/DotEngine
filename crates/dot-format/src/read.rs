use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use bytemuck::Zeroable;
use crc32fast::Hasher;

use crate::codec::{
    Decoder, decode_clips, decode_grid, decode_groups, decode_materials, decode_meta,
    decode_shapes, decode_tree,
};
use crate::error::{FormatError, Result, Tag, check_limit};
use crate::model::validate_dots;
use crate::tree::validate_tree;
use crate::write::{BLOCK_DOTS, ENTRY_BYTES, HEADER_BYTES, MAGIC, VERSION, header_checksum};
use crate::{DOT_BYTES, Dot, Limits, Model};

const MAX_CHUNKS: u32 = 64;

/// Fichier de modèle ouvert. Tout est lu sauf les points, qu'on charge en bloc avec
/// [`ModelFile::read_all`] ou nœud par nœud avec [`ModelFile::read_node`].
#[derive(Debug)]
pub struct ModelFile<R> {
    reader: R,
    skeleton: Model,
    dots_offset: u64,
    dot_count: u32,
    dots_checksum: u32,
    node_checksums: Vec<u32>,
}

struct Entry {
    tag: Tag,
    checksum: u32,
    offset: u64,
    length: u64,
}

impl ModelFile<BufReader<File>> {
    pub fn open(path: impl AsRef<Path>, limits: &Limits) -> Result<Self> {
        Self::new(BufReader::new(File::open(path)?), limits)
    }
}

impl<R: Read + Seek> ModelFile<R> {
    pub fn new(mut reader: R, limits: &Limits) -> Result<Self> {
        let file_length = reader.seek(SeekFrom::End(0))?;
        reader.seek(SeekFrom::Start(0))?;
        let entries = read_entries(&mut reader, file_length)?;

        let mut skeleton = Model { groups: Vec::new(), materials: Vec::new(), ..Model::default() };
        let mut seen: Vec<Tag> = Vec::new();
        let mut skipped = 0u64;
        let mut dots = None;
        let mut node_checksums = Vec::new();

        for entry in entries {
            if seen.contains(&entry.tag) {
                return Err(FormatError::DuplicateChunk(entry.tag));
            }
            seen.push(entry.tag);
            if entry.tag == Tag::DOTS {
                dots = Some(entry);
                continue;
            }
            let Some(max) = max_payload(entry.tag, limits) else {
                if !entry.tag.is_optional() {
                    return Err(FormatError::UnknownChunk(entry.tag));
                }
                skipped = skipped.saturating_add(entry.length);
                check_limit("taille des blocs ignorés", skipped, limits.max_skipped)?;
                continue;
            };
            check_limit("taille d'un bloc", entry.length, max)?;

            let payload = read_payload(&mut reader, &entry)?;
            let mut input = Decoder::new(&payload);
            match entry.tag {
                Tag::META => skeleton.meta = decode_meta(&mut input)?,
                Tag::GROUPS => skeleton.groups = decode_groups(&mut input)?,
                Tag::MATERIALS => skeleton.materials = decode_materials(&mut input)?,
                Tag::SHAPES => skeleton.shapes = decode_shapes(&mut input)?,
                Tag::CLIPS => skeleton.clips = decode_clips(&mut input)?,
                Tag::GRID => skeleton.grid = Some(decode_grid(&mut input)?),
                Tag::TREE => {
                    let (tree, checksums) = decode_tree(&mut input)?;
                    skeleton.tree = Some(tree);
                    node_checksums = checksums;
                }
                _ => return Err(FormatError::UnknownChunk(entry.tag)),
            }
            input.finish()?;
        }

        for required in [Tag::GROUPS, Tag::MATERIALS] {
            if !seen.contains(&required) {
                return Err(FormatError::MissingChunk(required));
            }
        }
        let dots = dots.ok_or(FormatError::MissingChunk(Tag::DOTS))?;
        if !dots.length.is_multiple_of(DOT_BYTES as u64) {
            return Err(FormatError::Corrupt("nombre de points non entier"));
        }
        let dot_count = dots.length / DOT_BYTES as u64;
        check_limit("nombre de points", dot_count, limits.max_dots.into())?;

        skeleton.validate_skeleton(limits)?;
        if let Some(tree) = &skeleton.tree {
            validate_tree(tree, dot_count as usize, skeleton.groups.len(), limits)?;
        }
        Ok(Self {
            reader,
            skeleton,
            dots_offset: dots.offset,
            dot_count: dot_count as u32,
            dots_checksum: dots.checksum,
            node_checksums,
        })
    }

    /// Le modèle sans ses points.
    pub fn skeleton(&self) -> &Model {
        &self.skeleton
    }

    pub fn dot_count(&self) -> u32 {
        self.dot_count
    }

    pub fn read_all(mut self) -> Result<Model> {
        self.reader.seek(SeekFrom::Start(self.dots_offset))?;
        let (dots, checksum) = read_dots(&mut self.reader, self.dot_count as usize)?;
        if checksum != self.dots_checksum {
            return Err(FormatError::Checksum(Tag::DOTS));
        }
        validate_dots(&dots, 0, &self.skeleton)?;
        Ok(Model { dots, ..self.skeleton })
    }

    /// Charge les points d'un seul nœud de la hiérarchie.
    pub fn read_node(&mut self, index: usize) -> Result<Vec<Dot>> {
        let node = self
            .skeleton
            .tree
            .as_ref()
            .and_then(|tree| tree.nodes.get(index))
            .ok_or(FormatError::Corrupt("nœud inexistant"))?;
        let range = node.dots();
        let offset = self.dots_offset + (range.start * DOT_BYTES) as u64;
        self.reader.seek(SeekFrom::Start(offset))?;
        let (dots, checksum) = read_dots(&mut self.reader, range.len())?;
        if checksum != self.node_checksums[index] {
            return Err(FormatError::Checksum(Tag::DOTS));
        }
        validate_dots(&dots, range.start, &self.skeleton)?;
        Ok(dots)
    }
}

fn read_entries<R: Read>(reader: &mut R, file_length: u64) -> Result<Vec<Entry>> {
    let mut header = [0u8; HEADER_BYTES];
    read_exact(reader, &mut header)?;
    if header[0..4] != MAGIC {
        return Err(FormatError::BadMagic);
    }
    let version = u16::from_le_bytes([header[4], header[5]]);
    if version != VERSION {
        return Err(FormatError::UnsupportedVersion(version));
    }
    let count = le_u32(&header[8..12]);
    check_limit("nombre de blocs", count.into(), MAX_CHUNKS.into())?;

    let mut bytes = vec![0u8; count as usize * ENTRY_BYTES];
    read_exact(reader, &mut bytes)?;
    if header_checksum(&header, &bytes) != le_u32(&header[28..32]) {
        return Err(FormatError::Corrupt("en-tête altéré"));
    }
    if header[6..8] != [0; 2] || header[12..16] != [0; 4] || header[24..28] != [0; 4] {
        return Err(FormatError::Corrupt("champ réservé non nul"));
    }

    let declared = le_u64(&header[16..24]);
    if declared > file_length {
        return Err(FormatError::Truncated);
    }
    if declared < file_length {
        return Err(FormatError::Corrupt("données après la fin du fichier"));
    }

    // Les blocs doivent se toucher : aucun octet du fichier n'échappe ainsi au contrôle.
    let mut expected = (HEADER_BYTES + bytes.len()) as u64;
    let mut entries = Vec::with_capacity(count as usize);
    for raw in bytes.as_chunks::<ENTRY_BYTES>().0 {
        let entry = Entry {
            tag: Tag([raw[0], raw[1], raw[2], raw[3]]),
            checksum: le_u32(&raw[4..8]),
            offset: le_u64(&raw[8..16]),
            length: le_u64(&raw[16..24]),
        };
        if !entry.tag.is_well_formed() || entry.offset != expected {
            return Err(FormatError::Corrupt("table des blocs incohérente"));
        }
        expected = expected
            .checked_add(entry.length)
            .filter(|end| *end <= file_length)
            .ok_or(FormatError::Corrupt("bloc qui dépasse du fichier"))?;
        entries.push(entry);
    }
    if expected != file_length {
        return Err(FormatError::Corrupt("table des blocs incomplète"));
    }
    Ok(entries)
}

fn max_payload(tag: Tag, limits: &Limits) -> Option<u64> {
    let text = u64::from(limits.max_text);
    Some(match tag {
        Tag::META => 2 + u64::from(limits.max_meta) * (260 + text),
        Tag::GROUPS => 2 + u64::from(limits.max_groups) * 320,
        Tag::MATERIALS => 2 + 256 * (320 + text),
        Tag::SHAPES => 2 + u64::from(limits.max_shapes) * 4400,
        Tag::CLIPS => 2 + u64::from(limits.max_clips) * 270 + u64::from(limits.max_keys) * 28,
        Tag::GRID => 16,
        Tag::TREE => 8 + u64::from(limits.max_nodes) * 112,
        _ => return None,
    })
}

fn read_payload<R: Read + Seek>(reader: &mut R, entry: &Entry) -> Result<Vec<u8>> {
    reader.seek(SeekFrom::Start(entry.offset))?;
    let mut payload = Vec::new();
    reader.take(entry.length).read_to_end(&mut payload)?;
    if payload.len() as u64 != entry.length {
        return Err(FormatError::Truncated);
    }
    if crc32fast::hash(&payload) != entry.checksum {
        return Err(FormatError::Checksum(entry.tag));
    }
    Ok(payload)
}

fn read_dots<R: Read>(reader: &mut R, count: usize) -> Result<(Vec<Dot>, u32)> {
    let mut hasher = Hasher::new();
    let mut dots: Vec<Dot> = Vec::new();
    while dots.len() < count {
        let start = dots.len();
        dots.resize(start + (count - start).min(BLOCK_DOTS), Dot::zeroed());
        let bytes: &mut [u8] = bytemuck::cast_slice_mut(&mut dots[start..]);
        read_exact(reader, bytes)?;
        hasher.update(bytes);
    }
    if cfg!(target_endian = "big") {
        for dot in &mut dots {
            *dot = dot.swap_bytes();
        }
    }
    Ok((dots, hasher.finalize()))
}

fn read_exact<R: Read>(reader: &mut R, buffer: &mut [u8]) -> Result<()> {
    reader.read_exact(buffer).map_err(|error| match error.kind() {
        io::ErrorKind::UnexpectedEof => FormatError::Truncated,
        _ => FormatError::Io(error),
    })
}

fn le_u32(bytes: &[u8]) -> u32 {
    bytes.iter().rev().fold(0, |value, byte| (value << 8) | u32::from(*byte))
}

fn le_u64(bytes: &[u8]) -> u64 {
    bytes.iter().rev().fold(0, |value, byte| (value << 8) | u64::from(*byte))
}
