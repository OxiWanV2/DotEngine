use std::collections::HashMap;

use dot_format::Group;
use glam::{Affine3A, Vec2, Vec3, Vec4};

use crate::error::{ImportError, Result, check_limit};
use crate::files::Folder;
use crate::surface::{Corner, Face, Map, NONE, Scene, Skin};
use crate::texture::{Texture, srgb_to_linear};
use crate::{Options, tidy_name};

const MAX_FACES: u64 = 50_000_000;
/// Au-delà, les objets nommés ne deviennent plus des groupes : chacun a un coût à l'affichage.
const MAX_OBJECTS: usize = 256;

struct Reader<'a> {
    scene: Scene,
    placement: Affine3A,
    folder: &'a Folder,
    warnings: &'a mut Vec<String>,
    materials: HashMap<String, u32>,
    objects: HashMap<String, u16>,
    textures: HashMap<String, Option<usize>>,
    material: u32,
    group: u16,
}

pub(crate) fn read(
    bytes: &[u8],
    folder: &Folder,
    options: &Options,
    warnings: &mut Vec<String>,
) -> Result<Scene> {
    let text = String::from_utf8_lossy(bytes);
    let mut reader = Reader {
        scene: Scene {
            groups: vec![Group::new("racine")],
            skins: vec![Skin::new("défaut")],
            ..Default::default()
        },
        placement: options.placement(),
        folder,
        warnings,
        materials: HashMap::new(),
        objects: HashMap::new(),
        textures: HashMap::new(),
        material: 0,
        group: 0,
    };
    for (index, line) in lines(&text) {
        reader.line(&line).map_err(|error| at_line(error, index))?;
        check_limit("nombre de faces", reader.scene.faces.len() as u64, MAX_FACES)?;
    }
    let mut scene = reader.scene;
    if scene.colors.iter().all(|color| *color == Vec4::ONE) {
        scene.colors.clear();
    }
    Ok(scene)
}

fn at_line(error: ImportError, index: usize) -> ImportError {
    match error {
        ImportError::Text { message, .. } => ImportError::Text { line: index + 1, message },
        other => other,
    }
}

fn wrong(message: &'static str) -> ImportError {
    ImportError::Text { line: 0, message }
}

/// Lignes sans commentaire. Une barre oblique inverse finale prolonge la ligne.
fn lines(text: &str) -> impl Iterator<Item = (usize, String)> {
    let mut rest = text.lines().enumerate();
    std::iter::from_fn(move || {
        let (index, first) = rest.next()?;
        let mut line = first.split('#').next().unwrap_or_default().to_owned();
        while line.ends_with('\\') {
            line.pop();
            line.push(' ');
            line.push_str(rest.next()?.1);
        }
        Some((index, line))
    })
}

fn numbers(words: &[&str]) -> Result<Vec<f32>> {
    words
        .iter()
        .map(|word| {
            word.parse().ok().filter(|v: &f32| v.is_finite()).ok_or(wrong("nombre illisible"))
        })
        .collect()
}

fn three(values: &[f32]) -> Result<Vec3> {
    match values {
        [x, y, z, ..] => Ok(Vec3::new(*x, *y, *z)),
        _ => Err(wrong("trois nombres attendus")),
    }
}

/// Rang d'un sommet. Un nombre négatif compte depuis la fin.
fn rank(word: Option<&str>, count: usize) -> Result<u32> {
    let Some(word) = word.filter(|word| !word.is_empty()) else {
        return Ok(NONE);
    };
    let value: i64 = word.parse().map_err(|_| wrong("numéro de sommet illisible"))?;
    let index = if value < 0 { count as i64 + value } else { value - 1 };
    match usize::try_from(index) {
        Ok(index) if index < count => Ok(index as u32),
        _ => Err(wrong("sommet inexistant")),
    }
}

