use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use futures::FutureExt;
use futures::channel::mpsc;
use rayon::ThreadPool;
use serde::{Deserialize, Serialize};

use crate::diagnostics::TraceEvent;
use crate::media::{DecodedImage, Media, RawDecodeOptions};
use crate::render::{
    BackendFrame, MediaTransform, RenderBackend, RenderList, RenderedFrame, ScopeGraph,
};
use crate::task::{OneFlight, OneFlightReceiver};

use super::open_progress::OpenStage;
use super::{OpenProgress, Workflow, WorkflowDiff, WorkflowSnapshot};

type PrepareRequest = (
    MediaTransform,
    TraceEvent,
    Option<Arc<OpenProgress>>,
    Arc<DecodedImage>,
);
type PrepareResult = (BackendFrame, TraceEvent, Option<Arc<OpenProgress>>);

/// A opened or edited media inside a project.
pub(super) struct Session {
    cmd_rx: mpsc::UnboundedReceiver<Command>,
    /// The next cmd. Hacking this because async_channel does not support peek.
    pending_cmd: Option<Command>,

    // States for current session
    media: Arc<Media>,
    transform: MediaTransform,
    /// Options currently applied to `decoded`.
    decode_options: Option<RawDecodeOptions>,
    /// The ONLY SOURCE OF TRUTH of workflow
    workflow: Workflow,

    // Services
    /// Single-flight, latest-wins source prepare service
    prepare_service: OneFlight<PrepareRequest, PrepareResult>,
    prepare_receiver: OneFlightReceiver<PrepareResult>,
    /// Service to handle frame render requests
    render_service: OneFlight<
        (
            RenderList,
            BackendFrame,
            TraceEvent,
            Option<Arc<OpenProgress>>,
        ),
        (BackendFrame, Arc<RenderedFrame>, TraceEvent),
    >,
    render_receiver: OneFlightReceiver<(BackendFrame, Arc<RenderedFrame>, TraceEvent)>,
    /// Service to handle scope render requests
    scope_service: OneFlight<(BackendFrame, usize, usize, TraceEvent), (ScopeGraph, TraceEvent)>,
    scope_receiver: OneFlightReceiver<(ScopeGraph, TraceEvent)>,

    // Caches
    /// Cached decoded image to avoid expensive decoding.
    decoded: Arc<DecodedImage>,
    /// Cached working-colorspace frame produced by the backend's input transform.
    /// It is reused by every render of this media, so edits do not pay the
    /// expensive input transform again.
    source: Option<BackendFrame>,
    /// A frame after whole render and is ready to display on screen. But this is
    /// used to generate scopes currently.
    rendered: Option<BackendFrame>,
    /// The last frame sent to the monitor, used to generate the project cover.
    last_rendered: Option<Arc<RenderedFrame>>,

    // Communications with UI
    monitor_tx: async_channel::Sender<(Arc<RenderedFrame>, TraceEvent)>,
    scope_tx: async_channel::Sender<(ScopeGraph, TraceEvent)>,
    scope_size: Option<(usize, usize)>,
    pending_scope_trace: Option<TraceEvent>,
}

/// The persisted part of a [`Session`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSnapshot {
    pub transform: MediaTransform,
    pub decode: Option<RawDecodeOptions>,
    pub workflow: WorkflowSnapshot,
}

impl Default for SessionSnapshot {
    fn default() -> Self {
        Self {
            transform: MediaTransform::default(),
            decode: None,
            workflow: Workflow::default().snapshot(),
        }
    }
}

impl Session {
    pub(super) fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            transform: self.transform,
            decode: self.decode_options,
            workflow: self.workflow.snapshot(),
        }
    }
}

