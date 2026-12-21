//! Velocity's Servo engine.
//!
//! One [`Servo`] instance and one GPU rendering context per window; one Servo
//! [`WebView`] per tab that has been opened. Only the active tab's webview is
//! shown, so hidden tabs keep their page state (scroll, forms, scripts) but do
//! not paint. Servo calls its delegate from inside `spin_event_loop`; those calls
//! are queued and turned into [`EngineEvent`]s afterwards, so the browser can
//! react (even by creating or closing webviews) without re-entering Servo.
//!
//! Everything here runs on the UI thread: Servo's `WebView` and `Servo` handles
//! are `!Send`.

mod input;
mod rendering;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use euclid::Scale;
use slint::wgpu_30::wgpu;
use url::Url;
use winit::dpi::PhysicalSize;

use servo::{
    CreateNewWebViewRequest, DevicePoint, DeviceVector2D, EventLoopWaker, LoadStatus, Opts,
    PixelFormat, Scroll, Servo, ServoBuilder, Theme, WebView, WebViewBuilder, WebViewDelegate,
    WebViewId,
};
use velocity_core::TabId;
use velocity_engine_api::{EngineEvent, LoadState};

pub use rendering::RenderPath;

/// Where Servo keeps cookies and site storage, or nothing for private windows.
#[derive(Clone, Debug)]
pub enum Storage {
    Persistent(PathBuf),
    Temporary,
}

/// Engine version string for the About page.
pub fn engine_version() -> String {
    "Servo 0.7.0".to_string()
}

/// Wakes the Slint event loop when Servo has work; coalesced via the channel.
#[derive(Clone)]
struct Waker(async_channel::Sender<()>);

impl EventLoopWaker for Waker {
    fn wake(&self) {
        // A full channel already has a wake-up pending.
        let _ = self.0.try_send(());
    }

    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
}

/// What a delegate callback asked for, handled after `spin_event_loop` returns.
enum Pending {
    Event(EngineEvent),
    NewWebView {
        opener: TabId,
        request: CreateNewWebViewRequest,
    },
    Frame(WebViewId),
}

struct Inner {
    servo: Servo,
    renderer: Box<dyn rendering::ServoRenderingAdapter>,
    delegate: RefCell<Option<Rc<Delegate>>>,
    views: RefCell<HashMap<TabId, WebView>>,
    tab_of: RefCell<HashMap<WebViewId, TabId>>,
    active: Cell<Option<TabId>>,
    size: Cell<PhysicalSize<u32>>,
    scale: Cell<f32>,
    dark: Cell<bool>,
    pending: RefCell<VecDeque<Pending>>,
    stats: FrameStats,
    /// Wakes our own spin loop: Servo queues input (scrolls above all) and
    /// only applies it in `spin_event_loop`, which nothing else would call.
    waker: Waker,
    on_event: RefCell<Box<dyn FnMut(EngineEvent)>>,
    on_frame: Box<dyn Fn(slint::Image)>,
}

/// The browser's handle to Servo. Cheap to clone.
#[derive(Clone)]
pub struct ServoEngine {
    inner: Rc<Inner>,
}

struct Delegate {
    engine: Weak<Inner>,
}

impl Delegate {
    fn tab(&self, webview: &WebView) -> Option<TabId> {
        self.engine
            .upgrade()
            .and_then(|e| e.tab_of.borrow().get(&webview.id()).copied())
    }

    fn push(&self, item: Pending) {
        if let Some(e) = self.engine.upgrade() {
            e.pending.borrow_mut().push_back(item);
        }
    }

