use std::collections::HashMap;
use std::sync::Arc;
use std::thread;

use anyhow::Context;
use futures::FutureExt;
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use futures::executor::LocalSpawner;
use futures::future::RemoteHandle;
use futures::stream::FuturesUnordered;
use futures::task::SpawnExt;
use uuid::Uuid;

use color_grade_executor::ThreadPool;

use crate::diagnostics::TraceEvent;
use crate::media::{LibraryItem, MediaSubscription};
use crate::media::{Media, MediaManager};
use crate::path::{AbsolutePath, ProjectRelPath, ProjectRoot};
use crate::project::session::SessionClient;
use crate::render;
use crate::render::{RenderBackend, RenderedFrame, ScopeGraph};
use crate::settings::ProjectSettingsContext;
use crate::thumbnail::ThumbnailManager;
use crate::thumbnail::ThumbnailManagerClient;

use super::export::{ExportOptions, ExportProgress, ExportResult, ExportTask};
use super::session::Session;
use super::store::ProjectStore;
use super::{OpenProgress, ProjectSummary, SessionSnapshot};

struct OpenedSession {
    rel_path: ProjectRelPath,
    task: RemoteHandle<(
        SessionSnapshot,
        oneshot::Receiver<anyhow::Result<Option<Vec<u8>>>>,
    )>,
    save_tx: async_channel::Sender<oneshot::Sender<SessionSnapshot>>,
    baseline_tx: async_channel::Sender<SessionSnapshot>,
    dirty_rx: async_channel::Receiver<bool>,
    dirty: bool,
}

/// The super heavy struct, saving all the source needed for a opening project.
pub struct ProjectRuntime {
    uuid: Uuid,
    root: ProjectRoot,
    cover_tx: mpsc::UnboundedSender<ProjectCover>,

    opened: Option<OpenedSession>,

    /// For quit sessions
    to_save: HashMap<ProjectRelPath, SessionSnapshot>,
    /// The cover will be publish when saving
    cover_to_save: Option<Vec<u8>>,
    pending_covers: FuturesUnordered<oneshot::Receiver<anyhow::Result<Option<Vec<u8>>>>>,

    // Runtime Resources
    thread_pool: Arc<ThreadPool>,
    render_backend: Arc<dyn RenderBackend>,
    store: ProjectStore,
    settings: Arc<ProjectSettingsContext>,
    export_task: Option<(ExportTask, oneshot::Sender<ExportResult>)>,

    // Services
    media_manager: MediaManager,
    thumbnail_manager: ThumbnailManager,
}

