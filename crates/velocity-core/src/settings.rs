use crate::omnibox::SearchEngine;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    Dark,
    Light,
    /// Follows Windows, as the reference's Auto does.
    #[default]
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StartupBehavior {
    /// Reopen the last session's workspaces and tabs (lazily).
    #[default]
    RestoreSession,
    NewTabPage,
}

/// User preferences. Unknown or missing fields fall back to defaults so older
/// and newer files both load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeMode,
    pub startup: StartupBehavior,
    pub search_engine: SearchEngine,
    /// Sidebar width in logical pixels (the reference's default is 328).
    pub sidebar_width: f32,
    pub sidebar_collapsed: bool,
    /// Tab row height, 28–44 (reference: 40).
    pub tab_height: f32,
    /// Margin around the page card, 0–10 (reference: 10; 0 is edge to edge).
    pub page_margin: f32,
    pub reduce_motion: bool,
    pub block_trackers: bool,
    pub history_retention_days: u32,
    /// Discard background tabs idle for longer than this many minutes (0: never).
    pub discard_after_minutes: u32,
    pub download_dir: Option<String>,
    /// Which defaults this file was written under; see `migrated`. Missing
    /// (a file from before it existed) reads as 0, not as today's version.
    #[serde(default)]
    pub defaults_version: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            startup: StartupBehavior::RestoreSession,
            search_engine: SearchEngine::default(),
            sidebar_width: 328.0,
            sidebar_collapsed: false,
            tab_height: 40.0,
            page_margin: 10.0,
            reduce_motion: false,
            block_trackers: true,
            history_retention_days: 90,
            discard_after_minutes: 30,
            download_dir: None,
            defaults_version: Self::DEFAULTS_VERSION,
        }
    }
}

impl Settings {
    pub const SIDEBAR_MIN: f32 = 200.0;
    pub const SIDEBAR_MAX: f32 = 480.0;

    /// 1: the reference's defaults (Auto theme, 328 sidebar, 10 margin).
    pub const DEFAULTS_VERSION: u32 = 1;

    /// Bring a file written under Velocity 0.1's defaults onto the reference's,
    /// changing only values the person had left at the old default. Returns
    /// whether anything moved.
    pub fn migrated(mut self) -> (Self, bool) {
        if self.defaults_version >= Self::DEFAULTS_VERSION {
            return (self, false);
        }
        if self.theme == ThemeMode::Dark {
            self.theme = ThemeMode::System;
        }
        if self.sidebar_width == 280.0 {
            self.sidebar_width = 328.0;
        }
        if self.page_margin == 8.0 {
            self.page_margin = 10.0;
        }
        self.defaults_version = Self::DEFAULTS_VERSION;
        (self, true)
    }

    /// Clamp values that came from disk or a slider into their valid ranges.
    pub fn sanitized(mut self) -> Self {
        let clamp =
            |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.sidebar_width = clamp(
            self.sidebar_width,
            Self::SIDEBAR_MIN,
            Self::SIDEBAR_MAX,
            328.0,
        );
        self.tab_height = clamp(self.tab_height.round(), 28.0, 44.0, 40.0);
        self.page_margin = clamp(self.page_margin.round(), 0.0, 10.0, 10.0);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_defaults_move_to_the_references() {
        let old: Settings =
            serde_json::from_str(r#"{"theme":"dark","sidebar_width":280.0,"page_margin":4.0}"#)
                .expect("parses");
        assert_eq!(old.defaults_version, 0);
        let (s, changed) = old.migrated();
        assert!(changed);
        assert_eq!(s.theme, ThemeMode::System);
        assert_eq!(s.sidebar_width, 328.0);
        assert_eq!(s.page_margin, 4.0, "a chosen margin is kept");
        assert!(!s.migrated().1);
        assert!(!Settings::default().migrated().1);
    }

    #[test]
    fn missing_fields_use_defaults() {
        let s: Settings = serde_json::from_str(r#"{"theme":"light"}"#).expect("parse");
        assert_eq!(s.theme, ThemeMode::Light);
        assert_eq!(s.tab_height, 40.0);
    }

    #[test]
    fn sanitize_clamps_out_of_range_values() {
        let s = Settings {
            sidebar_width: 5000.0,
            tab_height: f32::NAN,
            page_margin: -3.0,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(s.sidebar_width, Settings::SIDEBAR_MAX);
        assert_eq!(s.tab_height, 40.0);
        assert_eq!(s.page_margin, 0.0);
    }
}
