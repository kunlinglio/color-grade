use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context as _;
use color_grade_core::diagnostics::format_error;
use color_grade_core::project_manager::{ProjectEntry, ProjectEntryState, ProjectManagerHandler};
use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt as _;

use crate::assets::AppIcon;
use crate::components::{
    Button, CardGrid, ContextMenuWindowExt as _, DialogWindowExt as _, Icon, MediaCard, Menu,
    MenuItem, ResizeSensitive, ScrollArea, Text, TitleBar, TooltipExt as _, open_window,
};
use crate::{Theme, get_theme};

use super::app::ColorGradeApp;
use super::components::Alert;
use super::{MainWindow, SettingsWindow};

pub struct ProjectManagerWindow {
    project_manager: ProjectManagerHandler,
    state: ProjectManagerWindowState,
    load_project_task: Task<()>,

    scroll_handle: UniformListScrollHandle,
    grid_width: Pixels,
    selected: Option<uuid::Uuid>,
}

enum ProjectManagerWindowState {
    Loading { items: Vec<ProjectItem> },
    Loaded { items: Vec<ProjectItem> },
}

struct ProjectItem {
    entry: ProjectEntry,
    cover: Option<Arc<RenderImage>>,
}

impl ProjectItem {
    fn new(mut entry: ProjectEntry) -> Self {
        let cover = entry
            .cover_thumb
            .take()
            .map(|frame| Arc::new(RenderImage::new(vec![image::Frame::new(frame.to_image())])));
        Self { entry, cover }
    }
}

impl ProjectManagerWindow {
    fn new(project_manager: ProjectManagerHandler, cx: &mut Context<Self>) -> Self {
        let load_project_task = Self::load_project(cx);
        ProjectManagerWindow {
            project_manager,
            state: ProjectManagerWindowState::Loading { items: Vec::new() },
            load_project_task,
            scroll_handle: UniformListScrollHandle::new(),
            grid_width: px(0.),
            selected: None,
        }
    }

