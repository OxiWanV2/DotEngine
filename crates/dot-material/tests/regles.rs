#![allow(clippy::unwrap_used)]

use dot_core::pack::{pack_node, unpack};
use dot_core::rng::Rng;
use dot_core::voxel::voxel_model;
use dot_core::{Primitive, build_tree};
use dot_format::{Dot, Group, MAX_MATERIALS, Material, Model, Shape};
use dot_material::{
    Defaults, MAX_COST, MAX_SOURCE, Painted, Program, RuleError, Site, bake, flatten, library,
};
use glam::{IVec3, Vec3};

const DEFAULTS: Defaults =
    Defaults { roughness: 0.8, metallic: 0.0, emission: 0.0, translucency: 0.0 };

fn site(position: Vec3) -> Site {
    Site {
        position,
        normal: Vec3::Y,
        base: Vec3::splat(0.5),
        random: 0.25,
        curvature: 0.0,
        piece: 0.75,
        spot: Vec3::new(0.5, -0.5, 0.0),
    }
}

fn compile(source: &str) -> Program {
    Program::compile(source, &DEFAULTS).unwrap_or_else(|error| panic!("{error}\n{source}"))
}

fn paint(source: &str, position: Vec3) -> Painted {
    compile(source).paint(&site(position))
}

fn refuse(source: &str) -> RuleError {
    Program::compile(source, &DEFAULTS).unwrap_err()
}

#[test]
fn une_regle_vide_garde_les_reglages_de_la_matiere() {
    let painted = paint("  // rien\n", Vec3::ZERO);
    assert_eq!(painted.color, Vec3::splat(0.5));
    assert_eq!((painted.height, painted.size, painted.density), (0.0, 1.0, 1.0));
    assert_eq!((painted.roughness, painted.metallic), (0.8, 0.0));
}

#[test]
fn les_expressions_se_calculent_comme_prevu() {
    let cases = [
        ("1 + 2 * 3", 7.0),
        ("(1 + 2) * 3", 9.0),
        ("2 - 3 - 4", -5.0),
        ("8 / 2 / 2", 2.0),
        ("--2", 2.0),
        ("-p.x * 2", -4.0),
        ("p.z", 6.0),
        ("altitude", 4.0),
        ("slope", 0.0),
        ("random", 0.25),
        ("piece", 0.75),
        ("spot.x - spot.y", 1.0),
        ("length(vec(3, 4, 0))", 5.0),
        ("dot(p, vec(1, 0, 1))", 8.0),
        ("distance(p, vec(2, 4, 5))", 1.0),
        ("mod(-1, 3)", 2.0),
        ("fract(2.75)", 0.75),
        ("smoothstep(0, 1, 0.5)", 0.5),
        ("smoothstep(1, 0, 0.25)", 0.84375),
        ("mix(2, 4, 0.5)", 3.0),
        ("clamp(9, 0, 5)", 5.0),
        ("step(1, p.x)", 1.0),
        ("pow(2, 10) / 256", 4.0),
        ("#ff0000.r + #00f.b", 2.0),
        ("1 / 0 * 0", 0.0),
        ("sqrt(-1)", 0.0),
        ("1.5e1", 15.0),
        (".5", 0.5),
    ];
    for (source, expected) in cases {
        let height = paint(&format!("height = {source}"), Vec3::new(2.0, 4.0, 6.0)).height;
        assert!((height - expected).abs() < 1.0e-4, "{source} vaut {height}, pas {expected}");
    }
}

#[test]
fn une_couche_se_mele_selon_son_masque() {
    let source = "
        color = #000000
        roughness = 0.2
        layer p.x {
            let tone = 1
            color = #ffffff * tone
            layer 0.5 { roughness = 1.0 }
        }";
    let at = |x: f32| paint(source, Vec3::X * x);
    assert_eq!(at(0.0).color, Vec3::ZERO);
    assert_eq!(at(1.0).color, Vec3::ONE);
    assert!((at(0.25).color.x - 0.25).abs() < 1.0e-6);
    assert!((at(1.0).roughness - 0.6).abs() < 1.0e-6);
    assert_eq!(at(7.0).color, Vec3::ONE, "un masque est limité à un");
    assert_eq!(at(-7.0).color, Vec3::ZERO, "et à zéro");
}

