//! Animations : lecture, clés et bande du temps.

use dot_core::Joint;
use dot_core::pose::{pose_matrices, rest_joints, sample_clip};
use dot_format::{Channel, Clip, Interpolation, Key, Model, Track};
use egui::{Align2, FontId, PointerButton, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2};
use glam::Affine3A;

use crate::document::Document;
use crate::theme;

const NAMES: f32 = 132.0;
const ROW: f32 = 20.0;
const RULER: f32 = 20.0;
/// Deux clés plus proches que cela sont au même instant.
const SAME: f32 = 5.0e-3;
pub const SHORTEST: f32 = 0.05;

/// Lecture d'une animation du document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub is_open: bool,
    pub clip: usize,
    pub time: f32,
    pub is_playing: bool,
    /// Clés choisies : un groupe à un instant.
    pub key: Option<(u16, f32)>,
    drag: Option<f32>,
}

impl Timeline {
    pub fn opened(is_open: bool) -> Self {
        Self { is_open, ..Self::default() }
    }

    fn clip<'a>(&self, frame: &'a Model) -> Option<&'a Clip> {
        frame.clips.get(self.clip).filter(|_| self.is_open)
    }

    /// Vrai quand déplacer un groupe pose une clé au lieu de changer sa pose de repos.
    pub fn is_animating(&self, frame: &Model) -> bool {
        self.clip(frame).is_some()
    }

    pub fn joints(&self, frame: &Model) -> Vec<Joint> {
        let mut joints = rest_joints(&frame.groups);
        if let Some(clip) = self.clip(frame) {
            sample_clip(clip, self.within(clip), &mut joints);
        }
        joints
    }

    /// La toute fin d'une boucle se confondrait avec son début.
    fn within(&self, clip: &Clip) -> f32 {
        if clip.looping { self.time.min(clip.duration - 1.0e-5) } else { self.time }
    }

    pub fn poses(&self, frame: &Model) -> Vec<Affine3A> {
        pose_matrices(&frame.groups, &self.joints(frame))
    }

    /// Avance la lecture. Rend vrai tant qu'elle continue.
    pub fn advance(&mut self, frame: &Model, elapsed: f32) -> bool {
        let Some(clip) = self.clip(frame).filter(|_| self.is_playing) else {
            self.is_playing = false;
            return false;
        };
        self.time += elapsed;
        if self.time >= clip.duration {
            if clip.looping {
                self.time %= clip.duration;
            } else {
                (self.time, self.is_playing) = (clip.duration, false);
            }
        }
        true
    }

    /// Pose une clé pour chaque réglage du groupe qui diffère de l'animation actuelle.
    pub fn record(&self, document: &mut Document, group: u16, joint: &Joint) {
        let old = self.joints(document.frame())[usize::from(group)];
        let changes = [
            (Channel::Translation, joint.translation.extend(0.0).to_array(), {
                joint.translation != old.translation
            }),
            (Channel::Rotation, joint.rotation.to_array(), joint.rotation != old.rotation),
            (Channel::Scale, [joint.scale, 0.0, 0.0, 0.0], joint.scale != old.scale),
        ];
        let (index, time) = (self.clip, self.time);
        document.edit_frame(|frame| {
            let rest = rest_joints(&frame.groups)[usize::from(group)];
            let Some(clip) = frame.clips.get_mut(index) else { return };
            for (channel, value, is_changed) in changes {
                if is_changed {
                    let start = match channel {
                        Channel::Translation => rest.translation.extend(0.0).to_array(),
                        Channel::Rotation => rest.rotation.to_array(),
                        Channel::Scale => [rest.scale, 0.0, 0.0, 0.0],
                    };
                    set_key(clip, group, channel, Key { time, value }, start);
                }
            }
        });
    }

    /// Fige la pose actuelle d'un groupe par une clé sur chacun de ses réglages.
    pub fn hold(&self, document: &mut Document, group: u16) {
        let joint = self.joints(document.frame())[usize::from(group)];
        let (index, time) = (self.clip, self.time);
        document.edit_frame(|frame| {
            let Some(clip) = frame.clips.get_mut(index) else { return };
            for (channel, value) in [
                (Channel::Translation, joint.translation.extend(0.0).to_array()),
                (Channel::Rotation, joint.rotation.to_array()),
                (Channel::Scale, [joint.scale, 0.0, 0.0, 0.0]),
            ] {
                set_key(clip, group, channel, Key { time, value }, value);
            }
        });
    }

    pub fn remove_key(&mut self, document: &mut Document) -> bool {
        let Some((group, time)) = self.key.take() else { return false };
        let index = self.clip;
        document.edit_frame(|frame| {
            let Some(clip) = frame.clips.get_mut(index) else { return };
            for track in clip.tracks.iter_mut().filter(|track| track.group == group) {
                track.keys.retain(|key| (key.time - time).abs() > SAME);
            }
            clip.tracks.retain(|track| !track.keys.is_empty());
        });
        true
    }

    fn move_key(&mut self, document: &mut Document, to: f32) {
        let Some((group, from)) = self.key else { return };
        let index = self.clip;
        document.edit_frame(|frame| {
            let Some(clip) = frame.clips.get_mut(index) else { return };
            for track in clip.tracks.iter_mut().filter(|track| track.group == group) {
                let Some(place) = track.keys.iter().position(|key| (key.time - from).abs() <= SAME)
                else {
                    continue;
                };
                let moved = Key { time: to, ..track.keys.remove(place) };
                put_key(track, moved);
            }
        });
        self.key = Some((group, to));
    }

    pub fn show(&mut self, document: &mut Document, group: u16, ui: &mut Ui) {
        self.show_header(document, group, ui);
        let index = self.clip;
        if document.frame().clips.get(index).is_none() {
            ui.add_space(8.0);
            ui.weak("Aucune animation. « Nouvelle » en crée une, puis chaque mouvement d'un groupe pose une clé à l'instant choisi.");
            return;
        }
        self.show_tracks(document, group, ui);
    }

    fn show_header(&mut self, document: &mut Document, group: u16, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let names: Vec<String> =
                document.frame().clips.iter().map(|c| c.name.clone()).collect();
            let current = names.get(self.clip).map_or("Aucune animation", String::as_str);
            egui::ComboBox::from_id_salt("animations").selected_text(current).show_ui(ui, |ui| {
                for (index, name) in names.iter().enumerate() {
                    if ui.selectable_label(index == self.clip, name).clicked() {
                        (self.clip, self.time, self.key) = (index, 0.0, None);
                    }
                }
            });
            if ui.button("Nouvelle").clicked() {
                let name = format!("animation {}", names.len() + 1);
                document.edit_frame(|frame| {
                    let tracks = Vec::new();
                    frame.clips.push(Clip { name, duration: 1.0, looping: true, tracks });
                });
                (self.clip, self.time, self.key) = (names.len(), 0.0, None);
            }
            let index = self.clip;
            let Some(clip) = document.frame().clips.get(index).cloned() else { return };
            let play = if self.is_playing { "Pause" } else { "Lire" };
            if ui.button(play).on_hover_text("Espace").clicked() {
                self.is_playing = !self.is_playing;
            }
            let mut time = self.time;
            let drag = egui::DragValue::new(&mut time).range(0.0..=clip.duration).speed(0.01);
            if ui.add(drag.fixed_decimals(2).suffix(" s")).changed() {
                (self.time, self.is_playing) = (time, false);
            }
            if ui.button("Poser une clé").on_hover_text("Fige la pose du groupe (K)").clicked() {
                self.hold(document, group);
            }
            if ui.add_enabled(self.key.is_some(), egui::Button::new("Retirer la clé")).clicked() {
                self.remove_key(document);
            }
            ui.separator();
            let mut new = clip.clone();
            ui.add(egui::TextEdit::singleline(&mut new.name).desired_width(110.0).char_limit(60));
            ui.label("Durée");
            let range = SHORTEST..=600.0;
            ui.add(egui::DragValue::new(&mut new.duration).range(range).speed(0.01).suffix(" s"));
            ui.checkbox(&mut new.looping, "En boucle");
            let mut style =
                clip.tracks.first().map(|track| track.interpolation).unwrap_or_default();
            let names = [
                (Interpolation::Smooth, "Doux"),
                (Interpolation::Linear, "Régulier"),
                (Interpolation::Step, "Par à-coups"),
            ];
            let shown = names.iter().find(|(kind, _)| *kind == style).map_or("", |(_, name)| name);
            egui::ComboBox::from_id_salt("passage").selected_text(shown).show_ui(ui, |ui| {
                for (kind, name) in names {
                    if ui.selectable_value(&mut style, kind, name).clicked() {
                        new.tracks.iter_mut().for_each(|track| track.interpolation = style);
                    }
                }
            });
            if new != clip {
                fit(&mut new);
                self.time = self.time.min(new.duration);
                document.edit_frame(|frame| frame.clips[index] = new);
            }
            if ui.button("Supprimer").on_hover_text("Supprime cette animation").clicked() {
                document.edit_frame(|frame| {
                    frame.clips.remove(index);
                });
                (self.clip, self.key, self.is_playing) = (0, None, false);
            }
        });
    }

    fn show_tracks(&mut self, document: &mut Document, active: u16, ui: &mut Ui) {
        let Some(clip) = document.frame().clips.get(self.clip).cloned() else { return };
        let mut rows: Vec<u16> = clip.tracks.iter().map(|track| track.group).collect();
        rows.push(active);
        rows.sort_unstable();
        rows.dedup();

        let height = (RULER + ROW * rows.len() as f32).max(ui.available_height() - 4.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let size = Vec2::new(ui.available_width(), height);
            let (area, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
            let painter = ui.painter_at(area);
            let lane = Rect::from_min_max(
                pos2(area.left() + NAMES, area.top()),
                pos2(area.right() - 12.0, area.bottom()),
            );
            let x_of = |time: f32| lane.left() + time / clip.duration * lane.width();
            painter.rect_filled(area, 4.0, theme::DEEP);
            let small = FontId::proportional(10.5);
            let step = nice_step(clip.duration, lane.width());
            for tick in 0..=(clip.duration / step + 0.01) as u32 {
                let x = x_of(tick as f32 * step);
                painter.vline(x, area.y_range(), Stroke::new(1.0, theme::LINE));
                let label = format!("{:.2}", tick as f32 * step);
                let label = label.trim_end_matches('0').trim_end_matches('.');
                let (side, shift) = if x > lane.right() - 24.0 {
                    (Align2::RIGHT_TOP, -7.0)
                } else {
                    (Align2::LEFT_TOP, 7.0)
                };
                let spot = pos2(x + shift, area.top() + 3.0);
                painter.text(spot, side, label, small.clone(), theme::FAINT);
            }

            let mut met = None;
            let pointer = response.interact_pointer_pos().or(response.hover_pos());
            for (row, group) in rows.iter().enumerate() {
                let y = area.top() + RULER + ROW * (row as f32 + 0.5);
                let name = document.frame().groups.get(usize::from(*group));
                let name = name.map_or("", |group| group.name.as_str());
                let tone = if *group == active { theme::ACCENT } else { theme::TEXT };
                let clip_name = painter.with_clip_rect(Rect::from_min_max(
                    area.min,
                    pos2(lane.left() - 8.0, area.bottom()),
                ));
                let spot = pos2(area.left() + 8.0, y);
                clip_name.text(spot, Align2::LEFT_CENTER, name, FontId::proportional(12.0), tone);
                painter.hline(lane.x_range(), y, Stroke::new(1.0, theme::LINE));
                for time in key_times(&clip, *group) {
                    let centre = pos2(x_of(time), y);
                    let is_chosen = self
                        .key
                        .is_some_and(|(own, at)| own == *group && (at - time).abs() <= SAME);
                    let tone = if is_chosen { theme::ACCENT } else { theme::TEXT };
                    painter.circle_filled(centre, if is_chosen { 5.5 } else { 4.5 }, tone);
                    if pointer.is_some_and(|pointer| pointer.distance(centre) < 8.0) {
                        met = Some((*group, time));
                    }
                }
            }
            let now = x_of(self.time);
            painter.vline(now, area.y_range(), Stroke::new(1.5, theme::ACCENT));
            painter.circle_filled(pos2(now, area.top() + 8.0), 5.0, theme::ACCENT);

            let time_at = |pointer: Pos2| {
                let share = ((pointer.x - lane.left()) / lane.width()).clamp(0.0, 1.0);
                (share * clip.duration * 100.0).round() / 100.0
            };
            let is_pressed = ui.input(|input| input.pointer.primary_pressed());
            if is_pressed && response.contains_pointer() && response.is_pointer_button_down_on() {
                self.key = met;
                self.drag = met.map(|(_, time)| time);
                self.is_playing = false;
            }
            if response.is_pointer_button_down_on()
                && ui.input(|input| input.pointer.button_down(PointerButton::Primary))
                && let Some(pointer) = pointer
            {
                let time = time_at(pointer);
                match self.drag {
                    Some(start) if (time - start).abs() > SAME || response.dragged() => {
                        self.move_key(document, time);
                    }
                    Some(_) => {}
                    None => self.time = time,
                }
                if let Some((_, time)) = self.key {
                    self.time = time;
                }
            } else {
                self.drag = None;
            }
        });
    }
}

