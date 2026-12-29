#![allow(clippy::unwrap_used)]

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use dot_core::rng::Rng;
use dot_format::{Dot, Limits, Material, Model, Shape};
use dot_voxel::{AIR, Chunk, Kind, SIDE, Volume, VoxelError, key_of};
use glam::{DVec3, IVec3, Vec3};
use rayon::prelude::*;

const STONE: u8 = 1;
const GLASS: u8 = 2;
const WATER: u8 = 3;
const FLOWER: u8 = 4;
const LEAVES: u8 = 5;

fn kinds() -> Vec<Kind> {
    let mut flower = Model::from_dots(vec![
        Dot::new([0.0, 0.2, 0.0], 0.3, [40, 120, 40, 255]),
        Dot::new([0.0, 0.5, 0.0], 0.2, [220, 60, 60, 255]).with_material(1),
    ]);
    flower.materials.push(Material::new("pétale"));
    vec![
        Kind::cube("pierre", "color = mix(#606060, #909090, noise(p * 3))"),
        Kind::of("verre", Material::new("verre")).glassy(),
        Kind::water("eau"),
        Kind::plant("fleur", flower),
        Kind::of("feuilles", Material::new("feuilles")).leafy().glowing(Vec3::ONE, 2.0, 5.0),
    ]
}

/// Collines de pierre, avec un arbre de feuilles tous les 13 blocs.
fn hills(chunk: &mut Chunk) {
    let height = |x: i32, z: i32| {
        ((f64::from(x) * 0.11).sin() * 9.0 + (f64::from(z) * 0.07).cos() * 11.0) as i32
    };
    for (x, z) in chunk.columns() {
        chunk.fill_column(x, z, i32::MIN, height(x, z), STONE);
    }
    let low = chunk.low();
    for x in low.x - 3..low.x + SIDE + 3 {
        for z in low.z - 3..low.z + SIDE + 3 {
            if x.rem_euclid(13) == 0 && z.rem_euclid(13) == 0 {
                let top = IVec3::new(x, height(x, z) + 3, z);
                for index in 0..125 {
                    let offset = IVec3::new(index % 5, index / 5 % 5, index / 25) - 2;
                    chunk.put(top + offset, LEAVES);
                }
            }
        }
    }
}

fn world() -> Volume {
    Volume::new(kinds(), hills).unwrap()
}

fn empty() -> Volume {
    Volume::new(kinds(), |_| {}).unwrap()
}

/// Cases du monde dont un cube est affiché dans un morceau.
fn shown(volume: &Volume, key: IVec3) -> HashSet<IVec3> {
    let Some(patch) = volume.patch(key) else { return HashSet::new() };
    patch.model.validate(&Limits::default()).unwrap();
    let cubes = patch.model.dots.iter().filter(|dot| dot.shape == Shape::Cube.id());
    cubes.map(|dot| volume.cell_at(patch.origin + Vec3::from(dot.position).as_dvec3())).collect()
}

#[test]
fn seules_les_cases_visibles_deviennent_des_points() {
    let volume = world();
    let hides = |cell: IVec3| volume.get(cell) == STONE;
    for key in [IVec3::ZERO, IVec3::new(-1, 0, 3), IVec3::new(2, -1, -2), IVec3::new(0, -2, 0)] {
        let chunk = volume.chunk(key);
        let bottom = volume.heights().start;
        let is_seen = |cell: &IVec3| {
            let sides = [IVec3::X, IVec3::Y, IVec3::Z, IVec3::NEG_X, IVec3::NEG_Y, IVec3::NEG_Z];
            chunk.get(*cell) != AIR
                && sides.iter().any(|side| (cell.y + side.y) >= bottom && !hides(*cell + side))
        };
        let expected: HashSet<IVec3> = chunk.cells().filter(is_seen).collect();
        assert_eq!(shown(&volume, key), expected, "morceau {key}");
    }
}

