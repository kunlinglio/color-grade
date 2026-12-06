mod cpu_backend;
mod cpu_color_pipe;
mod cpu_kernel;
mod render_backend;
mod render_list;
mod scalar_backend;
mod scheduler;
mod transform;

pub use cpu_color_pipe::CompilerColorPipe;
pub use render_backend::{BackendFrame, RenderBackend, ScopeGraph};
pub use render_list::{BlendMode, BrightnessMask, Generator, Op, PointwiseOp, RenderList, Slot};
pub use scheduler::{FrameStream, Scheduler};
pub use transform::{CropRect, MediaTransform, Rotation};

use std::sync::Arc;

use image::RgbaImage;
use rayon::ThreadPool;

use crate::settings;

pub fn new_backend(thread_pool: Arc<ThreadPool>) -> Arc<dyn RenderBackend> {
    match settings::get_settings().backend {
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
}
