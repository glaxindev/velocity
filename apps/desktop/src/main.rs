//! Velocity: a Windows browser built on Servo.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod browser;
mod engine;
mod timefmt;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use velocity_storage::Store;
use velocity_ui::{MainWindow, WebviewLogic};

use browser::{Browser, Shared, call};

fn main() {
    let data_root = match velocity_platform_windows::data_root() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Velocity can't find a folder for its data: {e}");
            std::process::exit(1);
        }
    };
    init_logging(&data_root);
    tracing::info!(version = env!("CARGO_PKG_VERSION"), data = %data_root.display(), "starting Velocity");

    if let Err(e) = select_backend() {
        tracing::error!(error = %e, "no GPU renderer; Velocity needs Direct3D 12");
        eprintln!("Velocity needs a Direct3D 12 capable GPU: {e}");
        std::process::exit(1);
    }

    let ui = match MainWindow::new() {
        Ok(ui) => ui,
        Err(e) => {
            tracing::error!(error = %e, "could not create the window");
            std::process::exit(1);
        }
    };

    let (store, profile_dir, site_data, store_note) = open_profile(&data_root);
    let browser: Shared = Rc::new(RefCell::new(Browser::new(&ui, store, profile_dir)));
    browser::wire(&ui, &browser);
    if let Some(note) = store_note {
        call(&browser, move |b| b.toast(note));
    }

    start_engine_on_first_frame(&ui, &browser, site_data);

    // Housekeeping: session autosave, idle-page discarding, memory readout.
    let timers = start_timers(&browser);

    if let Err(e) = ui.run() {
        tracing::error!(error = %e, "event loop failed");
    }
    tracing::info!("event loop ended");
    drop(timers);
    if let Ok(mut b) = browser.try_borrow_mut() {
        b.save_session();
    }
    drop(ui);
    drop(browser);
    tracing::info!("Velocity closed");
}

fn init_logging(data_root: &Path) {
    use tracing_subscriber::EnvFilter;
    // Only Velocity's own crates log at info; everything else only errors.
    // Servo logs request headers (cookies included) at info and page URLs
    // (search queries included) at warn, and neither may reach a plaintext
    // file.
    let filter = EnvFilter::try_from_env("VELOCITY_LOG").unwrap_or_else(|_| {
        EnvFilter::new(
            "error,velocity=info,velocity_core=info,velocity_storage=info,\
             velocity_engine_servo=info,velocity_workspaces=info,velocity_tab_manager=info,\
             velocity_platform_windows=info",
        )
    });
    let logs = velocity_platform_windows::logs_dir(data_root);
    let file = std::fs::create_dir_all(&logs)
        .ok()
        .and_then(|_| std::fs::File::create(logs.join("velocity.log")).ok());
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false);
    match file {
        Some(f) => builder
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(f))
            .init(),
        None => builder.init(),
    }
}

/// Slint must render with wgpu on Direct3D 12: that is where Servo's frames
/// are shared from ANGLE's Direct3D 11 device without a copy through the CPU.
fn select_backend() -> Result<(), slint::PlatformError> {
    use slint::wgpu_30::{WGPUConfiguration, WGPUSettings};
    let mut settings = WGPUSettings::default();
    #[cfg(target_os = "windows")]
    {
        settings.backends = slint::wgpu_30::wgpu::Backends::DX12;
    }
    slint::BackendSelector::new()
        .require_wgpu_30(WGPUConfiguration::Automatic(settings))
        .select()
}

/// Open the default profile's database; fall back to memory so the browser
/// still starts (and say so) if the file is locked or damaged.
fn open_profile(data_root: &Path) -> (Store, PathBuf, Option<PathBuf>, Option<String>) {
    let paths = velocity_platform_windows::ProfilePaths::new(data_root, "default")
        .and_then(|p| p.create_dirs().map(|_| p));
    match paths {
        Ok(p) => match Store::open(&p.database) {
            Ok(store) => (store, p.root.clone(), Some(p.site_data.clone()), None),
            Err(e) => {
                tracing::error!(error = %e, db = %p.database.display(), "database unavailable");
                let store = Store::open_in_memory()
                    .unwrap_or_else(|e| panic!("in-memory SQLite failed: {e}"));
                (
                    store,
                    p.root.clone(),
                    Some(p.site_data.clone()),
                    Some(
                        "Couldn't open your saved data. Changes this session won't be kept".into(),
                    ),
                )
            }
        },
        Err(e) => {
            tracing::error!(error = %e, "profile folder unavailable");
            let store =
                Store::open_in_memory().unwrap_or_else(|e| panic!("in-memory SQLite failed: {e}"));
            (
                store,
                data_root.to_path_buf(),
                None,
                Some(
                    "Couldn't create the profile folder. Changes this session won't be kept".into(),
                ),
            )
        }
    }
}

