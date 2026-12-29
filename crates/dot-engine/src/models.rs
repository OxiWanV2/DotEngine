use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use dot_format::{Bounds, Clip, Grid, Group, Limits, Model, ModelFile};
use dot_render::ModelId;

use crate::error::{EngineError, Result};
use crate::solid::Solid;

/// Ce que le moteur garde d'un modèle une fois ses points envoyés au GPU.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelInfo {
    pub groups: Vec<Group>,
    pub clips: Vec<Clip>,
    pub grid: Option<Grid>,
    pub bounds: Option<Bounds>,
    pub dots: usize,
}

impl ModelInfo {
    pub(crate) fn new(model: &Model) -> Self {
        Self {
            groups: model.groups.clone(),
            clips: model.clips.clone(),
            grid: model.grid,
            bounds: model.bounds(),
            dots: model.dots.len(),
        }
    }

    pub fn group(&self, name: &str) -> Option<u16> {
        self.groups.iter().position(|group| group.name == name).map(|index| index as u16)
    }

    pub fn clip(&self, name: &str) -> Option<&Clip> {
        self.clips.iter().find(|clip| clip.name == name)
    }
}

/// Modèles chargés.
#[derive(Debug, Default)]
pub struct Models {
    folder: PathBuf,
    loaded: HashMap<ModelId, Arc<ModelInfo>>,
    files: HashMap<PathBuf, ModelId>,
    solids: HashMap<ModelId, Solid>,
}

impl Models {
    pub(crate) fn new(folder: PathBuf) -> Self {
        Self { folder, ..Self::default() }
    }

    pub fn get(&self, id: ModelId) -> Option<&Arc<ModelInfo>> {
        self.loaded.get(&id)
    }

    pub(crate) fn known(&self, file: &Path) -> Option<ModelId> {
        self.files.get(file).copied()
    }

    pub(crate) fn insert(&mut self, id: ModelId, model: &Model, file: Option<&Path>) {
        self.loaded.insert(id, Arc::new(ModelInfo::new(model)));
        if let Some(file) = file {
            self.files.insert(file.into(), id);
        }
    }

    pub(crate) fn solid(&self, id: ModelId) -> Option<&Solid> {
        self.solids.get(&id)
    }

    pub(crate) fn keep_solid(&mut self, id: ModelId, solid: Solid) {
        self.solids.insert(id, solid);
    }

    pub(crate) fn remove(&mut self, id: ModelId) {
        self.loaded.remove(&id);
        self.solids.remove(&id);
        self.files.retain(|_, known| *known != id);
    }

    pub(crate) fn read(&self, file: &Path) -> Result<Model> {
        let path = self.resolve(file)?;
        ModelFile::open(&path, &Limits::default())
            .and_then(ModelFile::read_all)
            .map_err(|source| EngineError::Model { path, source })
    }

    /// Un nom de ressource peut venir d'un niveau ou d'un mod : il ne doit jamais désigner un
    /// fichier situé ailleurs.
    pub(crate) fn resolve(&self, file: &Path) -> Result<PathBuf> {
        let is_inside = file.components().all(|part| matches!(part, Component::Normal(_)));
        if !is_inside || file.as_os_str().is_empty() {
            return Err(EngineError::Path(file.into()));
        }
        let path = self.folder.join(file);
        let escapes = match (self.folder.canonicalize(), path.canonicalize()) {
            (Ok(folder), Ok(path)) => !path.starts_with(folder),
            _ => false,
        };
        if escapes { Err(EngineError::Path(file.into())) } else { Ok(path) }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::path::Path;

    use super::Models;
    use crate::error::EngineError;

    #[test]
    fn un_nom_de_ressource_ne_sort_pas_de_son_dossier() {
        let models = Models::new("ressources".into());
        for path in ["../secret.dotm", "/etc/passwd", "a/../../b.dotm", "", "."] {
            let refused = models.resolve(Path::new(path));
            assert!(matches!(refused, Err(EngineError::Path(_))), "{path}");
        }
        assert!(models.resolve(Path::new("arbres/chene.dotm")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn un_lien_qui_sort_du_dossier_est_refuse() {
        let root = std::env::temp_dir().join(format!("dotengine-liens-{}", std::process::id()));
        let folder = root.join("ressources");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(root.join("secret.dotm"), b"x").unwrap();
        std::os::unix::fs::symlink(root.join("secret.dotm"), folder.join("lien.dotm")).unwrap();
        let refused = Models::new(folder).resolve(Path::new("lien.dotm"));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(matches!(refused, Err(EngineError::Path(_))));
    }
}
