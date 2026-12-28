use glam::Vec3;

use crate::error::{Place, Result};

const MAX_TOKENS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Token<'a> {
    Number(f32),
    Color(Vec3),
    Name(&'a str),
    Symbol(char),
    End,
}

impl std::fmt::Display for Token<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Token::Number(value) => write!(f, "« {value} »"),
            Token::Color(_) => f.write_str("une couleur"),
            Token::Name(name) => write!(f, "« {name} »"),
            Token::Symbol(symbol) => write!(f, "« {symbol} »"),
            Token::End => f.write_str("la fin du texte"),
        }
    }
}

pub(crate) fn tokenize(source: &str) -> Result<Vec<(Token<'_>, Place)>> {
    let mut tokens = Vec::new();
    for (row, line) in source.lines().enumerate() {
        let code = line.split("//").next().unwrap_or_default();
        let mut rest = code.trim_start();
        while let Some(first) = rest.chars().next() {
            let column = code[..code.len() - rest.len()].chars().count() as u32 + 1;
            let place = Place { line: row as u32 + 1, column };
            if tokens.len() >= MAX_TOKENS {
                return Err(place.error("règle trop longue"));
            }
            let (token, length) = read(rest, first).map_err(|message| place.error(message))?;
            tokens.push((token, place));
            rest = rest[length..].trim_start();
        }
    }
    let last = source.lines().count().max(1) as u32;
    tokens.push((Token::End, Place { line: last, column: 1 }));
    Ok(tokens)
}

fn read(rest: &str, first: char) -> Result<(Token<'_>, usize), String> {
    let span = |accept: fn(char) -> bool| rest.find(|c| !accept(c)).unwrap_or(rest.len());
    match first {
        '#' => {
            let digits = &rest
                [1..1 + rest[1..].find(|c: char| !c.is_alphanumeric()).unwrap_or(rest.len() - 1)];
            let color =
                parse_color(digits).ok_or("couleur attendue sous la forme #rvb ou #rrvvbb")?;
            Ok((Token::Color(color), digits.len() + 1))
        }
        '0'..='9' | '.' if first != '.' || rest[1..].starts_with(|c: char| c.is_ascii_digit()) => {
            let length = number_length(rest);
            let value: f32 = rest[..length].parse().map_err(|_| "nombre illisible")?;
            if !value.is_finite() {
                return Err("nombre trop grand".into());
            }
            Ok((Token::Number(value), length))
        }
        'a'..='z' | 'A'..='Z' | '_' => {
            let length = span(|c| c.is_ascii_alphanumeric() || c == '_');
            Ok((Token::Name(&rest[..length]), length))
        }
        '+' | '-' | '*' | '/' | '(' | ')' | '{' | '}' | ',' | '.' | '=' | ';' => {
            Ok((Token::Symbol(first), 1))
        }
        other => Err(format!("caractère « {} » inattendu", other.escape_default())),
    }
}

fn number_length(text: &str) -> usize {
    let digits = |from: usize| {
        let tail = &text[from..];
        from + tail.find(|c: char| !c.is_ascii_digit()).unwrap_or(tail.len())
    };
    let mut end = digits(0);
    if text[end..].starts_with('.') && !text[end + 1..].starts_with(|c: char| c.is_alphabetic()) {
        end = digits(end + 1);
    }
    if text[end..].starts_with(['e', 'E']) {
        let sign = usize::from(text[end + 1..].starts_with(['+', '-']));
        let after = digits(end + 1 + sign);
        if after > end + 1 + sign {
            end = after;
        }
    }
    end
}

/// Les couleurs restent dans l'espace sRVB : un mélange donne la teinte qu'on attend à l'écran.
fn parse_color(digits: &str) -> Option<Vec3> {
    let value = u32::from_str_radix(digits, 16).ok()?;
    let part = |shift: u32, mask: u32| (value >> shift & mask) as f32 / mask as f32;
    match digits.len() {
        3 => Some(Vec3::new(part(8, 15), part(4, 15), part(0, 15))),
        6 => Some(Vec3::new(part(16, 255), part(8, 255), part(0, 255))),
        _ => None,
    }
}
