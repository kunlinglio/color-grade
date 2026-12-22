mod store;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use anyhow::Context;
use futures::FutureExt;
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use uuid::Uuid;

use color_grade_executor::ThreadPool;

use crate::media::MediaSubscription;
use crate::path::ProjectRoot;
use crate::project::{ProjectCover, ProjectRuntime, ProjectRuntimeThread};
use crate::project::{ProjectRuntimeHandler, ProjectSummary};
use crate::render::RenderedFrame;
use crate::settings::AppSettingsContext;
use crate::thumbnail::ThumbnailManagerClient;

use self::store::ProjectsStore;

pub struct ProjectEntry {
    pub uuid: Uuid,
    pub state: ProjectEntryState,
    pub name: String,
    /// UNIX Timestamp in ms
    pub created_at: i64,
    /// UNIX Timestamp in ms
    pub opened_at: i64,
    pub cover_thumb: Option<Arc<RenderedFrame>>,
}

pub enum ProjectEntryState {
    Opened {
        path: PathBuf,
    },
    Available {
        path: PathBuf,
    },
    Disconnected {
        known_path: PathBuf,
    },
    Error {
        known_path: PathBuf,
        reason: anyhow::Error,
    },
}

pub struct ProjectManager {
    thread_pool: Arc<ThreadPool>,
    /// Project path -> project runtime.
    opened: HashMap<String, ProjectRuntimeThread>,
    store: ProjectsStore,
    cover_tx: mpsc::UnboundedSender<ProjectCover>,
    app_settings: AppSettingsContext,
}

