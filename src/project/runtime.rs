use std::sync::Arc;
use std::thread;

use anyhow::Context;
use futures::FutureExt;
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use rayon::ThreadPool;
use uuid::Uuid;

use crate::diagnostics::TraceEvent;
use crate::media::MediaSubscription;
use crate::media::{Media, MediaManager};
use crate::path::{AbsolutePath, ProjectRelPath, ProjectRoot};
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
    opened: Option<(ProjectRelPath, Session)>,
    root: ProjectRoot,

    uuid: Uuid,
    cover_tx: mpsc::UnboundedSender<ProjectCover>,
    last_published_cover: Option<Vec<u8>>,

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
        root: ProjectRoot,
        thread_pool: Arc<ThreadPool>,
        cover_tx: mpsc::UnboundedSender<ProjectCover>,
    ) -> anyhow::Result<(
        ProjectRuntimeThread,
        ProjectRuntimeHandler,
        MediaSubscription,
        ThumbnailManagerClient,
        ProjectSummary,
    )> {
        let default_name = root.file_name().map_or_else(
            || "New Project".to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let render_backend = render::new_backend(thread_pool.clone());
        let media_manager = MediaManager::new(root.clone(), thread_pool.clone())?;
        let thumbnail_manager = ThumbnailManager::new(thread_pool.clone(), render_backend.clone());
        let (summary, project_store) = ProjectStore::open_or_create(&root, &default_name)
            .context("Failed to create or open project db")?;
        let mut this = ProjectRuntime {
            root,
            opened: None,
            uuid: summary.uuid,
            cover_tx,
            last_published_cover: None,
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
            summary,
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
        if let Some((rel_path, session)) = &mut self.opened {
            session.flush_pending_commands();
            if let Err(e) = self.store.save_edits(rel_path, &session.snapshot()) {
                error!("Failed to save edits: {e:#}");
            }
            let cover = Self::encode_cover(session);
            self.publish_cover(cover);
        };
    }

    fn encode_cover(session: &Session) -> Option<Vec<u8>> {
        match session.cover_thumbnail() {
            Ok(cover) => cover,
            Err(e) => {
                warn!("Failed to encode project cover thumbnail: {e:#}");
                None
            }
        }
    }

    fn publish_cover(&mut self, cover: Option<Vec<u8>>) {
        let Some(cover) = cover else {
            return;
        };
        if self.last_published_cover.as_deref() == Some(cover.as_slice()) {
            return;
        }
        if let Err(e) = self.cover_tx.unbounded_send(ProjectCover {
            uuid: self.uuid,
            image: cover.clone(),
        }) {
            warn!("Failed to send project cover thumbnail to Project Manager: {e}");
            return;
        }
        self.last_published_cover = Some(cover);
    }

    fn handle_command(&mut self, cmd: Command) {
        // Inside this method, we can ignore all the send/recv failure, since the runtime may lives longer than UI
        match cmd {
            Command::OpenMedia {
                from,
                tx,
                trace,
                progress,
            } => {
                let result = self
                    .open_media(from, trace, progress)
                    .context("Failed to open media");
                let _ = tx.send(result);
            }
            Command::CloseMedia { reply } => {
                let result = match &mut self.opened {
                    Some((rel_path, session)) => {
                        session.flush_pending_commands();
                        self.store
                            .save_edits(rel_path, &session.snapshot())
                            .with_context(|| {
                                format!("failed to save edits of {}", session.path().display())
                            })
                    }
                    None => Ok(()),
                };
                if result.is_ok() {
                    let cover = self
                        .opened
                        .as_ref()
                        .and_then(|(_, session)| Self::encode_cover(session));
                    self.publish_cover(cover);
                    self.opened = None;
                }
                let _ = reply.send(result);
            }
            Command::ListEditedMedia { reply } => {
                let edited = self.store.list_edited_media().unwrap_or_else(|e| {
                    error!("Failed to list edited media: {e:#}");
                    Vec::new()
                });
                let _ = reply.send(edited);
            }
        }
    }

    fn open_media(
        &mut self,
        from: Arc<Media>,
        mut trace: TraceEvent,
        progress: Arc<OpenProgress>,
    ) -> anyhow::Result<(
        SessionClient,
        async_channel::Receiver<(ScopeGraph, TraceEvent)>,
        async_channel::Receiver<(Arc<RenderedFrame>, TraceEvent)>,
    )> {
        trace.mark("Queue in Runtime command channel");
        if let Some((rel_path, old)) = &mut self.opened {
            old.flush_pending_commands();
            let edits = old.snapshot();
            self.store
                .save_edits(rel_path, &edits)
                .with_context(|| format!("failed to save edits of {}", old.path().display()))?;
            // TODO: Move this really heavy encode step to avoid stuck the runtime thread
            let cover = Self::encode_cover(old);
            self.publish_cover(cover);
        };

        let rel_path = self.rel_from_root(&from.path)?;
        let edits = self
            .store
            .load_edits(&rel_path)
            .with_context(|| format!("failed to load edits at {}", rel_path.display()))?;
        let (session, session_client, scope_rx, monitor_rx) = Session::new(
            from.clone(),
            edits,
            self.render_backend.clone(),
            self.thread_pool.clone(),
            trace,
            progress,
        )
        .with_context(|| format!("failed to open media {}", from.path.display()))?;

        let _ = std::mem::replace(&mut self.opened, Some((rel_path, session)));
        Ok((session_client, scope_rx, monitor_rx))
    }

    fn rel_from_root(&self, media: &AbsolutePath) -> anyhow::Result<ProjectRelPath> {
        self.root.relativize(media)
    }
}

pub struct ProjectCover {
    pub uuid: Uuid,
    /// Encoded PNG bytes
    pub image: Vec<u8>,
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
    ) -> anyhow::Result<(
        SessionClient,
        async_channel::Receiver<(ScopeGraph, TraceEvent)>,
        async_channel::Receiver<(Arc<RenderedFrame>, TraceEvent)>,
    )> {
        let (tx, rx) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::OpenMedia {
                from,
                tx,
                trace,
                progress,
            })
            .map_err(|_| anyhow::anyhow!("Project Runtime thread has quit"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("Project Runtime thread has quit"))?
    }

    pub async fn close_media(&self) -> anyhow::Result<()> {
        let (reply, rx) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::CloseMedia { reply })
            .map_err(|_| anyhow::anyhow!("Project Runtime thread has quit"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("Project Runtime thread has quit"))?
    }

    pub async fn list_edited_media(&self) -> Vec<ProjectRelPath> {
        let (reply, rx) = oneshot::channel();
        if self
            .cmd_sender
            .unbounded_send(Command::ListEditedMedia { reply })
            .is_err()
        {
            return Vec::new();
        }
        rx.await.unwrap_or_default()
    }
}

enum Command {
    /// Open a new media.
    /// NOTE: This will discard old media
    OpenMedia {
        from: Arc<Media>,
        tx: oneshot::Sender<
            anyhow::Result<(
                SessionClient,
                async_channel::Receiver<(ScopeGraph, TraceEvent)>,
                async_channel::Receiver<(Arc<RenderedFrame>, TraceEvent)>,
            )>,
        >,
        trace: TraceEvent,
        progress: Arc<OpenProgress>,
    },
    CloseMedia {
        reply: oneshot::Sender<anyhow::Result<()>>,
    },
    ListEditedMedia {
        reply: oneshot::Sender<Vec<ProjectRelPath>>,
    },
}
