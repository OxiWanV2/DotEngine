#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use dot_core::pose::{pose_matrices, rest_joints, sample_clip};
use dot_core::rng::Rng;
use dot_format::{Dot, Limits, Model, Shape};
use dot_import::{
    Density, ImportError, Kind, Options, Up, export_ply, import, import_as, import_bytes,
    read_shape,
};
use glam::{IVec3, Vec3};
use image::{ImageFormat, Luma, Rgba, RgbaImage};

/// Dossier temporaire, effacé à la fin du test.
struct Workspace(PathBuf);

impl Workspace {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("dotengine-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, content).unwrap();
        path
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn spaced(spacing: f32) -> Options {
    Options { density: Some(Density::Spacing(spacing)), ..Options::default() }
}

fn png(image: &RgbaImage) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn load(path: &Path, options: &Options) -> Model {
    import(path, options).unwrap_or_else(|error| panic!("{} : {error}", path.display())).model
}

const CUBE: &str = "
# Un cube et une plaque.
mtllib cube.mtl
o cube
v -1 -1 -1
v  1 -1 -1
v  1  1 -1
v -1  1 -1
v -1 -1  1
v  1 -1  1
v  1  1  1
v -1  1  1
vt 0 0
vt 1 0
vt 1 1
vt 0 1
usemtl damier
f 5/1 6/2 7/3 8/4
f 2/1 1/2 4/3 3/4
f 1 5 8 4
f 6 2 3 7
f 4 8 7 3
f 1 2 6 \\
  5
o plaque
v 3 0 0
v 5 0 0
v 5 0 -2
usemtl rouge
f -3 -2 -1
";

const MATERIALS: &str = "
newmtl damier
Kd 0 0 0
map_Kd -s 1 1 1 images/damier.png
newmtl rouge
Kd 1 0 0
Pr 0.25
Pm 1
Ke 0 0 0
newmtl indiscrete
map_Kd ../secret.png
";

#[test]
fn un_obj_garde_ses_couleurs_ses_matieres_et_ses_objets() {
    let workspace = Workspace::new("obj");
    fs::create_dir_all(workspace.0.join("images")).unwrap();
    let checker = RgbaImage::from_fn(32, 32, |x, y| match (x / 16 + y / 16) % 2 {
        0 => Rgba([0, 0, 255, 255]),
        _ => Rgba([0, 255, 0, 255]),
    });
    workspace.write("images/damier.png", png(&checker));
    workspace.write("cube.mtl", MATERIALS);
    let path = workspace.write("cube.obj", CUBE);
    let imported = import(&path, &spaced(0.05)).unwrap();
    assert_eq!(imported.warnings.len(), 1, "{:?}", imported.warnings);
    assert!(imported.warnings[0].contains("chemin refusé"), "{}", imported.warnings[0]);

    let model = imported.model;
    let names: Vec<&str> = model.groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["racine", "cube", "plaque"]);
    let expected = 0.62 * 24.0 / (0.05 * 0.05);
    let cube: Vec<&Dot> = model.dots.iter().filter(|dot| dot.group == 1).collect();
    assert!((cube.len() as f32 / expected - 1.0).abs() < 0.2, "{} points", cube.len());
    for dot in &cube {
        let place = Vec3::from(dot.position);
        assert!((place.abs().max_element() - 1.0).abs() < 1.0e-5);
        assert!(Vec3::from(dot.normal().unwrap()).dot(place) > 0.99, "les normales sortent");
    }
    // Sur la face avant, le quart en bas à gauche de l'image est vert. Tout au bord, l'image qui
    // se répète se mélange à elle-même.
    let inside = |value: f32| (-0.9..-0.1).contains(&value);
    let corner = cube.iter().filter(|dot| {
        let [x, y, z] = dot.position;
        z > 0.999 && inside(x) && inside(y)
    });
    assert!(corner.clone().count() > 100);
    corner.for_each(|dot| assert_eq!(dot.color, [0, 255, 0, 255]));

    let plate: Vec<&Dot> = model.dots.iter().filter(|dot| dot.group == 2).collect();
    assert!(plate.len() > 300);
    let material = &model.materials[usize::from(plate[0].material)];
    assert_eq!((plate[0].color, material.name.as_str()), ([255, 0, 0, 255], "rouge"));
    assert!((material.roughness - 0.25).abs() < 0.04 && material.metallic == 1.0);
}

#[test]
fn les_erreurs_d_un_obj_indiquent_la_ligne() {
    let read = |text: &str| import_bytes(text.as_bytes(), Kind::Obj, &Options::default());
    for (text, line) in [
        ("v 1 2\n", 1),
        ("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 4\n", 4),
        ("v 0 0 0\nv 1 0 0\n\nf 1 2 -3\n", 4),
        ("v 0 0 nan\n", 1),
        ("v 0 0 0\nf 1 1\n", 2),
    ] {
        match read(text) {
            Err(ImportError::Text { line: found, .. }) => assert_eq!(found, line, "{text}"),
            other => panic!("{text} : {other:?}"),
        }
    }
    assert!(matches!(read("v 0 0 0\n"), Err(ImportError::Empty)));
}

/// Petit nuage PLY dans chacune des variantes.
fn cloud_ply(format: &str, points: &[(Vec3, [u8; 3])]) -> Vec<u8> {
    let mut bytes = format!(
        "ply\nformat {format} 1.0\ncomment essai\nelement vertex {}\nproperty float x\n\
         property double y\nproperty float z\nproperty uchar red\nproperty uchar green\n\
         property uchar blue\nelement autre 1\nproperty list uchar short valeurs\nend_header\n",
        points.len()
    )
    .into_bytes();
    for (place, [r, g, b]) in points {
        match format {
            "ascii" => bytes
                .extend(format!("{} {} {} {r} {g} {b}\n", place.x, place.y, place.z).into_bytes()),
            "binary_little_endian" => {
                bytes.extend(place.x.to_le_bytes());
                bytes.extend(f64::from(place.y).to_le_bytes());
                bytes.extend(place.z.to_le_bytes());
                bytes.extend([r, g, b]);
            }
            _ => {
                bytes.extend(place.x.to_be_bytes());
                bytes.extend(f64::from(place.y).to_be_bytes());
                bytes.extend(place.z.to_be_bytes());
                bytes.extend([r, g, b]);
            }
        }
    }
    match format {
        "ascii" => bytes.extend(b"2 7 8\n"),
        "binary_little_endian" => bytes.extend([2, 7, 0, 8, 0]),
        _ => bytes.extend([2, 0, 7, 0, 8]),
    }
    bytes
}

#[test]
fn un_nuage_ply_se_lit_dans_ses_trois_variantes() {
    let mut rng = Rng::new(3);
    let points: Vec<(Vec3, [u8; 3])> =
        (0..4000).map(|index| (rng.direction() * 2.0, [index as u8, 100, 200])).collect();
    for format in ["ascii", "binary_little_endian", "binary_big_endian"] {
        let bytes = cloud_ply(format, &points);
        let model = import_bytes(&bytes, Kind::Ply, &Options::default()).unwrap().model;
        assert_eq!(model.dots.len(), points.len());
        for (dot, (place, [r, g, b])) in model.dots.iter().zip(&points) {
            assert!(Vec3::from(dot.position).distance(*place) < 1.0e-5);
            assert_eq!(dot.color, [*r, *g, *b, 255]);
        }
        let outward = model
            .dots
            .iter()
            .filter(|dot| Vec3::from(dot.normal().unwrap()).dot(Vec3::from(dot.position)) > 1.8);
        assert!(outward.count() > 3900, "les normales sont retrouvées");
        for length in (0..bytes.len()).step_by(997) {
            let cut = import_bytes(&bytes[..length], Kind::Ply, &Options::default());
            assert!(cut.is_err(), "{format} coupé à {length}");
        }
    }
}

#[test]
fn un_nuage_trop_dense_est_eclairci() {
    let mut rng = Rng::new(3);
    let points: Vec<(Vec3, [u8; 3])> =
        (0..20_000).map(|_| (rng.direction(), [255, 0, 0])).collect();
    let bytes = cloud_ply("binary_little_endian", &points);
    let options = Options { density: Some(Density::Count(3000)), ..Options::default() };
    let model = import_bytes(&bytes, Kind::Ply, &options).unwrap().model;
    assert!((2000..4500).contains(&model.dots.len()), "{}", model.dots.len());
}

#[test]
fn l_export_ply_se_relit() {
    let dots = vec![
        Dot::new([1.0, 2.0, 3.0], 0.5, [1, 2, 3, 200]).with_normal([0.0, 1.0, 0.0]),
        Dot::new([-1.0, 0.5, 0.0], 0.25, [9, 8, 7, 255]).with_normal([1.0, 0.0, 0.0]),
    ];
    let model = Model::from_dots(dots);
    let mut bytes = Vec::new();
    export_ply(&model, &mut bytes).unwrap();
    let back = import_bytes(&bytes, Kind::Ply, &Options::default()).unwrap().model;
    for (a, b) in model.dots.iter().zip(&back.dots) {
        assert_eq!((a.position, a.color), (b.position, b.color));
        assert!((a.size - b.size).abs() < 1.0e-6);
        assert!(Vec3::from(a.normal().unwrap()).dot(b.normal().unwrap().into()) > 0.999);
    }
}

#[test]
fn une_capture_devient_des_points_doux() {
    let names = ["x", "y", "z", "f_dc_0", "f_dc_1", "f_dc_2", "opacity"];
    let more = ["scale_0", "scale_1", "scale_2", "rot_0", "rot_1", "rot_2", "rot_3"];
    let mut text = String::from("ply\nformat ascii 1.0\nelement vertex 3\n");
    names.iter().chain(&more).for_each(|name| text += &format!("property float {name}\n"));
    text += "end_header\n";
    // Une tache ronde à plat, une tache allongée quatre fois, une tache invisible.
    text += "0 0 0  1.7725 0 -1.7725  8  -3 -6 -3  1 0 0 0\n";
    text += "5 0 0  0 0 0  8  -1 -6 -2.3863  1 0 0 0\n";
    text += "9 0 0  0 0 0  -8  -3 -3 -3  1 0 0 0\n";
    let model = import_bytes(text.as_bytes(), Kind::Ply, &Options::default()).unwrap().model;
    assert_eq!(model.dots.len(), 5);
    let first = &model.dots[0];
    assert_eq!((first.color[0], first.color[2], first.shape), (255, 0, Shape::Soft.id()));
    assert!(first.normal().unwrap()[1].abs() > 0.99, "la face la plus large est horizontale");
    assert!(model.dots[1..].iter().all(|dot| (dot.position[0] - 5.0).abs() < 0.6));
    assert!(!model.materials[0].lit);
}

#[test]
fn un_texte_de_points_se_devine() {
    let read = |text: &str| import_bytes(text.as_bytes(), Kind::Text, &Options::default());
    let model = read("# titre\n3\n0 0 0 255 0 10\n1 0 0 0 255 0\n0 0 1 0 0 255\n").unwrap().model;
    assert_eq!(model.dots.len(), 3);
    assert_eq!(model.dots[0].color, [255, 0, 10, 255]);
    let model = read("x,y,z,nx,ny,nz\n0,0,0,0,1,0\n1,0,0,0,1,0\n0,0,1,0,1,0\n").unwrap().model;
    assert_eq!(model.dots[1].normal(), Some([0.0, 1.0, 0.0]));
    let model = read("0;0;0;0.5;0;1\n1;0;0;1;1;0.2\n0;0;1;0;0;0\n").unwrap().model;
    assert_eq!(model.dots[0].color, [128, 0, 255, 255]);
    assert!(matches!(read("0 0 0\n1 1\n"), Err(ImportError::Text { line: 2, .. })));
    assert!(matches!(read("bonjour\n"), Err(ImportError::Empty)));
}

#[test]
fn une_image_devient_un_point_par_pixel() {
    let image =
        RgbaImage::from_fn(4, 3, |x, y| Rgba([x as u8, y as u8, 9, if x == 0 { 0 } else { 255 }]));
    let options = Options { cell: 0.5, ..Options::default() };
    let model = import_bytes(&png(&image), Kind::Picture, &options).unwrap().model;
    assert_eq!(model.dots.len(), 9);
    let top = model.dots.iter().find(|dot| dot.color == [1, 0, 9, 255]).unwrap();
    assert_eq!(top.position, [-0.25, 0.5, 0.0], "la première ligne est en haut");
    assert_eq!(top.shape, Shape::Square.id());
}

#[test]
fn une_carte_de_hauteur_devient_un_terrain() {
    let image = image::ImageBuffer::from_fn(33, 17, |x, _| Luma([(x * 2047) as u16]));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png).unwrap();
    let options = Options { cell: 1.0, height: 16.0, ..Options::default() };
    let model = import_bytes(bytes.get_ref(), Kind::Heights, &options).unwrap().model;
    assert_eq!(model.dots.len(), 33 * 17);
    let expected = Vec3::new(-0.5, 1.0, 0.0).normalize();
    for dot in &model.dots {
        let [x, y, _] = dot.position;
        assert!((y - (x + 16.0) * 0.5).abs() < 0.01, "{x} {y}");
        if x.abs() < 14.0 {
            assert!(Vec3::from(dot.normal().unwrap()).distance(expected) < 0.01);
        }
    }
    let finer = Options { density: Some(Density::Spacing(0.25)), ..options };
    let model = import_bytes(bytes.get_ref(), Kind::Heights, &finer).unwrap().model;
    assert_eq!(model.dots.len(), 129 * 65);
}

