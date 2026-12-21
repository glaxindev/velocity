//! The browser controller: owns the workspaces, the store and the engine, and
//! keeps the interface's `AppState` in step with them.
//!
//! Everything runs on the UI thread. Interface callbacks and engine events go
//! through [`call`], which defers the work by one event-loop turn if the
//! controller is already busy, so nothing re-enters it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use slint::{
    ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, VecModel,
};
use url::Url;

use velocity_core::tab::{display_host_for, display_title_for};
use velocity_core::{
    AccentColor, OmniboxInput, SearchEngine, Settings, StartupBehavior, Tab, TabId, TabKind,
    TabLifecycle, ThemeMode, WorkspaceId, WorkspaceMeta, resolve_input,
};
use velocity_engine_api::{EngineEvent, LoadState};
use velocity_storage::{
    HistoryQuery, SessionSnapshot, SessionTab, SessionWorkspace, Store, now_ms,
};
use velocity_tab_manager::{CloseOutcome, TabStrip};
use velocity_ui::{
    AppState, BookmarkRow, CommandItem, HistoryRow, InternalPage, MainWindow, Metrics, SidebarMode,
    SiteTile, SpaceData, TabData, Theme, WebviewLogic, WindowChrome,
};
use velocity_workspaces::WorkspaceSet;

use crate::engine::Engine;
use crate::timefmt;

pub type Shared = Rc<RefCell<Browser>>;

/// Run `f` on the controller now, or on the next event-loop turn if it is busy.
pub fn call(browser: &Shared, f: impl FnOnce(&mut Browser) + 'static) {
    match browser.try_borrow_mut() {
        Ok(mut b) => f(&mut b),
        Err(_) => {
            let weak = Rc::downgrade(browser);
            Timer::single_shot(Duration::ZERO, move || {
                if let Some(b) = weak.upgrade() {
                    call(&b, f);
                }
            });
        }
    }
}

/// What a command-bar row does when chosen.
#[derive(Clone, Debug)]
enum CommandTarget {
    Open(Url),
    Tab(WorkspaceId, TabId),
}

pub struct Browser {
    ui: slint::Weak<MainWindow>,
    store: Store,
    data_folder: PathBuf,
    spaces: WorkspaceSet,
    settings: Settings,
    pub engine: Engine,
    favicons: HashMap<TabId, Image>,
    last_active: HashMap<TabId, Instant>,
    commands: Vec<CommandTarget>,
    viewport: (u32, u32),
    scale: f32,
    session_dirty: bool,
    toast_timer: Timer,
    fullscreen_page: bool,
}