/// Instants où un groupe a au moins une clé.
fn key_times(clip: &Clip, group: u16) -> Vec<f32> {
    let tracks = clip.tracks.iter().filter(|track| track.group == group);
    let mut times: Vec<f32> = tracks.flat_map(|track| track.keys.iter().map(|k| k.time)).collect();
    times.sort_unstable_by(f32::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() <= SAME);
    times
}

fn put_key(track: &mut Track, key: Key) {
    track.keys.retain(|old| (old.time - key.time).abs() > SAME);
    let place = track.keys.partition_point(|old| old.time < key.time);
    track.keys.insert(place, key);
}

/// `start` devient la première clé d'une piste neuve, pour que le mouvement parte du repos.
fn set_key(clip: &mut Clip, group: u16, channel: Channel, key: Key, start: [f32; 4]) {
    let known = clip.tracks.iter().position(|t| t.group == group && t.channel == channel);
    let interpolation = clip.tracks.first().map_or(Interpolation::Smooth, |t| t.interpolation);
    let index = known.unwrap_or_else(|| {
        let keys = vec![Key { time: 0.0, value: start }];
        clip.tracks.push(Track { group, channel, interpolation, keys });
        clip.tracks.len() - 1
    });
    put_key(&mut clip.tracks[index], key);
}

