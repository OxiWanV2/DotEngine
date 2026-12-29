#![allow(clippy::unwrap_used)]

use dot_core::grid::PoissonSet;
use dot_core::noise::{cells, fbm, noise};
use dot_core::rng::Rng;
use dot_core::voxel::{Occupancy, voxel_model};
use dot_core::{PointIndex, Primitive, cell_radii, estimate_normals};
use dot_format::{Dot, Grid};
use glam::{IVec3, Vec2, Vec3};

const PRIMITIVES: [Primitive; 7] = [
    Primitive::Plane { size: Vec2::new(2.0, 1.0) },
    Primitive::Cuboid { size: Vec3::new(1.0, 0.5, 2.0) },
    Primitive::Sphere { radius: 0.8 },
    Primitive::Cylinder { radius: 0.5, height: 1.5 },
    Primitive::Cone { radius: 0.7, height: 1.2 },
    Primitive::Capsule { radius: 0.4, height: 1.0 },
    Primitive::Torus { radius: 0.9, tube: 0.3 },
];

fn area(primitive: Primitive) -> f32 {
    use std::f32::consts::{PI, TAU};
    match primitive {
        Primitive::Plane { size } => size.x * size.y,
        Primitive::Cuboid { size } => 2.0 * (size.x * size.y + size.y * size.z + size.z * size.x),
        Primitive::Sphere { radius } => 4.0 * PI * radius * radius,
        Primitive::Cylinder { radius, height } => TAU * radius * (height + radius),
        Primitive::Cone { radius, height } => PI * radius * (radius + radius.hypot(height)),
        Primitive::Capsule { radius, height } => TAU * radius * (height + 2.0 * radius),
        Primitive::Torus { radius, tube } => TAU * TAU * radius * tube,
    }
}

#[test]
fn les_primitives_sont_couvertes_sans_trou_ni_amas() {
    let spacing = 0.03;
    for primitive in PRIMITIVES {
        let dots = primitive.sample(spacing, [255; 4], 7);
        let points: Vec<Vec3> = dots.iter().map(|dot| dot.position.into()).collect();
        let index = PointIndex::new(&points);
        let expected = 0.62 * area(primitive) / (spacing * spacing);
        let ratio = points.len() as f32 / expected;
        assert!((0.85..1.25).contains(&ratio), "{primitive:?} : {ratio}");

        // Les deux faces d'une arête vive se couvrent séparément.
        let gap = |dot: &Dot, itself: usize| {
            let normal = Vec3::from(dot.normal().unwrap());
            let near = index.nearest(dot.position.into(), 24, 1.0);
            let mut near = near.iter().filter(|(other, _)| {
                normal.dot(dots[*other as usize].normal().unwrap().into()) >= 0.5
            });
            near.nth(itself).unwrap().1.sqrt() / spacing
        };
        // Les coins d'un rectangle sont remplis par un point plus petit, serré contre les autres.
        let usual = dots[0].size;
        for dot in dots.iter().filter(|dot| dot.size == usual).step_by(17) {
            let gap = gap(dot, 1);
            assert!(gap >= 0.7, "{primitive:?} : {gap}");
        }
        for candidate in primitive.sample(spacing * 0.7, [255; 4], 99) {
            let gap = gap(&candidate, 0);
            assert!(gap < 1.15, "{primitive:?} : trou de {gap}");
        }
    }
}

/// Une grande surface est répartie entre les cœurs, carreau par carreau : leurs bords ne doivent
/// pas se voir.
#[test]
fn une_grande_surface_se_couvre_aussi_bien_qu_une_petite() {
    let spacing = 0.01;
    let sphere = Primitive::Sphere { radius: 1.0 };
    let dots = sphere.sample(spacing, [255; 4], 3);
    assert_eq!(dots, sphere.sample(spacing, [255; 4], 3), "le résultat dépend de la machine");
    let density = dots.len() as f32 * spacing * spacing / area(sphere);
    assert!((0.65..0.75).contains(&density), "{density}");

    let points: Vec<Vec3> = dots.iter().map(|dot| dot.position.into()).collect();
    let index = PointIndex::new(&points);
    for point in &points {
        let gap = index.nearest(*point, 2, 1.0)[1].1.sqrt() / spacing;
        assert!(gap >= 0.899, "deux points à {gap} en {point}");
    }
    let mut rng = Rng::new(11);
    let gaps = (0..60_000).map(|_| index.nearest(rng.direction(), 1, 1.0)[0].1.sqrt() / spacing);
    let holes: Vec<f32> = gaps.filter(|gap| *gap > 1.1).collect();
    assert!(holes.len() < 12 && holes.iter().all(|gap| *gap < 1.5), "trous : {holes:?}");
}

