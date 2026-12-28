use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, div, px, relative,
};
use gpui_base::StyledExt as _;

use color_grade_core::diagnostics::format_error;
use color_grade_core::media::Media;
use color_grade_core::path::AbsolutePath;
use color_grade_core::project::ExportMediaResult;

use crate::assets::AppIcon;
use crate::components::{Icon, Loading, ScrollArea, Text, TooltipExt as _};
use crate::theme::get_theme;

pub(super) struct ExportResults {
    rows: Vec<ExportRow>,
    scroll_handle: ScrollHandle,
    pub(super) finished: usize,
    pub(super) succeeded: usize,
    pub(super) error: Option<SharedString>,
}

struct ExportRow {
    name: SharedString,
    source_path: SharedString,
    result: Option<Result<AbsolutePath, SharedString>>,
}

impl ExportResults {
    pub(super) fn new(medias: &[Arc<Media>]) -> Self {
        Self {
            rows: medias
                .iter()
                .map(|media| ExportRow {
                    name: media.file_name().into(),
                    source_path: media.path.to_string_lossy().into_owned().into(),
                    result: None,
                })
                .collect(),
            scroll_handle: ScrollHandle::new(),
            finished: 0,
            succeeded: 0,
            error: None,
        }
    }

    pub(super) fn total(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn record(&mut self, result: ExportMediaResult) {
        let Some(row) = self.rows.get_mut(result.index) else {
            return;
        };
        if row.result.is_some() {
            return;
        }
        self.finished += 1;
        self.succeeded += usize::from(result.result.is_ok());
        row.result = Some(result.result.map_err(|error| format_error(&error).into()));
    }

    pub(super) fn render(&self, app: &App) -> impl IntoElement + use<> {
        let theme = get_theme(app);
        div()
            .w(px(300.))
            .min_h_0()
            .v_flex()
            .py_2()
            .rounded(theme.radii.large)
            .bg(theme.colors.background.card)
            .gap_1()
            .shadow_lg()
            .child(Text::new("Export Results").px_3().subtitle())
            .child(
                ScrollArea::new(self.scroll_handle.clone())
                    .id("export-results-scrollbar")
                    .w_full()
                    .pl_3()
                    .child(
                        div()
                            .id("export-results-list")
                            .w_full()
                            .pr_3()
                            .max_h(px(420.))
                            .track_scroll(&self.scroll_handle)
                            .overflow_y_scroll()
                            .v_flex()
                            .gap_2()
                            .when_some(self.error.clone(), |list, error| {
                                list.child(
                                    Text::new(error)
                                        .content()
                                        .text_color(theme.colors.status.error),
                                )
                            })
                            .children(self.rows.iter().enumerate().map(|(index, row)| {
                                let icon = match &row.result {
                                    Some(Ok(_)) => Icon::new(AppIcon::Check)
                                        .text_color(theme.colors.status.ok)
                                        .into_any_element(),
                                    Some(Err(_)) => Icon::new(AppIcon::CircleX)
                                        .text_color(theme.colors.status.error)
                                        .into_any_element(),
                                    None if self.error.is_some() => {
                                        Icon::new(AppIcon::CircleDashed)
                                            .text_color(theme.colors.text.hint)
                                            .into_any_element()
                                    }
                                    None => Loading::new()
                                        .text_color(theme.colors.text.hint)
                                        .into_any_element(),
                                };
                                let detail = match &row.result {
                                    Some(Err(error)) => Some(error.clone()),
                                    _ => None,
                                };
                                let tooltip = match &row.result {
                                    Some(Ok(path)) => path.to_string_lossy().into_owned().into(),
                                    _ => row.source_path.clone(),
                                };
                                div()
                                    .id(("export-result", index))
                                    .w_full()
                                    .flex_none()
                                    .v_flex()
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(icon)
                                            .child(
                                                Text::new(row.name.clone())
                                                    .content()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate(),
                                            ),
                                    )
                                    .when_some(detail, |row, detail| {
                                        row.child(
                                            Text::new(detail)
                                                .pl_4()
                                                .hint()
                                                .line_height(relative(1.2)),
                                        )
                                    })
                                    .tooltip_text(tooltip)
                            })),
                    ),
            )
    }
}
