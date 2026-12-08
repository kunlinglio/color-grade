use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use futures::FutureExt;
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use rayon::ThreadPool;

use crate::diagnostics::TraceEvent;
use crate::media::MediaManager;
use crate::media::MediaSubscription;
use crate::project::session::SessionClient;
use crate::render;
use crate::render::{BackendFrame, RenderBackend, RenderList, RenderedFrame, ScopeGraph};
use crate::task::{FrameStream, Scheduler};
use crate::thumbnail::ThumbnailManager;
use crate::thumbnail::ThumbnailManagerClient;

use super::OpenProgress;
use super::session::Session;

/// The super heavy struct, saving all the source needed for a opening project.
pub struct ProjectRuntime {
    opened: Option<Session>,

    // Runtime Resources
    thread_pool: Arc<ThreadPool>,
    render_backend: Arc<dyn RenderBackend>,

    // Services
    media_manager: MediaManager,
    thumbnail_manager: ThumbnailManager,
    /// Scheduler to handle frame render requests
    render_service: Scheduler<
        (
            RenderList,
            BackendFrame,
            TraceEvent,
            Option<Arc<OpenProgress>>,
        ),
        (BackendFrame, Arc<RenderedFrame>, TraceEvent),
    >,
    /// Scheduler to handle scope render requests
    scope_service: Scheduler<(BackendFrame, usize, usize, TraceEvent), (ScopeGraph, TraceEvent)>,
}

impl ProjectRuntime {
    pub fn new(project_path: PathBuf, thread_pool: Arc<ThreadPool>) -> Self {
        let render_backend = render::new_backend(thread_pool.clone());
        let media_manager = MediaManager::new(project_path.clone(), thread_pool.clone());
        let thumbnail_manager = ThumbnailManager::new(thread_pool.clone(), render_backend.clone());
        let render_service = Scheduler::new(thread_pool.clone(), {
            let render_backend = render_backend.clone();
            move |(list, source, mut trace, progress): (
                RenderList,
                BackendFrame,
                TraceEvent,
                Option<Arc<OpenProgress>>,
            )| {
                trace.mark("Queue in Scheduler");
                let (frame, rendered, tile_event) =
                    render_backend.handle_render(list, source, progress.as_deref());
                trace.mark_with_event("Render", tile_event);
                (frame, rendered, trace)
            }
        });
        let scope_service = Scheduler::new(thread_pool.clone(), {
            let render_backend = render_backend.clone();
            move |(from, width, height, mut trace): (BackendFrame, usize, usize, TraceEvent)| {
                trace.mark("Queue in Scheduler");
                let (graph, detail) = render_backend.handle_scope(from, width, height);
                trace.mark_with_event("Render scopes", detail);
                (graph, trace)
            }
        });
        ProjectRuntime {
            opened: None,
            media_manager,
            thumbnail_manager,
            render_service,
            scope_service,
            thread_pool,
            render_backend,
        }
    }

    pub fn run(mut self) -> (ProjectRuntimeThread, ProjectRuntimeHandler) {
        let (quit_tx, quit_rx) = oneshot::channel();
        let (cmd_tx, cmd_rx) = mpsc::unbounded();
        self.media_manager.issue_scan();
        let handler = thread::Builder::new()
            .name(format!("Project Runtime").to_string())
            .spawn(move || self.main_loop(quit_rx, cmd_rx))
            .expect("Create thread failed!");
        (
            ProjectRuntimeThread {
                handler,
                quit_sender: quit_tx,
            },
            ProjectRuntimeHandler { cmd_sender: cmd_tx },
        )
    }

    fn main_loop(
        &mut self,
        quit_rx: oneshot::Receiver<()>,
        cmd_rx: mpsc::UnboundedReceiver<Command>,
    ) {
        futures::executor::block_on(async {
            let mut quit_rx = quit_rx.fuse();
            let mut cmd_rx = cmd_rx.fuse();
            loop {
                futures::select! {
                    _ = quit_rx => break,
                    command = cmd_rx.next() => {
                        match command {
                            Some(command) => { self.handle_command(command); }
                            None => break,
                        }
                    },
                    _ = self.media_manager.handle_event().fuse() => {},
                    _ = self.thumbnail_manager.handle_event().fuse() => {},
                    _ = async {
                        match &mut self.opened {
                            Some(session) => session.handle_event(
                                |render_list, source, trace, progress| {
                                    self.render_service.submit((
                                        render_list,
                                        source,
                                        trace,
                                        progress,
                                    ));
                                }
                            ).await,
                            None => std::future::pending::<()>().await,
                        }
                    }
                    .fuse() => {},
                }
            }
        });
    }

