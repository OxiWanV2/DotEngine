use std::collections::VecDeque;
use std::error::Error;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::str::FromStr;

pub type Result<T, E = Failure> = std::result::Result<T, E>;

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// La commande est mal écrite.
    Usage(String),
    Failed(String),
}

impl<E: Error> From<E> for Failure {
    fn from(error: E) -> Self {
        Self::Failed(error.to_string())
    }
}

/// Précise le fichier concerné par une erreur.
pub trait About<T> {
    fn about(self, path: &Path) -> Result<T>;
}

impl<T, E: Error> About<T> for std::result::Result<T, E> {
    fn about(self, path: &Path) -> Result<T> {
        self.map_err(|error| Failure::Failed(format!("{} : {error}", path.display())))
    }
}

pub fn unknown(option: &str) -> Failure {
    let dashes = if option.chars().count() == 1 { "-" } else { "--" };
    Failure::Usage(format!("option inconnue : {dashes}{option}"))
}

#[derive(Debug, PartialEq)]
pub enum Argument {
    Value(PathBuf),
    /// Nom d'une option, sans ses tirets.
    Option(String),
}

/// Lecture de la ligne de commande : `--nom valeur`, `--nom=valeur` ou `-n valeur`.
pub struct Arguments {
    rest: VecDeque<OsString>,
    option: String,
    attached: Option<String>,
    only_values: bool,
}

impl Arguments {
    pub fn new(arguments: impl IntoIterator<Item = OsString>) -> Self {
        Self {
            rest: arguments.into_iter().collect(),
            option: String::new(),
            attached: None,
            only_values: false,
        }
    }

    pub fn ask_help(&self) -> bool {
        self.rest.iter().take_while(|text| *text != "--").any(|text| text == "--help")
    }

    pub fn next(&mut self) -> Result<Option<Argument>> {
        if self.attached.is_some() {
            let message = format!("l'option --{} ne prend pas de valeur", self.option);
            return Err(Failure::Usage(message));
        }
        let Some(argument) = self.rest.pop_front() else {
            return Ok(None);
        };
        if self.only_values || argument == "-" || !argument.as_encoded_bytes().starts_with(b"-") {
            return Ok(Some(Argument::Value(argument.into())));
        }
        if argument == "--" {
            self.only_values = true;
            return self.next();
        }
        let text = argument.to_string_lossy();
        self.option = match text.strip_prefix("--") {
            Some(long) => match long.split_once('=') {
                Some((name, value)) => {
                    self.attached = Some(value.to_owned());
                    name.to_owned()
                }
                None => long.to_owned(),
            },
            None => text[1..].to_owned(),
        };
        Ok(Some(Argument::Option(self.option.clone())))
    }

    /// Valeur de l'option qui vient d'être lue.
    pub fn path(&mut self) -> Result<PathBuf> {
        if let Some(value) = self.attached.take() {
            return Ok(value.into());
        }
        let missing = || Failure::Usage(format!("il manque une valeur à {}", self.option));
        self.rest.pop_front().map(PathBuf::from).ok_or_else(missing)
    }

    pub fn text(&mut self) -> Result<String> {
        Ok(self.path()?.to_string_lossy().into_owned())
    }

    pub fn number<T: FromStr>(&mut self) -> Result<T> {
        let text = self.text()?;
        self.parse(&text)
    }

    /// Nombre fini et strictement positif.
    pub fn positive(&mut self) -> Result<f32> {
        let value: f32 = self.number()?;
        if value.is_finite() && value > 0.0 {
            return Ok(value);
        }
        Err(Failure::Usage(format!("{} doit être supérieur à zéro", self.option)))
    }

    /// Deux nombres séparés, comme `1280x720`.
    pub fn pair<T: FromStr>(&mut self, separator: char) -> Result<(T, T)> {
        let text = self.text()?;
        let Some((first, second)) = text.split_once(separator) else {
            return Err(self.wrong(&text));
        };
        Ok((self.parse(first)?, self.parse(second)?))
    }

    fn parse<T: FromStr>(&self, text: &str) -> Result<T> {
        text.trim().parse().map_err(|_| self.wrong(text))
    }

    pub fn wrong(&self, value: &str) -> Failure {
        Failure::Usage(format!("« {value} » ne convient pas à l'option {}", self.option))
    }

    /// Le seul fichier attendu par la commande.
    pub fn set_once(&self, slot: &mut Option<PathBuf>, path: PathBuf) -> Result<()> {
        if slot.is_some() {
            return Err(Failure::Usage(format!("fichier en trop : {}", path.display())));
        }
        *slot = Some(path);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn arguments(text: &str) -> Arguments {
        Arguments::new(text.split_whitespace().map(OsString::from))
    }

    #[test]
    fn les_options_se_lisent_dans_les_deux_ecritures() {
        let mut arguments = arguments("a.obj --dots=12 -o b.dotm --up -y --size 640x480 -- --c");
        assert_eq!(arguments.next().unwrap(), Some(Argument::Value("a.obj".into())));
        assert_eq!(arguments.next().unwrap(), Some(Argument::Option("dots".into())));
        assert_eq!(arguments.number::<u32>().unwrap(), 12);
        assert_eq!(arguments.next().unwrap(), Some(Argument::Option("o".into())));
        assert_eq!(arguments.path().unwrap(), PathBuf::from("b.dotm"));
        assert_eq!(arguments.next().unwrap(), Some(Argument::Option("up".into())));
        assert_eq!(arguments.text().unwrap(), "-y");
        assert_eq!(arguments.next().unwrap(), Some(Argument::Option("size".into())));
        assert_eq!(arguments.pair::<u32>('x').unwrap(), (640, 480));
        assert_eq!(arguments.next().unwrap(), Some(Argument::Value("--c".into())));
        assert_eq!(arguments.next().unwrap(), None);
    }

    #[test]
    fn les_erreurs_de_saisie_sont_signalees() {
        let mut missing = arguments("--dots");
        missing.next().unwrap();
        assert!(matches!(missing.number::<u32>(), Err(Failure::Usage(_))));
        let mut wrong = arguments("--spacing abc --spacing=-1 --spacing nan --ground=oui");
        for _ in 0..3 {
            wrong.next().unwrap();
            assert!(matches!(wrong.positive(), Err(Failure::Usage(_))));
        }
        wrong.next().unwrap();
        assert!(matches!(wrong.next(), Err(Failure::Usage(_))), "--ground ne prend pas de valeur");
    }
}
