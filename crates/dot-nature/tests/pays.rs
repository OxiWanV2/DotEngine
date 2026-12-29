#![allow(clippy::unwrap_used)]

use dot_format::{Dot, Limits, Material, Model};
use dot_nature::{Land, MERGED, Plant, Soil, TileKey, Turf, Water, glyphs, plants, relief};
use glam::{DVec2, DVec3, Vec3};

const WATER: f64 = -1.5;

fn hill(place: DVec2) -> f64 {
    f64::from(relief::rolling(place / 60.0, 4, 3)) * 14.0
}

/// Collines, mares et rochers, assez petites pour être fabriquées vite.
fn hills() -> Land {
    let soil = |spot: &dot_nature::Spot| Soil {
        material: u8::from(spot.slope() > 0.2),
        color: [70, 110, 40],
        grass: 1.0 - spot.slope() * 3.0,
    };
    let rocks = vec![plants::rock(5.0, [120; 3], 1), plants::rock(7.0, [90; 3], 2)];
    let land = Land::new(hill, vec![Material::new("terre"), Material::new("roche")], soil);
    land.with_turf(Turf::grass(vec![glyphs::tuft(5, 0.06, 1)], 1.5, [0.3, 0.6]))
        .with_plant(Plant::new(rocks, 0.002, |_, _| 0.8).leaning(1.0, 0.2))
        .with_water(Water::at(WATER))
        .with_spacing(0.25)
}

fn key(level: u8, x: i32, z: i32) -> TileKey {
    TileKey { level, x, z }
}

fn assert_sound(model: &Model, name: &str) {
    model.validate(&Limits::default()).unwrap_or_else(|error| panic!("{name} : {error}"));
    let Some(tree) = &model.tree else { return };
    let mut seen = 0;
    for node in &tree.nodes {
        let low = Vec3::from(node.min) - 1.0e-3;
        let high = low + node.size + 2.0e-3;
        for dot in &model.dots[node.dots()] {
            let place = Vec3::from(dot.position);
            assert!(place.cmpge(low).all() && place.cmple(high).all(), "{name} : {place}");
            seen += 1;
        }
        assert!(node.lod.is_sorted() && node.lod.last() == Some(&node.count), "{name}");
    }
    assert_eq!(seen, model.dots.len(), "{name} : chaque point est dans un nœud");
}

#[test]
fn chaque_carre_est_un_modele_valide() {
    let land = hills();
    for level in 0..=5 {
        let tile = land.tile(key(level, -1, 0));
        assert_sound(&tile.ground, &format!("sol {level}"));
        for (name, part) in [("couvert", &tile.cover), ("eau", &tile.water)] {
            if let Some(part) = part {
                assert!(!part.dots.is_empty());
                assert_sound(part, &format!("{name} {level}"));
            }
        }
    }
}

#[test]
fn un_paysage_se_refait_a_l_identique() {
    let (land, again) = (hills(), hills());
    for key in [key(0, 3, -2), key(3, 0, -1)] {
        let (first, second) = (land.tile(key), again.tile(key));
        assert_eq!(first.ground, second.ground);
        assert_eq!(first.cover, second.cover);
        assert_eq!(first.water, second.water);
    }
    assert_eq!(land.rooted(key(2, 0, 0)), again.rooted(key(2, 0, 0)));
}

/// Écart entre un endroit et le bord du point le plus proche, positif s'il n'est pas couvert.
fn bareness(dots: &[&Dot], place: DVec2) -> f64 {
    let gap = |dot: &&Dot| {
        let there = DVec2::new(dot.position[0].into(), dot.position[2].into());
        there.distance(place) - f64::from(dot.size) * 0.5
    };
    dots.iter().map(gap).fold(f64::MAX, f64::min)
}

