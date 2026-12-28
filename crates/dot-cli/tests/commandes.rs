#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use dot_format::{FIRST_CUSTOM_SHAPE, Model};

const CUBE: &str = "
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
usemtl mur
f 1 2 3 4
";

/// Dossier temporaire, effacé à la fin du test.
struct Workspace(PathBuf);

impl Workspace {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("dotengine-cli-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("mur.obj"), CUBE).unwrap();
        Self(path)
    }

    fn run(&self, arguments: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_dotengine"))
            .args(arguments.split_whitespace())
            .current_dir(&self.0)
            .output()
            .unwrap()
    }

    fn succeed(&self, arguments: &str) -> String {
        let output = self.run(arguments);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{arguments} : {errors}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn fail(&self, arguments: &str, code: i32) -> String {
        let output = self.run(arguments);
        assert_eq!(output.status.code(), Some(code), "{arguments}");
        String::from_utf8(output.stderr).unwrap()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn un_maillage_devient_un_modele_que_l_on_peut_verifier() {
    let workspace = Workspace::new("convert");
    let text = workspace.succeed("convert mur.obj --spacing 0.02 --scale 2 --rule mur=brique");
    assert!(text.starts_with("mur.dotm : ") && text.contains("1 matière"), "{text}");
    let model = Model::load(workspace.0.join("mur.dotm")).unwrap();
    assert!((5500..7500).contains(&model.dots.len()), "{}", model.dots.len());
    assert!(model.tree.is_some());
    assert!(model.materials[0].rule.as_ref().is_some_and(|rule| rule.contains("briques")));

    let text = workspace.succeed("info mur.dotm");
    assert!(text.contains("2,00 x 2,00 x 0,00 m") && text.contains("mur : "), "{text}");
    assert!(workspace.succeed("check mur.dotm --untrusted").contains("valide"));
    workspace.succeed("export mur.dotm -o points.ply");
    let back = workspace.succeed("convert points.ply -o retour.dotm");
    assert!(back.contains("points") && workspace.0.join("retour.dotm").exists());
}

#[test]
fn un_modele_existant_n_est_pas_remplace_sans_le_demander() {
    let workspace = Workspace::new("force");
    workspace.succeed("convert mur.obj --dots 500");
    let before = fs::read(workspace.0.join("mur.dotm")).unwrap();
    let error = workspace.fail("convert mur.obj --dots 900", 1);
    assert!(error.contains("--force"), "{error}");
    assert_eq!(fs::read(workspace.0.join("mur.dotm")).unwrap(), before);
    workspace.succeed("convert mur.obj --dots 900 --force");
    assert_ne!(fs::read(workspace.0.join("mur.dotm")).unwrap(), before);
}

#[test]
fn un_modele_abime_est_signale() {
    let workspace = Workspace::new("check");
    workspace.succeed("convert mur.obj --dots 500");
    let mut bytes = fs::read(workspace.0.join("mur.dotm")).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    fs::write(workspace.0.join("abime.dotm"), bytes).unwrap();
    let output = workspace.run("check mur.dotm abime.dotm");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stdout).contains("mur.dotm : valide"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("abime.dotm : "));
}

#[test]
fn une_police_se_choisit_par_son_nom() {
    let workspace = Workspace::new("shape");
    workspace.succeed("convert mur.obj --dots 500 --shape étoile");
    let model = Model::load(workspace.0.join("mur.dotm")).unwrap();
    assert!(model.dots.iter().all(|dot| dot.shape == dot_format::Shape::Star.id()));
    assert!(model.dots.iter().all(|dot| dot.shape < FIRST_CUSTOM_SHAPE));
    let error = workspace.fail("convert mur.obj --shape coeur --force", 1);
    assert!(error.contains("police inconnue") && error.contains("losange"), "{error}");
}

#[test]
fn les_regles_se_listent_et_se_verifient() {
    let workspace = Workspace::new("rules");
    assert!(workspace.succeed("rules").lines().count() >= 16);
    fs::write(workspace.0.join("bonne.dotr"), workspace.succeed("rules show marbre")).unwrap();
    assert!(workspace.succeed("rules check bonne.dotr").contains("valide"));
    fs::write(workspace.0.join("fausse.dotr"), "color = rgb(1, 0\n").unwrap();
    let error = workspace.fail("rules check fausse.dotr", 1);
    assert!(error.contains("fausse.dotr : ligne "), "{error}");
}

#[test]
fn une_mauvaise_commande_est_expliquee() {
    let workspace = Workspace::new("usage");
    for (arguments, expected) in [
        ("ouvrir mur.obj", "commande inconnue"),
        ("convert", "il manque le nom"),
        ("convert mur.obj --spacing", "il manque une valeur"),
        ("convert mur.obj --spacing 0", "supérieur à zéro"),
        ("convert mur.obj --couleur", "option inconnue"),
        ("convert mur.obj autre.obj", "en trop"),
        ("render mur.obj --size 99999x10", "taille"),
    ] {
        let error = workspace.fail(arguments, 2);
        assert!(error.contains(expected), "{arguments} : {error}");
    }
    assert!(workspace.fail("info absent.dotm", 1).contains("absent.dotm : "));
    for command in ["info", "check", "convert", "export", "render", "rules", "bench"] {
        let help = workspace.succeed(&format!("{command} --help"));
        assert!(help.starts_with(&format!("Utilisation : dotengine {command}")), "{help}");
        assert!(help.lines().all(|line| line.chars().count() <= 100), "{command}");
    }
}
