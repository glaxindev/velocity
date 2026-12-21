//! Getting Servo's frames into Slint.
//!
//! On Windows, Servo renders with OpenGL ES through ANGLE (Direct3D 11). Each
//! frame is blitted into a D3D11 texture shared by NT handle with the Direct3D 12
//! device Slint's wgpu renderer uses, so the page never leaves the GPU. Adapted
//! from Slint's MIT-licensed Servo example (examples/servo, SixtyFPS GmbH).
//!
//! Elsewhere, and on Windows if the GPU path cannot start, Servo's software
//! context is read back into a CPU image.

#[cfg(target_os = "windows")]
mod directx;
#[cfg(target_os = "windows")]
mod gpu_rendering_context;
mod servo_rendering_adapter;
#[cfg(target_os = "windows")]
mod surfman_context;

pub use servo_rendering_adapter::{RenderPath, ServoRenderingAdapter, create_rendering_adapter};
