mod window;
use color_grade_core::diagnostics::format_error;
pub use window::ExportWindowOverlay;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context as _;
use gpui::prelude::FluentBuilder;
use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, SharedString, Styled, Task,
    WeakEntity, Window, div, px,
};

use color_grade_core::path::ProjectRoot;
use color_grade_core::project::{ExportProgress, ExportResult, ProjectRuntimeHandler};
use color_grade_core::settings::{self, ProjectSettingsContext};
use color_grade_core::thumbnail::ThumbnailManagerClient;
use window::ExportWindow;

use crate::assets::AppIcon;
use crate::components::{
    Alert, Button, DialogWindowExt, Icon, Loading, Overlay, ProgressBar, Text,
};
use crate::theme::get_theme;

pub(super) struct Export {
    project_root: ProjectRoot,
    current_backend: settings::Backend,
    state: ExportState,
    last_status: Option<anyhow::Result<ExportResult>>,

    overlay_layer: Entity<Overlay<ExportWindowOverlay>>,
    project_runtime: ProjectRuntimeHandler,
    thumb_client: ThumbnailManagerClient,
    progress_bar: WeakEntity<ProgressBar>,
}

enum ExportState {
    Stale,
    Exporting {
        finished: usize,
        total_counts: usize,
        _listen_progress_task: Task<()>,
        _listen_task: Task<()>,
    },
    WindowUp {
        _window: Entity<ExportWindow>,
    },
}

impl Export {
    pub(super) fn new(
        project_root: ProjectRoot,
        settings: ProjectSettingsContext,
        progress_bar: WeakEntity<ProgressBar>,
        project_runtime: ProjectRuntimeHandler,
        thumb_client: ThumbnailManagerClient,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak_this = cx.weak_entity();
        let current_backend = settings.resolve(|settings| &settings.backend);
        Self {
            state: ExportState::Stale,
            last_status: None,
            project_root,
            current_backend,
            overlay_layer: cx.new(|_cx| {
                Overlay::new(move |_window, cx| {
                    log_if_err!(
                        weak_this
                            .update(cx, |this, cx| {
                                if let ExportState::WindowUp { _window: _ } = &mut this.state {
                                    this.state = ExportState::Stale;
                                    cx.notify();
                                }
                            })
                            .context("failed to notify export overlay layer is stale")
                    );
                })
            }),
            progress_bar,
            project_runtime,
            thumb_client,
        }
    }

    pub(super) fn layer(&self) -> Entity<Overlay<ExportWindowOverlay>> {
        self.overlay_layer.clone()
    }

