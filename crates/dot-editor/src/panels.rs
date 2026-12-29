//! Menus, réglages des outils, groupes et matières.

use dot_core::Joint;
use dot_format::{Dot, Facing, Group, Material, Motion, Shape};
use dot_material::{Defaults, Program, library};
use egui::{
    Align, Button, CentralPanel, Color32, ComboBox, DragValue, Event, Frame, Key, Layout, Margin,
    Modal, Panel, Response, RichText, ScrollArea, Sense, Slider, Stroke, StrokeKind, TextEdit,
    TextureId, Ui, Vec2,
};
use glam::{EulerRot, Quat, Vec3};

use crate::editor::{Action, CubeAct, Dialog, Draft, Editor, Reach, Solid, Tool, spaced};
use crate::files::Answer;
use crate::gizmo::Mode;
use crate::rescue::age_text;
use crate::stage::{Light, floor_step};
use crate::theme;
use crate::tools::{self, Relief};
use crate::view::Side;
use crate::{picker, viewport};

const SHAPES_PER_ROW: usize = 5;

/// Dessine toute l'interface et traite les commandes.
pub fn show(editor: &mut Editor, ui: &mut Ui, picture: TextureId) {
    let (time, elapsed) = ui.input(|input| (input.time, input.stable_dt.min(0.1)));
    editor.time = time;
    let is_waiting = editor.poll();
    editor.settle();
    let is_playing = editor.timeline.advance(editor.document.frame(), elapsed);
    let is_turning = editor.view.advance(elapsed);
    if is_waiting || is_playing || is_turning {
        ui.ctx().request_repaint();
    }
    if let Some(delay) = editor.keep_safe() {
        ui.ctx().request_repaint_after_secs(delay.max(0.05) as f32);
    }
    shortcuts(editor, ui);

    let bar = Frame::new().fill(theme::PANEL).inner_margin(Margin::symmetric(8, 4));
    Panel::top("menus").frame(bar).show(ui, |ui| menus(editor, ui));
    Panel::bottom("état").frame(bar).show(ui, |ui| status(editor, ui));
    if editor.timeline.is_open {
        Panel::bottom("temps").frame(bar).default_size(168.0).resizable(true).show(ui, |ui| {
            let group = editor.ink.group;
            editor.timeline.show(&mut editor.document, group, ui);
            ui.take_available_space();
        });
    }
    let strip = Frame::new().fill(theme::DEEP).inner_margin(Margin::same(5));
    Panel::left("outils").frame(strip).resizable(false).exact_size(46.0).show(ui, |ui| {
        toolbox(editor, ui);
    });
    let side = Frame::new().fill(theme::PANEL).inner_margin(Margin::same(10));
    Panel::left("réglages").frame(side).default_size(232.0).resizable(true).show(ui, |ui| {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| settings(editor, ui));
    });
    Panel::right("modèle").frame(side).default_size(268.0).resizable(true).show(ui, |ui| {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            groups(editor, ui);
            ui.add_space(8.0);
            pose(editor, ui);
            ui.add_space(8.0);
            materials(editor, ui);
        });
    });
    CentralPanel::no_frame().show(ui, |ui| viewport::show(editor, ui, picture));
    dialogs(editor, ui);

    let is_idle = editor.gesture.is_none()
        && !ui.input(|input| input.pointer.any_down())
        && !ui.ctx().text_edit_focused();
    if is_idle {
        editor.document.commit();
    }
    editor.settle();
}

fn shortcuts(editor: &mut Editor, ui: &Ui) {
    if editor.dialog.is_some() || editor.busy().is_some_and(|(_, is_blocking)| is_blocking) {
        return;
    }
    let is_typing = ui.ctx().text_edit_focused();
    let events = ui.input(|input| input.events.clone());
    let known = Action::with_shortcuts();
    for event in events {
        let Event::Key { key, physical_key, pressed: true, modifiers, repeat } = event else {
            continue;
        };
        // Sur un clavier français, la rangée des chiffres donne des lettres accentuées.
        let digits = Key::Num0 as u8..=Key::Num9 as u8;
        let digit = physical_key.filter(|key| digits.contains(&(*key as u8)));
        let key = digit.unwrap_or(key);
        let is_shifted = modifiers.shift && !matches!(key, Key::Plus | Key::F1) && digit.is_none();
        let action = known.iter().find(|(_, shortcut)| {
            shortcut.logical_key == key
                && shortcut.modifiers.command == modifiers.command
                && shortcut.modifiers.shift == is_shifted
                && !modifiers.alt
        });
        let Some((action, shortcut)) = action else { continue };
        let may_repeat =
            matches!(action, Action::Undo | Action::Redo | Action::Grow | Action::Shrink);
        // En cours de saisie, seules les commandes sur le fichier gardent leur sens.
        let is_for_text = is_typing
            && (!shortcut.modifiers.command
                || matches!(action, Action::Undo | Action::Redo | Action::ChooseAll));
        if is_for_text || (repeat && !may_repeat) {
            continue;
        }
        if editor.gesture.is_some() {
            if *action == Action::ChooseNone {
                viewport::abandon(editor);
            }
            continue;
        }
        editor.act(*action);
    }
}