#[test]
fn une_palette_passe_par_chacune_de_ses_couleurs() {
    for (t, expected) in [(0.0, "#ff0000"), (0.5, "#00ff00"), (1.0, "#0000ff"), (4.0, "#0000ff")] {
        let ramp = paint(&format!("color = ramp({t}, #ff0000, #00ff00, #0000ff)"), Vec3::ZERO);
        let solid = paint(&format!("color = {expected}"), Vec3::ZERO);
        assert!(ramp.color.distance(solid.color) < 1.0e-6, "{t} : {}", ramp.color);
    }
}

#[test]
fn les_erreurs_indiquent_leur_position() {
    let cases = [
        ("colour = #fff", 1, 1, "n'est pas une propriété"),
        ("color = #ffff", 1, 9, "couleur attendue"),
        ("\n  height = foo", 2, 12, "« foo » est inconnu"),
        ("height = noise(p, 2.5)", 1, 10, "octaves"),
        ("height = noise(p, p.x)", 1, 10, "octaves"),
        ("height = p", 1, 1, "attend un nombre"),
        ("height = (1 + 2", 1, 1, "« ) » attendu"),
        ("height = 1 + ", 1, 1, "valeur attendue"),
        ("layer p { }", 1, 1, "masque"),
        ("layer 1 { color = #fff", 1, 1, "instruction attendue"),
        ("let color = 1", 1, 5, "réservé"),
        ("let a = 1 layer 1 { let b = 2 } height = b", 1, 42, "inconnu"),
        ("height = sinus(1)", 1, 10, "n'existe pas"),
        ("height = sin(1, 2)", 1, 10, "arguments"),
        ("height = 1 @ 2", 1, 12, "inattendu"),
        ("height = p.w", 1, 12, "x, y ou z"),
        ("}", 1, 1, "instruction attendue"),
    ];
    for (source, line, column, part) in cases {
        let error = refuse(source);
        assert!(error.message.contains(part), "{source} : {error}");
        assert_eq!((error.line, error.column), (line, column), "{source} : {error}");
    }
}

#[test]
fn les_regles_trop_lourdes_sont_refusees() {
    let deep = format!("height = {}1{}", "(".repeat(500), ")".repeat(500));
    assert!(refuse(&deep).message.contains("imbriqués"));
    let long = " ".repeat(MAX_SOURCE + 1);
    assert!(refuse(&long).message.contains("octets"));
    let costly: String =
        (0..40).map(|i| format!("height = height + noise(p * {i}, 8)\n")).collect();
    assert!(refuse(&costly).message.contains("coûteuse"));
    let wide: String = (0..40).map(|i| format!("let a{i} = sin(p.x * {i})\n")).collect();
    let sum: Vec<String> = (0..40).rev().map(|i| format!("a{i}")).collect();
    let nested = sum.iter().skip(1).fold(sum[0].clone(), |all, name| format!("max({name}, {all})"));
    let error = refuse(&format!("{wide}height = {nested}"));
    assert!(error.message.contains("simultanées"), "{error}");
}

#[test]
fn les_calculs_identiques_ne_sont_faits_qu_une_fois() {
    let once = compile("height = cells(p * 3)").cost();
    let thrice = compile("height = cells(p * 3) + edges(p * 3) * patches(p * 3)").cost();
    assert!(thrice <= once + 4, "{once} puis {thrice}");
    let unused = compile("let x = noise(p, 8) height = 1").cost();
    assert!(unused <= 1, "une valeur inutilisée ne coûte rien : {unused}");
}