fn chunk(name: &[u8; 4], own: &[u8], children: &[u8]) -> Vec<u8> {
    let mut bytes = name.to_vec();
    bytes.extend((own.len() as i32).to_le_bytes());
    bytes.extend((children.len() as i32).to_le_bytes());
    bytes.extend(own);
    bytes.extend(children);
    bytes
}

fn ints(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn attributes(pairs: &[(&str, &str)]) -> Vec<u8> {
    let mut bytes = ints(&[pairs.len() as i32]);
    for text in pairs.iter().flat_map(|(name, value)| [name, value]) {
        bytes.extend(ints(&[text.len() as i32]));
        bytes.extend(text.as_bytes());
    }
    bytes
}

/// Deux barres de trois voxels, dont une tournée d'un quart de tour et déplacée.
fn vox() -> Vec<u8> {
    let mut content = chunk(b"SIZE", &ints(&[3, 1, 1]), &[]);
    let voxels: Vec<u8> = [ints(&[3]), vec![0, 0, 0, 1, 1, 0, 0, 2, 2, 0, 0, 2]].concat();
    content.extend(chunk(b"XYZI", &voxels, &[]));
    let mover = |index: i32, child: i32, frame: &[(&str, &str)]| {
        let own = [ints(&[index]), attributes(&[]), ints(&[child, -1, 0, 1]), attributes(frame)];
        chunk(b"nTRN", &own.concat(), &[])
    };
    content.extend(mover(0, 1, &[]));
    content.extend(chunk(b"nGRP", &[ints(&[1]), attributes(&[]), ints(&[2, 2, 4])].concat(), &[]));
    content.extend(mover(2, 3, &[]));
    let shape = |index: i32| {
        chunk(
            b"nSHP",
            &[ints(&[index]), attributes(&[]), ints(&[1, 0]), attributes(&[])].concat(),
            &[],
        )
    };
    content.extend(shape(3));
    content.extend(mover(4, 5, &[("_t", "10 0 5"), ("_r", "33")]));
    content.extend(shape(5));
    let mut colors = vec![0u8; 1024];
    colors[..8].copy_from_slice(&[255, 0, 0, 255, 0, 255, 0, 255]);
    content.extend(chunk(b"RGBA", &colors, &[]));
    let glow = attributes(&[("_type", "_emit"), ("_emit", "0.5"), ("_flux", "1")]);
    content.extend(chunk(b"MATL", &[ints(&[2]), glow].concat(), &[]));
    [b"VOX ".to_vec(), ints(&[150]), chunk(b"MAIN", &[], &content)].concat()
}

#[test]
fn un_volume_garde_sa_grille_et_ses_placements() {
    let options = Options { cell: 1.0, ..Options::default() };
    let model = import_bytes(&vox(), Kind::Voxels, &options).unwrap().model;
    let mut cells: Vec<(IVec3, [u8; 4])> = (model.dots.iter())
        .map(|dot| (Vec3::from(dot.position).floor().as_ivec3(), dot.color))
        .collect();
    cells.sort_by_key(|(cell, _)| cell.to_array());
    let (red, green) = ([255, 0, 0, 255], [0, 255, 0, 255]);
    let expected = [
        (IVec3::new(-1, 0, -1), red),
        (IVec3::new(0, 0, -1), green),
        (IVec3::new(1, 0, -1), green),
        (IVec3::new(10, 5, -1), red),
        (IVec3::new(10, 5, 0), green),
        (IVec3::new(10, 5, 1), green),
    ];
    assert_eq!(cells, expected);
    let glowing = model.dots.iter().find(|dot| dot.color == green).unwrap();
    assert!((model.materials[usize::from(glowing.material)].emission - 2.0).abs() < 1.0e-6);
    assert_eq!(model.dots[0].shape, Shape::Cube.id());
}

#[test]
fn une_scene_de_voxels_qui_boucle_est_refusee() {
    let shape = [ints(&[1]), attributes(&[]), ints(&[2, 0, 0])].concat();
    let mover = [ints(&[0]), attributes(&[]), ints(&[1, -1, 0, 0])].concat();
    let content = [chunk(b"nTRN", &mover, &[]), chunk(b"nGRP", &shape, &[])].concat();
    let bytes = [b"VOX ".to_vec(), ints(&[150]), chunk(b"MAIN", &[], &content)].concat();
    let result = import_bytes(&bytes, Kind::Voxels, &Options::default());
    assert!(matches!(result, Err(ImportError::Limit { .. })), "{result:?}");
}

#[test]
fn un_volume_de_taille_absurde_est_refuse() {
    for size in [i32::MAX, 257, -1] {
        let content = chunk(b"SIZE", &ints(&[size, 1, 1]), &[]);
        let bytes = [b"VOX ".to_vec(), ints(&[150]), chunk(b"MAIN", &[], &content)].concat();
        let result = import_bytes(&bytes, Kind::Voxels, &Options::default());
        assert!(matches!(result, Err(ImportError::Invalid(_))), "{size} : {result:?}");
    }
}

/// Un bras de deux pièces : la seconde, portée par la première, tourne autour de son attache.
fn glb() -> Vec<u8> {
    let quad: [f32; 12] = [-0.5, 0.0, 0.0, 0.5, 0.0, 0.0, 0.5, 1.0, 0.0, -0.5, 1.0, 0.0];
    let normals: [f32; 12] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let floats = |values: &[f32]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let mut data = [floats(&quad), floats(&normals)].concat();
    data.extend([0u16, 1, 2, 0, 2, 3].iter().flat_map(|v| v.to_le_bytes()));
    data.extend(floats(&[0.0, 1.0]));
    data.extend(floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, half, half]));
    let json = r#"{
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [
            { "name": "bras", "mesh": 0, "children": [1], "translation": [0, 0, 3] },
            { "name": "avant-bras", "mesh": 0, "translation": [0, 1, 0], "scale": [2, 2, 2] }
        ],
        "meshes": [{ "primitives": [
            { "attributes": { "POSITION": 0, "NORMAL": 1 }, "indices": 2, "material": 0 }
        ] }],
        "materials": [{
            "name": "cuivre", "doubleSided": true, "emissiveFactor": [0, 1, 0],
            "pbrMetallicRoughness": {
                "baseColorFactor": [0.5, 0, 0, 1], "metallicFactor": 1, "roughnessFactor": 0.4
            }
        }],
        "animations": [{
            "name": "plier",
            "channels": [{ "sampler": 0, "target": { "node": 1, "path": "rotation" } }],
            "samplers": [{ "input": 3, "output": 4, "interpolation": "LINEAR" }]
        }],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3", "min": [-0.5, 0, 0], "max": [0.5, 1, 0] },
            { "bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC3" },
            { "bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR" },
            { "bufferView": 3, "componentType": 5126, "count": 2, "type": "SCALAR", "min": [0], "max": [1] },
            { "bufferView": 4, "componentType": 5126, "count": 2, "type": "VEC4" }
        ],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 48 },
            { "buffer": 0, "byteOffset": 48, "byteLength": 48 },
            { "buffer": 0, "byteOffset": 96, "byteLength": 12 },
            { "buffer": 0, "byteOffset": 108, "byteLength": 8 },
            { "buffer": 0, "byteOffset": 116, "byteLength": 32 }
        ],
        "buffers": [{ "byteLength": 148 }]
    }"#;
    pack_glb(json, &data)
}

