use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::error::{ImportError, Result, check_limit, invalid};

/// Taille maximale d'un fichier lu.
const MAX_FILE: u64 = 2 << 30;

pub(crate) fn read(path: &Path) -> Result<Vec<u8>> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(invalid(format!("« {} » n'est pas un fichier", path.display())));
    }
    check_limit("taille du fichier", metadata.len(), MAX_FILE)?;
    Ok(fs::read(path)?)
}

/// Dossier du fichier importé. Un modèle peut citer des fichiers voisins, jamais sortir de là.
#[derive(Debug, Default)]
pub(crate) struct Folder {
    /// Rien pour un fichier déjà en mémoire, qui n'a pas de voisins.
    root: Option<PathBuf>,
}

impl Folder {
    pub fn of(file: &Path) -> Result<Self> {
        Ok(Self { root: file.canonicalize()?.parent().map(Path::to_path_buf) })
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let outside = || ImportError::Outside(name.to_owned());
        let root = self.root.as_ref().ok_or_else(outside)?;
        let relative = PathBuf::from(name.replace('\\', "/"));
        if !relative.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
            return Err(outside());
        }
        // Un lien symbolique pourrait encore mener ailleurs.
        let path = root.join(relative).canonicalize()?;
        if !path.starts_with(root) {
            return Err(outside());
        }
        read(&path)
    }

    /// Lit une adresse de glTF : des données incluses ou le nom d'un fichier voisin.
    pub fn read_uri(&self, uri: &str) -> Result<Vec<u8>> {
        match uri.strip_prefix("data:") {
            Some(data) => {
                let (kind, data) = data.split_once(',').ok_or_else(|| invalid("adresse vide"))?;
                if !kind.ends_with(";base64") {
                    return Err(invalid("seules les données en base64 sont acceptées"));
                }
                base64(data).ok_or_else(|| invalid("données base64 illisibles"))
            }
            None => self.read(&percent_decoded(uri)),
        }
    }
}

fn percent_decoded(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let digit = |index: usize| tail.get(index).and_then(|c| char::from(*c).to_digit(16));
        match (first, digit(0), digit(1)) {
            (b'%', Some(high), Some(low)) => {
                bytes.push((high * 16 + low) as u8);
                rest = &tail[2..];
            }
            _ => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut buffer, mut bits) = (0u32, 0);
    for symbol in text.trim_end_matches('=').bytes() {
        let value = match symbol {
            b'A'..=b'Z' => symbol - b'A',
            b'a'..=b'z' => symbol - b'a' + 26,
            b'0'..=b'9' => symbol - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        buffer = buffer << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
        }
    }
    Some(bytes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn le_base64_se_decode() {
        assert_eq!(base64("RG90RW5naW5l").unwrap(), b"DotEngine");
        assert_eq!(base64("RG90RQ==").unwrap(), b"DotE");
        assert_eq!(base64("").unwrap(), b"");
        assert!(base64("RG 90").is_none());
    }

    #[test]
    fn les_adresses_se_decodent() {
        assert_eq!(percent_decoded("mon%20arbre%C3%A9.png"), "mon arbreé.png");
        assert_eq!(percent_decoded("100%"), "100%");
        assert_eq!(percent_decoded("%zz%4"), "%zz%4");
    }

    #[test]
    fn aucun_chemin_ne_sort_du_dossier() {
        let base = std::env::temp_dir().join(format!("dotengine-import-{}", std::process::id()));
        let inside = base.join("modele");
        fs::create_dir_all(inside.join("textures")).unwrap();
        fs::write(base.join("secret.txt"), "secret").unwrap();
        fs::write(inside.join("textures/bois.png"), "bois").unwrap();
        fs::write(inside.join("modele.obj"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(base.join("secret.txt"), inside.join("lien.txt")).unwrap();

        let folder = Folder::of(&inside.join("modele.obj")).unwrap();
        assert_eq!(folder.read("textures/bois.png").unwrap(), b"bois");
        assert_eq!(folder.read(".\\textures\\bois.png").unwrap(), b"bois");
        let secret = base.join("secret.txt").display().to_string();
        let mut attempts = vec!["../secret.txt", "textures/../../secret.txt", &secret];
        if cfg!(unix) {
            attempts.push("lien.txt");
        }
        for name in attempts {
            assert!(matches!(folder.read(name), Err(ImportError::Outside(_))), "{name}");
        }
        assert!(matches!(folder.read_uri("%2e%2e/secret.txt"), Err(ImportError::Outside(_))));
        assert!(matches!(folder.read("textures"), Err(ImportError::Invalid(_))));
        fs::remove_dir_all(base).unwrap();
    }
}