impl Browser {
    pub fn new(ui: &MainWindow, store: Store, data_folder: PathBuf) -> Self {
        let settings = store.load_settings().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "settings unreadable; using defaults");
            Settings::default()
        });
        let (settings, migrated) = settings.migrated();
        if migrated {
            tracing::info!("settings moved onto the reference's defaults");
            if let Err(e) = store.save_settings(&settings) {
                tracing::warn!(error = %e, "could not save migrated settings");
            }
        }
        let spaces = restore_workspaces(&store, &settings, migrated);
        let mut b = Self {
            ui: ui.as_weak(),
            store,
            data_folder,
            spaces,
            settings,
            engine: Engine::default(),
            favicons: HashMap::new(),
            last_active: HashMap::new(),
            commands: Vec::new(),
            viewport: (1, 1),
            scale: ui.window().scale_factor(),
            session_dirty: false,
            toast_timer: Timer::default(),
            fullscreen_page: false,
        };
        if let Err(e) = b.store.prune_history(b.settings.history_retention_days) {
            tracing::warn!(error = %e, "could not prune history");
        }
        b.push_static_info();
        b.apply_settings();
        b.refresh_all();
        b
    }

    fn ui(&self) -> Option<MainWindow> {
        self.ui.upgrade()
    }

    pub fn dark(&self) -> bool {
        match self.settings.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => velocity_platform_windows::system_prefers_dark(),
        }
    }

    pub fn viewport(&self) -> (u32, u32) {
        self.viewport
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    // ----- presentation ---------------------------------------------------

    fn push_static_info(&self) {
        let Some(ui) = self.ui() else { return };
        let s = ui.global::<AppState>();
        s.set_app_version(env!("CARGO_PKG_VERSION").into());
        s.set_engine_version(self.engine.version().into());
        s.set_data_folder(self.data_folder.display().to_string().into());
        let names: Vec<SharedString> = SearchEngine::builtin()
            .into_iter()
            .map(|e| e.name.into())
            .collect();
        s.set_search_engines(ModelRc::new(VecModel::from(names)));
    }

    /// Settings → interface, theme and engine.
    fn apply_settings(&mut self) {
        let dark = self.dark();
        self.engine.set_dark(dark);
        let Some(ui) = self.ui() else { return };
        let st = &self.settings;
        let theme = ui.global::<Theme>();
        theme.set_dark(dark);
        theme.set_reduce_motion(st.reduce_motion);
        self.apply_palette();
        let m = ui.global::<Metrics>();
        m.set_tab_height(st.tab_height);
        m.set_page_margin(st.page_margin);
        let s = ui.global::<AppState>();
        s.set_theme_mode(match st.theme {
            ThemeMode::Dark => 0,
            ThemeMode::Light => 1,
            ThemeMode::System => 2,
        });
        let engines = SearchEngine::builtin();
        s.set_search_engine(
            engines
                .iter()
                .position(|e| e.name == st.search_engine.name)
                .unwrap_or(0) as i32,
        );
        s.set_restore_session(st.startup == StartupBehavior::RestoreSession);
        s.set_block_trackers(st.block_trackers);
        s.set_compact_sidebar(st.sidebar_collapsed);
        s.set_history_days(st.history_retention_days as f32);
        s.set_discard_minutes(st.discard_after_minutes as f32);
        s.set_tab_height(st.tab_height);
        s.set_page_margin(st.page_margin);
        s.set_sidebar_width(st.sidebar_width);
    }

    fn accent_of(meta: &WorkspaceMeta) -> slint::Color {
        let (r, g, b) = meta.accent.rgb();
        slint::Color::from_rgb_u8(r, g, b)
    }

    fn tab_data(&self, tab: &Tab, active: Option<TabId>) -> TabData {
        let favicon = self.favicons.get(&tab.id).cloned();
        let host = tab.display_host();
        let title = if tab.title.is_empty() {
            tab.url
                .as_ref()
                .map(display_title_for)
                .unwrap_or_else(|| "New Tab".into())
        } else {
            tab.title.clone()
        };
        TabData {
            id: tab.id.to_string().into(),
            letter: letter_for(&host, &title).into(),
            title: title.into(),
            host: host.into(),
            url: tab
                .url
                .as_ref()
                .map(|u| u.to_string())
                .unwrap_or_default()
                .into(),
            has_favicon: favicon.is_some(),
            favicon: favicon.unwrap_or_default(),
            loading: tab.loading,
            active: Some(tab.id) == active,
            pinned: tab.kind == TabKind::Pinned,
            audible: tab.audible,
            muted: tab.muted,
            discarded: tab.url.is_some() && !self.engine.has_page(tab.id),
        }
    }

    /// Rebuild the sidebar, toolbar and new-tab page from the model.
    pub fn refresh_all(&mut self) {
        self.refresh_spaces();
        self.refresh_tabs();
        self.refresh_toolbar();
    }

    fn refresh_spaces(&self) {
        let Some(ui) = self.ui() else { return };
        let s = ui.global::<AppState>();
        let active = self.spaces.active_id();
        let spaces: Vec<SpaceData> = self
            .spaces
            .iter()
            .map(|w| SpaceData {
                id: w.meta.id.to_string().into(),
                name: w.meta.name.clone().into(),
                icon: w.meta.icon.clone().unwrap_or_default().into(),
                accent: Self::accent_of(&w.meta),
                active: w.meta.id == active,
            })
            .collect();
        s.set_spaces(ModelRc::new(VecModel::from(spaces)));
        let meta = &self.spaces.active().meta;
        s.set_space_name(meta.name.clone().into());
        s.set_space_icon(meta.icon.clone().unwrap_or_default().into());
        ui.global::<Theme>().set_accent(Self::accent_of(meta));
        self.apply_palette();
    }

    /// Push the reference palette for the active workspace and appearance.
    fn apply_palette(&self) {
        let Some(ui) = self.ui() else { return };
        let p = velocity_core::palette::palette(&self.spaces.active().meta.accent, self.dark());
        let c = |x: velocity_core::palette::Rgba| slint::Color::from_argb_u8(x.a, x.r, x.g, x.b);
        let t = ui.global::<Theme>();
        t.set_dark(p.dark);
        t.set_accent(c(p.accent));
        t.set_ground_top(c(p.gradient_top));
        t.set_ground_bottom(c(p.gradient_bottom));
        t.set_card(c(p.card));
        t.set_text(c(p.text));
        t.set_text_2(c(p.text_secondary));
        t.set_text_3(c(p.text_tertiary));
        t.set_hover(c(p.hover));
        t.set_selected(c(p.selected));
        t.set_separator(c(p.separator));
        t.set_pill(c(p.pill));
        t.set_pill_hover(c(p.pill_hover));
        t.set_toolbar(c(p.toolbar));
        t.set_toolbar_ink(c(p.toolbar_ink));
        t.set_toolbar_ink_dim(c(p.toolbar_ink_dim));
        t.set_toolbar_hover(c(p.toolbar_hover));
    }

    fn refresh_tabs(&self) {
        let Some(ui) = self.ui() else { return };
        let s = ui.global::<AppState>();
        let strip = &self.spaces.active().tabs;
        let active = strip.active_id();
        let of = |kind: TabKind| -> ModelRc<TabData> {
            let v: Vec<TabData> = strip
                .tabs()
                .iter()
                .filter(|t| t.kind == kind)
                .map(|t| self.tab_data(t, active))
                .collect();
            ModelRc::new(VecModel::from(v))
        };
        s.set_favorites(of(TabKind::Favorite));
        s.set_pinned(of(TabKind::Pinned));
        s.set_tabs(of(TabKind::Regular));
        let closed: Vec<TabData> = strip
            .recently_closed()
            .take(6)
            .map(|c| self.tab_data(&c.tab, None))
            .collect();
        s.set_recently_closed(ModelRc::new(VecModel::from(closed)));
    }

    fn refresh_toolbar(&self) {
        let Some(ui) = self.ui() else { return };
        let s = ui.global::<AppState>();
        let tab = self.spaces.active().tabs.active();
        let url = tab.and_then(|t| t.url.clone());
        s.set_new_tab_page(url.is_none());
        match &url {
            Some(u) => {
                s.set_url_host(display_host_for(u).into());
                s.set_url_full(u.to_string().into());
                s.set_url_secure(u.scheme() == "https");
                s.set_url_internal(!matches!(u.scheme(), "http" | "https"));
                let marked = self
                    .store
                    .bookmark_for_url(u.as_str())
                    .ok()
                    .flatten()
                    .is_some();
                s.set_bookmarked(marked);
            }
            None => {
                s.set_url_host("".into());
                s.set_url_full("".into());
                s.set_url_secure(false);
                s.set_url_internal(true);
                s.set_bookmarked(false);
                self.refresh_top_sites(&ui);
            }
        }
        let title = tab.map(|t| t.title.clone()).filter(|t| !t.is_empty());
        let window_title = match title {
            Some(t) => format!("{t} - Velocity"),
            None => "Velocity".into(),
        };
        s.set_page_title(window_title.into());
        s.set_can_go_back(tab.is_some_and(|t| t.can_go_back));
        s.set_can_go_forward(tab.is_some_and(|t| t.can_go_forward));
        s.set_loading(tab.is_some_and(|t| t.loading));
        if url.is_none() {
            s.set_status_text("".into());
        }
    }

    fn refresh_top_sites(&self, ui: &MainWindow) {
        let sites: Vec<SiteTile> = self
            .store
            .top_sites(8)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(url, title, _)| {
                let parsed = Url::parse(&url).ok()?;
                let host = display_host_for(&parsed);
                let title = if title.is_empty() {
                    host.clone()
                } else {
                    title
                };
                Some(SiteTile {
                    letter: letter_for(&host, &title).into(),
                    title: title.into(),
                    url: url.into(),
                    host: host.into(),
                })
            })
            .collect();
        ui.global::<AppState>()
            .set_top_sites(ModelRc::new(VecModel::from(sites)));
    }

    pub fn toast(&mut self, text: impl Into<SharedString>) {
        let Some(ui) = self.ui() else { return };
        ui.global::<AppState>().set_toast(text.into());
        let weak = self.ui.clone();
        // Restarting the timer keeps a newer toast up for its full time.
        self.toast_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(3200),
            move || {
                if let Some(ui) = weak.upgrade() {
                    ui.global::<AppState>().set_toast("".into());
                }
            },
        );
    }

    // ----- tabs -------------------------------------------------------------

    /// Show the active workspace's active tab, creating its page if needed.
    pub fn show_active(&mut self) {
        let active = self
            .spaces
            .active()
            .tabs
            .active()
            .map(|t| (t.id, t.url.clone()));
        match active {
            Some((id, Some(url))) => {
                if self.engine.available() && !self.engine.has_page(id) {
                    self.engine.create(id, url);
                    if let Some(t) = self.spaces.active_mut().tabs.get_mut(id) {
                        t.lifecycle = TabLifecycle::Active;
                        t.loading = true;
                    }
                }
                self.engine.show(Some(id));
                self.last_active.insert(id, Instant::now());
            }
            Some((id, None)) => {
                self.engine.show(None);
                self.last_active.insert(id, Instant::now());
            }
            None => self.engine.show(None),
        }
        if let Some(ui) = self.ui() {
            ui.global::<AppState>().set_status_text("".into());
        }
        self.refresh_tabs();
        self.refresh_toolbar();
    }

    fn mark_dirty(&mut self) {
        self.session_dirty = true;
    }

    fn select_tab(&mut self, id: TabId) {
        if let Some(ws) = self.spaces.find_tab(id)
            && ws != self.spaces.active_id()
        {
            let _ = self.spaces.switch_to(ws);
            self.refresh_spaces();
        }
        if self.spaces.active_mut().tabs.activate(id) {
            self.close_internal();
            self.show_active();
            self.mark_dirty();
        }
    }

    fn close_internal(&self) {
        if let Some(ui) = self.ui() {
            ui.global::<AppState>()
                .set_internal_page(InternalPage::None);
        }
    }

    /// Open a new tab, empty (new-tab page) or at `url`, in the active workspace.
    fn open_tab(&mut self, url: Option<Url>) -> TabId {
        let id = self.spaces.active_mut().tabs.open(Tab::new(url));
        self.close_internal();
        self.show_active();
        self.mark_dirty();
        id
    }

    fn close_tab(&mut self, id: TabId, force: bool) {
        let Some(ws) = self.spaces.find_tab(id) else {
            return;
        };
        let Some(space) = self.spaces.get_mut(ws) else {
            return;
        };
        match space.tabs.close(id, force) {
            CloseOutcome::Removed => {
                self.engine.destroy(id);
                self.favicons.remove(&id);
                self.last_active.remove(&id);
            }
            CloseOutcome::Unloaded => {
                self.engine.destroy(id);
                self.toast("Pinned tab reset to its pinned page");
            }
            CloseOutcome::NotFound => return,
        }
        if ws == self.spaces.active_id() {
            self.show_active();
        }
        self.mark_dirty();
    }

    /// Load `url` in the active tab, or a new tab if there is none.
    fn load_in_current(&mut self, url: Url) {
        let current = self.spaces.active().tabs.active_id();
        let Some(id) = current else {
            self.open_tab(Some(url));
            return;
        };
        if let Some(t) = self.spaces.active_mut().tabs.get_mut(id) {
            t.url = Some(url.clone());
            t.loading = true;
            if t.title.is_empty() {
                t.title = display_title_for(&url);
            }
        }
        self.close_internal();
        if self.engine.has_page(id) {
            self.engine.load(id, url);
        } else if self.engine.available() {
            self.engine.create(id, url);
        } else {
            self.toast("The web engine isn't running, so pages can't load");
        }
        self.show_active();
        self.mark_dirty();
    }

    fn tab_action(&mut self, id: TabId, action: &str) {
        let Some(ws) = self.spaces.find_tab(id) else {
            return;
        };
        match action {
            "pin" | "unpin" | "favorite" | "unfavorite" => {
                let kind = match action {
                    "pin" => TabKind::Pinned,
                    "favorite" => TabKind::Favorite,
                    _ => TabKind::Regular,
                };
                if let Some(space) = self.spaces.get_mut(ws) {
                    space.tabs.set_kind(id, kind);
                }
            }
            "duplicate" => {
                let new = self.spaces.get_mut(ws).and_then(|s| s.tabs.duplicate(id));
                if new.is_some() {
                    self.show_active();
                }
            }
            "copy-link" => {
                let url = self
                    .spaces
                    .get(ws)
                    .and_then(|s| s.tabs.get(id))
                    .and_then(|t| t.url.clone());
                match url {
                    Some(u) => match copy_text(u.as_str()) {
                        Ok(()) => self.toast("Link copied"),
                        Err(e) => {
                            tracing::warn!(error = %e, "clipboard unavailable");
                            self.toast("Couldn't reach the clipboard");
                        }
                    },
                    None => self.toast("This tab has no link yet"),
                }
            }
            "move-next-space" => self.move_to_next_space(ws, id),
            "close" => self.close_tab(id, true),
            "toggle-mute" => {
                self.toast("Muting isn't available: Servo 0.7 has no per-page audio control")
            }
            _ => tracing::warn!(action, "unknown tab action"),
        }
        self.refresh_tabs();
        self.mark_dirty();
    }

    fn move_to_next_space(&mut self, from: WorkspaceId, id: TabId) {
        if self.spaces.len() < 2 {
            self.toast("Create another workspace first");
            return;
        }
        let Some(i) = self.spaces.index_of(from) else {
            return;
        };
        let target = self
            .spaces
            .iter()
            .nth((i + 1) % self.spaces.len())
            .map(|w| (w.meta.id, w.meta.name.clone()));
        let Some((to, name)) = target else { return };
        let tab = self.spaces.get_mut(from).and_then(|s| s.tabs.take(id));
        if let Some(mut tab) = tab {
            tab.kind = TabKind::Regular;
            if let Some(dest) = self.spaces.get_mut(to) {
                let active = dest.tabs.active_id();
                dest.tabs.open(tab);
                // Keep the destination's selection; the moved tab waits there.
                if let Some(a) = active {
                    dest.tabs.activate(a);
                }
            }
            if from == self.spaces.active_id() {
                self.show_active();
            }
            self.toast(format!("Moved to {name}"));
        }
    }

    /// Drag-reorder: `index` is the insertion point within the tab's section,
    /// counted before the dragged tab is removed.
    fn move_tab(&mut self, id: TabId, index: usize) {
        let strip = &mut self.spaces.active_mut().tabs;
        let Some(tab) = strip.get(id) else { return };
        let kind = tab.kind;
        let section: Vec<TabId> = strip
            .tabs()
            .iter()
            .filter(|t| t.kind == kind)
            .map(|t| t.id)
            .collect();
        let Some(own) = section.iter().position(|t| *t == id) else {
            return;
        };
        let Some(start) = strip.tabs().iter().position(|t| t.kind == kind) else {
            return;
        };
        let local = if index > own { index - 1 } else { index };
        if local != own {
            strip.move_to(id, start + local);
            self.refresh_tabs();
            self.mark_dirty();
        }
    }

    fn restore_closed(&mut self) {
        if self.spaces.active_mut().tabs.restore_closed().is_some() {
            self.close_internal();
            self.show_active();
            self.mark_dirty();
        } else {
            self.toast("No recently closed tabs");
        }
    }

    fn restore_closed_at(&mut self, index: usize) {
        // Restore `index` by rotating the closed list: restore and re-close the newer ones.
        if index == 0 {
            self.restore_closed();
            return;
        }
        let strip = &mut self.spaces.active_mut().tabs;
        let mut reclose = Vec::new();
        for _ in 0..index {
            match strip.restore_closed() {
                Some(id) => reclose.push(id),
                None => break,
            }
        }
        let wanted = strip.restore_closed();
        for id in reclose.into_iter().rev() {
            strip.close(id, true);
        }
        if let Some(id) = wanted {
            strip.activate(id);
            self.close_internal();
            self.show_active();
            self.mark_dirty();
        }
    }

    fn clear_today(&mut self) {
        let closed = self.spaces.active_mut().tabs.clear_regular();
        for id in &closed {
            self.engine.destroy(*id);
        }
        if !closed.is_empty() {
            self.toast(format!(
                "Cleared {} tabs. Ctrl+Shift+T reopens them",
                closed.len()
            ));
        }
        self.show_active();
        self.mark_dirty();
    }

    // ----- workspaces -------------------------------------------------------

    fn switch_space(&mut self, id: WorkspaceId) {
        if self.spaces.switch_to(id).is_ok() {
            self.refresh_spaces();
            self.show_active();
            self.mark_dirty();
        }
    }

    fn create_space(&mut self, name: &str, icon: &str, color: slint::Color) {
        let icon = (!icon.is_empty()).then_some(icon);
        match self
            .spaces
            .create(name.trim(), icon, color_to_accent(color))
        {
            Ok(id) => {
                self.switch_space(id);
                self.toast(format!("Created {}", name.trim()));
            }
            Err(e) => self.toast(e.to_string()),
        }
    }

    fn update_space(&mut self, id: WorkspaceId, name: &str, icon: &str, color: slint::Color) {
        let renamed = self.spaces.rename(id, name.trim());
        let icon = (!icon.is_empty()).then(|| icon.to_string());
        let customized = self.spaces.customize(id, icon, color_to_accent(color));
        if let Err(e) = renamed.and(customized) {
            self.toast(e.to_string());
        }
        self.refresh_spaces();
        self.mark_dirty();
    }

    fn delete_space(&mut self, id: WorkspaceId) {
        match self.spaces.delete(id) {
            Ok(removed) => {
                for t in removed.tabs.tabs() {
                    self.engine.destroy(t.id);
                    self.favicons.remove(&t.id);
                }
                self.refresh_spaces();
                self.show_active();
                self.mark_dirty();
                self.toast(format!("Deleted {}", removed.meta.name));
            }
            Err(e) => self.toast(e.to_string()),
        }
    }

    // ----- command bar ------------------------------------------------------

    fn open_command(&mut self, edits_url: bool) {
        let Some(ui) = self.ui() else { return };
        let s = ui.global::<AppState>();
        let text = if edits_url {
            self.spaces
                .active()
                .tabs
                .active()
                .and_then(|t| t.url.as_ref())
                .map(|u| u.to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        s.set_command_edits_url(edits_url);
        s.set_command_text(text.clone().into());
        s.set_command_open(true);
        self.command_changed(&text);
    }

    fn command_changed(&mut self, text: &str) {
        let mut items = Vec::new();
        let mut targets = Vec::new();
        let query = text.trim();
        let engine = self.settings.search_engine.clone();
        let mut seen = std::collections::HashSet::new();

        if !query.is_empty() {
            match resolve_input(query, &engine) {
                Some(OmniboxInput::Navigate(url)) => {
                    items.push(item(
                        "url",
                        url.as_str(),
                        "Open this address",
                        &display_host_for(&url),
                        None,
                    ));
                    seen.insert(url.to_string());
                    targets.push(CommandTarget::Open(url));
                }
                Some(OmniboxInput::Search { query: q, url }) => {
                    items.push(item(
                        "search",
                        &q,
                        &format!("Search {}", engine.name),
                        "",
                        None,
                    ));
                    targets.push(CommandTarget::Open(url));
                }
                None => {}
            }
        }

        // Open tabs, every workspace (the current one first).
        let active_ws = self.spaces.active_id();
        let mut tab_hits = 0;
        let order: Vec<WorkspaceId> = std::iter::once(active_ws)
            .chain(
                self.spaces
                    .iter()
                    .map(|w| w.meta.id)
                    .filter(|id| *id != active_ws),
            )
            .collect();
        'outer: for ws in order {
            let Some(space) = self.spaces.get(ws) else {
                continue;
            };
            let current = space.tabs.active_id();
            for t in space.tabs.search(query) {
                if ws == active_ws && Some(t.id) == current && query.is_empty() {
                    continue;
                }
                let title = if t.title.is_empty() {
                    "New Tab".to_string()
                } else {
                    t.title.clone()
                };
                let sub = if ws == active_ws {
                    format!("Switch to tab  {}", t.display_host())
                } else {
                    format!("Switch to tab in {}", space.meta.name)
                };
                items.push(item(
                    "tab",
                    &title,
                    &sub,
                    &t.display_host(),
                    self.favicons.get(&t.id).cloned(),
                ));
                targets.push(CommandTarget::Tab(ws, t.id));
                if let Some(u) = &t.url {
                    seen.insert(u.to_string());
                }
                tab_hits += 1;
                if tab_hits >= if query.is_empty() { 8 } else { 5 } {
                    break 'outer;
                }
            }
        }

        if !query.is_empty() {
            for b in self.store.search_bookmarks(query, 4).unwrap_or_default() {
                let Some(u) = b.url.as_deref().and_then(|u| Url::parse(u).ok()) else {
                    continue;
                };
                if !seen.insert(u.to_string()) {
                    continue;
                }
                items.push(item(
                    "bookmark",
                    &b.title,
                    u.as_str(),
                    &display_host_for(&u),
                    None,
                ));
                targets.push(CommandTarget::Open(u));
            }
            let q = HistoryQuery {
                text: Some(query.to_string()),
                limit: 12,
                ..HistoryQuery::default()
            };
            let mut shown = 0;
            for h in self.store.query_history(&q).unwrap_or_default() {
                let Ok(u) = Url::parse(&h.url) else { continue };
                if !seen.insert(u.to_string()) {
                    continue;
                }
                let title = if h.title.is_empty() {
                    display_title_for(&u)
                } else {
                    h.title
                };
                items.push(item(
                    "history",
                    &title,
                    u.as_str(),
                    &display_host_for(&u),
                    None,
                ));
                targets.push(CommandTarget::Open(u));
                shown += 1;
                if shown >= 6 {
                    break;
                }
            }
        }

        self.commands = targets;
        if let Some(ui) = self.ui() {
            let s = ui.global::<AppState>();
            s.set_command_items(ModelRc::new(VecModel::from(items)));
            s.set_command_selected(0);
        }
    }

    fn command_activate(&mut self, index: usize) {
        let Some(target) = self.commands.get(index).cloned() else {
            return;
        };
        let edits_url = self
            .ui()
            .is_some_and(|ui| ui.global::<AppState>().get_command_edits_url());
        if let Some(ui) = self.ui() {
            ui.global::<AppState>().set_command_open(false);
        }
        match target {
            CommandTarget::Tab(ws, id) => {
                if ws != self.spaces.active_id() {
                    let _ = self.spaces.switch_to(ws);
                    self.refresh_spaces();
                }
                self.select_tab(id);
            }
            CommandTarget::Open(url) => {
                let on_ntp = self
                    .spaces
                    .active()
                    .tabs
                    .active()
                    .is_none_or(|t| t.url.is_none());
                if edits_url || on_ntp {
                    self.load_in_current(url);
                } else {
                    self.open_tab(Some(url));
                }
            }
        }
    }

    // ----- library ------------------------------------------------------------

    fn load_history(&mut self, text: &str) {
        let Some(ui) = self.ui() else { return };
        let q = HistoryQuery {
            text: (!text.trim().is_empty()).then(|| text.trim().to_string()),
            limit: 400,
            ..HistoryQuery::default()
        };
        let today = chrono::Local::now().date_naive();
        let mut last_day = String::new();
        let rows: Vec<HistoryRow> = self
            .store
            .query_history(&q)
            .unwrap_or_default()
            .into_iter()
            .map(|h| {
                let parsed = Url::parse(&h.url).ok();
                let host = parsed.as_ref().map(display_host_for).unwrap_or_default();
                let day = timefmt::day_label(h.visited_at, today);
                let first = day != last_day;
                last_day = day.clone();
                let title = if h.title.is_empty() {
                    host.clone()
                } else {
                    h.title
                };
                HistoryRow {
                    id: h.id as i32,
                    letter: letter_for(&host, &title).into(),
                    title: title.into(),
                    url: h.url.into(),
                    host: host.into(),
                    time: timefmt::clock(h.visited_at).into(),
                    day: if first { day.into() } else { "".into() },
                }
            })
            .collect();
        ui.global::<AppState>()
            .set_history(ModelRc::new(VecModel::from(rows)));
    }

    fn load_bookmarks(&mut self) {
        let Some(ui) = self.ui() else { return };
        let mut rows = Vec::new();
        fn walk(nodes: &[velocity_storage::BookmarkNode], depth: i32, rows: &mut Vec<BookmarkRow>) {
            for n in nodes {
                let b = &n.bookmark;
                let parsed = b.url.as_deref().and_then(|u| Url::parse(u).ok());
                let host = parsed.as_ref().map(display_host_for).unwrap_or_default();
                rows.push(BookmarkRow {
                    id: b.id as i32,
                    letter: letter_for(&host, &b.title).into(),
                    title: b.title.clone().into(),
                    url: b.url.clone().unwrap_or_default().into(),
                    host: host.into(),
                    depth,
                    is_folder: b.is_folder,
                });
                walk(&n.children, depth + 1, rows);
            }
        }
        walk(
            &self.store.bookmark_tree().unwrap_or_default(),
            0,
            &mut rows,
        );
        ui.global::<AppState>()
            .set_bookmarks(ModelRc::new(VecModel::from(rows)));
    }

    fn open_internal(&mut self, page: InternalPage, section: Option<i32>) {
        let Some(ui) = self.ui() else { return };
        let s = ui.global::<AppState>();
        if let Some(section) = section {
            s.set_library_section(section);
        }
        if page == InternalPage::Library {
            self.load_history("");
            self.load_bookmarks();
        }
        if page == InternalPage::Settings {
            self.apply_settings();
            self.refresh_diagnostics();
        }
        s.set_internal_page(page);
    }

    fn toggle_bookmark(&mut self) {
        let tab = self.spaces.active().tabs.active().cloned();
        let Some(tab) = tab else { return };
        let Some(url) = tab.url else {
            self.toast("Nothing to bookmark on a new tab");
            return;
        };
        let result = match self.store.bookmark_for_url(url.as_str()) {
            Ok(Some(b)) => self.store.remove_bookmark(b.id).map(|_| "Bookmark removed"),
            Ok(None) => {
                let title = if tab.title.is_empty() {
                    display_title_for(&url)
                } else {
                    tab.title
                };
                self.store
                    .add_bookmark(None, &title, url.as_str())
                    .map(|_| "Bookmarked")
            }
            Err(e) => Err(e),
        };
        match result {
            Ok(msg) => self.toast(msg),
            Err(e) => {
                tracing::warn!(error = %e, "bookmark change failed");
                self.toast("Couldn't change the bookmark");
            }
        }
        self.refresh_toolbar();
    }

    fn export_bookmarks(&mut self) {
        let html = match self.store.export_bookmarks_html() {
            Ok(h) => h,
            Err(e) => {
                tracing::warn!(error = %e, "bookmark export failed");
                self.toast("Couldn't read bookmarks");
                return;
            }
        };
        let dir = std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Downloads"))
            .filter(|p| p.is_dir());
        let dir = dir.unwrap_or_else(|| self.data_folder.clone());
        let name = format!(
            "velocity-bookmarks-{}.html",
            chrono::Local::now().format("%Y-%m-%d")
        );
        let path = dir.join(name);
        match std::fs::write(&path, html) {
            Ok(()) => {
                self.toast(format!("Exported to {}", path.display()));
                let _ = velocity_platform_windows::reveal_folder(&dir);
            }
            Err(e) => {
                tracing::warn!(error = %e, "bookmark export write failed");
                self.toast("Couldn't write the export file");
            }
        }
    }

    // ----- settings -----------------------------------------------------------

    fn settings_changed(&mut self) {
        let Some(ui) = self.ui() else { return };
        let s = ui.global::<AppState>();
        let st = &mut self.settings;
        st.theme = match s.get_theme_mode() {
            1 => ThemeMode::Light,
            2 => ThemeMode::System,
            _ => ThemeMode::Dark,
        };
        st.startup = if s.get_restore_session() {
            StartupBehavior::RestoreSession
        } else {
            StartupBehavior::NewTabPage
        };
        if let Some(engine) = SearchEngine::builtin()
            .into_iter()
            .nth(s.get_search_engine().max(0) as usize)
        {
            st.search_engine = engine;
        }
        st.block_trackers = s.get_block_trackers();
        st.sidebar_collapsed = s.get_compact_sidebar();
        st.history_retention_days = s.get_history_days().round().max(0.0) as u32;
        st.discard_after_minutes = s.get_discard_minutes().round().max(0.0) as u32;
        st.tab_height = s.get_tab_height().round();
        st.page_margin = s.get_page_margin().round();
        st.sidebar_width = s.get_sidebar_width();
        st.reduce_motion = ui.global::<Theme>().get_reduce_motion();
        self.settings = std::mem::take(&mut self.settings).sanitized();
        if let Err(e) = self.store.save_settings(&self.settings) {
            tracing::warn!(error = %e, "could not save settings");
            self.toast("Couldn't save settings");
        }
        self.apply_settings();
    }

    /// Every few seconds: follow Windows' light/dark switch when the theme is
    /// Auto, and keep Settings' figures fresh while it is open (only then).
    pub fn tick(&mut self) {
        if self.settings.theme == ThemeMode::System {
            let dark = velocity_platform_windows::system_prefers_dark();
            if self
                .ui()
                .is_some_and(|u| u.global::<Theme>().get_dark() != dark)
            {
                self.apply_settings();
            }
        }
        let settings_open = self
            .ui()
            .is_some_and(|u| u.global::<AppState>().get_internal_page() == InternalPage::Settings);
        if settings_open {
            self.refresh_diagnostics();
        }
    }

    pub fn refresh_diagnostics(&self) {
        let Some(ui) = self.ui() else { return };
        let s = ui.global::<AppState>();
        let mem = velocity_platform_windows::process_memory_bytes()
            .map(|b| {
                format!(
                    "{:.0} MB in this process, {} live pages",
                    b as f64 / 1_048_576.0,
                    self.engine.page_count()
                )
            })
            .unwrap_or_else(|| "Unavailable".into());
        s.set_memory_usage(mem.into());
        s.set_render_path(self.engine.render_path().into());
    }

    fn history_clear_range(&mut self, range: i32) {
        let now = now_ms();
        let result = match range {
            0 => self
                .store
                .delete_history_range(now - 3_600_000, now + 1)
                .map(|_| ()),
            1 => self
                .store
                .delete_history_range(timefmt::start_of_today_ms(), now + 1)
                .map(|_| ()),
            2 => self
                .store
                .delete_history_range(now - 7 * 86_400_000, now + 1)
                .map(|_| ()),
            _ => self.store.clear_history(),
        };
        match result {
            Ok(()) => self.toast("History cleared"),
            Err(e) => {
                tracing::warn!(error = %e, "history clear failed");
                self.toast("Couldn't clear history");
            }
        }
        self.load_history("");
    }

    // ----- shortcuts ----------------------------------------------------------

    fn shortcut(&mut self, name: &str) {
        match name {
            "focus-address" => self.open_command(true),
            "new-tab" => {
                self.open_tab(None);
                self.open_command(true);
            }
            "search-tabs" => self.open_command(false),
            "restore-tab" => self.restore_closed(),
            "close-tab" => {
                if let Some(id) = self.spaces.active().tabs.active_id() {
                    self.close_tab(id, false);
                }
            }
            "new-window" => self.toast("Multiple windows aren't available yet"),
            "private-window" => self.toast("Private windows aren't available yet"),
            "reload" => {
                if let Some(id) = self.spaces.active().tabs.active_id() {
                    if self.engine.has_page(id) {
                        self.engine.reload(id);
                    } else {
                        self.show_active();
                    }
                }
            }
            "back" => self.with_active(|e, id| e.go_back(id)),
            "forward" => self.with_active(|e, id| e.go_forward(id)),
            "bookmark" => self.toggle_bookmark(),
            "history" => self.open_internal(InternalPage::Library, Some(0)),
            "bookmarks" => self.open_internal(InternalPage::Library, Some(1)),
            "downloads" => self.open_internal(InternalPage::Library, Some(2)),
            "settings" => self.open_internal(InternalPage::Settings, None),
            "toggle-sidebar" => {
                if let Some(ui) = self.ui() {
                    let s = ui.global::<AppState>();
                    let next = match s.get_sidebar_mode() {
                        SidebarMode::Hidden => SidebarMode::Expanded,
                        _ => SidebarMode::Hidden,
                    };
                    s.set_sidebar_mode(next);
                }
            }
            "next-tab" | "prev-tab" => {
                let step = if name == "next-tab" { 1 } else { -1 };
                if self.spaces.active_mut().tabs.cycle(step).is_some() {
                    self.close_internal();
                    self.show_active();
                }
            }
            "clear-today" => self.clear_today(),
            _ => {
                if let Some(n) = name
                    .strip_prefix("tab-")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    let tabs = self.spaces.active().tabs.tabs();
                    // Ctrl+9 is the last tab, as in other browsers.
                    let pick = if n == 9 {
                        tabs.last()
                    } else {
                        tabs.get(n.saturating_sub(1))
                    };
                    if let Some(id) = pick.map(|t| t.id) {
                        self.select_tab(id);
                    }
                } else if let Some(n) = name
                    .strip_prefix("space-")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    let id = self
                        .spaces
                        .iter()
                        .nth(n.saturating_sub(1))
                        .map(|w| w.meta.id);
                    if let Some(id) = id {
                        self.switch_space(id);
                    }
                } else {
                    tracing::warn!(name, "unknown shortcut");
                }
            }
        }
    }

    fn with_active(&self, f: impl FnOnce(&Engine, TabId)) {
        if let Some(id) = self.spaces.active().tabs.active_id() {
            f(&self.engine, id);
        }
    }

    // ----- engine events --------------------------------------------------------

    pub fn on_engine_event(&mut self, event: EngineEvent) {
        let active = self.spaces.active().tabs.active_id();
        match event {
            EngineEvent::FrameReady { .. } => {}
            EngineEvent::UrlChanged { tab, url } => {
                let title = self.tab_mut(tab).map(|t| {
                    t.url = Some(url.clone());
                    t.title.clone()
                });
                if let Some(title) = title
                    && let Err(e) = self.store.record_visit(url.as_str(), &title)
                {
                    tracing::warn!(error = %e, "could not record visit");
                }
                self.mark_dirty();
                self.after_tab_change(tab, active);
            }
            EngineEvent::TitleChanged { tab, title } => {
                let url = self.tab_mut(tab).and_then(|t| {
                    t.title = title.clone().unwrap_or_else(|| {
                        t.url.as_ref().map(display_title_for).unwrap_or_default()
                    });
                    t.url.clone().map(|u| (u, t.title.clone()))
                });
                if let Some((u, title)) = url {
                    let _ = self.store.update_history_title(u.as_str(), &title);
                }
                self.mark_dirty();
                self.after_tab_change(tab, active);
            }
            EngineEvent::LoadStateChanged { tab, state } => {
                if let Some(t) = self.tab_mut(tab) {
                    t.loading = state != LoadState::Complete;
                }
                self.after_tab_change(tab, active);
            }
            EngineEvent::HistoryChanged {
                tab,
                can_go_back,
                can_go_forward,
            } => {
                if let Some(t) = self.tab_mut(tab) {
                    t.can_go_back = can_go_back;
                    t.can_go_forward = can_go_forward;
                }
                self.after_tab_change(tab, active);
            }
            EngineEvent::FaviconChanged {
                tab,
                width,
                height,
                rgba,
            } => {
                if width > 0 && height > 0 && rgba.len() == (width * height * 4) as usize {
                    let buf =
                        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, width, height);
                    self.favicons.insert(tab, Image::from_rgba8(buf));
                    self.refresh_tabs();
                }
            }
            EngineEvent::NewTabRequested {
                opener,
                tab,
                foreground,
            } => {
                let ws = self
                    .spaces
                    .find_tab(opener)
                    .unwrap_or_else(|| self.spaces.active_id());
                let mut record = Tab::new(None);
                record.id = tab;
                record.loading = true;
                record.title = "Loading".into();
                record.lifecycle = TabLifecycle::Background;
                if let Some(space) = self.spaces.get_mut(ws) {
                    space.tabs.open_after(opener, record, foreground);
                }
                if ws == self.spaces.active_id() {
                    self.show_active();
                }
                self.mark_dirty();
            }
            EngineEvent::CloseRequested { tab } => self.close_tab(tab, true),
            EngineEvent::StatusText { tab, text } => {
                if Some(tab) == active
                    && let Some(ui) = self.ui()
                {
                    ui.global::<AppState>()
                        .set_status_text(text.unwrap_or_default().into());
                }
            }
            EngineEvent::Fullscreen { tab, on } => {
                if Some(tab) == active {
                    self.fullscreen_page = on;
                    if let Some(ui) = self.ui() {
                        ui.window().set_fullscreen(on);
                    }
                }
            }
            EngineEvent::Crashed { tab, reason } => {
                tracing::error!(%tab, reason, "page crashed");
                self.engine.destroy(tab);
                if let Some(t) = self.tab_mut(tab) {
                    t.loading = false;
                }
                self.toast("This page crashed. Reload to try again");
                self.after_tab_change(tab, active);
            }
        }
    }

    fn tab_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        let ws = self.spaces.find_tab(id)?;
        self.spaces.get_mut(ws)?.tabs.get_mut(id)
    }

    fn after_tab_change(&self, tab: TabId, active: Option<TabId>) {
        if self.spaces.find_tab(tab) == Some(self.spaces.active_id()) {
            self.refresh_tabs();
        }
        if Some(tab) == active {
            self.refresh_toolbar();
        }
    }

    // ----- lifecycle, session -----------------------------------------------------

    /// Release pages of tabs idle longer than the discard setting. Their tab
    /// records stay; the page reloads when the tab is next shown.
    pub fn discard_idle(&mut self) {
        let minutes = self.settings.discard_after_minutes;
        if minutes == 0 {
            return;
        }
        let limit = Duration::from_secs(u64::from(minutes) * 60);
        let active = self.spaces.active().tabs.active_id();
        let stale: Vec<TabId> = self
            .last_active
            .iter()
            .filter(|(id, at)| {
                Some(**id) != active && at.elapsed() > limit && self.engine.has_page(**id)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in &stale {
            self.engine.destroy(*id);
            if let Some(t) = self.tab_mut(*id) {
                t.lifecycle = TabLifecycle::Discarded;
                t.loading = false;
            }
        }
        if !stale.is_empty() {
            tracing::info!(count = stale.len(), "discarded idle pages");
            self.refresh_tabs();
        }
    }

    pub fn save_session_if_dirty(&mut self) {
        if self.session_dirty {
            self.save_session();
        }
    }

    pub fn save_session(&mut self) {
        let snap = snapshot(&self.spaces);
        match self.store.save_session(&snap) {
            Ok(()) => self.session_dirty = false,
            Err(e) => tracing::warn!(error = %e, "could not save session"),
        }
    }

    pub fn on_viewport_resized(&mut self, w: u32, h: u32, scale: f32) {
        self.viewport = (w.max(1), h.max(1));
        self.scale = scale;
        self.engine.resize(self.viewport.0, self.viewport.1, scale);
    }
}

// ----- helpers ------------------------------------------------------------------

fn item(
    kind: &str,
    title: &str,
    subtitle: &str,
    host: &str,
    favicon: Option<Image>,
) -> CommandItem {
    CommandItem {
        kind: kind.into(),
        title: title.into(),
        subtitle: subtitle.into(),
        letter: letter_for(host, title).into(),
        has_favicon: favicon.is_some(),
        favicon: favicon.unwrap_or_default(),
    }
}

/// The monogram shown when a site has no favicon.
fn letter_for(host: &str, title: &str) -> String {
    let source = if host.is_empty() {
        title
    } else {
        host.trim_start_matches("www.")
    };
    source
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "·".into())
}