    pub fn open(app: &mut App, project_manager: ProjectManagerHandler) {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                gpui::Size {
                    height: 520.0.into(),
                    width: 850.0.into(),
                },
                app,
            )),
            titlebar: Some(TitlebarOptions {
                title: Some("Color Grade - Project Manager".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(9.), px(7.))),
            }),
            app_owns_titlebar_drag: true,
            ..Default::default()
        };
        let open_task = open_window(app, options, |_window: &mut Window, app| {
            app.new(|cx| ProjectManagerWindow::new(project_manager, cx))
        });
        app.spawn(async move |_cx| {
            if let Err(e) = open_task.await {
                error!("Failed to open project manager window: {e:#}");
            }
        })
        .detach();
    }

    fn load_project(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async |this, cx| {
            let Ok(rx) = this.read_with(cx, |this, _cx| this.project_manager.list_projects())
            else {
                warn!("failed to read project manager from project window, window may quit");
                return;
            };
            while let Ok(result) = rx.recv().await {
                match result {
                    Ok(entry) => {
                        log_if_err!(
                            this.update_in(cx, |this, window, cx| {
                                let ProjectManagerWindowState::Loading { items } = &mut this.state
                                else {
                                    panic!("project manager window is not in correct state")
                                };
                                let new_item = ProjectItem::new(entry);
                                if let Some(slot) = items
                                    .iter_mut()
                                    .find(|item| item.entry.uuid == new_item.entry.uuid)
                                {
                                    let old_item = std::mem::replace(slot, new_item);
                                    if let Some(old_cover) = old_item.cover {
                                        log_if_err!(window.drop_image(old_cover).context(
                                            "failed to drop old cover thumbnail in ProjectManagerWindow"
                                        ));
                                    }
                                } else {
                                    items.push(new_item);
                                }
                                cx.notify();
                            })
                            .context("failed to update project list on project manager window")
                        );
                    }
                    Err(error) => {
                        let message = format_error(&error);
                        error!("Failed to list projects: {message}");
                        log_if_err!(
                            this.update_in(cx, |_this, window, cx| {
                                window.show_dialog(cx, move || {
                                    Alert::new()
                                        .title("Failed to list projects")
                                        .description(message.clone())
                                });
                            })
                            .context("failed to show project list error on project manager window")
                        );
                    }
                }
            }
            log_if_err!(
                this.update(cx, |this, cx| {
                    let items = match &mut this.state {
                        ProjectManagerWindowState::Loading { items } => std::mem::take(items),
                        ProjectManagerWindowState::Loaded { .. } => {
                            panic!("project manager window is not in correct state")
                        }
                    };
                    this.state = ProjectManagerWindowState::Loaded { items };
                    cx.notify();
                })
                .context("failed to update project list on project manager window")
            );
        })
    }

    fn show_open_error(app: &mut App, handle: AnyWindowHandle, message: String) {
        Self::show_alert_error(app, handle, "Failed to open project", message);
    }

    fn show_alert_error(
        app: &mut App,
        handle: AnyWindowHandle,
        title: &'static str,
        message: String,
    ) {
        let _ = app.update_window(handle, move |_view, window, app| {
            window.defer(app, move |window, app| {
                window.show_dialog(app, move || {
                    Alert::new().title(title).description(message.clone())
                });
            });
        });
    }

    fn remove_project_entry(
        &mut self,
        uuid: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = match &mut self.state {
            ProjectManagerWindowState::Loaded { items } => items,
            ProjectManagerWindowState::Loading { items } => items,
        };
        if let Some(index) = items.iter().position(|item| item.entry.uuid == uuid) {
            let removed = items.remove(index);
            if let Some(cover) = removed.cover {
                log_if_err!(
                    window
                        .drop_image(cover)
                        .context("Failed to drop removed project cover in ProjectManagerWindow")
                );
            }
        }
        if self.selected == Some(uuid) {
            self.selected = None;
        }
        cx.notify();
    }

    fn open_project(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let handle = window.window_handle();
        cx.on_next_frame(window, move |_this, _window, cx| {
            let rx = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Choose a folder to open".into()),
            });

            cx.spawn(async move |_this, cx| {
                let Ok(Ok(Some(paths))) = rx.await else {
                    return;
                };
                let Some(project_path) = paths.into_iter().next() else {
                    return;
                };

                let manager =
                    cx.read_global::<ColorGradeApp, _>(|this, _cx| this.project_manager_handler());
                open_project_and_replace(manager, project_path, handle, cx).await;
            })
            .detach();
        });
    }
}