/// Les disques d'une face vont jusqu'à ses arêtes, sans en dépasser de façon visible.
#[test]
fn les_aretes_d_une_boite_sont_nettes() {
    // Une poutre assez fine pour que ses points soient resserrés.
    for size in [Vec3::new(1.0, 0.5, 0.8), Vec3::new(1.0, 0.05, 0.3)] {
        let spacing = 0.03;
        let dots = Primitive::Cuboid { size }.sample(spacing, [255; 4], 7);
        for dot in &dots {
            let normal = Vec3::from(dot.normal().unwrap()).abs();
            let reach = Vec3::from(dot.position).abs() + (1.0 - normal) * dot.size * 0.5;
            let excess = (reach - size * 0.5).max_element();
            assert!(excess < spacing * 0.15, "{size} : dépasse de {excess}");
        }
        let top: Vec<&Dot> = dots.iter().filter(|dot| dot.normal().unwrap()[1] > 0.9).collect();
        for index in 0..500 {
            let along = (index as f32 / 499.0 - 0.5) * size.x * 0.999;
            let spot = Vec3::new(along, size.y * 0.5, size.z * 0.4995);
            let bare = |dot: &&Dot| Vec3::from(dot.position).distance(spot) - dot.size * 0.5;
            let bare = top.iter().map(bare).fold(f32::INFINITY, f32::min);
            assert!(bare < spacing * 0.12, "{size} : {bare} à découvert en {spot}");
        }
    }
}

#[test]
fn les_voisins_sont_les_memes_qu_en_les_essayant_tous() {
    let mut rng = Rng::new(4);
    let mut points: Vec<Vec3> = (0..900).map(|_| rng.direction() * rng.range(0.5, 1.0)).collect();
    points.extend((0..100).map(|_| Vec3::ONE + rng.direction() * 1.0e-4));
    points.extend([Vec3::NEG_ONE; 50]);
    for size in [0, 1, 7, 8, 9, 200, points.len()] {
        let points = &points[..size];
        let index = PointIndex::new(points);
        for _ in 0..200 {
            let centre = match points.len() {
                0 => Vec3::ZERO,
                count => points[rng.below(count as u32) as usize] + rng.direction() * 1.0e-3,
            };
            let (count, reach) = (rng.below(20) as usize, rng.range(0.0, 1.5));
            let mut expected: Vec<f32> =
                points.iter().map(|p| p.distance_squared(centre)).collect();
            expected.sort_unstable_by(f32::total_cmp);
            expected.retain(|distance| *distance <= reach * reach);
            expected.truncate(count);
            let found = index.nearest(centre, count, reach);
            assert_eq!(found.iter().map(|(_, distance)| *distance).collect::<Vec<_>>(), expected);
            for (other, distance) in found {
                assert_eq!(points[other as usize].distance_squared(centre), distance);
            }
        }
    }
}

/// Un modèle reçu peut empiler tous ses points au même endroit pour bloquer le moteur.
#[test]
fn des_points_entasses_ne_ralentissent_pas_les_recherches() {
    let mut rng = Rng::new(8);
    let spread: Vec<Vec3> = (0..100_000).map(|_| rng.direction() * 1.0e-4).collect();
    for points in [vec![Vec3::ONE; 100_000], spread] {
        let start = std::time::Instant::now();
        estimate_normals(&points);
        let dots: Vec<Dot> = points
            .iter()
            .map(|p| Dot::new((*p).into(), 1.0, [255; 4]).with_normal([0.0, 1.0, 0.0]))
            .collect();
        cell_radii(&dots);
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }
}

