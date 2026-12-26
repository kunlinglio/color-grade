use color_grade_core::project::ProjectRuntimeHandler;
use gpui::{
    AnimationExt, Entity, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    WeakEntity, anchored, black, deferred, div, point, px,
};

use crate::components::{Button, Loading, ProgressBar, Text, Warn};

pub struct Export {
    state: ExportState,
    progress_bar: WeakEntity<ProgressBar>,

    project_runtime: ProjectRuntimeHandler,
}

enum ExportState {
    Stale,
    Exporting,
    WindowUp(Entity<ExportWindow>),
}

impl Export {
    pub fn new(
        progress_bar: WeakEntity<ProgressBar>,
        project_runtime: ProjectRuntimeHandler,
    ) -> Self {
        Self {
            state: ExportState::Stale,
            progress_bar,
            project_runtime,
        }
    }
}

impl Render for Export {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::prelude::Context<Self>,
    ) -> impl IntoElement {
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
                ExportState::WindowUp(_window) => {
                    Warn::new("What to show on titlebar when window up is not implemented!")
                        .into_any_element()
                }
            })
            .child(
                Button::new("export")
                    .p_1()
                    .primary()
                    .child(Text::new("Export"))
                    .on_click(|_event, _window, cx| {}),
            )
    }
}

struct ExportWindow {
    progress_bar: WeakEntity<ProgressBar>,
    project_runtime: ProjectRuntimeHandler,
}

impl Render for ExportWindow {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::prelude::Context<Self>,
    ) -> impl IntoElement {
        div().into_any_element()
        //     let viewport = window.viewport_size();
        //     deferred(
        //         anchored().position(point(px(0.), px(0.))).child(
        //             div()
        //                 .relative()
        //                 .flex()
        //                 .items_center()
        //                 .justify_center()
        //                 .w(viewport.width)
        //                 .h(viewport.height)
        //                 .occlude()
        //                 .child(
        //                     div()
        //                         .absolute()
        //                         .inset_0()
        //                         .bg(black().alpha(0.65))
        //                         .with_animation(
        //                             format!(
        //                                 "alert-backdrop-{animation_id}-{}",
        //                                 if closing { "out" } else { "in" }
        //                             ),
        //                             Animation::new(Duration::from_millis(200)).with_easing(
        //                                 move |delta| {
        //                                     if closing {
        //                                         1.0 - delta
        //                                     } else {
        //                                         1.0 - (1.0 - delta)
        //                                     }
        //                                 },
        //                             ),
        //                             |this, delta| this.opacity(delta),
        //                         ),
        //                 )
        //                 .child(panel),
        //         ),
        //     )
        //     .into_any_element()
    }
}
