//! The boundary between Velocity's browser core and a web engine.
//!
//! The core speaks in [`TabId`]s, URLs and these enums; an engine implementation
//! (`velocity-engine-servo`) owns the engine's own objects and threads. Nothing
//! here mentions Servo, Slint or any GPU type.

use url::Url;
use velocity_core::TabId;

/// Page load progress, as the toolbar shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadState {
    Started,
    HeadParsed,
    Complete,
}

/// Something the engine tells the browser about a tab's page.
#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    UrlChanged {
        tab: TabId,
        url: Url,
    },
    TitleChanged {
        tab: TabId,
        title: Option<String>,
    },
    LoadStateChanged {
        tab: TabId,
        state: LoadState,
    },
    HistoryChanged {
        tab: TabId,
        can_go_back: bool,
        can_go_forward: bool,
    },
    /// The page's favicon as straight RGBA8 pixels.
    FaviconChanged {
        tab: TabId,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    /// A link or `window.open` opened a new page. The engine has already
    /// created it under `tab`; the browser adds a tab record for it.
    NewTabRequested {
        opener: TabId,
        tab: TabId,
        foreground: bool,
    },
    /// The page asked to close itself (`window.close`).
    CloseRequested {
        tab: TabId,
    },
    /// Status text for a hovered link, or `None` to hide it.
    StatusText {
        tab: TabId,
        text: Option<String>,
    },
    /// The page entered or left fullscreen.
    Fullscreen {
        tab: TabId,
        on: bool,
    },
    /// The page crashed; the tab should offer a reload.
    Crashed {
        tab: TabId,
        reason: String,
    },
    /// The visible page painted a new frame.
    FrameReady {
        tab: TabId,
    },
}

/// What the browser asks the engine to do.
#[derive(Clone, Debug, PartialEq)]
pub enum EngineCommand {
    /// Create the page for a tab (lazily, when first shown) and load `url`.
    Create {
        tab: TabId,
        url: Url,
    },
    Load {
        tab: TabId,
        url: Url,
    },
    Reload {
        tab: TabId,
    },
    Stop {
        tab: TabId,
    },
    GoBack {
        tab: TabId,
    },
    GoForward {
        tab: TabId,
    },
    /// Make this tab's page the one that paints and receives input.
    Show {
        tab: TabId,
    },
    /// Stop painting a page that stays loaded.
    Hide {
        tab: TabId,
    },
    /// Release the page entirely (closed or discarded tab).
    Destroy {
        tab: TabId,
    },
    SetMuted {
        tab: TabId,
        muted: bool,
    },
    SetDarkMode {
        dark: bool,
    },
    /// The viewport changed size, in physical pixels.
    Resize {
        width: u32,
        height: u32,
        scale: f32,
    },
}

/// How every engine is driven. Calls happen on the UI thread; implementations
/// that need other threads arrange that themselves.
pub trait BrowserEngine {
    fn execute(&self, command: EngineCommand);
    /// Engine name and version for the About page.
    fn version(&self) -> String;
}