fn menus(editor: &mut Editor, ui: &mut Ui) {
    egui::MenuBar::new().ui(ui, |ui| {
        ui.menu_button("Fichier", |ui| {
            entry(editor, ui, Action::New, true);
            entry(editor, ui, Action::Open, true);
            entry(editor, ui, Action::Import, true);
            ui.separator();
            entry(editor, ui, Action::Save, true);
            entry(editor, ui, Action::SaveAs, true);
            ui.separator();
            entry(editor, ui, Action::Quit, true);
        });
        ui.menu_button("Édition", |ui| {
            let (can_undo, can_redo) = (editor.document.can_undo(), editor.document.can_redo());
            entry(editor, ui, Action::Undo, can_undo);
            entry(editor, ui, Action::Redo, can_redo);
            ui.separator();
            for axis in 0..3 {
                entry(editor, ui, Action::Mirror(axis), true);
            }
        });
        ui.menu_button("Sélection", |ui| {
            let has_chosen = editor.document.state().chosen() > 0;
            entry(editor, ui, Action::ChooseAll, true);
            entry(editor, ui, Action::ChooseNone, has_chosen);
            entry(editor, ui, Action::Invert, true);
            entry(editor, ui, Action::Linked, has_chosen);
            ui.separator();
            entry(editor, ui, Action::Duplicate, has_chosen);
            entry(editor, ui, Action::Remove, has_chosen);
            ui.separator();
            restyle(editor, ui, has_chosen);
        });
        ui.menu_button("Vue", |ui| {
            entry(editor, ui, Action::Frame, true);
            Side::ALL.into_iter().for_each(|side| entry(editor, ui, Action::Face(side), true));
            ui.separator();
            entry(editor, ui, Action::Flatten, true);
            entry(editor, ui, Action::Floor, true);
            entry(editor, ui, Action::Timeline, true);
        });
        ui.menu_button("Aide", |ui| entry(editor, ui, Action::Keys, true));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for light in Light::ALL.into_iter().rev() {
                ui.selectable_value(&mut editor.light, light, light.name());
            }
            ui.weak("Lumière");
            ui.separator();
            let mut is_open = editor.timeline.is_open;
            if ui.toggle_value(&mut is_open, "Animations").on_hover_text("T").clicked() {
                editor.act(Action::Timeline);
            }
        });
    });
}

fn entry(editor: &mut Editor, ui: &mut Ui, action: Action, is_enabled: bool) {
    let keys = action.shortcut().map(|shortcut| keys_of(shortcut.modifiers, shortcut.logical_key));
    let button = Button::new(action.name()).shortcut_text(keys.unwrap_or_default());
    if ui.add_enabled(is_enabled, button).clicked() {
        editor.act(action);
        ui.close();
    }
}

fn keys_of(modifiers: egui::Modifiers, key: Key) -> String {
    let name = match key {
        Key::Escape => "Échap",
        Key::Delete => "Suppr",
        Key::Space => "Espace",
        Key::Plus => "+",
        Key::Minus => "-",
        key => key.symbol_or_name(),
    };
    let control = if modifiers.command { "Ctrl+" } else { "" };
    let shift = if modifiers.shift { "Maj+" } else { "" };
    format!("{control}{shift}{name}")
}

fn restyle(editor: &mut Editor, ui: &mut Ui, has_chosen: bool) {
    let (ink, poses) = (editor.ink, editor.poses());
    let document = &mut editor.document;
    let [red, green, blue] = ink.color;
    let mut button = |ui: &mut Ui, name: &str, change: &dyn Fn(&mut Dot)| {
        if ui.add_enabled(has_chosen, Button::new(name)).clicked() {
            tools::restyle_chosen(document, change);
            ui.close();
        }
    };
    button(ui, "Appliquer la couleur", &|dot| {
        (dot.color[0], dot.color[1], dot.color[2]) = (red, green, blue);
    });
    button(ui, "Appliquer la matière", &|dot| dot.material = ink.material);
    button(ui, "Appliquer la police", &|dot| dot.shape = ink.shape);
    if ui.add_enabled(has_chosen, Button::new("Passer dans le groupe actif")).clicked() {
        tools::regroup_chosen(&mut editor.document, &poses, ink.group);
        ui.close();
    }
}

fn status(editor: &mut Editor, ui: &mut Ui) {
    ui.horizontal(|ui| {
        let is_past = editor.notice.as_ref().is_some_and(|notice| notice.until < editor.time);
        if is_past {
            editor.notice = None;
        }
        match (&editor.notice, editor.busy()) {
            (_, Some((label, false))) => {
                ui.spinner();
                ui.label(label);
            }
            (Some(notice), _) => {
                let tone = if notice.is_error { theme::ERROR } else { theme::ACCENT };
                ui.colored_label(tone, &notice.text);
                ui.ctx().request_repaint_after_secs((notice.until - editor.time).max(0.1) as f32);
            }
            _ => {
                ui.label(RichText::new(editor.tool.hint()).color(theme::FAINT));
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let state = editor.document.state();
            let chosen = state.chosen();
            ui.label(format!("{} points", spaced(state.len())));
            if chosen > 0 {
                ui.colored_label(theme::ACCENT, format!("{} sélectionnés", spaced(chosen)));
            }
            let step = floor_step(&editor.view);
            ui.weak(format!("carreau {}", length_text(step)));
        });
    });
}

fn length_text(length: f32) -> String {
    let (scale, unit) = match length {
        ..0.0095 => (1000.0, "mm"),
        ..0.95 => (100.0, "cm"),
        ..950.0 => (1.0, "m"),
        _ => (0.001, "km"),
    };
    let value = f64::from(length) * scale;
    let decimals = if value < 10.0 { 2 } else { 1 };
    let text = format!("{value:.decimals$}");
    format!("{} {unit}", text.trim_end_matches('0').trim_end_matches('.'))
}

