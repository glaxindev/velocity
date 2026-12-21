use crate::ids::WorkspaceId;
use crate::theme::AccentColor;
use serde::{Deserialize, Serialize};

/// A workspace's identity and look. Its tabs live in `velocity-workspaces`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceMeta {
    pub id: WorkspaceId,
    pub name: String,
    /// An emoji or a single glyph shown in the space dock.
    pub icon: Option<String>,
    pub accent: AccentColor,
}

impl WorkspaceMeta {
    pub fn new(name: impl Into<String>, icon: Option<&str>, accent: AccentColor) -> Self {
        Self {
            id: WorkspaceId::new(),
            name: name.into(),
            icon: icon.map(str::to_string),
            accent,
        }
    }

    /// The workspaces a fresh profile starts with.
    pub fn defaults() -> Vec<Self> {
        let c = |h: &str| AccentColor::parse(h).unwrap_or_default();
        vec![
            // The reference's first space, "Sky" on Light and "Graphite" on Dark.
            Self::new("Personal", Some("✦"), AccentColor::sky()),
            Self::new("Development", Some("⌘"), c("#6CBAD9")),
            Self::new("Research", Some("◎"), c("#F8D558")),
            Self::new("Work", Some("▲"), c("#34E895")),
        ]
    }
}
