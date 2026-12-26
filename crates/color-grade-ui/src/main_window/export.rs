use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Context as _;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, ElementId, Entity, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, Render, RenderImage, SharedString, Size,
    StatefulInteractiveElement, Styled, Task, UniformListScrollHandle, WeakEntity, Window, div, px,
};
use uuid::Uuid;

use color_grade_core::media::{EditStatus, LibraryItem, Media};
use color_grade_core::project::ProjectRuntimeHandler;
use color_grade_core::thumbnail::{ThumbnailManagerClient, ThumbnailSize};

use crate::components::{
    Button, CardGrid, CheckBox, Loading, MediaCard, Overlay, Overlayable, ProgressBar,
    ResizeSensitive, ScrollArea, Text, Warn,
};
use crate::get_theme;

pub(super) struct Export {
    project_uuid: Uuid,
    state: ExportState,

    overlay_layer: Entity<Overlay<ExportWindowOverlay>>,
    project_runtime: ProjectRuntimeHandler,
    thumb_client: ThumbnailManagerClient,
    progress_bar: WeakEntity<ProgressBar>,
}

enum ExportState {
    Stale,
    Exporting,
    WindowUp(Entity<ExportWindow>),
}

impl Export {
    pub(super) fn new(
        project_uuid: Uuid,
        progress_bar: WeakEntity<ProgressBar>,
        project_runtime: ProjectRuntimeHandler,
        thumb_client: ThumbnailManagerClient,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak_this = cx.weak_entity();
        Self {
            project_uuid,
            state: ExportState::Stale,
            overlay_layer: cx.new(|_cx| {
                Overlay::new(move |cx| {
                    log_if_err!(
                        weak_this
                            .update(cx, |this, cx| {
                                let ExportState::WindowUp(window) = &this.state else {
                                    return;
                                };
                                let window = window.clone();
                                window.update(cx, |window, cx| window.clear_thumbnails(cx));
                                this.state = ExportState::Stale;
                                cx.notify();
                            })
                            .context("failed to notify export overlay layer is stale")
                    )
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
                ExportState::WindowUp(_) => {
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
                                    let project_uuid = this.project_uuid;
                                    let runtime = this.project_runtime.clone();
                                    let thumb_client = this.thumb_client.clone();
                                    let window = cx.new(|cx| {
                                        ExportWindow::new(
                                            &project_uuid,
                                            runtime,
                                            thumb_client,
                                            cx,
                                        )
                                    });
                                    this.overlay_layer.update(cx, |overlay, cx| {
                                        overlay.open(ExportWindowOverlay(window.clone()));
                                        cx.notify();
                                    });
                                    this.state = ExportState::WindowUp(window);
                                    cx.notify();
                                })
                                .context("Failed to create export window")
                        )
                    }),
            )
    }
}

#[derive(Clone)]
enum ThumbnailState {
    Loading { _task: Rc<Task<()>> },
    Loaded(Arc<RenderImage>),
    Failed,
}

pub(super) struct ExportWindow {
    id: String,
    state: ItemLoadState,
    project_runtime: ProjectRuntimeHandler,
    thumb_client: ThumbnailManagerClient,

    thumbnails: HashMap<Arc<Media>, ThumbnailState>,
    selected: HashSet<Arc<Media>>,
    list_scroll_handle: UniformListScrollHandle,
    width: Pixels,
}

enum ItemLoadState {
    Loading(Task<()>),
    Loaded(Vec<(Arc<Media>, EditStatus)>),
}

