use std::path::PathBuf;

use anyhow::Context as _;
use color_grade_core::diagnostics::format_error;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, ElementId, Entity, InteractiveElement, IntoElement,
    ParentElement, PathPromptOptions, Render, SharedString, Size, StatefulInteractiveElement,
    Styled, Task, WeakEntity, Window, div, img, px,
};
use gpui_base::StyledExt as _;
use strum::EnumIter;

use color_grade_core::media::LibraryItem;
use color_grade_core::project::{
    ExportFormat, ExportOptions, ExportProgress, PNGPrecision, ProjectRuntimeHandler,
};
use color_grade_core::settings;
use color_grade_core::thumbnail::ThumbnailManagerClient;

use crate::assets::TextureAsset;
use crate::components::{
    Alert, Button, CheckBox, DialogWindowExt, HorizontalSelect, Loading, MediaCard, Overlayable,
    PopupButton, ProgressBar, SelectOption, SliderRange, SliderWithField, Text, TooltipExt as _,
};
use crate::theme::get_theme;

use crate::main_window::media_pool::{MediaPool, MediaPoolConfig};

use super::Export;
use super::results::ExportResults;

#[derive(EnumIter, PartialEq, Clone, Copy)]
enum ExportBackend {
    Scalar,
    CPU,
}

impl ExportBackend {
    fn from_settings(settings: &settings::Backend) -> Self {
        match settings {
            settings::Backend::CPUBackend => ExportBackend::CPU,
            settings::Backend::ScalarBackend => ExportBackend::Scalar,
        }
    }

    fn to_settings(&self) -> settings::Backend {
        match self {
            ExportBackend::CPU => settings::Backend::CPUBackend,
            ExportBackend::Scalar => settings::Backend::ScalarBackend,
        }
    }
}

impl SelectOption for ExportBackend {
    fn id(self) -> &'static str {
        match self {
            ExportBackend::Scalar => "export-backend-scalar",
            ExportBackend::CPU => "export-backend-cpu",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        match self {
            ExportBackend::CPU => Text::new("CPU").content(),
            ExportBackend::Scalar => Text::new("Scalar").content(),
        }
    }

    fn tooltip(self) -> Option<&'static str> {
        match self {
            ExportBackend::CPU => Some("Use CPU Backend"),
            ExportBackend::Scalar => Some("Scalar Backend"),
        }
    }
}

#[derive(EnumIter, PartialEq, Clone, Copy)]
enum ExportFormatOption {
    Jpeg,
    Png,
}

impl SelectOption for ExportFormatOption {
    fn id(self) -> &'static str {
        match self {
            ExportFormatOption::Jpeg => "export-format-jpeg",
            ExportFormatOption::Png => "export-format-png",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        match self {
            ExportFormatOption::Jpeg => Text::new("JPEG").content(),
            ExportFormatOption::Png => Text::new("PNG").content(),
        }
    }
}

#[derive(EnumIter, PartialEq, Clone, Copy)]
enum PngPrecisionOption {
    Rgba8,
    Rgba16,
}

impl PngPrecisionOption {
    fn from_core(precision: &PNGPrecision) -> Self {
        match precision {
            PNGPrecision::RGBA8 => PngPrecisionOption::Rgba8,
            PNGPrecision::RGBA16 => PngPrecisionOption::Rgba16,
        }
    }

    fn to_core(self) -> PNGPrecision {
        match self {
            PngPrecisionOption::Rgba8 => PNGPrecision::RGBA8,
            PngPrecisionOption::Rgba16 => PNGPrecision::RGBA16,
        }
    }
}

impl SelectOption for PngPrecisionOption {
    fn id(self) -> &'static str {
        match self {
            PngPrecisionOption::Rgba8 => "export-png-rgba8",
            PngPrecisionOption::Rgba16 => "export-png-rgba16",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        match self {
            PngPrecisionOption::Rgba8 => Text::new("8-bit").content(),
            PngPrecisionOption::Rgba16 => Text::new("16-bit").content(),
        }
    }
}

pub(super) struct ExportWindow {
    state: ItemLoadState,
    media_pool: Entity<MediaPool>,
    options: ExportOptions,
    project_runtime: ProjectRuntimeHandler,
    progress_bar: WeakEntity<ProgressBar>,

