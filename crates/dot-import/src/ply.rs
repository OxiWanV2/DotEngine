use std::io::{self, Write};

use dot_format::{Dot, Material, Model, Shape};
use glam::{Quat, Vec2, Vec3};

use crate::Options;
use crate::cloud::Cloud;
use crate::error::{Result, check_limit, invalid};
use crate::surface::{Corner, Face, NONE, Scene, Skin};
use crate::texture::srgb_to_linear;

const MAX_HEADER: usize = 64 * 1024;
const MAX_PROPERTIES: usize = 512;
/// Première harmonique sphérique, celle qui ne dépend pas de la direction.
const HARMONIC: f32 = 0.282_094_8;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Scalar {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "char" | "int8" => Self::I8,
            "uchar" | "uint8" => Self::U8,
            "short" | "int16" => Self::I16,
            "ushort" | "uint16" => Self::U16,
            "int" | "int32" => Self::I32,
            "uint" | "uint32" => Self::U32,
            "float" | "float32" => Self::F32,
            "double" | "float64" => Self::F64,
            _ => return None,
        })
    }

    fn bytes(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }

    /// Plus grande valeur d'une couleur de ce type.
    fn white(self) -> f64 {
        match self {
            Self::U8 | Self::I8 => 255.0,
            Self::U16 | Self::I16 => 65_535.0,
            _ => 1.0,
        }
    }
}

struct Property {
    name: String,
    kind: Scalar,
    /// Type du nombre d'éléments, pour une liste.
    list: Option<Scalar>,
}

struct Element {
    name: String,
    count: usize,
    properties: Vec<Property>,
}

enum Body<'a> {
    Text(std::str::SplitAsciiWhitespace<'a>),
    Binary { bytes: &'a [u8], big: bool },
}

impl Body<'_> {
    fn next(&mut self, kind: Scalar) -> Result<f64> {
        let truncated = || invalid("fichier tronqué");
        match self {
            Body::Text(words) => {
                let word = words.next().ok_or_else(truncated)?;
                word.parse().map_err(|_| invalid(format!("« {word} » n'est pas un nombre")))
            }
            Body::Binary { bytes, big } => {
                let (value, rest) = bytes.split_at_checked(kind.bytes()).ok_or_else(truncated)?;
                *bytes = rest;
                let mut word = [0u8; 8];
                word[..value.len()].copy_from_slice(value);
                if *big {
                    word[..value.len()].reverse();
                }
                let low = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
                Ok(match kind {
                    Scalar::I8 => f64::from(low as u8 as i8),
                    Scalar::U8 => f64::from(low as u8),
                    Scalar::I16 => f64::from(low as u16 as i16),
                    Scalar::U16 => f64::from(low as u16),
                    Scalar::I32 => f64::from(low as i32),
                    Scalar::U32 => f64::from(low),
                    Scalar::F32 => f64::from(f32::from_bits(low)),
                    Scalar::F64 => f64::from_le_bytes(word),
                })
            }
        }
    }

    /// Octets restants, ou une borne basse pour un fichier texte.
    fn remaining(&self) -> usize {
        match self {
            Body::Text(words) => words.size_hint().1.unwrap_or(usize::MAX),
            Body::Binary { bytes, .. } => bytes.len(),
        }
    }
}