async fn open_project_and_replace(
    manager: ProjectManagerHandler,
    project_path: PathBuf,
    handle: AnyWindowHandle,
    cx: &mut AsyncApp,
) {
    match manager.open_project(project_path.clone()).await {
        Ok((path, title, project_uuid, handler, media_sub, thumb_client)) => {
            let open_task = cx.update(|app| {
                MainWindow::open(
                    app,
                    handler,
                    path,
                    project_uuid,
                    title,
                    media_sub,
                    thumb_client,
                )
            });
            match open_task.await {
                Ok(_) => {
                    // close the project manager after the main window exists
                    cx.update(|app| {
                        let _ = app.update_window(handle, |_view, window, _app| {
                            window.remove_window();
                        });
                    });
                }
                Err(e) => {
                    error!("Failed to open MainWindow: {e:#}");
                }
            }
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
}

impl Render for ProjectManagerWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let this = cx.weak_entity();
        let manager = self.project_manager.clone();
        let item_count = match &self.state {
            ProjectManagerWindowState::Loaded { items } => items.len(),
            ProjectManagerWindowState::Loading { items } => items.len(),
        };
        div()
            .v_flex()
            .size_full()
            .bg(theme.colors.background.canvas)
            // title bar
            .child(
                TitleBar::new()
                    // Drop the left padding reserved for macOS traffic lights so
                    // the title can be centered across the full window width.
                    .pl(px(0.))
                    .child(div().flex_1())
                    .child(Text::new("Color Grade Project Manager").title())
                    .child(
                        div().flex_1().flex().justify_end().child(
                            Button::new("open-settings")
                                .normal()
                                .p_1()
                                .tooltip("Settings")
                                .child(
                                    Icon::new(AppIcon::Settings)
                                        .text_color(theme.colors.text.primary),
                                )
                                .on_click(|_event, _window, cx| {
                                    SettingsWindow::open(cx);
                                }),
                        ),
                    ),
            )
            // body
            .child(
                div().v_flex().flex_1().min_h_0().child(
                    ResizeSensitive::new()
                        .size_full()
                        .on_resize({
                            let this = this.clone();
                            move |bounds, _window, app| {
                                let width = bounds.size.width;
                                log_if_err!(
                                    this.update(app, |this, cx| {
                                        if this.grid_width != width {
                                            this.grid_width = width;
                                            cx.notify();
                                        }
                                    })
                                    .context("Failed to update project grid width")
                                );
                            }
                        })
                        .child({
                            const PROJECT_CARD_SIZE: Size<Pixels> = Size {
                                width: px(200.),
                                height: px(160.),
                            };
                            const PROJECT_GRID_GAP: Pixels = px(8.);
                            ScrollArea::new(self.scroll_handle.clone())
                                .id("project-manager-body-scroll")
                                .size_full()
                                .keep_view_center(move |width, _window, _cx| {
                                    CardGrid::cal_content_height(
                                        PROJECT_CARD_SIZE,
                                        PROJECT_GRID_GAP,
                                        PROJECT_GRID_GAP,
                                        width,
                                        item_count,
                                    )
                                })
                                .child({
                                    CardGrid::new("project-grid")
                                        .width(self.grid_width)
                                        .card_size(PROJECT_CARD_SIZE)
                                        .min_horizontal_gap(PROJECT_GRID_GAP)
                                        .vertical_gap(PROJECT_GRID_GAP)
                                        .item_count(item_count)
                                        .track_scroll(&self.scroll_handle)
                                        .render_item({
                                            let this = this.clone();
                                            move |index, _window, app| {
                                                render_card(
                                                    index,
                                                    manager.clone(),
                                                    theme,
                                                    PROJECT_CARD_SIZE,
                                                    this.clone(),
                                                    app,
                                                )
                                            }
                                        })
                                })
                        }),

                ),
            )
            // footer
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .p_3()
                    .pt_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .pl_3()
                            .gap_2()
                            .child(
                                Text::new(format!(
                                    "{item_count} project{}",
                                    if item_count == 1 { "" } else { "s" }
                                ))
                                .content(),
                            )
                            .child(
                                Button::new("refresh-project-manager")
                                    .normal()
                                    .p_1()
                                    .tooltip("Refresh")
                                    .child(Icon::new(AppIcon::RefreshCcw).when(
                                        matches!(
                                            self.state,
                                            ProjectManagerWindowState::Loading { .. }
                                        ),
                                        |icon| icon.spinning("refreshing-project-manager"),
                                    ))
                                    .on_click({
                                        let this = this.clone();
                                        move |_event, _window, cx| {
                                            log_if_err!(
                                                this.update(cx, |this, cx| {
                                                    let items = match &mut this.state {
                                                        ProjectManagerWindowState::Loaded {
                                                            items,
                                                        } => std::mem::take(items),
                                                        ProjectManagerWindowState::Loading {
                                                            ..
                                                        } => {
                                                            return;
                                                        }
                                                    };
                                                    this.state =
                                                        ProjectManagerWindowState::Loading { items };
                                                    this.load_project_task = Self::load_project(cx);
                                                    cx.notify();
                                                })
                                                .context(
                                                    "failed to update project list on project manager window"
                                                )
                                            );
                                        }
                                    }),
                            ),
                    )
                    .child(
                        Button::new("load_project")
                            .primary()
                            .gap_2()
                            .child(
                                Icon::new(AppIcon::FolderOpen)
                                    .text_color(theme.colors.text.inverse),
                            )
                            .child(SharedString::from("Open project"))
                            .on_click(cx.listener(|this, _event, window, cx| {
                                this.open_project(window, cx);
                            })),
                    ),
            )
    }
}

