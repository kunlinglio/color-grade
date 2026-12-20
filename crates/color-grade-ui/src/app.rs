use color_grade_core::diagnostics::format_error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::*;

use color_grade_core::project_manager::{ProjectManager, ProjectManagerHandler};
use color_grade_core::settings::{AppSettingsContext, SettingsStore};

use crate::components::Alert;

use super::assets::AppAssets;
use super::components::DialogAppExt as _;
use super::{MainWindow, ProjectManagerWindow, init_theme};

pub struct ColorGradeApp {
    project_manager: ProjectManagerHandler,
    app_settings: AppSettingsContext,

    /// Project passed on the command line, opened automatically on startup.
    startup_project: Option<PathBuf>,
}

impl ColorGradeApp {
    pub fn new(global_store_root: &Path, startup_project: Option<PathBuf>) -> anyhow::Result<Self> {
        fs::create_dir_all(global_store_root).unwrap();

        SettingsStore::init_settings(global_store_root);
        let app_settings = AppSettingsContext::new(SettingsStore::get_settings());

        let configured_threads = app_settings.resolve(|settings| &settings.thread_pool_size);
        let num_threads = if configured_threads == 0 {
            std::thread::available_parallelism().unwrap().get()
        } else {
            configured_threads.max(1)
        };

        let thread_pool_builder = rayon::ThreadPoolBuilder::new()
            .num_threads(num_threads)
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
        let thread_pool = Arc::new(thread_pool_builder.build().unwrap());

        info!(
            "Color Grade Started. \n    Mode: {}, Version: {}",
            if cfg!(debug_assertions) {
                "Debug"
            } else {
                "Release"
            },
            env!("CARGO_PKG_VERSION")
        );

        Ok(ColorGradeApp {
            project_manager: ProjectManager::new(
                global_store_root,
                app_settings.clone(),
                thread_pool,
            )?,
            app_settings,
            startup_project,
        })
    }

    pub fn run(self) {
        gpui_platform::application()
            .with_assets(AppAssets)
            .run(move |app| {
                // Initialize gpui-base globals used by inputs, overlays, and popovers.
                gpui_base::init(app);

                app.set_global(self);
                init_theme(app);

                crate::main_window::bind_keys(app);

                // Quit the app once the last window has been closed.
                app.on_window_closed(|cx, _window_id| {
                    if cx.windows().is_empty() {
                        cx.quit();
                    }
                })
                .detach();

                // app.on_app_quit(|cx| {
                //     ColorGradeApp::update_global(cx, |cg_app, _| cg_app.shutdown());
                //     async {}
                // })
                // .detach();

                ColorGradeApp::update_global(app, |cg_app, app| {
                    match cg_app.startup_project.take() {
                        Some(project_path) => {
                            let manager = cg_app.project_manager_handler();
                            app.spawn(async move |cx| {
                                match manager.open_project(project_path.clone()).await {
                                    Ok((
                                        path,
                                        title,
                                        handler,
                                        media_sub,
                                        thumb_client,
                                        dirty_rx,
                                    )) => {
                                        let open_task = cx.update(|app| {
                                            MainWindow::open(
                                                app,
                                                handler,
                                                path,
                                                title,
                                                media_sub,
                                                thumb_client,
                                                dirty_rx,
                                            )
                                        });
                                        cx.spawn(async move |_cx| {
                                            if let Err(e) = open_task.await {
                                                error!("Failed to open MainWindow: {e:#}");
                                            }
                                        })
                                        .detach();
                                    }
                                    Err(e) => {
                                        error!("Failed to open project from args {e:#}");
                                        let message = format!(
                                            "Failed to open project at {}, caused by:\n{}",
                                            project_path.display(),
                                            format_error(&e)
                                        );
                                        // No window exists yet, so the error gets a window of its
                                        // own and the Project Manager opens once it is acknowledged.
                                        cx.update(|app| {
                                            app.show_alert_window(|| {
                                                Alert::new()
                                                    .title("Failed to open project")
                                                    .description(message)
                                                    .on_ok(|_, app| {
                                                        ColorGradeApp::update_global(
                                                            app,
                                                            |cg_app, app| {
                                                                cg_app.open_project_manager(app)
                                                            },
                                                        );
                                                        true
                                                    })
                                            });
                                        });
                                    }
                                }
                            })
                            .detach();
                        }
                        None => {
                            cg_app.open_project_manager(app);
                        }
                    }
                });

                // Get focus
                if ColorGradeApp::global(app)
                    .app_settings
                    .resolve(|settings| &settings.focus_after_startup)
                {
                    app.activate(true);
                }
            });
    }

    pub(crate) fn open_project_manager(&self, app: &mut App) {
        if let Some(handle) = app
            .windows()
            .into_iter()
            .find(|handle| handle.downcast::<ProjectManagerWindow>().is_some())
        {
            let _ = handle.update(app, |_view, window, _app| window.activate_window());
            return;
        }
        ProjectManagerWindow::open(app, self.project_manager.clone());
    }

    pub fn project_manager_handler(&self) -> ProjectManagerHandler {
        self.project_manager.clone()
    }
}

impl Global for ColorGradeApp {}