    fn event(&self, webview: &WebView, make: impl FnOnce(TabId) -> EngineEvent) {
        if let Some(tab) = self.tab(webview) {
            self.push(Pending::Event(make(tab)));
        }
    }
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        if let Some(e) = self.engine.upgrade() {
            e.stats.notified();
        }
        self.push(Pending::Frame(webview.id()));
    }

    fn notify_url_changed(&self, webview: WebView, url: Url) {
        self.event(&webview, |tab| EngineEvent::UrlChanged { tab, url });
    }

    fn notify_page_title_changed(&self, webview: WebView, title: Option<String>) {
        self.event(&webview, |tab| EngineEvent::TitleChanged { tab, title });
    }

    fn notify_status_text_changed(&self, webview: WebView, status: Option<String>) {
        self.event(&webview, |tab| EngineEvent::StatusText {
            tab,
            text: status,
        });
    }

    fn notify_load_status_changed(&self, webview: WebView, status: LoadStatus) {
        let state = match status {
            LoadStatus::Started => LoadState::Started,
            LoadStatus::HeadParsed => LoadState::HeadParsed,
            LoadStatus::Complete => LoadState::Complete,
        };
        self.event(&webview, |tab| EngineEvent::LoadStateChanged { tab, state });
    }

    fn notify_history_changed(&self, webview: WebView, entries: Vec<Url>, current: usize) {
        let can_go_back = current > 0;
        let can_go_forward = current + 1 < entries.len();
        self.event(&webview, |tab| EngineEvent::HistoryChanged {
            tab,
            can_go_back,
            can_go_forward,
        });
    }

    fn notify_favicon_changed(&self, webview: WebView) {
        let Some(tab) = self.tab(&webview) else {
            return;
        };
        let Some(image) = webview.favicon() else {
            return;
        };
        if let Some(rgba) = to_rgba(image.format, image.data(), image.width, image.height) {
            let (width, height) = (image.width, image.height);
            self.push(Pending::Event(EngineEvent::FaviconChanged {
                tab,
                width,
                height,
                rgba,
            }));
        }
    }

    fn notify_fullscreen_state_changed(&self, webview: WebView, on: bool) {
        self.event(&webview, |tab| EngineEvent::Fullscreen { tab, on });
    }

    fn notify_closed(&self, webview: WebView) {
        self.event(&webview, |tab| EngineEvent::CloseRequested { tab });
    }

    fn notify_crashed(&self, webview: WebView, reason: String, _backtrace: Option<String>) {
        self.event(&webview, |tab| EngineEvent::Crashed { tab, reason });
    }

    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        if let Some(opener) = self.tab(&parent) {
            self.push(Pending::NewWebView { opener, request });
        }
    }
}

fn to_rgba(format: PixelFormat, data: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let n = (w as usize).checked_mul(h as usize)?;
    let out = match format {
        PixelFormat::RGBA8 => data.get(..n * 4)?.to_vec(),
        PixelFormat::BGRA8 => data
            .get(..n * 4)?
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0], p[3]])
            .collect(),
        PixelFormat::RGB8 => data
            .get(..n * 3)?
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        PixelFormat::K8 => data
            .get(..n)?
            .iter()
            .flat_map(|&k| [k, k, k, 255])
            .collect(),
        PixelFormat::KA8 => data
            .get(..n * 2)?
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
    };
    Some(out)
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("could not create Servo's rendering context: {0}")]
    Rendering(String),
}

pub struct EngineConfig {
    pub storage: Storage,
    pub initial_size: PhysicalSize<u32>,
    pub scale: f32,
    pub dark: bool,
}

