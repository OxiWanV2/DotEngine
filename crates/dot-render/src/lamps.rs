use std::f32::consts::FRAC_PI_2;
use std::ops::RangeInclusive;

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Vec2, Vec3, Vec4Swizzles};

use crate::environment::Lamp;
use crate::gpu::Gpu;
use crate::heap::FrameBuffer;
use crate::view::{VIEW_FLAT, ViewUniform};

/// Les constantes de la grille sont aussi dans `light.wgsl`.
const TILE: f32 = 64.0;
const SLICES: usize = 64;
const WORDS: usize = 8;
const MOST: usize = WORDS * 32;

type Mask = [u32; WORDS];

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GpuLamp {
    position: Vec3,
    reach: f32,
    color: Vec3,
    size: f32,
    direction: Vec3,
    edge: f32,
}

/// Lampes de l'image, rangées par carreau d'écran et par tranche de distance : un pixel n'essaie
/// que celles qui sont à la fois dans son carreau et dans sa tranche.
#[derive(Debug)]
pub(crate) struct Lamps {
    pub list: FrameBuffer,
    pub masks: FrameBuffer,
    pub count: u32,
}

impl Lamps {
    pub fn new(gpu: &Gpu) -> Self {
        Self {
            list: FrameBuffer::new(gpu, "lampes"),
            masks: FrameBuffer::new(gpu, "carreaux des lampes"),
            count: 0,
        }
    }

    pub fn update(&mut self, gpu: &Gpu, lamps: &[Lamp], eye: DVec3, view: &ViewUniform) {
        let grid = Grid::new(view);
        let mut seen: Vec<(GpuLamp, Place)> = lamps
            .iter()
            .filter(|lamp| lamp.reach > 0.0)
            .map(|lamp| describe(lamp, eye))
            .filter_map(|lamp| Some((lamp, grid.place(lamp.position, lamp.reach)?)))
            .collect();
        if seen.len() > MOST {
            let distance = |lamp: &GpuLamp| lamp.position.length() - lamp.reach;
            seen.sort_unstable_by(|(a, _), (b, _)| distance(a).total_cmp(&distance(b)));
            seen.truncate(MOST);
        }
        self.count = seen.len() as u32;
        if seen.is_empty() {
            return;
        }
        let list: Vec<GpuLamp> = seen.iter().map(|(lamp, _)| *lamp).collect();
        self.list.write(gpu, &list);
        self.masks.write(gpu, &grid.masks(seen.into_iter().map(|(_, place)| place)));
    }
}

fn describe(lamp: &Lamp, eye: DVec3) -> GpuLamp {
    let (direction, edge) = match lamp.cone {
        Some((direction, angle)) => (
            direction.try_normalize().unwrap_or(Vec3::NEG_Y),
            angle.clamp(1.0, 179.0).to_radians().cos(),
        ),
        None => (Vec3::NEG_Y, -1.0),
    };
    GpuLamp {
        position: (lamp.position - eye).as_vec3(),
        reach: lamp.reach,
        color: lamp.color * lamp.intensity,
        size: lamp.reach * 0.01,
        direction,
        edge,
    }
}

/// Colonnes, lignes et tranches qu'une lampe peut éclairer.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    columns: RangeInclusive<usize>,
    rows: RangeInclusive<usize>,
    slices: RangeInclusive<usize>,
}

struct Grid<'a> {
    view: &'a ViewUniform,
    columns: usize,
    rows: usize,
}

impl<'a> Grid<'a> {
    fn new(view: &'a ViewUniform) -> Self {
        let count = (view.size / TILE).ceil().max(Vec2::ONE);
        Self { view, columns: count.x as usize, rows: count.y as usize }
    }

    /// Rien si la lampe n'éclaire que hors de l'image.
    fn place(&self, position: Vec3, reach: f32) -> Option<Place> {
        let view = self.view;
        let along = position.dot(view.forward.xyz());
        let is_flat = view.flags & VIEW_FLAT != 0;
        let span = |axis: Vec3, size: f32, tiles: usize| {
            let aside = position.dot(axis);
            let (low, high) =
                if is_flat { (aside - reach, aside + reach) } else { cone(aside, along, reach) };
            // L'image peut trembler d'un pixel pour le lissage.
            let low = size * 0.5 + low * view.focal - 1.0;
            let high = size * 0.5 + high * view.focal + 1.0;
            let tile = |pixel: f32| ((pixel / TILE) as usize).min(tiles - 1);
            (low < size && high > 0.0).then(|| tile(low)..=tile(high))
        };
        Some(Place {
            columns: span(view.right.xyz(), view.size.x, self.columns)?,
            rows: span(-view.up.xyz(), view.size.y, self.rows)?,
            slices: if is_flat {
                0..=SLICES - 1
            } else {
                slice(along - reach)..=slice(along + reach)
            },
        })
    }

