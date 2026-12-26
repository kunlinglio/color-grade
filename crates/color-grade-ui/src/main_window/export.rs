use anyhow::Context as _;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, ElementId, Entity, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, SharedString, Size, StatefulInteractiveElement, Styled,
    Task, WeakEntity, Window, div, img, px,
};
use uuid::Uuid;

use color_grade_core::media::LibraryItem;
use color_grade_core::project::ProjectRuntimeHandler;
use color_grade_core::thumbnail::ThumbnailManagerClient;

use crate::assets::TextureAsset;
use crate::components::{
    Button, CheckBox, Loading, MediaCard, Overlay, Overlayable, ProgressBar, Text, TooltipExt as _,
    Warn,
};
use crate::get_theme;

use super::media_pool::{MediaPool, MediaPoolConfig};

pub(super) struct Export {
    state: ExportState,

    overlay_layer: Entity<Overlay<ExportWindowOverlay>>,
    project_runtime: ProjectRuntimeHandler,
    pool: Entity<MediaPool>,
    progress_bar: WeakEntity<ProgressBar>,
}

enum ExportState {
    Stale,
    Exporting,
    WindowUp,
}

impl Export {
    pub(super) fn new(
        project_uuid: Uuid,
        progress_bar: WeakEntity<ProgressBar>,
        project_runtime: ProjectRuntimeHandler,
        thumb_client: ThumbnailManagerClient,
        cx: &mut Context<Self>,
    ) -> Self {
        let prefetch_ratio = project_runtime
            .settings()
            .resolve(|settings| &settings.thumbnail_prefetch_ratio)
            .clamp(0.0, 4.0);
        let config = MediaPoolConfig {
            card_size: Size {
                width: px(130.),
                height: px(120.),
            },
            min_horizontal_gap: px(2.),
            vertical_gap: px(2.),
            thumb_ratio: 4.0 / 3.0,
            prefetch_ratio,
        };
        let pool = cx.new(|_cx| {
            MediaPool::new(
                format!("{project_uuid}-export-media-pool"),
                config,
                thumb_client,
            )
        });
        let weak_pool = pool.downgrade();
        pool.update(cx, |pool, cx| {
            pool.set_filter(|item| matches!(item, LibraryItem::Media { .. }), cx);
            pool.set_render_card(
                move |card, item, is_selected, app| {
                    render_export_card(card, item, is_selected, weak_pool.clone(), app)
                },
                cx,
            );
        });

        let weak_this = cx.weak_entity();
        let weak_pool = pool.downgrade();
        Self {
            state: ExportState::Stale,
            overlay_layer: cx.new(|_cx| {
                Overlay::new(move |window, cx| {
                    log_if_err!(
                        weak_this
                            .update(cx, |this, cx| {
                                if matches!(this.state, ExportState::WindowUp) {
                                    this.state = ExportState::Stale;
                                    cx.notify();
                                }
                            })
                            .context("failed to notify export overlay layer is stale")
                    );
                    log_if_err!(
                        weak_pool
                            .update(cx, |pool, cx| pool.clear(window, cx))
                            .context("failed to clear export media pool")
                    );
                })
            }),
            progress_bar,
            project_runtime,
            pool,
        }
    }

    pub(super) fn layer(&self) -> Entity<Overlay<ExportWindowOverlay>> {
        self.overlay_layer.clone()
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
                ExportState::WindowUp => {
                    Warn::new("What to show on titlebar when window up is not implemented!")
                        .into_any_element()
                }
            })
            .child(
                Button::new("export")
                    .p_1()
                    .primary()
                    .child(Text::new("Export"))
                    .on_click(move |_event, _window, cx| {
                        log_if_err!(
                            weak_this
                                .update(cx, |this, cx| {
                                    if !matches!(this.state, ExportState::Stale) {
                                        warn!("Export is not in stale state, ignore open window request");
                                        return;
                                    }
                                    let runtime = this.project_runtime.clone();
                                    let pool = this.pool.clone();
                                    let window = cx.new(|cx| {
                                        ExportWindow::new(runtime, pool, cx)
                                    });
                                    this.overlay_layer.update(cx, |overlay, cx| {
                                        overlay.open(ExportWindowOverlay(window));
                                        cx.notify();
                                    });
                                    this.state = ExportState::WindowUp;
                                    cx.notify();
                                })
                                .context("Failed to create export window")
                        )
                    }),
            )
    }
}

pub(super) struct ExportWindow {
    state: ItemLoadState,
    pool: Entity<MediaPool>,
}

enum ItemLoadState {
    Loading { _task: Task<()> },
    Loaded,
}

impl ExportWindow {
    fn new(
        project_runtime: ProjectRuntimeHandler,
        pool: Entity<MediaPool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let runtime = project_runtime.clone();
        let task = cx.spawn(async move |this, cx| {
            let items = runtime.list_media().await.unwrap_or_default();
            log_if_err!(
                this.update_in(cx, |this, window, cx| {
                    this.pool
                        .update(cx, |pool, cx| pool.set_items(items, window, cx));
                    this.state = ItemLoadState::Loaded;
                    cx.notify();
                })
                .context("Failed to fill export media pool")
            );
        });
        Self {
            state: ItemLoadState::Loading { _task: task },
            pool,
        }
    }
}

impl Render for ExportWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_size = window.viewport_size();
        let w = (window_size.width.as_f32() * 0.8).max(800.0);
        let h = (window_size.height.as_f32() * 0.8).max(600.0);
        let theme = get_theme(cx);

        div()
            .w(px(w))
            .h(px(h))
            .bg(theme.colors.background.canvas)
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
                        ItemLoadState::Loaded => self.pool.clone().into_any_element(),
                    }),
            )
            .child(
                // right settings
                div()
                    .w(px(300.0))
                    .h_full()
                    .bg(theme.colors.background.surface)
                    .rounded(theme.radii.panel),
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
    let mut card = card;
    if edits.saved {
        let theme = get_theme(app);
        card = card.overlay(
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
        );
    }
    let overlay_pool = pool.clone();
    let overlay_path = path.clone();
    let card = card.overlay(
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
            ),
    );
    card.on_click({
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

pub(super) struct ExportWindowOverlay(Entity<ExportWindow>);

impl Overlayable for ExportWindowOverlay {
    fn id(&self) -> ElementId {
        ElementId::View(self.0.entity_id())
    }

    fn dismiss(&self) -> bool {
        true
    }

    fn render_window(&self, _window: &mut Window, _cx: &mut App) -> AnyElement {
        self.0.clone().into_any_element()
    }
}
