//! Velocity's shared models.
//!
//! Everything here decides something without a window, a page or a database
//! (the reference project's "decisions go in Core" rule): ids, workspace and tab
//! records, settings, and how address-bar input becomes a URL.

pub mod ids;
pub mod lifecycle;
pub mod omnibox;
pub mod palette;
pub mod settings;
pub mod tab;
pub mod theme;
pub mod workspace;

pub use ids::{ProfileId, TabId, WorkspaceId};
pub use lifecycle::TabLifecycle;
pub use omnibox::{OmniboxInput, SearchEngine, resolve_input};
pub use settings::{Settings, StartupBehavior, ThemeMode};
pub use tab::{Tab, TabKind};
pub use theme::AccentColor;
pub use workspace::WorkspaceMeta;
