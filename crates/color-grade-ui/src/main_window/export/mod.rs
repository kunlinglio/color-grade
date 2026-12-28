mod results;
mod window;
use color_grade_core::diagnostics::format_error;
pub use window::ExportWindowOverlay;

use std::path::PathBuf;

use anyhow::Context as _;
use futures::StreamExt as _;
use gpui::prelude::FluentBuilder;
use gpui::{
    Anchor, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Task,
    WeakEntity, Window, div, px,
};
use gpui_base::Popover;

use color_grade_core::path::ProjectRoot;
use color_grade_core::project::{ExportTask, ProjectRuntimeHandler};
use color_grade_core::settings::{self, ProjectSettingsContext};
use color_grade_core::thumbnail::ThumbnailManagerClient;

use results::ExportResults;
use window::ExportWindow;

use crate::assets::AppIcon;
use crate::components::{Button, Icon, Loading, Overlay, ProgressBar, Text};
use crate::theme::get_theme;

pub(super) struct Export {
    project_root: ProjectRoot,
    current_backend: settings::Backend,
    state: ExportState,
    results: Option<ExportResults>,

    overlay_layer: Entity<Overlay<ExportWindowOverlay>>,
    project_runtime: ProjectRuntimeHandler,
    thumb_client: ThumbnailManagerClient,
    progress_bar: WeakEntity<ProgressBar>,
}

enum ExportState {
    Stale,
    Exporting { _listen_task: Task<()> },
    WindowUp { _window: Entity<ExportWindow> },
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
            results: None,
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
        start_export_task: impl Future<Output = anyhow::Result<ExportTask>> + 'static,
        batch: ExportResults,
    ) {
        let _listen_task = cx.spawn(async move |this, cx| {
            let completion = async {
                let mut task = start_export_task.await?;
                while let Some(result) = task.next().await {
                    this.update(cx, |this, cx| {
                        if let Some(batch) = &mut this.results {
                            batch.record(result);
                            cx.notify();
                        }
                    })?;
                }
                anyhow::Ok(())
            }
            .await;
            log_if_err!(
                this.update(cx, |this, cx| {
                    if let Err(error) = completion
                        && let Some(batch) = &mut this.results
                    {
                        batch.error = Some(format_error(&error).into());
                    }
                    this.state = ExportState::Stale;
                    cx.notify();
                })
                .context("Failed to finish export results")
            );
        });
        self.results = Some(batch);
        self.state = ExportState::Exporting { _listen_task };
    }

    fn close_window(&mut self, cx: &mut Context<Self>) {
        self.overlay_layer.update(cx, |this, cx| {
            this.close(cx);
            cx.notify();
        })
    }

    fn status_button(&self, cx: &Context<Self>) -> Option<Popover> {
        if matches!(self.state, ExportState::WindowUp { .. }) {
            return None;
        }
        let batch = self.results.as_ref()?;
        let theme = get_theme(cx);
        let total = batch.total();
        let button = Button::new("export-status")
            .p_1()
            .normal()
            .gap_2()
            .allow_propagation()
            .map(|button| match &self.state {
                ExportState::WindowUp { .. } => unreachable!(),
                ExportState::Exporting { .. } => button
                    .child(Loading::new().size(px(12.)))
                    .child(Text::new(format!("Exporting... ({}/{total})", batch.finished)).hint()),
                ExportState::Stale if batch.error.is_some() => button
                    .child(Icon::new(AppIcon::CircleX).text_color(theme.colors.status.error))
                    .child(Text::new("Export Failed").hint()),
                ExportState::Stale if batch.succeeded != total => button
                    .child(Icon::new(AppIcon::CircleX).text_color(theme.colors.status.error))
                    .child(
                        Text::new(format!("Export Failed ({}/{total})", batch.succeeded)).hint(),
                    ),
                ExportState::Stale => button
                    .child(Icon::new(AppIcon::Check).text_color(theme.colors.status.ok))
                    .child(Text::new(format!("{total} Medias has exported")).hint()),
            });
        let this = cx.weak_entity();
        Some(
            Popover::new(("export-results", cx.entity_id()))
                .anchor(Anchor::TopRight)
                .offset(px(6.))
                .trigger_with(move |_open, _window, _app| button.into_any_element())
                .content(move |_, window, cx| {
                    this.read_with(cx, |this, app| {
                        this.results
                            .as_ref()
                            .map(|batch| batch.render(window, app).into_any_element())
                    })
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| div().into_any_element())
                }),
        )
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
            .when_some(self.status_button(cx), |container, status| {
                container.child(status)
            })
            .map(|container| match &self.state {
                ExportState::Stale => container.child(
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
                ExportState::Exporting { .. } => container.child(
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
                                            this.results = None;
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
