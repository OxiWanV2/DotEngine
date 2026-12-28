use std::collections::HashMap;
use std::sync::LazyLock;

use dot_format::{Dot, Model, Shape};
use glam::{IVec2, Vec3};

/// Hauteur d'une majuscule et distance entre deux lignes, en points.
pub(crate) const CAP: i32 = 7;
pub(crate) const LINE: i32 = 12;
const ROWS: usize = 9;
const SPACE: i32 = 3;
const UNKNOWN: char = '□';

/// Lettres composées d'une lettre simple et d'un accent.
const ACCENTED: [(&str, &str, Accent); 6] = [
    ("áéíóúýÁÉÍÓÚÝ", "aeıouyAEIOUY", Accent::Acute),
    ("àèìòùÀÈÌÒÙ", "aeıouAEIOU", Accent::Grave),
    ("âêîôûÂÊÎÔÛ", "aeıouAEIOU", Accent::Circumflex),
    ("äëïöüÿÄËÏÖÜŸ", "aeıouyAEIOUY", Accent::Diaeresis),
    ("ãñõÃÑÕ", "anoANO", Accent::Tilde),
    ("çÇ", "cC", Accent::Cedilla),
];

static FONT: LazyLock<HashMap<char, Glyph>> = LazyLock::new(|| read(include_str!("font.txt")));

#[derive(Clone, Copy)]
enum Accent {
    Acute,
    Grave,
    Circumflex,
    Diaeresis,
    Tilde,
    Cedilla,
}