/// Retire les clés posées après la fin.
fn fit(clip: &mut Clip) {
    for track in &mut clip.tracks {
        track.keys.retain(|key| key.time <= clip.duration + SAME);
    }
    clip.tracks.retain(|track| !track.keys.is_empty());
}

/// Écart lisible entre deux graduations.
fn nice_step(duration: f32, width: f32) -> f32 {
    let least = duration * 46.0 / width.max(1.0);
    let steps = [0.01, 0.02, 0.05, 0.1, 0.2, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0];
    steps.into_iter().find(|step| *step >= least).unwrap_or(60.0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dot_core::Joint;
    use dot_format::{Clip, Group, Limits, Model};
    use glam::{Quat, Vec3};

    use super::{Timeline, key_times};
    use crate::document::Document;

    fn walk() -> (Document, Timeline) {
        let mut model = Model::default();
        model.groups.push(Group { parent: Some(0), ..Group::new("bras") });
        let tracks = Vec::new();
        model.clips.push(Clip { name: "salut".into(), duration: 1.0, looping: false, tracks });
        (Document::new(model), Timeline { is_open: true, ..Timeline::default() })
    }

    fn raised(height: f32) -> Joint {
        let translation = Vec3::Y * height;
        Joint { translation, rotation: Quat::IDENTITY, scale: 1.0 }
    }

    #[test]
    fn deplacer_un_groupe_pose_une_cle_et_part_du_repos() {
        let (mut document, mut timeline) = walk();
        timeline.time = 0.5;
        timeline.record(&mut document, 1, &raised(2.0));
        document.check().unwrap();
        let tracks = &document.frame().clips[0].tracks;
        assert_eq!(tracks.len(), 1, "seul ce qui change est animé");
        assert_eq!(key_times(&document.frame().clips[0], 1), [0.0, 0.5]);

        let height = |timeline: &Timeline| timeline.joints(document.frame())[1].translation.y;
        assert_eq!(height(&timeline), 2.0);
        timeline.time = 0.0;
        assert_eq!(height(&timeline), 0.0);
        timeline.time = 0.25;
        assert!((height(&timeline) - 1.0).abs() < 1.0e-5);
        timeline.is_open = false;
        assert_eq!(height(&timeline), 0.0, "fermée, l'animation montre la pose de repos");
    }

    #[test]
    fn les_cles_restent_dans_l_ordre_quand_on_les_deplace() {
        let (mut document, mut timeline) = walk();
        for (time, height) in [(0.6, 3.0), (0.2, 1.0), (0.4, 2.0)] {
            timeline.time = time;
            timeline.record(&mut document, 1, &raised(height));
        }
        timeline.key = Some((1, 0.2));
        timeline.move_key(&mut document, 0.9);
        assert_eq!(key_times(&document.frame().clips[0], 1), [0.0, 0.4, 0.6, 0.9]);
        document.to_model().validate(&Limits::default()).unwrap();
        assert!(timeline.remove_key(&mut document));
        assert_eq!(key_times(&document.frame().clips[0], 1), [0.0, 0.4, 0.6]);
    }

    #[test]
    fn la_lecture_s_arrete_ou_reprend_au_debut() {
        let (mut document, mut timeline) = walk();
        timeline.is_playing = true;
        assert!(timeline.advance(document.frame(), 1.5));
        assert!(!timeline.is_playing && timeline.time == 1.0);
        document.edit_frame(|frame| frame.clips[0].looping = true);
        (timeline.is_playing, timeline.time) = (true, 0.75);
        assert!(timeline.advance(document.frame(), 0.5));
        assert!(timeline.is_playing && (timeline.time - 0.25).abs() < 1.0e-6);
    }
}
