use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use futures::FutureExt;
use futures::channel::mpsc;
use rayon::ThreadPool;

use crate::diagnostics::TraceEvent;
use crate::media::DecodedImage;
use crate::render::{BackendFrame, MediaTransform, RenderBackend, RenderList};
use crate::task::{FrameStream, Scheduler};

use super::open_progress::OpenStage;
use super::{OpenProgress, Workflow, WorkflowDiff};

type PrepareRequest = (
    MediaTransform,
    TraceEvent,
    Option<Arc<OpenProgress>>,
    Arc<DecodedImage>,
);
type PrepareResult = (BackendFrame, TraceEvent);

/// A opened or edited media inside a project.
pub(super) struct Session {
    cmd_rx: mpsc::UnboundedReceiver<Command>,

    // States for current session
    transform: MediaTransform,
    /// The ONLY SOURCE OF TRUTH of workflow
    workflow: Workflow,

    /// Single-flight, latest-wins source prepare service
    prepare_service: Scheduler<PrepareRequest, PrepareResult>,
    /// I know this name is kinda strange, but we are hacking it, right?
    prepare_stream: FrameStream<PrepareResult>,
    /// The open-progress carried through to the first render. Held here rather
    /// than in `PrepareResult`, so the scheduler's `last_published` does not keep
    /// the progress alive after the first render completes.
    progress: Option<Arc<OpenProgress>>,

    // Caches
    /// Cached decoded image to avoid expensive decoding.
    decoded: Arc<DecodedImage>,
    /// Cached working-colorspace frame produced by the backend's input transform.
    /// It is reused by every render of this media, so edits do not pay the
    /// expensive input transform again.
    source: Option<BackendFrame>,
}

impl Session {
    pub fn new(
        path: PathBuf,
        render_backend: Arc<dyn RenderBackend>,
        thread_pool: Arc<ThreadPool>,
        mut trace: TraceEvent,
        progress: Arc<OpenProgress>,
    ) -> anyhow::Result<(Self, SessionClient)> {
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

        let transform = MediaTransform::default();
        let mut prepare_service = Scheduler::new(thread_pool.clone(), {
            let backend = render_backend.clone();
            move |(transform, mut trace, progress, decoded): PrepareRequest| -> PrepareResult {
                let (source, event) =
                    backend.prepare_source(decoded, &transform, progress.as_deref());
                trace.mark_with_event("Prepare Source", event);
                (source, trace)
            }
        });
        prepare_service.submit((transform, trace, Some(progress.clone()), decoded.clone()));
        let prepare_stream = prepare_service.subscribe();

        let workflow = Workflow::default();
        let session = Session {
            cmd_rx,
            workflow: workflow.clone(),
            transform,
            prepare_service,
            prepare_stream,
            decoded,
            source: None,
            progress: Some(progress),
        };
        let client = SessionClient {
            cmd_tx,
            workflow,
            transform,
        };
        Ok((session, client))
    }

    pub async fn handle_event(
        &mut self,
        on_render: impl Fn(RenderList, BackendFrame, TraceEvent, Option<Arc<OpenProgress>>),
    ) {
        let Session {
            cmd_rx,
            transform,
            workflow,
            prepare_service,
            prepare_stream,
            decoded,
            source,
            progress,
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
                            self.render(trace, &on_render, None);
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
                }
            }
            frame = prepare_stream.next_frame().fuse() => {
                let Some((new_source, trace)) = frame else {
                    return;
                };
                *source = Some(new_source);
                let progress = progress.take();
                self.render(trace, &on_render, progress);
            }
        }
    }

    fn render(
        &self,
        mut trace: TraceEvent,
        renderer: &impl Fn(RenderList, BackendFrame, TraceEvent, Option<Arc<OpenProgress>>),
        progress: Option<Arc<OpenProgress>>,
    ) {
        // Wait for the source to be prepared; the transform stream re-triggers a
        // render once it is available.
        let Some(source) = &self.source else {
            return;
        };
        // TODO: Determine whether enable optimize by outer context
        match self.workflow.compile(true) {
            Ok(render_list) => {
                trace.mark("Compile workflow");
                renderer(render_list, source.clone(), trace, progress);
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
}