impl Accent {
    fn rows(self) -> [&'static str; 2] {
        match self {
            Self::Acute => ["..#", ".#."],
            Self::Grave => ["#..", ".#."],
            Self::Circumflex => [".#.", "#.#"],
            Self::Diaeresis => ["#.#", "..."],
            Self::Tilde => [".#.#", "#.#."],
            Self::Cedilla => [".#.", "#.."],
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Glyph {
    width: i32,
    /// Colonne et ligne de chaque point, depuis le haut des majuscules.
    dots: Vec<IVec2>,
}

fn read(text: &str) -> HashMap<char, Glyph> {
    let mut glyphs = HashMap::from([(' ', Glyph { width: SPACE, dots: Vec::new() })]);
    let mut lines = text.lines().filter(|line| !line.is_empty());
    while let Some(names) = lines.next() {
        let rows: Vec<&[u8]> = lines.by_ref().take(ROWS).map(str::as_bytes).collect();
        let starts: Vec<(usize, char)> =
            names.chars().enumerate().filter(|(_, name)| *name != ' ').collect();
        for (index, (start, name)) in starts.iter().enumerate() {
            let next = starts.get(index + 1).map(|(next, _)| next - 1);
            let end = next.unwrap_or_else(|| rows.iter().map(|row| row.len()).max().unwrap_or(0));
            let mut glyph = Glyph { width: (end - start) as i32, dots: Vec::new() };
            for (y, row) in rows.iter().enumerate() {
                let lit = (*start..end).filter(|x| row.get(*x) == Some(&b'#'));
                glyph.dots.extend(lit.map(|x| IVec2::new((x - start) as i32, y as i32)));
            }
            glyphs.insert(*name, glyph);
        }
    }
    for (names, letters, accent) in ACCENTED {
        for (name, letter) in names.chars().zip(letters.chars()) {
            glyphs.insert(name, accented(&glyphs[&letter], letter.is_uppercase(), accent));
        }
    }
    glyphs
}

fn accented(letter: &Glyph, is_capital: bool, accent: Accent) -> Glyph {
    let rows = accent.rows();
    let accent_width = rows[0].len() as i32;
    let width = letter.width.max(accent_width);
    let shift = IVec2::new((width - letter.width) / 2, 0);
    let mut dots: Vec<IVec2> = letter.dots.iter().map(|dot| *dot + shift).collect();
    let top = match accent {
        Accent::Cedilla => CAP,
        _ if is_capital => -2,
        _ => 0,
    };
    for (y, row) in rows.iter().enumerate() {
        let lit = row.bytes().enumerate().filter(|(_, byte)| *byte == b'#');
        dots.extend(
            lit.map(|(x, _)| IVec2::new(x as i32 + (width - accent_width) / 2, top + y as i32)),
        );
    }
    Glyph { width, dots }
}

fn glyph(letter: char) -> &'static Glyph {
    FONT.get(&letter).unwrap_or_else(|| &FONT[&UNKNOWN])
}

fn line_width(line: &str) -> i32 {
    let total: i32 = line.chars().map(|letter| glyph(letter).width + 1).sum();
    (total - 1).max(0)
}

/// Largeur et hauteur d'un texte, en points, du haut des majuscules à la dernière ligne de base.
pub fn text_size(text: &str) -> IVec2 {
    let width = text.split('\n').map(line_width).max().unwrap_or(0);
    IVec2::new(width, CAP + LINE * (text.split('\n').count() as i32 - 1))
}

/// Colonne et ligne de chaque point d'un texte. `align` vaut 0 à gauche, 1 à droite.
pub fn text_dots(text: &str, align: f32, mut visit: impl FnMut(IVec2)) {
    let width = text_size(text).x;
    for (row, line) in text.split('\n').enumerate() {
        let mut x = ((width - line_width(line)) as f32 * align).round() as i32;
        for letter in line.chars() {
            let glyph = glyph(letter);
            glyph.dots.iter().for_each(|dot| visit(*dot + IVec2::new(x, row as i32 * LINE)));
            x += glyph.width + 1;
        }
    }
}

/// Texte à placer dans le monde, centré sur l'origine et tourné vers +Z.
pub fn text_model(text: &str, dot: f32, color: [u8; 4], shape: Shape) -> Model {
    let half = text_size(text).as_vec2() * 0.5;
    let mut dots = Vec::new();
    text_dots(text, 0.5, |spot| {
        let place = (spot.as_vec2() + 0.5 - half) * dot;
        let position = Vec3::new(place.x, -place.y, 0.0);
        let made = Dot::new(position.into(), dot, color).with_normal([0.0, 0.0, 1.0]);
        dots.push(made.with_shape(shape));
    });
    Model::from_dots(dots)
}

#[cfg(test)]
mod tests {
    use glam::IVec2;

    use super::{FONT, text_dots, text_size};

    #[test]
    fn toutes_les_lettres_francaises_ont_un_dessin() {
        let letters = "aàâäbcçdeéèêëfghiîïjklmnoôöpqrstuùûüvwxyÿzœæ";
        let marks = "0123456789 .,;:!?'’\"-+=*/\\()[]{}<>%&#@$_|^~`°«»…·•€→←↑↓×□";
        for letter in letters.chars().chain(letters.to_uppercase().chars()).chain(marks.chars()) {
            assert!(FONT.contains_key(&letter), "{letter}");
        }
        for ascii in ' '..='~' {
            assert!(FONT.contains_key(&ascii), "{ascii}");
        }
    }

    #[test]
    fn deux_lettres_ne_se_ressemblent_jamais() {
        let mut seen: Vec<(char, &Vec<IVec2>)> = Vec::new();
        for (letter, glyph) in FONT.iter() {
            let twin = seen.iter().find(|(_, dots)| **dots == glyph.dots);
            assert!(twin.is_none(), "{letter} et {twin:?}");
            assert!(
                glyph
                    .dots
                    .iter()
                    .all(|dot| (0..glyph.width).contains(&dot.x) && (-2..9).contains(&dot.y))
            );
            seen.push((*letter, &glyph.dots));
        }
    }

    #[test]
    fn un_texte_est_aligne_ligne_par_ligne() {
        assert_eq!(text_size("Ab"), IVec2::new(11, 7));
        assert_eq!(text_size(""), IVec2::new(0, 7));
        assert_eq!(text_size("i\nAb"), IVec2::new(11, 19));
        let column = |align| {
            let mut found = Vec::new();
            text_dots("i\nAb", align, |dot| found.push(dot));
            found[0].x
        };
        assert_eq!((column(0.0), column(0.5), column(1.0)), (0, 5, 10));
    }
}
