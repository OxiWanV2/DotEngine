//! La vue du modèle : navigation, usage des outils et repères dessinés par-dessus.

use dot_format::Shape;
use egui::{
    Align2, Color32, CursorIcon, FontId, Modifiers, PointerButton, Pos2, Rect, Response, Sense,
    Stroke, StrokeKind, TextureId, Ui, pos2,
};
use glam::{Affine3A, IVec3, Vec2, Vec3};

use crate::document::{Document, Fate, State, cell_of};
use crate::editor::{CubeAct, Editor, Reach, Tool};
use crate::gizmo::{ANGLE_STEP, Gizmo, Handle, Mode, Snap};
use crate::pick::{Hit, Ray, pick};
use crate::stage::{floor_step, plane_axes};
use crate::theme;
use crate::tools::{self, Relief, Touch};
use crate::view::Side;

/// Écart entre deux touches d'un trait, en rayons du pinceau.
const DAB: f32 = 0.3;
const MOST_DABS: usize = 48;
/// Coups de sculpture par seconde quand le pointeur ne bouge pas.
const SCULPT_RATE: f32 = 18.0;
const CIRCLE: usize = 48;
/// Points d'un volume pendant qu'on règle sa taille.
const MOST_PREVIEW: f32 = 60_000.0;

/// Geste en cours, du clic au relâchement.
#[derive(Clone, Debug)]
pub enum Gesture {
    Stroke {
        last: Vec2,
        seed: u64,
        /// Plan suivi par un trait commencé dans le vide.
        plane: Option<(Vec3, Vec3)>,
        inverted: bool,
        smoothing: bool,
    },
    Rectangle {
        from: Vec2,
        value: bool,
    },
    Volume {
        place: Vec3,
        normal: Vec3,
        from: Vec2,
    },
    Handle {
        handle: Handle,
        from: Vec2,
        centre: Vec3,
    },
}

/// Endroit visé : sur un point, ou à défaut sur le plan de travail.
#[derive(Clone, Copy, Debug)]
struct Spot {
    place: Vec3,
    normal: Vec3,
    hit: Option<Hit>,
}

fn to_vec(position: Pos2, rect: Rect) -> Vec2 {
    Vec2::new(position.x - rect.left(), position.y - rect.top())
}

fn to_pos(pixel: Vec2, rect: Rect) -> Pos2 {
    pos2(rect.left() + pixel.x, rect.top() + pixel.y)
}

pub fn show(editor: &mut Editor, ui: &mut Ui, picture: TextureId) {
    let rect = ui.available_rect_before_wrap();
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    let scale = ui.pixels_per_point();
    editor.canvas = ((rect.width() * scale).round() as u32, (rect.height() * scale).round() as u32);
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(picture, rect, whole, Color32::WHITE);

    let size = Vec2::new(rect.width().max(1.0), rect.height().max(1.0));
    navigate(editor, ui, &response, rect, size);
    let is_on_compass = compass(editor, ui, rect);

    let pointer = response.hover_pos().or(ui.input(|input| input.pointer.latest_pos()));
    let pointer = pointer.map(|position| to_vec(position, rect));
    let (pressed, down, modifiers) = ui.input(|input| {
        (input.pointer.primary_pressed(), input.pointer.primary_down(), input.modifiers)
    });
    let is_free = !is_on_compass && !ui.input(|input| input.pointer.secondary_down());
    if let Some(pointer) = pointer {
        if pressed && is_free && response.is_pointer_button_down_on() && editor.gesture.is_none() {
            begin(editor, pointer, size, modifiers);
        }
        if editor.gesture.is_some() {
            let elapsed = ui.input(|input| input.stable_dt).min(0.05);
            advance(editor, pointer, size, modifiers, elapsed);
            ui.ctx().request_repaint();
        }
    }
    if !down && editor.gesture.is_some() {
        finish(editor, pointer, size);
    }
    let is_near = response.contains_pointer() && !is_on_compass;
    overlay(editor, ui, rect, size, pointer.filter(|_| is_near), modifiers);
}

