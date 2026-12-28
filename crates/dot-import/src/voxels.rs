use std::collections::{BTreeMap, HashMap};

use dot_core::voxel::{Occupancy, voxel_model};
use dot_format::{MAX_MATERIALS, Material, Model};
use glam::{IVec3, Mat3, Vec3};

use crate::Options;
use crate::error::{Result, check_limit, invalid};

const MAX_DEPTH: u32 = 64;
const MAX_ATTRIBUTES: u32 = 256;
/// Côté d'un volume : ses coordonnées tiennent sur un octet.
const MAX_SIDE: i32 = 256;

/// Lecture bornée d'un fichier de MagicaVoxel.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (taken, rest) =
            self.0.split_at_checked(count).ok_or_else(|| invalid("fichier tronqué"))?;
        self.0 = rest;
        Ok(taken)
    }

    fn int(&mut self) -> Result<i32> {
        let word = self.take(4)?;
        Ok(i32::from_le_bytes([word[0], word[1], word[2], word[3]]))
    }

    fn length(&mut self) -> Result<usize> {
        usize::try_from(self.int()?).map_err(|_| invalid("taille négative"))
    }

    fn text(&mut self) -> Result<String> {
        let length = self.length()?;
        Ok(String::from_utf8_lossy(self.take(length)?).into_owned())
    }

    fn attributes(&mut self) -> Result<HashMap<String, String>> {
        let count = self.length()?;
        check_limit("nombre d'attributs", count as u64, MAX_ATTRIBUTES.into())?;
        (0..count).map(|_| Ok((self.text()?, self.text()?))).collect()
    }
}

struct Volume {
    size: IVec3,
    voxels: Vec<[u8; 4]>,
}

enum Node {
    Move { child: i32, shift: IVec3, turn: Mat3, hidden: bool },
    Group(Vec<i32>),
    Shape(Vec<usize>),
}

#[derive(Default)]
struct File {
    volumes: Vec<Volume>,
    nodes: HashMap<i32, Node>,
    colors: Option<Vec<[u8; 4]>>,
    materials: HashMap<i32, HashMap<String, String>>,
}

/// Rotation codée sur un octet : colonne non nulle de chaque ligne, puis son signe.
fn rotation(code: u8) -> Option<Mat3> {
    let (first, second) = (usize::from(code & 3), usize::from(code >> 2 & 3));
    if first > 2 || second > 2 || first == second {
        return None;
    }
    let sign = |bit: u8| if code >> bit & 1 == 1 { -1.0 } else { 1.0 };
    let rows = [
        Vec3::AXES[first] * sign(4),
        Vec3::AXES[second] * sign(5),
        Vec3::AXES[3 - first - second] * sign(6),
    ];
    Some(Mat3::from_cols(rows[0], rows[1], rows[2]).transpose())
}