    backend_popup: Entity<PopupButton<ExportBackend>>,
    format_popup: Entity<PopupButton<ExportFormatOption>>,
    // We had to maintain multiple states for export format,
    // because we want to keep user settings when switch export
    // format. That's a necessary tradeoff.
    format: ExportFormatOption,
    jpeg_quality: u8,
    png_precision: PngPrecisionOption,
    jpeg_quality_slider: Entity<SliderWithField>,
    father: WeakEntity<Export>,
}

enum ItemLoadState {
    Loading { _task: Task<()> },
    Loaded,
}

impl ExportWindow {
    pub(super) fn new(
        project_runtime: ProjectRuntimeHandler,
        progress_bar: WeakEntity<ProgressBar>,
        thumb_client: ThumbnailManagerClient,
        default_export_path: PathBuf,
        current_backend: settings::Backend,
        father: WeakEntity<Export>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak_this = cx.weak_entity();
        let options = ExportOptions {
            backend: current_backend,
            format: ExportFormat::default(),
            folder: default_export_path,
            overwrite: true,
        };
        let format = match &options.format {
            ExportFormat::JPEG { .. } => ExportFormatOption::Jpeg,
            ExportFormat::PNG { .. } => ExportFormatOption::Png,
        };
        let jpeg_quality = match ExportFormat::default_jpeg() {
            ExportFormat::JPEG { qualtiy } => qualtiy,
            ExportFormat::PNG { .. } => unreachable!("default_jpeg must be a JPEG format"),
        };
        let png_precision = match ExportFormat::default_png() {
            ExportFormat::PNG { precision } => PngPrecisionOption::from_core(&precision),
            ExportFormat::JPEG { .. } => unreachable!("default_png must be a PNG format"),
        };

        let backend_popup = cx.new(|cx| {
            let weak_this = weak_this.clone();
            let mut button = PopupButton::new("export-backend")
                .min_width(px(90.))
                .tooltip("Export backend")
                .on_select_changed(move |backend: ExportBackend, _window, app| {
                    log_if_err!(
                        weak_this
                            .update(app, |this, cx| {
                                this.options.backend = backend.to_settings();
                                cx.notify();
                            })
                            .context("Failed to update export backend")
                    );
                });
            button.set_selected(Some(ExportBackend::from_settings(&current_backend)), cx);
            button
        });

        let format_popup = cx.new(|cx| {
            let weak_this = weak_this.clone();
            let mut button = PopupButton::new("export-format")
                .min_width(px(90.))
                .tooltip("Export format")
                .on_select_changed(move |format: ExportFormatOption, _window, app| {
                    log_if_err!(
                        weak_this
                            .update(app, |this, cx| {
                                this.format = format;
                                this.sync_format();
                                cx.notify();
                            })
                            .context("Failed to update export format")
                    );
                });
            button.set_selected(Some(ExportFormatOption::Jpeg), cx);
            button
        });

        let jpeg_quality_slider = cx.new(|cx| {
            let weak_this = weak_this.clone();
            SliderWithField::new(
                "Quality",
                jpeg_quality as f32,
                SliderRange {
                    min: 1.0,
                    max: 100.0,
                    step: 1.0,
                },
                move |value, _window, app| {
                    log_if_err!(
                        weak_this
                            .update(app, |this, cx| {
                                this.jpeg_quality = value.round().clamp(1.0, 100.0) as u8;
                                this.sync_format();
                                cx.notify();
                            })
                            .context("Failed to update JPEG quality")
                    );
                },
                window,
                cx,
            )
        });

        // construct media pool
        let prefetch_ratio = project_runtime
            .settings()
            .resolve(|settings| &settings.thumbnail_prefetch_ratio)
            .clamp(0.0, 4.0);
        let config = MediaPoolConfig {
            card_size: Size {
                width: px(150.),
                height: px(140.),
            },
            min_horizontal_gap: px(2.),
            vertical_gap: px(2.),
            thumb_ratio: 4.0 / 3.0,
            prefetch_ratio,
        };
        let media_pool = cx.new(|_cx| MediaPool::new("export-media-pool", config, thumb_client));
        let weak_pool = media_pool.downgrade();
        media_pool.update(cx, |pool, cx| {
            pool.set_filter(|item| matches!(item, LibraryItem::Media { .. }), cx);
            // make edit medias in the top
            pool.set_comparator(
                |item_1, item_2| {
                    let edit_1 = item_1.edits();
                    let edited_1 = edit_1.dirty || edit_1.saved;
                    let edit_2 = item_2.edits();
                    let edited_2 = edit_2.dirty || edit_2.saved;
                    edited_2.cmp(&edited_1)
                },
                cx,
            );
            pool.set_render_card(
                move |card, item, is_selected, app| {
                    render_export_card(card, item, is_selected, weak_pool.clone(), app)
                },
                cx,
            );
            let weak_this = weak_this.clone();
            pool.on_selection_changed(move |app| {
                let _ = weak_this.update(app, |_, cx| cx.notify());
            });
        });
        // construct loading task
        let runtime = project_runtime.clone();
        let task = cx.spawn(async move |this, cx| {
            let items = runtime.list_media().await.unwrap_or_default();
            log_if_err!(
                this.update(cx, |this, cx| {
                    this.media_pool
                        .update(cx, |pool, cx| pool.set_items(items, cx));
                    this.state = ItemLoadState::Loaded;
                    cx.notify();
                })
                .context("Failed to fill export media pool")
            );
        });
        Self {
            state: ItemLoadState::Loading { _task: task },
            project_runtime,
            progress_bar,
            media_pool,
            options,
            backend_popup,
            format_popup,
            format,
            jpeg_quality,
            png_precision,
            jpeg_quality_slider,
            father,
        }
    }

