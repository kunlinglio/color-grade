use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use futures::channel::mpsc;
use rayon::ThreadPool;

use crate::media::DecodedImage;
use crate::render::{BackendFrame, MediaTransform, RenderBackend, RenderList};
use crate::trace::TraceEvent;

use super::open_progress::OpenStage;
use super::{OpenProgress, Workflow, WorkflowDiff};

/// A opened or edited media inside a project.
pub(super) struct Session {
    cmd_tx: mpsc::UnboundedSender<Command>,
    cmd_rx: mpsc::UnboundedReceiver<Command>,

    // States for current session
    transform: MediaTransform,
    /// To avoid outdated `SourceReady` events
    transform_version: u64,
    /// The ONLY SOURCE OF TRUTH of workflow
    workflow: Workflow,

    // Resources
    render_backend: Arc<dyn RenderBackend>,
    thread_pool: Arc<ThreadPool>,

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
        let transform_version = 0u64;
        {
            let cmd_tx = cmd_tx.clone();
            let render_backend = render_backend.clone();
            let thread_pool = thread_pool.clone();
            let decoded = decoded.clone();
            thread_pool.spawn(move || {
                let (source, event) =
                    render_backend.prepare_source(decoded, &transform, Some(&progress));
                let mut trace = trace;
                trace.mark_with_event("Prepare Source", event);
                let _ = cmd_tx.unbounded_send(Command::SourceReady {
                    source,
                    trace,
                    progress: Some(progress),
                    version: transform_version,
                });
            });
        }

        let workflow = Workflow::default();
        let session = Session {
            cmd_tx: cmd_tx.clone(),
            cmd_rx,
            workflow: workflow.clone(),
            render_backend,
            thread_pool,
            decoded,
            transform,
            transform_version,
            source: None,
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
        let Ok(cmd) = self.cmd_rx.recv().await else {
            return;
        };
        match cmd {
            Command::Update { diff, mut trace } => {
                trace.mark("Queue in Session channel");
                let need_render = self
                    .workflow
                    .apply_diff(&diff)
                    .expect("The client has checked diff, here should not failed");
                if need_render {
                    self.render(trace, on_render, None);
                }
            }
            Command::UpdateTransform {
                transform,
                mut trace,
            } => {
                trace.mark("Queue in Session channel");
                if transform == self.transform {
                    return;
                }
                self.transform = transform;
                self.transform_version += 1;
                self.spawn_prepare(self.transform_version, trace);
            }
            Command::SourceReady {
                source,
                mut trace,
                progress,
                version,
            } => {
                trace.mark("Queue in Session channel");
                if version != self.transform_version {
                    // A stale prepare; drop it.
                    return;
                }
                self.source = Some(source);
                // The source is ready, so the first render is possible now.
                self.render(trace, on_render, progress);
            }
        }
    }

    fn spawn_prepare(&self, version: u64, mut trace: TraceEvent) {
        let cmd_tx = self.cmd_tx.clone();
        let backend = self.render_backend.clone();
        let pool = self.thread_pool.clone();
        let raw = self.decoded.clone();
        let transform = self.transform;
        pool.spawn(move || {
            // No progress UI for a transform re-prepare.
            let (source, event) = backend.prepare_source(raw, &transform, None);
            trace.mark_with_event("Prepare Source", event);
            let _ = cmd_tx.unbounded_send(Command::SourceReady {
                source,
                trace,
                progress: None,
                version,
            });
        });
    }

    fn render(
        &self,
        mut trace: TraceEvent,
        renderer: impl Fn(RenderList, BackendFrame, TraceEvent, Option<Arc<OpenProgress>>),
        progress: Option<Arc<OpenProgress>>,
    ) {
        // Wait for the source to be prepared; `Command::SourceReady` re-triggers
        // a render once it is available.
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
        let Ok(_) = self.cmd_tx.unbounded_send(Command::Update { diff, trace }) else {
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
    /// Sent by the background preparation task once the working-space frame is
    /// available.
    SourceReady {
        source: BackendFrame,
        trace: TraceEvent,
        progress: Option<Arc<OpenProgress>>,
        /// The transform version this source was prepared for.
        version: u64,
    },
}