impl ProjectRuntime {
    pub fn new(
        root: ProjectRoot,
        thread_pool: Arc<ThreadPool>,
        cover_tx: mpsc::UnboundedSender<ProjectCover>,
        project_settings: ProjectSettingsContext,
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
        let project_settings = Arc::new(project_settings);
        let render_backend = render::new_backend(
            thread_pool.clone(),
            &project_settings.resolve(|settings| &settings.backend),
        );
        let (mut media_manager, media_sub) = MediaManager::new(root.clone(), thread_pool.clone())?;
        let thumbnail_manager = ThumbnailManager::new(
            thread_pool.clone(),
            render_backend.clone(),
            &project_settings,
        );
        let (summary, project_store) = ProjectStore::open_or_create(&root, &default_name)
            .context("Failed to create or open project db")?;
        media_manager.set_edit_state(
            project_store.list_edited_media().unwrap_or_else(|e| {
                error!("Failed to list edited media: {e:#}");
                Vec::new()
            }),
            std::iter::empty(),
        );
        let mut this = ProjectRuntime {
            root,
            to_save: HashMap::new(),
            pending_covers: FuturesUnordered::new(),
            opened: None,
            uuid: summary.uuid,
            cover_tx,
            cover_to_save: None,
            media_manager,
            thumbnail_manager,
            thread_pool,
            export_task: None,
            render_backend,
            store: project_store,
            settings: project_settings.clone(),
        };
        // subscribe
        let thumb_client = this.thumbnail_manager.client();
        // start to run
        let (quit_tx, quit_rx) = oneshot::channel();
        let (cmd_tx, cmd_rx) = mpsc::unbounded();
        let handler = thread::Builder::new()
            .name(format!("Project Runtime").to_string())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut pool = futures::executor::LocalPool::new();
                    let spawner = pool.spawner();

                    pool.run_until(async { this.main_loop(&spawner, quit_rx, cmd_rx).await });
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
            ProjectRuntimeHandler {
                cmd_sender: cmd_tx,
                settings: project_settings,
            },
            media_sub,
            thumb_client,
            summary,
        ))
    }

    async fn main_loop(
        &mut self,
        spawner: &LocalSpawner,
        quit_rx: oneshot::Receiver<()>,
        cmd_rx: mpsc::UnboundedReceiver<Command>,
    ) {
        let mut quit_rx = quit_rx.fuse();
        let mut cmd_rx = cmd_rx.fuse();
        loop {
            futures::select! {
                _ = quit_rx => break,
                command = cmd_rx.next() => {
                    match command {
                        Some(command) => { self.handle_command(command, spawner).await; }
                        None => break,
                    }
                },
                cover = async {
                    if self.pending_covers.is_empty() {
                        std::future::pending().await
                    } else {
                        self.pending_covers.next().await
                    }
                }.fuse() => {
                    let Some(Ok(cover)) = cover else {
                        continue;
                    };
                    let cover = match cover {
                        Ok(cover) => cover,
                        Err(e) => {
                            warn!("Render Cover pending task failed {e:#}");
                            continue;
                        }
                    };
                    let Some(cover) = cover else {
                        continue;
                    };
                    self.cover_to_save = Some(cover);
                }
                dirty = async {
                    let Some(opened) = &self.opened else {
                        return std::future::pending().await;
                    };
                    match opened.dirty_rx.recv().await {
                        Ok(dirty) => dirty,
                        Err(_) => std::future::pending().await,
                    }
                }.fuse() => {
                    let changed = self.opened.as_mut().is_some_and(|opened| {
                        if opened.dirty == dirty {
                            false
                        } else {
                            opened.dirty = dirty;
                            true
                        }
                    });
                    if changed {
                        self.publish_edit_state();
                    }
                },
                export_res = async {
                    let Some((task, _tx)) = self.export_task.as_mut() else {
                        return std::future::pending().await;
                    };
                    task.result().await
                }.fuse() => {
                    let (_task, tx) = self.export_task.take().unwrap();
                    let _ = tx.send(export_res);
                },
                _ = self.media_manager.handle_event().fuse() => {},
                _ = self.thumbnail_manager.handle_event().fuse() => {},
            }
        }
    }

    fn is_saved(&mut self, rel_path: &ProjectRelPath, snapshot: &SessionSnapshot) -> bool {
        self.store
            .load_edits(rel_path)
            .is_ok_and(|saved| saved == *snapshot)
    }

    fn publish_edit_state(&mut self) {
        let saved = self.store.list_edited_media().unwrap_or_else(|e| {
            error!("Failed to list edited media: {e:#}");
            Vec::new()
        });
        let mut dirty: Vec<ProjectRelPath> = self.to_save.keys().cloned().collect();
        if let Some(opened) = &self.opened
            && opened.dirty
        {
            dirty.push(opened.rel_path.clone());
        }
        self.media_manager.set_edit_state(saved, dirty);
    }

    async fn handle_command(&mut self, cmd: Command, spawner: &LocalSpawner) {
        // Inside this method, we can ignore all the send/recv failure, since the runtime may lives longer than UI
        match cmd {
            Command::OpenMedia {
                from,
                tx,
                trace,
                progress,
            } => {
                let result = self
                    .open_media(from, trace, progress, spawner)
                    .await
                    .context("Failed to open media");
                self.publish_edit_state();
                let _ = tx.send(result);
            }
            Command::Save { tx } => {
                info!("Saving project {}...", self.root.display());
                // Check if session closed
                if let Some(opened) = &mut self.opened {
                    if let Some((snapshot, cover_rx)) = (&mut opened.task).fuse().now_or_never() {
                        let opened = self.opened.take().unwrap();
                        if !self.is_saved(&opened.rel_path, &snapshot) {
                            self.to_save.insert(opened.rel_path, snapshot);
                        }
                        self.pending_covers.push(cover_rx);
                    }
                }

                // Save edits in to_save
                let to_save = std::mem::take(&mut self.to_save);
                let mut results = Vec::new();
                for (rel_path, edits) in to_save {
                    match self.store.save_edits(&rel_path, &edits) {
                        Ok(()) => results.push(Ok(())),
                        Err(e) => {
                            // put back to avoid lose edit
                            self.to_save.insert(rel_path, edits);
                            results.push(Err(e));
                        }
                    }
                }

                // Save edits in opened session
                let snapshot_to_save = 'save: {
                    let Some(opened) = &self.opened else {
                        break 'save Ok(None);
                    };
                    let rel_path = opened.rel_path.clone();
                    let (snap_tx, snap_rx) = oneshot::channel();
                    if let Err(e) = opened.save_tx.force_send(snap_tx) {
                        break 'save Err(anyhow::anyhow!(
                            "Failed to send save command to session: {e}"
                        ));
                    }
                    match snap_rx.await {
                        Ok(snapshot) => Ok(Some((rel_path, snapshot))),
                        Err(_) => Err(anyhow::anyhow!("Session quit before replying snapshot")),
                    }
                };
                match snapshot_to_save {
                    Ok(Some((rel_path, snapshot))) => {
                        let store_result = if self.is_saved(&rel_path, &snapshot) {
                            Ok(())
                        } else {
                            self.store.save_edits(&rel_path, &snapshot)
                        };
                        if store_result.is_ok()
                            && let Some(opened) = &mut self.opened
                            && opened.rel_path == rel_path
                        {
                            opened.dirty = false;
                            let _ = opened.baseline_tx.force_send(snapshot);
                        }
                        results.push(store_result);
                    }
                    Ok(None) => {}
                    Err(e) => results.push(Err(e)),
                }

                // Save project cover
                // TODO: We need a more sesible method to choose covers
                if let Some(cover) = self.cover_to_save.take() {
                    if let Err(e) = self.cover_tx.unbounded_send(ProjectCover {
                        uuid: self.uuid,
                        image: cover.clone(),
                    }) {
                        warn!("Failed to send project cover thumbnail to Project Manager: {e}");
                    }
                }

                info!("Project {} saved!", self.root.display());
                self.publish_edit_state();
                let _ = tx.send(results);
            }
            Command::ListMedias { tx } => {
                let items = self.media_manager.list_media();
                let _ = tx.send(items);
            }
            Command::Export {
                medias,
                options,
                res_tx,
                progress,
            } => {
                // Resolve the latest snapshot for each media:
                // opened session (live) > pending edits in memory > saved edits in store.
                let opened_snapshot = 'opened: {
                    let Some(opened) = &self.opened else {
                        break 'opened Ok(None);
                    };
                    let rel_path = opened.rel_path.clone();
                    let (snap_tx, snap_rx) = oneshot::channel();
                    if let Err(e) = opened.save_tx.force_send(snap_tx) {
                        break 'opened Err(anyhow::anyhow!(
                            "Failed to send snapshot command to session: {e}"
                        ));
                    }
                    match snap_rx.await {
                        Ok(snapshot) => Ok(Some((rel_path, snapshot))),
                        Err(_) => Err(anyhow::anyhow!("Session quit before replying snapshot")),
                    }
                };
                let opened_snapshot = match opened_snapshot {
                    Ok(snapshot) => snapshot,
                    Err(e) => {
                        error!("Failed to request snapshot from opened session for export: {e:#}");
                        None
                    }
                };
                let mut medias_with_snapshots = Vec::with_capacity(medias.len());
                for media in medias {
                    let snapshot = match self.rel_from_root(&media.path) {
                        Ok(rel_path) => {
                            if let Some((opened_rel_path, snapshot)) = &opened_snapshot
                                && *opened_rel_path == rel_path
                            {
                                snapshot.clone()
                            } else if let Some(snapshot) = self.to_save.get(&rel_path) {
                                snapshot.clone()
                            } else {
                                match self.store.load_edits(&rel_path) {
                                    Ok(snapshot) => snapshot,
                                    Err(e) => {
                                        error!(
                                            "Failed to load edits for export media {}: {e:#}",
                                            media.path.display()
                                        );
                                        SessionSnapshot::default()
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            error!(
                                "Failed to locate export media {} in project root: {e:#}",
                                media.path.display()
                            );
                            SessionSnapshot::default()
                        }
                    };
                    medias_with_snapshots.push((media, snapshot));
                }
                let task = ExportTask::new(
                    self.thread_pool.clone(),
                    medias_with_snapshots,
                    options,
                    self.settings
                        .resolve(|settings| &settings.default_output_color_space),
                    progress,
                );
                self.export_task = Some((task, res_tx));
            }
        }
    }

    async fn open_media(
        &mut self,
        from: Arc<Media>,
        mut trace: TraceEvent,
        progress: Arc<OpenProgress>,
        spawner: &LocalSpawner,
    ) -> anyhow::Result<(
        SessionClient,
        async_channel::Receiver<(ScopeGraph, TraceEvent)>,
        async_channel::Receiver<(Arc<RenderedFrame>, TraceEvent)>,
    )> {
        trace.mark("Queue in Runtime command channel");
        if let Some(opened) = self.opened.take() {
            let OpenedSession { rel_path, task, .. } = opened;
            let (snapshot, cover_rx) = task.await;
            if !self.is_saved(&rel_path, &snapshot) {
                self.to_save.insert(rel_path, snapshot);
            }
            self.pending_covers.push(cover_rx);
        };

        let rel_path = self.rel_from_root(&from.path)?;
        let saved = self
            .store
            .load_edits(&rel_path)
            .with_context(|| format!("failed to load edits at {}", rel_path.display()))?;
        // Keep the pending edits in `to_save` until the new session is actually
        // created, so a failed open never discards them.
        let edits = self
            .to_save
            .get(&rel_path)
            .cloned()
            .unwrap_or_else(|| saved.clone());
        let initially_dirty = edits != saved;
        let (dirty_tx, dirty_rx) = async_channel::unbounded();
        let (session, session_client, scope_rx, monitor_rx) = Session::new(
            from.clone(),
            edits,
            saved,
            dirty_tx,
            self.render_backend.clone(),
            self.thread_pool.clone(),
            trace,
            progress,
            self.settings.clone(),
        )
        .with_context(|| format!("failed to open media {}", from.path.display()))?;
        let (save_tx, save_rx) = async_channel::unbounded();
        let (baseline_tx, baseline_rx) = async_channel::unbounded();
        let (fut, handle) = session.main_loop(save_rx, baseline_rx).remote_handle();
        if let Err(e) = spawner.spawn(fut) {
            return Err(anyhow::anyhow!("Failed to spawn session task: {e}"));
        }

        self.to_save.remove(&rel_path);
        self.opened = Some(OpenedSession {
            rel_path,
            task: handle,
            save_tx,
            baseline_tx,
            dirty_rx,
            dirty: initially_dirty,
        });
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
    /// Settings captured when this runtime was created.
    settings: Arc<ProjectSettingsContext>,
}

