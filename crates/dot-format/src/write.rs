use std::io::Write;

use crc32fast::Hasher;

use crate::codec::{
    encode_clips, encode_grid, encode_groups, encode_materials, encode_meta, encode_shapes,
    encode_tree,
};
use crate::error::{Result, Tag, check_limit};
use crate::{DOT_BYTES, Dot, Limits, Model};

pub(crate) const MAGIC: [u8; 4] = *b"DOTM";
pub(crate) const VERSION: u16 = 1;
pub(crate) const HEADER_BYTES: usize = 32;
pub(crate) const ENTRY_BYTES: usize = 24;
pub(crate) const BLOCK_DOTS: usize = 16 * 1024;

pub(crate) fn write_model<W: Write>(model: &Model, mut out: W) -> Result<()> {
    model.validate(&Limits::FORMAT)?;
    check_limit("nombre de points", model.dots.len() as u64, u32::MAX.into())?;

    let mut chunks = Vec::new();
    if !model.meta.is_empty() {
        chunks.push((Tag::META, encode_meta(&model.meta)));
    }
    chunks.push((Tag::GROUPS, encode_groups(&model.groups)));
    chunks.push((Tag::MATERIALS, encode_materials(&model.materials)));
    if !model.shapes.is_empty() {
        chunks.push((Tag::SHAPES, encode_shapes(&model.shapes)));
    }
    if !model.clips.is_empty() {
        chunks.push((Tag::CLIPS, encode_clips(&model.clips)));
    }
    if let Some(grid) = &model.grid {
        chunks.push((Tag::GRID, encode_grid(grid)));
    }
    if let Some(tree) = &model.tree {
        let checksums: Vec<u32> =
            tree.nodes.iter().map(|node| checksum(&model.dots[node.dots()])).collect();
        chunks.push((Tag::TREE, encode_tree(tree, &checksums)));
    }

    let mut entries = Vec::with_capacity((chunks.len() + 1) * ENTRY_BYTES);
    let mut offset = (HEADER_BYTES + (chunks.len() + 1) * ENTRY_BYTES) as u64;
    let mut push_entry = |tag: Tag, crc: u32, length: u64| {
        entries.extend_from_slice(&tag.0);
        entries.extend_from_slice(&crc.to_le_bytes());
        entries.extend_from_slice(&offset.to_le_bytes());
        entries.extend_from_slice(&length.to_le_bytes());
        offset += length;
    };
    for (tag, payload) in &chunks {
        push_entry(*tag, crc32fast::hash(payload), payload.len() as u64);
    }
    push_entry(Tag::DOTS, checksum(&model.dots), (model.dots.len() * DOT_BYTES) as u64);

    let mut header = [0u8; HEADER_BYTES];
    header[0..4].copy_from_slice(&MAGIC);
    header[4..6].copy_from_slice(&VERSION.to_le_bytes());
    header[8..12].copy_from_slice(&(chunks.len() as u32 + 1).to_le_bytes());
    header[16..24].copy_from_slice(&offset.to_le_bytes());
    let crc = header_checksum(&header, &entries);
    header[28..32].copy_from_slice(&crc.to_le_bytes());

    out.write_all(&header)?;
    out.write_all(&entries)?;
    for (_, payload) in &chunks {
        out.write_all(payload)?;
    }
    for_each_block(&model.dots, |bytes| out.write_all(bytes))?;
    out.flush()?;
    Ok(())
}

pub(crate) fn header_checksum(header: &[u8; HEADER_BYTES], entries: &[u8]) -> u32 {
    let mut hasher = Hasher::new();
    hasher.update(&header[..28]);
    hasher.update(entries);
    hasher.finalize()
}

fn checksum(dots: &[Dot]) -> u32 {
    let mut hasher = Hasher::new();
    let _: std::result::Result<(), std::convert::Infallible> = for_each_block(dots, |bytes| {
        hasher.update(bytes);
        Ok(())
    });
    hasher.finalize()
}

fn for_each_block<E>(
    dots: &[Dot],
    mut visit: impl FnMut(&[u8]) -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    for block in dots.chunks(BLOCK_DOTS) {
        if cfg!(target_endian = "little") {
            visit(bytemuck::cast_slice(block))?;
        } else {
            let swapped: Vec<Dot> = block.iter().map(|dot| dot.swap_bytes()).collect();
            visit(bytemuck::cast_slice(&swapped))?;
        }
    }
    Ok(())
}
