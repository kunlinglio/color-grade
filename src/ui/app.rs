use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use gpui_kit::*;
use rayon::ThreadPool;

use crate::project_manager::ProjectManager;
use crate::settings;

use super::{MainWindow, ProjectManagerWindow, init_theme};

pub struct ColorGradeApp {
    thread_pool: Arc<ThreadPool>,
    project_manager: ProjectManager,

    /// Project passed on the command line, opened automatically on startup.
    startup_project: Option<PathBuf>,
}

impl ColorGradeApp {
    pub fn new(global_store_root: &Path, startup_project: Option<PathBuf>) -> anyhow::Result<Self> {
        settings::init_settings();
        let thread_pool_builder = rayon::ThreadPoolBuilder::new()
            .num_threads(std::thread::available_parallelism().unwrap().get())
            .thread_name(|index| format!("Rayon worker for CG #{index}"))
            .spawn_handler(|thread| {
                let mut b = std::thread::Builder::new();
                if let Some(name) = thread.name() {
                    b = b.name(name.to_owned());
                }
                if let Some(size) = thread.stack_size() {
                    b = b.stack_size(size);
                }
                b.spawn(move || {
                    // Without this, our rendering task could starve the music and media service in background.
                    // So we add this to save terrible thread scheduling on Windows.
                    #[cfg(target_os = "windows")]
                    {
                        use windows_sys::Win32::System::Threading::{
                            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
                        };
                        unsafe {
                            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                        }
                    }
                    thread.run()
                })?;
                Ok(())
            });
        info!(
            "Color Grade Started. \n    Mode: {}, Version: {}",
            if cfg!(debug_assertions) {
                "Debug"
            } else {
                "Release"
            },
            env!("CARGO_PKG_VERSION")
        );
        fs::create_dir_all(global_store_root).unwrap();
        Ok(ColorGradeApp {
            thread_pool: Arc::new(thread_pool_builder.build().unwrap()),
            project_manager: ProjectManager::new(global_store_root)?,
            startup_project,
        })
    }

    pub fn run(self) {
        gpui_kit::application()
            .with_assets(gpui_kit::assets::AllAssets)
            .run(move |app| {
                // This must be called before using any GPUI Component features.
                gpui_kit::init(app);

                app.set_global(self);
                init_theme(app);

                // Quit the app once the last window has been closed.
                app.on_window_closed(|cx, _window_id| {
                    if cx.windows().is_empty() {
                        cx.quit();
                    }
                })
                .detach();

                ColorGradeApp::update_global(app, |cg_app, app| {
                    match &cg_app.startup_project.take() {
                        Some(project_path) => {
                            if let Err(e) = cg_app.open_project(project_path.clone(), app) {
                                error!("Failed to open project from args {e:#}");
                                cg_app.open_project_manager(app);
                            };
                        }
                        None => {
                            cg_app.open_project_manager(app);
                        }
                    }
                });

                // Get focus
                if settings::get_settings().focus_after_startup {
                    app.activate(true);
                }
            });
    }

    fn open_project_manager(&self, app: &mut App) {
        ProjectManagerWindow::open(app).expect("Failed to open Project Manager Window");
    }

    pub fn open_project(&mut self, path: PathBuf, app: &mut App) -> anyhow::Result<()> {
        let path = path
            .canonicalize()
            .with_context(|| format!("Project path {} contains illegal char", path.display()))?;
        let (project_handler, media_sub, thumb_client, title) = self
            .project_manager
            .open_project(path.clone(), self.thread_pool.clone())
            .with_context(|| format!("Failed to open project from {}", path.display()))?;
        MainWindow::open(app, project_handler, path, title, media_sub, thumb_client);
        Ok(())
    }

    pub fn close_project(&mut self, path: &Path) {
        self.project_manager.close_project(path);
    }
}

impl Global for ColorGradeApp {}