fn toolbox(editor: &mut Editor, ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 4.0;
    for tool in Tool::ALL {
        let is_active = editor.tool == tool;
        let (area, response) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
        let fill = match (is_active, response.hovered()) {
            (true, _) => theme::ACCENT,
            (_, true) => Color32::from_rgb(52, 54, 61),
            _ => Color32::TRANSPARENT,
        };
        ui.painter().rect_filled(area, 6.0, fill);
        let tone = if is_active { theme::DEEP } else { theme::TEXT };
        theme::icon(ui.painter(), area.shrink(6.5), tool.icon(), tone);
        let keys = keys_of(egui::Modifiers::NONE, tool.key());
        let label = format!("{} ({keys})", tool.name());
        name(&response, tool.name(), is_active);
        if response.on_hover_text(label).clicked() {
            editor.tool = tool;
        }
    }
}

/// Nomme un bouton dessiné à la main, pour les lecteurs d'écran.
fn name(response: &Response, name: &str, is_active: bool) {
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, is_active, name.to_owned())
    });
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(14.0).strong().color(Color32::WHITE));
}

/// Champ numérique précédé de son nom.
fn number(ui: &mut Ui, name: &str, value: DragValue<'_>) -> Response {
    ui.horizontal(|ui| {
        ui.label(name);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_sized(Vec2::new(78.0, ui.spacing().interact_size.y), value)
        })
        .inner
    })
    .inner
}

fn share(ui: &mut Ui, name: &str, value: &mut f32) -> Response {
    ui.horizontal(|ui| {
        ui.label(name);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(Slider::new(value, 0.0..=1.0).fixed_decimals(2))
        })
        .inner
    })
    .inner
}

/// Longueur affichée dans une unité adaptée à sa taille, et lue dans n'importe laquelle.
fn length(value: &mut f32) -> DragValue<'_> {
    let speed = (*value * 0.01).max(1.0e-5);
    DragValue::new(value)
        .range(1.0e-5..=1.0e4)
        .speed(speed)
        .custom_formatter(|value, _| length_text(value as f32))
        .custom_parser(parse_length)
}

fn parse_length(text: &str) -> Option<f64> {
    let text = text.trim().replace(',', ".");
    let start = text.find(|c: char| c.is_alphabetic()).unwrap_or(text.len());
    let (number, unit) = text.split_at(start);
    let scale = match unit.trim() {
        "" | "m" => 1.0,
        "mm" => 0.001,
        "cm" => 0.01,
        "km" => 1000.0,
        _ => return None,
    };
    Some(number.trim().parse::<f64>().ok()? * scale)
}

fn settings(editor: &mut Editor, ui: &mut Ui) {
    title(ui, editor.tool.name());
    ui.add_space(2.0);
    match editor.tool {
        Tool::Move => {
            ui.horizontal(|ui| {
                for (mode, name) in
                    [(Mode::Move, "Déplacer"), (Mode::Turn, "Tourner"), (Mode::Scale, "Agrandir")]
                {
                    ui.selectable_value(&mut editor.choices.mode, mode, name);
                }
            });
            let has_chosen = editor.document.state().chosen() > 0;
            let what =
                if has_chosen { "Agit sur la sélection" } else { "Agit sur le groupe actif" };
            ui.weak(what);
        }
        Tool::Choose => {
            for (reach, name) in [
                (Reach::Brush, "Au pinceau"),
                (Reach::Rectangle, "Dans un rectangle"),
                (Reach::Group, "Tout un groupe"),
            ] {
                ui.selectable_value(&mut editor.choices.reach, reach, name);
            }
            if editor.choices.reach == Reach::Rectangle {
                ui.checkbox(&mut editor.choices.is_through, "Atteindre aussi les faces cachées");
            }
            if editor.choices.reach == Reach::Brush {
                number(ui, "Rayon", length(&mut editor.brush.radius));
            }
        }
        Tool::Lay => {
            number(ui, "Rayon", length(&mut editor.brush.radius));
            let rise = DragValue::new(&mut editor.brush.rise).range(-4.0..=20.0).speed(0.02);
            number(ui, "Hauteur", rise.suffix(" points"))
                .on_hover_text("Au-dessus de zéro, les points forment une nouvelle couche");
        }
        Tool::Cubes => cube_settings(editor, ui),
        Tool::Volume => volume_settings(editor, ui),
        Tool::Paint => {
            number(ui, "Rayon", length(&mut editor.brush.radius));
            share(ui, "Force", &mut editor.brush.strength);
            share(ui, "Dureté", &mut editor.brush.hardness);
        }
        Tool::Dress => {
            number(ui, "Rayon", length(&mut editor.brush.radius));
            ui.checkbox(&mut editor.choices.dressing.material, "Matière");
            ui.checkbox(&mut editor.choices.dressing.shape, "Police");
            ui.checkbox(&mut editor.choices.dressing.size, "Taille des points");
        }
        Tool::Sculpt => {
            ui.horizontal_wrapped(|ui| {
                for (relief, name) in [
                    (Relief::Raise, "Gonfler"),
                    (Relief::Dig, "Creuser"),
                    (Relief::Smooth, "Lisser"),
                    (Relief::Flatten, "Aplatir"),
                ] {
                    ui.selectable_value(&mut editor.choices.relief, relief, name);
                }
            });
            number(ui, "Rayon", length(&mut editor.brush.radius));
            share(ui, "Force", &mut editor.brush.strength);
            share(ui, "Dureté", &mut editor.brush.hardness);
        }
        Tool::Erase => {
            number(ui, "Rayon", length(&mut editor.brush.radius));
        }
        Tool::Pick => {
            ui.weak("Alt donne la pipette avec n'importe quel outil");
        }
    }
    if !matches!(editor.tool, Tool::Move | Tool::Pick) {
        ui.horizontal(|ui| {
            ui.label("Symétrie");
            for (axis, name) in ["X", "Y", "Z"].into_iter().enumerate() {
                let is_on = &mut editor.brush.symmetry[axis];
                if ui.add(Button::new(name).selected(*is_on)).clicked() {
                    *is_on = !*is_on;
                }
            }
        });
    }
    ui.add_space(6.0);
    ui.separator();
    ink(editor, ui);
}