fn pack_glb(json: &str, data: &[u8]) -> Vec<u8> {
    let mut json = json.as_bytes().to_vec();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut data = data.to_vec();
    data.resize(data.len().next_multiple_of(4), 0);
    let total = 12 + 8 + json.len() + 8 + data.len();
    let word = |value: usize| (value as u32).to_le_bytes();
    let mut bytes = b"glTF".to_vec();
    bytes.extend([word(2), word(total), word(json.len())].concat());
    bytes.extend(b"JSON");
    bytes.extend(json);
    bytes.extend(word(data.len()));
    bytes.extend(b"BIN\0");
    bytes.extend(data);
    bytes
}

#[test]
fn un_gltf_garde_ses_pieces_ses_matieres_et_ses_animations() {
    let model = import_bytes(&glb(), Kind::Gltf, &spaced(0.02)).unwrap().model;
    let names: Vec<&str> = model.groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["racine", "bras", "avant-bras"]);
    assert_eq!((model.groups[2].parent, model.groups[2].pivot), (Some(1), [0.0, 1.0, 3.0]));
    let material = &model.materials[usize::from(model.dots[0].material)];
    assert_eq!((material.name.as_str(), material.solid), ("cuivre", false));
    assert!(material.metallic == 1.0 && (material.roughness - 0.4).abs() < 0.04);
    assert!((material.emission - 1.0).abs() < 1.0e-6);
    assert_eq!(model.dots[0].color, [0, 255, 0, 255], "la lumière émise l'emporte");

    let fore: Vec<&Dot> = model.dots.iter().filter(|dot| dot.group == 2).collect();
    let share = fore.len() as f32 / model.dots.len() as f32;
    assert!((share - 0.8).abs() < 0.03, "quatre fois plus grand : {share}");
    let clip = &model.clips[0];
    assert_eq!((clip.name.as_str(), clip.duration), ("plier", 1.0));
    let mut joints = rest_joints(&model.groups);
    // Juste avant la fin : une animation en boucle revient au début à l'instant final.
    sample_clip(clip, 0.999_999, &mut joints);
    let matrices = pose_matrices(&model.groups, &joints);
    for dot in fore {
        let rest = Vec3::from(dot.position);
        let moved = matrices[2].transform_point3(rest);
        // Un quart de tour autour de l'attache, dans le plan de la pièce.
        let expected = Vec3::new(-(rest.y - 1.0), 1.0 + rest.x, 3.0);
        assert!(moved.distance(expected) < 1.0e-3, "{rest} va en {moved}, pas {expected}");
    }
}

