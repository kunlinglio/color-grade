use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Context as _;
use color_grade_core::media::{LibraryItem, Media};
use color_grade_core::thumbnail::{ThumbnailManagerClient, ThumbnailSize};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, IntoElement, ParentElement, Pixels, Render, RenderImage, SharedString, Size,
    Styled, Task, UniformListScrollHandle, Window, div, px,
};

use crate::components::{CardGrid, Loading, MediaCard, ResizeSensitive, ScrollArea};

#[derive(Clone, Copy)]
pub(super) struct MediaPoolConfig {
    pub card_size: Size<Pixels>,
    pub min_horizontal_gap: Pixels,
    pub vertical_gap: Pixels,
    pub thumb_ratio: f32,
    pub prefetch_ratio: f32,
}

/// A filtered and sorted list of media.
pub(super) struct MediaList {
    all: Vec<LibraryItem>,
    visible: Vec<LibraryItem>,
    filter: Rc<dyn Fn(&LibraryItem) -> bool>,
    comparator: Rc<dyn Fn(&LibraryItem, &LibraryItem) -> Ordering>,
}

impl MediaList {
    fn new() -> Self {
        Self {
            all: Vec::new(),
            visible: Vec::new(),
            filter: Rc::new(|_| true),
            comparator: Rc::new(|a, b| a.path().cmp(b.path())),
        }
    }

    fn rebuild(&mut self) {
        let mut visible: Vec<_> = self
            .all
            .iter()
            .filter(|item| (self.filter)(item))
            .cloned()
            .collect();
        visible.sort_by(|a, b| (self.comparator)(a, b));
        self.visible = visible;
    }

    fn set_items(&mut self, items: Vec<LibraryItem>) {
        self.all = items;
        self.rebuild();
    }

    fn set_filter(&mut self, filter: impl Fn(&LibraryItem) -> bool + 'static) {
        self.filter = Rc::new(filter);
        self.rebuild();
    }

    fn set_comparator(
        &mut self,
        comparator: impl Fn(&LibraryItem, &LibraryItem) -> Ordering + 'static,
    ) {
        self.comparator = Rc::new(comparator);
        self.rebuild();
    }

    fn all(&self) -> &[LibraryItem] {
        &self.all
    }

    fn visible(&self) -> &[LibraryItem] {
        &self.visible
    }
}

#[derive(Clone)]
enum ThumbnailState {
    Loading { _task: Rc<Task<()>> },
    Loaded(Arc<RenderImage>),
    Failed,
}

pub(super) struct MediaPool {
    id: SharedString,
    config: MediaPoolConfig,
    list: MediaList,
    thumbnails: HashMap<Arc<Media>, ThumbnailState>,
    thumb_client: ThumbnailManagerClient,
    scroll_handle: UniformListScrollHandle,
    width: Pixels,
    selected: HashSet<PathBuf>,
    render_card: Rc<dyn Fn(MediaCard, &LibraryItem, bool, &mut App) -> MediaCard + 'static>,
    on_selection_changed: Option<Rc<dyn Fn(&mut App)>>,
}

impl MediaPool {
    pub(super) fn new(
        id: impl Into<SharedString>,
        config: MediaPoolConfig,
        thumb_client: ThumbnailManagerClient,
    ) -> Self {
        Self {
            id: id.into(),
            config,
            list: MediaList::new(),
            thumbnails: HashMap::new(),
            thumb_client,
            scroll_handle: UniformListScrollHandle::new(),
            width: px(200.),
            selected: HashSet::new(),
            render_card: Rc::new(|card, _, _, _| card),
            on_selection_changed: None,
        }
    }

    pub(super) fn on_selection_changed(&mut self, callback: impl Fn(&mut App) + 'static) {
        self.on_selection_changed = Some(Rc::new(callback));
    }

    pub(super) fn set_render_card(
        &mut self,
        render_card: impl Fn(MediaCard, &LibraryItem, bool, &mut App) -> MediaCard + 'static,
        cx: &mut Context<Self>,
    ) {
        self.render_card = Rc::new(render_card);
        cx.notify();
    }