    fn sync_format(&mut self) {
        self.options.format = match self.format {
            ExportFormatOption::Jpeg => ExportFormat::JPEG {
                qualtiy: self.jpeg_quality,
            },
            ExportFormatOption::Png => ExportFormat::PNG {
                precision: self.png_precision.to_core(),
            },
        };
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected =
            self.media_pool
                .read(cx)
                .get_selected_media(|library_item| match library_item {
                    LibraryItem::Media { media, .. } => Some(media.clone()),
                    LibraryItem::Missing { .. } => None,
                });
        let total = selected.len();
        if total == 0 {
            window.show_dialog(cx, || {
                Alert::new()
                    .title("Failed create export task")
                    .description("0 media has been selected")
            });
            return;
        }
        let progress = match self
            .progress_bar
            .update(cx, |bar, cx| bar.track(ExportProgress::new(total), cx))
        {
            Ok(progress) => progress,
            Err(e) => {
                window.show_dialog(cx, || {
                    Alert::new()
                        .title("Failed create export task")
                        .description(format_error(&e))
                });
                return;
            }
        };
        let batch = ExportResults::new(&selected);
        let start_export = {
            let project_runtime = self.project_runtime.clone();
            let options = self.options.clone();
            async move { project_runtime.export(selected, options, progress).await }
        };
        log_if_err!(
            self.father
                .update(cx, |this, cx| {
                    this.submit_task(cx, start_export, batch);
                    cx.notify();
                })
                .context("failed to submit task to export")
        );
    }
}

