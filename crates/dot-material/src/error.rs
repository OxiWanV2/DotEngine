pub type Result<T, E = RuleError> = std::result::Result<T, E>;

/// Erreur dans le texte d'une règle, avec sa position.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("ligne {line}, colonne {column} : {message}")]
pub struct RuleError {
    pub line: u32,
    pub column: u32,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("matière « {material} », {error}")]
pub struct MaterialError {
    pub material: String,
    #[source]
    pub error: RuleError,
}

/// Position dans le texte.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    pub line: u32,
    pub column: u32,
}

impl Place {
    pub fn error(self, message: impl Into<String>) -> RuleError {
        RuleError { line: self.line, column: self.column, message: message.into() }
    }
}