    fn handle_command(&mut self, cmd: Command) {
        // Inside this method, we can ignore all the send/recv failure, since the runtime may lives longer than UI
        match cmd {
            Command::SubscribeFrameStream(tx) => {
                let frame_stream = self.render_service.subscribe();
                let _ = tx.send(frame_stream);
            }
            Command::SubscribeScope(tx) => {
                let scope_stream = self.scope_service.subscribe();
                let _ = tx.send(scope_stream);
            }
            Command::RequestScope(from, width, height, mut trace) => {
                trace.mark("Queue in Runtime command channel");
                self.scope_service.submit((from, width, height, trace));
            }
            Command::SubscribeMedia(tx) => {
                let updater = self.media_manager.subscribe();
                let _ = tx.send(updater);
            }
            Command::SubscribeThumbnailClient(tx) => {
                let _ = tx.send(self.thumbnail_manager.client());
            }
            Command::OpenMedia {
                from,
                tx,
                mut trace,
                progress,
            } => {
                trace.mark("Queue in Runtime command channel");
                let Ok((session, session_client)) = Session::new(
                    from.clone(),
                    self.render_backend.clone(),
                    self.thread_pool.clone(),
                    trace,
                    progress,
                ) else {
                    error!("Failed to open media at {}", from.display());
                    todo!("Handle media open failed");
                };
                self.opened = Some(session);
                let _ = tx.send(session_client);
            }
        }
    }
}

pub struct ProjectRuntimeThread {
    handler: thread::JoinHandle<()>,
    quit_sender: oneshot::Sender<()>, // Only for sending quit command
}

impl ProjectRuntimeThread {
    pub fn quit(self) {
        let _ = self.quit_sender.send(());
        if let Err(_) = self.handler.join() {
            error!("ProjectRuntime thread panicked!")
        }
    }
}

/// Communicate handler from the UI and the ProjectRuntime
#[derive(Clone)]
pub struct ProjectRuntimeHandler {
    cmd_sender: mpsc::UnboundedSender<Command>,
}

impl ProjectRuntimeHandler {
    pub async fn subscribe_frame_stream(
        &self,
    ) -> FrameStream<(BackendFrame, Arc<RenderedFrame>, TraceEvent)> {
        let (tx, rx) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::SubscribeFrameStream(tx))
            .expect("Project Runtime thread should not quit");
        let frame_stream = rx.await.expect("Project Runtime thread should not quit");
        frame_stream
    }
    pub async fn subscribe_scope(&self) -> FrameStream<(ScopeGraph, TraceEvent)> {
        let (tx, rx) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::SubscribeScope(tx))
            .expect("Project Runtime thread should not quit");
        rx.await.expect("Project Runtime thread should not quit")
    }
    pub fn request_scope(
        &self,
        from: BackendFrame,
        width: usize,
        height: usize,
        trace: TraceEvent,
    ) {
        self.cmd_sender
            .unbounded_send(Command::RequestScope(from, width, height, trace))
            .expect("Project Runtime thread should not quit")
    }
    pub async fn listen_on_media(&self) -> MediaSubscription {
        let (tx, rx) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::SubscribeMedia(tx))
            .expect("Project Runtime thread should not quit");
        let media_updater = rx.await.expect("Project Runtime thread should not quit");
        media_updater
    }
    pub async fn subscribe_thumbnails(&self) -> ThumbnailManagerClient {
        let (tx, rx) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::SubscribeThumbnailClient(tx))
            .expect("Project Runtime thread should not quit");
        rx.await.expect("Project Runtime thread should not quit")
    }
    pub async fn open_media(
        &self,
        path: &Path,
        trace: TraceEvent,
        progress: Arc<OpenProgress>,
    ) -> SessionClient {
        let (tx, rx) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::OpenMedia {
                from: path.to_path_buf(),
                tx,
                trace,
                progress,
            })
            .expect("Project Runtime thread should not quit");
        rx.await.expect("Project Runtime thread should not quit")
    }
}

enum Command {
    // Subscribe commands: Bringing a Sender
    // TODO: Many subscribe only called once, may be we can delete these commands.
    SubscribeFrameStream(
        oneshot::Sender<FrameStream<(BackendFrame, Arc<RenderedFrame>, TraceEvent)>>,
    ),
    SubscribeScope(oneshot::Sender<FrameStream<(ScopeGraph, TraceEvent)>>),
    SubscribeMedia(oneshot::Sender<MediaSubscription>),
    SubscribeThumbnailClient(oneshot::Sender<ThumbnailManagerClient>),
    // Requests
    RequestScope(BackendFrame, usize, usize, TraceEvent),
    /// Open a new media.
    /// NOTE: This will discard old media
    OpenMedia {
        from: PathBuf,
        tx: oneshot::Sender<SessionClient>,
        trace: TraceEvent,
        progress: Arc<OpenProgress>,
    },
}
