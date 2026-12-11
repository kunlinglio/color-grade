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
use crate::render::{RenderBackend, RenderedFrame, ScopeGraph};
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
}

impl ProjectRuntime {
    pub fn new(project_path: PathBuf, thread_pool: Arc<ThreadPool>) -> Self {
        let render_backend = render::new_backend(thread_pool.clone());
        let media_manager = MediaManager::new(project_path.clone(), thread_pool.clone());
        let thumbnail_manager = ThumbnailManager::new(thread_pool.clone(), render_backend.clone());
        ProjectRuntime {
            opened: None,
            media_manager,
            thumbnail_manager,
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
                let Ok((session, session_client, scope_rx, monitor_rx)) = Session::new(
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
                let _ = tx.send((session_client, scope_rx, monitor_rx));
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
    ) -> (
        SessionClient,
        async_channel::Receiver<(ScopeGraph, TraceEvent)>,
        async_channel::Receiver<(Arc<RenderedFrame>, TraceEvent)>,
    ) {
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
    SubscribeMedia(oneshot::Sender<MediaSubscription>),
    SubscribeThumbnailClient(oneshot::Sender<ThumbnailManagerClient>),
    /// Open a new media.
    /// NOTE: This will discard old media
    OpenMedia {
        from: PathBuf,
        tx: oneshot::Sender<(
            SessionClient,
            async_channel::Receiver<(ScopeGraph, TraceEvent)>,
            async_channel::Receiver<(Arc<RenderedFrame>, TraceEvent)>,
        )>,
        trace: TraceEvent,
        progress: Arc<OpenProgress>,
    },
}
