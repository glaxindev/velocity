// Adapted from Slint's Servo example. Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: MIT

use std::rc::Rc;

use euclid::Point2D;
use slint::wgpu_30::wgpu;
use slint::{Image, SharedPixelBuffer};
use winit::dpi::PhysicalSize;

use servo::{DeviceIntRect, RenderingContext, SoftwareRenderingContext};

/// How frames travel from Servo to the window, for the About page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderPath {
    /// GPU only: ANGLE D3D11 texture shared with wgpu's D3D12 device.
    SharedD3D11ToD3D12,
    /// Software rendering, read back to the CPU every frame.
    Software,
}

impl RenderPath {
    pub fn describe(self) -> &'static str {
        match self {
            RenderPath::SharedD3D11ToD3D12 => {
                "GPU: ANGLE (Direct3D 11) texture shared with Direct3D 12, no copies through the CPU"
            }
            RenderPath::Software => "Software rendering, copied through the CPU each frame",
        }
    }
}

pub trait ServoRenderingAdapter {
    /// The latest frame as a Slint image, or `None` if it could not be produced.
    fn current_frame(&self) -> Option<Image>;
    fn rendering_context(&self) -> Rc<dyn RenderingContext>;
    fn path(&self) -> RenderPath;
}

/// The GPU path where available, else software. `VELOCITY_FORCE_SOFTWARE`
/// forces software (for comparing paths and for broken drivers).
#[allow(unused_variables)]
pub fn create_rendering_adapter(
    device: wgpu::Device,
    queue: wgpu::Queue,
    size: PhysicalSize<u32>,
) -> Result<Box<dyn ServoRenderingAdapter>, String> {
    #[cfg(target_os = "windows")]
    if std::env::var_os("VELOCITY_FORCE_SOFTWARE").is_none() {
        match super::gpu_rendering_context::GPURenderingContext::new(size, &device) {
            Ok(ctx) => {
                tracing::info!("Servo rendering: shared D3D11 -> D3D12 texture (GPU only)");
                return Ok(Box::new(GpuAdapter {
                    device,
                    rendering_context: Rc::new(ctx),
                }));
            }
            Err(e) => {
                tracing::warn!(error = ?e, "GPU rendering context failed; falling back to software")
            }
        }
    }
    let ctx = SoftwareRenderingContext::new(size)
        .map_err(|e| format!("software rendering context: {e:?}"))?;
    tracing::info!("Servo rendering: software");
    Ok(Box::new(SoftwareAdapter {
        rendering_context: Rc::new(ctx),
    }))
}

#[cfg(target_os = "windows")]
struct GpuAdapter {
    device: wgpu::Device,
    rendering_context: Rc<super::gpu_rendering_context::GPURenderingContext>,
}

#[cfg(target_os = "windows")]
impl ServoRenderingAdapter for GpuAdapter {
    fn current_frame(&self) -> Option<Image> {
        match self
            .rendering_context
            .get_wgpu_texture_from_directx(&self.device)
        {
            Ok(texture) => Image::try_from(texture).ok(),
            Err(e) => {
                tracing::error!(error = %e, "could not share Servo's frame with wgpu");
                None
            }
        }
    }

    fn rendering_context(&self) -> Rc<dyn RenderingContext> {
        self.rendering_context.clone()
    }

    fn path(&self) -> RenderPath {
        RenderPath::SharedD3D11ToD3D12
    }
}

struct SoftwareAdapter {
    rendering_context: Rc<SoftwareRenderingContext>,
}

impl ServoRenderingAdapter for SoftwareAdapter {
    fn current_frame(&self) -> Option<Image> {
        let size = self.rendering_context.size2d().to_i32();
        let rect = DeviceIntRect::from_origin_and_size(Point2D::origin(), size);
        let buffer = self.rendering_context.read_to_image(rect)?;
        let (w, h) = buffer.dimensions();
        let pixels = SharedPixelBuffer::clone_from_slice(&buffer.into_raw(), w, h);
        Some(Image::from_rgba8(pixels))
    }

    fn rendering_context(&self) -> Rc<dyn RenderingContext> {
        self.rendering_context.clone()
    }

    fn path(&self) -> RenderPath {
        RenderPath::Software
    }
}