/// Assemble des règles au hasard, valides pour la plupart.
fn random_expression(rng: &mut Rng, depth: u32) -> String {
    let leaf = depth == 0 || rng.below(4) == 0;
    if leaf {
        return match rng.below(9) {
            0 => "p.x".into(),
            1 => "p.y".into(),
            2 => "n.z".into(),
            3 => "random".into(),
            4 => "curvature".into(),
            5 => "slope + piece * spot.x".into(),
            6 => "#48a.g".into(),
            _ => format!("{:.3}", rng.range(-4.0, 4.0)),
        };
    }
    let mut part = || random_expression(rng, depth - 1);
    let (a, b, c) = (part(), part(), part());
    match rng.below(20) {
        0 => format!("({a} + {b})"),
        1 => format!("({a} - {b})"),
        2 => format!("({a} * {b})"),
        3 => format!("({a} / {b})"),
        4 => format!("min({a}, {b})"),
        5 => format!("max({a}, {b})"),
        6 => format!("mix({a}, {b}, {c})"),
        7 => format!("smoothstep({a}, {b}, {c})"),
        8 => format!("noise(p * {a}, 2)"),
        9 => format!("ridges(vec({a}, {b}, {c}), 2)"),
        10 => format!("cells(p + {a})"),
        11 => format!("edges(p * {a})"),
        12 => format!("abs({a})"),
        13 => format!("fract({a})"),
        14 => format!("sqrt({a})"),
        15 => format!("pow({a}, {b})"),
        16 => format!("sin({a})"),
        17 => format!("mod({a}, {b})"),
        18 => format!("length(vec({a}, {b}, {c}))"),
        _ => format!("warp(p, {a}).y"),
    }
}

#[test]
fn aucune_regle_au_hasard_ne_sort_de_ses_bornes() {
    let mut rng = Rng::new(7);
    let (low, high) = (Vec3::new(-3.0, -1.0, -5.0), Vec3::new(4.0, 2.0, 5.0));
    let mut accepted = 0;
    for _ in 0..4000 {
        let source = format!(
            "height = {}\nsize = {}\ncolor = #336699 * {}\nlayer {} {{ emission = {} }}",
            random_expression(&mut rng, 4),
            random_expression(&mut rng, 2),
            random_expression(&mut rng, 2),
            random_expression(&mut rng, 2),
            random_expression(&mut rng, 2),
        );
        let Ok(program) = Program::compile(&source, &DEFAULTS) else {
            continue;
        };
        accepted += 1;
        assert!(program.cost() <= MAX_COST);
        let limit = program.max_height(low, high);
        let sites: [Site; 8] = std::array::from_fn(|_| {
            let place =
                |rng: &mut Rng| Vec3::from_array([0, 1, 2].map(|i| rng.range(low[i], high[i])));
            Site {
                position: place(&mut rng),
                normal: rng.direction(),
                base: Vec3::splat(rng.unit()),
                random: rng.unit(),
                curvature: rng.range(-1.0, 1.0),
                piece: rng.unit(),
                spot: rng.direction(),
            }
        });
        for (site, together) in sites.iter().zip(program.paint_many(&sites)) {
            let painted = program.paint(site);
            assert_eq!(painted, together, "un groupe se calcule comme chacun de ses points");
            let (height, alone) = (painted.height, program.height(site));
            assert!(height.abs() <= limit * 1.001 + 1.0e-4, "{height} dépasse {limit}\n{source}");
            assert!((height - alone).abs() <= height.abs() * 1.0e-4 + 1.0e-4, "{source}");
            assert!(painted.color.is_finite() && painted.size >= 0.05 && painted.emission >= 0.0);
        }
    }
    assert!(accepted > 3000, "{accepted} règles acceptées");
}

#[test]
fn aucun_texte_au_hasard_ne_fait_paniquer() {
    let pieces = [
        "let",
        "layer",
        "color",
        "height",
        "p",
        "n",
        ".",
        "x",
        "=",
        "(",
        ")",
        "{",
        "}",
        ",",
        "+",
        "-",
        "*",
        "/",
        "#fff",
        "#12",
        "1",
        ".5",
        "1e9",
        "noise",
        "ramp",
        "vec",
        "cells",
        "é",
        "«",
        "\n",
        "//",
        "a",
        "0x",
        "1e",
        "1..2",
        ";",
        "#",
        "#é",
        "999999999999999999999999999999999999999",
    ];
    let mut rng = Rng::new(11);
    for _ in 0..20_000 {
        let count = rng.below(24);
        let text: Vec<&str> =
            (0..count).map(|_| pieces[rng.below(pieces.len() as u32) as usize]).collect();
        let _ = Program::compile(&text.join(if rng.below(2) == 0 { " " } else { "" }), &DEFAULTS);
    }
}