fn cube_settings(editor: &mut Editor, ui: &mut Ui) {
    ui.horizontal(|ui| {
        for (act, name) in
            [(CubeAct::Add, "Poser"), (CubeAct::Remove, "Retirer"), (CubeAct::Paint, "Peindre")]
        {
            ui.selectable_value(&mut editor.choices.cubes, act, name);
        }
    });
    let width = DragValue::new(&mut editor.choices.cube_side).range(1..=16).speed(0.05);
    number(ui, "Largeur", width.suffix(" cubes"));
    match editor.document.frame().grid {
        Some(grid) => {
            ui.horizontal(|ui| {
                ui.label("Côté d'un cube");
                ui.weak(length_text(grid.cell));
            });
        }
        None => {
            number(ui, "Côté d'un cube", length(&mut editor.choices.cube));
        }
    }
}

fn volume_settings(editor: &mut Editor, ui: &mut Ui) {
    let volume = &mut editor.choices.volume;
    ui.horizontal_wrapped(|ui| {
        for solid in Solid::ALL {
            ui.selectable_value(&mut volume.solid, solid, solid.name());
        }
    });
    let is_round = !matches!(volume.solid, Solid::Cuboid | Solid::Plane);
    let across = if is_round { "Diamètre" } else { "Largeur" };
    number(ui, across, length(&mut volume.size.x));
    if !matches!(volume.solid, Solid::Sphere | Solid::Plane) {
        let name = if volume.solid == Solid::Torus { "Épaisseur" } else { "Hauteur" };
        number(ui, name, length(&mut volume.size.y));
    }
    if !is_round {
        number(ui, "Profondeur", length(&mut volume.size.z));
    }
    ui.checkbox(&mut volume.is_sunk, "À moitié enfoui");
}

/// Couleur, taille, police et matière des points posés.
fn ink(editor: &mut Editor, ui: &mut Ui) {
    title(ui, "Points");
    picker::show(ui, &mut editor.ink.color);
    palette(editor, ui);
    ui.add_space(4.0);
    if editor.tool != Tool::Cubes {
        number(ui, "Taille", length(&mut editor.ink.size));
        shapes(editor, ui);
    }
    let names: Vec<String> =
        editor.document.frame().materials.iter().map(|material| material.name.clone()).collect();
    ui.horizontal(|ui| {
        ui.label("Matière");
        ComboBox::from_id_salt("matière").selected_text(&editor.material().name).show_ui(
            ui,
            |ui| {
                for (index, name) in names.iter().enumerate() {
                    ui.selectable_value(&mut editor.ink.material, index as u8, name);
                }
            },
        );
    });
}

fn palette(editor: &mut Editor, ui: &mut Ui) {
    let mut gone = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(3.0);
        ui.horizontal_wrapped(|ui| {
            for (index, color) in editor.palette.iter().enumerate() {
                let (area, response) = ui.allocate_exact_size(Vec2::splat(17.0), Sense::click());
                ui.painter().circle_filled(area.center(), 8.0, theme::color(*color));
                if *color == editor.ink.color {
                    let ring = Stroke::new(1.5, Color32::WHITE);
                    ui.painter().circle_stroke(area.center(), 8.5, ring);
                }
                if response.clicked() {
                    editor.ink.color = *color;
                }
                if response.secondary_clicked() {
                    gone = Some(index);
                }
                response.on_hover_text("Clic droit : retirer de la palette");
            }
        });
    });
    if let Some(index) = gone {
        editor.palette.remove(index);
    }
}

/// Une vignette par police, dessinée avec elle.
fn shapes(editor: &mut Editor, ui: &mut Ui) {
    let custom: Vec<String> =
        editor.document.frame().shapes.iter().map(|shape| shape.name.clone()).collect();
    let known = Shape::ALL.into_iter().filter(|shape| *shape != Shape::Cube);
    let side = ((ui.available_width() + 4.0) / SHAPES_PER_ROW as f32 - 4.0).clamp(20.0, 34.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(4.0);
        ui.horizontal_wrapped(|ui| {
            for shape in known {
                let (area, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                let is_active = editor.ink.shape == shape.id();
                tile(ui, area, is_active, response.hovered());
                let tone = if is_active { theme::ACCENT } else { theme::TEXT };
                draw_shape(ui.painter(), area.center(), side * 0.27, shape, tone);
                name(&response, shape.name(), is_active);
                if response.on_hover_text(shape.name()).clicked() {
                    editor.ink.shape = shape.id();
                }
            }
            for (index, name) in custom.iter().enumerate() {
                let id = dot_format::FIRST_CUSTOM_SHAPE + index as u8;
                if ui.selectable_label(editor.ink.shape == id, name).clicked() {
                    editor.ink.shape = id;
                }
            }
        });
    });
}

