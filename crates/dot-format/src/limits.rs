/// Bornes appliquées à la lecture. À resserrer pour un contenu qu'on ne maîtrise pas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_dots: u32,
    pub max_groups: u32,
    pub max_shapes: u32,
    pub max_clips: u32,
    pub max_keys: u32,
    pub max_nodes: u32,
    pub max_meta: u32,
    pub max_text: u32,
    pub max_skipped: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_dots: 200_000_000,
            max_groups: 4096,
            max_shapes: 224,
            max_clips: 1024,
            max_keys: 4_000_000,
            max_nodes: 1_000_000,
            max_meta: 256,
            max_text: 64 * 1024,
            max_skipped: 64 * 1024 * 1024,
        }
    }
}

impl Limits {
    pub(crate) const FORMAT: Limits = Limits {
        max_dots: u32::MAX,
        max_groups: u16::MAX as u32,
        max_shapes: 224,
        max_clips: u16::MAX as u32,
        max_keys: u32::MAX,
        max_nodes: u32::MAX - 1,
        max_meta: u16::MAX as u32,
        max_text: 16 * 1024 * 1024,
        max_skipped: 0,
    };

    /// Limites prudentes pour un fichier reçu d'un inconnu (mod, contenu partagé).
    pub fn untrusted() -> Self {
        Self {
            max_dots: 4_000_000,
            max_groups: 256,
            max_shapes: 32,
            max_clips: 64,
            max_keys: 100_000,
            max_nodes: 20_000,
            max_meta: 32,
            max_text: 8 * 1024,
            max_skipped: 1024 * 1024,
        }
    }
}