#[test]
fn toute_la_bibliotheque_est_valide_et_variee() {
    for name in library::names() {
        let material = library::material(name).unwrap();
        let program = Program::compile(material.rule.as_ref().unwrap(), &(&material).into())
            .unwrap_or_else(|error| panic!("{name} : {error}"));
        assert!(program.max_height(Vec3::splat(-10.0), Vec3::splat(10.0)) < 0.5, "{name}");
        let mut rng = Rng::new(3);
        let (mut low, mut high) = (Vec3::ONE, Vec3::ZERO);
        for _ in 0..500 {
            let mut place = site(rng.direction() * 5.0);
            place.normal = rng.direction();
            place.random = rng.unit();
            place.piece = place.random;
            let color = program.paint(&place).color;
            (low, high) = (low.min(color), high.max(color));
        }
        assert!((high - low).max_element() > 0.05, "{name} est presque unie : {low} à {high}");
    }
}

fn ball(rule: &str) -> Model {
    let dots = Primitive::Sphere { radius: 1.0 }.sample(0.05, [200, 100, 50, 255], 1);
    let mut model = Model::from_dots(dots);
    model.materials[0].rule = Some(rule.into());
    model
}

#[test]
fn appliquer_une_regle_colore_et_deplace_les_points() {
    let model = ball("height = 0.2 layer step(0.5, n.y) { color = #ffffff roughness = 0.1 }");
    let baked = bake(&model).unwrap().unwrap();
    assert_eq!(baked.model.dots.len(), model.dots.len());
    assert_eq!(baked.model.materials.len(), 2);
    assert_eq!(baked.rule_of, [Some(0), Some(0)]);
    assert!((baked.rules[0].relief - 0.2).abs() < 1.0e-6);
    for (dot, before) in baked.model.dots.iter().zip(&model.dots) {
        let place = Vec3::from(dot.position);
        assert!((place.length() - 1.2).abs() < 1.0e-3);
        let snowy = before.normal().unwrap()[1] >= 0.5;
        assert_eq!(dot.color, if snowy { [255; 4] } else { [200, 100, 50, 255] });
        let roughness = baked.model.materials[usize::from(dot.material)].roughness;
        assert!((roughness - if snowy { 0.1 } else { 0.8 }).abs() < 0.02, "{roughness}");
        let tilt = Vec3::from(dot.normal().unwrap()).dot(place.normalize());
        assert!(tilt > 0.999, "une hauteur constante ne penche pas les normales");
    }
}

#[test]
fn le_relief_penche_les_normales() {
    let plane = Primitive::Plane { size: glam::Vec2::splat(2.0) }.sample(0.02, [255; 4], 1);
    let mut model = Model::from_dots(plane);
    model.materials[0].rule = Some("height = 0.5 * p.x".into());
    let baked = bake(&model).unwrap().unwrap().model;
    let expected = Vec3::new(-0.5, 1.0, 0.0).normalize();
    for dot in &baked.dots {
        assert!(Vec3::from(dot.normal().unwrap()).distance(expected) < 0.01);
    }
}

#[test]
fn aplatir_garde_les_couleurs_et_retire_les_regles() {
    let model = ball("height = 0.3 color = mix(#ff0000, #0000ff, step(0, p.y)) roughness = 0.4");
    let flat = flatten(model.clone()).unwrap();
    assert!(flat.materials.iter().all(|material| material.rule.is_none()));
    assert_eq!(flat.dots.len(), model.dots.len());
    for (dot, before) in flat.dots.iter().zip(&model.dots) {
        assert_eq!(dot.position, before.position, "de si loin, le relief ne se voit pas");
        let expected = if before.position[1] >= 0.0 { [0, 0, 255, 255] } else { [255, 0, 0, 255] };
        assert_eq!(dot.color, expected);
        let roughness = flat.materials[usize::from(dot.material)].roughness;
        assert!((roughness - 0.4).abs() < 0.02, "{roughness}");
    }
    assert!(flatten(ball("height = oups")).is_err());
}