fn tile(ui: &Ui, area: egui::Rect, is_active: bool, is_hovered: bool) {
    ui.painter().rect_filled(area, 4.0, theme::DEEP);
    if is_active || is_hovered {
        let tone = if is_active { theme::ACCENT } else { theme::FAINT };
        ui.painter().rect_stroke(area, 4.0, Stroke::new(1.0, tone), StrokeKind::Inside);
    }
}

fn draw_shape(
    painter: &egui::Painter,
    centre: egui::Pos2,
    radius: f32,
    shape: Shape,
    tone: Color32,
) {
    let corners = |count: usize, turn: f32, inner: Option<f32>| {
        let steps = if inner.is_some() { count * 2 } else { count };
        let spot = |index: usize| {
            let angle = turn + index as f32 / steps as f32 * std::f32::consts::TAU;
            let reach = inner.filter(|_| index % 2 == 1).unwrap_or(1.0) * radius;
            centre + Vec2::new(angle.sin(), -angle.cos()) * reach
        };
        (0..steps).map(spot).collect::<Vec<_>>()
    };
    let fill = |points| egui::Shape::convex_polygon(points, tone, Stroke::NONE);
    let quarter = std::f32::consts::FRAC_PI_4;
    match shape {
        Shape::Round => {
            painter.circle_filled(centre, radius, tone);
        }
        Shape::Soft => {
            for step in 0..6 {
                let share = 1.0 - step as f32 / 6.0;
                painter.circle_filled(centre, radius * share, tone.gamma_multiply(0.26));
            }
        }
        Shape::Ring => {
            painter.circle_stroke(centre, radius * 0.75, Stroke::new(radius * 0.45, tone));
        }
        Shape::Square | Shape::Cube => {
            painter.add(fill(corners(4, quarter, None)));
        }
        Shape::Diamond => {
            painter.add(fill(corners(4, 0.0, None)));
        }
        Shape::Triangle => {
            painter.add(fill(corners(3, 0.0, None)));
        }
        Shape::Hexagon => {
            painter.add(fill(corners(6, quarter * 2.0 / 3.0, None)));
        }
        Shape::Plus => {
            let (long, short) = (radius * 2.0, radius * 0.68);
            for size in [Vec2::new(long, short), Vec2::new(short, long)] {
                painter.rect_filled(egui::Rect::from_center_size(centre, size), 0.0, tone);
            }
        }
        Shape::Star => {
            // Une étoile n'est pas convexe : on la remplit pointe par pointe.
            let rim = corners(5, 0.0, Some(0.45));
            for tip in (0..10).step_by(2) {
                painter.add(fill(vec![centre, rim[(tip + 9) % 10], rim[tip], rim[tip + 1]]));
            }
        }
    }
}

fn groups(editor: &mut Editor, ui: &mut Ui) {
    ui.horizontal(|ui| {
        title(ui, "Groupes");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let is_last = editor.document.frame().groups.len() == 1;
            let remove = Button::new("Retirer").small();
            let remove = ui.add_enabled(!is_last, remove).on_hover_text("Avec ses points");
            if remove.clicked() && !editor.document.remove_group(editor.ink.group) {
                editor.complain("Il faut garder au moins un groupe");
            }
            if ui.small_button("Ajouter").on_hover_text("Dans le groupe actif").clicked() {
                let name = format!("groupe {}", editor.document.frame().groups.len());
                let parent = Some(editor.ink.group);
                editor.ink.group = editor.document.add_group(&name, parent);
            }
        });
    });
    editor.settle();
    let mut counts = vec![0usize; editor.document.frame().groups.len()];
    for (key, chunk) in &editor.document.state().chunks {
        counts[usize::from(key.0)] += chunk.dots.len();
    }
    let mut change = None;
    let area = Frame::new().fill(theme::DEEP).corner_radius(4.0).inner_margin(4.0);
    area.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ScrollArea::vertical().id_salt("arbre").max_height(220.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (index, depth) in tree_order(&editor.document.frame().groups) {
                group_row(editor, ui, index, depth, counts[usize::from(index)], &mut change);
            }
        });
    });
    if let Some((group, parent)) = change {
        match editor.document.set_parent(group, parent) {
            Some(group) => editor.ink.group = group,
            None => editor.complain("Un groupe ne peut pas dépendre d'un de ses enfants"),
        }
    }
}

/// Groupes rangés chacun sous son parent, avec leur profondeur.
fn tree_order(groups: &[Group]) -> Vec<(u16, usize)> {
    let mut order = Vec::with_capacity(groups.len());
    let mut stack: Vec<(u16, usize)> = Vec::new();
    let children = |parent: Option<u16>| {
        let all = groups.iter().enumerate().rev();
        all.filter(move |(_, group)| group.parent == parent).map(|(index, _)| index as u16)
    };
    stack.extend(children(None).map(|index| (index, 0)));
    while let Some((index, depth)) = stack.pop() {
        order.push((index, depth));
        stack.extend(children(Some(index)).map(|child| (child, depth + 1)));
    }
    order
}

