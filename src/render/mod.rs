mod aces_cct;
mod cie;
mod compile_time;
mod cpu_backend;
mod cpu_color_pipe;
mod cpu_kernel;
mod display_p3;
mod la;
mod render_backend;
mod render_list;
mod scalar_backend;
mod scheduler;

pub use aces_cct::{ACES_WHITE_POINT, white_balance_matrix};
pub use cie::{PLANCKIAN_MAX_CCT, PLANCKIAN_MIN_CCT};
pub use cpu_color_pipe::CompilerColorPipe;
pub use render_backend::{BackendFrame, RenderBackend, ScopeGraph};
pub use render_list::{BlendMode, Generator, Op, PointwiseOp, RenderList, Slot};
pub use scheduler::{FrameStream, Scheduler};

use std::sync::Arc;

use image::RgbaImage;
use rayon::ThreadPool;

pub fn new_backend(thread_pool: Arc<ThreadPool>) -> Arc<dyn RenderBackend> {
    if cfg!(feature = "backend-scalar") {
        let _ = thread_pool;
        Arc::new(scalar_backend::ScalarBackend::new())
    } else {
        Arc::new(cpu_backend::CPUBackend::new(thread_pool))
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