impl ServoEngine {
    /// Start Servo, rendering on the given wgpu device (Slint's).
    /// `on_frame` receives each painted frame of the active tab; `on_event`
    /// receives everything else.
    pub fn new(
        config: EngineConfig,
        device: wgpu::Device,
        queue: wgpu::Queue,
        on_frame: impl Fn(slint::Image) + 'static,
        on_event: impl FnMut(EngineEvent) + 'static,
    ) -> Result<Self, EngineError> {
        let size = PhysicalSize::new(
            config.initial_size.width.max(1),
            config.initial_size.height.max(1),
        );
        let renderer = rendering::create_rendering_adapter(device, queue, size)
            .map_err(EngineError::Rendering)?;

        let (wake_tx, wake_rx) = async_channel::bounded::<()>(1);
        let mut opts = Opts::default();
        match &config.storage {
            Storage::Persistent(dir) => {
                if let Err(e) = std::fs::create_dir_all(dir) {
                    tracing::warn!(error = %e, dir = %dir.display(), "could not create site-data folder");
                }
                opts.config_dir = Some(dir.clone());
            }
            Storage::Temporary => opts.temporary_storage = true,
        }
        let servo = ServoBuilder::default()
            .opts(opts)
            .preferences(preferences())
            .event_loop_waker(Box::new(Waker(wake_tx.clone())))
            .build();

        let inner = Rc::new(Inner {
            servo,
            renderer,
            delegate: RefCell::new(None),
            views: RefCell::new(HashMap::new()),
            tab_of: RefCell::new(HashMap::new()),
            active: Cell::new(None),
            size: Cell::new(size),
            scale: Cell::new(config.scale),
            dark: Cell::new(config.dark),
            pending: RefCell::new(VecDeque::new()),
            stats: FrameStats::default(),
            waker: Waker(wake_tx),
            on_event: RefCell::new(Box::new(on_event)),
            on_frame: Box::new(on_frame),
        });
        *inner.delegate.borrow_mut() = Some(Rc::new(Delegate {
            engine: Rc::downgrade(&inner),
        }));

        // Drive Servo whenever it wakes us, from Slint's event loop.
        let weak = Rc::downgrade(&inner);
        let spawned = slint::spawn_local(async move {
            while wake_rx.recv().await.is_ok() {
                let Some(inner) = weak.upgrade() else { break };
                ServoEngine { inner }.spin();
            }
        });
        if let Err(e) = spawned {
            tracing::error!(error = %e, "could not schedule Servo's event loop");
        }

        Ok(Self { inner })
    }

    pub fn render_path(&self) -> RenderPath {
        self.inner.renderer.path()
    }

    fn delegate(&self) -> Option<Rc<Delegate>> {
        self.inner.delegate.borrow().clone()
    }

    /// Let Servo process its messages, then deliver what its delegate reported.
    pub fn spin(&self) {
        self.inner.servo.spin_event_loop();
        loop {
            let next = self.inner.pending.borrow_mut().pop_front();
            let Some(item) = next else { break };
            match item {
                Pending::Frame(id) => self.paint_if_active(id),
                Pending::Event(e) => (self.inner.on_event.borrow_mut())(e),
                Pending::NewWebView { opener, request } => self.adopt_new_webview(opener, request),
            }
        }
    }

    fn paint_if_active(&self, id: WebViewId) {
        let Some(active) = self.inner.active.get() else {
            return;
        };
        let view = self.inner.views.borrow().get(&active).cloned();
        if let Some(view) = view.filter(|v| v.id() == id) {
            let started = std::time::Instant::now();
            view.paint();
            let painted = started.elapsed();
            if let Some(frame) = self.inner.renderer.current_frame() {
                (self.inner.on_frame)(frame);
            }
            self.inner.stats.record(painted, started.elapsed());
            (self.inner.on_event.borrow_mut())(EngineEvent::FrameReady { tab: active });
        }
    }

    /// `window.open` and target=_blank: Servo needs the new webview created
    /// now; it becomes a tab whose id the browser learns from the event.
    fn adopt_new_webview(&self, opener: TabId, request: CreateNewWebViewRequest) {
        let Some(delegate) = self.delegate() else {
            return;
        };
        let tab = TabId::new();
        let view = request
            .builder(self.inner.renderer.rendering_context())
            .delegate(delegate)
            .hidpi_scale_factor(Scale::new(self.inner.scale.get()))
            .build();
        self.register(tab, view);
        (self.inner.on_event.borrow_mut())(EngineEvent::NewTabRequested {
            opener,
            tab,
            foreground: true,
        });
    }

