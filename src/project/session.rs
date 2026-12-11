use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use futures::FutureExt;
use futures::channel::mpsc;
use rayon::ThreadPool;

use crate::diagnostics::TraceEvent;
use crate::media::DecodedImage;
use crate::render::{
    BackendFrame, MediaTransform, RenderBackend, RenderList, RenderedFrame, ScopeGraph,
};
use crate::task::{OneFlight, OneFlightReceiver};

use super::open_progress::OpenStage;
use super::{OpenProgress, Workflow, WorkflowDiff};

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

    // States for current session
    transform: MediaTransform,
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

    // Communications with UI
    monitor_tx: async_channel::Sender<(Arc<RenderedFrame>, TraceEvent)>,
    scope_tx: async_channel::Sender<(ScopeGraph, TraceEvent)>,
    scope_size: Option<(usize, usize)>,
    pending_scope_trace: Option<TraceEvent>,
}

impl Session {
    pub fn new(
        path: PathBuf,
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
        progress.begin(OpenStage::Decoding, 1);
        let decoded = Arc::new(
            DecodedImage::decode_from(&path)
                .with_context(|| format!("Failed to create Session from {}", path.display()))?,
        );
        progress.tick();
        let (width, height) = decoded.size();
        trace.set_param("image_w", width);
        trace.set_param("image_h", height);
        trace.mark("Decode Image");
        let (cmd_tx, cmd_rx) = mpsc::unbounded();

        // prepare service
        let transform = MediaTransform::default();
        let (prepare_service, prepare_receiver) = OneFlight::new(thread_pool.clone(), {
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
        let (render_service, render_receiver) = OneFlight::new(thread_pool.clone(), {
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
        let (scope_service, scope_receiver) = OneFlight::new(thread_pool.clone(), {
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

        let workflow = Workflow::default();
        let session = Session {
            cmd_rx,
            workflow: workflow.clone(),
            transform,
            prepare_service,
            prepare_receiver,
            render_service,
            render_receiver,
            scope_service,
            scope_receiver,
            decoded,
            source: None,
            rendered: None,
            scope_tx,
            monitor_tx,
            scope_size: None,
            pending_scope_trace: None,
        };
        let client = SessionClient {
            cmd_tx,
            workflow,
            transform,
        };
        Ok((session, client, scope_rx, monitor_rx))
    }

    pub async fn handle_event(&mut self) {
        let Session {
            cmd_rx,
            transform,
            workflow,
            prepare_service,
            prepare_receiver: prepare_stream,
            decoded,
            source,
            scope_service,
            scope_receiver,
            rendered,
            render_receiver,
            monitor_tx,
            scope_tx,
            scope_size,
            pending_scope_trace,
            ..
        } = self;

        futures::select! {
            cmd = cmd_rx.recv().fuse() => {
                let Ok(cmd) = cmd else { return; };
                match cmd {
                    Command::Update { diff, mut trace } => {
                        trace.mark("Queue in Session channel");
                        let need_render = workflow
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
                        if new_transform == *transform {
                            return;
                        }
                        *transform = new_transform;
                        prepare_service.submit((new_transform, trace, None, Arc::clone(decoded)));
                    }
                    Command::ScopeResize {
                        new_height,
                        new_width,
                        mut trace,
                    } => {
                        trace.mark("Queue in Session channel");
                        trace.set_param("gram_w", new_width);
                        trace.set_param("gram_h", new_height);
                        *scope_size = Some((new_width, new_height));
                        // Wait for the rendered to be finished; the scope render will be  re-triggers a
                        // once it is available.
                        let Some(rendered) = rendered else {
                            *pending_scope_trace = Some(trace);
                            return;
                        };
                        scope_service.submit((rendered.clone(), new_width, new_height, trace));
                    }
                }
            }
            frame = prepare_stream.recv().fuse() => {
                let Some((new_source, trace, progress)) = frame else {
                    return;
                };
                *source = Some(new_source);
                self.render(trace, progress);
            }
            render_res = render_receiver.recv().fuse() =>{
                let Some((new_rendered, for_ui, trace)) = render_res else {
                    return;
                };
                *rendered = Some(new_rendered.clone());
                if let Err(e) = monitor_tx.force_send(( for_ui, trace))  {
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
                scope_service.submit((new_rendered.clone(), *width, *height, trace));
            },
            scope_res = scope_receiver.recv().fuse() =>{
                let Some((scope_graph, trace)) = scope_res else {
                    return;
                };
                if let Err(e) = scope_tx.force_send((scope_graph, trace))  {
                    warn!("Failed to send scope to UI: {e:#}");
                };
            },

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
}

impl SessionClient {
    pub fn get_workflow(&self) -> &Workflow {
        &self.workflow
    }

    pub fn get_transform(&self) -> MediaTransform {
        self.transform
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
    ScopeResize {
        new_width: usize,
        new_height: usize,
        trace: TraceEvent,
    },
}