fn render_card(
    index: usize,
    manager: ProjectManagerHandler,
    theme: Theme,
    size: Size<Pixels>,
    this: WeakEntity<ProjectManagerWindow>,
    app: &mut App,
) -> AnyElement {
    const THUMB_RATIO: f32 = 16.0 / 9.0;
    let card = this
        .read_with(app, |view, _| {
            let items = match &view.state {
                ProjectManagerWindowState::Loaded { items } => items,
                ProjectManagerWindowState::Loading { items } => items,
            };
            let item = items.get(index)?;
            let uuid = item.entry.uuid;
            let available_path = match &item.entry.state {
                ProjectEntryState::Available { path } => Some(path.clone()),
                _ => None,
            };
            let opened_path = match &item.entry.state {
                ProjectEntryState::Opened { path } => Some(path.clone()),
                _ => None,
            };
            let unavailable = match &item.entry.state {
                ProjectEntryState::Disconnected { known_path } => Some((
                    "Project not found",
                    format!(
                        "The project folder could not be found:\n{}",
                        known_path.display()
                    ),
                )),
                ProjectEntryState::Error { known_path, reason } => Some((
                    "Failed to read project",
                    format!("{}\n{}", known_path.display(), format_error(reason)),
                )),
                _ => None,
            };
            let card = MediaCard::new(
                SharedString::from(format!("project-{}", uuid)),
                size,
                THUMB_RATIO,
            )
            .thumbnail(item.cover.clone())
            .title(item.entry.name.clone())
            .subtitle(format_last_opened(item.entry.opened_at))
            .tooltip(item.entry.name.clone())
            .selected(view.selected == Some(uuid))
            .on_click({
                let this = this.clone();
                move |_event, _window, app| {
                    log_if_err!(
                        this.update(app, |this, cx| {
                            if this.selected != Some(uuid) {
                                this.selected = Some(uuid);
                                cx.notify();
                            }
                        })
                        .context("Failed to select project in ProjectManagerWindow")
                    );
                }
            })
            .on_aux_click({
                let this = this.clone();
                let manager = manager.clone();
                move |event, window, app| {
                    let ClickEvent::Mouse(click) = event else {
                        return;
                    };
                    if click.down.button != MouseButton::Right {
                        return;
                    }
                    log_if_err!(
                        this.update(app, |this, cx| {
                            if this.selected != Some(uuid) {
                                this.selected = Some(uuid);
                                cx.notify();
                            }
                        })
                        .context("Failed to select project in ProjectManagerWindow")
                    );
                    let position = click.up.position;
                    let this = this.clone();
                    let manager = manager.clone();
                    window.open_context_menu(app, position, move |close, _window, _cx| {
                        let this = this.clone();
                        let manager = manager.clone();
                        let close = close.clone();
                        Menu::new("project-context-menu")
                            .width(px(100.))
                            .child(
                                MenuItem::new(
                                    "project-context-delete",
                                    Text::new("Delete").content(),
                                )
                                .center()
                                .on_click(move |_event, window, app| {
                                    close(window, app);
                                    let this = this.clone();
                                    let manager = manager.clone();
                                    let handle = window.window_handle();
                                    app.spawn(async move |cx| {
                                        match manager.remove_project(uuid).await {
                                            Ok(()) => {
                                                if let Err(e) = this.update_in(
                                                    cx,
                                                    |this, window, cx| {
                                                        this.remove_project_entry(
                                                            uuid, window, cx,
                                                        );
                                                    },
                                                ) {
                                                    error!(
                                                        "Failed to update ProjectManagerWindow after removing project: {e:#}"
                                                    );
                                                }
                                            }
                                            Err(e) => {
                                                let message = format!(
                                                    "Failed to remove project: {}",
                                                    format_error(&e)
                                                );
                                                error!("{message}");
                                                cx.update(|app| {
                                                    ProjectManagerWindow::show_alert_error(
                                                        app,
                                                        handle,
                                                        "Failed to remove project",
                                                        message,
                                                    );
                                                });
                                            }
                                        }
                                    })
                                    .detach();
                                }),
                            )
                            .into_any_element()
                    });
                }
            })
            .on_double_click({
                let this = this.clone();
                let manager = manager.clone();
                move |_event, window, app| {
                    log_if_err!(
                        this.update(app, |this, cx| {
                            if this.selected != Some(uuid) {
                                this.selected = Some(uuid);
                                cx.notify();
                            }
                        })
                        .context("Failed to select project in ProjectManagerWindow")
                    );
                    let path_to_open = if let Some(path) = &opened_path {
                        if activate_project_window(app, path) {
                            window.remove_window();
                            return;
                        }
                        // The list is only refreshed manually, so an "Opened"
                        // entry may outlive its window. Fall back to opening it.
                        Some(path.clone())
                    } else {
                        available_path.clone()
                    };
                    if let Some((title, message)) = &unavailable {
                        let title = *title;
                        let message = message.clone();
                        window.show_dialog(app, move || {
                            Alert::new().title(title).description(message)
                        });
                        return;
                    }
                    let Some(path) = path_to_open else {
                        return;
                    };
                    let handle = window.window_handle();
                    let manager = manager.clone();
                    app.spawn(async move |cx| {
                        open_project_and_replace(manager, path, handle, cx).await;
                    })
                    .detach();
                }
            });
            Some(
                match project_status_overlay(&theme, uuid, &item.entry.state) {
                    Some(overlay) => card.overlay(overlay),
                    None => card,
                }
                .into_any_element(),
            )
        })
        .ok()
        .flatten();
    card.unwrap_or_else(|| div().into_any_element())
}

