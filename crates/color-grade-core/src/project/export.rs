use std::fs;
use std::io::Write;
use std::sync::Arc;

use anyhow::Context;
use color_grade_executor::ThreadPool;
use futures::channel::oneshot;
use image::ImageEncoder as _;

use crate::diagnostics::TraceEvent;
use crate::media::{DecodedImage, Media};
use crate::path::AbsolutePath;
use crate::render::{CPUColorPipeline, OutputColorSpace, RenderBackend, RenderList, new_backend};
use crate::settings;

use super::{SessionSnapshot, Workflow};

#[derive(Debug)]
pub struct ExportResult {
    res: Vec<(Arc<Media>, anyhow::Result<AbsolutePath>)>,
}

pub enum ExportFormat {
    JPEG,
    PNG,
}

pub struct ExportTask {
    quit_tx: Option<oneshot::Sender<()>>,
    finish_rx: Option<oneshot::Receiver<ExportResult>>,
}

impl Drop for ExportTask {
    fn drop(&mut self) {
        if let Some(quit_tx) = self.quit_tx.take() {
            let _ = quit_tx.send(());
        }
    }
}

impl ExportTask {
    pub(super) fn new(
        thread_pool: Arc<ThreadPool>,
        medias: Vec<(Arc<Media>, SessionSnapshot)>,
        backend: settings::Backend,
        format: ExportFormat,
        default_color_space: OutputColorSpace,
        folder: AbsolutePath,
    ) -> Self {
        let (quit_tx, mut quit_rx) = oneshot::channel();
        let (finish_tx, finish_rx) = oneshot::channel();
        thread_pool.clone().run(async move {
            let mut result = Vec::new();
            let backend = new_backend(thread_pool.clone(), &backend);
            for (media, snapshot) in medias.into_iter() {
                let res = Self::render_media(
                    &media,
                    &format,
                    snapshot,
                    &backend,
                    &thread_pool,
                    &default_color_space,
                    &folder,
                );
                result.push((media, res));
                if let Ok(Some(_)) | Err(_) = quit_rx.try_recv() {
                    warn!("Render task quit");
                    return;
                }
            }
            let _ = finish_tx.send(ExportResult { res: result });
        });
        ExportTask {
            quit_tx: Some(quit_tx),
            finish_rx: Some(finish_rx),
        }
    }

    fn render_media(
        media: &Arc<Media>,
        format: &ExportFormat,
        snapshot: SessionSnapshot,
        backend: &Arc<dyn RenderBackend>,
        thread_pool: &Arc<ThreadPool>,
        default_color_space: &OutputColorSpace,
        folder: &AbsolutePath,
    ) -> anyhow::Result<AbsolutePath> {
        let mut trace = TraceEvent::new("Export media");
        // Step 1: decode
        let options = snapshot.decode;
        let decoded = Arc::new(DecodedImage::decode_from(&media, options)?);
        trace.mark("decode");
        // Step 2: prepare source
        let transform = snapshot.transform;
        let (source, event) = backend.prepare_source(decoded, &transform, None);
        trace.mark_with_event("Prepare Source", event);
        // Step 3: render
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
        let color_space = snapshot
            .render_option
            .output_color_space
            .unwrap_or(*default_color_space);
        let (_frame, rendered, tile_event) = backend.handle_render(
            render_list,
            color_space,
            settings::MonitorOutputTransform::Exact,
            source,
            None,
        );
        trace.mark_with_event("Render", tile_event);
        // Step 4: encoding
        let mut src = rendered.to_image();
        for pixel in src.pixels_mut() {
            let [b, g, r, a] = pixel.0;
            pixel.0 = [r, g, b, a];
        }
        let mut file_buffer = Vec::new();
        match format {
            ExportFormat::JPEG => {
                image::codecs::jpeg::JpegEncoder::new(&mut file_buffer).write_image(
                    src.as_raw(),
                    src.width(),
                    src.height(),
                    image::ExtendedColorType::Rgba8,
                )?;
            }
            ExportFormat::PNG => {
                image::codecs::png::PngEncoder::new(&mut file_buffer).write_image(
                    src.as_raw(),
                    src.width(),
                    src.height(),
                    image::ExtendedColorType::Rgba8,
                )?;
            }
        };
        // Step 5: write to disk
        let file_name = media.file_name();
        let export_path = folder.join(file_name);
        let mut file = fs::File::create(&export_path)?;
        file.write_all(&file_buffer)?;
        Ok(AbsolutePath::canonicalize(export_path)?)
    }

    pub(super) async fn result(&mut self) -> anyhow::Result<ExportResult> {
        self.finish_rx
            .as_mut()
            .unwrap()
            .await
            .context("Export task quit")
    }
}