impl Render for ExportWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_size = window.viewport_size();
        let w = (window_size.width.as_f32() * 0.8).max(800.0);
        let h = (window_size.height.as_f32() * 0.8).max(600.0);
        let r_panel_w = (w * 0.3).clamp(300.0, 600.0);
        let theme = get_theme(cx);
        let weak_this = cx.weak_entity();
        let (selected_count, total_count) = self.media_pool.read_with(cx, |this, _cx| {
            (
                this.get_selected_media(|library_item| match library_item {
                    LibraryItem::Media { media, .. } => Some(media.clone()),
                    LibraryItem::Missing { .. } => None,
                })
                .len(),
                this.get_item_count(|library_item| match library_item {
                    LibraryItem::Media { media, .. } => Some(media.clone()),
                    LibraryItem::Missing { .. } => None,
                }),
            )
        });

        div()
            .w(px(w))
            .h(px(h))
            .p_1()
            .bg(theme.colors.background.canvas)
            // .border(theme.divider_width)
            // .border_color(theme.colors.border.subtle)
            .rounded(theme.radii.panel)
            .flex()
            .child({
                let weak_pool = self.media_pool.downgrade();
                // left media pool
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .v_flex()
                    .p_2()
                    .pr_0()
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(match &self.state {
                                ItemLoadState::Loading { .. } => div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(Loading::new().size(px(20.)))
                                    .into_any_element(),
                                ItemLoadState::Loaded => {
                                    self.media_pool.clone().into_any_element()
                                }
                            }),
                    )
                    .child(
                        // footer bar
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .pr_2()
                            .pt_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        CheckBox::new("export-select-all")
                                            .when(
                                                total_count > 0 && selected_count == total_count,
                                                CheckBox::select,
                                            )
                                            .on_change(move |checked, _window, app| {
                                                log_if_err!(
                                                    weak_pool
                                                        .update(app, |pool, cx| {
                                                            pool.set_all_selected(checked, cx);
                                                        })
                                                        .context(
                                                            "Failed to update export media selection"
                                                        )
                                                );
                                            }),
                                    )
                                    .child(Text::new("Select all").content()),
                            )
                            .child(
                                Text::new(format!(
                                    "Select {selected_count} / {total_count} items"
                                ))
                                .hint(),
                            ),
                    )
            })
            .child(
                // right settings
                div()
                    .w(px(r_panel_w))
                    .h_full()
                    .bg(theme.colors.background.surface)
                    .rounded(theme.radii.panel - px(4.))
                    .v_flex()
                    .p_3()
                    .gap_3()
                    .child(Text::new("Export").title())
                    .child(option_row("Backend", self.backend_popup.clone()))
                    .child(option_row("Format", self.format_popup.clone()))
                    .map(|panel| match self.format {
                        ExportFormatOption::Jpeg => panel.child(self.jpeg_quality_slider.clone()),
                        ExportFormatOption::Png => {
                            let weak_this = weak_this.clone();
                            panel.child(option_row(
                                "Precision",
                                HorizontalSelect::<PngPrecisionOption>::new()
                                    .select(self.png_precision)
                                    .on_select(move |precision, _window, app| {
                                        log_if_err!(
                                            weak_this
                                                .update(app, |this, cx| {
                                                    this.png_precision = precision;
                                                    this.sync_format();
                                                    cx.notify();
                                                })
                                                .context("Failed to update PNG precision")
                                        );
                                    }),
                            ))
                        }
                    })
                    .child({
                        let folder = self.options.folder.display().to_string();
                        let weak_this = weak_this.clone();
                        option_row(
                            "Export Folder",
                            Button::new("export-folder")
                                .normal()
                                .min_w_0()
                                .p_1()
                                .items_center()
                                .tooltip(folder.clone())
                                .child(
                                    Text::new(folder)
                                        .hint()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis_middle(),
                                )
                                .on_click(move |_event, _window, app| {
                                    let rx = app.prompt_for_paths(PathPromptOptions {
                                        files: false,
                                        directories: true,
                                        multiple: false,
                                        prompt: Some("Choose export folder".into()),
                                    });
                                    let weak_this = weak_this.clone();
                                    app.spawn(async move |cx| match rx.await {
                                        Ok(Ok(Some(paths))) => {
                                            let Some(path) = paths.into_iter().next() else {
                                                return;
                                            };
                                            log_if_err!(
                                                weak_this
                                                    .update(cx, |this, cx| {
                                                        this.options.folder = path;
                                                        cx.notify();
                                                    })
                                                    .context("Failed to update export folder")
                                            );
                                        }
                                        Ok(Ok(None)) => {}
                                        Ok(Err(e)) => {
                                            warn!("Failed to choose export folder: {e:#}")
                                        }
                                        Err(_) => {}
                                    })
                                    .detach();
                                }),
                        )
                    })
                    .child(option_row(
                        "Overwrite existing files",
                        CheckBox::new("export-overwrite")
                            .when(self.options.overwrite, CheckBox::select)
                            .on_change({
                                let weak_this = weak_this.clone();
                                move |overwrite, _window, app| {
                                    log_if_err!(
                                        weak_this
                                            .update(app, |this, cx| {
                                                this.options.overwrite = overwrite;
                                                cx.notify();
                                            })
                                            .context("Failed to update export overwrite option")
                                    );
                                }
                            }),
                    ))
                    .child(div().flex_1())
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_end()
                            .gap_4()
                            .child(
                                Button::new("export-cancel")
                                    .normal()
                                    .px_3()
                                    .child(Text::new("Cancel"))
                                    .on_click({
                                        let father = self.father.clone();
                                        move |_event, _window, app| {
                                            log_if_err!(
                                                father
                                                    .update(app, |this, cx| {
                                                        this.close_window(cx);
                                                        cx.notify();
                                                    })
                                                    .context("failed to close export window")
                                            );
                                        }
                                    }),
                            )
                            .child(
                                Button::new("export-start")
                                    .primary()
                                    .px_3()
                                    .child(Text::new("Export"))
                                    .on_click({
                                        let weak_this = weak_this.clone();
                                        let father = self.father.clone();
                                        move |_event, window, cx| {
                                            log_if_err!(
                                                weak_this
                                                    .update(cx, |this, cx| {
                                                        this.export(window, cx);
                                                        cx.notify();
                                                    })
                                                    .context("failed to create export task")
                                            );
                                            log_if_err!(
                                                father
                                                    .update(cx, |this, cx| {
                                                        this.close_window(cx);
                                                        cx.notify();
                                                    })
                                                    .context("failed to close export window")
                                            );
                                        }
                                    }),
                            ),
                    ),
            )
    }
}