#[test]
fn un_monde_ne_depend_ni_de_l_ordre_ni_des_fils() {
    let keys: Vec<IVec3> =
        (0..200).map(|i| IVec3::new(i % 8 - 4, i / 64 - 2, i / 8 % 8 - 4)).collect();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let shared = Volume::new(kinds(), move |chunk: &mut Chunk| {
        counted.fetch_add(1, Ordering::Relaxed);
        hills(chunk);
    });
    let shared = shared.unwrap();
    let twice: Vec<IVec3> = keys.iter().chain(&keys).copied().collect();
    let made: Vec<Arc<Chunk>> = twice.par_iter().map(|key| shared.chunk(*key)).collect();
    let alone = world();
    for (key, chunk) in keys.iter().rev().zip(made[..keys.len()].iter().rev()) {
        assert_eq!(alone.chunk(*key), *chunk);
    }
    assert_eq!(calls.load(Ordering::Relaxed), keys.len(), "chaque morceau se fabrique une fois");
}

#[test]
fn les_blocs_poses_et_retires_restent() {
    let volume = world();
    let cell = IVec3::new(31, 40, -1);
    assert!(volume.set(cell, GLASS));
    assert!(!volume.set(cell, GLASS), "rien ne change");
    assert_eq!((volume.get(cell), volume.is_solid(cell)), (GLASS, true));
    let mut changed = volume.take_changed();
    changed.sort_unstable_by_key(|key| key.to_array());
    assert_eq!(changed, [IVec3::new(0, 1, -1), IVec3::new(0, 1, 0), IVec3::new(1, 1, -1)]);
    assert!(volume.take_changed().is_empty());

    volume.keep(|_| false);
    assert_eq!(volume.chunk_count(), 0);
    assert_eq!(volume.get(cell), GLASS, "retrouvé après l'oubli du morceau");
    assert!(volume.set(cell, AIR));
    assert!(shown(&volume, key_of(cell)).is_empty());

    assert!(!volume.set(IVec3::new(0, 5000, 0), STONE), "au-dessus du monde");
    assert!(!volume.set(IVec3::new(i32::MAX, 0, i32::MIN), STONE), "trop loin");
    assert!(!volume.set(cell, 200), "sorte inconnue");
}

#[test]
fn creuser_decouvre_les_blocs_d_a_cote() {
    let volume = Volume::new(kinds(), |chunk: &mut Chunk| chunk.fill(STONE)).unwrap();
    let key = IVec3::ZERO;
    assert!(volume.patch(key).is_none(), "tout est caché");
    volume.set(IVec3::new(0, 5, 5), AIR);
    let sides = [IVec3::new(1, 5, 5), IVec3::new(0, 4, 5), IVec3::new(0, 6, 5)];
    let sides = sides.into_iter().chain([IVec3::new(0, 5, 4), IVec3::new(0, 5, 6)]);
    assert_eq!(shown(&volume, key), sides.collect());
    assert_eq!(shown(&volume, IVec3::NEG_X), HashSet::from([IVec3::new(-1, 5, 5)]));
}

#[test]
fn le_verre_se_rejoint_et_les_feuilles_non() {
    let volume = empty();
    for x in 0..3 {
        volume.set(IVec3::new(x, 0, 0), GLASS);
        volume.set(IVec3::new(x, 4, 0), LEAVES);
    }
    volume.set(IVec3::new(1, 0, 1), STONE);
    let patch = volume.patch(IVec3::ZERO).unwrap();
    let (glass, leaves, stone) = (IVec3::new(1, 0, 0), IVec3::new(1, 4, 0), IVec3::new(1, 0, 1));
    assert!(patch.hides(glass, glass + IVec3::X), "entre deux vitres");
    assert!(patch.hides(glass, stone), "la pierre cache la face du verre");
    assert!(!patch.hides(stone, glass), "la pierre se voit à travers le verre");
    assert!(!patch.hides(leaves, leaves + IVec3::X), "l'intérieur du feuillage se voit");
    assert!(!patch.hides(IVec3::MIN, IVec3::MAX), "loin du morceau");
    assert_eq!(patch.lamps.len(), 3);
    assert_eq!(patch.lamps[0].0, DVec3::new(0.5, 4.5, 0.5));
}