#[test]
fn les_noeuds_contiennent_encore_les_points_deplaces() {
    let mut model = ball("height = 0.3 * noise(p * 4, 3) - 0.1");
    build_tree(&mut model);
    let baked = bake(&model).unwrap().unwrap().model;
    let tree = baked.tree.unwrap();
    for node in &tree.nodes {
        let low = Vec3::from(node.min) - 1.0e-4;
        let high = low + node.size + 2.0e-4;
        for dot in &baked.dots[node.dots()] {
            let place = Vec3::from(dot.position);
            assert!(place.cmpge(low).all() && place.cmple(high).all());
        }
    }
}

#[test]
fn le_nombre_de_surfaces_reste_limite() {
    let source =
        "roughness = noise(p * 9) metallic = noise(p * 7 + 3) emission = 20 * noise(p * 5)";
    let baked = bake(&ball(source)).unwrap().unwrap();
    assert!(baked.model.materials.len() <= MAX_MATERIALS);
    assert!(baked.model.materials.len() > 8);
    let last = baked.model.materials.len();
    assert!(baked.model.dots.iter().all(|dot| usize::from(dot.material) < last));
    let bright = baked.model.materials.iter().map(|m| m.emission).fold(0.0, f32::max);
    assert!(bright > 5.0, "{bright}");
}

#[test]
fn la_courbure_distingue_aretes_et_creux() {
    let mut dots = Vec::new();
    // Un V renversé puis un V : crête en x = 0, creux en x = 2.
    for x in 0..80 {
        for z in 0..40 {
            let (x, z) = (x as f32 * 0.05 - 1.0, z as f32 * 0.05);
            let (y, tilt) = if x < 0.0 || x > 2.0 { (x, -1.0) } else { (-x, 1.0) };
            let y = if x > 2.0 { x - 4.0 } else { y };
            let normal = Vec3::new(tilt, 1.0, 0.0).normalize();
            dots.push(Dot::new([x, y, z], 0.11, [128; 4]).with_normal(normal.into()));
        }
    }
    let mut model = Model::from_dots(dots);
    model.materials[0] =
        Material { rule: Some("color = #888 + curvature".into()), ..Material::new("v") };
    let baked = bake(&model).unwrap().unwrap().model;
    let shade = |x: f32| {
        let near = baked.dots.iter().filter(|dot| {
            (dot.position[0] - x).abs() < 0.03 && (0.5..1.5).contains(&dot.position[2])
        });
        let values: Vec<f32> = near.map(|dot| f32::from(dot.color[0])).collect();
        values.iter().sum::<f32>() / values.len() as f32
    };
    let (ridge, flat, hollow) = (shade(0.0), shade(1.0), shade(2.0));
    assert!(ridge > flat + 20.0 && hollow < flat - 20.0, "{ridge} {flat} {hollow}");
}

#[test]
fn une_erreur_nomme_la_matiere() {
    let mut model = ball("height = oups");
    model.materials[0].name = "caillou".into();
    let message = bake(&model).unwrap_err().to_string();
    assert!(message.contains("caillou") && message.contains("oups"), "{message}");
    model.materials[0].rule = None;
    assert!(bake(&model).unwrap().is_none());
}

#[test]
fn les_exemples_de_la_documentation_sont_valides() {
    let guide = include_str!("../../../docs/MATIERES.md");
    let examples: Vec<&str> =
        guide.split("```dotr\n").skip(1).filter_map(|rest| rest.split("```").next()).collect();
    assert!(examples.len() >= 4);
    for example in examples {
        compile(example);
    }
    for name in library::names() {
        assert!(guide.contains(&format!("`{name}`")), "« {name} » n'est pas documentée");
    }
}

fn cubes(rule: &str, cells: impl IntoIterator<Item = IVec3>) -> Model {
    let cells = cells.into_iter().map(|cell| (cell, [90, 90, 90, 255], 0));
    let mut model = voxel_model(0.5, cells);
    model.materials[0].rule = Some(rule.into());
    model
}