fn parse(bytes: &[u8]) -> Result<File> {
    let mut cursor = Cursor(bytes);
    if cursor.take(4)? != b"VOX " {
        return Err(invalid("ce n'est pas un fichier de MagicaVoxel"));
    }
    cursor.int()?;
    let mut file = File::default();
    let mut size = IVec3::ZERO;
    while !cursor.0.is_empty() {
        let name = cursor.take(4)?;
        let (own, children) = (cursor.length()?, cursor.length()?);
        let mut body = Cursor(cursor.take(own)?);
        // Le contenu du bloc principal suit directement ; les autres n'ont pas d'enfants.
        if name != b"MAIN" {
            cursor.take(children)?;
        }
        match name {
            b"SIZE" => {
                size = IVec3::new(body.int()?, body.int()?, body.int()?);
                if size.min_element() < 0 || size.max_element() > MAX_SIDE {
                    return Err(invalid("taille de volume impossible"));
                }
            }
            b"XYZI" => {
                let count = body.length()?;
                let voxels = body.take(count.saturating_mul(4))?.as_chunks::<4>().0.to_vec();
                file.volumes.push(Volume { size, voxels });
            }
            b"RGBA" => file.colors = Some(body.take(1024)?.as_chunks::<4>().0.to_vec()),
            b"MATL" => {
                let index = body.int()?;
                file.materials.insert(index, body.attributes()?);
            }
            b"nTRN" => {
                let index = body.int()?;
                let hidden = body.attributes()?.get("_hidden").is_some_and(|v| v == "1");
                let child = body.int()?;
                // Un nombre réservé, puis la couche.
                body.take(8)?;
                let frame = if body.length()? > 0 { body.attributes()? } else { HashMap::new() };
                let shift: Vec<i32> = frame
                    .get("_t")
                    .map(|text| text.split_whitespace().filter_map(|v| v.parse().ok()).collect())
                    .unwrap_or_default();
                let shift = match shift[..] {
                    [x, y, z] => {
                        IVec3::new(x, y, z).clamp(IVec3::splat(-100_000), IVec3::splat(100_000))
                    }
                    _ => IVec3::ZERO,
                };
                let turn = frame.get("_r").and_then(|code| rotation(code.parse().ok()?));
                let turn = turn.unwrap_or(Mat3::IDENTITY);
                file.nodes.insert(index, Node::Move { child, shift, turn, hidden });
            }
            b"nGRP" => {
                let index = body.int()?;
                body.attributes()?;
                let children = (0..body.length()?).map(|_| body.int()).collect::<Result<_>>()?;
                file.nodes.insert(index, Node::Group(children));
            }
            b"nSHP" => {
                let index = body.int()?;
                body.attributes()?;
                let mut volumes = Vec::new();
                for _ in 0..body.length()? {
                    volumes.push(body.length()?);
                    body.attributes()?;
                }
                // Les suivants sont les images d'une animation.
                volumes.truncate(1);
                file.nodes.insert(index, Node::Shape(volumes));
            }
            _ => {}
        }
    }
    Ok(file)
}

/// Un volume placé dans la scène.
struct Placed {
    volume: usize,
    shift: IVec3,
    turn: Mat3,
}

struct Walk<'a> {
    file: &'a File,
    placed: Vec<Placed>,
    voxels: u64,
    visits: u64,
    max: u64,
}

impl Walk<'_> {
    fn visit(&mut self, index: i32, shift: IVec3, turn: Mat3, depth: u32) -> Result<()> {
        // Un même nœud peut être cité plusieurs fois, et se citer lui-même dans un fichier piégé.
        self.visits += 1;
        check_limit("profondeur de la scène", depth.into(), MAX_DEPTH.into())?;
        check_limit("nombre de nœuds", self.visits, 1_000_000)?;
        match self.file.nodes.get(&index) {
            Some(Node::Move { child, shift: by, turn: own, hidden }) if !hidden => {
                let shift = shift + (turn * by.as_vec3()).round().as_ivec3();
                self.visit(*child, shift, turn * *own, depth + 1)
            }
            Some(Node::Group(children)) => {
                children.iter().try_for_each(|child| self.visit(*child, shift, turn, depth + 1))
            }
            Some(Node::Shape(volumes)) => volumes.iter().try_for_each(|index| {
                let volume = self.file.volumes.get(*index);
                let volume = volume.ok_or_else(|| invalid("volume inexistant"))?;
                self.voxels += volume.voxels.len() as u64;
                check_limit("nombre de voxels", self.voxels, self.max)?;
                self.placed.push(Placed { volume: *index, shift, turn });
                Ok(())
            }),
            _ => Ok(()),
        }
    }
}

pub(crate) fn read(bytes: &[u8], options: &Options) -> Result<Model> {
    let file = parse(bytes)?;
    let max = options.limits.max_dots.into();
    let mut walk = Walk { file: &file, placed: Vec::new(), voxels: 0, visits: 0, max };
    if file.nodes.is_empty() {
        let voxels: usize = file.volumes.iter().map(|volume| volume.voxels.len()).sum();
        check_limit("nombre de voxels", voxels as u64, max)?;
        walk.placed = (0..file.volumes.len())
            .map(|volume| Placed { volume, shift: IVec3::ZERO, turn: Mat3::IDENTITY })
            .collect();
    } else {
        walk.visit(0, IVec3::ZERO, Mat3::IDENTITY, 0)?;
    }

    let default = default_colors();
    let colors = file.colors.as_ref().unwrap_or(&default);
    let (materials, material_of) = materials(&file);
    let voxels = walk.placed.iter().flat_map(|placed| {
        let volume = &file.volumes[placed.volume];
        volume.voxels.iter().map(move |[x, y, z, color]| {
            let corner = Vec3::new(f32::from(*x), f32::from(*y), f32::from(*z)) + 0.5;
            let centre = corner - (volume.size / 2).as_vec3();
            let cell = (placed.turn * centre).floor().as_ivec3() + placed.shift;
            let index = usize::from(*color).saturating_sub(1);
            // L'axe vertical de MagicaVoxel est Z.
            (IVec3::new(cell.x, cell.z, -1 - cell.y), colors[index], material_of[index])
        })
    });
    let mut model = voxel_model(options.cell * options.scale, voxels);
    model.materials = materials;
    if let Some(grid) = model.grid.filter(|_| options.hollow) {
        let filled = Occupancy::of(&model, grid);
        model.dots.retain(|dot| !filled.is_buried(filled.cell_of(dot.position.into())));
    }
    Ok(model)
}