#[test]
fn l_eau_n_a_qu_une_surface_plus_sombre_au_large() {
    let volume = empty();
    for x in 0..2 {
        for y in -6 * x..=0 {
            volume.set(IVec3::new(x, y, 0), WATER);
        }
    }
    let patch = volume.patch(IVec3::ZERO).unwrap();
    assert_eq!(patch.model.dots.len(), 8, "quatre points par case");
    assert!(patch.model.dots.iter().all(|dot| (0.8..1.0).contains(&dot.position[1])));
    let shallow = patch.model.dots.iter().find(|dot| dot.position[0] < 1.0).unwrap().color;
    let deep = patch.model.dots.iter().find(|dot| dot.position[0] > 1.0).unwrap().color;
    assert!(deep[3] > shallow[3] + 40 && deep[1] < shallow[1], "{shallow:?} et {deep:?}");
    assert!(volume.patch(IVec3::NEG_Y).is_none(), "rien sous la surface");
    volume.set(IVec3::new(0, 1, 0), STONE);
    assert_eq!(volume.patch(IVec3::ZERO).unwrap().model.dots.len(), 5, "couverte par la pierre");
}

#[test]
fn un_petit_modele_garde_ses_matieres_dans_un_monde_a_une_autre_echelle() {
    let volume = empty().with_cell(0.25);
    let cell = IVec3::new(-300, 7, 4000);
    volume.set(cell, FLOWER);
    volume.set(cell + IVec3::X, STONE);
    let patch = volume.patch(key_of(cell)).unwrap();
    patch.model.validate(&Limits::default()).unwrap();
    let petal = patch.model.dots.iter().find(|dot| dot.color[0] == 220).unwrap();
    assert_eq!(patch.model.materials[usize::from(petal.material)].name, "pétale");
    let place = patch.origin + Vec3::from(petal.position).as_dvec3();
    assert_eq!(volume.cell_at(place), cell, "la fleur reste dans sa case");
    assert!((place.y - (7.0 + 0.45) * 0.25).abs() < 0.03, "{place}");
    let cube = patch.model.dots.iter().find(|dot| dot.shape == Shape::Cube.id()).unwrap();
    assert_eq!(cube.size, 0.25);
}

#[test]
fn un_rayon_trouve_la_meme_case_qu_une_recherche_complete() {
    let mut rng = Rng::new(9);
    let volume = empty().with_cell(0.5);
    let mut pick = |span: f32| (rng.range(-span, span)).floor() as i32;
    let cells: Vec<IVec3> = (0..250).map(|_| IVec3::new(pick(9.0), pick(9.0), pick(9.0))).collect();
    for cell in &cells {
        volume.set(*cell, STONE);
    }
    volume.set(IVec3::new(20, 0, 0), WATER);
    let entry = |cell: &IVec3, origin: DVec3, direction: DVec3| {
        let low = (cell.as_dvec3() * 0.5 - origin) / direction;
        let high = ((cell.as_dvec3() + 1.0) * 0.5 - origin) / direction;
        let (enter, leave) = (low.min(high).max_element(), low.max(high).min_element());
        (enter.max(0.0) <= leave).then_some(enter.max(0.0))
    };
    let mut hits = 0;
    for _ in 0..4000 {
        let origin = (rng.direction() * 6.0).as_dvec3();
        let direction = rng.direction();
        let exact = direction.as_dvec3().normalize();
        let expected = cells.iter().filter_map(|cell| entry(cell, origin, exact));
        let expected = expected.fold(f64::INFINITY, f64::min);
        match volume.raycast(origin, direction, 40.0, |kind| kind.is_solid) {
            Some(strike) => {
                hits += 1;
                assert!((strike.distance - expected).abs() < 1.0e-6, "{strike:?} et {expected}");
                let is_free = volume.get(strike.cell + strike.face) == AIR;
                assert!(strike.distance == 0.0 || is_free, "{strike:?}");
            }
            None => assert!(expected.is_infinite(), "{expected}"),
        }
    }
    assert!(hits > 500, "{hits}");
    let side = volume.raycast(DVec3::new(20.0, 0.2, 0.2), Vec3::NEG_X, 40.0, Kind::is_liquid);
    assert_eq!(side.unwrap().face, IVec3::X);
    assert!(volume.raycast(DVec3::ZERO, Vec3::ZERO, 9.0, |_| true).is_none());
    assert!(volume.raycast(DVec3::NAN, Vec3::X, 9.0, |_| false).is_none());
    let endless = volume.raycast(DVec3::Y * 9.0, Vec3::X, f32::INFINITY, |_| true);
    assert!(endless.is_none());
}

