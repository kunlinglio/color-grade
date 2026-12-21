use std::sync::Arc;

use anyhow::Context;
use futures::FutureExt;
use futures::channel::{mpsc, oneshot};
use serde::{Deserialize, Serialize};

use color_grade_executor::ThreadPool;

use crate::diagnostics::TraceEvent;
use crate::media::{DecodedImage, Media, RawDecodeOptions};
use crate::render::{
    BackendFrame, CPUColorPipeline, MediaTransform, OutputColorSpace, RenderBackend, RenderList,
    RenderedFrame, ScopeGraph, Slot,
};
use crate::settings::{MonitorOutputTransform, ProjectSettingsContext};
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

type DecodeRequest = (Arc<Media>, Option<RawDecodeOptions>, TraceEvent);
type DecodeResult = (
    Arc<Media>,
    Option<RawDecodeOptions>,
    anyhow::Result<DecodedImage>,
    TraceEvent,
);

/// A opened or edited media inside a project.
pub(super) struct Session {
    cmd_rx: mpsc::UnboundedReceiver<Command>,
    thread_pool: Arc<ThreadPool>,
    settings: Arc<ProjectSettingsContext>,

    // States to report dirty
    /// The snapshot aligned with project store.
    baseline: SessionSnapshot,
    dirty_tx: async_channel::Sender<bool>,
    /// Last dirty state reported to the runtime.
    reported_dirty: Option<bool>,

    // States for current session
    media: Arc<Media>,
    transform: MediaTransform,
    decode_options: Option<RawDecodeOptions>,
    /// The ONLY SOURCE OF TRUTH of workflow
    workflow: Workflow,
    render_option: RenderOption,

    // Services
    /// Single-flight, latest-wins media decode service.
    decode_service: OneFlight<DecodeRequest, DecodeResult>,
    decode_receiver: OneFlightReceiver<DecodeResult>,
    /// Single-flight, latest-wins source prepare service
    prepare_service: OneFlight<PrepareRequest, PrepareResult>,
    prepare_receiver: OneFlightReceiver<PrepareResult>,
    /// Service to handle frame render requests
    render_service: OneFlight<
        (
            RenderList,
            OutputColorSpace,
            MonitorOutputTransform,
            BackendFrame,
            TraceEvent,
            Option<Arc<OpenProgress>>,
        ),
        (
            BackendFrame,
            Arc<RenderedFrame>,
            TraceEvent,
            OutputColorSpace,
        ),
    >,
    render_receiver: OneFlightReceiver<(
        BackendFrame,
        Arc<RenderedFrame>,
        TraceEvent,
        OutputColorSpace,
    )>,
    /// Service to handle scope render requests
    scope_service: OneFlight<
        (BackendFrame, usize, usize, OutputColorSpace, TraceEvent),
        (ScopeGraph, TraceEvent),
    >,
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
    rendered: Option<(BackendFrame, OutputColorSpace)>,
    /// The last frame sent to the monitor, used to generate the project cover.
    /// TODO: Avoid this cache
    last_rendered: Option<Arc<RenderedFrame>>,

    // Communications with UI
    monitor_tx: async_channel::Sender<(Arc<RenderedFrame>, TraceEvent)>,
    scope_tx: async_channel::Sender<(ScopeGraph, TraceEvent)>,
    scope_size: Option<(usize, usize)>,
    pending_scope_trace: Option<TraceEvent>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenderOption {
    /// Bypass all modify
    pub bypass: bool,
    /// Some(color_space) -> use specified color space
    /// None -> use project default color space
    pub output_color_space: Option<OutputColorSpace>,
}

/// The persisted part of a [`Session`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSnapshot {
    pub transform: MediaTransform,
    pub decode: Option<RawDecodeOptions>,
    pub workflow: WorkflowSnapshot,
    pub render_option: RenderOption,
}

impl Default for SessionSnapshot {
    fn default() -> Self {
        Self {
            transform: MediaTransform::default(),
            decode: None,
            workflow: Workflow::default().snapshot(),
            render_option: RenderOption::default(),
        }
    }
}

