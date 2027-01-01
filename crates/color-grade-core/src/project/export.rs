use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::task::{Context, Poll, ready};

use anyhow::Context as _;
use futures::Stream;
use futures::stream::{self, StreamExt as _};
use image::buffer::ConvertBuffer;
use image::{ImageBuffer, ImageEncoder as _, RgbImage, Rgba, RgbaImage};
use uuid::Uuid;

use color_grade_executor::{Task, ThreadPool, yield_now};

use crate::color::{aces_cct, display_p3};
use crate::diagnostics::TraceEvent;
use crate::media::{DecodedImage, Media};
use crate::path::AbsolutePath;
use crate::render::{CPUColorPipeline, OutputColorSpace, RenderBackend, RenderList, new_backend};
use crate::settings;
use crate::task::{Progress, ProgressNotifier};

use super::{SessionSnapshot, Workflow};

#[derive(Debug)]
pub struct ExportMediaResult {
    /// Position of this media in the submitted batch.
    pub index: usize,
    pub result: anyhow::Result<AbsolutePath>,
}

#[derive(Clone)]
pub struct ExportOptions {
    pub backend: settings::Backend,
    pub format: ExportFormat,
    pub folder: PathBuf,
    pub overwrite: bool,
}

#[derive(Clone)]
pub enum ExportFormat {
    JPEG {
        /// 1..=100
        qualtiy: u8,
    },
    PNG {
        precision: PNGPrecision,
    },
}

impl ExportFormat {
    pub fn default_jpeg() -> Self {
        Self::JPEG { qualtiy: 90 }
    }

    pub fn default_png() -> Self {
        Self::PNG {
            precision: PNGPrecision::RGBA8,
        }
    }

    fn extension(&self) -> &'static str {
        match self {
            Self::JPEG { .. } => "jpg",
            Self::PNG { .. } => "png",
        }
    }
}

impl Default for ExportFormat {
    fn default() -> Self {
        Self::default_jpeg()
    }
}

#[derive(Clone)]
pub enum PNGPrecision {
    RGBA8,
    RGBA16,
}

pub struct ExportTask {
    background_task: Option<Task<()>>,
    results: Pin<Box<async_channel::Receiver<ExportMediaResult>>>,
}

impl ExportTask {
    pub(super) fn new(
        thread_pool: Arc<ThreadPool>,
        medias: Vec<(Arc<Media>, anyhow::Result<SessionSnapshot>)>,
        options: ExportOptions,
        default_color_space: OutputColorSpace,
        progress: Arc<ExportProgress>,
    ) -> Self {
        let (result_tx, result_rx) = async_channel::unbounded();
        let task = thread_pool.clone().spawn(async move {
            // TODO: make this trace begin and end in the ui's side
            let mut trace = TraceEvent::new("Export task");
            let folder = &options.folder;
            let folder_error = match fs::create_dir_all(folder) {
                Ok(()) if folder.is_dir() => None,
                Ok(()) => Some(format!("{} is not a directory", folder.display())),
                Err(e) => Some(format!(
                    "Failed to create export folder {}: {e}",
                    folder.display()
                )),
            };
            let backend = new_backend(thread_pool.clone(), &options.backend);
            let options = Arc::new(options);
            let source_paths: Arc<HashSet<_>> =
                Arc::new(medias.iter().map(|(media, _)| media.path.clone()).collect());
            let max_concurrency = thread_pool.num_threads().max(1);
            let mut events = stream::iter(medias.into_iter().enumerate())
                .map(|(index, (media, snapshot))| {
                    let backend = backend.clone();
                    let pool = thread_pool.clone();
                    let options = options.clone();
                    let source_paths = source_paths.clone();
                    let folder_error = folder_error.clone();
                    let progress = progress.clone();
                    let result_tx = result_tx.clone();
                    thread_pool.spawn(async move {
                        let result = async {
                            let snapshot = snapshot?;
                            if let Some(message) = &folder_error {
                                return Err(anyhow::anyhow!("{message}"));
                            }
                            Self::render_media(
                                &media,
                                snapshot,
                                &backend,
                                &pool,
                                &options,
                                default_color_space,
                                &source_paths,
                            )
                            .await
                        }
                        .await;
                        progress.finish_one();
                        let (result, event) = match result {
                            Ok((path, event)) => (Ok(path), Some(event)),
                            Err(error) => (Err(error), None),
                        };
                        let _ = result_tx.try_send(ExportMediaResult { index, result });
                        event
                    })
                })
                .buffer_unordered(max_concurrency);
            while let Some(event) = events.next().await {
                if let Some(event) = event {
                    trace.mark_with_event("Export one", event);
                }
            }
            trace.mark("Finish export all");
            trace.print();
        });
        ExportTask {
            background_task: Some(task),
            results: Box::pin(result_rx),
        }
    }