    fn masks(&self, places: impl Iterator<Item = Place>) -> Vec<Mask> {
        let tiles = self.columns * self.rows;
        let mut masks = vec![Mask::default(); tiles + SLICES];
        for (index, place) in places.enumerate() {
            let (word, bit) = (index / 32, 1 << (index % 32));
            for row in place.rows {
                for column in place.columns.clone() {
                    masks[row * self.columns + column][word] |= bit;
                }
            }
            place.slices.for_each(|slice| masks[tiles + slice][word] |= bit);
        }
        masks
    }
}

/// Pentes extrêmes sous lesquelles on voit une boule, dans un plan qui passe par l'œil.
fn cone(aside: f32, along: f32, reach: f32) -> (f32, f32) {
    let away = aside.hypot(along);
    if away <= reach {
        return (f32::NEG_INFINITY, f32::INFINITY);
    }
    let (middle, half) = (aside.atan2(along), (reach / away).asin());
    let slope = |angle: f32| match angle {
        angle if angle <= -FRAC_PI_2 => f32::NEG_INFINITY,
        angle if angle >= FRAC_PI_2 => f32::INFINITY,
        angle => angle.tan(),
    };
    (slope(middle - half), slope(middle + half))
}

/// Quatre tranches chaque fois que la distance double.
fn slice(along: f32) -> usize {
    ((along.max(1.0e-6).log2() * 4.0 + 16.0).max(0.0) as usize).min(SLICES - 1)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dot_core::rng::Rng;
    use glam::{DVec3, Vec2, Vec4Swizzles};

    use super::{Grid, TILE, slice};
    use crate::camera::{Camera, Projection};
    use crate::view::{Moment, ViewUniform};

    fn view(projection: Projection) -> ViewUniform {
        let camera = Camera::looking_at(DVec3::new(3.0, 2.0, -5.0), DVec3::new(0.5, 1.0, 0.0));
        let camera = Camera { projection, ..camera };
        let size = Vec2::new(1000.0, 700.0);
        let now = Moment { camera, size, jitter: Vec2::ZERO, time: 0.0 };
        ViewUniform::new(&now, &now, 1.0, 0, false)
    }

    #[test]
    fn un_point_eclaire_est_dans_le_carreau_et_la_tranche_de_sa_lampe() {
        let mut rng = Rng::new(4);
        for projection in [
            Projection::Perspective { fov: 1.0, near: 0.05 },
            Projection::Flat { height: 20.0, reach: 100.0 },
        ] {
            let view = view(projection);
            let grid = Grid::new(&view);
            let mut checked = 0;
            for _ in 0..40_000 {
                let position = rng.direction() * rng.range(0.0, 40.0);
                let reach = rng.range(0.5, 12.0);
                let lit = position + rng.direction() * rng.range(0.0, reach * 0.999);
                let along = lit.dot(view.forward.xyz());
                let is_flat = matches!(projection, Projection::Flat { .. });
                if along < 0.05 && !is_flat {
                    continue;
                }
                let scale = if is_flat { view.focal } else { view.focal / along };
                let aside = Vec2::new(lit.dot(view.right.xyz()), -lit.dot(view.up.xyz()));
                let pixel = view.size * 0.5 + aside * scale;
                if pixel.cmplt(Vec2::ZERO).any() || pixel.cmpge(view.size).any() {
                    continue;
                }
                let place = grid.place(position, reach).unwrap();
                let tile = (pixel / TILE).as_uvec2();
                assert!(place.columns.contains(&(tile.x as usize)), "{place:?} {pixel}");
                assert!(place.rows.contains(&(tile.y as usize)), "{place:?} {pixel}");
                assert!(is_flat || place.slices.contains(&slice(along)), "{place:?} {along}");
                checked += 1;
            }
            assert!(checked > 1000, "{checked}");
        }
    }

    #[test]
    fn une_lampe_hors_de_l_image_est_ecartee() {
        let view = view(Projection::Perspective { fov: 1.0, near: 0.05 });
        let grid = Grid::new(&view);
        let forward = view.forward.xyz();
        assert_eq!(grid.place(forward * -10.0, 5.0), None);
        assert_eq!(grid.place(forward * 10.0 + view.right.xyz() * 20.0, 5.0), None);
        let place = grid.place(forward * 10.0, 1.0).unwrap();
        assert!(place.columns.count() < 6 && place.rows.count() < 6);
        let around = grid.place(forward * -1.0, 5.0).unwrap();
        assert_eq!((around.columns, around.rows), (0..=15, 0..=10));
    }
}