impl Session {
    pub fn new(
        media: Arc<Media>,
        from: SessionSnapshot,
        baseline: SessionSnapshot,
        dirty_tx: async_channel::Sender<bool>,
        render_backend: Arc<dyn RenderBackend>,
        thread_pool: Arc<ThreadPool>,
        mut trace: TraceEvent,
        progress: Arc<OpenProgress>,
        settings: Arc<ProjectSettingsContext>,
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
            render_option,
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

        // re-decode service
        let (decode_service, decode_receiver) =
            OneFlight::new_last_wins(thread_pool.clone(), |request: DecodeRequest| async move {
                let (media, options, trace) = request;
                let decoded = DecodedImage::decode_from(&media, options);
                (media, options, decoded, trace)
            });

        // prepare service
        let (prepare_service, prepare_receiver) = OneFlight::new_last_wins(thread_pool.clone(), {
            let backend = render_backend.clone();
            move |request: PrepareRequest| {
                let backend = backend.clone();
                async move {
                    let (transform, mut trace, progress, decoded) = request;
                    let (source, event) =
                        backend.prepare_source(decoded, &transform, progress.as_deref());
                    trace.mark_with_event("Prepare Source", event);
                    (source, trace, progress)
                }
            }
        });
        prepare_service.submit((transform, trace, Some(progress.clone()), decoded.clone()));

        // render service
        let (render_service, render_receiver) = OneFlight::new_last_wins(thread_pool.clone(), {
            let backend = render_backend.clone();
            move |request: (
                RenderList,
                OutputColorSpace,
                MonitorOutputTransform,
                BackendFrame,
                TraceEvent,
                Option<Arc<OpenProgress>>,
            )| {
                let backend = backend.clone();
                async move {
                    let (
                        list,
                        render_option,
                        monitor_output_transform,
                        source,
                        mut trace,
                        progress,
                    ) = request;
                    trace.mark("Queue in OneFlight");
                    let (frame, rendered, tile_event) = backend.handle_render(
                        list,
                        render_option,
                        monitor_output_transform,
                        source,
                        progress.as_deref(),
                    );
                    trace.mark_with_event("Render", tile_event);
                    (frame, rendered, trace, render_option)
                }
            }
        });

        // scope service
        let (scope_service, scope_receiver) = OneFlight::new_last_wins(thread_pool.clone(), {
            let render_backend = render_backend.clone();
            move |request: (BackendFrame, usize, usize, OutputColorSpace, TraceEvent)| {
                let render_backend = render_backend.clone();
                async move {
                    let (from, width, height, render_option, mut trace) = request;
                    trace.mark("Queue in OneFlight");
                    let (graph, detail) = render_backend
                        .handle_scope(from, width, height, render_option)
                        .await;
                    trace.mark_with_event("Render scopes", detail);
                    (graph, trace)
                }
            }
        });

        let (scope_tx, scope_rx) = async_channel::bounded(1);
        let (monitor_tx, monitor_rx) = async_channel::bounded(1);

        let default_output_color_space =
            settings.resolve(|settings| &settings.default_output_color_space);
        let mut session = Session {
            cmd_rx,
            thread_pool,
            settings,
            baseline,
            dirty_tx,
            reported_dirty: None,
            media,
            workflow: workflow.clone(),
            transform,
            render_option,
            decode_options,
            decode_service,
            decode_receiver,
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
            state: SessionClientState::Active(cmd_tx),
            workflow,
            transform,
            decode_options,
            render_option,
            default_output_color_space,
        };
        session.report_dirty();
        Ok((session, client, scope_rx, monitor_rx))
    }