impl Reader<'_> {
    fn line(&mut self, line: &str) -> Result<()> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some((keyword, values)) = words.split_first() else {
            return Ok(());
        };
        let name = || line.trim_start()[keyword.len()..].trim();
        let scene = &mut self.scene;
        match *keyword {
            "v" => {
                let values = numbers(values)?;
                scene.positions.push(self.placement.transform_point3(three(&values)?));
                let color = match values[3..] {
                    [r, g, b, ..] => Vec3::new(r, g, b).map(srgb_to_linear).extend(1.0),
                    _ => Vec4::ONE,
                };
                scene.colors.push(color);
            }
            "vn" => {
                let normal = three(&numbers(values)?)?;
                scene.normals.push(self.placement.transform_vector3(normal).normalize_or_zero());
            }
            "vt" => {
                let values = numbers(values)?;
                let across = values.first().copied().unwrap_or(0.0);
                // L'origine des images est en haut, celle d'OBJ en bas.
                scene.uvs.push(Vec2::new(across, 1.0 - values.get(1).copied().unwrap_or(0.0)));
            }
            "f" => self.face(values)?,
            "o" | "g" => self.object(name()),
            "usemtl" => match self.materials.get(name()) {
                Some(index) => self.material = *index,
                None => {
                    self.warnings.push(format!("matière « {} » introuvable", name()));
                    // Son nom suffit pour lui donner ensuite une règle ou une couleur.
                    self.material = self.scene.skins.len() as u32;
                    self.scene.skins.push(Skin::new(&tidy_name(Some(name()), || "matière".into())));
                    self.materials.insert(name().to_owned(), self.material);
                }
            },
            "mtllib" => match self.folder.read(name()) {
                Ok(bytes) => self.library(&String::from_utf8_lossy(&bytes))?,
                Err(error) => self.warnings.push(format!("matières « {} » : {error}", name())),
            },
            _ => {}
        }
        Ok(())
    }

    fn face(&mut self, words: &[&str]) -> Result<()> {
        let scene = &mut self.scene;
        let corners: Vec<Corner> = words
            .iter()
            .map(|word| {
                let mut parts = word.split('/');
                let position = rank(parts.next(), scene.positions.len())?;
                let uv = rank(parts.next(), scene.uvs.len())?;
                let normal = rank(parts.next(), scene.normals.len())?;
                if position == NONE {
                    return Err(wrong("sommet inexistant"));
                }
                Ok(Corner { position, normal, uv })
            })
            .collect::<Result<_>>()?;
        if corners.len() < 3 {
            return Err(wrong("une face a au moins trois sommets"));
        }
        let (material, group) = (self.material, self.group);
        scene.faces.extend(corners[1..].windows(2).map(|pair| Face {
            corners: [corners[0], pair[0], pair[1]],
            material,
            group,
        }));
        Ok(())
    }

    fn object(&mut self, name: &str) {
        if let Some(index) = self.objects.get(name) {
            self.group = *index;
            return;
        }
        let count = self.scene.groups.len();
        self.group = 0;
        if count <= MAX_OBJECTS {
            let label = tidy_name(Some(name), || format!("objet {count}"));
            self.scene.groups.push(Group { parent: Some(0), ..Group::new(label) });
            self.group = count as u16;
        }
        self.objects.insert(name.to_owned(), self.group);
    }

    /// Lit un fichier MTL.
    fn library(&mut self, text: &str) -> Result<()> {
        for (_, line) in lines(text) {
            let words: Vec<&str> = line.split_whitespace().collect();
            let Some((keyword, values)) = words.split_first() else {
                continue;
            };
            if *keyword == "newmtl" {
                let name = line.trim_start()[keyword.len()..].trim();
                let index = self.scene.skins.len() as u32;
                self.scene
                    .skins
                    .push(Skin::new(&tidy_name(Some(name), || format!("matière {index}"))));
                self.materials.insert(name.to_owned(), index);
                continue;
            }
            let is_map = keyword.starts_with("map_K") || *keyword == "norm";
            let map = if is_map { self.map(values) } else { None };
            let Some(skin) = self.scene.skins[1..].last_mut() else {
                continue;
            };
            let values = numbers(values).unwrap_or_default();
            let color = || match values[..] {
                [r, g, b, ..] => Some(Vec3::new(r, g, b).map(srgb_to_linear)),
                [grey] => Some(Vec3::splat(srgb_to_linear(grey))),
                _ => None,
            };
            let unit = values.first().map(|value| value.clamp(0.0, 1.0));
            match (*keyword, unit) {
                ("Kd", _) => {
                    skin.color = color().unwrap_or(Vec3::ONE).extend(skin.color.w);
                }
                ("Ke", _) => skin.glow = color().unwrap_or(Vec3::ZERO).max(Vec3::ZERO),
                ("d", Some(opacity)) => skin.color.w = opacity,
                ("Tr", Some(clear)) => skin.color.w = 1.0 - clear,
                ("Pr", Some(roughness)) => skin.material.roughness = roughness,
                ("Pm", Some(metallic)) => skin.material.metallic = metallic,
                ("Ns", _) => {
                    let shine = values.first().copied().unwrap_or(0.0).max(0.0);
                    skin.material.roughness = (2.0 / (shine + 2.0)).sqrt();
                }
                ("map_Kd", _) => skin.color_map = map,
                ("norm" | "map_Kn", _) => skin.relief_map = map.map(|map| (map, 1.0)),
                ("map_Ke", _) => {
                    skin.glow_map = map;
                    if skin.glow == Vec3::ZERO {
                        skin.glow = Vec3::ONE;
                    }
                }
                _ => {}
            }
        }
        // Certains logiciels écrivent une couleur nulle à côté d'une image qui la remplace.
        for skin in &mut self.scene.skins {
            if skin.color_map.is_some() && skin.color.truncate() == Vec3::ZERO {
                skin.color = Vec3::ONE.extend(skin.color.w);
            }
        }
        Ok(())
    }

    /// Le nom de l'image vient après d'éventuelles options, chacune suivie de ses valeurs.
    fn map(&mut self, words: &[&str]) -> Option<Map> {
        let mut words = words;
        while let [option, rest @ ..] = words {
            if !option.starts_with('-') {
                break;
            }
            let values = rest
                .iter()
                .take_while(|word| word.parse::<f32>().is_ok() || matches!(**word, "on" | "off"))
                .count();
            words = &rest[values.max(1).min(rest.len())..];
        }
        let name = words.join(" ");
        if name.is_empty() {
            return None;
        }
        if let Some(known) = self.textures.get(&name) {
            return known.map(Map::new);
        }
        let texture = self.folder.read(&name).and_then(|bytes| Texture::decode(&bytes));
        let index = match texture {
            Ok(texture) => {
                self.scene.textures.push(texture);
                Some(self.scene.textures.len() - 1)
            }
            Err(error) => {
                self.warnings.push(format!("image « {name} » : {error}"));
                None
            }
        };
        self.textures.insert(name, index);
        index.map(Map::new)
    }
}
