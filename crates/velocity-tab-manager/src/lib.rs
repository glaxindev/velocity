//! An ordered collection of tabs with an active tab and a stack of recently
//! closed ones, following the reference browser's sidebar rules:
//!
//! * Pinned tabs sit above the divider, regular ("Today") tabs below it.
//! * New tabs open at the top of the regular list.
//! * Closing the active tab activates the tab below it, or else the one above.
//! * Closing a pinned tab only unloads it unless `force` is set.

use std::collections::VecDeque;
use velocity_core::{Tab, TabId, TabKind};

/// How many closed tabs are kept for Ctrl+Shift+T.
pub const RECENTLY_CLOSED_LIMIT: usize = 25;

#[derive(Clone, Debug, PartialEq)]
pub struct ClosedTab {
    pub tab: Tab,
    /// Index in the combined list it was closed from.
    pub index: usize,
}

#[derive(Clone, Debug, Default)]
pub struct TabStrip {
    tabs: Vec<Tab>,
    active: Option<TabId>,
    closed: VecDeque<ClosedTab>,
}

/// What `close` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseOutcome {
    Removed,
    /// A pinned tab was reset to its home URL instead of removed.
    Unloaded,
    NotFound,
}

impl TabStrip {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_tabs(tabs: Vec<Tab>, active: Option<TabId>) -> Self {
        let mut s = Self {
            tabs,
            active: None,
            closed: VecDeque::new(),
        };
        s.normalize_order();
        s.active = active
            .filter(|id| s.contains(*id))
            .or_else(|| s.tabs.first().map(|t| t.id));
        s
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn pinned(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter().filter(|t| t.kind == TabKind::Pinned)
    }

    pub fn regular(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter().filter(|t| t.kind == TabKind::Regular)
    }

    pub fn active_id(&self) -> Option<TabId> {
        self.active
    }

    pub fn active(&self) -> Option<&Tab> {
        self.active.and_then(|id| self.get(id))
    }