    pub(super) fn set_items(&mut self, items: Vec<LibraryItem>, cx: &mut Context<Self>) {
        self.list.set_items(items);

        let present: HashSet<Arc<Media>> = self
            .list
            .all()
            .iter()
            .filter_map(|entry| entry.media().cloned())
            .collect();
        self.thumbnails.retain(|media, _| present.contains(media));
        cx.notify();
    }

    pub(super) fn get_item_count<T>(&self, filter: impl Fn(&LibraryItem) -> Option<T>) -> usize {
        self.list
            .all
            .iter()
            .filter_map(filter)
            .count()
    }

    pub(super) fn set_filter(
        &mut self,
        filter: impl Fn(&LibraryItem) -> bool + 'static,
        cx: &mut Context<Self>,
    ) {
        self.list.set_filter(filter);
        cx.notify();
    }

    pub(super) fn set_comparator(
        &mut self,
        comparator: impl Fn(&LibraryItem, &LibraryItem) -> Ordering + 'static,
        cx: &mut Context<Self>,
    ) {
        self.list.set_comparator(comparator);
        cx.notify();
    }

    pub(super) fn set_selected(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        self.selected.clear();
        if let Some(path) = path {
            self.selected.insert(path.to_path_buf());
        }
        cx.notify();
        if let Some(callback) = &self.on_selection_changed {
            callback(cx);
        }
    }

    pub(super) fn set_all_selected(&mut self, selected: bool, cx: &mut Context<Self>) {
        self.selected.clear();
        if selected {
            self.selected.extend(
                self.list
                    .visible()
                    .iter()
                    .map(|item| item.path().to_path_buf()),
            );
        }
        cx.notify();
        if let Some(callback) = &self.on_selection_changed {
            callback(cx);
        }
    }

    pub(super) fn set_selected_flag(
        &mut self,
        path: &Path,
        selected: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = if selected {
            self.selected.insert(path.to_path_buf())
        } else {
            self.selected.remove(path)
        };
        if changed {
            cx.notify();
            if let Some(callback) = &self.on_selection_changed {
                callback(cx);
            }
        }
    }

    pub(super) fn get_selected_media<T>(
        &self,
        filter: impl Fn(&LibraryItem) -> Option<T>,
    ) -> Vec<T> {
        self.list
            .all
            .iter()
            .filter_map(|library_item| {
                self.selected.get(library_item.path())?;
                filter(library_item)
            })
            .collect()
    }

    pub(super) fn toggle_selected(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.selected.remove(path) {
            self.selected.insert(path.to_path_buf());
        }
        cx.notify();
        if let Some(callback) = &self.on_selection_changed {
            callback(cx);
        }
    }

    fn fetch_thumbs(&mut self, new_visible: HashSet<Arc<Media>>, cx: &mut Context<Self>) {
        const THUMBNAIL_SIZE: ThumbnailSize = ThumbnailSize::Px256;

        let added: Vec<_> = new_visible
            .iter()
            .filter(|key| !self.thumbnails.contains_key(*key))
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
                    .context("Failed to store fetched thumbnail into MediaPool")
                );
            });
            self.thumbnails.insert(
                media,
                ThumbnailState::Loading {
                    _task: Rc::new(task),
                },
            );
        }

        self.thumbnails
            .retain(|media, _| new_visible.contains(media));
    }
}

impl Render for MediaPool {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let item_count = self.list.visible().len();
        let config = self.config;
        let grid_id = SharedString::from(format!("{}-grid", self.id));
        let scrollbar_id = SharedString::from(format!("{}-scrollbar", self.id));
        let self_id = self.id.clone();
        let scroll_handle = self.scroll_handle.clone();
        let width = self.width;
        // The scrollbar is overlaid on the right edge of the scroll area.
        const SCROLLBAR_GUTTER: Pixels = px(4.);
        let content_width = (width - SCROLLBAR_GUTTER).max(px(0.));
        let this = cx.weak_entity();

