use egui::{Color32, CornerRadius, Painter, Rect, Stroke, Vec2, Visuals};

pub const ACCENT: Color32 = Color32::from_rgb(255, 132, 38);
pub const TEXT: Color32 = Color32::from_rgb(214, 216, 221);
pub const FAINT: Color32 = Color32::from_rgb(139, 143, 153);
pub const PANEL: Color32 = Color32::from_rgb(32, 33, 37);
pub const DEEP: Color32 = Color32::from_rgb(22, 23, 26);
pub const LINE: Color32 = Color32::from_rgb(50, 52, 58);
pub const ERROR: Color32 = Color32::from_rgb(255, 106, 96);
/// Couleurs des axes X, Y et Z.
pub const AXES: [Color32; 3] = [
    Color32::from_rgb(232, 92, 92),
    Color32::from_rgb(140, 200, 92),
    Color32::from_rgb(92, 150, 240),
];

const CONTROL: Color32 = Color32::from_rgb(47, 49, 55);
const HOVERED: Color32 = Color32::from_rgb(62, 65, 73);

pub fn install(context: &egui::Context) {
    context.set_theme(egui::Theme::Dark);
    let mut visuals = Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = PANEL;
    visuals.window_stroke = Stroke::new(1.0, LINE);
    visuals.extreme_bg_color = DEEP;
    visuals.faint_bg_color = Color32::from_rgb(37, 38, 43);
    visuals.error_fg_color = ERROR;
    visuals.warn_fg_color = ACCENT;
    visuals.hyperlink_color = ACCENT;
    visuals.selection.bg_fill = Color32::from_rgb(138, 70, 20);
    visuals.selection.stroke = Stroke::new(1.0, Color32::from_rgb(255, 226, 202));
    visuals.slider_trailing_fill = true;
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(6);
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    for (state, fill, text) in [
        (&mut widgets.inactive, CONTROL, TEXT),
        (&mut widgets.hovered, HOVERED, Color32::WHITE),
        (&mut widgets.active, HOVERED, Color32::WHITE),
        (&mut widgets.open, HOVERED, Color32::WHITE),
    ] {
        (state.bg_fill, state.weak_bg_fill) = (fill, fill);
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.0, text);
        state.corner_radius = CornerRadius::same(4);
        state.expansion = 0.0;
    }
    context.set_visuals(visuals);
    context.all_styles_mut(|style| {
        style.spacing.item_spacing = Vec2::new(6.0, 6.0);
        style.spacing.button_padding = Vec2::new(8.0, 3.0);
        style.spacing.interact_size.y = 22.0;
        style.spacing.slider_width = 104.0;
        style.spacing.indent = 14.0;
        style.interaction.selectable_labels = false;
    });
}

/// Dessin de neuf points sur neuf : `#` pour un gros, `o` pour un petit.
pub type Icon = [&'static str; 9];

pub fn icon(painter: &Painter, rect: Rect, icon: &Icon, color: Color32) {
    let step = rect.size().min_elem() / 9.0;
    let corner = rect.center() - Vec2::splat(step * 4.0);
    for (row, line) in icon.iter().enumerate() {
        for (column, mark) in line.bytes().enumerate() {
            let radius = match mark {
                b'#' => 0.47,
                b'o' => 0.27,
                _ => continue,
            };
            let centre = corner + Vec2::new(column as f32, row as f32) * step;
            painter.circle_filled(centre, step * radius, color);
        }
    }
}

pub fn color(rgb: [u8; 3]) -> Color32 {
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}