    pub fn contains(&self, id: TabId) -> bool {
        self.index_of(id).is_some()
    }

    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn index_of(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub fn recently_closed(&self) -> impl Iterator<Item = &ClosedTab> {
        self.closed.iter()
    }

    fn first_regular_index(&self) -> usize {
        self.tabs
            .iter()
            .position(|t| t.kind == TabKind::Regular)
            .unwrap_or(self.tabs.len())
    }

    /// Pinned tabs first, keeping relative order within each section.
    fn normalize_order(&mut self) {
        self.tabs.sort_by_key(|t| match t.kind {
            TabKind::Favorite => 0,
            TabKind::Pinned => 1,
            TabKind::Regular => 2,
        });
    }

    /// Open a tab at the top of the regular list and make it active.
    pub fn open(&mut self, tab: Tab) -> TabId {
        let id = tab.id;
        let at = self.first_regular_index();
        self.tabs.insert(at, tab);
        self.active = Some(id);
        id
    }

    /// Open a tab directly below `after` (links opened from a page), not activating it.
    pub fn open_after(&mut self, after: TabId, mut tab: Tab, activate: bool) -> TabId {
        tab.kind = TabKind::Regular;
        let id = tab.id;
        let at = match self.index_of(after) {
            Some(i) if self.tabs[i].kind == TabKind::Regular => i + 1,
            _ => self.first_regular_index(),
        };
        self.tabs.insert(at, tab);
        if activate || self.active.is_none() {
            self.active = Some(id);
        }
        id
    }

    pub fn activate(&mut self, id: TabId) -> bool {
        if self.contains(id) {
            self.active = Some(id);
            true
        } else {
            false
        }
    }

    /// Close a tab. Pinned tabs are reset to their home URL unless `force`.
    pub fn close(&mut self, id: TabId, force: bool) -> CloseOutcome {
        let Some(index) = self.index_of(id) else {
            return CloseOutcome::NotFound;
        };
        if self.tabs[index].kind == TabKind::Pinned && !force {
            let tab = &mut self.tabs[index];
            if let Some(home) = tab.home_url.clone() {
                tab.url = Some(home);
            }
            tab.lifecycle = velocity_core::TabLifecycle::Discarded;
            return CloseOutcome::Unloaded;
        }
        let tab = self.tabs.remove(index);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|i| self.tabs.get(i)))
                .map(|t| t.id);
        }
        self.closed.push_front(ClosedTab { tab, index });
        self.closed.truncate(RECENTLY_CLOSED_LIMIT);
        CloseOutcome::Removed
    }

    /// Reopen the most recently closed tab where it was, and activate it.
    pub fn restore_closed(&mut self) -> Option<TabId> {
        let ClosedTab { mut tab, index } = self.closed.pop_front()?;
        tab.lifecycle = velocity_core::TabLifecycle::Discarded;
        let id = tab.id;
        let at = index.min(self.tabs.len());
        self.tabs.insert(at, tab);
        self.normalize_order();
        self.active = Some(id);
        Some(id)
    }

    pub fn duplicate(&mut self, id: TabId) -> Option<TabId> {
        let copy = self.get(id)?.duplicate();
        Some(self.open_after(id, copy, true))
    }

    /// Pin or unpin. Pinning remembers the current URL as the tab's home.
    pub fn set_pinned(&mut self, id: TabId, pinned: bool) -> bool {
        self.set_kind(
            id,
            if pinned {
                TabKind::Pinned
            } else {
                TabKind::Regular
            },
        )
    }

    /// Move a tab between favorites, pinned and regular. Favorites and pins
    /// remember the current URL as their home; the tab lands at the end of its
    /// new section (the top, for regular tabs).
    pub fn set_kind(&mut self, id: TabId, kind: TabKind) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let mut tab = self.tabs.remove(i);
        tab.kind = kind;
        tab.home_url = if kind == TabKind::Regular {
            None
        } else {
            tab.url.clone()
        };
        let at = match kind {
            TabKind::Favorite => self
                .tabs
                .iter()
                .filter(|t| t.kind == TabKind::Favorite)
                .count(),
            TabKind::Pinned | TabKind::Regular => self.first_regular_index(),
        };
        self.tabs.insert(at, tab);
        true
    }

    pub fn favorites(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter().filter(|t| t.kind == TabKind::Favorite)
    }

    /// Take a tab out of this strip (to move it to another workspace).
    pub fn take(&mut self, id: TabId) -> Option<Tab> {
        let i = self.index_of(id)?;
        let tab = self.tabs.remove(i);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(i)
                .or_else(|| i.checked_sub(1).and_then(|j| self.tabs.get(j)))
                .map(|t| t.id);
        }
        Some(tab)
    }

    /// Move a tab to `to` (index in the combined list), staying within its section.
    pub fn move_to(&mut self, id: TabId, to: usize) -> bool {
        let Some(from) = self.index_of(id) else {
            return false;
        };
        let kind = self.tabs[from].kind;
        let tab = self.tabs.remove(from);
        let (lo, hi) = self.section_bounds(kind);
        let at = to.clamp(lo, hi);
        self.tabs.insert(at, tab);
        true
    }

    /// Insertion range `[lo, hi]` for a tab of `kind` (with that tab removed).
    fn section_bounds(&self, kind: TabKind) -> (usize, usize) {
        let start = self.tabs.iter().position(|t| t.kind == kind);
        let count = self.tabs.iter().filter(|t| t.kind == kind).count();
        match start {
            Some(s) => (s, s + count),
            None => {
                let at = match kind {
                    TabKind::Favorite => 0,
                    TabKind::Pinned => self
                        .tabs
                        .iter()
                        .filter(|t| t.kind == TabKind::Favorite)
                        .count(),
                    TabKind::Regular => self.tabs.len(),
                };
                (at, at)
            }
        }
    }

    /// The tab `step` positions away from the active one, wrapping (Ctrl+Tab).
    pub fn cycle(&mut self, step: isize) -> Option<TabId> {
        if self.tabs.is_empty() {
            return None;
        }
        let n = self.tabs.len() as isize;
        let cur = self.active.and_then(|id| self.index_of(id)).unwrap_or(0) as isize;
        let next = (cur + step).rem_euclid(n) as usize;
        let id = self.tabs[next].id;
        self.active = Some(id);
        Some(id)
    }

    /// Remove all regular tabs (Arc's "Clear Today"), keeping them restorable.
    pub fn clear_regular(&mut self) -> Vec<TabId> {
        let ids: Vec<TabId> = self.regular().map(|t| t.id).collect();
        for id in &ids {
            self.close(*id, true);
        }
        ids
    }

    /// Tabs whose title or URL contains `query` (case-insensitive).
    pub fn search<'a>(&'a self, query: &'a str) -> impl Iterator<Item = &'a Tab> + 'a {
        let q = query.to_lowercase();
        self.tabs.iter().filter(move |t| {
            t.title.to_lowercase().contains(&q)
                || t.url
                    .as_ref()
                    .is_some_and(|u| u.as_str().to_lowercase().contains(&q))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use url::Url;

    fn tab(u: &str) -> Tab {
        Tab::new(Url::parse(u).ok())
    }

    fn titles(s: &TabStrip) -> Vec<String> {
        s.tabs().iter().map(|t| t.display_host()).collect()
    }

    #[test]
    fn new_tabs_open_at_top_of_regular_list_and_activate() {
        let mut s = TabStrip::new();
        let a = s.open(tab("https://a.com"));
        s.set_pinned(a, true);
        let b = s.open(tab("https://b.com"));
        let c = s.open(tab("https://c.com"));
        assert_eq!(titles(&s), ["a.com", "c.com", "b.com"]);
        assert_eq!(s.active_id(), Some(c));
        let _ = b;
    }

    #[test]
    fn closing_active_tab_activates_the_one_below_then_above() {
        let mut s = TabStrip::new();
        let a = s.open(tab("https://a.com"));
        let b = s.open(tab("https://b.com"));
        let c = s.open(tab("https://c.com")); // order: c b a
        s.activate(b);
        assert_eq!(s.close(b, false), CloseOutcome::Removed);
        assert_eq!(s.active_id(), Some(a));
        s.close(a, false);
        assert_eq!(s.active_id(), Some(c));
        s.close(c, false);
        assert_eq!(s.active_id(), None);
    }

    #[test]
    fn closing_pinned_tab_resets_it_unless_forced() {
        let mut s = TabStrip::new();
        let a = s.open(tab("https://a.com/home"));
        s.set_pinned(a, true);
        s.get_mut(a).unwrap().url = Url::parse("https://a.com/elsewhere").ok();
        assert_eq!(s.close(a, false), CloseOutcome::Unloaded);
        assert_eq!(s.get(a).unwrap().url.as_ref().unwrap().path(), "/home");
        assert_eq!(s.close(a, true), CloseOutcome::Removed);
        assert!(s.is_empty());
    }

    #[test]
    fn restore_closed_reopens_in_place() {
        let mut s = TabStrip::new();
        s.open(tab("https://a.com"));
        let b = s.open(tab("https://b.com"));
        s.open(tab("https://c.com")); // c b a
        s.close(b, false);
        assert_eq!(titles(&s), ["c.com", "a.com"]);
        assert_eq!(s.restore_closed(), Some(b));
        assert_eq!(titles(&s), ["c.com", "b.com", "a.com"]);
        assert_eq!(s.active_id(), Some(b));
        assert_eq!(s.restore_closed(), None);
    }

    #[test]
    fn recently_closed_is_bounded() {
        let mut s = TabStrip::new();
        for i in 0..40 {
            let id = s.open(tab(&format!("https://t{i}.com")));
            s.close(id, false);
        }
        assert_eq!(s.recently_closed().count(), RECENTLY_CLOSED_LIMIT);
    }

    #[test]
    fn moves_stay_within_section() {
        let mut s = TabStrip::new();
        let p = s.open(tab("https://p.com"));
        s.set_pinned(p, true);
        let a = s.open(tab("https://a.com"));
        s.open(tab("https://b.com")); // p | b a
        s.move_to(a, 0);
        assert_eq!(titles(&s), ["p.com", "a.com", "b.com"]);
        s.move_to(p, 99);
        assert_eq!(titles(&s), ["p.com", "a.com", "b.com"]);
    }

    #[test]
    fn cycle_wraps_both_ways() {
        let mut s = TabStrip::new();
        let a = s.open(tab("https://a.com"));
        let b = s.open(tab("https://b.com")); // b a, active b
        assert_eq!(s.cycle(1), Some(a));
        assert_eq!(s.cycle(1), Some(b));
        assert_eq!(s.cycle(-1), Some(a));
    }

    #[test]
    fn duplicate_opens_below_and_activates() {
        let mut s = TabStrip::new();
        s.open(tab("https://a.com"));
        let b = s.open(tab("https://b.com")); // b a
        let d = s.duplicate(b).unwrap();
        assert_eq!(s.index_of(d), Some(1));
        assert_eq!(s.active_id(), Some(d));
    }

    #[test]
    fn clear_regular_keeps_pins() {
        let mut s = TabStrip::new();
        let p = s.open(tab("https://p.com"));
        s.set_pinned(p, true);
        s.open(tab("https://a.com"));
        s.open(tab("https://b.com"));
        assert_eq!(s.clear_regular().len(), 2);
        assert_eq!(titles(&s), ["p.com"]);
    }

    #[test]
    fn favorites_sit_above_pins_and_take_moves_out() {
        let mut s = TabStrip::new();
        let p = s.open(tab("https://p.com"));
        s.set_pinned(p, true);
        let f = s.open(tab("https://f.com"));
        s.set_kind(f, TabKind::Favorite);
        s.open(tab("https://r.com"));
        assert_eq!(titles(&s), ["f.com", "p.com", "r.com"]);
        assert_eq!(s.favorites().count(), 1);
        let taken = s.take(f).unwrap();
        assert_eq!(taken.home_url.as_ref().unwrap().host_str(), Some("f.com"));
        assert_eq!(titles(&s), ["p.com", "r.com"]);
    }

    #[test]
    fn search_matches_title_and_url() {
        let mut s = TabStrip::new();
        s.open(tab("https://github.com/servo"));
        s.open(tab("https://en.wikipedia.org"));
        assert_eq!(s.search("SERVO").count(), 1);
        assert_eq!(s.search("wiki").count(), 1);
    }
}