fn color_to_accent(c: slint::Color) -> AccentColor {
    AccentColor::parse(&format!(
        "#{:02X}{:02X}{:02X}",
        c.red(),
        c.green(),
        c.blue()
    ))
    .unwrap_or_else(AccentColor::violet)
}

fn copy_text(text: &str) -> Result<(), arboard::Error> {
    arboard::Clipboard::new()?.set_text(text.to_string())
}

fn kind_name(kind: TabKind) -> &'static str {
    match kind {
        TabKind::Regular => "regular",
        TabKind::Pinned => "pinned",
        TabKind::Favorite => "favorite",
    }
}

fn snapshot(spaces: &WorkspaceSet) -> SessionSnapshot {
    SessionSnapshot {
        active_workspace: Some(spaces.active_id().to_string()),
        workspaces: spaces
            .iter()
            .map(|w| SessionWorkspace {
                id: w.meta.id.to_string(),
                name: w.meta.name.clone(),
                icon: w.meta.icon.clone(),
                accent: w.meta.accent.as_str().to_string(),
                active_tab: w.tabs.active_id().map(|t| t.to_string()),
                tabs: w
                    .tabs
                    .tabs()
                    .iter()
                    .map(|t| SessionTab {
                        id: t.id.to_string(),
                        kind: kind_name(t.kind).into(),
                        url: t.url.as_ref().map(|u| u.to_string()),
                        home_url: t.home_url.as_ref().map(|u| u.to_string()),
                        title: t.title.clone(),
                        group: t.group.clone(),
                        muted: t.muted,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// Rebuild workspaces from the saved session. Tabs come back discarded and
/// load only when shown. With "open a new tab" at startup, regular tabs are
/// dropped but workspaces, pins and favorites stay.
/// Velocity 0.1's default accents and the reference colours that replace them.
const OLD_ACCENTS: [(&str, &str); 4] = [
    ("#8B5CF6", "#509BFF"),
    ("#06B6D4", "#6CBAD9"),
    ("#F59E0B", "#F8D558"),
    ("#10B981", "#34E895"),
];

fn restore_workspaces(store: &Store, settings: &Settings, migrate_accents: bool) -> WorkspaceSet {
    let snap = store.load_session().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "session unreadable; starting fresh");
        SessionSnapshot::default()
    });
    if snap.workspaces.is_empty() {
        return WorkspaceSet::from_meta(WorkspaceMeta::defaults(), None);
    }
    let restore_regular = settings.startup == StartupBehavior::RestoreSession;
    let mut metas = Vec::new();
    let mut strips = Vec::new();
    for w in &snap.workspaces {
        let Ok(id) = w.id.parse::<WorkspaceId>() else {
            continue;
        };
        let mut hex = w.accent.to_ascii_uppercase();
        if migrate_accents {
            if let Some((_, new)) = OLD_ACCENTS.iter().find(|(old, _)| *old == hex) {
                hex = (*new).to_string();
            }
        }
        let accent = AccentColor::parse(&hex).unwrap_or_else(AccentColor::sky);
        metas.push(WorkspaceMeta {
            id,
            name: w.name.clone(),
            icon: w.icon.clone(),
            accent,
        });
        let tabs: Vec<Tab> = w
            .tabs
            .iter()
            .filter_map(|t| {
                let kind = match t.kind.as_str() {
                    "pinned" => TabKind::Pinned,
                    "favorite" => TabKind::Favorite,
                    _ => TabKind::Regular,
                };
                if kind == TabKind::Regular && !restore_regular {
                    return None;
                }
                let mut tab = Tab::new(t.url.as_deref().and_then(|u| Url::parse(u).ok()));
                tab.id = t.id.parse().ok()?;
                tab.kind = kind;
                tab.home_url = t.home_url.as_deref().and_then(|u| Url::parse(u).ok());
                tab.title = t.title.clone();
                tab.group = t.group.clone();
                tab.muted = t.muted;
                tab.lifecycle = TabLifecycle::Discarded;
                Some(tab)
            })
            .collect();
        let active = w
            .active_tab
            .as_deref()
            .and_then(|a| a.parse::<TabId>().ok())
            .filter(|a| tabs.iter().any(|t| t.id == *a));
        strips.push((id, TabStrip::from_tabs(tabs, active)));
    }
    if metas.is_empty() {
        return WorkspaceSet::from_meta(WorkspaceMeta::defaults(), None);
    }
    let active = snap
        .active_workspace
        .as_deref()
        .and_then(|a| a.parse::<WorkspaceId>().ok());
    let mut set = WorkspaceSet::from_meta(metas, active);
    for (id, strip) in strips {
        if let Some(w) = set.get_mut(id) {
            w.tabs = strip;
        }
    }
    set
}

// ----- wiring --------------------------------------------------------------------

/// Connect every interface callback to the controller.
pub fn wire(ui: &MainWindow, browser: &Shared) {
    let s = ui.global::<AppState>();
    let b = |browser: &Shared| Rc::downgrade(browser);

    macro_rules! on {
        ($setter:ident, |$br:ident $(, $arg:ident)*| $body:expr) => {{
            let weak: Weak<RefCell<Browser>> = b(browser);
            s.$setter(move |$($arg),*| {
                if let Some(shared) = weak.upgrade() {
                    $(let $arg = $arg.clone();)*
                    call(&shared, move |$br| { $body; });
                }
            });
        }};
    }

    on!(on_new_tab, |br| br.shortcut("new-tab"));
    on!(on_select_tab, |br, id| if let Ok(id) = id.parse() {
        br.select_tab(id)
    });
    on!(on_close_tab, |br, id| if let Ok(id) = id.parse() {
        br.close_tab(id, false)
    });
    on!(on_tab_action, |br, id, action| if let Ok(id) = id.parse() {
        br.tab_action(id, &action)
    });
    on!(on_move_tab, |br, id, index| if let Ok(id) = id.parse() {
        br.move_tab(id, index.max(0) as usize)
    });
    on!(on_restore_closed, |br, index| br
        .restore_closed_at(index.max(0) as usize));
    on!(on_select_space, |br, id| if let Ok(id) = id.parse() {
        br.switch_space(id)
    });
    on!(on_create_space, |br, name, icon, color| br
        .create_space(&name, &icon, color));
    on!(
        on_update_space,
        |br, id, name, icon, color| if let Ok(id) = id.parse() {
            br.update_space(id, &name, &icon, color)
        }
    );
    on!(on_delete_space, |br, id| if let Ok(id) = id.parse() {
        br.delete_space(id)
    });
    on!(on_cycle_space, |br, step| {
        let id = br.spaces.switch_relative(step as isize);
        br.switch_space(id)
    });
    on!(on_navigate, |br, text| {
        let engine = br.settings.search_engine.clone();
        if let Some(input) = resolve_input(&text, &engine) {
            br.load_in_current(input.url().clone())
        }
    });
    on!(on_go_back, |br| br.shortcut("back"));
    on!(on_go_forward, |br| br.shortcut("forward"));
    on!(on_reload, |br| br.shortcut("reload"));
    on!(on_stop, |br| br
        .toast("Stopping a load isn't available in Servo 0.7"));
    on!(on_toggle_bookmark, |br| br.toggle_bookmark());
    on!(on_open_internal, |br, page| {
        if page == InternalPage::None {
            br.close_internal()
        } else {
            br.open_internal(page, None)
        }
    });
    on!(on_command_changed, |br, text| br.command_changed(&text));
    on!(on_command_activate, |br, index| br
        .command_activate(index.max(0) as usize));
    on!(on_shortcut, |br, name| br.shortcut(&name));
    on!(on_history_search, |br, text| br.load_history(&text));
    on!(on_history_delete, |br, id| {
        if let Err(e) = br.store.delete_history_entry(i64::from(id)) {
            tracing::warn!(error = %e, "history delete failed");
        }
        br.load_history("")
    });
    on!(on_history_clear_range, |br, range| br
        .history_clear_range(range));
    on!(on_bookmark_delete, |br, id| {
        if let Err(e) = br.store.remove_bookmark(i64::from(id)) {
            tracing::warn!(error = %e, "bookmark delete failed");
        }
        br.load_bookmarks();
        br.refresh_toolbar()
    });
    on!(
        on_bookmark_open,
        |br, url| if let Ok(url) = Url::parse(&url) {
            br.open_tab(Some(url));
        }
    );
    on!(on_export_bookmarks, |br| br.export_bookmarks());
    on!(on_settings_changed, |br| br.settings_changed());
    on!(on_open_data_folder, |br| {
        if let Err(e) = velocity_platform_windows::reveal_folder(&br.data_folder) {
            tracing::warn!(error = %e, "could not open data folder");
        }
    });

    // The page viewport: hot paths go straight to the engine, without deferral.
    let w = ui.global::<WebviewLogic>();
    {
        let weak = b(browser);
        let window = ui.as_weak();
        w.on_resize(move |width, height| {
            let scale = window
                .upgrade()
                .map(|u| u.window().scale_factor())
                .unwrap_or(1.0);
            if let Some(shared) = weak.upgrade() {
                call(&shared, move |br| {
                    br.on_viewport_resized(width.max(1.0) as u32, height.max(1.0) as u32, scale)
                });
            }
        });
    }
    {
        let weak = b(browser);
        w.on_pointer(move |event, x, y| {
            if let Some(shared) = weak.upgrade()
                && let Ok(br) = shared.try_borrow()
            {
                br.engine.pointer(&event, x, y);
            }
        });
    }
    {
        let weak = b(browser);
        w.on_scroll(move |x, y, dx, dy| {
            if let Some(shared) = weak.upgrade()
                && let Ok(br) = shared.try_borrow()
            {
                br.engine.scroll(x, y, dx, dy);
            }
        });
    }
    {
        let weak = b(browser);
        w.on_key_event(move |event, pressed| {
            if let Some(shared) = weak.upgrade()
                && let Ok(br) = shared.try_borrow()
            {
                br.engine.key(&event, pressed);
            }
        });
    }
    {
        let weak = b(browser);
        w.on_focus_changed(move |focused| {
            if let Some(shared) = weak.upgrade()
                && let Ok(br) = shared.try_borrow()
            {
                br.engine.set_focused(focused);
            }
        });
    }

    // Window chrome.
    {
        let window = ui.as_weak();
        ui.on_minimize_window(move || {
            if let Some(u) = window.upgrade() {
                u.window().set_minimized(true);
            }
        });
    }
    {
        let window = ui.as_weak();
        ui.global::<WindowChrome>().on_start_drag(move || {
            use slint::winit_030::WinitWindowAccessor;
            if let Some(u) = window.upgrade() {
                u.window().with_winit_window(|w| {
                    if let Err(e) = w.drag_window() {
                        tracing::debug!(error = %e, "window drag refused");
                    }
                });
            }
        });
        let window = ui.as_weak();
        ui.global::<WindowChrome>().on_toggle_maximize(move || {
            if let Some(u) = window.upgrade() {
                u.window().set_maximized(!u.window().is_maximized());
            }
        });
    }
    {
        let window = ui.as_weak();
        ui.on_toggle_maximize_window(move || {
            if let Some(u) = window.upgrade() {
                let max = u.window().is_maximized();
                tracing::info!(was_maximized = max, "toggle maximize");
                u.window().set_maximized(!max);
            }
        });
    }
    {
        let weak = b(browser);
        ui.on_close_window(move || {
            tracing::info!("close requested");
            if let Some(shared) = weak.upgrade()
                && let Ok(mut br) = shared.try_borrow_mut()
            {
                br.save_session();
            }
            let _ = slint::quit_event_loop();
        });
    }
}