#[test]
fn deux_carres_voisins_se_rejoignent_sans_fente() {
    let mut land = hills();
    land.water = None;
    // Un carré fin, son voisin aussi fin, et un voisin deux fois plus grossier.
    let side = land.side(0);
    for (left, right) in [(key(0, 0, 0), key(0, 1, 0)), (key(0, 1, 0), key(1, 1, 0))] {
        let seam = side * f64::from(left.x + 1);
        let (a, b) = (land.tile(left).ground, land.tile(right).ground);
        let near = |dot: &&Dot| (f64::from(dot.position[0]) - seam).abs() < 2.0;
        let dots: Vec<&Dot> = a.dots.iter().chain(&b.dots).filter(near).collect();
        assert!(dots.len() > 500);
        for index in 0..600 {
            let place = DVec2::new(
                seam + f64::from(index % 5 - 2) * 0.1,
                side * (0.01 + 0.98 * f64::from(index) / 600.0),
            );
            let bare = bareness(&dots, place);
            assert!(bare < 0.0, "sol nu de {bare} en {place}");
        }
    }
}

#[test]
fn une_plante_reste_a_sa_place_vue_de_loin() {
    let land = hills();
    let far = key(MERGED, 0, 0);
    let mut near: Vec<_> = far.children().into_iter().flat_map(|key| land.rooted(key)).collect();
    let mut whole = land.rooted(far);
    let order = |rooted: &dot_nature::Rooted| {
        let place = rooted.transform.position;
        ((place.x * 1000.0) as i64, (place.z * 1000.0) as i64)
    };
    near.sort_by_key(order);
    whole.sort_by_key(order);
    assert!(whole.len() > 100, "{}", whole.len());
    assert_eq!(near, whole);

    let cover = land.tile(far).cover.unwrap();
    // De loin, le sol est moins précis : au ras de l'eau, un rocher peut passer dessous.
    for rooted in whole.iter().filter(|rooted| rooted.transform.position.y > WATER + 1.0) {
        let place = rooted.transform.position;
        let reach = f64::from(rooted.transform.scale) * 5.0;
        let is_near = |dot: &&Dot| Vec3::from(dot.position).as_dvec3().distance(place) < reach;
        assert!(cover.dots.iter().any(|dot| is_near(&dot)), "rien en {place}");
    }
}

#[test]
fn rien_ne_pousse_sous_l_eau() {
    let land = hills();
    let tile = land.tile(key(1, 0, 0));
    let water = tile.water.unwrap();
    assert!(water.dots.iter().all(|dot| (f64::from(dot.position[1]) - WATER).abs() < 1.0e-3));
    for dot in &water.dots {
        let place = DVec2::new(dot.position[0].into(), dot.position[2].into());
        let around = (0..16).map(|index| {
            let way = DVec2::from_angle(f64::from(index) * 0.4) * f64::from(index % 4 + 1);
            hill(place + way)
        });
        let lowest = around.fold(hill(place), f64::min);
        assert!(lowest < WATER + 0.3, "de l'eau sur une colline en {place}");
    }
    let is_dry = |dot: &Dot| f64::from(dot.position[1]) > WATER - 0.4;
    assert!(tile.cover.unwrap().dots.iter().all(is_dry));
    assert!(land.rooted(key(2, 0, 0)).iter().all(|rooted| {
        let DVec3 { x, z, .. } = rooted.transform.position;
        hill(DVec2::new(x, z)) > WATER
    }));
}

#[test]
fn un_relief_absurde_ne_fait_rien_deborder() {
    let wild = |place: DVec2| match (place.x * 10.0) as i64 % 3 {
        0 => f64::NAN,
        1 => f64::INFINITY,
        _ => 1.0,
    };
    let land = Land::new(wild, vec![Material::new("terre")], |_| Soil::default());
    assert_sound(&land.tile(key(0, 0, 0)).ground, "relief absurde");
}

#[test]
fn une_falaise_annonce_l_ecart_reel_de_ses_points() {
    let slope = |steep: f64| {
        let soil = |_: &dot_nature::Spot| Soil { material: 0, color: [90; 3], grass: 0.0 };
        let land = Land::new(move |place| place.x * steep, vec![Material::new("roche")], soil);
        land.tile(key(0, 0, 0)).ground
    };
    let (flat, cliff) = (slope(0.0), slope(3.0));
    let nodes = |model: &Model| model.tree.clone().unwrap().nodes;
    let stretch = 10f32.sqrt().sqrt();
    for (flat, cliff) in nodes(&flat).iter().zip(nodes(&cliff)) {
        assert!((cliff.spacing / flat.spacing / stretch - 1.0).abs() < 0.01);
        assert!((cliff.finest / flat.finest / stretch - 1.0).abs() < 0.01);
    }
}
