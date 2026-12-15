use crate::diagnostics::format_error;
use gpui_kit::base::StyledExt as _;
use gpui_kit::*;

use super::app::ColorGradeApp;
use super::components::Alert;
use crate::ui::assets::AppIcon;
use crate::ui::components::{Button, DialogLayer, DialogWindowExt as _, Icon, Text, TitleBar};
use crate::ui::get_theme;

use super::{MainWindow, SettingsWindow};

pub struct ProjectManagerWindow {}

impl ProjectManagerWindow {
    fn new() -> Self {
        ProjectManagerWindow {}
    }
    pub fn open(app: &mut App) -> Result<(AnyWindowHandle, Entity<Self>)> {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                gpui_kit::Size {
                    height: 300.0.into(),
                    width: 400.0.into(),
                },
                app,
            )),
            titlebar: Some(TitlebarOptions {
                title: Some("Color Grade Project Manager".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(9.), px(7.))),
            }),
            app_owns_titlebar_drag: true,
            ..Default::default()
        };
        gpui_kit::open_window(options, app, |_window: &mut Window, app| {
            app.new(|_cx| ProjectManagerWindow::new())
        })
    }

    pub(super) fn show_open_error(app: &mut App, handle: AnyWindowHandle, message: String) {
        let _ = app.update_window(handle, move |_view, window, app| {
            window.defer(app, move |window, app| {
                window.show_alert(app, move || {
                    Alert::new()
                        .title("Failed to open project")
                        .description(message.clone())
                });
            });
        });
    }

    fn open_project(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let handle = window.window_handle();
        cx.on_next_frame(window, move |_this, _window, cx| {
            let rx = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Choose a folder for the new project".into()),
            });

            cx.spawn(async move |_this, cx| {
                let Ok(Ok(Some(paths))) = rx.await else {
                    return;
                };
                let Some(project_path) = paths.into_iter().next() else {
                    return;
                };

                let (manager, thread_pool) = cx.update(|app| {
                    ColorGradeApp::update_global(app, |cg_app, _| {
                        (cg_app.project_manager_handler(), cg_app.thread_pool())
                    })
                });

                match manager
                    .open_project(project_path.clone(), thread_pool)
                    .await
                {
                    Ok((path, title, handler, media_sub, thumb_client)) => {
                        cx.update(|app| {
                            MainWindow::open(app, handler, path, title, media_sub, thumb_client)
                        });
                    }
                    Err(e) => {
                        let message = format!(
                            "Failed to open project at {}, caused by:\n{}",
                            project_path.display(),
                            format_error(&e),
                        );
                        error!("{message}");
                        cx.update(|app| {
                            ProjectManagerWindow::show_open_error(app, handle, message);
                        });
                    }
                }
            })
            .detach();
        });
    }
}

impl Render for ProjectManagerWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        div()
            .v_flex()
            .size_full()
            .bg(theme.colors.background.canvas)
            .child(
                TitleBar::new().child(
                    Button::new("open-settings")
                        .ml_auto()
                        .child(Icon::new(AppIcon::Settings).text_color(theme.colors.text.primary))
                        .on_click(|_event, _window, cx| {
                            SettingsWindow::open(cx).expect("failed to open settings window");
                        }),
                ),
            )
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .gap_2()
                    .p_2()
                    .child(
                        Text::new("Open Project")
                            .content()
                            .text_align(TextAlign::Center),
                    )
                    .child(Text::new("Open a folder as a new Color Grade Project!").content())
                    .child(
                        Button::new("load_project")
                            .primary()
                            .gap_1()
                            .child(Icon::new(AppIcon::FolderOpen))
                            .child(Text::new("Chose a folder"))
                            .on_click(cx.listener(|this, _event, window, cx| {
                                this.open_project(window, cx);
                            })),
                    ),
            )
            .child(DialogLayer::new())
    }
}
