use std::any::Any;
use std::sync::Arc;

use async_trait::async_trait;

use crate::diagnostics::TraceEvent;
use crate::media::DecodedImage;
use crate::project::OpenProgress;
use crate::settings::MonitorOutputTransform;

use super::render_list::RenderList;
use super::{MediaTransform, OutputColorSpace, RenderedFrame};

#[derive(Clone)]
pub struct ScopeGraph {
    pub waveform: Arc<RenderedFrame>,
    pub vectorscope: Arc<RenderedFrame>,
    pub y_histogram: Arc<RenderedFrame>,
    pub rgb_histogram: Arc<RenderedFrame>,
}

#[async_trait]
pub trait RenderBackend: Send + Sync {
    /// Run the input (source -> working space) transform once for a decoded image,
    /// applying the given geometric transform first.
    /// Returns a trace of the prepare pipeline for latency reporting.
    async fn prepare_source(
        &self,
        from: Arc<DecodedImage>,
        transform: &MediaTransform,
        progress: Option<&OpenProgress>,
    ) -> (BackendFrame, TraceEvent);

    /// Render a full size picture for monitor using passed RenderList,
    /// and returns a BackendFrame for scopes to request scope,
    /// and returns a trace event for whole render pipeline.
    async fn handle_render(
        &self,
        list: RenderList,
        option: OutputColorSpace,
        monitor_output_transform: MonitorOutputTransform,
        source: BackendFrame,
        progress: Option<&OpenProgress>,
    ) -> (BackendFrame, Arc<RenderedFrame>, TraceEvent);

    /// Render all scopes from passed BackendFrame.
    async fn handle_scope(
        &self,
        from: BackendFrame,
        width: usize,
        height: usize,
        option: OutputColorSpace,
    ) -> (ScopeGraph, TraceEvent);

    /// Use color managed pipeline to render thumbnails.
    /// If you want to rendered in lower resolution, please sampled before calling this function.
    fn render_thumbnail(
        &self,
        from: Arc<DecodedImage>,
        monitor_output_transform: MonitorOutputTransform,
    ) -> Arc<RenderedFrame>;

    /// Extract RGBA buffer from backend frame
    /// Returns (RGBA_buffer, (width, height))
    fn export_frame(&self, from: BackendFrame) -> (Vec<f32>, (usize, usize));
}

/// An opaque pointer to a frame buffer from backend.
/// The user should not do any operation instead of manage it lifecycle or pass it to the backend.
#[derive(Clone)]
pub struct BackendFrame {
    inner: Arc<dyn Any + Send + Sync>,
}

impl BackendFrame {
    pub(crate) fn new<T: Any + Send + Sync>(frame: T) -> Self {
        Self {
            inner: Arc::new(frame),
        }
    }

    pub(crate) fn downcast<T: Any + Send + Sync>(&self) -> Arc<T> {
        self.inner
            .clone()
            .downcast::<T>()
            .expect("BackendFrame contains an unexpected frame type")
    }
}