#[test]
fn un_cube_reste_en_place_et_prend_la_teinte_de_ses_faces_degagees() {
    let rule = "color = mix(#000000, #ffffff, step(0.5, n.y))\nheight = 0.2\nsize = 3";
    let model = cubes(rule, [IVec3::ZERO, IVec3::Y, IVec3::X]);
    let baked = bake(&model).unwrap().unwrap();
    for (before, after) in model.dots.iter().zip(&baked.model.dots) {
        assert_eq!((before.position, before.size), (after.position, after.size));
    }
    // Dans l'ordre : dessus caché, puis dessus dégagé parmi cinq faces.
    let tones: Vec<u8> = baked.model.dots.iter().map(|dot| dot.color[0]).collect();
    assert_eq!(tones, [0, 114, 114]);
    let open: Vec<u32> = baked.origins.iter().map(|one| one.faces.count_ones()).collect();
    assert_eq!(open, [4, 5, 5]);
}

#[test]
fn un_cube_perce_ne_cache_pas_ses_voisins() {
    let faces = |rule: &str| {
        let baked = bake(&cubes(rule, [IVec3::ZERO, IVec3::X])).unwrap().unwrap();
        (baked.origins[0].faces, baked.model.dots[0].color[3])
    };
    assert_eq!(faces("color = #ffffff"), (0b11_1110, 255));
    assert_eq!(faces("density = 0.5"), (0b11_1111, 128));
}

#[test]
fn une_vitre_garde_son_cadre_et_sa_couleur() {
    let pane = "
let side = abs(fract(vec(p.x, p.y, 0)) - 0.5)
let rim = step(0.43, max(side.x, side.y))
color = mix(#ff0000, #0000ff, rim)
density = rim";
    let baked = bake(&cubes(pane, [IVec3::ZERO])).unwrap().unwrap();
    let [red, _, blue, alpha] = baked.model.dots[0].color;
    assert!((20..200).contains(&alpha), "opacité moyenne : {alpha}");
    assert!(red < 5 && blue > 250, "le vide ne teinte pas le cadre : {red} {blue}");
}

#[test]
fn deux_groupes_qui_peuvent_s_ecarter_gardent_leur_face_commune() {
    let mut model = cubes("color = #ffffff", [IVec3::ZERO, IVec3::X, IVec3::X * 2]);
    model.groups.push(Group::new("porte"));
    model.dots[2].group = 1;
    let faces: Vec<u8> =
        bake(&model).unwrap().unwrap().origins.iter().map(|one| one.faces).collect();
    assert_eq!(faces, [0b11_1110, 0b11_0111, 0b11_1111]);
}

#[test]
fn les_cubes_gardent_leur_place_exacte_parmi_des_points_deplaces() {
    let mut model = cubes("height = 0.37", (0..9000).map(|i| IVec3::new(i % 90, 0, i / 90)));
    model.dots.extend(ball("").dots);
    build_tree(&mut model);
    let baked = bake(&model).unwrap().unwrap().model;
    for node in &baked.tree.as_ref().unwrap().nodes {
        let dots = &baked.dots[node.dots()];
        for (dot, packed) in dots.iter().zip(pack_node(node, dots, &mut Default::default())) {
            let is_cube = dot.shape == Shape::Cube.id();
            let gap = unpack(node, packed).position.distance(dot.position.into());
            assert!(!is_cube || gap == 0.0, "décalé de {gap}");
        }
    }
}

#[test]
fn un_noeud_minuscule_s_elargit_quand_meme() {
    let mut model = cubes("", [IVec3::ZERO]);
    model.dots.extend(ball("").dots);
    model.materials[0].rule = Some("height = 900 * p.x".into());
    build_tree(&mut model);
    for node in &mut model.tree.as_mut().unwrap().nodes {
        node.size = f32::from_bits(1);
    }
    let baked = bake(&model).unwrap().unwrap().model;
    assert!(baked.tree.unwrap().nodes.iter().all(|node| node.size > 1.0 && node.size.is_finite()));
}