#[test]
fn l_axe_vertical_l_echelle_et_le_sol_se_reglent() {
    let options = Options { scale: 0.5, ground: true, ..spaced(0.05) };
    let height = |up: Up| {
        let options = Options { up, ..options.clone() };
        let model = import_bytes(CUBE.as_bytes(), Kind::Obj, &options).unwrap().model;
        let bounds = model.bounds().unwrap();
        assert!(bounds.min[1].abs() < 1.0e-5);
        assert!((bounds.min[0] + bounds.max[0]).abs() < 1.0e-5);
        let plate = model.dots.iter().filter(|dot| dot.group == 2);
        let middle = plate.clone().map(|dot| dot.position[1]).sum::<f32>() / plate.count() as f32;
        (bounds.max[1], middle)
    };
    // La plaque est à mi-hauteur du cube. Avec Z vers le haut, elle descend plus bas que lui.
    let (y, z, down) = (height(Up::Y), height(Up::Z), height(Up::MinusY));
    assert!((y.0 - 1.0).abs() < 0.02 && (y.1 - 0.5).abs() < 0.02, "{y:?}");
    assert!((down.0 - 1.0).abs() < 0.02 && (down.1 - 0.5).abs() < 0.02, "{down:?}");
    assert!((z.0 - 1.5).abs() < 0.06 && z.1 < 0.8, "{z:?}");
}