    /// Returns (snapshot, thumb bytes)
    pub async fn main_loop(
        mut self,
        saving_rx: async_channel::Receiver<oneshot::Sender<SessionSnapshot>>,
        baseline_rx: async_channel::Receiver<SessionSnapshot>,
    ) -> (
        SessionSnapshot,
        oneshot::Receiver<anyhow::Result<Option<Vec<u8>>>>,
    ) {
        loop {
            let Session {
                cmd_rx,
                decode_receiver,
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
            } = &mut self;

            futures::select! {
                    cmd = cmd_rx.recv().fuse() => {
                        let Ok(cmd) = cmd else {
                            // quit
                            break;
                        };
                        self.apply_command(cmd);
                    },
                    decode_res = decode_receiver.recv().fuse() => {
                        let (new_media, options, decoded, mut trace) = decode_res
                            .expect("decode service channel closed while session is alive");
                        match decoded {
                            Ok(new_decoded) => {
                                trace.mark("Decode Image");
                                let new_decoded = Arc::new(new_decoded);
                                self.decoded = new_decoded.clone();
                                self.prepare_service.submit((
                                    self.transform,
                                    trace,
                                    None,
                                    new_decoded,
                                ));
                            }
                            Err(e) => {
                                warn!(
                                    "Failed to decode media {} with {options:?}: {e:#}",
                                    new_media.path.display()
                                );
                            }
                        }
                    }
                    frame = prepare_stream.recv().fuse() => {
                        let (new_source, trace, progress) = frame
                            .expect("prepare service channel closed while session is alive");
                        *source = Some(new_source);
                        self.render(trace, progress);
                    }
                    render_res = render_receiver.recv().fuse() => {
                        let (new_rendered, for_ui, trace, render_option) = render_res
                            .expect("render service channel closed while session is alive");
                        *rendered = Some((new_rendered.clone(), render_option));
                        *last_rendered = Some(for_ui.clone());
                        if let Err(e) = monitor_tx.force_send((for_ui, trace)) {
                            warn!("Failed to send monitor frame to UI: {e:#}");
                        };
                        let Some((width, height)) = scope_size else {
                            continue;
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
                        scope_service.submit((new_rendered, *width, *height, render_option, trace));
                    }
                    scope_res = scope_receiver.recv().fuse() => {
                        let (scope_graph, trace) = scope_res
                            .expect("scope service channel closed while session is alive");
                        if let Err(e) = scope_tx.force_send((scope_graph, trace)) {
                            warn!("Failed to send scope to UI: {e:#}");
                        };
                    },
                    saving_tx = saving_rx.recv().fuse() => {
                        let saving_tx = saving_tx
                            .expect("saving channel closed while session is alive");
                        let _ = saving_tx.send(self.snapshot());
                    }
                    baseline = baseline_rx.recv().fuse() => {
                        let baseline = baseline
                            .expect("baseline channel closed while session is alive");
                        self.baseline = baseline;
                        self.report_dirty();
                    }
            };
        }
        (self.snapshot(), self.cover_thumbnail())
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
                self.report_dirty();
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
                self.report_dirty();
            }
            Command::UpdateDecodeOptions { options, mut trace } => {
                trace.mark("Queue in Session channel");
                if options == self.decode_options {
                    return;
                }
                self.decode_options = options;
                trace.set_param("decode", format!("{:?}", self.decode_options));
                self.decode_service
                    .submit((self.media.clone(), self.decode_options, trace));
                self.report_dirty();
            }
            Command::UpdateRenderOption { new, mut trace } => {
                trace.mark("Queue in Session channel");
                if new == self.render_option {
                    return;
                }
                self.render_option = new;
                self.render(trace, None);
                self.report_dirty();
            }
            Command::ReloadMedia {
                media: new_media,
                mut trace,
            } => {
                if new_media.kind != self.media.kind {
                    self.decode_options = new_media.is_raw().then(RawDecodeOptions::default);
                }
                self.media = new_media;
                trace.mark("Queue in Session channel");
                trace.set_param("decode", format!("{:?}", self.decode_options));
                self.decode_service
                    .submit((self.media.clone(), self.decode_options, trace));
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
                let Some((rendered, render_option)) = &self.rendered else {
                    self.pending_scope_trace = Some(trace);
                    return;
                };
                self.scope_service.submit((
                    rendered.clone(),
                    new_width,
                    new_height,
                    *render_option,
                    trace,
                ));
            }
        }
    }

    fn render(&self, mut trace: TraceEvent, progress: Option<Arc<OpenProgress>>) {
        // Wait for the source to be prepared; the transform stream re-triggers a
        // render once it is available.
        let Some(source) = &self.source else {
            return;
        };
        let render_list = if self.render_option.bypass {
            // Bypassing grading renders the unmodified workflow input straight
            // through, so an unfinished or invalid workflow cannot block it.
            trace.mark("Bypass workflow");
            RenderList {
                slot_count: 1,
                ops: Vec::new(),
                input: Slot::new(0),
                output: Slot::new(0),
            }
        } else {
            // TODO: Determine whether enable optimize by outer context
            let color_pipe = CPUColorPipeline::shared(&self.thread_pool);
            match self.workflow.compile(true, &color_pipe) {
                Ok(render_list) => {
                    trace.mark("Compile workflow");
                    render_list
                }
                Err(e) => {
                    warn!("Compile error: {e}, stop render it");
                    return;
                }
            }
        };
        let output_color_space = match self.render_option.output_color_space {
            Some(color_space) => color_space,
            None => self
                .settings
                .resolve(|settings| &settings.default_output_color_space),
        };
        let monitor_output_transform = self
            .settings
            .resolve(|settings| &settings.monitor_output_transform);
        self.render_service.submit((
            render_list,
            output_color_space,
            monitor_output_transform,
            source.clone(),
            trace,
            progress,
        ));
    }

    fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            transform: self.transform,
            decode: self.decode_options,
            workflow: self.workflow.snapshot(),
            render_option: self.render_option,
        }
    }

    fn report_dirty(&mut self) {
        let is_dirty = self.snapshot() != self.baseline;
        if self.reported_dirty != Some(is_dirty) {
            self.reported_dirty = Some(is_dirty);
            let _ = self.dirty_tx.force_send(is_dirty);
        }
    }

    fn cover_thumbnail(&self) -> oneshot::Receiver<anyhow::Result<Option<Vec<u8>>>> {
        let (tx, rx) = oneshot::channel();
        let last_rendered = self.last_rendered.clone();
        let media_path = self.media.path.clone();
        self.thread_pool
            .spawn(async move {
                let res = last_rendered
                    .clone()
                    .map(|frame| {
                        frame.to_png_thumbnail(512, 512).with_context(|| {
                            format!(
                                "Failed to encode cover thumbnail from {}",
                                media_path.display()
                            )
                        })
                    })
                    .transpose();
                let _ = tx.send(res);
            })
            .detach();
        rx
    }
}