    fn open_export_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        default_export_path: PathBuf,
    ) {
        if !matches!(self.state, ExportState::Stale) {
            warn!(concat!(
                "Export is not in stale state, ",
                "ignore open window request"
            ));
            return;
        }
        let window = cx.new({
            let runtime = self.project_runtime.clone();
            let thumb_client = self.thumb_client.clone();
            let weak_this = cx.weak_entity();
            let progress_bar = self.progress_bar.clone();
            |cx| {
                ExportWindow::new(
                    runtime,
                    progress_bar,
                    thumb_client,
                    default_export_path,
                    self.current_backend,
                    weak_this,
                    window,
                    cx,
                )
            }
        });
        self.state = ExportState::WindowUp {
            _window: window.clone(),
        };
        self.overlay_layer.update(cx, |overlay, cx| {
            overlay.open(ExportWindowOverlay::new(window));
            cx.notify();
        });
    }

    // Methods for [`ExportWindow`]
    fn submit_task(
        &mut self,
        cx: &mut Context<Self>,
        export_task: Task<anyhow::Result<ExportResult>>,
        progress: &Arc<ExportProgress>,
        progress_changes: async_channel::Receiver<()>,
    ) {
        let (finished, total_counts) = progress.counts();
        let _progress_task = cx.spawn({
            let progress = Arc::downgrade(progress);
            async move |this, cx| {
                while progress_changes.recv().await.is_ok() {
                    let Some((next_finished, _)) =
                        progress.upgrade().map(|progress| progress.counts())
                    else {
                        break;
                    };
                    if this
                        .update(cx, |this, cx| {
                            if let ExportState::Exporting { finished, .. } = &mut this.state
                                && *finished != next_finished
                            {
                                *finished = next_finished;
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        });
        let _listen_task = cx.spawn(async move |this, cx| {
            let res = export_task.await;
            log_if_err!(
                this.update(cx, |this, cx| {
                    this.last_status = Some(res);
                    this.state = ExportState::Stale;
                    cx.notify();
                })
                .context("failed to write export result backe to export")
            );
        });
        self.last_status = None;
        self.state = ExportState::Exporting {
            finished,
            total_counts,
            _listen_progress_task: _progress_task,
            _listen_task,
        }
    }

    fn close_window(&mut self, cx: &mut Context<Self>) {
        self.overlay_layer.update(cx, |this, cx| {
            this.close(cx);
            cx.notify();
        })
    }
}

impl Render for Export {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        cx: &mut gpui::prelude::Context<Self>,
    ) -> impl IntoElement {
        let weak_this = cx.weak_entity();
        let theme = get_theme(cx);
        // Render the small panel on the main window title bar
        div()
            .flex()
            .items_center()
            .gap_2()
            .map(|container| match &self.state {
                ExportState::Stale => container
                    .map(|container| match &self.last_status {
                        None => container,
                        Some(Err(e)) => {
                            let description: SharedString = format_error(e).into();
                            container.child(
                                Button::new("export-error-status")
                                    .p_1()
                                    .gap_2()
                                    .normal()
                                    .child(
                                        Icon::new(AppIcon::CircleX)
                                            .text_color(theme.colors.status.error),
                                    )
                                    .child(Text::new("Export Failed").hint())
                                    .on_click(move |_event, window, cx| {
                                        let description = description.clone();
                                        window.show_dialog(cx, move || {
                                            Alert::new()
                                                .title("Failed to export medias")
                                                .description(description)
                                        });
                                    }),
                            )
                        }
                        Some(Ok(res)) => {
                            let succssed = res.res.iter().filter(|(_, res)| res.is_ok()).count();
                            let all = res.res.iter().len();
                            if succssed == all {
                                container.child(
                                    Button::new("export-succssed-status")
                                        .p_1()
                                        .normal()
                                        .gap_2()
                                        .child(
                                            Icon::new(AppIcon::Check)
                                                .text_color(theme.colors.status.ok),
                                        )
                                        .child(
                                            Text::new(format!("{all} Medias has exported")).hint(),
                                        ),
                                )
                            } else {
                                let description: SharedString = res
                                    .res
                                    .iter()
                                    .filter_map(|(media, res)| {
                                        let err = res.as_ref().err()?;
                                        Some(format!(
                                            "{}:\n    {}\n",
                                            media.path,
                                            format_error(err)
                                        ))
                                    })
                                    .collect::<String>()
                                    .into();
                                container.child(
                                    Button::new("export-error-status")
                                        .p_1()
                                        .normal()
                                        .gap_2()
                                        .child(
                                            Icon::new(AppIcon::CircleX)
                                                .text_color(theme.colors.status.error),
                                        )
                                        .child(
                                            Text::new(format!("Export Failed ({succssed}/{all})",))
                                                .hint(),
                                        )
                                        .on_click(move |_event, window, cx| {
                                            let description = description.clone();
                                            window.show_dialog(cx, move || {
                                                Alert::new()
                                                    .title("Failed to export medias")
                                                    .description(description)
                                            });
                                        }),
                                )
                            }
                        }
                    })
                    .child(
                        Button::new("export")
                            .p_1()
                            .px_2()
                            .primary()
                            .child(Text::new("Export"))
                            .on_click({
                                let root = self.project_root.clone();
                                move |_event, window, cx| {
                                    let default_export_path = root.join("output");
                                    log_if_err!(
                                        weak_this
                                            .update(cx, |this, cx| {
                                                this.open_export_window(
                                                    window,
                                                    cx,
                                                    default_export_path,
                                                );
                                                cx.notify();
                                            })
                                            .context("Failed to create export window")
                                    )
                                }
                            }),
                    ),
                ExportState::Exporting {
                    finished,
                    total_counts,
                    ..
                } => container
                    .child(
                        Button::new("export-error-status")
                            .p_1()
                            .normal()
                            .gap_2()
                            .child(Loading::new().size(px(12.)))
                            .child(
                                Text::new(format!("Exporting... ({finished}/{total_counts})"))
                                    .hint(),
                            ),
                    )
                    .child(
                        Button::new("cancel")
                            .p_1()
                            .px_2()
                            .normal()
                            .bg(theme.colors.background.surface)
                            .child(Text::new("Cancel"))
                            .on_click({
                                let weak_this = weak_this.clone();
                                move |_event, _window, cx| {
                                    log_if_err!(
                                        weak_this
                                            .update(cx, |this, cx| {
                                                this.state = ExportState::Stale;
                                                cx.notify();
                                            })
                                            .context("Failed to cancel export task")
                                    )
                                }
                            }),
                    ),
                ExportState::WindowUp { .. } => container,
            })
    }
}