fn header(bytes: &[u8]) -> Result<(Vec<Element>, Body<'_>)> {
    let head = &bytes[..bytes.len().min(MAX_HEADER)];
    let mut elements: Vec<Element> = Vec::new();
    let mut format = None;
    let mut at = 0;
    loop {
        let length = head[at..].iter().position(|byte| *byte == b'\n');
        let length = length.ok_or_else(|| invalid("en-tête PLY sans fin"))?;
        let line = std::str::from_utf8(&head[at..at + length]);
        let line = line.map_err(|_| invalid("en-tête PLY illisible"))?.trim();
        let first = at == 0;
        at += length + 1;
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            ["ply"] if first => {}
            _ if first => return Err(invalid("ce n'est pas un fichier PLY")),
            ["format", name, _] => format = Some(name.to_owned()),
            ["element", name, count] => {
                let count = count.parse().map_err(|_| invalid("nombre d'éléments illisible"))?;
                elements.push(Element { name: name.into(), count, properties: Vec::new() });
            }
            ["property", ref words @ ..] => {
                let element = elements.last_mut().ok_or_else(|| invalid("propriété isolée"))?;
                let kind = |name| Scalar::parse(name).ok_or_else(|| invalid("type inconnu"));
                element.properties.push(match *words {
                    ["list", count, item, name] => {
                        Property { name: name.into(), kind: kind(item)?, list: Some(kind(count)?) }
                    }
                    [item, name] => Property { name: name.into(), kind: kind(item)?, list: None },
                    _ => return Err(invalid("propriété PLY illisible")),
                });
                let count = element.properties.len() as u64;
                check_limit("nombre de propriétés", count, MAX_PROPERTIES as u64)?;
            }
            ["end_header"] => break,
            _ => {}
        }
    }
    let rest = &bytes[at..];
    let body = match format.as_deref() {
        Some("ascii") => {
            let text = std::str::from_utf8(rest).map_err(|_| invalid("texte illisible"))?;
            Body::Text(text.split_ascii_whitespace())
        }
        Some("binary_little_endian") => Body::Binary { bytes: rest, big: false },
        Some("binary_big_endian") => Body::Binary { bytes: rest, big: true },
        _ => return Err(invalid("variante de PLY inconnue")),
    };
    Ok((elements, body))
}

/// Colonnes d'un sommet, quand elles existent.
struct Columns<'a>(&'a [Property]);

impl Columns<'_> {
    fn one(&self, names: &[&str]) -> Option<usize> {
        self.0.iter().position(|p| p.list.is_none() && names.contains(&p.name.as_str()))
    }

    fn three(&self, names: [&[&str]; 3]) -> Option<[usize; 3]> {
        Some([self.one(names[0])?, self.one(names[1])?, self.one(names[2])?])
    }
}

pub(crate) fn read(bytes: &[u8], options: &Options) -> Result<Model> {
    let (elements, mut body) = header(bytes)?;
    let mut scene = Scene::default();
    let mut cloud = Cloud::default();
    let mut splats = Vec::new();
    for element in &elements {
        // Un élément occupe au moins un octet : le nombre annoncé ne peut pas dépasser le reste.
        check_limit("nombre d'éléments", element.count as u64, body.remaining() as u64)?;
        match element.name.as_str() {
            "vertex" => {
                let max = u64::from(options.limits.max_dots);
                check_limit("nombre de sommets", element.count as u64, max)?;
                vertices(element, &mut body, &mut cloud, &mut scene.uvs, &mut splats)?;
            }
            "face" => faces(element, &mut body, cloud.positions.len(), &mut scene.faces)?,
            _ => skip(element, &mut body)?,
        }
    }
    if !splats.is_empty() {
        return Ok(gaussians(&splats, options));
    }
    if scene.faces.is_empty() {
        return cloud.into_model(options);
    }

    let placement = options.placement();
    let turned = |normal: &Vec3| placement.transform_vector3(*normal).normalize_or_zero();
    let light = |value: u8| srgb_to_linear(f32::from(value) / 255.0);
    let has_normals = !cloud.normals.is_empty();
    if !has_normals {
        let corners = scene.faces.iter_mut().flat_map(|face| &mut face.corners);
        corners.for_each(|corner| corner.normal = NONE);
    }
    Scene {
        positions: cloud.positions.iter().map(|p| placement.transform_point3(*p)).collect(),
        normals: cloud.normals.iter().map(turned).collect(),
        colors: (cloud.colors.iter())
            .map(|[r, g, b, a]| {
                Vec3::new(light(*r), light(*g), light(*b)).extend(f32::from(*a) / 255.0)
            })
            .collect(),
        skins: vec![Skin::new("défaut")],
        ..scene
    }
    .cover(options)
}