impl ProjectManager {
    /// Open the global database and spawn the manager thread.
    pub fn new(
        global_root: &Path,
        app_settings: AppSettingsContext,
        thread_pool: Arc<ThreadPool>,
    ) -> anyhow::Result<ProjectManagerHandler> {
        let (cover_tx, cover_rx) = mpsc::unbounded();
        let mut manager = Self {
            opened: HashMap::new(),
            thread_pool,
            store: ProjectsStore::open_or_create(global_root)
                .context("Failed to open or create ProjectManager db")?,
            cover_tx,
            app_settings,
        };

        let (quit_sender, quit_receiver) = oneshot::channel();
        let (cmd_sender, cmd_receiver) = mpsc::unbounded();
        let join = thread::Builder::new()
            .name("Project Manager".to_string())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    manager.main_loop(quit_receiver, cmd_receiver, cover_rx)
                }));
                if result.is_err() {
                    error!("Project Manager thread panicked; aborting process");
                    std::process::abort();
                }
            })
            .expect("Create thread failed!");

        Ok(ProjectManagerHandler {
            cmd_sender,
            join: Some(join),
            quit_sender: Some(quit_sender),
        })
    }

    fn main_loop(
        &mut self,
        quit_receiver: oneshot::Receiver<()>,
        cmd_receiver: mpsc::UnboundedReceiver<Command>,
        cover_receiver: mpsc::UnboundedReceiver<ProjectCover>,
    ) {
        let mut cover_receiver = futures::executor::block_on(async {
            let mut quit_receiver = quit_receiver.fuse();
            let mut cmd_receiver = cmd_receiver.fuse();
            let mut cover_receiver = cover_receiver.fuse();
            loop {
                futures::select! {
                    _ = quit_receiver => break,
                    command = cmd_receiver.next() => match command {
                        Some(command) => self.handle_command(command),
                        None => break,
                    },
                    cover = cover_receiver.next() => {
                        if let Some(cover) = cover {
                            self.apply_cover(cover);
                        }
                    },
                }
            }
            cover_receiver
        });

        for (_, runtime) in self.opened.drain() {
            runtime.quit();
        }
        // Runtimes publish their last cover while quitting; flush those updates
        // before the thread exits.
        while let Ok(cover) = cover_receiver.get_mut().try_recv() {
            self.apply_cover(cover);
        }
    }

    fn apply_cover(&mut self, cover: ProjectCover) {
        if let Err(e) = self
            .store
            .update_cover(&cover.uuid, &cover.image)
            .with_context(|| format!("Failed to save cover thumbnail for {}", cover.uuid))
        {
            warn!("{e:#}");
        }
    }

    fn handle_command(&mut self, command: Command) {
        match command {
            Command::OpenProject { path, reply } => {
                let result = self.open_project(path);
                // The caller may have gone away while the project was
                // opening; close it instead of leaking the runtime.
                if let Err(Ok((path, _, _, _, _, _))) = reply.send(result) {
                    self.close_project(&path);
                }
            }
            Command::CloseProject { path } => self.close_project(&path),
            Command::RemoveProject { uuid, reply } => {
                let result = self
                    .store
                    .remove_project(&uuid)
                    .context("Failed to remove project from project manager");
                let _ = reply.send(result);
            }
            Command::ListProject { tx } => {
                let error_tx = tx.clone();
                if let Err(e) = self.list_projects(tx) {
                    let _ = error_tx.try_send(Err(e));
                }
            }
        }
    }

    fn open_project(
        &mut self,
        path: PathBuf,
    ) -> anyhow::Result<(
        ProjectRoot,
        String,
        ProjectRuntimeHandler,
        MediaSubscription,
        ThumbnailManagerClient,
        async_channel::Receiver<bool>,
    )> {
        let root = ProjectRoot::new(&path)?;

        if self
            .opened
            .contains_key(&root.to_string_lossy().into_owned())
        {
            anyhow::bail!("Project {} already opened", root.display());
        }
        // record to db
        let (thread, handler, media_sub, thumb_client, dirty_rx, summary) = ProjectRuntime::new(
            root.clone(),
            self.thread_pool.clone(),
            self.cover_tx.clone(),
            self.app_settings.capture_for_project(),
        )
        .with_context(|| format!("Failed to create project runtime on {}", root.display()))?;
        let _ = self.store.open_or_create_project(&root, &summary)?;
        // the name will sync to project manager db later, so we do not need to write back here
        self.opened
            .insert(root.to_string_lossy().into_owned(), thread);
        Ok((
            root,
            summary.name,
            handler,
            media_sub,
            thumb_client,
            dirty_rx,
        ))
    }

    fn close_project(&mut self, path: &Path) {
        let rt = self
            .opened
            .remove(&path.to_string_lossy().into_owned())
            .expect("Closing a project that is not opened");
        rt.quit();
    }

    fn list_projects(
        &mut self,
        tx: async_channel::Sender<anyhow::Result<ProjectEntry>>,
    ) -> anyhow::Result<()> {
        let in_dbs = self
            .store
            .list_projects()
            .context("Failed to get project entries")?;
        for entry in in_dbs {
            let path = entry.path;
            match ProjectSummary::detect(&path) {
                Ok(Some(summary)) if summary.uuid == entry.uuid => {
                    self.store
                        .update_basic_info(
                            &summary.uuid,
                            Some(&summary.name),
                            Some(summary.created_at),
                        )
                        .context("Failed to sync project record")?;
                    if self
                        .opened
                        .contains_key(&path.to_string_lossy().into_owned())
                    {
                        let _ = tx.try_send(Ok(ProjectEntry {
                            uuid: summary.uuid,
                            state: ProjectEntryState::Opened { path },
                            name: summary.name,
                            created_at: summary.created_at,
                            opened_at: entry.opened_at,
                            cover_thumb: decode_cover_thumb(entry.cover_thumb),
                        }));
                    } else {
                        let _ = tx.try_send(Ok(ProjectEntry {
                            uuid: summary.uuid,
                            state: ProjectEntryState::Available { path },
                            name: summary.name,
                            created_at: summary.created_at,
                            opened_at: entry.opened_at,
                            cover_thumb: decode_cover_thumb(entry.cover_thumb),
                        }));
                    }
                }
                Ok(Some(_)) | Ok(None) => {
                    let _ = tx.try_send(Ok(ProjectEntry {
                        uuid: entry.uuid,
                        state: ProjectEntryState::Disconnected { known_path: path },
                        name: entry.name,
                        created_at: entry.created_at,
                        opened_at: entry.opened_at,
                        cover_thumb: decode_cover_thumb(entry.cover_thumb),
                    }));
                }
                Err(e) => {
                    let _ = tx.try_send(Ok(ProjectEntry {
                        uuid: entry.uuid,
                        state: ProjectEntryState::Error {
                            known_path: path,
                            reason: e,
                        },
                        name: entry.name,
                        created_at: entry.created_at,
                        opened_at: entry.opened_at,
                        cover_thumb: decode_cover_thumb(entry.cover_thumb),
                    }));
                }
            };
        }
        Ok(())
    }
}