/// Matières distinctes du fichier, et celle de chaque couleur.
fn materials(file: &File) -> (Vec<Material>, [u8; 256]) {
    let mut known: BTreeMap<[u8; 3], u8> = BTreeMap::new();
    let mut materials: Vec<Material> = Vec::new();
    let index_of = std::array::from_fn(|index| {
        let attributes = file.materials.get(&(index as i32 + 1));
        let value = |name: &str| {
            attributes.and_then(|a| a.get(name)?.parse().ok()).unwrap_or(0.0f32).clamp(0.0, 1.0)
        };
        let kind = attributes.and_then(|a| a.get("_type")).map_or("_diffuse", String::as_str);
        let (roughness, metallic, emission) = match kind {
            "_metal" => (value("_rough"), value("_metal"), 0.0),
            "_glass" => (value("_rough"), 0.0, 0.0),
            // `_flux` va de 0 à 4 : chaque cran multiplie la lumière.
            "_emit" => {
                let flux = attributes.and_then(|a| a.get("_flux")?.parse::<f32>().ok());
                (0.9, 0.0, value("_emit") * 2.0 * flux.unwrap_or(0.0).clamp(0.0, 4.0).exp2())
            }
            _ => (0.9, 0.0, 0.0),
        };
        let level = |value: f32| (value * 16.0).round().min(255.0) as u8;
        let key = [level(roughness), level(metallic), level(emission)];
        *known.entry(key).or_insert_with(|| {
            let index = materials.len().min(MAX_MATERIALS - 1);
            let name = format!("voxel {}", index + 1);
            materials.push(Material { roughness, metallic, emission, ..Material::new(name) });
            index as u8
        })
    });
    (materials, index_of)
}

/// Palette d'un fichier qui n'en contient pas : le cube des couleurs, puis des dégradés.
fn default_colors() -> Vec<[u8; 4]> {
    let steps = [0xffu8, 0xcc, 0x99, 0x66, 0x33, 0x00];
    let cube = steps.into_iter().flat_map(|r| {
        steps.into_iter().flat_map(move |g| steps.into_iter().map(move |b| [r, g, b, 255]))
    });
    let ramp = [0xeeu8, 0xdd, 0xbb, 0xaa, 0x88, 0x77, 0x55, 0x44, 0x22, 0x11];
    let line =
        |keep: [u8; 3]| ramp.iter().map(move |v| [v * keep[0], v * keep[1], v * keep[2], 255]);
    let mut colors: Vec<[u8; 4]> = cube.take(215).collect();
    for keep in [[1, 0, 0], [0, 1, 0], [0, 0, 1], [1, 1, 1]] {
        colors.extend(line(keep));
    }
    colors.resize(256, [0, 0, 0, 255]);
    colors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_rotations_codees_sont_des_rotations() {
        assert_eq!(rotation(0b000_0100), Some(Mat3::IDENTITY));
        let mut valid = 0;
        for code in 0..128 {
            let Some(turn) = rotation(code) else { continue };
            valid += 1;
            assert!((turn.determinant().abs() - 1.0).abs() < 1.0e-6);
            assert_eq!(turn * turn.transpose(), Mat3::IDENTITY);
        }
        assert_eq!(valid, 48);
        // Lignes (y, -x, z) : un quart de tour autour de la verticale.
        assert_eq!(rotation(0b010_0001).map(|t| t * Vec3::X), Some(Vec3::NEG_Y));
    }
}
