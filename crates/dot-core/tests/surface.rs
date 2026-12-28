#![allow(clippy::unwrap_used)]

use dot_core::grid::PointGrid;
use dot_core::noise::{cells, fbm, noise};
use dot_core::rng::Rng;
use dot_core::voxel::{Occupancy, voxel_model};
use dot_core::{Primitive, estimate_normals};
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
        let grid = PointGrid::new(&points, spacing);
        let expected = 0.62 * area(primitive) / (spacing * spacing);
        let ratio = points.len() as f32 / expected;
        assert!((0.85..1.25).contains(&ratio), "{primitive:?} : {ratio}");

        for &point in points.iter().step_by(17) {
            let near = grid.nearest(point, 2, 1.0);
            assert!(near[1].1.sqrt() >= spacing * 0.899, "{primitive:?}");
        }
        for candidate in primitive.sample(spacing * 0.7, [255; 4], 99) {
            let gap = grid.nearest(candidate.position.into(), 1, 1.0)[0].1.sqrt();
            assert!(gap < spacing * 1.15, "{primitive:?} : trou de {}", gap / spacing);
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
        assert!(share > 0.85, "{primitive:?} : {share}");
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