impl Session {
    pub fn new(
        media: Arc<Media>,
        from: SessionSnapshot,
        render_backend: Arc<dyn RenderBackend>,
        thread_pool: Arc<ThreadPool>,
        mut trace: TraceEvent,
        progress: Arc<OpenProgress>,
    ) -> anyhow::Result<(
        Self,
        SessionClient,
        async_channel::Receiver<(ScopeGraph, TraceEvent)>,
        async_channel::Receiver<(Arc<RenderedFrame>, TraceEvent)>,
    )> {
        let SessionSnapshot {
            transform,
            decode,
            workflow,
        } = from;
        let workflow = Workflow::from_snapshot(workflow)?;

        progress.begin(OpenStage::Decoding, 1);
        let decode_options = if media.is_raw() {
            Some(decode.unwrap_or_default())
        } else {
            None
        };
        let decoded = Arc::new(
            DecodedImage::decode_from(&media, decode_options).with_context(|| {
                format!("Failed to create Session from {}", media.path.display())
            })?,
        );
        progress.tick();
        let (width, height) = decoded.size();
        trace.set_param("image_w", width);
        trace.set_param("image_h", height);
        trace.mark("Decode Image");
        let (cmd_tx, cmd_rx) = mpsc::unbounded();

        // prepare service
        let (prepare_service, prepare_receiver) = OneFlight::new_last_wins(thread_pool.clone(), {
            let backend = render_backend.clone();
            move |(transform, mut trace, progress, decoded): PrepareRequest| -> PrepareResult {
                let (source, event) =
                    backend.prepare_source(decoded, &transform, progress.as_deref());
                trace.mark_with_event("Prepare Source", event);
                (source, trace, progress)
            }
        });
        prepare_service.submit((transform, trace, Some(progress.clone()), decoded.clone()));

        // render service
        let (render_service, render_receiver) = OneFlight::new_last_wins(thread_pool.clone(), {
            let render_backend = render_backend.clone();
            move |(list, source, mut trace, progress): (
                RenderList,
                BackendFrame,
                TraceEvent,
                Option<Arc<OpenProgress>>,
            )| {
                trace.mark("Queue in OneFlight");
                let (frame, rendered, tile_event) =
                    render_backend.handle_render(list, source, progress.as_deref());
                trace.mark_with_event("Render", tile_event);
                (frame, rendered, trace)
            }
        });

        // scope service
        let (scope_service, scope_receiver) = OneFlight::new_last_wins(thread_pool.clone(), {
            let render_backend = render_backend.clone();
            move |(from, width, height, mut trace): (BackendFrame, usize, usize, TraceEvent)| {
                trace.mark("Queue in OneFlight");
                let (graph, detail) = render_backend.handle_scope(from, width, height);
                trace.mark_with_event("Render scopes", detail);
                (graph, trace)
            }
        });

        let (scope_tx, scope_rx) = async_channel::bounded(1);
        let (monitor_tx, monitor_rx) = async_channel::bounded(1);

        let session = Session {
            cmd_rx,
            media,
            workflow: workflow.clone(),
            transform,
            decode_options,
            pending_cmd: None,
            prepare_service,
            prepare_receiver,
            render_service,
            render_receiver,
            scope_service,
            scope_receiver,
            decoded,
            source: None,
            rendered: None,
            last_rendered: None,
            scope_tx,
            monitor_tx,
            scope_size: None,
            pending_scope_trace: None,
        };
        let client = SessionClient {
            cmd_tx,
            workflow,
            transform,
            decode_options,
        };
        Ok((session, client, scope_rx, monitor_rx))
    }

    pub async fn handle_event(&mut self) {
        let ready_command = {
            let Session {
                cmd_rx,
                pending_cmd,
                prepare_receiver: prepare_stream,
                source,
                scope_service,
                scope_receiver,
                rendered,
                last_rendered,
                render_receiver,
                monitor_tx,
                scope_tx,
                scope_size,
                pending_scope_trace,
                ..
            } = self;

            futures::select! {
                cmd = async {
                    match pending_cmd.take() {
                        Some(cmd) => Ok(cmd),
                        None => cmd_rx.recv().await,
                    }
                }
                .fuse() => cmd.ok(),
                frame = prepare_stream.recv().fuse() => {
                    let Some((new_source, trace, progress)) = frame else {
                        return;
                    };
                    *source = Some(new_source);
                    self.render(trace, progress);
                    None
                }
                render_res = render_receiver.recv().fuse() => {
                    let Some((new_rendered, for_ui, trace)) = render_res else {
                        return;
                    };
                    *rendered = Some(new_rendered.clone());
                    *last_rendered = Some(for_ui.clone());
                    if let Err(e) = monitor_tx.force_send((for_ui, trace)) {
                        warn!("Failed to send monitor frame to UI: {e:#}");
                    };
                    let Some((width, height)) = scope_size else {
                        return;
                    };
                    let trace = match pending_scope_trace.take() {
                        Some(mut trace) => {
                            trace.mark("Wait for rendered frame");
                            trace
                        }
                        None => {
                            let mut trace = TraceEvent::new("Scope Render");
                            trace.set_param("trigger", "new render");
                            trace.set_param("gram_w", *width);
                            trace.set_param("gram_h", *height);
                            trace
                        }
                    };
                    scope_service.submit((new_rendered, *width, *height, trace));
                    None
                }
                scope_res = scope_receiver.recv().fuse() => {
                    let Some((scope_graph, trace)) = scope_res else {
                        return;
                    };
                    if let Err(e) = scope_tx.force_send((scope_graph, trace)) {
                        warn!("Failed to send scope to UI: {e:#}");
                    };
                    None
                }
            }
        };

        if let Some(cmd) = ready_command {
            self.apply_command(cmd);
        }
    }