fn group_row(
    editor: &mut Editor,
    ui: &mut Ui,
    index: u16,
    depth: usize,
    count: usize,
    change: &mut Option<(u16, Option<u16>)>,
) {
    let group = &editor.document.frame().groups[usize::from(index)];
    let (name, is_visible) = (group.name.clone(), group.visible);
    let is_active = editor.ink.group == index;
    ui.horizontal(|ui| {
        ui.add_space(depth.min(12) as f32 * 12.0);
        let (eye, response) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::click());
        let tone = if is_visible { theme::TEXT } else { theme::FAINT };
        if is_visible {
            ui.painter().circle_filled(eye.center(), 4.0, tone);
        } else {
            ui.painter().circle_stroke(eye.center(), 4.0, Stroke::new(1.0, tone));
        }
        self::name(&response, "Visible", is_visible);
        if response.on_hover_text("Montrer ou cacher").clicked() {
            editor.document.edit_frame(|frame| {
                let group = &mut frame.groups[usize::from(index)];
                group.visible = !group.visible;
            });
        }
        if editor.renaming == Some(index) {
            let mut text = name;
            let field = ui.add(TextEdit::singleline(&mut text).char_limit(80).desired_width(130.0));
            if field.changed() {
                editor.document.edit_frame(|frame| {
                    frame.groups[usize::from(index)].name = text;
                });
            }
            if field.lost_focus() {
                editor.renaming = None;
            } else {
                field.request_focus();
            }
            return;
        }
        let text = RichText::new(&name).color(if is_visible { theme::TEXT } else { theme::FAINT });
        let button = Button::selectable(is_active, text)
            .right_text(RichText::new(spaced(count)).small().color(theme::FAINT))
            .sense(Sense::click_and_drag())
            .min_size(Vec2::new(ui.available_width(), 0.0));
        let response = ui.add(button);
        response.dnd_set_drag_payload(index);
        if let Some(dropped) = response.dnd_release_payload::<u16>() {
            *change = Some((*dropped, Some(index)));
        }
        if response.dnd_hover_payload::<u16>().is_some() {
            let ring = Stroke::new(1.0, theme::ACCENT);
            ui.painter().rect_stroke(response.rect, 4.0, ring, StrokeKind::Inside);
        }
        if response.clicked() {
            editor.ink.group = index;
        }
        if response.double_clicked() {
            editor.renaming = Some(index);
        }
        response.context_menu(|ui| {
            if ui.button("Renommer").clicked() {
                editor.renaming = Some(index);
                ui.close();
            }
            if ui.button("Sortir de son parent").clicked() {
                *change = Some((index, None));
                ui.close();
            }
        });
    });
}

fn axes(ui: &mut Ui, name: &str, value: &mut Vec3, speed: f32, suffix: &str) -> bool {
    let mut is_changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let label = ui.label(name).rect.width();
        ui.add_space((58.0 - label).max(0.0));
        let width = ((ui.available_width() - 8.0) / 3.0).max(40.0);
        for axis in 0..3 {
            let field = DragValue::new(&mut value[axis]).speed(speed).max_decimals(3);
            let size = Vec2::new(width, ui.spacing().interact_size.y);
            let response = ui.add_sized(size, field.suffix(suffix));
            let foot = response.rect.left_bottom()..=response.rect.right_bottom();
            let line = [*foot.start(), *foot.end()];
            ui.painter().line_segment(line, Stroke::new(1.5, theme::AXES[axis]));
            is_changed |= response.changed();
        }
    });
    is_changed
}

/// Placement du groupe actif, à l'instant affiché si une animation est ouverte.
fn pose(editor: &mut Editor, ui: &mut Ui) {
    let index = usize::from(editor.ink.group);
    let is_animating = editor.timeline.is_animating(editor.document.frame());
    title(ui, if is_animating { "Pose à cet instant" } else { "Placement" });
    let old = editor.timeline.joints(editor.document.frame())[index];
    let mut joint = old;
    let speed = (editor.view.aim().distance * 0.002).max(1.0e-5);
    let mut is_changed = axes(ui, "Position", &mut joint.translation, speed, "");
    let (x, y, z) = joint.rotation.to_euler(EulerRot::XYZ);
    let mut angles = Vec3::new(x, y, z).map(tidy_degrees);
    if axes(ui, "Rotation", &mut angles, 0.5, "°") {
        let [x, y, z] = angles.to_array().map(f32::to_radians);
        joint.rotation = Quat::from_euler(EulerRot::XYZ, x, y, z).normalize();
        is_changed = true;
    }
    let scale = DragValue::new(&mut joint.scale).range(0.001..=1000.0).speed(0.005);
    is_changed |= number(ui, "Échelle", scale.max_decimals(3)).changed();
    if is_changed {
        editor.set_joint(joint);
    }
    if is_animating {
        return;
    }
    let mut pivot = Vec3::from(editor.group().pivot);
    if axes(ui, "Pivot", &mut pivot, speed, "") {
        editor.set_pivot(pivot);
    }
    ui.horizontal(|ui| {
        if ui.small_button("Pivot au centre").clicked()
            && let Some(middle) = editor.middle_of(editor.ink.group)
        {
            editor.set_pivot(middle);
        }
        if ui.small_button("Remettre à zéro").clicked() {
            let rest = Joint { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: 1.0 };
            editor.set_joint(rest);
        }
    });
}