#[test]
fn une_sauvegarde_retrouve_le_monde_meme_si_la_liste_des_blocs_change() {
    let volume = empty();
    let mut rng = Rng::new(2);
    let mut cells = HashSet::new();
    for _ in 0..500 {
        let cell = (rng.direction() * 60.0).as_ivec3();
        volume.set(cell, 1 + rng.below(5) as u8);
        cells.insert(cell);
    }
    let bytes = volume.save();
    assert_eq!(bytes, volume.save(), "toujours les mêmes octets");

    let mut reversed = kinds();
    reversed.reverse();
    let other = Volume::new(reversed, |_| {}).unwrap();
    other.set(IVec3::new(500, 0, 0), 1);
    other.restore(&bytes).unwrap();
    assert_eq!(other.get(IVec3::new(500, 0, 0)), AIR, "l'ancien état est remplacé");
    let name = |volume: &Volume, cell| volume.kind(volume.get(cell)).map(|kind| kind.name.clone());
    for cell in cells {
        assert_eq!(name(&volume, cell), name(&other, cell));
    }
    assert!(other.take_changed().contains(&key_of(IVec3::new(500, 0, 0))));

    let fewer = Volume::new(kinds()[..2].to_vec(), |_| {}).unwrap();
    assert!(matches!(fewer.restore(&bytes), Err(VoxelError::UnknownKind(_))));
}

#[test]
fn une_sauvegarde_abimee_est_refusee_sans_rien_changer() {
    let volume = empty();
    let kept = IVec3::new(4, 4, 4);
    volume.set(kept, STONE);
    assert!((0..40).all(|x| volume.set(IVec3::new(x, x / 2, -x), GLASS)));
    let bytes = volume.save();
    let mut rng = Rng::new(7);
    for turn in 0..6000 {
        let mut broken = bytes.clone();
        match turn % 3 {
            0 => broken.truncate(rng.below(bytes.len() as u32) as usize),
            _ => {
                let index = rng.below(bytes.len() as u32) as usize;
                broken[index] ^= 1 << rng.below(8);
            }
        }
        let is_signed = turn % 3 == 2 && broken.len() > 10;
        if is_signed {
            // Un fichier fabriqué exprès peut avoir une somme de contrôle juste.
            let body = broken.len() - 4;
            let sum = crc32fast::hash(&broken[..body]);
            broken[body..].copy_from_slice(&sum.to_le_bytes());
        }
        let before = volume.save();
        let result = volume.restore(&broken);
        assert!(is_signed || result.is_err(), "accepté au tour {turn}");
        if result.is_err() {
            assert_eq!(volume.save(), before);
        }
        volume.restore(&bytes).unwrap();
    }
    assert_eq!(volume.get(kept), STONE);
    assert!(matches!(volume.restore(b"autre chose"), Err(VoxelError::BadMagic)));
}