    fn register(&self, tab: TabId, view: WebView) {
        view.resize(self.inner.size.get());
        view.notify_theme_change(if self.inner.dark.get() {
            Theme::Dark
        } else {
            Theme::Light
        });
        view.hide();
        self.inner.tab_of.borrow_mut().insert(view.id(), tab);
        self.inner.views.borrow_mut().insert(tab, view);
    }

    pub fn has_page(&self, tab: TabId) -> bool {
        self.inner.views.borrow().contains_key(&tab)
    }

    /// Create the page for `tab` and start loading `url`.
    pub fn create(&self, tab: TabId, url: Url) {
        if self.has_page(tab) {
            self.load(tab, url);
            return;
        }
        let Some(delegate) = self.delegate() else {
            return;
        };
        let view = WebViewBuilder::new(&self.inner.servo, self.inner.renderer.rendering_context())
            .url(url)
            .delegate(delegate)
            .hidpi_scale_factor(Scale::new(self.inner.scale.get()))
            .build();
        self.register(tab, view);
    }

    fn view(&self, tab: TabId) -> Option<WebView> {
        self.inner.views.borrow().get(&tab).cloned()
    }

    pub fn load(&self, tab: TabId, url: Url) {
        if let Some(v) = self.view(tab) {
            v.load(url);
        }
    }

    pub fn reload(&self, tab: TabId) {
        if let Some(v) = self.view(tab) {
            v.reload();
        }
    }

    pub fn go_back(&self, tab: TabId) {
        if let Some(v) = self.view(tab).filter(|v| v.can_go_back()) {
            v.go_back(1);
        }
    }

    pub fn go_forward(&self, tab: TabId) {
        if let Some(v) = self.view(tab).filter(|v| v.can_go_forward()) {
            v.go_forward(1);
        }
    }

    /// Make `tab` the painting, focused page; hide the previous one.
    pub fn show(&self, tab: Option<TabId>) {
        let previous = self.inner.active.replace(tab);
        if previous == tab {
            if let Some(v) = tab.and_then(|t| self.view(t)) {
                v.show();
            }
            return;
        }
        if let Some(v) = previous.and_then(|t| self.view(t)) {
            v.set_focused(false);
            v.hide();
        }
        if let Some(v) = tab.and_then(|t| self.view(t)) {
            v.resize(self.inner.size.get());
            v.show();
            v.set_focused(true);
            v.paint();
            if let Some(frame) = self.inner.renderer.current_frame() {
                (self.inner.on_frame)(frame);
            }
        }
    }

    /// Release a tab's page (closed or discarded). Dropping the last handle
    /// closes the webview in Servo.
    pub fn destroy(&self, tab: TabId) {
        if let Some(view) = self.inner.views.borrow_mut().remove(&tab) {
            self.inner.tab_of.borrow_mut().remove(&view.id());
            if self.inner.active.get() == Some(tab) {
                self.inner.active.set(None);
            }
        }
    }

    pub fn page_count(&self) -> usize {
        self.inner.views.borrow().len()
    }

    pub fn resize(&self, width: u32, height: u32, scale: f32) {
        let size = PhysicalSize::new(width.max(1), height.max(1));
        self.inner.size.set(size);
        let scale_changed = (self.inner.scale.get() - scale).abs() > f32::EPSILON;
        self.inner.scale.set(scale);
        if let Some(v) = self.inner.active.get().and_then(|t| self.view(t)) {
            if scale_changed {
                v.set_hidpi_scale_factor(Scale::new(scale));
            }
            v.resize(size);
            self.inner.waker.wake();
        }
    }

    pub fn set_dark(&self, dark: bool) {
        self.inner.dark.set(dark);
        let theme = if dark { Theme::Dark } else { Theme::Light };
        for v in self.inner.views.borrow().values() {
            v.notify_theme_change(theme);
        }
    }