    /// Apply every command that was queued before a persistence boundary
    pub(super) fn flush_pending_commands(&mut self) {
        while let Some(cmd) = self.try_next_command() {
            self.apply_command(cmd);
        }
    }

    fn try_next_command(&mut self) -> Option<Command> {
        match self.pending_cmd.take() {
            Some(cmd) => Some(cmd),
            None => self.cmd_rx.try_recv().ok(),
        }
    }

    fn apply_command(&mut self, cmd: Command) {
        match cmd {
            Command::Update { diff, mut trace } => {
                trace.mark("Queue in Session channel");
                let need_render = self
                    .workflow
                    .apply_diff(&diff)
                    .expect("The client has checked diff, here should not failed");
                if need_render {
                    self.render(trace, None);
                }
            }
            Command::UpdateTransform {
                transform: new_transform,
                mut trace,
            } => {
                trace.mark("Queue in Session channel");
                if new_transform == self.transform {
                    return;
                }
                self.transform = new_transform;
                self.prepare_service.submit((
                    new_transform,
                    trace,
                    None,
                    Arc::clone(&self.decoded),
                ));
            }
            Command::UpdateDecodeOptions {
                mut options,
                mut trace,
            } => {
                while let Ok(next) = self.cmd_rx.try_recv() {
                    match next {
                        Command::UpdateDecodeOptions {
                            options: next_options,
                            trace: next_trace,
                        } => {
                            options = next_options;
                            trace = next_trace;
                        }
                        other => {
                            self.pending_cmd = Some(other);
                            break;
                        }
                    }
                }
                trace.mark("Queue in Session channel");
                if options == self.decode_options {
                    return;
                }
                trace.set_param("decode", format!("{:?}", options));
                match DecodedImage::decode_from(&self.media, options) {
                    Ok(new_decoded) => {
                        trace.mark("Decode Image");
                        self.decoded = Arc::new(new_decoded);
                        self.decode_options = options;
                        self.prepare_service.submit((
                            self.transform,
                            trace,
                            None,
                            Arc::clone(&self.decoded),
                        ));
                    }
                    Err(e) => {
                        warn!("Failed to re-decode media with {options:?}: {e:#}");
                    }
                }
            }
            Command::ReloadMedia {
                media: new_media,
                mut trace,
            } => {
                trace.mark("Queue in Session channel");
                if new_media.kind != self.media.kind {
                    self.decode_options = new_media.is_raw().then(RawDecodeOptions::default);
                }
                match DecodedImage::decode_from(&new_media, self.decode_options) {
                    Ok(new_decoded) => {
                        trace.mark("Decode Image");
                        self.media = new_media;
                        self.decoded = Arc::new(new_decoded);
                        self.prepare_service.submit((
                            self.transform,
                            trace,
                            None,
                            Arc::clone(&self.decoded),
                        ));
                    }
                    Err(e) => {
                        warn!("Failed to reload media {}: {e:#}", new_media.path.display());
                    }
                }
            }
            Command::ScopeResize {
                new_height,
                new_width,
                mut trace,
            } => {
                trace.mark("Queue in Session channel");
                trace.set_param("gram_w", new_width);
                trace.set_param("gram_h", new_height);
                self.scope_size = Some((new_width, new_height));
                // Wait for the rendered to be finished; the scope render will be re-triggered
                // once it is available.
                let Some(rendered) = &self.rendered else {
                    self.pending_scope_trace = Some(trace);
                    return;
                };
                self.scope_service
                    .submit((rendered.clone(), new_width, new_height, trace));
            }
        }
    }

