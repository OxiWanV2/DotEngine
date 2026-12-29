#![allow(clippy::unwrap_used)]

use dot_core::{COVER, Place, cover_triangles};
use glam::Vec3;

const SPACING: f32 = 0.05;
/// Débordement toléré au bord d'une surface.
const OVER: f32 = SPACING * COVER * 0.5 * 0.13;

fn flat(triangles: &[[Vec3; 3]], face: usize) -> Vec3 {
    let [a, b, c] = triangles[face];
    (b - a).cross(c - a).normalize()
}

fn cover(triangles: &[[Vec3; 3]]) -> Vec<Place> {
    cover_triangles(
        triangles,
        SPACING,
        7,
        true,
        |face, _| flat(triangles, face),
        |place| Some(*place),
    )
}

/// Deux triangles pour un rectangle, donné par un coin et ses deux côtés.
fn rectangle(corner: Vec3, right: Vec3, up: Vec3) -> [[Vec3; 3]; 2] {
    let far = corner + right + up;
    [[corner, corner + right, far], [corner, far, corner + up]]
}

fn cube() -> Vec<[Vec3; 3]> {
    let mut triangles = Vec::new();
    for axis in 0..3 {
        let [out, right, up] = [0, 1, 2].map(|next| Vec3::AXES[(axis + next) % 3]);
        triangles.extend(rectangle(Vec3::ZERO, up, right));
        triangles.extend(rectangle(out, right, up));
    }
    triangles
}

/// Part de la surface qu'aucun point ne recouvre.
fn bare(triangles: &[[Vec3; 3]], dots: &[Place]) -> f32 {
    const STEPS: u32 = 60;
    let (mut all, mut missed) = (0.0, 0.0);
    for (face, [a, b, c]) in triangles.iter().enumerate() {
        let normal = flat(triangles, face);
        let near: Vec<&Place> = dots.iter().filter(|dot| dot.normal.dot(normal) > 0.9).collect();
        for x in 0..STEPS {
            for y in 0..STEPS - x {
                let [u, v] = [x, y].map(|step| (step as f32 + 0.33) / STEPS as f32);
                let spot = *a + (*b - *a) * u + (*c - *a) * v;
                all += 1.0;
                if !near.iter().any(|dot| dot.position.distance(spot) <= dot.size * 0.5) {
                    missed += 1.0;
                }
            }
        }
    }
    missed / all
}

#[test]
fn les_points_d_un_cube_ne_debordent_pas_de_ses_aretes() {
    let triangles = cube();
    let dots = cover(&triangles);
    for dot in &dots {
        for axis in 0..3 {
            let place = dot.position[axis];
            assert!((-1.0e-4..=1.0001).contains(&place), "{dot:?}");
            if dot.normal[axis].abs() < 0.5 {
                let over = (dot.size * 0.5 - place).max(place + dot.size * 0.5 - 1.0);
                assert!(over <= OVER, "déborde de {over} : {dot:?}");
            }
        }
    }
    let missed = bare(&triangles, &dots);
    assert!(missed < 0.002, "{missed} de la surface est à nu");
}

#[test]
fn un_angle_aigu_ne_laisse_rien_depasser() {
    for height in [0.3, 0.5, 0.9, 2.0] {
        let triangle = [[Vec3::ZERO, Vec3::X, Vec3::new(0.0, height, 0.0)]];
        let dots = cover(&triangle);
        let slope = Vec3::new(height, 1.0, 0.0).normalize();
        for dot in &dots {
            let (x, y) = (dot.position.x, dot.position.y);
            let left = x.min(y).min(height * slope.y - dot.position.dot(slope));
            assert!(dot.size * 0.5 - left <= OVER, "{height} : {left} {dot:?}");
        }
        let missed = bare(&triangle, &dots);
        assert!(missed < 0.03, "{height} : {missed} de la surface est à nu");
    }
}

#[test]
fn une_bande_etroite_recoit_des_points_a_sa_taille() {
    let wide = SPACING * COVER;
    for width in [wide * 0.4, wide * 0.7] {
        let band = rectangle(Vec3::ZERO, Vec3::X * 2.0, Vec3::Y * width);
        let dots = cover(&band);
        assert!(dots.iter().all(|dot| dot.size <= width * 1.15), "{width}");
        let missed = bare(&band, &dots);
        assert!(missed < 0.02, "{width} : {missed} de la surface est à nu");
    }
}

#[test]
fn une_surface_courbe_n_a_pas_de_bord() {
    let ring = |step: usize, y: f32| {
        let turn = step as f32 / 48.0 * std::f32::consts::TAU;
        Vec3::new(turn.cos(), y, turn.sin())
    };
    let mut tube = Vec::new();
    for step in 0..48 {
        let next = (step + 1) % 48;
        tube.extend(rectangle(ring(step, 0.0), Vec3::Y, ring(next, 0.0) - ring(step, 0.0)));
    }
    let dots = cover(&tube);
    let sizes = dots.iter().filter(|dot| (0.2..0.8).contains(&dot.position.y));
    assert!(sizes.clone().count() > 1000);
    assert!(sizes.into_iter().all(|dot| dot.size == SPACING * COVER));
}

#[test]
fn le_resultat_ne_depend_pas_du_nombre_de_coeurs() {
    let triangles = cube();
    let alone = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let places = |dots: Vec<Place>| dots.iter().map(|dot| dot.position).collect::<Vec<_>>();
    let first = places(alone.install(|| cover(&triangles)));
    assert_eq!(first, places(cover(&triangles)));
}

#[test]
fn un_maillage_degenere_ne_bloque_rien() {
    let far = Vec3::splat(f32::NAN);
    let nothing = [[Vec3::ONE; 3], [Vec3::ZERO, Vec3::X, Vec3::X * 2.0], [far, Vec3::X, Vec3::Y]];
    let dots = cover_triangles(&nothing, SPACING, 7, true, |_, _| Vec3::Y, |place| Some(*place));
    assert!(dots.iter().all(|dot| dot.position.is_finite()));
}