#[test]
fn une_sauvegarde_passe_par_le_disque() {
    let folder = std::env::temp_dir().join(format!("dot-voxel-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("monde.dotv");
    let volume = empty();
    volume.set(IVec3::ONE, STONE);
    volume.save_to(&path).unwrap();
    volume.set(IVec3::ONE, GLASS);
    volume.save_to(&path).unwrap();
    let files = std::fs::read_dir(&folder).unwrap().count();
    let other = empty();
    let result = other.restore_from(&path);
    let missing = other.restore_from(folder.join("absent"));
    std::fs::remove_dir_all(&folder).unwrap();
    result.unwrap();
    assert_eq!((other.get(IVec3::ONE), files), (GLASS, 1));
    assert!(matches!(missing, Err(VoxelError::Io(_))));
}

#[test]
fn les_listes_de_blocs_impossibles_sont_refusees() {
    let refuse = |kinds: Vec<Kind>| Volume::new(kinds, |_| {}).unwrap_err();
    let stone = |name: &str| Kind::of(name, Material::new("pierre"));
    assert!(matches!(refuse(vec![stone("a"), stone("a")]), VoxelError::Duplicate(_)));
    assert!(matches!(refuse(vec![stone("")]), VoxelError::Name(_)));
    assert!(matches!(refuse(vec![stone("a\nb")]), VoxelError::Name(_)));
    let many = (0..255).map(|index| stone(&index.to_string())).collect();
    assert!(matches!(refuse(many), VoxelError::TooManyKinds(255)));
    let error = refuse(vec![Kind::cube("tordu", "color = grian")]).to_string();
    assert!(error.contains("tordu") && error.contains("grian"), "{error}");
    let mut broken = Model::from_dots(vec![Dot::new([0.0; 3], 0.1, [255; 4])]);
    broken.dots[0].material = 9;
    assert!(matches!(refuse(vec![Kind::plant("cassé", broken)]), VoxelError::Model { .. }));
}

#[test]
fn un_generateur_qui_se_trompe_ne_casse_rien() {
    let volume = Volume::new(kinds(), |chunk: &mut Chunk| {
        chunk.fill(77);
        chunk.set(chunk.low(), STONE);
        chunk.set(IVec3::splat(1_000_000), STONE);
    });
    let volume = volume.unwrap().with_heights(0..1);
    assert_eq!(volume.heights(), 0..32);
    assert_eq!((volume.get(IVec3::ZERO), volume.get(IVec3::ONE)), (STONE, AIR));
    assert_eq!(shown(&volume, IVec3::ZERO).len(), 1);
    assert_eq!(volume.get(IVec3::new(0, -1, 0)), AIR);
}

#[test]
fn le_jour_entre_par_les_ouvertures_sans_traverser_les_murs() {
    let volume = empty();
    // Une pièce fermée de cinq cases de côté, murs compris.
    let shell = |cell: IVec3| cell.max_element() == 4 || cell.min_element() == 0;
    let cells = (0..125).map(|index| IVec3::new(index % 5, index / 5 % 5, index / 25));
    for cell in cells.filter(|cell| shell(*cell)) {
        assert!(volume.set(cell, STONE));
    }
    let (low, size) = (IVec3::splat(-6), IVec3::splat(17));
    let middle = IVec3::splat(2);
    let closed = volume.openness(low, size);
    assert_eq!(closed.values.len(), 17 * 17 * 17);
    assert_eq!((closed.get(middle), closed.get(IVec3::new(-2, 2, 2))), (0, 255));
    assert_eq!(closed.get(IVec3::new(0, 2, 2)), 0, "un mur ne prend rien au dehors");
    assert_eq!(closed.get(IVec3::splat(1000)), 255, "hors de la boîte, le ciel est ouvert");

    volume.set(IVec3::new(0, 1, 2), AIR);
    let open = volume.openness(low, size);
    let along: Vec<u8> = (0..4).map(|x| open.get(IVec3::new(x, 1, 2))).collect();
    assert!(along.is_sorted_by(|a, b| a > b) && along[3] > 60, "le jour baisse : {along:?}");
    assert!(open.get(IVec3::new(3, 3, 3)) > 30, "il atteint les coins");

    volume.set(IVec3::new(0, 1, 2), GLASS);
    assert_eq!(volume.openness(low, size).get(middle), open.get(middle), "le verre laisse passer");
    volume.set(IVec3::new(2, 4, 2), LEAVES);
    let under = volume.openness(low, size).get(IVec3::new(2, 3, 2));
    assert!((180..255).contains(&under), "un feuillage retient un peu de jour : {under}");
}

#[test]
fn l_ouverture_ne_depend_pas_du_cadrage() {
    let volume = world();
    let whole = volume.openness(IVec3::new(-40, -40, -40), IVec3::splat(80));
    let part = volume.openness(IVec3::new(-20, -30, -25), IVec3::new(41, 60, 50));
    // À plus de 26 pas du bord, rien de ce qui est dehors ne compte.
    for x in -5..5 {
        for y in -25..25 {
            for z in -5..5 {
                let cell = IVec3::new(x, y, z);
                assert_eq!(part.get(cell), whole.get(cell), "{cell}");
            }
        }
    }
    let dark = whole.values.iter().filter(|value| **value == 0).count();
    assert!(dark > 0 && dark < whole.values.len());
    let far = IVec3::splat(i32::MAX);
    assert!(volume.openness(far, IVec3::ONE).values.len() == 1);
    assert!(volume.openness(IVec3::ZERO, IVec3::new(4, -3, 4)).values.is_empty());
}