#[test]
fn un_volume_creux_perd_ses_voxels_enterres() {
    let mut content = chunk(b"SIZE", &ints(&[5, 5, 5]), &[]);
    let mut voxels = ints(&[125]);
    voxels.extend((0..125u8).flat_map(|i| [i % 5, i / 5 % 5, i / 25, 1]));
    content.extend(chunk(b"XYZI", &voxels, &[]));
    let bytes = [b"VOX ".to_vec(), ints(&[150]), chunk(b"MAIN", &[], &content)].concat();
    let count = |hollow: bool| {
        let options = Options { hollow, ..Options::default() };
        import_bytes(&bytes, Kind::Voxels, &options).unwrap().model.dots.len()
    };
    assert_eq!((count(false), count(true)), (125, 125 - 27));
}

#[test]
fn les_limites_sont_verifiees_avant_de_creer_les_points() {
    let limits = Limits { max_dots: 1000, ..Limits::default() };
    let options = Options { limits, ..spaced(0.001) };
    let result = import_bytes(CUBE.as_bytes(), Kind::Obj, &options);
    assert!(matches!(result, Err(ImportError::Limit { max: 1000, .. })), "{result:?}");
    let huge = "ply\nformat binary_little_endian 1.0\nelement vertex 4000000000\n\
                property float x\nproperty float y\nproperty float z\nend_header\n";
    let result = import_bytes(huge.as_bytes(), Kind::Ply, &Options::default());
    assert!(matches!(result, Err(ImportError::Limit { .. })), "{result:?}");
}