/// Angle en degrés, débarrassé des poussières de calcul.
fn tidy_degrees(angle: f32) -> f32 {
    let degrees = (angle.to_degrees() * 1000.0).round() / 1000.0;
    if degrees == 0.0 { 0.0 } else { degrees }
}

fn materials(editor: &mut Editor, ui: &mut Ui) {
    ui.horizontal(|ui| {
        title(ui, "Matières");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let count = editor.document.frame().materials.len();
            if ui.add_enabled(count > 1, Button::new("Retirer").small()).clicked() {
                editor.document.remove_material(editor.ink.material);
                editor.settle();
            }
            if count < dot_format::MAX_MATERIALS {
                add_material(editor, ui);
            }
        });
    });
    let area = Frame::new().fill(theme::DEEP).corner_radius(4.0).inner_margin(4.0);
    area.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ScrollArea::vertical().id_salt("matières").max_height(130.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let names: Vec<(String, bool)> = editor
                .document
                .frame()
                .materials
                .iter()
                .map(|material| (material.name.clone(), material.rule.is_some()))
                .collect();
            for (index, (name, has_rule)) in names.into_iter().enumerate() {
                let note = if has_rule { "règle" } else { "" };
                let button = Button::selectable(usize::from(editor.ink.material) == index, name)
                    .right_text(RichText::new(note).small().color(theme::FAINT))
                    .min_size(Vec2::new(ui.available_width(), 0.0));
                if ui.add(button).clicked() {
                    editor.ink.material = index as u8;
                }
            }
        });
    });
    editor.settle();
    material_settings(editor, ui);
}

fn add_material(editor: &mut Editor, ui: &mut Ui) {
    let mut added = None;
    ui.menu_button("Ajouter", |ui| {
        if ui.button("Unie").clicked() {
            added = Some(Material::new("matière"));
            ui.close();
        }
        ui.separator();
        for name in library::names() {
            if ui.button(name).clicked() {
                added = library::material(name);
                ui.close();
            }
        }
    });
    if let Some(material) = added {
        editor.ink.material = editor.document.frame().materials.len() as u8;
        editor.document.edit_frame(|frame| frame.materials.push(material));
    }
}

fn material_settings(editor: &mut Editor, ui: &mut Ui) {
    let index = usize::from(editor.ink.material);
    let old = editor.material().clone();
    let mut new = old.clone();
    ui.horizontal(|ui| {
        ui.label("Nom");
        ui.add(TextEdit::singleline(&mut new.name).char_limit(80).desired_width(f32::INFINITY));
    });
    share(ui, "Rugosité", &mut new.roughness);
    share(ui, "Métal", &mut new.metallic);
    let glow = DragValue::new(&mut new.emission).range(0.0..=100.0).speed(0.01);
    number(ui, "Lumière émise", glow.max_decimals(2));
    share(ui, "Translucide", &mut new.translucency);
    ui.horizontal(|ui| {
        ui.label("Mouvement");
        let names = [(Motion::Still, "Aucun"), (Motion::Sway, "Vent"), (Motion::Wave, "Eau")];
        for (motion, name) in names {
            ui.selectable_value(&mut new.motion, motion, name);
        }
    });
    if new.motion != Motion::Still {
        share(ui, "Ampleur", &mut new.motion_strength);
    }
    ui.checkbox(&mut new.solid, "Surface fermée")
        .on_hover_text("Les points de dos sont écartés et les petits trous comblés");
    ui.checkbox(&mut new.lit, "Reçoit la lumière");
    ui.horizontal(|ui| {
        ui.label("Points");
        let names = [
            (Facing::Surface, "Posés", "Couchés sur la surface"),
            (Facing::Upright, "Debout", "Verticaux, tournés vers l'œil : herbe, flammes"),
            (Facing::Camera, "De face", "Toujours tournés vers l'œil"),
        ];
        for (facing, name, help) in names {
            ui.selectable_value(&mut new.facing, facing, name).on_hover_text(help);
        }
    });
    if new.name.trim().is_empty() {
        new.name.clone_from(&old.name);
    }
    if new != old {
        editor.document.edit_frame(|frame| frame.materials[index] = new);
    }
    rule(editor, ui);
}

/// Texte de la règle, appliqué dès qu'il se compile.
fn rule(editor: &mut Editor, ui: &mut Ui) {
    let material = editor.material();
    let known = material.rule.clone();
    let defaults = Defaults::from(material);
    let mut draft = editor.draft.take().unwrap_or_else(|| Draft {
        material: editor.ink.material,
        text: known.clone().unwrap_or_default(),
        known,
        error: None,
    });
    egui::CollapsingHeader::new("Règle").default_open(draft.known.is_some()).show(ui, |ui| {
        let editor_box = TextEdit::multiline(&mut draft.text)
            .code_editor()
            .char_limit(dot_material::MAX_SOURCE)
            .hint_text("color = base * (0.7 + 0.6 * noise(p * 8, 3))")
            .desired_rows(8)
            .desired_width(f32::INFINITY);
        if ui.add(editor_box).changed() {
            let is_empty = draft.text.trim().is_empty();
            let outcome = Program::compile(&draft.text, &defaults);
            draft.error = outcome.err().filter(|_| !is_empty);
            if draft.error.is_none() {
                draft.known = (!is_empty).then(|| draft.text.clone());
                let (index, rule) = (usize::from(draft.material), draft.known.clone());
                editor.document.edit_frame(|frame| frame.materials[index].rule = rule);
            }
        }
        if let Some(error) = &draft.error {
            let text =
                format!("Ligne {}, colonne {} : {}", error.line, error.column, error.message);
            ui.colored_label(theme::ERROR, text);
        }
    });
    editor.draft = Some(draft);
}

