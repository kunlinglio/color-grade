mod store;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use anyhow::Context;
use futures::FutureExt;
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use rayon::ThreadPool;

use crate::media::MediaSubscription;
use crate::project::ProjectRuntimeHandler;
use crate::project::{ProjectRuntime, ProjectRuntimeThread};
use crate::thumbnail::ThumbnailManagerClient;

use self::store::ProjectsStore;

pub struct ProjectManager {
    /// Project path -> project runtime.
    opened: HashMap<String, ProjectRuntimeThread>,
    store: ProjectsStore,
}

impl ProjectManager {
    /// Open the global database and spawn the manager thread.
    pub fn new(global_root: &Path) -> anyhow::Result<ProjectManagerHandler> {
        let mut manager = Self {
            opened: HashMap::new(),
            store: ProjectsStore::open_or_create(global_root)
                .context("Failed to open or create ProjectManager db")?,
        };

        let (quit_sender, quit_receiver) = oneshot::channel();
        let (cmd_sender, cmd_receiver) = mpsc::unbounded();
        let join = thread::Builder::new()
            .name("Project Manager".to_string())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    manager.main_loop(quit_receiver, cmd_receiver)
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
    ) {
        futures::executor::block_on(async {
            let mut quit_receiver = quit_receiver.fuse();
            let mut cmd_receiver = cmd_receiver.fuse();
            loop {
                futures::select! {
                    _ = quit_receiver => break,
                    command = cmd_receiver.next() => match command {
                        Some(command) => self.handle_command(command),
                        None => break,
                    },
                }
            }
        });

        for (_, runtime) in self.opened.drain() {
            runtime.quit();
        }
    }

    fn handle_command(&mut self, command: Command) {
        match command {
            Command::OpenProject {
                path,
                thread_pool,
                reply,
            } => {
                let result = self.open_project(path, thread_pool);
                // The caller may have gone away while the project was
                // opening; close it instead of leaking the runtime.
                if let Err(Ok((path, _, _, _, _))) = reply.send(result) {
                    self.close_project(&path);
                }
            }
            Command::CloseProject { path } => self.close_project(&path),
        }
    }

    fn open_project(
        &mut self,
        path: PathBuf,
        thread_pool: Arc<ThreadPool>,
    ) -> anyhow::Result<(
        PathBuf,
        String,
        ProjectRuntimeHandler,
        MediaSubscription,
        ThumbnailManagerClient,
    )> {
        let path = path
            .canonicalize()
            .with_context(|| format!("Failed to canonicalize project path {}", path.display()))?;

        if self
            .opened
            .contains_key(&path.to_string_lossy().into_owned())
        {
            anyhow::bail!("Project {} already opened", path.display());
        }
        // record to db
        let default_name = path.file_name().map_or_else(
            || "New Project".to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let record = self.store.open_or_create_project(&path, &default_name)?;

        let (thread, handler, media_sub, thumb_client) =
            ProjectRuntime::new(path.clone(), thread_pool);
        self.opened
            .insert(path.to_string_lossy().into_owned(), thread);
        Ok((path, record.cached_name, handler, media_sub, thumb_client))
    }

    fn close_project(&mut self, path: &Path) {
        let rt = self
            .opened
            .remove(&path.to_string_lossy().into_owned())
            .expect("Closing a project that is not opened");
        rt.quit();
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
        thread_pool: Arc<ThreadPool>,
    ) -> anyhow::Result<(
        PathBuf,
        String,
        ProjectRuntimeHandler,
        MediaSubscription,
        ThumbnailManagerClient,
    )> {
        let (reply, response) = oneshot::channel();
        self.cmd_sender
            .unbounded_send(Command::OpenProject {
                path,
                thread_pool,
                reply,
            })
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

    pub fn shutdown(&mut self) {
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

enum Command {
    OpenProject {
        path: PathBuf,
        thread_pool: Arc<ThreadPool>,
        reply: oneshot::Sender<
            anyhow::Result<(
                PathBuf,
                String,
                ProjectRuntimeHandler,
                MediaSubscription,
                ThumbnailManagerClient,
            )>,
        >,
    },
    CloseProject {
        path: PathBuf,
    },
}
