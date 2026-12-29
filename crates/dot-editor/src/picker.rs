//! Choix d'une couleur : saturation et clarté, teinte, code hexadécimal.

use egui::ecolor::Hsva;
use egui::epaint::Mesh;
use egui::{Color32, Id, Pos2, Rect, Response, Sense, Stroke, TextEdit, Ui, Vec2, pos2};

use crate::theme;

const SHADES: usize = 12;
const HUES: usize = 24;

/// Dernière teinte et saturation réglées : le noir et les gris ne les portent pas.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tint {
    hue: f32,
    saturation: f32,
    color: [u8; 3],
}

pub fn show(ui: &mut Ui, color: &mut [u8; 3]) -> bool {
    let id = Id::unique("couleur choisie");
    let known: Option<Tint> = ui.data(|data| data.get_temp(id));
    let mut hsv = Hsva::from_srgb(*color);
    if let Some(tint) = known.filter(|tint| tint.color == *color) {
        (hsv.h, hsv.s) = (tint.hue, tint.saturation);
    }
    let old = hsv;
    let width = ui.available_width();

    let (square, response) = drag_area(ui, Vec2::new(width, 118.0));
    if let Some(spot) = response.interact_pointer_pos() {
        let share = (spot - square.min) / square.size();
        hsv.s = share.x.clamp(0.0, 1.0);
        hsv.v = 1.0 - share.y.clamp(0.0, 1.0);
    }
    let (bar, response) = drag_area(ui, Vec2::new(width, 14.0));
    if let Some(spot) = response.interact_pointer_pos() {
        hsv.h = ((spot.x - bar.left()) / bar.width()).clamp(0.0, 0.9999);
    }

    paint_grid(ui, square, [SHADES, SHADES], |x, y| Hsva::new(hsv.h, x, 1.0 - y, 1.0));
    paint_grid(ui, bar, [HUES, 1], |x, _| Hsva::new(x, 1.0, 1.0, 1.0));
    let knob = square.min + Vec2::new(hsv.s, 1.0 - hsv.v) * square.size();
    ring(ui, knob, hsv.into());
    let knob = pos2(bar.left() + hsv.h * bar.width(), bar.center().y);
    ring(ui, knob, Hsva::new(hsv.h, 1.0, 1.0, 1.0).into());

    let is_changed = hsv != old;
    if is_changed {
        *color = hsv.to_srgb();
        let tint = Tint { hue: hsv.h, saturation: hsv.s, color: *color };
        ui.data_mut(|data| data.insert_temp(id, tint));
    }
    code(ui, color) || is_changed
}

fn drag_area(ui: &mut Ui, size: Vec2) -> (Rect, Response) {
    ui.allocate_exact_size(size, Sense::click_and_drag())
}

fn ring(ui: &Ui, centre: Pos2, fill: Color32) {
    ui.painter().circle(centre, 6.5, fill, Stroke::new(2.0, Color32::WHITE));
    ui.painter().circle_stroke(centre, 8.0, Stroke::new(1.0, Color32::from_black_alpha(110)));
}

fn paint_grid(ui: &Ui, area: Rect, [across, down]: [usize; 2], tone: impl Fn(f32, f32) -> Hsva) {
    let mut mesh = Mesh::default();
    for row in 0..=down {
        for column in 0..=across {
            let share = Vec2::new(column as f32 / across as f32, row as f32 / down as f32);
            mesh.colored_vertex(area.min + share * area.size(), tone(share.x, share.y).into());
            if row < down && column < across {
                let corner = (row * (across + 1) + column) as u32;
                let below = corner + across as u32 + 1;
                mesh.add_triangle(corner, corner + 1, below);
                mesh.add_triangle(corner + 1, below, below + 1);
            }
        }
    }
    ui.painter().add(mesh);
}

/// Champ hexadécimal. Le texte en cours de saisie est gardé tant qu'il n'est pas complet.
fn code(ui: &mut Ui, color: &mut [u8; 3]) -> bool {
    let id = Id::unique("code de couleur");
    let [red, green, blue] = *color;
    let current = format!("#{red:02x}{green:02x}{blue:02x}");
    let draft: Option<String> = ui.data(|data| data.get_temp(id));
    let mut text = draft.unwrap_or_else(|| current.clone());
    let mut is_changed = false;
    ui.horizontal(|ui| {
        let (sample, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
        ui.painter().rect_filled(sample, 4.0, theme::color(*color));
        let field = ui.add(TextEdit::singleline(&mut text).char_limit(7).desired_width(74.0));
        if field.changed()
            && let Some(new) = parse(&text)
        {
            is_changed = new != *color;
            *color = new;
        }
        let is_kept = field.has_focus();
        ui.data_mut(|data| {
            data.remove::<String>(id);
            if is_kept {
                data.insert_temp(id, text);
            }
        });
    });
    is_changed
}

/// Lit `#rrggbb`, `rrggbb` ou `#rgb`.
fn parse(text: &str) -> Option<[u8; 3]> {
    let digits: Vec<u8> = text
        .trim()
        .trim_start_matches('#')
        .chars()
        .map(|digit| digit.to_digit(16).map(|value| value as u8))
        .collect::<Option<_>>()?;
    match digits[..] {
        [r, g, b] => Some([r, g, b].map(|value| value * 17)),
        [a, b, c, d, e, f] => Some([a * 16 + b, c * 16 + d, e * 16 + f]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn les_codes_de_couleur_courants_se_lisent() {
        assert_eq!(parse("#f07034"), Some([240, 112, 52]));
        assert_eq!(parse(" F07034 "), Some([240, 112, 52]));
        assert_eq!(parse("#fa0"), Some([255, 170, 0]));
        assert_eq!(parse("#fa"), None);
        assert_eq!(parse("#éé"), None);
    }
}
