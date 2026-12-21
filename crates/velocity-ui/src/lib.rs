//! Velocity's interface, written in Slint (`ui/*.slint`) and compiled at build time.
//!
//! The Rust side fills `AppState` and `WebviewLogic` and handles their callbacks;
//! see `apps/desktop/src/controller.rs`.

slint::include_modules!();
