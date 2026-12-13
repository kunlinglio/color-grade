use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use anyhow::Context;
use futures::FutureExt;
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use rayon::ThreadPool;

use crate::diagnostics::TraceEvent;
use crate::media::MediaSubscription;
use crate::media::{Media, MediaManager};
use crate::project::session::SessionClient;
use crate::render;
use crate::render::{RenderBackend, RenderedFrame, ScopeGraph};
use crate::thumbnail::ThumbnailManager;
use crate::thumbnail::ThumbnailManagerClient;

use super::session::Session;
use super::store::ProjectStore;
use super::{OpenProgress, ProjectSummary};

/// The super heavy struct, saving all the source needed for a opening project.
pub struct ProjectRuntime {
    /// (Relative path from root, session)
    opened: Option<(PathBuf, Session)>,
    root: PathBuf,

    // Runtime Resources
    thread_pool: Arc<ThreadPool>,
    render_backend: Arc<dyn RenderBackend>,
    store: ProjectStore,

    // Services
    media_manager: MediaManager,
    thumbnail_manager: ThumbnailManager,
}

impl ProjectRuntime {
    pub fn new(
        project_path: PathBuf,
        thread_pool: Arc<ThreadPool>,
    ) -> anyhow::Result<(
        ProjectRuntimeThread,
        ProjectRuntimeHandler,
        MediaSubscription,
        ThumbnailManagerClient,
        ProjectSummary,
    )> {
        let default_name = project_path.file_name().map_or_else(
            || "New Project".to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let render_backend = render::new_backend(thread_pool.clone());
        let media_manager = MediaManager::new(project_path.clone(), thread_pool.clone());
        let thumbnail_manager = ThumbnailManager::new(thread_pool.clone(), render_backend.clone());
        let (name, project_store) = ProjectStore::open_or_create(&project_path, &default_name)
            .context("Failed to create or open project db")?;
        let mut this = ProjectRuntime {
            root: project_path,
            opened: None,
            media_manager,
            thumbnail_manager,
            thread_pool,
            render_backend,
            store: project_store,
        };
        // subscribe
        let media_sub = this.media_manager.subscribe();
        let thumb_client = this.thumbnail_manager.client();
        // start to run
        let (quit_tx, quit_rx) = oneshot::channel();
        let (cmd_tx, cmd_rx) = mpsc::unbounded();
        let handler = thread::Builder::new()
            .name(format!("Project Runtime").to_string())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    this.main_loop(quit_rx, cmd_rx)
                }));
                if result.is_err() {
                    error!("Project Runtime thread panicked; aborting process");
                    std::process::abort();
                }
            })
            .expect("Create thread failed!");
        Ok((
            ProjectRuntimeThread {
                handler,
                quit_sender: quit_tx,
            },
            ProjectRuntimeHandler { cmd_sender: cmd_tx },
            media_sub,
            thumb_client,
            name,
        ))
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
                            Some((_, session)) => session.handle_event(
                            ).await,
                            None => std::future::pending::<()>().await,
                        }
                    }
                    .fuse() => {},
                }
            }
        });
        if let Some((rel_path, session)) = &self.opened {
            if let Err(e) = self.store.save_session(rel_path, &session.snapshot()) {
                error!("Failed to save session: {e:#}");
            }
        }
    }

    fn handle_command(&mut self, cmd: Command) {
        // Inside this method, we can ignore all the send/recv failure, since the runtime may lives longer than UI
        match cmd {
            Command::OpenMedia {
                from,
                tx,
                mut trace,
                progress,
            } => {
                trace.mark("Queue in Runtime command channel");
                // Save old session
                if let Some((rel_path, old)) = &self.opened {
                    // save old session automatically
                    let snap = old.snapshot();
                    if let Err(e) = self.store.save_session(rel_path, &snap) {
                        // FIXME: Popup an error dialog
                        error!("Failed to save session {}: {e:#}", old.path().display());
                        todo!("Handle save session failed");
                    };
                }
                // read new session snap
                let Ok(rel_path) = self.rel_from_root(&from.path) else {
                    // FIXME: Popup an error dialog
                    error!("Failed calculate relative path for {}", from.path.display());
                    todo!("Handle session recover failed");
                };
                let Ok(new_snap) = self.store.recover_session(&rel_path) else {
                    // FIXME: Popup an error dialog
                    error!("Failed to recover session at {}", rel_path.display());
                    todo!("Handle session recover failed");
                };
                // create new session
                let Ok((session, session_client, scope_rx, monitor_rx)) = Session::new(
                    from.clone(),
                    new_snap,
                    self.render_backend.clone(),
                    self.thread_pool.clone(),
                    trace,
                    progress,
                ) else {
                    // FIXME: Popup an error dialog
                    error!("Failed to open media at {}", from.path.display());
                    todo!("Handle media open failed");
                };
                let _ = std::mem::replace(&mut self.opened, Some((rel_path, session)));
                let _ = tx.send((session_client, scope_rx, monitor_rx));
            }
        }
    }

    fn rel_from_root(&self, media: &Path) -> anyhow::Result<PathBuf> {
        Ok(media
            .strip_prefix(&self.root)
            .with_context(|| {
                format!(
                    "Media {} is outside project {}",
                    media.display(),
                    self.root.display()
                )
            })?
            .to_path_buf())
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
    pub async fn open_media(
        &self,
        from: Arc<Media>,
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
                from,
                tx,
                trace,
                progress,
            })
            .expect("Project Runtime thread should not quit");
        rx.await.expect("Project Runtime thread should not quit")
    }
}

enum Command {
    /// Open a new media.
    /// NOTE: This will discard old media
    OpenMedia {
        from: Arc<Media>,
        tx: oneshot::Sender<(
            SessionClient,
            async_channel::Receiver<(ScopeGraph, TraceEvent)>,
            async_channel::Receiver<(Arc<RenderedFrame>, TraceEvent)>,
        )>,
        trace: TraceEvent,
        progress: Arc<OpenProgress>,
    },
}
