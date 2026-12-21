//! The resource lifecycle of a tab's page.

/// How much of a page is alive. Only `Active` pages paint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TabLifecycle {
    /// Visible, painting, receiving input.
    Active,
    /// Loaded but hidden: the engine stops painting it.
    Background,
    /// Hidden and eligible activity paused. Servo 0.7 exposes no freeze API, so
    /// this state is not entered yet (see docs/servo-status.md).
    Frozen,
    /// No engine page exists; only the record (URL, title) is kept. Restored
    /// tabs start here and load when first shown.
    #[default]
    Discarded,
}

/// Activity that must keep a background page alive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Protection {
    pub playing_media: bool,
    pub downloading: bool,
    pub has_unsaved_form: bool,
    pub pinned_by_user: bool,
}

impl Protection {
    pub fn any(&self) -> bool {
        self.playing_media || self.downloading || self.has_unsaved_form || self.pinned_by_user
    }
}

/// Whether a background tab may be discarded to reclaim memory.
pub fn may_discard(
    state: TabLifecycle,
    protection: Protection,
    idle_secs: u64,
    min_idle_secs: u64,
) -> bool {
    matches!(state, TabLifecycle::Background | TabLifecycle::Frozen)
        && !protection.any()
        && idle_secs >= min_idle_secs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_pages_are_never_discarded() {
        assert!(!may_discard(
            TabLifecycle::Active,
            Protection::default(),
            10_000,
            60
        ));
    }

    #[test]
    fn protected_background_pages_stay() {
        let p = Protection {
            playing_media: true,
            ..Default::default()
        };
        assert!(!may_discard(TabLifecycle::Background, p, 10_000, 60));
        let p = Protection {
            downloading: true,
            ..Default::default()
        };
        assert!(!may_discard(TabLifecycle::Background, p, 10_000, 60));
    }

    #[test]
    fn idle_unprotected_background_pages_go() {
        assert!(may_discard(
            TabLifecycle::Background,
            Protection::default(),
            600,
            300
        ));
        assert!(!may_discard(
            TabLifecycle::Background,
            Protection::default(),
            100,
            300
        ));
    }
}
