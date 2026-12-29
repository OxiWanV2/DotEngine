//! L'éditeur utilisé à la souris et au clavier, comme le ferait quelqu'un.
#![allow(clippy::unwrap_used)]

mod commun;

use std::path::PathBuf;

use commun::{Robot, line, middle};
use dot_core::rng::Rng;
use dot_editor::document::State;
use dot_editor::editor::{Dialog, Reach, Tool};
use dot_format::Model;
use egui::{Key, Modifiers, PointerButton, pos2, vec2};
use glam::Vec3;

macro_rules! robot {
    () => {
        match Robot::new() {
            Some(robot) => robot,
            None => return,
        }
    };
}

/// Dossier propre à un test, retiré à la fin.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("dot-editor-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn count(robot: &mut Robot) -> usize {
    robot.editor().document.state().len()
}

fn highest(state: &State) -> f32 {
    state.dots().map(|(dot, _)| dot.position[1]).fold(f32::NEG_INFINITY, f32::max)
}

/// Un pavé posé au milieu de la vue.
fn with_block() -> Option<Robot> {
    let mut robot = Robot::new()?;
    robot.press(Key::U, Modifiers::NONE);
    robot.click(middle());
    assert!(count(&mut robot) > 1000);
    Some(robot)
}

#[test]
fn un_trait_pose_des_points_et_s_annule_d_un_coup() {
    let mut robot = robot!();
    robot.press(Key::B, Modifiers::NONE);
    robot.drag(&line(middle(), middle() + vec2(150.0, 20.0), 12), PointerButton::Primary);
    let laid = count(&mut robot);
    assert!(laid > 50, "{laid} points");
    assert!(robot.editor().title().starts_with("sans titre*"));

    robot.press(Key::Z, Modifiers::COMMAND);
    assert_eq!(count(&mut robot), 0);
    assert!(robot.editor().title().starts_with("sans titre -"));
    robot.press(Key::Y, Modifiers::COMMAND);
    assert_eq!(count(&mut robot), laid);
}

#[test]
fn repasser_au_meme_endroit_ne_double_pas_les_points() {
    let mut robot = robot!();
    let path = line(middle(), middle() + vec2(90.0, 0.0), 10);
    robot.drag(&path, PointerButton::Primary);
    let once = count(&mut robot);
    robot.drag(&path, PointerButton::Primary);
    let twice = count(&mut robot);
    assert!(twice < once * 5 / 4, "{once} puis {twice}");
}

#[test]
fn echap_abandonne_le_geste_en_cours() {
    let Some(mut robot) = with_block() else { return };
    let before = robot.editor().document.state().id();
    robot.press(Key::E, Modifiers::NONE);
    robot.hover(middle());
    let modifiers = Modifiers::NONE;
    let button = |pressed| egui::Event::PointerButton {
        pos: middle(),
        button: PointerButton::Primary,
        pressed,
        modifiers,
    };
    robot.step(vec![button(true)]);
    robot.hover(middle() + vec2(30.0, 0.0));
    assert_ne!(robot.editor().document.state().id(), before);
    robot.press(Key::Escape, modifiers);
    assert_eq!(robot.editor().document.state().id(), before);
    robot.step(vec![button(false)]);
    assert_eq!(robot.editor().document.state().id(), before);
}

