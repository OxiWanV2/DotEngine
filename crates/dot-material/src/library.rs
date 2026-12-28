//! Matières prêtes à l'emploi. Leur texte se copie et se modifie comme n'importe quelle règle.

use dot_format::Material;

macro_rules! rules {
    ($($name:literal),* $(,)?) => {
        const RULES: &[(&str, &str)] =
            &[$(($name, include_str!(concat!("../rules/", $name, ".dotr")))),*];
    };
}

rules!(
    "bois",
    "brique",
    "ecorce",
    "feuillage",
    "glace",
    "herbe",
    "lave",
    "marbre",
    "metal",
    "mousse",
    "neige",
    "paves",
    "roche",
    "sable",
    "terre",
    "tuiles",
);

pub fn names() -> impl Iterator<Item = &'static str> {
    RULES.iter().map(|(name, _)| *name)
}

/// Texte d'une règle de la bibliothèque.
pub fn source(name: &str) -> Option<&'static str> {
    RULES.iter().find(|(known, _)| *known == name).map(|(_, source)| *source)
}

/// Matière prête à être ajoutée à un modèle.
pub fn material(name: &str) -> Option<Material> {
    let rule = source(name)?.to_owned();
    Some(Material { rule: Some(rule), ..Material::new(name) })
}
