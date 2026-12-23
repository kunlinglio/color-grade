mod editor;
mod inspector;
mod library;
mod monitor;
mod nodes;
mod scopes;

use color_grade_core::diagnostics::format_error;
use std::sync::Arc;

use anyhow::Context as _;
use futures::channel::mpsc;
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_base::StyledExt as _;

use color_grade_core::diagnostics::TraceEvent;
use color_grade_core::media::{Media, MediaSubscription};
use color_grade_core::path::ProjectRoot;
use color_grade_core::project::{OpenProgress, ProjectRuntimeHandler};
use color_grade_core::task::Progress;
use color_grade_core::thumbnail::ThumbnailManagerClient;

use crate::assets::AppIcon;

use super::app::ColorGradeApp;
use super::components::{
    Alert, Button, DialogLayer, DialogWindowExt as _, Dot, Icon, ProgressBar, ProgressFactory,
    Text, TitleBar, h_floating_resizable, resizable_panel, v_floating_resizable, v_resizable,
};
use super::main_window::editor::Editor;
use super::{SettingsWindow, Theme, get_theme};

actions!(color_grade, [Save]);

pub(crate) fn bind_keys(app: &mut App) {
    let save_binding = KeyBinding::load("secondary-s", Box::new(Save), None, false, None, app)
        .expect("Invalid save keybinding");
    app.bind_keys([save_binding]);
    app.on_action(|_: &Save, cx: &mut App| {
        let Some(window) = cx
            .active_window()
            .and_then(|window| window.downcast::<MainWindow>())
        else {
            return;
        };
        cx.defer(move |cx| {
            let _ = window.update(cx, |main_window, _window, cx| main_window.save(cx));
        });
    });
}

pub struct MainWindow {
    title: String,
    path: ProjectRoot,
    open_progress_factory: ProgressFactory<OpenProgress>,
    // Views
    monitor: Entity<monitor::Monitor>,
    library: Entity<library::Library>,
    nodes: Entity<nodes::Nodes>,
    inspector: Entity<inspector::Inspector>,
    scopes: Entity<scopes::Scopes>,
    progress_bar: Entity<ProgressBar>,

    /// Handler for communicating with ProjectRuntime
    runtime: ProjectRuntimeHandler,
    /// In-flight open request; dropping it cancels the previous selection.
    open_media_task: Option<Task<()>>,

    /// The editor of the currently opened media.
    editor: Option<Entity<Editor>>,

    /// Whether the project has unsaved edits, reported by the runtime.
    dirty: bool,
    _listen_dirty_task: Task<()>,
}