impl ProjectRuntimeHandler {
    pub fn settings(&self) -> &ProjectSettingsContext {
        &self.settings
    }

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

    pub async fn save(&self) -> anyhow::Result<Vec<anyhow::Result<()>>> {
        let (tx, rx) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::Save { tx })
            .map_err(|_| anyhow::anyhow!("Project Runtime thread has quit"))?;
        Ok(rx
            .await
            .map_err(|_| anyhow::anyhow!("Project Runtime thread has quit"))?)
    }

    pub async fn list_media(&self) -> anyhow::Result<Vec<LibraryItem>> {
        let (tx, rx) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::ListMedias { tx })
            .map_err(|_| anyhow::anyhow!("Project Runtime thread has quit"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("Project Runtime thread has quit"))
    }

    pub async fn export(
        &self,
        medias: Vec<Arc<Media>>,
        options: ExportOptions,
        progress: Arc<ExportProgress>,
    ) -> anyhow::Result<ExportResult> {
        let (tx, rx) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::Export {
                medias,
                options,
                res_tx: tx,
                progress,
            })
            .map_err(|_| anyhow::anyhow!("Project Runtime thread has quit"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("Project Runtime thread has quit"))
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
    ListMedias {
        tx: oneshot::Sender<Vec<LibraryItem>>,
    },
    Export {
        medias: Vec<Arc<Media>>,
        options: ExportOptions,
        res_tx: oneshot::Sender<ExportResult>,
        progress: Arc<ExportProgress>,
    },
    Save {
        tx: oneshot::Sender<Vec<anyhow::Result<()>>>,
    },
}