    async fn render_media(
        media: &Arc<Media>,
        snapshot: SessionSnapshot,
        backend: &Arc<dyn RenderBackend>,
        thread_pool: &Arc<ThreadPool>,
        options: &ExportOptions,
        default_color_space: OutputColorSpace,
        source_paths: &HashSet<AbsolutePath>,
    ) -> anyhow::Result<(AbsolutePath, TraceEvent)> {
        let format = &options.format;
        let name = media
            .path
            .file_name()
            .context("Media path has no file name")?;
        let export_path = options.folder.join(name).with_extension(format.extension());
        let mut trace = TraceEvent::new("Export media");
        // Step 1 & 2: decode and prepare source
        let source = {
            let decoded = Arc::new(DecodedImage::decode_from(&media, snapshot.decode)?);
            trace.mark("decode");
            yield_now().await;
            let transform = snapshot.transform;
            let (source, event) = backend.prepare_source(decoded, &transform, None).await;
            trace.mark_with_event("Prepare Source", event);
            source
        };
        // Step 3: render
        let color_space = snapshot
            .render_option
            .output_color_space
            .unwrap_or(default_color_space);
        let frame = {
            let render_list = if snapshot.render_option.bypass {
                trace.mark("Bypass workflow");
                RenderList::identity()
            } else {
                let color_pipe = CPUColorPipeline::shared(&thread_pool);
                let workflow = Workflow::from_snapshot(snapshot.workflow)?;
                let render_list = workflow.compile(true, &color_pipe)?;
                trace.mark("Compile workflow");
                render_list
            };
            let (frame, _, tile_event) = backend
                .handle_render(
                    render_list,
                    color_space,
                    settings::MonitorOutputTransform::Exact,
                    source,
                    None,
                )
                .await;
            trace.mark_with_event("Render", tile_event);
            frame
        };
        // Step 4: encoding
        let file_buffer = {
            let mut file_buffer = Vec::new();
            let (rgba_f32, (width, height)) = backend.export_frame(frame);
            let src = ImageBuffer::<Rgba<f32>, _>::from_raw(width as u32, height as u32, rgba_f32)
                .ok_or_else(|| anyhow::anyhow!("invalid export frame"))?;
            let icc = match color_space {
                OutputColorSpace::DisplayP3 => display_p3::icc_profile()?,
                OutputColorSpace::ACEScct => aces_cct::icc_profile()?,
            };
            match format {
                ExportFormat::JPEG { qualtiy } => {
                    assert!(*qualtiy >= 1 && *qualtiy <= 100);
                    let pixels: RgbImage = { src }.convert();
                    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(
                        &mut file_buffer,
                        *qualtiy,
                    );
                    encoder.set_icc_profile(icc)?;
                    encoder.write_image(
                        pixels.as_raw(),
                        pixels.width(),
                        pixels.height(),
                        image::ExtendedColorType::Rgb8,
                    )?;
                }
                ExportFormat::PNG { precision } => match precision {
                    PNGPrecision::RGBA8 => {
                        let pixels: RgbaImage = { src }.convert();
                        let mut encoder = image::codecs::png::PngEncoder::new(&mut file_buffer);
                        encoder.set_icc_profile(icc)?;
                        encoder.write_image(
                            pixels.as_raw(),
                            pixels.width(),
                            pixels.height(),
                            image::ExtendedColorType::Rgba8,
                        )?;
                    }
                    PNGPrecision::RGBA16 => {
                        let pixels: ImageBuffer<Rgba<u16>, Vec<u16>> = { src }.convert();
                        let mut encoder = image::codecs::png::PngEncoder::new(&mut file_buffer);
                        encoder.set_icc_profile(icc)?;
                        pixels.write_with_encoder(encoder)?;
                    }
                },
            }
            file_buffer
        };
        yield_now().await;
        // Step 5: write to disk
        if options.overwrite {
            if let Ok(existing) = AbsolutePath::canonicalize(&export_path) {
                anyhow::ensure!(
                    !source_paths.contains(&existing),
                    "Cannot overwrite source media {}",
                    export_path.display()
                );
            }
            Self::replace_export_file(&options.folder, &export_path, &file_buffer)
                .with_context(|| format!("Failed to replace export {}", export_path.display()))?;
        } else {
            fs::File::create_new(&export_path)
                .with_context(|| format!("Failed to create export {}", export_path.display()))?
                .write_all(&file_buffer)?;
        }
        Ok((
            AbsolutePath::canonicalize(export_path).expect("export file should be valid"),
            trace,
        ))
    }

    fn replace_export_file(folder: &Path, path: &Path, data: &[u8]) -> std::io::Result<()> {
        let temporary = folder.join(format!(".export-{}.tmp", Uuid::new_v4()));
        let mut file = fs::File::create_new(&temporary)?;
        let written = file.write_all(data);
        drop(file);
        let result = written.and_then(|()| fs::rename(&temporary, path));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}

impl Stream for ExportTask {
    type Item = ExportMediaResult;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(result) = ready!(self.results.as_mut().poll_next(cx)) {
            return Poll::Ready(Some(result));
        }

        if let Some(task) = &mut self.background_task {
            ready!(Pin::new(task).poll(cx));
            self.background_task = None;
        }
        Poll::Ready(None)
    }
}

pub struct ExportProgress {
    total: usize,
    finished: AtomicUsize,
    notifier: ProgressNotifier,
}

impl Progress for ExportProgress {
    fn display_delay(&self) -> Option<std::time::Duration> {
        None
    }

    fn fraction(&self) -> f32 {
        const START_FRACTION: f32 = 0.02;
        let (finished, total) = self.counts();
        START_FRACTION + (1.0 - START_FRACTION) * (finished as f32 / total as f32)
    }

    fn on_change(&mut self, callback: impl Fn() + Send + Sync + 'static) {
        self.notifier.chain(callback);
    }
}

impl ExportProgress {
    pub fn new(total: usize) -> Self {
        assert_ne!(total, 0);
        Self {
            total,
            finished: AtomicUsize::new(0),
            notifier: ProgressNotifier::new(),
        }
    }

    pub fn counts(&self) -> (usize, usize) {
        (
            self.finished.load(std::sync::atomic::Ordering::Relaxed),
            self.total,
        )
    }

    pub fn finish_one(&self) {
        self.finished
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.notifier.notify();
    }
}