#[test]
fn des_aiguilles_immenses_ne_saturent_pas_la_memoire() {
    let mut text = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n".to_owned();
    for row in 0..1000 {
        text += &format!("v 0 {row} 1\nv 100000 {row} 1\nv 0 {row}.0001 1\nf -3 -2 -1\n");
    }
    let options = Options { density: Some(Density::Spacing(0.5)), ..Options::default() };
    let imported = import_bytes(text.as_bytes(), Kind::Obj, &options).unwrap();
    assert!(imported.model.dots.len() < 300_000, "{}", imported.model.dots.len());
}

#[test]
fn le_format_se_deduit_de_l_extension() {
    let workspace = Workspace::new("kind");
    let path = workspace.write("bras.GLB", glb());
    assert!(!load(&path, &spaced(0.1)).dots.is_empty());
    let path = workspace.write("bras.inconnu", glb());
    assert!(matches!(import(&path, &spaced(0.1)), Err(ImportError::UnknownFormat)));
    assert!(import_as(&path, Kind::Gltf, &spaced(0.1)).is_ok());
}

/// Un fichier abîmé donne une erreur ou un modèle valide, jamais une panique ni un blocage.
#[test]
fn aucun_fichier_abime_ne_fait_paniquer() {
    let mut rng = Rng::new(17);
    let points: Vec<(Vec3, [u8; 3])> = (0..30).map(|_| (rng.direction(), [1, 2, 3])).collect();
    let small = RgbaImage::from_fn(5, 5, |x, y| Rgba([x as u8 * 50, y as u8 * 50, 9, 255]));
    let mesh = "ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\n\
                property float z\nelement face 1\nproperty list uchar int vertex_indices\n\
                end_header\n0 0 0\n1 0 0\n1 1 0\n0 1 0\n4 0 1 2 3\n";
    let seeds: Vec<(Kind, Vec<u8>)> = vec![
        (Kind::Obj, CUBE.into()),
        (Kind::Ply, cloud_ply("ascii", &points)),
        (Kind::Ply, cloud_ply("binary_little_endian", &points)),
        (Kind::Ply, mesh.into()),
        (Kind::Text, "0 0 0 1 2 3\n4 5 6 7 8 9\n1 1 1 2 2 2\n".into()),
        (Kind::Voxels, vox()),
        (Kind::Gltf, glb()),
        (Kind::Gltf, skinned_gltf().into()),
        (Kind::Picture, png(&small)),
        (Kind::Heights, png(&small)),
    ];
    let limits = Limits { max_dots: 5000, ..Limits::untrusted() };
    let options = Options { limits, density: Some(Density::Count(500)), ..Options::default() };
    let mut accepted = 0;
    for (kind, seed) in seeds {
        for _ in 0..600 {
            let mut bytes = seed.clone();
            for _ in 0..1 + rng.below(4) {
                let at = rng.below(bytes.len() as u32) as usize;
                match rng.below(5) {
                    0 => bytes.truncate(at.max(1)),
                    1 => bytes[at] = rng.below(256) as u8,
                    2 => bytes[at] ^= 1 << rng.below(8),
                    3 => bytes.insert(at, b"0123456789-. {}\xff\x00"[rng.below(17) as usize]),
                    _ => drop(bytes.remove(at)),
                }
                if bytes.is_empty() {
                    bytes.push(0);
                }
            }
            if let Ok(imported) = import_bytes(&bytes, kind, &options) {
                imported.model.validate(&options.limits).unwrap();
                accepted += 1;
            }
        }
    }
    assert!(accepted > 500, "{accepted}");
}

fn base64(bytes: &[u8]) -> String {
    const SYMBOLS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let word = chunk.iter().fold(0u32, |word, byte| word << 8 | u32::from(*byte));
        let word = word << (8 * (3 - chunk.len()));
        for symbol in 0..=chunk.len() {
            text.push(SYMBOLS[(word >> (18 - 6 * symbol) & 63) as usize] as char);
        }
    }
    text.extend(std::iter::repeat_n('=', (3 - bytes.len() % 3) % 3));
    text
}

