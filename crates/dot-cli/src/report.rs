use std::io::{self, Write};

use dot_format::Model;

use crate::arguments::Result;

/// Écrit un résultat. Un lecteur qui se ferme avant la fin, comme `head`, n'est pas une erreur.
pub fn print(text: &str) -> Result<()> {
    match writeln!(io::stdout().lock(), "{text}") {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => Ok(result?),
    }
}

/// Nombre entier dont les milliers sont séparés.
pub fn count(value: u64) -> String {
    let digits = value.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push('\u{202f}');
        }
        text.push(digit);
    }
    text
}

pub fn decimal(value: f64, digits: usize) -> String {
    format!("{value:.digits$}").replace('.', ",")
}

pub fn bytes(value: u64) -> String {
    match value {
        0..1_000 => format!("{value} octets"),
        1_000..1_000_000 => format!("{} ko", decimal(value as f64 / 1.0e3, 1)),
        1_000_000..1_000_000_000 => format!("{} Mo", decimal(value as f64 / 1.0e6, 1)),
        _ => format!("{} Go", decimal(value as f64 / 1.0e9, 2)),
    }
}

/// Longueur en mètres, avec assez de décimales pour rester lisible à toutes les échelles.
pub fn length(value: f32) -> String {
    let digits = if value.abs() < 0.1 && value != 0.0 { 4 } else { 2 };
    decimal(value.into(), digits)
}

pub fn plural(value: usize, one: &str, many: &str) -> String {
    format!("{} {}", count(value as u64), if value > 1 { many } else { one })
}

/// Contenu d'un modèle en une ligne.
pub fn summary(model: &Model) -> String {
    let mut parts = vec![
        plural(model.dots.len(), "point", "points"),
        plural(model.materials.len(), "matière", "matières"),
    ];
    if model.groups.len() > 1 {
        parts.push(plural(model.groups.len(), "groupe", "groupes"));
    }
    if !model.clips.is_empty() {
        parts.push(plural(model.clips.len(), "animation", "animations"));
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_nombres_se_lisent_en_francais() {
        assert_eq!(count(7), "7");
        assert_eq!(count(1_234_567), "1\u{202f}234\u{202f}567");
        assert_eq!(bytes(999), "999 octets");
        assert_eq!(bytes(11_240_000), "11,2 Mo");
        assert_eq!(length(0.0125), "0,0125");
        assert_eq!(plural(1, "point", "points"), "1 point");
    }
}