impl ExportWindow {
    fn new(
        project_uuid: &Uuid,
        project_runtime: ProjectRuntimeHandler,
        thumb_client: ThumbnailManagerClient,
        cx: &mut Context<Self>,
    ) -> Self {
        let runtime = project_runtime.clone();
        let task = cx.spawn(async move |this, cx| {
            let items = runtime.list_media().await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                // Filter missing media
                let items = items
                    .into_iter()
                    .filter_map(|item| match item {
                        LibraryItem::Media { media, edits } => Some((media, edits)),
                        LibraryItem::Missing { .. } => None,
                    })
                    .collect();
                this.state = ItemLoadState::Loaded(items);
                cx.notify();
            });
        });
        Self {
            id: format!("{project_uuid}-export-window"),
            state: ItemLoadState::Loading(task),
            project_runtime,
            thumb_client,
            thumbnails: HashMap::new(),
            selected: HashSet::new(),
            list_scroll_handle: UniformListScrollHandle::new(),
            width: px(200.),
        }
    }

    fn toggle_selected(&mut self, media: &Arc<Media>) {
        if !self.selected.remove(media) {
            self.selected.insert(media.clone());
        }
    }

    fn fetch_thumbs(
        &mut self,
        new_visible: HashSet<Arc<Media>>,
        cx: &mut Context<Self>,
        window: &mut Window,
    ) {
        const THUMBNAIL_SIZE: ThumbnailSize = ThumbnailSize::Px256;

        let added: Vec<_> = new_visible
            .iter()
            .filter(|key| !self.thumbnails.contains_key(*key))
            .cloned()
            .collect();
        let removed: Vec<_> = self
            .thumbnails
            .keys()
            .filter(|key| !new_visible.contains(*key))
            .cloned()
            .collect();

        for media in added {
            let client = self.thumb_client.clone();
            let task_media = media.clone();
            let task = cx.spawn(async move |this, cx| {
                let thumb = client.request(task_media.clone(), THUMBNAIL_SIZE).await;
                log_if_err!(
                    this.update(cx, |this, cx| {
                        let Some(slot) = this.thumbnails.get_mut(&task_media) else {
                            return;
                        };
                        if !matches!(*slot, ThumbnailState::Loading { .. }) {
                            return;
                        }
                        *slot = match thumb {
                            Some(thumb) => {
                                ThumbnailState::Loaded(Arc::new(RenderImage::new(vec![
                                    image::Frame::new(thumb.frame.to_image()),
                                ])))
                            }
                            None => ThumbnailState::Failed,
                        };
                        cx.notify();
                    })
                    .context("Failed to store fetched thumbnail into ExportWindow")
                );
            });
            self.thumbnails.insert(
                media,
                ThumbnailState::Loading {
                    _task: Rc::new(task),
                },
            );
        }

        for media in removed {
            if let Some(ThumbnailState::Loaded(old)) = self.thumbnails.remove(&media) {
                log_if_err!(
                    window
                        .drop_image(old)
                        .context("Failed to drop old thumbnail texture in ExportWindow")
                );
            }
        }
    }

    fn clear_thumbnails(&mut self, cx: &mut Context<Self>) {
        for (_, state) in self.thumbnails.drain() {
            if let ThumbnailState::Loaded(image) = state {
                cx.drop_image(image, None);
            }
        }
    }
}

