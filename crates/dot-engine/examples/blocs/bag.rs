//! Les blocs que le joueur a en main, et la barre qui les montre.

use dot_engine::core::rng::{hash, unit};
use dot_engine::prelude::*;
use dot_engine::{Hud, Input};

use crate::land::{self, POUCH};

/// Teintes sombre et claire de chaque sorte de bloc, dans l'ordre de leurs numéros.
pub const SHADES: [[[u8; 3]; 2]; 21] = [
    [[96, 100, 104], [158, 162, 164]],
    [[44, 48, 54], [84, 90, 100]],
    [[78, 55, 36], [132, 98, 66]],
    [[70, 104, 38], [128, 156, 70]],
    [[196, 170, 116], [230, 212, 164]],
    [[214, 224, 234], [246, 250, 253]],
    [[58, 42, 30], [120, 92, 66]],
    [[42, 74, 32], [106, 148, 70]],
    [[26, 50, 34], [66, 106, 72]],
    [[128, 90, 48], [200, 164, 106]],
    [[112, 52, 38], [180, 108, 78]],
    [[70, 72, 72], [146, 148, 142]],
    [[176, 212, 226], [238, 247, 251]],
    [[255, 176, 84], [255, 226, 160]],
    [[34, 132, 160], [170, 246, 252]],
    [[160, 90, 54], [216, 146, 98]],
    [[16, 52, 60], [60, 112, 110]],
    [[84, 118, 44], [122, 156, 66]],
    [[160, 34, 24], [220, 60, 40]],
    [[74, 70, 170], [120, 116, 226]],
    [[16, 17, 20], [42, 45, 52]],
];

const SLOT: f32 = 20.0;
const GRAIN: i32 = 8;

#[derive(Default)]
pub struct Bag {
    held: usize,
}

impl Bag {
    pub fn kind(&self) -> u8 {
        POUCH[self.held]
    }

    pub fn take(&mut self, kind: u8) {
        if let Some(slot) = POUCH.iter().position(|known| *known == kind) {
            self.held = slot;
        }
    }

    pub fn choose(&mut self, input: &Input) {
        const DIGITS: [Key; 9] = [
            Key::Digit1,
            Key::Digit2,
            Key::Digit3,
            Key::Digit4,
            Key::Digit5,
            Key::Digit6,
            Key::Digit7,
            Key::Digit8,
            Key::Digit9,
        ];
        if let Some(slot) = DIGITS.iter().position(|key| input.pressed(*key)) {
            self.held = slot;
        }
        let bumpers =
            i32::from(input.pressed(Pad::RightBumper)) - i32::from(input.pressed(Pad::LeftBumper));
        let turns = bumpers - input.wheel().round() as i32;
        self.held = (self.held as i32 + turns).rem_euclid(POUCH.len() as i32) as usize;
    }

    pub fn draw(&self, hud: &mut Hud, volume: &Volume) {
        let width = SLOT * POUCH.len() as f32;
        let corner = (hud.at(Anchor::Bottom, 8.0) - Vec2::new(width * 0.5, SLOT)).round();
        for (slot, kind) in POUCH.iter().enumerate() {
            let place = corner + Vec2::X * SLOT * slot as f32;
            let is_held = slot == self.held;
            let frame = if is_held { [255, 255, 255, 235] } else { [14, 17, 24, 170] };
            hud.rect(place, Vec2::splat(SLOT - 1.0), frame);
            hud.rect(place + 1.0, Vec2::splat(SLOT - 3.0), [24, 28, 38, 220]);
            icon(hud, place + Vec2::splat((SLOT - 1.0) * 0.5), *kind);
        }
        let name = volume.kind(self.kind()).map_or("", |kind| kind.name.as_str());
        let above = hud.at(Anchor::Bottom, 8.0) - Vec2::Y * (SLOT + 5.0);
        hud.text(above, name, &Style::default().anchored(Anchor::Bottom));
    }
}

/// Petite face du bloc, un carré par grain.
fn icon(hud: &mut Hud, centre: Vec2, kind: u8) {
    let [dark, light] = SHADES[usize::from(kind) - 1];
    if land::is_plant(kind) {
        hud.rect(centre + Vec2::new(-0.5, -1.0), Vec2::new(1.0, 7.0), [92, 128, 52, 255]);
        let [r, g, b] = light;
        hud.dot(centre - Vec2::Y * 2.5, 7.0, [r, g, b, 255], Shape::Round);
        return;
    }
    let dot = 1.75;
    for y in 0..GRAIN {
        for x in 0..GRAIN {
            let share = unit(hash((x + y * GRAIN) as u32 ^ u32::from(kind) << 8));
            let mix = |part: usize| {
                let (dark, light) = (f32::from(dark[part]), f32::from(light[part]));
                (dark + (light - dark) * share) as u8
            };
            let place = (Vec2::new(x as f32, y as f32) + 0.5 - GRAIN as f32 * 0.5) * dot;
            hud.dot(centre + place, dot, [mix(0), mix(1), mix(2), 255], Shape::Square);
        }
    }
}
