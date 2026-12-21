use crate::ids::TabId;
use crate::lifecycle::TabLifecycle;
use serde::{Deserialize, Serialize};
use url::Url;

/// Where a tab lives in its workspace's sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TabKind {
    /// An ordinary tab in the "Today" list below the divider.
    #[default]
    Regular,
    /// A pinned tab above the divider: it remembers the URL it was pinned at.
    Pinned,
    /// A favorite tile at the top of the sidebar, shared by the profile.
    Favorite,
}

/// A browser tab's persistent record. Live page state (the engine's webview) is
/// held elsewhere and keyed by `id`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub id: TabId,
    pub kind: TabKind,
    /// The page currently shown, `None` for the New Tab page.
    pub url: Option<Url>,
    /// For pinned tabs and favorites: where the tab goes back to.
    pub home_url: Option<Url>,
    pub title: String,
    /// Optional group (folder) the tab is in.
    pub group: Option<String>,
    #[serde(default)]
    pub muted: bool,
    #[serde(skip)]
    pub lifecycle: TabLifecycle,
    #[serde(skip)]
    pub loading: bool,
    #[serde(skip)]
    pub audible: bool,
    #[serde(skip)]
    pub can_go_back: bool,
    #[serde(skip)]
    pub can_go_forward: bool,
}

impl Tab {
    pub fn new(url: Option<Url>) -> Self {
        let title = url
            .as_ref()
            .map(display_title_for)
            .unwrap_or_else(|| "New Tab".into());
        Self {
            id: TabId::new(),
            kind: TabKind::Regular,
            url,
            home_url: None,
            title,
            group: None,
            muted: false,
            lifecycle: TabLifecycle::Discarded,
            loading: false,
            audible: false,
            can_go_back: false,
            can_go_forward: false,
        }
    }

    pub fn is_new_tab_page(&self) -> bool {
        self.url.is_none()
    }

    /// A copy with a fresh id, unpinned, not yet loaded.
    pub fn duplicate(&self) -> Self {
        let mut t = Tab::new(self.url.clone());
        t.title = self.title.clone();
        t.group = self.group.clone();
        t
    }

    /// The host shown in the toolbar's URL pill (`crabrowser.app` style).
    pub fn display_host(&self) -> String {
        self.url.as_ref().map(display_host_for).unwrap_or_default()
    }
}

/// A title for a page that has not reported one yet: its host, or the URL.
pub fn display_title_for(url: &Url) -> String {
    let host = display_host_for(url);
    if host.is_empty() {
        url.to_string()
    } else {
        host
    }
}

/// The host without a leading `www.`.
pub fn display_host_for(url: &Url) -> String {
    url.host_str()
        .map(|h| h.strip_prefix("www.").unwrap_or(h).to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_tab_without_url_is_new_tab_page() {
        let t = Tab::new(None);
        assert!(t.is_new_tab_page());
        assert_eq!(t.title, "New Tab");
    }

    #[test]
    fn title_falls_back_to_host_without_www() {
        let t = Tab::new(Url::parse("https://www.github.com/servo").ok());
        assert_eq!(t.title, "github.com");
        assert_eq!(t.display_host(), "github.com");
    }

    #[test]
    fn duplicate_gets_new_id_and_is_regular() {
        let mut t = Tab::new(Url::parse("https://servo.org").ok());
        t.kind = TabKind::Pinned;
        let d = t.duplicate();
        assert_ne!(d.id, t.id);
        assert_eq!(d.kind, TabKind::Regular);
        assert_eq!(d.url, t.url);
    }
}