/// Un ruban de huit triangles porté par deux os, avec une texture percée, dans un seul fichier.
fn skinned_gltf() -> String {
    let mut data: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut push = |bytes: Vec<u8>| {
        views.push(format!(
            r#"{{ "buffer": 0, "byteOffset": {}, "byteLength": {} }}"#,
            data.len(),
            bytes.len()
        ));
        data.extend(&bytes);
        data.resize(data.len().next_multiple_of(4), 0);
    };
    let floats = |values: &[f32]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let rows: Vec<f32> = (0..5).map(|row| row as f32 * 0.5).collect();
    let corners = rows.iter().flat_map(|y| [[-0.5, *y, 0.0], [0.5, *y, 0.0]]);
    push(floats(&corners.flatten().collect::<Vec<f32>>()));
    let uvs = rows.iter().flat_map(|y| [[0.0, 1.0 - y / 2.0], [1.0, 1.0 - y / 2.0]]);
    let uvs: Vec<u8> =
        uvs.flatten().flat_map(|v: f32| ((v * 65_535.0) as u16).to_le_bytes()).collect();
    push(uvs);
    push((0..10u8).flat_map(|index| [index / 6, 0, 0, 0]).collect());
    push(floats(&[1.0, 0.0, 0.0, 0.0].repeat(10)));
    let mut inverse = [0.0f32; 32];
    for (index, value) in [(0, 1.0), (5, 1.0), (10, 1.0), (15, 1.0), (13, -5.0)] {
        inverse[index] = value;
    }
    inverse[16..].copy_from_slice(&[
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -6.0, 0.0, 1.0,
    ]);
    push(floats(&inverse));
    push(floats(&[0.0, 0.5, 1.0]));
    // Courbe cubique : tangente d'entrée, valeur, tangente de sortie.
    let mut heights = vec![0.0; 27];
    (heights[4], heights[13], heights[22]) = (1.0, 2.0, 1.0);
    push(floats(&heights));
    push(vec![9]);
    push(floats(&[0.5, 2.0, 0.0]));
    let hole = RgbaImage::from_fn(16, 16, |x, _| Rgba([200, 100, 50, if x < 8 { 0 } else { 255 }]));
    push(png(&hole));
    format!(
        r#"{{
        "asset": {{ "version": "2.0" }},
        "extensionsRequired": ["KHR_materials_unlit"],
        "nodes": [
            {{ "mesh": 0, "skin": 0, "translation": [100, 0, 0] }},
            {{ "name": "bas", "translation": [0, 5, 0], "children": [2] }},
            {{ "name": "haut", "translation": [0, 1, 0] }}
        ],
        "scenes": [{{ "nodes": [0, 1] }}],
        "meshes": [{{ "primitives": [{{
            "mode": 5, "material": 0,
            "attributes": {{ "POSITION": 0, "TEXCOORD_0": 1, "JOINTS_0": 2, "WEIGHTS_0": 3 }}
        }}, {{ "mode": 0, "attributes": {{ "POSITION": 0 }} }}] }}],
        "skins": [{{ "joints": [1, 2], "inverseBindMatrices": 4 }}],
        "materials": [{{
            "alphaMode": "MASK", "extensions": {{ "KHR_materials_unlit": {{}} }},
            "normalTexture": {{ "index": 0, "scale": 0.5 }},
            "pbrMetallicRoughness": {{ "baseColorTexture": {{ "index": 0 }} }}
        }}],
        "textures": [{{ "source": 0, "sampler": 0 }}],
        "samplers": [{{ "wrapS": 33071, "wrapT": 33071 }}],
        "images": [{{ "bufferView": 9 }}],
        "animations": [{{
            "channels": [
                {{ "sampler": 0, "target": {{ "node": 2, "path": "translation" }} }},
                {{ "sampler": 0, "target": {{ "node": 0, "path": "weights" }} }}
            ],
            "samplers": [{{ "input": 5, "output": 6, "interpolation": "CUBICSPLINE" }}]
        }}],
        "accessors": [
            {{ "bufferView": 0, "componentType": 5126, "count": 10, "type": "VEC3",
               "sparse": {{ "count": 1, "indices": {{ "bufferView": 7, "componentType": 5121 }},
                            "values": {{ "bufferView": 8 }} }} }},
            {{ "bufferView": 1, "componentType": 5123, "normalized": true, "count": 10, "type": "VEC2" }},
            {{ "bufferView": 2, "componentType": 5121, "count": 10, "type": "VEC4" }},
            {{ "bufferView": 3, "componentType": 5126, "count": 10, "type": "VEC4" }},
            {{ "bufferView": 4, "componentType": 5126, "count": 2, "type": "MAT4" }},
            {{ "bufferView": 5, "componentType": 5126, "count": 3, "type": "SCALAR" }},
            {{ "bufferView": 6, "componentType": 5126, "count": 9, "type": "VEC3" }}
        ],
        "bufferViews": [{}],
        "buffers": [{{ "byteLength": {}, "uri": "data:application/octet-stream;base64,{}" }}]
    }}"#,
        views.join(", "),
        data.len(),
        base64(&data)
    )
}