fn skip(element: &Element, body: &mut Body) -> Result<()> {
    for _ in 0..element.count {
        for property in &element.properties {
            let count = property.list.map_or(Ok(1.0), |kind| body.next(kind))?;
            for _ in 0..count as u32 {
                body.next(property.kind)?;
            }
        }
    }
    Ok(())
}

fn vertices(
    element: &Element,
    body: &mut Body,
    cloud: &mut Cloud,
    uvs: &mut Vec<Vec2>,
    splats: &mut Vec<Splat>,
) -> Result<()> {
    let columns = Columns(&element.properties);
    if element.properties.iter().any(|property| property.list.is_some()) {
        return Err(invalid("un sommet ne peut pas contenir de liste"));
    }
    let position = columns.three([&["x"], &["y"], &["z"]]);
    let position = position.ok_or_else(|| invalid("sommets sans position"))?;
    let normal = columns.three([&["nx"], &["ny"], &["nz"]]);
    let color = columns.three([
        &["red", "r", "diffuse_red"],
        &["green", "g", "diffuse_green"],
        &["blue", "b", "diffuse_blue"],
    ]);
    let alpha = columns.one(&["alpha", "a"]);
    let radius = columns.one(&["radius"]);
    let uv = columns.one(&["u", "s", "texture_u"]).zip(columns.one(&["v", "t", "texture_v"]));
    let gaussian = Gaussian::find(&columns);

    let mut row = vec![0.0f64; element.properties.len()];
    for _ in 0..element.count {
        for (value, property) in row.iter_mut().zip(&element.properties) {
            *value = body.next(property.kind)?;
        }
        let vector = |at: [usize; 3]| Vec3::from_array(at.map(|index| row[index] as f32));
        let place = vector(position);
        if !place.is_finite() {
            return Err(invalid("position illisible"));
        }
        if let Some(gaussian) = &gaussian {
            splats.extend(gaussian.read(place, &row));
            continue;
        }
        cloud.positions.push(place);
        if let Some(normal) = normal {
            let normal = vector(normal);
            cloud.normals.push(if normal.is_finite() { normal } else { Vec3::ZERO });
        }
        if let Some(color) = color {
            let part = |at: usize| (row[at] / element.properties[at].kind.white() * 255.0) as u8;
            let [r, g, b] = color.map(part);
            cloud.colors.push([r, g, b, alpha.map_or(255, part)]);
        }
        if let Some(radius) = radius {
            cloud.sizes.push(row[radius] as f32 * 2.0);
        }
        if let Some((u, v)) = uv {
            uvs.push(Vec2::new(row[u] as f32, 1.0 - row[v] as f32));
        }
    }
    Ok(())
}

fn faces(element: &Element, body: &mut Body, count: usize, faces: &mut Vec<Face>) -> Result<()> {
    let names = ["vertex_indices", "vertex_index"];
    for _ in 0..element.count {
        for property in &element.properties {
            let length = property.list.map_or(Ok(1.0), |kind| body.next(kind))?;
            let is_outline = property.list.is_some() && names.contains(&property.name.as_str());
            let mut fan: Option<(Corner, Option<Corner>)> = None;
            for _ in 0..length as u32 {
                let value = body.next(property.kind)?;
                if !is_outline {
                    continue;
                }
                if !(0.0..count as f64).contains(&value) {
                    return Err(invalid("une face cite un sommet inexistant"));
                }
                let index = value as u32;
                let corner = Corner { position: index, normal: index, uv: index };
                fan = Some(match fan {
                    None => (corner, None),
                    Some((first, None)) => (first, Some(corner)),
                    Some((first, Some(last))) => {
                        faces.push(Face { corners: [first, last, corner], material: 0, group: 0 });
                        (first, Some(corner))
                    }
                });
            }
        }
    }
    Ok(())
}