fn format_last_opened(timestamp_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(timestamp_ms)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_else(|| "Last opened unknown".to_owned())
}

fn project_status_overlay(
    theme: &Theme,
    uuid: uuid::Uuid,
    state: &ProjectEntryState,
) -> Option<AnyElement> {
    let (icon, color, detail) = match state {
        ProjectEntryState::Available { .. } => return None,
        ProjectEntryState::Opened { path: _ } => (
            AppIcon::CardsFill,
            white().into(),
            format!("Project is currently opened"),
        ),
        ProjectEntryState::Disconnected { known_path } => (
            AppIcon::PlugsFill,
            theme.colors.status.warning,
            format!("Project could not be found\n{}", known_path.display()),
        ),
        ProjectEntryState::Error { known_path, reason } => (
            AppIcon::WarningFill,
            theme.colors.status.error,
            format!(
                "Failed to read project\n{}\n{}",
                known_path.display(),
                format_error(reason)
            ),
        ),
    };
    Some(
        div()
            .id(SharedString::from(format!("project-status-{uuid}")))
            .absolute()
            .top(px(3.))
            .left(px(3.))
            .p_1()
            .rounded(theme.radii.medium)
            .hover(|style| style.bg(theme.colors.interactive.hover.alpha(0.5)))
            .child(Icon::new(icon).text_color(color).size(px(16.)))
            .shadow_lg()
            .tooltip_text(detail)
            .into_any_element(),
    )
}

fn activate_project_window(app: &mut App, project_path: &std::path::Path) -> bool {
    for handle in app.windows() {
        let Some(window) = handle.downcast::<MainWindow>() else {
            continue;
        };
        let matches = window
            .read_with(app, |main_window, _app| {
                main_window.project_path() == project_path
            })
            .unwrap_or(false);
        if matches {
            let _ = window.update(app, |_main_window, window, _cx| {
                window.activate_window();
            });
            return true;
        }
    }
    false
}