#[test]
fn chaque_outil_fait_ce_qu_il_annonce() {
    let Some(mut robot) = with_block() else { return };
    let spot = middle() - vec2(0.0, 30.0);
    let red =
        |state: &State| state.dots().filter(|(dot, _)| dot.color[..3] == [200, 10, 10]).count();

    let laid = count(&mut robot);
    robot.press(Key::P, Modifiers::NONE);
    robot.editor().ink.color = [200, 10, 10];
    robot.editor().brush.strength = 1.0;
    robot.drag(&[spot, spot], PointerButton::Primary);
    let painted = red(robot.editor().document.state());
    assert!(painted > 5 && painted < laid / 2, "{painted} points peints sur {laid}");
    assert_eq!(count(&mut robot), laid);

    robot.press(Key::R, Modifiers::NONE);
    robot.press(Key::Num5, Modifiers::NONE);
    robot.press(Key::F, Modifiers::NONE);
    robot.rest(40);
    let before = highest(robot.editor().document.state());
    robot.drag(&line(middle(), middle(), 20), PointerButton::Primary);
    let after = highest(robot.editor().document.state());
    assert!(after > before + 0.005, "le relief passe de {before} à {after}");

    robot.press(Key::E, Modifiers::NONE);
    let sculpted = count(&mut robot);
    robot.click(middle());
    assert!(count(&mut robot) < sculpted);

    robot.press(Key::I, Modifiers::NONE);
    robot.editor().ink.color = [1, 2, 3];
    robot.click(middle() + vec2(150.0, 0.0));
    assert_ne!(robot.editor().ink.color, [1, 2, 3]);
    robot.editor().document.check().unwrap();
}

#[test]
fn les_cubes_s_empilent_et_se_retirent() {
    let mut robot = robot!();
    robot.press(Key::C, Modifiers::NONE);
    robot.click(middle());
    assert_eq!(count(&mut robot), 1);
    robot.click(middle() - vec2(0.0, 6.0));
    assert_eq!(count(&mut robot), 2);
    robot.hold(Modifiers::COMMAND);
    robot.click(middle() - vec2(0.0, 6.0));
    robot.hold(Modifiers::NONE);
    assert_eq!(count(&mut robot), 1);
    robot.editor().document.check().unwrap();
}

#[test]
fn un_rectangle_selectionne_puis_supprime() {
    let Some(mut robot) = with_block() else { return };
    let all = count(&mut robot);
    robot.press(Key::S, Modifiers::NONE);
    robot.editor().choices.reach = Reach::Rectangle;
    let half = [pos2(300.0, 60.0), pos2(500.0, 300.0), pos2(720.0, 860.0)];
    robot.drag(&half, PointerButton::Primary);
    let chosen = robot.editor().document.state().chosen();
    assert!(chosen > all / 5 && chosen < all * 4 / 5, "{chosen} sur {all}");
    robot.press(Key::Delete, Modifiers::NONE);
    assert_eq!(count(&mut robot), all - chosen);

    robot.press(Key::A, Modifiers::COMMAND);
    assert_eq!(robot.editor().document.state().chosen(), all - chosen);
    robot.press(Key::Escape, Modifiers::NONE);
    assert_eq!(robot.editor().document.state().chosen(), 0);
}

#[test]
fn tirer_une_poignee_deplace_le_groupe() {
    let Some(mut robot) = with_block() else { return };
    robot.press(Key::Num1, Modifiers::NONE);
    robot.press(Key::V, Modifiers::NONE);
    robot.rest(40);
    let pivot = Vec3::ZERO;
    let size = glam::vec2(895.0, 838.0);
    let centre = robot.editor().view.project(pivot, size).unwrap();
    let arm = pos2(278.0 + centre.x + 60.0, 31.0 + centre.y);
    robot.drag(&line(arm, arm + vec2(100.0, 40.0), 8), PointerButton::Primary);
    let [x, y, z] = robot.editor().group().translation;
    assert!(x > 0.05 && y == 0.0 && z == 0.0, "déplacé de {x} {y} {z}");
    robot.press(Key::Z, Modifiers::COMMAND);
    assert_eq!(robot.editor().group().translation, [0.0; 3]);
}

#[test]
fn deplacer_un_groupe_pendant_une_animation_pose_une_cle() {
    let Some(mut robot) = with_block() else { return };
    robot.press(Key::T, Modifiers::NONE);
    robot.push("Nouvelle");
    robot.editor().timeline.time = 0.5;
    let mut joint = dot_core::Joint::rest(robot.editor().group());
    joint.translation.y = 1.0;
    robot.editor().set_joint(joint);
    robot.rest(1);
    let editor = robot.editor();
    assert_eq!(editor.group().translation, [0.0; 3], "la pose de repos n'a pas changé");
    assert_eq!(editor.document.frame().clips[0].tracks[0].keys.len(), 2);

    editor.timeline.time = 0.0;
    robot.press(Key::Space, Modifiers::NONE);
    robot.rest(12);
    let editor = robot.editor();
    assert!(editor.timeline.is_playing && editor.poses()[0].translation.y > 0.1);
    editor.document.check().unwrap();
}