    fn active_view(&self) -> Option<WebView> {
        self.inner.active.get().and_then(|t| self.view(t))
    }

    pub fn pointer(&self, event: &slint::language::PointerEvent, x: f32, y: f32) {
        if let Some(v) = self.active_view() {
            let point = DevicePoint::new(x, y);
            v.notify_input_event(input::pointer_event(event, point.into()));
            self.inner.waker.wake();
        }
    }

    pub fn scroll(&self, x: f32, y: f32, dx: f32, dy: f32) {
        if let Some(v) = self.active_view() {
            let scale = self.inner.scale.get();
            // Slint reports logical deltas with "content moves down" positive;
            // Servo wants device pixels with "reveal content below" positive.
            let delta = -DeviceVector2D::new(dx * scale, dy * scale);
            self.inner.stats.scrolled();
            v.notify_scroll_event(Scroll::Delta(delta.into()), DevicePoint::new(x, y).into());
            self.inner.waker.wake();
        }
    }

    pub fn key(&self, event: &slint::language::KeyEvent, pressed: bool) {
        if let Some(v) = self.active_view() {
            v.notify_input_event(input::key_event(event, pressed));
            self.inner.waker.wake();
        }
    }

    pub fn set_focused(&self, focused: bool) {
        if let Some(v) = self.active_view() {
            v.set_focused(focused);
        }
    }
}

/// Servo's defaults, with the features it implements but ships switched off
/// turned on (sites such as Google lay out with container queries and lazy-load
/// with IntersectionObserver), and the devices a desktop browser tab never
/// uses turned off (gamepad polling, WebXR).
fn preferences() -> servo::Preferences {
    let mut p = servo::Preferences::default();
    p.layout_container_queries_enabled = true;
    p.layout_columns_enabled = true;
    p.dom_intersection_observer_enabled = true;
    p.dom_fontface_enabled = true;
    p.dom_gamepad_enabled = false;
    p.dom_webxr_enabled = false;
    p
}

/// Frame timings, logged at debug level for every two seconds that had
/// frames (`VELOCITY_LOG=velocity_engine_servo=debug`).
#[derive(Default)]
struct FrameStats {
    frames: Cell<u32>,
    notified: Cell<u32>,
    scrolls: Cell<u32>,
    paint: Cell<std::time::Duration>,
    total: Cell<std::time::Duration>,
    window_start: Cell<Option<std::time::Instant>>,
}

impl FrameStats {
    fn start(&self) -> std::time::Instant {
        self.window_start.get().unwrap_or_else(|| {
            let now = std::time::Instant::now();
            self.window_start.set(Some(now));
            now
        })
    }

    fn notified(&self) {
        self.start();
        self.notified.set(self.notified.get() + 1);
    }

    fn scrolled(&self) {
        self.start();
        self.scrolls.set(self.scrolls.get() + 1);
    }

    fn record(&self, paint: std::time::Duration, total: std::time::Duration) {
        let start = self.start();
        self.frames.set(self.frames.get() + 1);
        self.paint.set(self.paint.get() + paint);
        self.total.set(self.total.get() + total);
        let secs = start.elapsed().as_secs_f64();
        if secs >= 2.0 {
            let n = f64::from(self.frames.get().max(1));
            tracing::debug!(
                fps = format!("{:.1}", f64::from(self.frames.get()) / secs),
                notified = self.notified.get(),
                scroll_events = self.scrolls.get(),
                paint_ms = format!("{:.2}", self.paint.get().as_secs_f64() * 1000.0 / n),
                frame_ms = format!("{:.2}", self.total.get().as_secs_f64() * 1000.0 / n),
                "frames"
            );
            self.frames.set(0);
            self.notified.set(0);
            self.scrolls.set(0);
            self.paint.set(Default::default());
            self.total.set(Default::default());
            self.window_start.set(None);
        }
    }
}
