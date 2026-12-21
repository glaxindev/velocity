//! The web engine as the browser sees it: Servo when built with the `servo`
//! feature, otherwise an absent engine (UI development builds).

use url::Url;
use velocity_core::TabId;

#[cfg(feature = "servo")]
pub use velocity_engine_servo::ServoEngine as Inner;

#[derive(Clone, Default)]
pub struct Engine {
    #[cfg(feature = "servo")]
    pub inner: Option<Inner>,
}

macro_rules! forward {
    ($self:ident, |$e:ident| $body:expr) => {{
        #[cfg(feature = "servo")]
        if let Some($e) = &$self.inner {
            $body;
        }
    }};
}

#[allow(unused_variables)]
impl Engine {
    pub fn available(&self) -> bool {
        #[cfg(feature = "servo")]
        return self.inner.is_some();
        #[cfg(not(feature = "servo"))]
        false
    }

    pub fn has_page(&self, tab: TabId) -> bool {
        #[cfg(feature = "servo")]
        return self.inner.as_ref().is_some_and(|e| e.has_page(tab));
        #[cfg(not(feature = "servo"))]
        false
    }

    pub fn page_count(&self) -> usize {
        #[cfg(feature = "servo")]
        return self.inner.as_ref().map_or(0, |e| e.page_count());
        #[cfg(not(feature = "servo"))]
        0
    }

    pub fn create(&self, tab: TabId, url: Url) {
        forward!(self, |e| e.create(tab, url))
    }
    pub fn load(&self, tab: TabId, url: Url) {
        forward!(self, |e| e.load(tab, url))
    }
    pub fn reload(&self, tab: TabId) {
        forward!(self, |e| e.reload(tab))
    }
    pub fn go_back(&self, tab: TabId) {
        forward!(self, |e| e.go_back(tab))
    }
    pub fn go_forward(&self, tab: TabId) {
        forward!(self, |e| e.go_forward(tab))
    }
    pub fn show(&self, tab: Option<TabId>) {
        forward!(self, |e| e.show(tab))
    }
    pub fn destroy(&self, tab: TabId) {
        forward!(self, |e| e.destroy(tab))
    }
    pub fn set_dark(&self, dark: bool) {
        forward!(self, |e| e.set_dark(dark))
    }

    pub fn version(&self) -> String {
        #[cfg(feature = "servo")]
        return velocity_engine_servo::engine_version();
        #[cfg(not(feature = "servo"))]
        "None (built without the servo feature)".into()
    }

    pub fn render_path(&self) -> String {
        #[cfg(feature = "servo")]
        if let Some(e) = &self.inner {
            return e.render_path().describe().to_string();
        }
        "Not started".into()
    }
}

/// Input and viewport forwarding (hot paths; no-ops without an engine).
#[allow(unused_variables)]
impl Engine {
    pub fn resize(&self, width: u32, height: u32, scale: f32) {
        forward!(self, |e| e.resize(width, height, scale))
    }
    pub fn pointer(&self, event: &slint::language::PointerEvent, x: f32, y: f32) {
        forward!(self, |e| e.pointer(event, x, y))
    }
    pub fn scroll(&self, x: f32, y: f32, dx: f32, dy: f32) {
        forward!(self, |e| e.scroll(x, y, dx, dy))
    }
    pub fn key(&self, event: &slint::language::KeyEvent, pressed: bool) {
        forward!(self, |e| e.key(event, pressed))
    }
    pub fn set_focused(&self, focused: bool) {
        forward!(self, |e| e.set_focused(focused))
    }
}