impl MainWindow {
    fn new(
        cx: &mut Context<Self>,
        title: String,
        runtime: ProjectRuntimeHandler,
        project_path: ProjectRoot,
        media_sub: MediaSubscription,
        thumb_client: ThumbnailManagerClient,
        dirty_rx: async_channel::Receiver<bool>,
    ) -> Self {
        let path = project_path.clone();
        let root = project_path.clone();

        cx.on_release(move |_, app| {
            ColorGradeApp::update_global(app, |cg_app, _| {
                cg_app.project_manager_handler().close_project(&root);
            });
        })
        .detach();

        let (progress_tx, progress_rx) = mpsc::unbounded();
        let progress_bar = cx.new(|cx| ProgressBar::new(progress_rx, cx));
        let open_progress_factory = ProgressFactory::new({
            let progress_bar = progress_bar.clone();
            move |cx| {
                let tx = progress_tx.clone();
                let progress = Arc::new(OpenProgress::new(Box::new(move || {
                    log_if_err!(
                        tx.unbounded_send(())
                            .context("Failed to send change to ProgressBar")
                    );
                })));
                progress_bar.update(cx, {
                    let weak = progress.weak();
                    move |this, cx| this.push(weak, cx)
                });
                progress
            }
        });

        let weak_this = cx.weak_entity();

        let _listen_dirty_task = cx.spawn(async move |this, cx| {
            while let Ok(dirty) = dirty_rx.recv().await {
                if this
                    .update(cx, |main_window, cx| {
                        if main_window.dirty != dirty {
                            main_window.dirty = dirty;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        let settings = runtime.settings();

        let monitor = cx.new(|cx| monitor::Monitor::new_empty(cx));
        let library =
            cx.new(|cx| library::Library::new(media_sub, thumb_client, weak_this, settings, cx));
        let nodes = cx.new(|cx| nodes::Nodes::new_empty(cx));
        let inspector = cx.new(|_cx| inspector::Inspector::new_empty());
        let scopes = cx.new(|_cx| scopes::Scopes::new_empty());

        MainWindow {
            path,
            title,
            progress_bar,
            monitor,
            library,
            nodes,
            inspector,
            scopes,
            runtime,
            open_progress_factory,
            editor: None,
            open_media_task: None,
            dirty: false,
            _listen_dirty_task,
        }
    }

    pub(crate) fn project_path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn open(
        app: &mut App,
        runtime: ProjectRuntimeHandler,
        project_path: ProjectRoot,
        title: String,
        media_sub: MediaSubscription,
        thumb_client: ThumbnailManagerClient,
        dirty_rx: async_channel::Receiver<bool>,
    ) -> Task<Result<WindowHandle<MainWindow>>> {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                gpui::Size {
                    height: 768.0.into(),
                    width: 1376.0.into(),
                },
                app,
            )),
            // Enable P3 mode to make GPUI activate color management
            use_display_p3: true,
            titlebar: Some(TitlebarOptions {
                title: Some("Color Grade".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(9.), px(9.))),
            }),
            app_owns_titlebar_drag: true,
            ..Default::default()
        };
        let open_task = app.open_window(options, |_window, app| {
            app.new(|cx| {
                MainWindow::new(
                    cx,
                    title,
                    runtime,
                    project_path,
                    media_sub,
                    thumb_client,
                    dirty_rx,
                )
            })
        });
        open_task
    }

    fn open_media(&mut self, new: Arc<Media>, cx: &mut Context<Self>) {
        let runtime = self.runtime.clone();
        let progress = self.open_progress_factory.create(cx);
        self.open_media_task = Some(cx.spawn(async move |this, cx| {
            // Drop the old session's command channel so the runtime can open the
            // next media, while keeping panels showing the previous state.
            // The session client will be dropped after new client opened.
            let _ = this.update(cx, |main_window, cx| {
                if let Some(editor) = main_window.editor.clone() {
                    editor.update(cx, |editor, _cx| editor.close_session());
                }
            });
            let trace = TraceEvent::new("First Render");
            match runtime.open_media(new.clone(), trace, progress).await {
                Ok((client, scope_rx, monitor_rx)) => {
                    log_if_err!(
                        this.update_in(cx, move |main_window, window, cx| {
                            let editor = cx.new(|_| Editor::new(client, new));
                            main_window.editor = Some(editor.clone());
                            main_window.inspector.update(cx, |inspector, cx| {
                                inspector.open(editor.clone(), cx, window);
                            });
                            let backend = main_window
                                .runtime
                                .settings()
                                .resolve(|settings| &settings.backend);
                            main_window.monitor.update(cx, |monitor, cx| {
                                monitor.open(monitor_rx, editor.clone(), backend, cx, window);
                            });
                            main_window.scopes.update(cx, |scopes, cx| {
                                scopes.open(scope_rx, editor.clone(), cx, window);
                            });
                            main_window.library.update(cx, |library, cx| {
                                library.open(editor.clone(), cx);
                            });
                            main_window.nodes.update(cx, |nodes, cx| {
                                nodes.open(editor, cx);
                            });
                            cx.notify();
                        },)
                            .context("Failed to install opened media in MainWindow",)
                    );
                }
                Err(e) => {
                    let message = format!(
                        "Failed to open {}, caused by:\n{}",
                        new.path.display(),
                        format_error(&e)
                    );
                    let _ = this.update_in(cx, move |main_window, window, cx| {
                        main_window.close_media(window, cx);
                        window.show_alert(cx, move || {
                            Alert::new()
                                .title("Failed to open media")
                                .description(message.clone())
                        });
                    });
                }
            }
        }));
    }

    pub(super) fn close_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.inspector.update(cx, |panel, cx| panel.close(cx));
        self.monitor.update(cx, |panel, cx| panel.close(window, cx));
        self.scopes.update(cx, |panel, cx| panel.close(window, cx));
        self.nodes.update(cx, |panel, cx| panel.close(cx));
        self.library.update(cx, |panel, cx| panel.close(cx));
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let error = match runtime.save().await {
                Ok(results) => {
                    let errors: Vec<_> = results
                        .into_iter()
                        .filter_map(Result::err)
                        .map(|e| format_error(&e))
                        .collect();
                    if errors.is_empty() {
                        return;
                    }
                    errors.join("\n")
                }
                Err(e) => format_error(&e),
            };
            let message = format!("Failed to save edits, caused by:\n{error}");
            let _ = this.update_in(cx, move |_, window, cx| {
                window.show_alert(cx, move || {
                    Alert::new()
                        .title("Failed to save edits")
                        .description(message.clone())
                });
            });
        })
        .detach();
    }
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let title_bar = TitleBar::new()
            .child(
                // Project Info
                Button::new("project-title")
                    .normal()
                    .p_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .relative()
                            .flex()
                            .child(
                                Text::new(self.title.clone())
                                    .content()
                                    .line_height(relative(1.0)),
                            )
                            .when(self.dirty, |el| el.child(Dot::new())),
                    )
                    .child(Text::new(self.path.to_string_lossy()).hint())
                    .tooltip(match self.dirty {
                        true => "Unsaved changes",
                        false => "Open project manager",
                    })
                    .on_click(|_event, _window, cx| {
                        ColorGradeApp::update_global(cx, |cg_app, app| {
                            cg_app.open_project_manager(app);
                        });
                    }),
            )
            .child(
                div().flex().child(
                    // Settings button
                    Button::new("open-settings")
                        .normal()
                        .p_1()
                        .tooltip("Settings")
                        .child(Icon::new(AppIcon::Settings).text_color(theme.colors.text.primary))
                        .on_click(|_event, _window, cx| {
                            SettingsWindow::open(cx);
                        }),
                ),
            )
            .overlay(self.progress_bar.clone().into_any_element());

        div()
            .v_flex()
            .size_full()
            .bg(theme.colors.background.canvas)
            .key_context("MainWindow")
            .child(title_bar)
            // Body
            .child(
                div().flex_1().min_h_0().p_1().pt_0().child(
                    h_floating_resizable("main-horizontal")
                        // Left: Library panel
                        .child(
                            resizable_panel()
                                .pr_0p5()
                                .size_range(px(100.)..Pixels::MAX)
                                .size(px(200.))
                                .child(floating_panel(&theme).child(self.library.clone())),
                        )
                        // Middle: Monitor panel and Nodes panel
                        .child(
                            resizable_panel().px_0p5().child(
                                v_floating_resizable("middle-vertical")
                                    // Monitor panel
                                    .child(
                                        resizable_panel()
                                            .size_range(px(200.)..Pixels::MAX)
                                            .pb_1()
                                            .child(self.monitor.clone()),
                                    )
                                    // Nodes panel
                                    .child(
                                        resizable_panel()
                                            .size_range(px(200.)..Pixels::MAX)
                                            .size(px(250.))
                                            .child(
                                                floating_panel(&theme).child(self.nodes.clone()),
                                            ),
                                    ),
                            ),
                        )
                        // Right: Inspector panel and Scope panel
                        .child(
                            resizable_panel()
                                .pl_0p5()
                                .size_range(px(280.)..px(2000.))
                                .size(px(390.))
                                .child(
                                    floating_panel(&theme).child(
                                        v_resizable("right-vertical")
                                            // Inspector panel
                                            .child(
                                                resizable_panel()
                                                    .size_range(px(200.)..Pixels::MAX)
                                                    .child(self.inspector.clone()),
                                            )
                                            // Scope panel
                                            .child(
                                                resizable_panel()
                                                    .size_range(px(200.)..Pixels::MAX)
                                                    .size(px(350.))
                                                    .child(self.scopes.clone()),
                                            ),
                                    ),
                                ),
                        ),
                ),
            )
            .child(DialogLayer::new())
    }
}

fn floating_panel(theme: &Theme) -> Div {
    div()
        .size_full()
        .overflow_hidden()
        .rounded(theme.radii.panel)
        .bg(theme.colors.background.surface)
}

fn panel_header() -> Div {
    div()
        .flex()
        .w_full()
        .px_2()
        .py_1()
        .items_center()
        .justify_between()
}