fn decode_cover_thumb(buffer: Option<Vec<u8>>) -> Option<Arc<RenderedFrame>> {
    let buffer = buffer?;
    match RenderedFrame::from_png_thumbnail(&buffer) {
        Ok(frame) => Some(Arc::new(frame)),
        Err(e) => {
            warn!("Failed to decode cover thumbnail: {e:#}");
            None
        }
    }
}

pub struct ProjectManagerHandler {
    cmd_sender: mpsc::UnboundedSender<Command>,
    join: Option<thread::JoinHandle<()>>,
    quit_sender: Option<oneshot::Sender<()>>,
}

impl Clone for ProjectManagerHandler {
    fn clone(&self) -> Self {
        Self {
            cmd_sender: self.cmd_sender.clone(),
            join: None,
            quit_sender: None,
        }
    }
}

impl ProjectManagerHandler {
    pub async fn open_project(
        &self,
        path: PathBuf,
    ) -> anyhow::Result<(
        ProjectRoot,
        String,
        ProjectRuntimeHandler,
        MediaSubscription,
        ThumbnailManagerClient,
        async_channel::Receiver<bool>,
    )> {
        let (reply, response) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::OpenProject { path, reply })
            .expect("Project Manager thread should not quit");
        response
            .await
            .expect("Project Manager thread should not quit")
    }

    pub fn close_project(&self, path: &Path) {
        if let Err(e) = self.cmd_sender.unbounded_send(Command::CloseProject {
            path: path.to_path_buf(),
        }) {
            warn!("Failed to send CloseProject to Project Manager: {e:#}");
        }
    }

    pub fn list_projects(&self) -> async_channel::Receiver<anyhow::Result<ProjectEntry>> {
        let (tx, rx) = async_channel::unbounded();
        if let Err(e) = self
            .cmd_sender
            .unbounded_send(Command::ListProject { tx: tx.clone() })
        {
            let _ = tx.try_send(Err(anyhow::anyhow!("Project Manager thread has quit: {e}")));
        }
        rx
    }

    pub async fn remove_project(&self, uuid: Uuid) -> anyhow::Result<()> {
        let (reply, response) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::RemoveProject { uuid, reply })
            .map_err(|_| anyhow::anyhow!("Project Manager thread has quit"))?;
        response
            .await
            .map_err(|_| anyhow::anyhow!("Project Manager thread has quit"))?
    }

    pub fn shutdown(&mut self) {
        self.quit_thread();
    }

    fn quit_thread(&mut self) {
        if let Some(quit_sender) = self.quit_sender.take() {
            let _ = quit_sender.send(());
        }
        if let Some(join) = self.join.take() {
            if join.join().is_err() {
                error!("Project Manager thread panicked!");
            }
        }
    }
}

impl Drop for ProjectManagerHandler {
    fn drop(&mut self) {
        self.quit_thread();
    }
}

enum Command {
    OpenProject {
        path: PathBuf,
        reply: oneshot::Sender<
            anyhow::Result<(
                ProjectRoot,
                String,
                ProjectRuntimeHandler,
                MediaSubscription,
                ThumbnailManagerClient,
                async_channel::Receiver<bool>,
            )>,
        >,
    },
    CloseProject {
        path: PathBuf,
    },
    RemoveProject {
        uuid: Uuid,
        reply: oneshot::Sender<anyhow::Result<()>>,
    },
    ListProject {
        tx: async_channel::Sender<anyhow::Result<ProjectEntry>>,
    },
}