        ResizeSensitive::new()
            .size_full()
            .on_resize({
                let this = this.clone();
                move |bounds, _window, app| {
                    let width = bounds.size.width;
                    log_if_err!(
                        this.update(app, |pool, cx| {
                            if pool.width != width {
                                pool.width = width;
                                cx.notify();
                            }
                        })
                        .context("Failed to update MediaPool width")
                    );
                }
            })
            .child(
                ScrollArea::new(scroll_handle.clone())
                    .id(scrollbar_id)
                    .size_full()
                    .keep_view_center(move |width, _window, _cx| {
                        CardGrid::cal_content_height(
                            config.card_size,
                            config.min_horizontal_gap,
                            config.vertical_gap,
                            (width - SCROLLBAR_GUTTER).max(px(0.)),
                            item_count,
                        )
                    })
                    .child(
                        CardGrid::new(grid_id)
                            .width(content_width)
                            .card_size(config.card_size)
                            .min_horizontal_gap(config.min_horizontal_gap)
                            .vertical_gap(config.vertical_gap)
                            .item_count(item_count)
                            .track_scroll(&scroll_handle)
                            .on_visible_range({
                                let this = this.clone();
                                let prefetch_ratio = config.prefetch_ratio;
                                move |range, window, app| {
                                    let prefetch = this
                                        .read_with(app, |pool, _| {
                                            let items = pool.list.visible();
                                            let total = items.len();
                                            let start = range.start.min(total);
                                            let end = range.end.min(total);
                                            let margin =
                                                ((end - start) as f32 * prefetch_ratio * 0.5)
                                                    .round()
                                                    as usize;
                                            (start.saturating_sub(margin)
                                                ..(end + margin).min(total))
                                                .filter_map(|i| items.get(i))
                                                .filter_map(|entry| entry.media().cloned())
                                                .collect::<HashSet<_>>()
                                        })
                                        .unwrap_or_default();
                                    let this = this.clone();
                                    window.defer(app, move |_window, app| {
                                        log_if_err!(
                                            this.update(app, |pool, cx| {
                                                pool.fetch_thumbs(prefetch, cx);
                                            })
                                            .context("Failed to fetch thumbnails for MediaPool")
                                        );
                                    });
                                }
                            })
                            .render_item({
                                let this = this.clone();
                                move |index, _window, app| {
                                    let Some((entry, thumb, is_selected, render_card)) = this
                                        .read_with(app, |pool, _| {
                                            let entry = pool.list.visible().get(index)?.clone();
                                            let thumb = entry.media().and_then(|media| {
                                                pool.thumbnails.get(media).cloned()
                                            });
                                            let is_selected = pool.selected.contains(entry.path());
                                            Some((
                                                entry,
                                                thumb,
                                                is_selected,
                                                pool.render_card.clone(),
                                            ))
                                        })
                                        .ok()
                                        .flatten()
                                    else {
                                        return div().into_any_element();
                                    };

                                    let path = entry.path().to_path_buf();
                                    let title = path
                                        .file_name()
                                        .map(|name| name.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| path.display().to_string());
                                    let mut card = MediaCard::new(
                                        SharedString::from(format!(
                                            "{}-media-{}",
                                            self_id,
                                            path.display()
                                        )),
                                        config.card_size,
                                        config.thumb_ratio,
                                    )
                                    .subtitle(title.clone())
                                    .tooltip(title)
                                    .selected(is_selected)
                                    .when(entry.edits().dirty, |card| card.dotted());

                                    card = match thumb {
                                        Some(ThumbnailState::Loaded(image)) => {
                                            card.thumbnail(Some(image))
                                        }
                                        Some(ThumbnailState::Failed) => card,
                                        Some(ThumbnailState::Loading { .. }) | None => {
                                            card.thumbnail_placeholder(Loading::new().size(px(32.)))
                                        }
                                    };

                                    (render_card)(card, &entry, is_selected, app).into_any_element()
                                }
                            }),
                    ),
            )
    }
}