#[test]
fn un_gltf_articule_se_lit_dans_un_seul_fichier() {
    let imported = import_bytes(skinned_gltf().as_bytes(), Kind::Gltf, &spaced(0.02)).unwrap();
    let expected = ["1 tracés de points ou de lignes ignorés", "déformations de surface ignorées"];
    assert_eq!(imported.warnings, expected);
    let model = imported.model;
    let names: Vec<&str> = model.groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["racine", "bas", "haut"]);
    // La place du maillage ne compte pas : ses os décident. La moitié gauche est percée.
    let bounds = model.bounds().unwrap();
    assert!(bounds.min[0] > -0.03 && bounds.max[0] < 0.55, "{bounds:?}");
    assert!(bounds.min[1].abs() < 0.05 && (bounds.max[1] - 2.0).abs() < 0.05, "{bounds:?}");
    assert_eq!(model.dots[0].color, [200, 100, 50, 255]);
    assert!(!model.materials[usize::from(model.dots[0].material)].lit);
    for dot in &model.dots {
        let height = dot.position[1];
        assert!(dot.group == if height < 1.25 { 1 } else { 2 }, "{height} {}", dot.group);
    }

    let clip = &model.clips[0];
    assert_eq!((clip.name.as_str(), clip.tracks.len()), ("animation 1", 1));
    let mut joints = rest_joints(&model.groups);
    for (time, height) in [(0.0, 0.0), (0.5, 1.0), (0.25, 0.5), (0.75, 0.5)] {
        sample_clip(clip, time, &mut joints);
        let moved = pose_matrices(&model.groups, &joints)[2].transform_point3(Vec3::ZERO);
        assert!(moved.distance(Vec3::Y * height) < 1.0e-4, "{time} : {moved}");
    }
}

#[test]
fn un_gltf_qui_exige_une_extension_inconnue_est_refuse() {
    let text = skinned_gltf().replace("KHR_materials_unlit\"]", "KHR_draco_mesh_compression\"]");
    let result = import_bytes(text.as_bytes(), Kind::Gltf, &spaced(0.1));
    assert!(matches!(&result, Err(ImportError::Extension(name)) if name.contains("draco")));
}

#[test]
fn des_noeuds_qui_bouclent_sont_refuses() {
    for (from, to) in [
        (r#""translation": [0, 1, 0] }"#, r#""translation": [0, 1, 0], "children": [1] }"#),
        (r#""children": [2]"#, r#""children": [2, 2]"#),
        (r#""children": [2]"#, r#""children": [7]"#),
        (r#""joints": [1, 2]"#, r#""joints": [1, 8]"#),
        (r#""count": 9"#, r#""count": 99999999999"#),
        (r#""buffer": 0"#, r#""buffer": 3"#),
    ] {
        let text = skinned_gltf();
        assert!(text.contains(from), "{from}");
        let result = import_bytes(text.replace(from, to).as_bytes(), Kind::Gltf, &spaced(0.1));
        assert!(result.is_err(), "{to}");
    }
}

#[test]
fn un_dessin_devient_une_police() {
    let disc = |color: [u8; 4], back: [u8; 4]| {
        RgbaImage::from_fn(200, 100, |x, y| {
            let place = Vec3::new(x as f32 - 99.5, y as f32 - 49.5, 0.0);
            Rgba(if place.length() < 40.0 { color } else { back })
        })
    };
    let drawings = [disc([9, 9, 9, 255], [255; 4]), disc([250, 200, 9, 255], [250, 200, 9, 0])];
    for drawing in drawings {
        let shape = read_shape(&png(&drawing), "pastille").unwrap();
        assert_eq!((shape.name.as_str(), shape.field.len()), ("pastille", 64 * 64));
        for (index, value) in shape.field.iter().enumerate() {
            let place =
                Vec3::new((index % 64) as f32 - 31.5, (index / 64) as f32 - 31.5, 0.0) / 32.0;
            // Le disque occupe 0,4 fois la demi-largeur de l'image.
            let expected = (128.0 + (0.4 - place.length()) * 255.0).clamp(0.0, 255.0);
            assert!((f32::from(*value) - expected).abs() < 3.0, "{place} : {value} {expected}");
        }
    }
    let blank = RgbaImage::from_pixel(8, 8, Rgba([255; 4]));
    assert!(read_shape(&png(&blank), "vide").is_err());
}

#[test]
fn une_carte_de_normales_incline_les_points() {
    let workspace = Workspace::new("relief");
    let encoded = |slope: Vec3| {
        let [x, y, z] = ((slope.normalize() * 0.5 + 0.5) * 255.0).round().to_array();
        png(&RgbaImage::from_pixel(8, 8, Rgba([x as u8, y as u8, z as u8, 255])))
    };
    workspace.write("doux.png", encoded(Vec3::new(0.3, 0.2, 0.9)));
    workspace.write("raide.png", encoded(Vec3::new(-0.9, 0.0, 0.1)));
    workspace.write("mur.mtl", "newmtl doux\nnorm doux.png\nnewmtl raide\nnorm raide.png\n");
    let path = workspace.write(
        "mur.obj",
        "mtllib mur.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
         usemtl doux\nf 1/1 2/2 3/3 4/4\nv 5 0 0\nv 5 0 -1\nv 5 1 -1\nv 5 1 0\n\
         usemtl raide\nf 5/1 6/2 7/3 8/4\n",
    );
    let model = load(&path, &spaced(0.05));
    let (gentle, steep): (Vec<&Dot>, Vec<&Dot>) =
        model.dots.iter().partition(|dot| dot.position[0] < 2.0);
    for dot in gentle {
        let normal = Vec3::from(dot.normal().unwrap());
        assert!(normal.distance(Vec3::new(0.3, 0.2, 0.9).normalize()) < 0.02, "{normal}");
    }
    // Sur le second mur, l'axe horizontal de l'image part vers -Z.
    for dot in steep {
        let normal = Vec3::from(dot.normal().unwrap());
        assert!(normal.z > 0.5 && (0.8..0.85).contains(&normal.x), "inclinaison bornée : {normal}");
    }
}