    fn render(&self, mut trace: TraceEvent, progress: Option<Arc<OpenProgress>>) {
        // Wait for the source to be prepared; the transform stream re-triggers a
        // render once it is available.
        let Some(source) = &self.source else {
            return;
        };
        // TODO: Determine whether enable optimize by outer context
        match self.workflow.compile(true) {
            Ok(render_list) => {
                trace.mark("Compile workflow");
                self.render_service
                    .submit((render_list, source.clone(), trace, progress));
            }
            Err(e) => {
                warn!("Compile error: {e}, stop render it")
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.media.path
    }

    pub(super) fn cover_thumbnail(&self) -> anyhow::Result<Option<Vec<u8>>> {
        self.last_rendered
            .clone()
            .map(|frame| {
                frame.to_png_thumbnail(512, 512).with_context(|| {
                    format!(
                        "Failed to encode cover thumbnail from {}",
                        self.media.path.display()
                    )
                })
            })
            .transpose()
    }
}

pub struct SessionClient {
    cmd_tx: mpsc::UnboundedSender<Command>,
    /// A copy of workflow in Session.
    /// Although the workflow inside Session is the only source of truth,
    /// all edit of workflow are based on client, so this copy is aligned with workflow
    /// in Session.
    ///
    /// Since this copy is held by main thread, cached it can significantly increase
    /// reaction speed.
    workflow: Workflow,
    /// A copy of the input transform, kept in sync with Session.
    transform: MediaTransform,
    /// A copy of the RAW decode options, kept in sync with Session.
    decode_options: Option<RawDecodeOptions>,
}

impl SessionClient {
    pub fn get_workflow(&self) -> &Workflow {
        &self.workflow
    }

    pub fn get_transform(&self) -> MediaTransform {
        self.transform
    }

    pub fn get_decode_options(&self) -> Option<RawDecodeOptions> {
        self.decode_options
    }

    pub fn update_decode_options(
        &mut self,
        options: Option<RawDecodeOptions>,
        mut trace: TraceEvent,
    ) -> anyhow::Result<()> {
        if options == self.decode_options {
            return Ok(());
        }
        trace.mark("Verify Decode Options");
        let Ok(_) = self
            .cmd_tx
            .unbounded_send(Command::UpdateDecodeOptions { options, trace })
        else {
            anyhow::bail!("Failed to update decode options, because the Session has quit");
        };
        self.decode_options = options;
        Ok(())
    }

    pub fn reload_media(&mut self, media: Arc<Media>, mut trace: TraceEvent) -> anyhow::Result<()> {
        trace.mark("Reload Media Request");
        let Ok(_) = self
            .cmd_tx
            .unbounded_send(Command::ReloadMedia { media, trace })
        else {
            anyhow::bail!("Failed to reload media, because the Session has quit");
        };
        Ok(())
    }

    pub fn update_transform(
        &mut self,
        transform: MediaTransform,
        mut trace: TraceEvent,
    ) -> anyhow::Result<()> {
        if transform == self.transform {
            return Ok(());
        }
        trace.mark("Verify Transform");
        let Ok(_) = self
            .cmd_tx
            .unbounded_send(Command::UpdateTransform { transform, trace })
        else {
            anyhow::bail!("Failed to update transform, because the Session has quit");
        };
        self.transform = transform;
        Ok(())
    }

    pub fn update_workflow(
        &mut self,
        diff: WorkflowDiff,
        mut trace: TraceEvent,
    ) -> anyhow::Result<()> {
        self.workflow.verify_diff(&diff)?;
        trace.mark("Verify Workflow Diff");
        let Ok(_) = self.cmd_tx.unbounded_send(Command::Update {
            diff: diff.clone(),
            trace,
        }) else {
            anyhow::bail!("Failed to update workflow, because the Session has quit");
        };
        // Apply to workflow copy.
        // Since the copy is always synchronous with workflow inside Session,
        // so if this passed, the session will not return error, and we do not
        // need to wait for result comes from background threads.
        self.workflow
            .apply_diff(&diff)
            .expect("Verified diff should not be illegal");
        Ok(())
    }

    pub fn resize_scope(&self, new_w: usize, new_h: usize, trace: TraceEvent) {
        if let Err(e) = self.cmd_tx.unbounded_send(Command::ScopeResize {
            new_width: new_w,
            new_height: new_h,
            trace,
        }) {
            warn!("Failed to send ScopeResize to Session: {e:#}");
        };
    }
}

enum Command {
    Update {
        diff: WorkflowDiff,
        trace: TraceEvent,
    },
    UpdateTransform {
        transform: MediaTransform,
        trace: TraceEvent,
    },
    UpdateDecodeOptions {
        options: Option<RawDecodeOptions>,
        trace: TraceEvent,
    },
    /// The media on disk has changed, reload it
    ReloadMedia {
        media: Arc<Media>,
        trace: TraceEvent,
    },
    ScopeResize {
        new_width: usize,
        new_height: usize,
        trace: TraceEvent,
    },
}