impl Render for ExportWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_size = window.viewport_size();
        let w = (window_size.width.as_f32() * 0.8).max(800.0);
        let h = (window_size.height.as_f32() * 0.8).max(600.0);
        let theme = get_theme(cx);
        let this = cx.weak_entity();

        div()
            .w(px(w))
            .h(px(h))
            .bg(theme.colors.background.canvas)
            .flex()
            .p_1p5()
            .child(
                // left media pool
                div().flex_1().min_w_0().h_full().child(match &self.state {
                    ItemLoadState::Loading(_) => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Loading::new().size(px(20.)))
                        .into_any_element(),
                    ItemLoadState::Loaded(items) => ResizeSensitive::new()
                        .size_full()
                        .on_resize({
                            let this = this.clone();
                            move |bounds, _window, app| {
                                let width = bounds.size.width;
                                log_if_err!(
                                    this.update(app, |this, cx| {
                                        if this.width != width {
                                            this.width = width;
                                            cx.notify();
                                        }
                                    })
                                    .context("Failed to update ExportWindow media pool width")
                                );
                            }
                        })
                        .child(media_list(
                            format!("{}-export-media-grid", self.id).into(),
                            items.len(),
                            this,
                            self.list_scroll_handle.clone(),
                            self.width,
                        ))
                        .into_any_element(),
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

fn media_list(
    grid_id: SharedString,
    medias_len: usize,
    this: WeakEntity<ExportWindow>,
    scroll_handle: UniformListScrollHandle,
    width: Pixels,
) -> AnyElement {
    const MEDIA_CARD_SIZE: Size<Pixels> = Size {
        width: px(130.),
        height: px(120.),
    };
    const MEDIA_GRID_GAP: Pixels = px(2.);
    const THUMB_RATIO: f32 = 4.0 / 3.0;
    const PREFETCH_RATIO: f32 = 1.0;

    ScrollArea::new(scroll_handle.clone())
        .id("export-scrollbar")
        .size_full()
        .keep_view_center(move |width, _window, _cx| {
            CardGrid::cal_content_height(
                MEDIA_CARD_SIZE,
                MEDIA_GRID_GAP,
                MEDIA_GRID_GAP,
                width,
                medias_len,
            )
        })
        .child(
            CardGrid::new(grid_id)
                .width(width)
                .card_size(MEDIA_CARD_SIZE)
                .min_horizontal_gap(MEDIA_GRID_GAP)
                .vertical_gap(MEDIA_GRID_GAP)
                .item_count(medias_len)
                .track_scroll(&scroll_handle)
                .on_visible_range({
                    let this = this.clone();
                    move |range, window, app| {
                        let prefetch = this
                            .read_with(app, |this, _cx| {
                                let ItemLoadState::Loaded(items) = &this.state else {
                                    return HashSet::new();
                                };
                                let total = items.len();
                                let start = range.start.min(total);
                                let end = range.end.min(total);
                                let margin =
                                    ((end - start) as f32 * PREFETCH_RATIO * 0.5).round() as usize;
                                (start.saturating_sub(margin)..(end + margin).min(total))
                                    .filter_map(|i| items.get(i))
                                    .map(|(media, _)| media.clone())
                                    .collect::<HashSet<_>>()
                            })
                            .unwrap_or_default();
                        let this = this.clone();
                        window.defer(app, move |window, app| {
                            log_if_err!(
                                this.update(app, |this, cx| {
                                    this.fetch_thumbs(prefetch, cx, window);
                                })
                                .context("Failed to fetch thumbnails for ExportWindow")
                            );
                        });
                    }
                })
                .render_item(move |index, _window, app| {
                    let Some((media, edits, thumb, is_selected)) = this
                        .read_with(app, |this, _cx| {
                            let ItemLoadState::Loaded(items) = &this.state else {
                                return None;
                            };
                            let (media, edits) = items.get(index)?;
                            let thumb = this.thumbnails.get(media).cloned();
                            let is_selected = this.selected.contains(media);
                            Some((media.clone(), *edits, thumb, is_selected))
                        })
                        .ok()
                        .flatten()
                    else {
                        return div().into_any_element();
                    };

                    let path = media.path.as_path().to_path_buf();
                    let title = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    let theme = get_theme(app);
                    let mut card = MediaCard::new(
                        SharedString::from(format!("export-media-{}", path.display())),
                        MEDIA_CARD_SIZE,
                        THUMB_RATIO,
                    )
                    .subtitle(title.clone())
                    .tooltip(title)
                    .selected(is_selected)
                    .when(edits.dirty, |card| card.dotted());

                    card = match thumb {
                        Some(ThumbnailState::Loaded(image)) => card.thumbnail(Some(image)),
                        Some(ThumbnailState::Failed) => card,
                        Some(ThumbnailState::Loading { .. }) | None => {
                            card.thumbnail_placeholder(Loading::new().size(px(32.)))
                        }
                    };

                    let overlay_this = this.clone();
                    let overlay_media = media.clone();
                    let overlay_path = path.clone();
                    card = card.overlay(
                        div()
                            .id(SharedString::from(format!(
                                "export-media-select-wrap-{}",
                                overlay_path.display()
                            )))
                            .absolute()
                            .top(px(3.))
                            .right(px(3.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(
                                CheckBox::new(SharedString::from(format!(
                                    "export-media-select-{}",
                                    overlay_path.display()
                                )))
                                .when(is_selected, |checkbox| checkbox.select())
                                .on_change(
                                    move |checked, _window, app| {
                                        let media = overlay_media.clone();
                                        log_if_err!(
                                            overlay_this
                                                .update(app, |this, cx| {
                                                    if checked {
                                                        this.selected.insert(media.clone());
                                                    } else {
                                                        this.selected.remove(&media);
                                                    }
                                                    cx.notify();
                                                })
                                                .context("Failed to update export media selection")
                                        );
                                    },
                                ),
                            ),
                    );

                    let this = this.clone();
                    card.on_click(move |_event, _window, app| {
                        let media = media.clone();
                        log_if_err!(
                            this.update(app, |this, cx| {
                                this.toggle_selected(&media);
                                cx.notify();
                            })
                            .context("Failed to toggle export media selection")
                        );
                    })
                    .into_any_element()
                }),
        )
        .into_any_element()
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