enum SessionClientState {
    /// Connected to a running session; edits are forwarded to it.
    Active(mpsc::UnboundedSender<Command>),
    /// The session has exited; edits are rejected, but the cached state stays
    /// available so the UI can keep rendering the previous media.
    Stale,
}

pub struct SessionClient {
    state: SessionClientState,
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
    render_option: RenderOption,
    /// Project default output color space, used when `render_option` has no override.
    default_output_color_space: OutputColorSpace,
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

    pub fn get_render_option(&self) -> RenderOption {
        self.render_option
    }

    pub fn effective_output_color_space(&self) -> OutputColorSpace {
        self.render_option
            .output_color_space
            .unwrap_or(self.default_output_color_space)
    }

    pub fn is_stale(&self) -> bool {
        matches!(self.state, SessionClientState::Stale)
    }

    pub fn close(&mut self) {
        self.state = SessionClientState::Stale;
    }

    fn send(&self, cmd: Command) -> bool {
        match &self.state {
            SessionClientState::Active(tx) => tx.unbounded_send(cmd).is_ok(),
            SessionClientState::Stale => false,
        }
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
        if !self.send(Command::UpdateDecodeOptions { options, trace }) {
            anyhow::bail!("Failed to update decode options, because the Session has quit");
        }
        self.decode_options = options;
        Ok(())
    }

    pub fn reload_media(&mut self, media: Arc<Media>, mut trace: TraceEvent) -> anyhow::Result<()> {
        trace.mark("Reload Media Request");
        if !self.send(Command::ReloadMedia { media, trace }) {
            anyhow::bail!("Failed to reload media, because the Session has quit");
        }
        Ok(())
    }

    pub fn update_render_option(
        &mut self,
        new: RenderOption,
        mut trace: TraceEvent,
    ) -> anyhow::Result<()> {
        if new == self.render_option {
            return Ok(());
        };
        trace.mark("Verify render option");
        if !self.send(Command::UpdateRenderOption { new, trace }) {
            anyhow::bail!("Failed to update render option, because the Session has quit");
        }
        self.render_option = new;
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
        if !self.send(Command::UpdateTransform { transform, trace }) {
            anyhow::bail!("Failed to update transform, because the Session has quit");
        }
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
        if !self.send(Command::Update {
            diff: diff.clone(),
            trace,
        }) {
            anyhow::bail!("Failed to update workflow, because the Session has quit");
        }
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
        if !self.send(Command::ScopeResize {
            new_width: new_w,
            new_height: new_h,
            trace,
        }) {
            warn!("Failed to send ScopeResize to Session: the Session has quit");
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
    UpdateRenderOption {
        new: RenderOption,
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