fn option_row(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(Text::new(label).content().flex_none())
        .child(control)
}

fn render_export_card(
    card: MediaCard,
    item: &LibraryItem,
    is_selected: bool,
    pool: WeakEntity<MediaPool>,
    app: &mut App,
) -> MediaCard {
    let LibraryItem::Media { media, edits } = item else {
        return card;
    };
    let path = media.path.as_path().to_path_buf();
    card.when(edits.saved, |card| {
        let theme = get_theme(app);
        card.overlay(
            div()
                .id("export-grading-edits-saved")
                .absolute()
                .top(px(3.))
                .left(px(3.))
                .p_1()
                .rounded(theme.radii.medium)
                .shadow_lg()
                .hover(|style| style.bg(theme.colors.interactive.hover.alpha(0.5)))
                .child(img(TextureAsset::ColorWheelRing.texture()).size(px(14.)))
                .tooltip_text("Has saved edits"),
        )
    })
    .overlay({
        let overlay_pool = pool.clone();
        let overlay_path = path.clone();
        div()
            .id(SharedString::from(format!(
                "export-media-select-wrap-{}",
                path.display()
            )))
            .absolute()
            .top(px(3.))
            .right(px(3.))
            // To avoid double toggle
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                CheckBox::new(SharedString::from(format!(
                    "export-media-select-{}",
                    path.display()
                )))
                .when(is_selected, |checkbox| checkbox.select())
                .on_change(move |checked, _window, app| {
                    if app.has_active_drag() {
                        return;
                    }
                    log_if_err!(
                        overlay_pool
                            .update(app, |pool, cx| {
                                pool.set_selected_flag(&overlay_path, checked, cx);
                            })
                            .context("Failed to update export media selection")
                    );
                }),
            )
    })
    .on_sweep({
        let pool = pool.clone();
        let path = path.clone();
        move |_, app| {
            log_if_err!(
                pool.update(app, |pool, cx| pool.toggle_selected(&path, cx))
                    .context("Failed to toggle export media selection while sweeping")
            );
        }
    })
    .on_click({
        let pool = pool;
        move |_event, _window, app| {
            log_if_err!(
                pool.update(app, |pool, cx| pool.toggle_selected(&path, cx))
                    .context("Failed to toggle export media selection")
            );
        }
    })
}

/// A thin wrapper to make entity overlayable
pub struct ExportWindowOverlay {
    window: Entity<ExportWindow>,
}

impl ExportWindowOverlay {
    pub(super) fn new(window: Entity<ExportWindow>) -> Self {
        Self { window }
    }
}

impl Overlayable for ExportWindowOverlay {
    fn id(&self) -> ElementId {
        ElementId::View(self.window.entity_id())
    }

    fn dismiss(&self) -> bool {
        true
    }

    fn render_window(&self, _window: &mut Window, _cx: &mut App) -> AnyElement {
        self.window.clone().into_any_element()
    }
}