#[test]
fn les_disques_reduits_a_leur_cellule_couvrent_encore_la_surface() {
    let spacing = 0.05;
    for primitive in PRIMITIVES {
        let dots = primitive.sample(spacing, [255; 4], 2);
        let radii = cell_radii(&dots);
        let mean = radii.iter().sum::<f32>() / radii.len() as f32;
        assert!(mean < spacing, "{primitive:?} : {}", mean / spacing);
        let points: Vec<Vec3> = dots.iter().map(|dot| dot.position.into()).collect();
        let index = PointIndex::new(&points);
        for probe in primitive.sample(spacing * 0.4, [255; 4], 5) {
            let normal = Vec3::from(probe.normal().unwrap());
            let covered =
                index.nearest(probe.position.into(), 12, 1.0).iter().any(|(i, square)| {
                    let owner = Vec3::from(dots[*i as usize].normal().unwrap());
                    owner.dot(normal) > 0.5 && square.sqrt() <= radii[*i as usize] * 1.03
                });
            assert!(covered, "{primitive:?} : trou en {:?}", probe.position);
        }
    }
}

#[test]
fn les_normales_des_primitives_sortent_du_volume() {
    for primitive in &PRIMITIVES[1..6] {
        for dot in primitive.sample(0.05, [255; 4], 1) {
            let normal = Vec3::from(dot.normal().unwrap());
            assert!(normal.dot(dot.position.into()) > 0.0, "{primitive:?}");
        }
    }
}

#[test]
fn les_normales_estimees_retrouvent_la_surface() {
    for primitive in PRIMITIVES {
        let dots = primitive.sample(0.04, [255; 4], 3);
        let points: Vec<Vec3> = dots.iter().map(|dot| dot.position.into()).collect();
        let normals = estimate_normals(&points);
        let good = dots
            .iter()
            .zip(&normals)
            .filter(|(dot, normal)| Vec3::from(dot.normal().unwrap()).dot(**normal) > 0.8)
            .count();
        // Les arêtes vives n'ont pas de normale définie : on tolère leurs points.
        let share = good as f32 / dots.len() as f32;
        assert!(share > 0.9, "{primitive:?} : {share}");
    }
}

#[test]
fn le_bruit_est_borne_continu_et_centre() {
    let mut rng = Rng::new(5);
    let (mut low, mut high, mut sum) = (f32::MAX, f32::MIN, 0.0);
    let count = 200_000;
    for _ in 0..count {
        let point = Vec3::new(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0), rng.range(-9.0, 9.0));
        let value = noise(point, 1);
        low = low.min(value);
        high = high.max(value);
        sum += value;
        let step = (noise(point + Vec3::X * 1.0e-3, 1) - value).abs();
        assert!(step < 0.01, "saut de {step} en {point}");
        assert!(fbm(point, 5, 2).abs() <= 1.6);
        let (first, second, identity) = cells(point, 3);
        assert!(first <= second && first < 1.8 && (0.0..1.0).contains(&identity));
    }
    assert!((-1.6..-0.7).contains(&low) && (0.7..1.6).contains(&high), "{low} {high}");
    assert!((sum / count as f32).abs() < 0.02);
}

#[test]
fn les_voxels_connaissent_leurs_faces_visibles() {
    let block = (0..5).flat_map(|x| (0..5).flat_map(move |y| (0..5).map(move |z| (x, y, z))));
    let voxels = block.map(|(x, y, z)| (IVec3::new(x, y, z), [200, 100, 50, 255], 0));
    let model = voxel_model(0.5, voxels);
    assert_eq!(model.dots.len(), 125);
    let occupancy = Occupancy::of(&model, model.grid.unwrap());

    assert!(occupancy.is_buried(IVec3::splat(2)));
    assert!(!occupancy.is_buried(IVec3::new(2, 4, 2)));
    assert_eq!(occupancy.exposure(IVec3::splat(2)), None);
    let top = occupancy.exposure(IVec3::new(2, 4, 2)).unwrap();
    assert!(top.distance(Vec3::Y) < 1.0e-5);
    assert_eq!(occupancy.cell_of(occupancy.centre_of(IVec3::new(-3, 1, 7))), IVec3::new(-3, 1, 7));
}

#[test]
fn un_point_tres_lointain_a_quand_meme_des_voisines() {
    let far = Vec3::new(1.0e30, -1.0e30, f32::MAX);
    let mut set = PoissonSet::new(1.0e-3, 4);
    assert!(set.is_free(far, Vec3::ZERO, 1.0e-3));
    set.insert(far, Vec3::ZERO);
    assert!(!set.is_free(far, Vec3::ZERO, 1.0e-3));
    let occupancy = Occupancy::new(Grid { origin: [0.0; 3], cell: 1.0e-3 });
    assert!(!occupancy.is_buried(occupancy.cell_of(far)));
}
