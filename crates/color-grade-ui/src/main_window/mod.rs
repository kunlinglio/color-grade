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
use gpui_kit::base::StyledExt as _;
use gpui_kit::*;
use library::Library;

use super::app::ColorGradeApp;
use color_grade_core::diagnostics::TraceEvent;
use color_grade_core::media::{Media, MediaSubscription};
use color_grade_core::path::ProjectRoot;
use color_grade_core::project::{OpenProgress, ProjectRuntimeHandler};
use color_grade_core::task::Progress;
use color_grade_core::thumbnail::ThumbnailManagerClient;
use crate::assets::AppIcon;

use super::components::{
    Alert, Button, DialogLayer, DialogWindowExt as _, Icon, ProgressBar, ProgressFactory, Text,
    TitleBar, h_floating_resizable, resizable_panel, v_floating_resizable, v_resizable,
};
use super::main_window::editor::Editor;
use super::theme::ColorTheme;
use super::{SettingsWindow, Theme, get_theme, set_theme};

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
}

impl MainWindow {
    fn new(
        cx: &mut Context<Self>,
        title: String,
        runtime: ProjectRuntimeHandler,
        project_path: ProjectRoot,
        media_sub: MediaSubscription,
        thumb_client: ThumbnailManagerClient,
    ) -> Self {
        let path = project_path.clone();
        let root = project_path.clone();

        cx.on_release(move |_, app| {
            ColorGradeApp::update_global(app, |cg_app, _| {
                cg_app.close_project(&root);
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

        let monitor = cx.new(|_cx| monitor::Monitor::new_empty());
        let library = cx.new(|cx| library::Library::new(media_sub, thumb_client, weak_this, cx));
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
        }
    }

    pub fn open(
        app: &mut App,
        runtime: ProjectRuntimeHandler,
        project_path: ProjectRoot,
        title: String,
        media_sub: MediaSubscription,
        thumb_client: ThumbnailManagerClient,
    ) {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                gpui_kit::Size {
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
        gpui_kit::open_window(options, app, |_window, app| {
            let main_window_handler = app.new(|cx| {
                MainWindow::new(cx, title, runtime, project_path, media_sub, thumb_client)
            });
            main_window_handler
        })
        .expect("Failed to open MainWindow");
    }

    fn open_media(&self, new: Arc<Media>, cx: &mut Context<Self>) {
        let runtime = self.runtime.clone();
        let progress = self.open_progress_factory.create(cx);
        cx.spawn(async move |this, cx| {
            let trace = TraceEvent::new("First Render");
            match runtime.open_media(new.clone(), trace, progress).await {
                Ok((client, scope_rx, monitor_rx)) => {
                    log_if_err!(
                        this.update_in(cx, move |main_window, window, cx| {
                            let editor = cx.new(|_| Editor::new(client, new));
                            main_window.inspector.update(cx, |inspector, cx| {
                                inspector.open(editor.clone(), cx, window);
                            });
                            main_window.monitor.update(cx, |monitor, cx| {
                                monitor.open(monitor_rx, cx, window);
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
                    let _ = this.update_in(cx, move |_main_window, window, cx| {
                        window.show_alert(cx, move || {
                            Alert::new()
                                .title("Failed to open media")
                                .description(message.clone())
                        });
                    });
                }
            }
        })
        .detach();
    }

    pub(super) fn close_media(&mut self, cx: &mut Context<Self>) {
        let runtime = self.runtime.clone();
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            match runtime.close_media().await {
                Ok(()) => {
                    let _ = this.update_in(cx, |main_window, window, cx| {
                        main_window.close_media_panels(window, cx);
                    });
                }
                Err(e) => {
                    let message = format!(
                        "The edits of the missing media could not be saved, caused by:\n{}\n\n\
                         The editor is still open and the edits remain in memory.",
                        format_error(&e)
                    );
                    let retry = this.clone();
                    let _ = this.update_in(cx, move |_, window, cx| {
                        window.show_alert(cx, move || {
                            let retry = retry.clone();
                            Alert::new()
                                .title("Failed to save edits")
                                .description(message.clone())
                                .ok_text("Retry")
                                .show_cancel("Keep Open")
                                .on_ok(move |_, cx| {
                                    let _ = retry
                                        .update(cx, |main_window, cx| main_window.close_media(cx));
                                    true
                                })
                        });
                    });
                }
            }
            Library::sync_missing_data(&library, cx).await;
        })
        .detach();
    }

    fn close_media_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.inspector.update(cx, |panel, cx| panel.close(cx));
        self.monitor.update(cx, |panel, cx| panel.close(window, cx));
        self.scopes.update(cx, |panel, cx| panel.close(window, cx));
        self.nodes.update(cx, |panel, cx| panel.close(cx));
        self.library.update(cx, |panel, cx| panel.close(cx));
        cx.notify();
    }
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let title_bar = TitleBar::new()
            .child(
                // Project Info
                div()
                    .flex()
                    .gap_4()
                    .child(Text::new(self.title.clone()).content())
                    .child(Text::new(self.path.to_string_lossy()).hint()),
            )
            .child(
                div()
                    .flex()
                    .child(
                        // Toggle button
                        Button::new("theme-toggle")
                            .child(
                                Icon::new(if theme.colors.is_dark {
                                    AppIcon::Sun
                                } else {
                                    AppIcon::Moon
                                })
                                .text_color(theme.colors.text.primary),
                            )
                            .on_click(move |_event, _window, cx| {
                                let mut current = get_theme(cx);
                                set_theme(
                                    if current.colors.is_dark {
                                        current.colors = ColorTheme::light();
                                        current
                                    } else {
                                        current.colors = ColorTheme::dark();
                                        current
                                    },
                                    cx,
                                );
                            }),
                    )
                    .child(
                        // Settings button
                        Button::new("open-settings")
                            .child(
                                Icon::new(AppIcon::Settings).text_color(theme.colors.text.primary),
                            )
                            .on_click(|_event, _window, cx| {
                                SettingsWindow::open(cx).expect("failed to open settings window");
                            }),
                    ),
            )
            .overlay(self.progress_bar.clone().into_any_element());

        div()
            .v_flex()
            .size_full()
            .bg(theme.colors.background.canvas)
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