fn navigate(editor: &mut Editor, ui: &Ui, response: &Response, rect: Rect, size: Vec2) {
    let (motion, shift, wheel, control, zoom, position) = ui.input(|input| {
        let motion = input.pointer.delta();
        let wheel = input.smooth_scroll_delta().y;
        let (keys, zoom) = (input.modifiers, input.zoom_delta());
        (motion, keys.shift, wheel, keys.command, zoom, input.pointer.latest_pos())
    });
    let motion = Vec2::new(motion.x, motion.y);
    let is_turning = response.dragged_by(PointerButton::Secondary);
    let is_sliding = response.dragged_by(PointerButton::Middle);
    if is_sliding || (is_turning && shift) {
        editor.view.pan(motion, size);
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if is_turning {
        editor.view.orbit(motion);
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }
    if !response.contains_pointer() {
        return;
    }
    if control && zoom != 1.0 && editor.tool.has_brush() {
        editor.resize_brush(zoom.powf(1.5));
    } else if wheel != 0.0 || zoom != 1.0 {
        let factor = (-wheel * 0.0032).exp() / zoom;
        let pixel = position.map_or(size * 0.5, |position| to_vec(position, rect));
        editor.view.zoom(factor, pixel, size);
    }
}

/// Plan de travail quand le pointeur ne vise aucun point.
fn ground(editor: &Editor, ray: &Ray) -> (Vec3, Vec3) {
    let [across, along] = plane_axes(&editor.view);
    let normal = across.cross(along);
    let normal = if normal.dot(ray.way) > 0.0 { -normal } else { normal };
    let far = editor.view.aim().distance * 12.0;
    let is_met = ray.meets_plane(Vec3::ZERO, normal).is_some_and(|d| editor.view.flat || d < far);
    if is_met {
        return (Vec3::ZERO, normal);
    }
    (editor.view.aim().focus, -editor.view.camera().forward())
}

fn spot_at(editor: &Editor, state: &State, pixel: Vec2, size: Vec2) -> Option<Spot> {
    let ray = editor.view.ray(pixel, size);
    let plane = match &editor.gesture {
        Some(Gesture::Stroke { plane, .. }) => *plane,
        _ => None,
    };
    if let Some(hit) = pick(state, &editor.poses(), &ray).filter(|_| plane.is_none()) {
        return Some(Spot { place: hit.place, normal: hit.normal, hit: Some(hit) });
    }
    let (place, normal) = plane.unwrap_or_else(|| ground(editor, &ray));
    let distance = ray.meets_plane(place, normal)?;
    Some(Spot { place: ray.at(distance), normal, hit: None })
}

fn begin(editor: &mut Editor, pointer: Vec2, size: Vec2, modifiers: Modifiers) {
    editor.document.commit();
    editor.timeline.is_playing = false;
    let spot = spot_at(editor, editor.document.state(), pointer, size);
    if modifiers.alt || editor.tool == Tool::Pick {
        if let Some(hit) = spot.and_then(|spot| spot.hit) {
            editor.sample(&hit.dot);
            if editor.tool == Tool::Pick {
                editor.ink.size = hit.dot.size;
                editor.ink.shape = hit.dot.shape;
            }
        }
        return;
    }
    match editor.tool {
        Tool::Move => {
            let poses = editor.poses();
            let centre = editor.pivot(&poses);
            let gizmo = Gizmo { view: &editor.view, size, centre, mode: editor.choices.mode };
            if let Some(handle) = gizmo.handle_at(pointer) {
                editor.gesture = Some(Gesture::Handle { handle, from: pointer, centre });
            } else if let Some(hit) = spot.and_then(|spot| spot.hit) {
                editor.ink.group = hit.key.0;
            }
        }
        Tool::Choose => {
            let value = !modifiers.command;
            if !modifiers.shift && !modifiers.command {
                tools::choose_all(&mut editor.document, false);
            }
            match (editor.choices.reach, spot.and_then(|spot| spot.hit)) {
                (Reach::Rectangle, _) => {
                    editor.gesture = Some(Gesture::Rectangle { from: pointer, value });
                }
                (Reach::Brush, _) => {
                    start_stroke(editor, pointer, size, None, (!value, false));
                }
                (Reach::Group, Some(hit)) => {
                    let family = editor.document.family(hit.key.0);
                    editor.document.edit(
                        |key, _| family.contains(&key.0),
                        |_, chosen| {
                            *chosen = value;
                            Fate::Keep
                        },
                    );
                }
                (Reach::Group, None) => {}
            }
        }
        Tool::Volume => {
            if let Some(spot) = spot {
                let (place, normal) = (spot.place, spot.normal);
                editor.gesture = Some(Gesture::Volume { place, normal, from: pointer });
                editor.remember_color();
            }
        }
        _ => {
            let is_laying = matches!(editor.tool, Tool::Lay | Tool::Cubes);
            let plane = spot.filter(|spot| is_laying && spot.hit.is_none());
            if matches!(editor.tool, Tool::Lay | Tool::Cubes | Tool::Paint) {
                editor.remember_color();
            }
            let plane = plane.map(|spot| (spot.place, spot.normal));
            start_stroke(editor, pointer, size, plane, (modifiers.command, modifiers.shift));
        }
    }
}

fn start_stroke(
    editor: &mut Editor,
    pointer: Vec2,
    size: Vec2,
    plane: Option<(Vec3, Vec3)>,
    (inverted, smoothing): (bool, bool),
) {
    let seed = editor.document.state().id().wrapping_mul(0x9e37_79b9) ^ 0x51;
    editor.gesture = Some(Gesture::Stroke { last: pointer, seed, plane, inverted, smoothing });
    if editor.tool != Tool::Sculpt {
        dab(editor, pointer, size, 1.0);
    }
}

fn advance(editor: &mut Editor, pointer: Vec2, size: Vec2, modifiers: Modifiers, elapsed: f32) {
    match editor.gesture.clone() {
        Some(Gesture::Stroke { last, .. }) => {
            let reached = if editor.tool == Tool::Sculpt {
                dab(editor, pointer, size, elapsed * SCULPT_RATE);
                pointer
            } else {
                stroke(editor, last, pointer, size)
            };
            if let Some(Gesture::Stroke { last, .. }) = &mut editor.gesture {
                *last = reached;
            }
        }
        Some(Gesture::Volume { place, normal, from }) => {
            editor.document.cancel();
            let pull = pointer.distance(from);
            let reach = editor.view.pixel_at(place, size) * pull;
            let widest = editor.choices.volume.size.max_element().max(1.0e-6);
            let scale = if pull < 6.0 { 1.0 } else { (reach * 2.0 / widest).max(0.02) };
            build(editor, place, normal, scale, true);
        }
        Some(Gesture::Handle { handle, from, centre }) => {
            editor.document.cancel();
            let snap = modifiers.command.then(|| Snap {
                length: floor_step(&editor.view),
                angle: ANGLE_STEP,
                scale: 0.1,
            });
            let gizmo = Gizmo { view: &editor.view, size, centre, mode: editor.choices.mode };
            let shift = gizmo.drag(handle, from, pointer, snap);
            editor.shift(&shift);
        }
        Some(Gesture::Rectangle { .. }) | None => {}
    }
}

/// Répète les touches entre deux positions du pointeur, à écart régulier quelle que soit la
/// vitesse du geste. Rend l'endroit de la dernière.
fn stroke(editor: &mut Editor, from: Vec2, to: Vec2, size: Vec2) -> Vec2 {
    let Some(spot) = spot_at(editor, editor.document.before(), to, size) else { return to };
    let reach = match editor.tool {
        Tool::Cubes => cell_side(editor) * 0.5,
        _ => editor.brush.radius * DAB,
    };
    let step = (reach / editor.view.pixel_at(spot.place, size)).max(1.0);
    let length = from.distance(to);
    let count = (length / step) as usize;
    let step = if count > MOST_DABS { length / MOST_DABS as f32 } else { step };
    let way = (to - from) / length.max(1.0e-6) * step;
    let count = count.min(MOST_DABS);
    for index in 1..=count {
        dab(editor, from + way * index as f32, size, 1.0);
    }
    from + way * count as f32
}

fn cell_side(editor: &Editor) -> f32 {
    editor.document.frame().grid.map_or(editor.choices.cube, |grid| grid.cell)
}

fn dab(editor: &mut Editor, pixel: Vec2, size: Vec2, amount: f32) {
    let Some(Gesture::Stroke { seed, inverted, smoothing, .. }) = &mut editor.gesture else {
        return;
    };
    *seed = seed.wrapping_add(1);
    let (seed, inverted, smoothing) = (*seed, *inverted, *smoothing);
    let is_sculpting = editor.tool == Tool::Sculpt;
    let document = &editor.document;
    let state = if is_sculpting { document.state() } else { document.before() };
    let Some(spot) = spot_at(editor, state, pixel, size) else { return };
    let is_on_dots = spot.hit.is_some();
    if editor.tool == Tool::Cubes {
        return touch_cubes(editor, &spot, inverted);
    }
    if !is_on_dots && !matches!(editor.tool, Tool::Lay) {
        return;
    }
    let (brush, ink, poses) = (editor.brush, editor.ink, editor.poses());
    let touch = Touch {
        place: spot.place,
        normal: spot.normal,
        radius: brush.radius,
        hardness: brush.hardness,
    };
    let document = &mut editor.document;
    for touch in touch.mirrored(brush.symmetry) {
        match editor.tool {
            Tool::Lay if !inverted => {
                let pose = &poses[usize::from(ink.group)];
                tools::lay(document, pose, &touch, &ink, brush.rise * ink.size, seed);
            }
            Tool::Lay | Tool::Erase => {
                tools::erase(document, &poses, &touch);
            }
            Tool::Paint => {
                tools::paint(document, &poses, &touch, ink.color, brush.strength);
            }
            Tool::Dress => {
                tools::dress(document, &poses, &touch, &ink, editor.choices.dressing);
            }
            Tool::Choose => {
                tools::choose(document, &poses, &touch, !inverted);
            }
            Tool::Sculpt => {
                let relief = match editor.choices.relief {
                    _ if smoothing => Relief::Smooth,
                    Relief::Raise if inverted => Relief::Dig,
                    Relief::Dig if inverted => Relief::Raise,
                    relief => relief,
                };
                tools::sculpt(document, &poses, &touch, relief, brush.strength * amount);
            }
            _ => {}
        }
    }
}

/// Cases désignées par le pointeur : contre la face visée pour poser, dessous sinon.
fn aimed_cells(editor: &Editor, spot: &Spot, act: CubeAct) -> Vec<IVec3> {
    let pose = editor.poses()[usize::from(editor.ink.group)];
    let cell = cell_side(editor);
    let origin = editor.document.frame().grid.map_or(Vec3::ZERO, |grid| grid.origin.into());
    let inverse = pose.inverse();
    let normal = inverse.transform_vector3(spot.normal).normalize_or(Vec3::Y);
    let axis = normal.abs().max_position();
    let step = Vec3::AXES[axis] * normal[axis].signum();
    let side = if act == CubeAct::Add { 0.5 } else { -0.5 };
    let inside = inverse.transform_point3(spot.place) + step * cell * side;
    let centre = cell_of(inside, origin, cell);
    let half = (editor.choices.cube_side - 1) / 2;
    let range = -half..editor.choices.cube_side - half;
    let (u, v) = (IVec3::AXES[(axis + 1) % 3], IVec3::AXES[(axis + 2) % 3]);
    let square = range.clone().flat_map(|a| range.clone().map(move |b| centre + u * a + v * b));
    let mut cells: Vec<IVec3> = square.collect();
    for axis in (0..3).filter(|axis| editor.brush.symmetry[*axis]) {
        // La case d'indice zéro touche le plan de symétrie : son reflet est la case -1.
        let twins: Vec<IVec3> = cells
            .iter()
            .map(|cell| {
                let mut twin = *cell;
                twin[axis] = -1 - twin[axis];
                twin
            })
            .collect();
        cells.extend(twins);
    }
    cells
}

fn cube_act(editor: &Editor, inverted: bool) -> CubeAct {
    match editor.choices.cubes {
        CubeAct::Add if inverted => CubeAct::Remove,
        CubeAct::Remove if inverted => CubeAct::Add,
        act => act,
    }
}

fn touch_cubes(editor: &mut Editor, spot: &Spot, inverted: bool) {
    let act = cube_act(editor, inverted);
    if spot.hit.is_none() && act != CubeAct::Add {
        return;
    }
    let ink = editor.ink;
    let grid = tools::grid(&mut editor.document, editor.choices.cube);
    let cells = aimed_cells(editor, spot, act);
    match act {
        CubeAct::Add => {
            tools::put_cubes(&mut editor.document, &grid, &cells, &ink);
        }
        CubeAct::Remove => {
            tools::remove_cubes(&mut editor.document, &grid, &cells, ink.group);
        }
        CubeAct::Paint => {
            let filled = filled_cells(&editor.document, &grid, &cells, ink.group);
            tools::put_cubes(&mut editor.document, &grid, &filled, &ink);
        }
    }
}

fn filled_cells(
    document: &Document,
    grid: &dot_format::Grid,
    cells: &[IVec3],
    group: u16,
) -> Vec<IVec3> {
    let chunks = document.state().chunks.iter().filter(|(key, _)| key.0 == group);
    let cubes = chunks.flat_map(|(_, chunk)| &chunk.dots).filter(|d| d.shape == Shape::Cube.id());
    cubes
        .map(|dot| cell_of(dot.position.into(), grid.origin.into(), grid.cell))
        .filter(|cell| cells.contains(cell))
        .collect()
}

fn build(editor: &mut Editor, place: Vec3, normal: Vec3, scale: f32, is_preview: bool) {
    let volume = editor.choices.volume;
    let primitive = volume.primitive(scale);
    let poses = editor.poses();
    let mut ink = editor.ink;
    if is_preview {
        let finest = (tools::area_of(&primitive) / MOST_PREVIEW).sqrt() * dot_core::COVER;
        ink.size = ink.size.max(finest);
    }
    let sunk = if volume.is_sunk { 0.5 } else { 0.0 };
    let pose = poses[usize::from(ink.group)];
    let inverse = pose.inverse();
    let shrink = 1.0 / pose.matrix3.x_axis.length();
    let touch = Touch { place, normal, radius: 0.0, hardness: 0.0 };
    for touch in touch.mirrored(editor.brush.symmetry) {
        let mut dots = tools::build(primitive, touch.place, touch.normal, &ink, sunk);
        for dot in &mut dots {
            dot.position = inverse.transform_point3(dot.position.into()).into();
            dot.size *= shrink;
            if let Some(normal) = dot.normal() {
                *dot = dot.with_normal(inverse.transform_vector3(normal.into()).into());
            }
        }
        editor.document.insert(dots.into_iter().map(|dot| (dot, false)));
    }
}

fn finish(editor: &mut Editor, pointer: Option<Vec2>, size: Vec2) {
    match editor.gesture.take() {
        Some(Gesture::Volume { place, normal, from }) => {
            let pull = pointer.map_or(0.0, |pointer| pointer.distance(from));
            let reach = editor.view.pixel_at(place, size) * pull;
            let widest = editor.choices.volume.size.max_element().max(1.0e-6);
            let scale = if pull < 6.0 { 1.0 } else { (reach * 2.0 / widest).max(0.02) };
            editor.document.cancel();
            build(editor, place, normal, scale, false);
        }
        Some(Gesture::Rectangle { from, value }) => {
            if let Some(to) = pointer {
                choose_rectangle(editor, from.min(to), from.max(to), size, value);
            }
        }
        _ => {}
    }
    editor.document.commit();
}

fn choose_rectangle(editor: &mut Editor, low: Vec2, high: Vec2, size: Vec2, value: bool) {
    let (poses, camera) = (editor.poses(), editor.view.camera());
    let clip = camera.clip(size);
    let eye = camera.position.as_vec3();
    let shown: Vec<bool> =
        (0..poses.len() as u16).map(|group| editor.document.state().is_shown(group)).collect();
    let is_through = editor.choices.is_through;
    let (is_flat, forward) = (editor.view.flat, camera.forward());
    editor.document.edit(
        |key, _| shown[usize::from(key.0)],
        |dot, chosen| {
            let pose = &poses[usize::from(dot.group)];
            let place = pose.transform_point3(dot.position.into());
            let spot = clip * (place - eye).extend(1.0);
            let pixel = Vec2::new(spot.x / spot.w + 1.0, 1.0 - spot.y / spot.w) * 0.5 * size;
            let is_inside = spot.w > 0.0 && pixel.cmpge(low).all() && pixel.cmple(high).all();
            let way = if is_flat { forward } else { place - eye };
            let is_facing = dot
                .normal()
                .is_none_or(|normal| pose.transform_vector3(normal.into()).dot(way) < 0.0);
            if is_inside && (is_through || is_facing) {
                *chosen = value;
            }
            Fate::Keep
        },
    );
}

fn overlay(
    editor: &mut Editor,
    ui: &Ui,
    rect: Rect,
    size: Vec2,
    pointer: Option<Vec2>,
    modifiers: Modifiers,
) {
    let painter = ui.painter_at(rect);
    if editor.tool == Tool::Move {
        show_gizmo(editor, &painter, rect, size, pointer);
        return;
    }
    if let (Some(Gesture::Rectangle { from, .. }), Some(to)) = (&editor.gesture, pointer) {
        let area = Rect::from_two_pos(to_pos(*from, rect), to_pos(to, rect));
        painter.rect(
            area,
            0.0,
            theme::ACCENT.gamma_multiply(0.12),
            Stroke::new(1.0, theme::ACCENT),
            StrokeKind::Inside,
        );
        return;
    }
    let Some(pointer) = pointer else { return };
    if ui.input(|input| input.pointer.secondary_down() || input.pointer.middle_down()) {
        return;
    }
    if modifiers.alt || editor.tool == Tool::Pick {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        let hit = pick(editor.document.state(), &editor.poses(), &editor.view.ray(pointer, size));
        if let Some(hit) = hit {
            let [red, green, blue, _] = hit.dot.color;
            let centre = to_pos(pointer, rect) + egui::vec2(18.0, -18.0);
            painter.circle(centre, 9.0, theme::color([red, green, blue]), {
                Stroke::new(2.0, Color32::WHITE)
            });
        }
        return;
    }
    let is_brush = editor.tool.has_brush()
        || (editor.tool == Tool::Choose && editor.choices.reach == Reach::Brush);
    let state = match editor.tool {
        Tool::Sculpt => editor.document.state(),
        _ => editor.document.before(),
    };
    let Some(spot) = spot_at(editor, state, pointer, size) else { return };
    match editor.tool {
        Tool::Cubes => {
            let act = cube_act(editor, modifiers.command);
            if spot.hit.is_some() || act == CubeAct::Add {
                show_cells(editor, &painter, rect, size, &spot, act);
            }
        }
        Tool::Volume if editor.gesture.is_none() => {
            let radius = editor.choices.volume.size.x * 0.5;
            let touch = Touch { place: spot.place, normal: spot.normal, radius, hardness: 0.0 };
            show_touch(editor, &painter, rect, size, &touch);
        }
        _ if is_brush && (spot.hit.is_some() || editor.tool == Tool::Lay) => {
            ui.ctx().set_cursor_icon(CursorIcon::None);
            let (radius, hardness) = (editor.brush.radius, editor.brush.hardness);
            let touch = Touch { place: spot.place, normal: spot.normal, radius, hardness };
            show_touch(editor, &painter, rect, size, &touch);
        }
        _ => {}
    }
}

fn show_touch(editor: &Editor, painter: &egui::Painter, rect: Rect, size: Vec2, touch: &Touch) {
    for (index, touch) in touch.mirrored(editor.brush.symmetry).iter().enumerate() {
        let strength = if index == 0 { 1.0 } else { 0.45 };
        let tone = Color32::WHITE.gamma_multiply(strength);
        let has_core = matches!(editor.tool, Tool::Paint | Tool::Sculpt);
        let rings = [(touch.radius, 1.5, 1.0), (touch.radius * touch.hardness, 1.0, 0.45)];
        for (radius, width, share) in rings.into_iter().take(1 + usize::from(has_core)) {
            let points = circle(editor, rect, size, touch.place, touch.normal, radius);
            painter.line(points.clone(), Stroke::new(width + 2.0, Color32::from_black_alpha(90)));
            painter.line(points, Stroke::new(width, tone.gamma_multiply(share)));
        }
        if let Some(centre) = editor.view.project(touch.place, size) {
            painter.circle_filled(to_pos(centre, rect), 2.0, tone);
        }
    }
}

fn circle(
    editor: &Editor,
    rect: Rect,
    size: Vec2,
    centre: Vec3,
    normal: Vec3,
    radius: f32,
) -> Vec<Pos2> {
    let (across, along) = normal.any_orthonormal_pair();
    let place = |index: usize| {
        let (sin, cos) = (index as f32 / CIRCLE as f32 * std::f32::consts::TAU).sin_cos();
        centre + (across * cos + along * sin) * radius
    };
    (0..=CIRCLE)
        .filter_map(|index| editor.view.project(place(index), size))
        .map(|pixel| to_pos(pixel, rect))
        .collect()
}

fn show_cells(
    editor: &Editor,
    painter: &egui::Painter,
    rect: Rect,
    size: Vec2,
    spot: &Spot,
    act: CubeAct,
) {
    let pose = editor.poses()[usize::from(editor.ink.group)];
    let cell = cell_side(editor);
    let origin = editor.document.frame().grid.map_or(Vec3::ZERO, |grid| grid.origin.into());
    let tone = match act {
        CubeAct::Add => Color32::WHITE,
        CubeAct::Remove => theme::ERROR,
        CubeAct::Paint => theme::ACCENT,
    };
    let cells = aimed_cells(editor, spot, act);
    let side = editor.choices.cube_side.unsigned_abs() as usize;
    // Un seul cadre par reflet, même pour un pinceau de plusieurs cubes.
    for square in cells.chunks(side * side) {
        let low = square.iter().copied().reduce(IVec3::min).unwrap_or_default().as_vec3();
        let high = square.iter().copied().reduce(IVec3::max).unwrap_or_default().as_vec3() + 1.0;
        let corner = |index: usize| {
            let pick = |axis: usize| if index >> axis & 1 == 0 { low[axis] } else { high[axis] };
            let local = origin + Vec3::new(pick(0), pick(1), pick(2)) * cell;
            editor.view.project(pose.transform_point3(local), size).map(|p| to_pos(p, rect))
        };
        for index in 0..8usize {
            for axis in (0..3).filter(|axis| index >> axis & 1 == 0) {
                if let (Some(a), Some(b)) = (corner(index), corner(index | 1 << axis)) {
                    painter.line_segment([a, b], Stroke::new(1.5, tone));
                }
            }
        }
    }
}

fn show_gizmo(
    editor: &Editor,
    painter: &egui::Painter,
    rect: Rect,
    size: Vec2,
    pointer: Option<Vec2>,
) {
    let poses: Vec<Affine3A> = editor.poses();
    let centre = editor.pivot(&poses);
    let gizmo = Gizmo { view: &editor.view, size, centre, mode: editor.choices.mode };
    let held = match &editor.gesture {
        Some(Gesture::Handle { handle, .. }) => Some(*handle),
        _ => None,
    };
    let lit = held.or_else(|| gizmo.handle_at(pointer?));
    let Some(middle) = gizmo.middle() else { return };
    let middle = to_pos(middle, rect);
    let tone = |handle: Handle, base: Color32| match lit {
        Some(lit) if lit == handle => Color32::from_rgb(255, 236, 170),
        Some(_) if held.is_some() => base.gamma_multiply(0.35),
        _ => base,
    };
    match editor.choices.mode {
        Mode::Move => {
            for axis in 0..3 {
                let Some([near, far]) = gizmo.arm(axis) else { continue };
                let tone = tone(Handle::Slide(axis), theme::AXES[axis]);
                let (near, far) = (to_pos(near, rect), to_pos(far, rect));
                let way = (far - near).normalized();
                painter.line_segment([near, far - way * 8.0], Stroke::new(3.0, tone));
                let wing = egui::vec2(-way.y, way.x) * 5.5;
                let tip = vec![far + way * 4.0, far - way * 9.0 + wing, far - way * 9.0 - wing];
                painter.add(egui::Shape::convex_polygon(tip, tone, Stroke::NONE));
            }
            painter.circle(middle, 6.0, tone(Handle::Carry, Color32::WHITE), {
                Stroke::new(1.5, Color32::from_black_alpha(120))
            });
        }
        Mode::Turn => {
            for axis in 0..3 {
                let ring = gizmo.ring(axis).into_iter().map(|pixel| to_pos(pixel, rect)).collect();
                let tone = tone(Handle::Turn(axis), theme::AXES[axis]);
                painter.line(ring, Stroke::new(3.0, tone));
            }
            painter.circle_filled(middle, 3.0, Color32::WHITE);
        }
        Mode::Scale => {
            let tone = tone(Handle::Scale, Color32::WHITE);
            painter.circle_stroke(middle, 74.0, Stroke::new(3.0, tone));
            painter.circle_filled(middle, 6.0, tone);
        }
    }
}

/// Petite boussole du coin, dont chaque boule tourne la vue. Rend vrai si le pointeur y est.
fn compass(editor: &mut Editor, ui: &Ui, rect: Rect) -> bool {
    const REACH: f32 = 34.0;
    let centre = pos2(rect.right() - 54.0, rect.top() + 54.0);
    let camera = editor.view.camera();
    let mut balls: Vec<(f32, Side, Pos2)> = Side::ALL
        .into_iter()
        .map(|side| {
            let local = camera.rotation.inverse() * side.way();
            (local.z, side, centre + egui::vec2(local.x, -local.y) * REACH)
        })
        .collect();
    balls.sort_by(|a, b| a.0.total_cmp(&b.0));
    let pointer = ui.input(|input| input.pointer.latest_pos());
    let is_inside = pointer.is_some_and(|pointer| pointer.distance(centre) < REACH + 14.0);
    let is_idle = editor.gesture.is_none();
    let painter = ui.painter_at(rect);
    if is_inside && is_idle {
        painter.circle_filled(centre, REACH + 14.0, Color32::from_white_alpha(14));
    }
    let met =
        balls.iter().rev().find(|(_, _, spot)| pointer.is_some_and(|p| p.distance(*spot) < 9.0));
    let met = met.map(|(_, side, _)| *side).filter(|_| is_idle);
    for (depth, side, spot) in balls {
        let way = side.way();
        let axis = way.abs().max_position();
        let is_forward = way[axis] > 0.0;
        let shade = 0.55 + 0.45 * (depth * 0.5 + 0.5);
        let tone = theme::AXES[axis].gamma_multiply(shade);
        if is_forward {
            painter.line_segment([centre, spot], Stroke::new(2.0, tone));
            painter.circle_filled(spot, 8.5, tone);
            let letter = ["X", "Y", "Z"][axis];
            let font = FontId::proportional(11.0);
            painter.text(spot, Align2::CENTER_CENTER, letter, font, theme::DEEP);
        } else {
            painter.circle(spot, 7.0, tone.gamma_multiply(0.25), Stroke::new(1.5, tone));
        }
        if met == Some(side) {
            painter.circle_stroke(spot, 10.5, Stroke::new(1.5, Color32::WHITE));
        }
    }
    if let Some(side) = met
        && ui.input(|input| input.pointer.primary_pressed())
    {
        editor.view.face(side);
    }
    is_inside && is_idle
}

/// Abandonne le geste en cours. Rend faux s'il n'y en avait pas.
pub fn abandon(editor: &mut Editor) -> bool {
    let is_held = editor.gesture.take().is_some();
    if is_held {
        editor.document.cancel();
    }
    is_held
}
