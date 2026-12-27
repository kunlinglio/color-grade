mod window;
pub use window::ExportWindowOverlay;

use anyhow::Context as _;
use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, WeakEntity, div,
};

use color_grade_core::diagnostics::format_error;
use color_grade_core::path::{AbsolutePath, ProjectRoot};
use color_grade_core::project::ProjectRuntimeHandler;
use color_grade_core::settings::{self, ProjectSettingsContext};
use color_grade_core::thumbnail::ThumbnailManagerClient;
use window::ExportWindow;

use crate::components::{
    Alert, Button, DialogWindowExt, Loading, Overlay, ProgressBar, Text, Warn,
};

pub(super) struct Export {
    project_root: ProjectRoot,
    current_backend: settings::Backend,
    state: ExportState,

    overlay_layer: Entity<Overlay<ExportWindowOverlay>>,
    project_runtime: ProjectRuntimeHandler,
    thumb_client: ThumbnailManagerClient,
    progress_bar: WeakEntity<ProgressBar>,
}

enum ExportState {
    Stale,
    Exporting,
    WindowUp { window: Entity<ExportWindow> },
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
            project_root,
            current_backend,
            overlay_layer: cx.new(|_cx| {
                Overlay::new(move |_window, cx| {
                    log_if_err!(
                        weak_this
                            .update_in(cx, |this, window, cx| {
                                if let ExportState::WindowUp {
                                    window: export_window,
                                } = &mut this.state
                                {
                                    export_window.update(cx, |export_window, cx| {
                                        export_window.clear(window, cx)
                                    });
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

    fn open_export_window(&mut self, cx: &mut Context<Self>, default_export_path: AbsolutePath) {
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
            |cx| {
                ExportWindow::new(
                    runtime,
                    thumb_client,
                    default_export_path,
                    self.current_backend,
                    cx,
                )
            }
        });
        self.state = ExportState::WindowUp {
            window: window.clone(),
        };
        self.overlay_layer.update(cx, |overlay, cx| {
            overlay.open(ExportWindowOverlay::new(window));
            cx.notify();
        });
    }
}

impl Render for Export {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        cx: &mut gpui::prelude::Context<Self>,
    ) -> impl IntoElement {
        let weak_this = cx.weak_entity();
        // Render the small panel on the main window title bar
        div()
            .flex()
            .items_center()
            .child(match &self.state {
                ExportState::Stale => div().into_any_element(),
                ExportState::Exporting => div()
                    .items_center()
                    .child(Loading::new())
                    .child(Text::new("exporting..."))
                    .into_any_element(),
                ExportState::WindowUp { .. } => {
                    Warn::new("What to show on titlebar when window up is not implemented!")
                        .into_any_element()
                }
            })
            .child(
                Button::new("export")
                    .p_1()
                    .primary()
                    .child(Text::new("Export"))
                    .on_click({
                        let root = self.project_root.clone();
                        move |_event, window, cx| {
                            let default_export_path =
                                match AbsolutePath::canonicalize(root.join("output")) {
                                    Ok(default_export_path) => default_export_path,
                                    Err(e) => {
                                        let e = anyhow::anyhow!(e)
                                            .context("Failed to get default export folder");
                                        window.show_dialog(cx, || {
                                            Alert::new()
                                                .title("Failed to open export window")
                                                .description(format_error(&e))
                                        });
                                        return;
                                    }
                                };
                            log_if_err!(
                                weak_this
                                    .update(cx, |this, cx| {
                                        this.open_export_window(cx, default_export_path);
                                        cx.notify();
                                    })
                                    .context("Failed to create export window")
                            )
                        }
                    }),
            )
    }
}
