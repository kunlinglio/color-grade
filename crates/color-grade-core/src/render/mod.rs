mod cpu_backend;
mod cpu_color_pipe;
mod cpu_kernel;
mod render_backend;
mod render_list;
mod scalar_backend;
mod transform;

pub use cpu_color_pipe::CompilerColorPipe;
pub use render_backend::{BackendFrame, RenderBackend, ScopeGraph};
pub use render_list::{BlendMode, BrightnessMask, Generator, Op, PointwiseOp, RenderList, Slot};
use serde::{Deserialize, Serialize};
pub use transform::{CropRect, MediaTransform, Rotation};

use std::sync::Arc;

use image::{ImageBuffer, ImageEncoder as _, Rgba, RgbaImage};
use rayon::ThreadPool;

use crate::color::{aces_cct, display_p3};
use crate::settings::{self, ProjectSettingsContext};

pub fn new_backend(
    thread_pool: Arc<ThreadPool>,
    settings: &ProjectSettingsContext,
) -> Arc<dyn RenderBackend> {
    match settings.resolve(|settings| &settings.backend) {
        settings::Backend::CPUBackend => Arc::new(cpu_backend::CPUBackend::new(thread_pool)),
        settings::Backend::ScalarBackend => Arc::new(scalar_backend::ScalarBackend::new()),
    }
}

/// A Frame only for UI usage.
/// Following GPUI requirement, we use bgra inside.
pub struct RenderedFrame {
    width: usize,
    height: usize,
    bgra: Vec<u8>,
}

impl RenderedFrame {
    pub(super) fn new(width: usize, height: usize) -> Self {
        let bgra = vec![0u8; width * height * 4];
        RenderedFrame {
            width,
            height,
            bgra,
        }
    }
    pub fn to_image(&self) -> RgbaImage {
        image::RgbaImage::from_raw(self.width as u32, self.height as u32, self.bgra.clone())
            .unwrap()
    }
    /// Return (width, height)
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Convert to a compressed png. This is a pretty heavy work.
    pub fn to_png_thumbnail(&self, max_width: u32, max_height: u32) -> anyhow::Result<Vec<u8>> {
        let (width, height) = (self.width as u32, self.height as u32);
        let (target_w, target_h) = {
            let scale = (max_width as f64 / width as f64)
                .min(max_height as f64 / height as f64)
                .min(1.0);
            (
                ((width as f64 * scale).round() as u32).max(1),
                ((height as f64 * scale).round() as u32).max(1),
            )
        };

        let src = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, self.bgra.as_slice())
            .expect("RenderedFrame dimensions must match its rgba buffer");
        let mut thumb = image::imageops::thumbnail(&src, target_w, target_h);
        let (thumb_w, thumb_h) = thumb.dimensions();
        for pixel in thumb.pixels_mut() {
            let [b, g, r, a] = pixel.0;
            pixel.0 = [r, g, b, a];
        }
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png).write_image(
            thumb.as_raw(),
            thumb_w,
            thumb_h,
            image::ExtendedColorType::Rgba8,
        )?;
        Ok(png)
    }

    pub fn from_png_thumbnail(bytes: &[u8]) -> anyhow::Result<Self> {
        let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)?;
        let (width, height) = (img.width() as usize, img.height() as usize);
        let mut rgba = img.into_rgba8();
        for px in rgba.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Ok(Self {
            width,
            height,
            bgra: rgba.into_raw(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderOption {
    /// Bypass all modify
    pub bypass: bool,
    pub output_color_space: OutputColorSpace,
}

impl Default for RenderOption {
    fn default() -> Self {
        Self {
            bypass: false,
            output_color_space: OutputColorSpace::DisplayP3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum OutputColorSpace {
    #[serde(rename = "acescct")]
    ACEScct,
    #[serde(rename = "display_p3")]
    DisplayP3,
}

impl OutputColorSpace {
    #[inline(always)]
    pub fn luma(self, r: f32, g: f32, b: f32) -> f32 {
        match self {
            Self::DisplayP3 => display_p3::luma(r, g, b),
            Self::ACEScct => aces_cct::luma(r, g, b),
        }
    }

    #[inline(always)]
    pub fn to_cb_cr(self, r: f32, g: f32, b: f32) -> (f32, f32) {
        match self {
            Self::DisplayP3 => display_p3::to_cb_cr(r, g, b),
            Self::ACEScct => aces_cct::to_cb_cr(r, g, b),
        }
    }

    #[inline(always)]
    pub fn from_cb_cr(self, y: f32, cb: f32, cr: f32) -> (f32, f32, f32) {
        match self {
            Self::DisplayP3 => display_p3::from_cb_cr(y, cb, cr),
            Self::ACEScct => aces_cct::from_cb_cr(y, cb, cr),
        }
    }
}