fn dialogs(editor: &mut Editor, ui: &Ui) {
    let context = ui.ctx().clone();
    if let Some((label, true)) = editor.busy() {
        let label = label.to_owned();
        Modal::new(egui::Id::unique("attente")).show(&context, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(label);
            });
        });
        return;
    }
    let mut dialog = editor.dialog.take();
    match &mut dialog {
        None => {}
        Some(Dialog::Files(browser, _)) => {
            let shown =
                Modal::new(egui::Id::unique("fichiers")).show(&context, |ui| browser.show(ui));
            let is_left = shown.should_close();
            let answer = shown.inner.or(is_left.then_some(Answer::Cancel));
            if let Some(answer) = answer {
                editor.dialog = dialog;
                editor.answer_files(answer);
                return;
            }
        }
        Some(Dialog::Unsaved(action)) => {
            let action = *action;
            let mut answer = None;
            let shown = Modal::new(egui::Id::unique("changements")).show(&context, |ui| {
                ui.set_width(380.0);
                title(ui, "Enregistrer les changements ?");
                ui.label("Ce modèle a été modifié depuis son dernier enregistrement.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Enregistrer").clicked() {
                        answer = Some(Some(true));
                    }
                    if ui.button("Ne pas enregistrer").clicked() {
                        answer = Some(Some(false));
                    }
                    if ui.button("Annuler").clicked() {
                        answer = Some(None);
                    }
                });
            });
            match answer {
                Some(Some(saves)) => return editor.answer_unsaved(action, saves),
                Some(None) => return,
                None if shown.should_close() => return,
                None => {}
            }
        }
        Some(Dialog::Rescue(path, age)) => {
            let mut answer = None;
            let shown = Modal::new(egui::Id::unique("secours")).show(&context, |ui| {
                ui.set_width(420.0);
                title(ui, "Reprendre le modèle non enregistré ?");
                let age = age_text(*age);
                ui.label(format!(
                    "L'éditeur ne s'est pas fermé normalement. Une copie faite {age} a été gardée."
                ));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Reprendre").clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Effacer la copie").clicked() {
                        answer = Some(false);
                    }
                    if ui.button("Plus tard").clicked() {
                        ui.close();
                    }
                });
            });
            if let Some(is_wanted) = answer {
                return editor.answer_rescue(path.clone(), is_wanted);
            }
            if shown.should_close() {
                return;
            }
        }
        Some(Dialog::Keys) => {
            let shown = Modal::new(egui::Id::unique("raccourcis")).show(&context, keys);
            if shown.inner || shown.should_close() {
                return;
            }
        }
    }
    if dialog.is_some() {
        editor.dialog = dialog;
    }
}

fn keys(ui: &mut Ui) -> bool {
    ui.set_width(560.0);
    title(ui, "Raccourcis");
    let mouse = [
        ("Clic droit", "tourner autour du modèle"),
        ("Clic du milieu, ou Maj + clic droit", "glisser la vue"),
        ("Molette", "approcher, éloigner"),
        ("Ctrl + molette", "taille du pinceau"),
        ("Alt + clic", "prendre la couleur d'un point"),
    ];
    egui::Grid::new("souris").num_columns(2).spacing([18.0, 3.0]).show(ui, |ui| {
        for (keys, what) in mouse {
            ui.colored_label(theme::ACCENT, keys);
            ui.label(what);
            ui.end_row();
        }
    });
    ui.separator();
    let all = Action::with_shortcuts();
    ui.columns(2, |columns| {
        let half = all.len().div_ceil(2);
        for (column, part) in columns.iter_mut().zip(all.chunks(half)) {
            let id = part[0].0.name();
            egui::Grid::new(id).num_columns(2).spacing([14.0, 3.0]).show(column, |ui| {
                for (action, shortcut) in part {
                    let keys = keys_of(shortcut.modifiers, shortcut.logical_key);
                    ui.colored_label(theme::ACCENT, keys);
                    ui.label(action.name());
                    ui.end_row();
                }
            });
        }
    });
    ui.add_space(6.0);
    ui.button("Fermer").clicked()
}

#[cfg(test)]
mod tests {
    use dot_format::Group;

    use super::{length_text, parse_length, tree_order};

    #[test]
    fn une_longueur_affichee_se_relit() {
        for length in [0.0004, 0.003, 0.03, 0.125, 1.0, 12.5, 4200.0] {
            let text = length_text(length);
            let read = parse_length(&text).unwrap_or_default();
            assert!((read / f64::from(length) - 1.0).abs() < 1.0e-3, "{length} donne {text}");
        }
        assert_eq!(length_text(0.03), "3 cm");
        assert_eq!(parse_length("1,5 cm"), Some(0.015));
        assert_eq!(parse_length("trois"), None);
    }

    #[test]
    fn les_groupes_se_rangent_sous_leur_parent() {
        let parents = [None, Some(0), Some(0), Some(1), None];
        let groups = parents.map(|parent| Group { parent, ..Group::new("") });
        assert_eq!(tree_order(&groups), [(0, 0), (1, 1), (3, 2), (2, 1), (4, 0)]);
    }
}
