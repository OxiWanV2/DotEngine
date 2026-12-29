use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use crate::chunk::{AIR, CELLS};
use crate::error::{Result, VoxelError};
use crate::volume::{Edits, FAR, Volume};

const MAGIC: &[u8; 4] = b"DOTV";
const VERSION: u16 = 1;
/// Taille au-delà de laquelle un fichier est refusé sans être lu.
pub const MAX_SAVE: u64 = 256 << 20;

/// Lecture d'un fichier que l'on ne maîtrise pas : rien ne se réserve avant d'être vérifié.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (head, rest) =
            self.0.split_at_checked(count).ok_or(VoxelError::Corrupt("fichier tronqué"))?;
        self.0 = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let bytes = self.take(N)?;
        bytes.try_into().map_err(|_| VoxelError::Corrupt("fichier tronqué"))
    }

    fn u8(&mut self) -> Result<u8> {
        self.array().map(u8::from_le_bytes)
    }

    fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn i32(&mut self) -> Result<i32> {
        self.array().map(i32::from_le_bytes)
    }
}

impl Volume {
    /// Ce que le jeu a changé dans le monde. Le reste se retrouve avec le générateur.
    pub fn save(&self) -> Vec<u8> {
        let edits = self.edits();
        let mut bytes =
            Vec::with_capacity(64 + edits.values().map(|own| own.len() * 3 + 16).sum::<usize>());
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        // Les noms, et non les numéros, survivent à un changement dans la liste des blocs.
        bytes.push(self.kinds().len() as u8);
        for kind in self.kinds() {
            bytes.push(kind.name.len() as u8);
            bytes.extend_from_slice(kind.name.as_bytes());
        }
        bytes.extend_from_slice(&(edits.len() as u32).to_le_bytes());
        for (key, own) in edits.iter() {
            key.iter().for_each(|part| bytes.extend_from_slice(&part.to_le_bytes()));
            bytes.extend_from_slice(&(own.len() as u16).to_le_bytes());
            for (index, kind) in own {
                bytes.extend_from_slice(&index.to_le_bytes());
                bytes.push(*kind);
            }
        }
        bytes.extend_from_slice(&crc32fast::hash(&bytes).to_le_bytes());
        bytes
    }

    /// Retrouve un monde sauvegardé. Si le fichier est refusé, le monde actuel ne change pas.
    pub fn restore(&self, bytes: &[u8]) -> Result<()> {
        let edits = self.parse(bytes)?;
        self.replace_edits(edits);
        Ok(())
    }

    fn parse(&self, bytes: &[u8]) -> Result<Edits> {
        if !bytes.starts_with(MAGIC) {
            return Err(VoxelError::BadMagic);
        }
        let (body, sum) = bytes.split_last_chunk().ok_or(VoxelError::Corrupt("fichier tronqué"))?;
        let mut reader = Reader(body);
        reader.take(MAGIC.len())?;
        let version = reader.u16()?;
        if version != VERSION {
            return Err(VoxelError::UnsupportedVersion(version));
        }
        if crc32fast::hash(body) != u32::from_le_bytes(*sum) {
            return Err(VoxelError::Corrupt("somme de contrôle incorrecte"));
        }

        let mut names = vec![Some(AIR)];
        let mut unknown = vec![String::new()];
        for _ in 0..reader.u8()? {
            let length = usize::from(reader.u8()?);
            let name = std::str::from_utf8(reader.take(length)?)
                .map_err(|_| VoxelError::Corrupt("nom de bloc illisible"))?;
            names.push(self.id(name));
            unknown.push(name.escape_default().collect());
        }
        let mut edits = Edits::new();
        for _ in 0..reader.u32()? {
            let key = [reader.i32()?, reader.i32()?, reader.i32()?];
            if key.iter().any(|part| part.unsigned_abs() > FAR as u32) {
                return Err(VoxelError::Corrupt("morceau hors du monde"));
            }
            let mut own = BTreeMap::new();
            for _ in 0..reader.u16()? {
                let (index, kind) = (reader.u16()?, usize::from(reader.u8()?));
                let known = *names.get(kind).ok_or(VoxelError::Corrupt("bloc sans nom"))?;
                let kind = known.ok_or_else(|| VoxelError::UnknownKind(unknown[kind].clone()))?;
                if usize::from(index) >= CELLS || own.insert(index, kind).is_some() {
                    return Err(VoxelError::Corrupt("case en double ou hors du morceau"));
                }
            }
            if edits.insert(key, own).is_some() {
                return Err(VoxelError::Corrupt("morceau en double"));
            }
        }
        if !reader.0.is_empty() {
            return Err(VoxelError::Corrupt("octets en trop"));
        }
        Ok(edits)
    }

    /// Écrit la sauvegarde sur le disque. Une coupure en cours de route laisse l'ancienne intacte.
    pub fn save_to(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let mut name = path.file_name().unwrap_or_default().to_owned();
        name.push(".partiel");
        let partial = path.with_file_name(name);
        let write = || {
            let mut file = File::create(&partial)?;
            file.write_all(&self.save())?;
            file.sync_all()?;
            fs::rename(&partial, path)
        };
        write().inspect_err(|_| drop(fs::remove_file(&partial))).map_err(VoxelError::Io)
    }

    pub fn restore_from(&self, path: impl AsRef<Path>) -> Result<()> {
        let mut bytes = Vec::new();
        File::open(path)?.take(MAX_SAVE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_SAVE {
            return Err(VoxelError::Corrupt("fichier trop gros"));
        }
        self.restore(&bytes)
    }
}