#[test]
fn un_nom_se_tape_sans_declencher_les_raccourcis() {
    let mut robot = robot!();
    let row = robot.seek("racine").unwrap().center();
    robot.click(row);
    robot.click(row);
    assert_eq!(robot.editor().renaming, Some(0));
    robot.press(Key::A, Modifiers::COMMAND);
    robot.step(vec![
        egui::Event::Text("roue".into()),
        egui::Event::Key {
            key: Key::R,
            physical_key: Some(Key::R),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    robot.press(Key::Enter, Modifiers::NONE);
    robot.rest(1);
    assert_eq!(robot.editor().document.frame().groups[0].name, "roue");
    assert_eq!((robot.editor().tool, robot.editor().renaming), (Tool::Lay, None));
}

#[test]
fn les_chiffres_d_un_clavier_francais_tournent_la_vue() {
    let mut robot = robot!();
    let before = robot.editor().view;
    robot.step(vec![egui::Event::Key {
        key: Key::Num1,
        physical_key: Some(Key::Num1),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::SHIFT,
    }]);
    robot.rest(40);
    assert_ne!(robot.editor().view, before);
}

#[test]
fn la_vue_tourne_glisse_et_zoome() {
    let mut robot = robot!();
    let path = line(middle(), middle() + vec2(120.0, 40.0), 6);
    let mut seen = vec![robot.editor().view.aim()];
    for button in [PointerButton::Secondary, PointerButton::Middle] {
        robot.drag(&path, button);
        robot.rest(20);
        seen.push(robot.editor().view.aim());
    }
    robot.wheel(middle(), 3.0);
    robot.rest(20);
    seen.push(robot.editor().view.aim());
    assert!(seen.windows(2).all(|pair| pair[0] != pair[1]), "{seen:?}");
    assert!(seen[3].distance < seen[2].distance);
    assert_eq!(count(&mut robot), 0, "naviguer ne dessine rien");
}

#[test]
fn l_editeur_se_repose_quand_rien_ne_bouge() {
    let Some(mut robot) = with_block() else { return };
    robot.hover(pos2(700.0, 15.0));
    let mut frames = 0;
    while robot.delay.is_zero() {
        robot.rest(1);
        frames += 1;
        assert!(frames < 400, "l'image se redessine sans fin");
    }
}

#[test]
fn enregistrer_puis_rouvrir_rend_le_meme_modele() {
    let Some(mut robot) = with_block() else { return };
    let folder = Folder::new("aller-retour");
    robot.editor().document.path = Some(folder.file("ancien.dotm"));
    robot.press(Key::S, Modifiers::COMMAND | Modifiers::SHIFT);
    robot.rest(20);
    let name = robot.seek("ancien.dotm").unwrap().center();
    robot.click(name);
    robot.press(Key::A, Modifiers::COMMAND);
    robot.write("caisse");
    robot.rest(1);
    robot.push("Enregistrer");
    robot.wait();
    let path = folder.file("caisse.dotm");
    assert!(robot.editor().title().starts_with("caisse.dotm -"), "{}", robot.editor().title());
    let model = Model::load(&path).unwrap();
    assert_eq!(model.dots.len(), count(&mut robot));

    let mut other = Robot::new().unwrap();
    other.editor().receive(path);
    other.wait();
    let sorted = |state: &State| {
        let mut dots: Vec<[u32; 3]> =
            state.dots().map(|(dot, _)| dot.position.map(f32::to_bits)).collect();
        dots.sort_unstable();
        dots
    };
    assert_eq!(sorted(other.editor().document.state()), sorted(robot.editor().document.state()));
}

#[test]
fn remplacer_un_fichier_demande_une_confirmation() {
    let Some(mut robot) = with_block() else { return };
    let folder = Folder::new("remplacer");
    let path = folder.file("precieux.dotm");
    std::fs::write(&path, b"a garder").unwrap();
    robot.editor().document.path = Some(path.clone());
    robot.press(Key::S, Modifiers::COMMAND | Modifiers::SHIFT);
    robot.rest(20);
    robot.push("Enregistrer");
    robot.wait();
    assert_eq!(std::fs::read(&path).unwrap(), b"a garder");
    robot.push("Remplacer");
    robot.wait();
    assert!(Model::load(&path).is_ok());
}

#[test]
fn des_changements_ne_se_perdent_pas_sans_question() {
    let Some(mut robot) = with_block() else { return };
    let laid = count(&mut robot);
    robot.press(Key::N, Modifiers::COMMAND);
    robot.rest(20);
    assert!(matches!(robot.editor().dialog, Some(Dialog::Unsaved(_))));
    assert_eq!(count(&mut robot), laid);
    robot.push("Annuler");
    assert!(robot.editor().dialog.is_none());
    assert_eq!(count(&mut robot), laid);

    robot.press(Key::Q, Modifiers::COMMAND);
    robot.rest(20);
    assert!(!robot.editor().is_closing);
    robot.push("Ne pas enregistrer");
    assert!(robot.editor().is_closing);
}

#[test]
fn enregistrer_avant_de_quitter_va_jusqu_au_bout() {
    let Some(mut robot) = with_block() else { return };
    let folder = Folder::new("quitter");
    robot.press(Key::Q, Modifiers::COMMAND);
    robot.rest(20);
    let Some(Dialog::Unsaved(action)) = robot.editor().dialog else { panic!() };
    robot.editor().document.path = Some(folder.file("fin.dotm"));
    robot.editor().answer_unsaved(action, true);
    robot.wait();
    assert!(robot.editor().is_closing && folder.file("fin.dotm").is_file());
}

#[test]
fn un_nouveau_modele_n_herite_pas_du_fichier_en_cours_d_ecriture() {
    let Some(mut robot) = with_block() else { return };
    let folder = Folder::new("heritage");
    robot.editor().document.path = Some(folder.file("ancien.dotm"));
    let events = [Key::S, Key::N].map(|key| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    });
    robot.step(events.to_vec());
    robot.wait();
    robot.rest(1);
    let editor = robot.editor();
    assert!(editor.dialog.is_none() && editor.document.state().is_empty());
    assert_eq!(editor.document.path, None);
    assert!(Model::load(folder.file("ancien.dotm")).unwrap().dots.len() > 1000);
}

#[test]
fn un_plantage_ne_fait_pas_perdre_le_modele() {
    let Some(mut robot) = with_block() else { return };
    let folder = Folder::new("secours");
    let copies = || {
        let names = std::fs::read_dir(&folder.0).unwrap().flatten().map(|entry| entry.path());
        names.filter(|path| path.extension().is_some_and(|end| end == "dotm")).count()
    };
    let laid = count(&mut robot);
    robot.editor().guard(&folder.0);
    robot.rest(1);
    assert!(robot.editor().dialog.is_none() && copies() == 0);
    robot.skip(61.0);
    while copies() == 0 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // Un éditeur encore ouvert garde sa copie pour lui.
    let mut other = Robot::new().unwrap();
    other.editor().guard(&folder.0);
    assert!(other.editor().dialog.is_none());
    other.editor().close();

    drop(robot);
    let mut robot = Robot::new().unwrap();
    robot.editor().guard(&folder.0);
    robot.rest(20);
    robot.push("Reprendre");
    robot.wait();
    assert_eq!(count(&mut robot), laid);
    assert!(robot.editor().title().starts_with("sans titre*"));
    assert_eq!(copies(), 1, "la copie reprise reste là tant que rien ne la remplace");

    let safe = Folder::new("a-l-abri");
    robot.editor().document.path = Some(safe.file("fin.dotm"));
    robot.press(Key::S, Modifiers::COMMAND);
    robot.wait();
    robot.rest(2);
    assert_eq!(copies(), 0, "tout est enregistré");
    robot.editor().close();
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 0);
}

#[test]
fn une_regle_fautive_s_explique_et_ne_touche_pas_au_modele() {
    let Some(mut robot) = with_block() else { return };
    robot.push("Règle");
    robot.rest(20);
    let field = robot.seek("Règle").unwrap();
    robot.click(field.left_bottom() + vec2(40.0, 40.0));
    robot.write("color = rien_de_connu(3)");
    robot.rest(1);
    let editor = robot.editor();
    assert!(editor.draft.as_ref().unwrap().error.is_some());
    assert_eq!(editor.material().rule, None);

    robot.press(Key::A, Modifiers::COMMAND);
    robot.write("color = base * 0.5");
    robot.rest(1);
    let editor = robot.editor();
    assert!(editor.draft.as_ref().unwrap().error.is_none());
    assert_eq!(editor.material().rule.as_deref(), Some("color = base * 0.5"));
}

/// Des gestes au hasard, partout dans la fenêtre : rien ne doit casser ni rendre le modèle
/// invalide.
fn scramble(seed: u64, steps: u32) {
    let mut robot = robot!();
    let folder = Folder::new(&format!("hasard-{seed}"));
    let mut rng = Rng::new(seed);
    let mut draw = move |below: u32| ((rng.unit() * below as f32) as u32).min(below - 1);
    let keys = [
        Key::V,
        Key::S,
        Key::B,
        Key::C,
        Key::U,
        Key::P,
        Key::M,
        Key::R,
        Key::E,
        Key::I,
        Key::L,
        Key::F,
        Key::O,
        Key::G,
        Key::T,
        Key::Space,
        Key::K,
        Key::Delete,
        Key::Escape,
        Key::Num1,
        Key::Num5,
        Key::Plus,
        Key::Minus,
        Key::Enter,
        Key::Tab,
        Key::Backspace,
    ];
    let commands = [Key::Z, Key::Z, Key::Y, Key::A, Key::D, Key::N, Key::S];
    for step in 0..steps {
        robot.editor().document.path = Some(folder.file("hasard.dotm"));
        let spot = pos2(draw(1440) as f32, draw(900) as f32);
        let near = middle() + vec2(draw(500) as f32 - 250.0, draw(400) as f32 - 200.0);
        match draw(12) {
            0..=2 => robot.click(spot),
            3..=6 => {
                let to = near + vec2(draw(200) as f32 - 100.0, draw(200) as f32 - 100.0);
                let button = match draw(6) {
                    0 => PointerButton::Secondary,
                    1 => PointerButton::Middle,
                    _ => PointerButton::Primary,
                };
                robot.drag(&line(near, to, 4), button);
            }
            7 => robot.drag(&[spot, near], PointerButton::Primary),
            8 => robot.press(commands[draw(commands.len() as u32) as usize], Modifiers::COMMAND),
            9 => robot.wheel(near, draw(7) as f32 - 3.0),
            10 => robot.write(["7", "abc", "-1", ".", "é"][draw(5) as usize]),
            _ => robot.press(keys[draw(keys.len() as u32) as usize], Modifiers::NONE),
        }
        robot.wait();
        let is_huge = count(&mut robot) > 150_000;
        let editor = robot.editor();
        // Le choix d'un fichier mènerait hors du dossier de ce test.
        if matches!(editor.dialog, Some(Dialog::Files(..))) {
            editor.dialog = None;
        }
        if is_huge {
            editor.show_document(Default::default());
        }
        if step % 40 == 0 {
            editor.document.check().unwrap_or_else(|error| panic!("étape {step} : {error}"));
        }
    }
}

#[test]
fn des_gestes_au_hasard_ne_cassent_rien() {
    scramble(7, 200);
}

#[test]
fn d_autres_gestes_au_hasard_ne_cassent_rien() {
    scramble(1234, 200);
}
