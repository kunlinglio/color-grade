use anyhow::Context as _;
use color_grade_core::path::AbsolutePath;
use color_grade_core::settings::{self};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, ElementId, Entity, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, SharedString, Size, StatefulInteractiveElement, Styled,
    Task, WeakEntity, Window, div, img, px,
};
use strum::EnumIter;

use color_grade_core::media::LibraryItem;
use color_grade_core::project::{ExportFormat, ExportOptions, ProjectRuntimeHandler};
use color_grade_core::thumbnail::ThumbnailManagerClient;

use crate::assets::TextureAsset;
use crate::components::{
    CheckBox, Loading, MediaCard, Overlayable, SelectOption, Text, TooltipExt as _,
};
use crate::get_theme;

use crate::main_window::media_pool::{MediaPool, MediaPoolConfig};

pub(super) struct ExportWindow {
    state: ItemLoadState,
    media_pool: Entity<MediaPool>,
    options: ExportOptions,
}

enum ItemLoadState {
    Loading { _task: Task<()> },
    Loaded,
}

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
        "export-backend-option"
    }

    fn display(self, _app: &App) -> impl IntoElement {
        match self {
            ExportBackend::CPU => Text::new("CPU Backend").content(),
            ExportBackend::Scalar => Text::new("Scalar Backend").content(),
        }
    }

    fn tooltip(self) -> Option<&'static str> {
        match self {
            ExportBackend::CPU => Some("Use CPU Backend"),
            ExportBackend::Scalar => Some("Scalar Backend"),
        }
    }
}

impl ExportWindow {
    pub(super) fn new(
        project_runtime: ProjectRuntimeHandler,
        thumb_client: ThumbnailManagerClient,
        default_export_path: AbsolutePath,
        current_backend: settings::Backend,
        cx: &mut Context<Self>,
    ) -> Self {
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
        });
        // construct loading task
        let runtime = project_runtime.clone();
        let task = cx.spawn(async move |this, cx| {
            let items = runtime.list_media().await.unwrap_or_default();
            log_if_err!(
                this.update_in(cx, |this, window, cx| {
                    this.media_pool
                        .update(cx, |pool, cx| pool.set_items(items, window, cx));
                    this.state = ItemLoadState::Loaded;
                    cx.notify();
                })
                .context("Failed to fill export media pool")
            );
        });
        Self {
            state: ItemLoadState::Loading { _task: task },
            media_pool,
            options: ExportOptions {
                backend: current_backend,
                format: ExportFormat::default(),
                folder: default_export_path,
            },
        }
    }

    pub(super) fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.media_pool
            .update(cx, |pool, cx| pool.clear(window, cx))
    }
}

impl Render for ExportWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_size = window.viewport_size();
        let w = (window_size.width.as_f32() * 0.8).max(800.0);
        let h = (window_size.height.as_f32() * 0.8).max(600.0);
        let r_panel_w = (w * 0.3).clamp(300.0, 600.0);
        let theme = get_theme(cx);

        div()
            .w(px(w))
            .h(px(h))
            .p_1()
            .bg(theme.colors.background.canvas)
            // .border(theme.divider_width)
            // .border_color(theme.colors.border.subtle)
            .rounded(theme.radii.panel)
            .flex()
            .child(
                // left media pool
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p_2()
                    .pr_0()
                    .child(match &self.state {
                        ItemLoadState::Loading { .. } => div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Loading::new().size(px(20.)))
                            .into_any_element(),
                        ItemLoadState::Loaded => self.media_pool.clone().into_any_element(),
                    }),
            )
            .child(
                // right settings
                div()
                    .w(px(r_panel_w))
                    .h_full()
                    .bg(theme.colors.background.surface)
                    .rounded(theme.radii.panel - px(4.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_between()
                            .gap_2()
                            .py_1()
                            .child(Text::new("Backend").content()),
                        // .child(PopupButton::new("export-option")),
                    ),
            )
    }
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
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                CheckBox::new(SharedString::from(format!(
                    "export-media-select-{}",
                    path.display()
                )))
                .when(is_selected, |checkbox| checkbox.select())
                .on_change(move |checked, _window, app| {
                    let path = overlay_path.clone();
                    log_if_err!(
                        overlay_pool
                            .update(app, |pool, cx| {
                                pool.set_selected_flag(&path, checked, cx);
                            })
                            .context("Failed to update export media selection")
                    );
                }),
            )
    })
    .on_click({
        let pool = pool;
        move |_event, _window, app| {
            let path = path.clone();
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