/// Tache d'une scène capturée par « Gaussian splatting ».
struct Splat {
    position: Vec3,
    axes: [Vec3; 3],
    color: [u8; 4],
}

struct Gaussian {
    color: [usize; 3],
    opacity: usize,
    scale: [usize; 3],
    turn: [usize; 4],
}

impl Gaussian {
    fn find(columns: &Columns) -> Option<Self> {
        Some(Self {
            color: columns.three([&["f_dc_0"], &["f_dc_1"], &["f_dc_2"]])?,
            opacity: columns.one(&["opacity"])?,
            scale: columns.three([&["scale_0"], &["scale_1"], &["scale_2"]])?,
            turn: [
                columns.one(&["rot_1"])?,
                columns.one(&["rot_2"])?,
                columns.one(&["rot_3"])?,
                columns.one(&["rot_0"])?,
            ],
        })
    }

    fn read(&self, position: Vec3, row: &[f64]) -> Option<Splat> {
        let opacity = 1.0 / (1.0 + (-row[self.opacity] as f32).exp());
        let turn = Quat::from_array(self.turn.map(|at| row[at] as f32));
        if !(opacity > 0.05 && turn.length_squared() > 1.0e-6) {
            return None;
        }
        let turn = turn.normalize();
        let [r, g, b] = self
            .color
            .map(|at| ((0.5 + HARMONIC * row[at] as f32).clamp(0.0, 1.0) * 255.0).round() as u8);
        let mut axes: [Vec3; 3] = std::array::from_fn(|i| {
            turn * Vec3::AXES[i] * (row[self.scale[i]] as f32).clamp(-20.0, 10.0).exp()
        });
        axes.sort_unstable_by(|a, b| b.length_squared().total_cmp(&a.length_squared()));
        Some(Splat { position, axes, color: [r, g, b, (opacity * 255.0) as u8] })
    }
}

/// Une tache allongée devient une rangée de points ronds.
fn gaussians(splats: &[Splat], options: &Options) -> Model {
    let placement = options.placement();
    let mut dots = Vec::with_capacity(splats.len());
    for splat in splats {
        let [long, wide, thin] = splat.axes.map(|axis| placement.transform_vector3(axis));
        let position = placement.transform_point3(splat.position);
        let normal = thin.normalize_or(Vec3::Y);
        let count = (long.length() / wide.length().max(1.0e-9)).round().clamp(1.0, 8.0);
        let size = (4.0 * (long.length() / count * wide.length()).sqrt())
            .clamp(1.0e-6, dot_format::MAX_DOT_SIZE);
        for index in 0..count as u32 {
            let along = (index as f32 + 0.5) / count * 2.0 - 1.0;
            let spot = if count > 1.0 { position + long * along * 1.5 } else { position };
            let dot = Dot::new(spot.into(), size, splat.color);
            dots.push(dot.with_shape(Shape::Soft).with_normal(normal.into()));
        }
    }
    let mut model = Model::from_dots(dots);
    model.materials = vec![Material { lit: false, solid: false, ..Material::new("capture") }];
    model
}

/// Écrit les points d'un modèle dans un fichier PLY, que la plupart des outils savent ouvrir.
pub fn export_ply(model: &Model, writer: &mut impl Write) -> io::Result<()> {
    writeln!(writer, "ply\nformat binary_little_endian 1.0\nelement vertex {}", model.dots.len())?;
    for name in ["x", "y", "z", "nx", "ny", "nz", "radius"] {
        writeln!(writer, "property float {name}")?;
    }
    for name in ["red", "green", "blue", "alpha"] {
        writeln!(writer, "property uchar {name}")?;
    }
    writeln!(writer, "end_header")?;
    for dot in &model.dots {
        let [x, y, z] = dot.position;
        let [nx, ny, nz] = dot.normal().unwrap_or_default();
        for value in [x, y, z, nx, ny, nz, dot.size * 0.5] {
            writer.write_all(&value.to_le_bytes())?;
        }
        writer.write_all(&dot.color)?;
    }
    Ok(())
}