/// Servo renders into textures on Slint's own wgpu device, which exists only
/// once the window is about to draw.
fn start_engine_on_first_frame(ui: &MainWindow, browser: &Shared, site_data: Option<PathBuf>) {
    let started = Cell::new(false);
    let weak_ui = ui.as_weak();
    let weak = Rc::downgrade(browser);
    let site_data = RefCell::new(site_data);
    let result = ui.window().set_rendering_notifier(move |state, api| {
        if started.get() || !matches!(state, slint::RenderingState::RenderingSetup) {
            return;
        }
        started.set(true);
        let slint::GraphicsAPI::WGPU30 { device, queue, .. } = api else {
            tracing::error!("renderer is not wgpu; the web engine can't start");
            if let Some(ui) = weak_ui.upgrade() {
                ui.global::<WebviewLogic>().set_engine_message(
                    "Velocity's renderer isn't using Direct3D 12, so pages can't be shown.".into(),
                );
            }
            return;
        };
        let (device, queue) = (device.clone(), queue.clone());
        let weak = weak.clone();
        let weak_ui = weak_ui.clone();
        let storage = site_data.borrow_mut().take();
        // Leave the renderer's callback before starting Servo.
        Timer::single_shot(Duration::ZERO, move || {
            let (Some(shared), Some(ui)) = (weak.upgrade(), weak_ui.upgrade()) else {
                return;
            };
            start_engine(&ui, &shared, device, queue, storage);
        });
    });
    if let Err(e) = result {
        tracing::error!(error = %e, "could not watch the renderer");
    }
}

#[cfg(feature = "servo")]
fn start_engine(
    ui: &MainWindow,
    browser: &Shared,
    device: slint::wgpu_30::wgpu::Device,
    queue: slint::wgpu_30::wgpu::Queue,
    site_data: Option<PathBuf>,
) {
    use velocity_engine_servo::{EngineConfig, ServoEngine, Storage};
    let (viewport, dark) = match browser.try_borrow() {
        Ok(b) => (b.viewport(), b.dark()),
        Err(_) => ((1, 1), true),
    };
    let config = EngineConfig {
        storage: site_data
            .map(Storage::Persistent)
            .unwrap_or(Storage::Temporary),
        initial_size: winit::dpi::PhysicalSize::new(viewport.0, viewport.1),
        scale: ui.window().scale_factor(),
        dark,
    };
    let frame_ui = ui.as_weak();
    let on_frame = move |image: slint::Image| {
        if let Some(ui) = frame_ui.upgrade() {
            ui.global::<WebviewLogic>().set_web_content(image);
        }
    };
    let weak = Rc::downgrade(browser);
    let on_event = move |event| {
        if let Some(shared) = weak.upgrade() {
            call(&shared, move |b| b.on_engine_event(event));
        }
    };
    match ServoEngine::new(config, device, queue, on_frame, on_event) {
        Ok(engine) => {
            tracing::info!(path = engine.render_path().describe(), "Servo started");
            ui.global::<WebviewLogic>().set_engine_available(true);
            call(browser, move |b| {
                b.engine.inner = Some(engine);
                let (w, h) = b.viewport();
                b.engine.resize(w, h, b.scale());
                b.show_active();
                b.refresh_diagnostics();
            });
        }
        Err(e) => {
            tracing::error!(error = %e, "Servo failed to start");
            ui.global::<WebviewLogic>()
                .set_engine_message(format!("The web engine couldn't start: {e}").into());
        }
    }
}

#[cfg(not(feature = "servo"))]
fn start_engine(
    ui: &MainWindow,
    _browser: &Shared,
    _device: slint::wgpu_30::wgpu::Device,
    _queue: slint::wgpu_30::wgpu::Queue,
    _site_data: Option<PathBuf>,
) {
    ui.global::<WebviewLogic>().set_engine_message(
        "This build has no web engine (built without the servo feature).".into(),
    );
}

fn start_timers(browser: &Shared) -> Vec<Timer> {
    let every = |period: Duration, f: fn(&mut Browser)| {
        let t = Timer::default();
        let weak = Rc::downgrade(browser);
        t.start(TimerMode::Repeated, period, move || {
            if let Some(shared) = weak.upgrade() {
                call(&shared, f);
            }
        });
        t
    };
    vec![
        every(Duration::from_secs(5), Browser::save_session_if_dirty),
        every(Duration::from_secs(60), Browser::discard_idle),
        every(Duration::from_secs(3), Browser::tick),
    ]
}
