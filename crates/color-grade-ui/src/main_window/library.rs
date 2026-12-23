use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::Context as _;
use color_grade_core::settings::ProjectSettingsContext;
use gpui::*;
use gpui_base::StyledExt as _;
use strum::EnumIter;

use crate::assets::{AppIcon, TextureAsset};
use crate::components::{
    Alert, CardGrid, DialogWindowExt as _, Icon, Loading, MediaCard, PopupButton, ResizeSensitive,
    ScrollArea, SelectOption, Text, TooltipExt as _,
};
use crate::get_theme;
use crate::main_window::Editor;
use color_grade_core::media::{self, LibraryItem, Media, MediaSubscription};
use color_grade_core::thumbnail::{ThumbnailManagerClient, ThumbnailSize};

use super::{MainWindow, panel_header};

/// Thumbnail width / height.
const THUMB_RATIO: f32 = 4.0 / 3.0;

#[derive(Clone, Copy, EnumIter, PartialEq)]
enum MediaSortBy {
    Path,
    Name,
    Hash,
}

impl SelectOption for MediaSortBy {
    fn id(self) -> &'static str {
        match self {
            MediaSortBy::Hash => "library-sort_by-hash",
            MediaSortBy::Name => "library-sort_by-name",
            MediaSortBy::Path => "library-sort_by-path",
        }
    }
    fn display(self, _app: &App) -> impl IntoElement {
        div().w(px(60.)).flex().justify_center().child(match self {
            MediaSortBy::Path => Text::new("Path").content(),
            MediaSortBy::Name => Text::new("Name").content(),
            MediaSortBy::Hash => Text::new("Hash").content(),
        })
    }
}

/// A sorted list for storing media in a specific order.
#[derive(Clone)]
struct MediaList {
    list: Vec<LibraryItem>,
    sort_by: MediaSortBy,
}

impl MediaList {
    fn compare_factory(sort_by: &MediaSortBy) -> fn(&LibraryItem, &LibraryItem) -> Ordering {
        match sort_by {
            MediaSortBy::Hash => |left, right| match (left.media(), right.media()) {
                (Some(left_media), Some(right_media)) => left_media.hash.cmp(&right_media.hash),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => left.path().cmp(right.path()),
            },
            MediaSortBy::Name => |a, b| a.path().file_name().cmp(&b.path().file_name()),
            MediaSortBy::Path => |a, b| a.path().cmp(b.path()),
        }
    }

    fn new(mut list: Vec<LibraryItem>, sort_by: MediaSortBy) -> Self {
        list.sort_by(Self::compare_factory(&sort_by));
        Self { list, sort_by }
    }

    fn change_sort_by(&mut self, new: MediaSortBy) {
        if self.sort_by == new {
            return;
        }
        self.sort_by = new;
        self.list.sort_by(MediaList::compare_factory(&new));
    }

    fn replace(&mut self, by: Vec<LibraryItem>) {
        self.list = by;
        self.list.sort_by(Self::compare_factory(&self.sort_by));
    }
}

#[derive(Clone)]
enum ThumbnailState {
    Loading(ThumbnailSize),
    Loaded(Arc<RenderImage>),
    Failed,
}

pub struct Library {
    media_list: MediaList,
    sort_popup: Entity<PopupButton<MediaSortBy>>,
    /// path -> thumb
    /// NOTE: Use Media it self as key for thumbnail,
    ///     If there are two same media in different directory, they should be showed as two media,
    ///     so we cannot use hash as key.
    ///     Here we cached GPU texture instead of CPU buffer "Thumbnail" to avoid expensive copy.
    thumbnails: HashMap<Arc<Media>, ThumbnailState>,
    father: WeakEntity<MainWindow>,
    client: Option<ThumbnailManagerClient>,
    list_scroll_handle: UniformListScrollHandle,
    thumbnail_size: ThumbnailSize,
    width: Pixels,
    /// Prefetched thumbs = ratio * number of visible thumbs.
    prefetch_ratio: f32,

    editor: Option<Entity<Editor>>,

    _listen_media_task: Task<()>,
}

impl Library {
    pub fn new(
        mut media_sub: MediaSubscription,
        thumb_client: ThumbnailManagerClient,
        father: WeakEntity<MainWindow>,
        settings: &ProjectSettingsContext,
        cx: &mut Context<Self>,
    ) -> Self {
        let _listen_media_task = cx.spawn(async move |this, cx| {
            // Begin scanning media
            let updated = this.update(cx, |library, _cx| {
                library.client = Some(thumb_client);
            });
            if updated.is_err() {
                // The library has dropped
                return;
            }
            while let Some(media::Event::Sync(list)) = media_sub.get().await {
                let need_close_selected = this
                    .update_in(cx, |library, window, cx| {
                        library.apply_sync(list, window, cx)
                    })
                    .unwrap_or(false);
                if need_close_selected {
                    let father = this.update(cx, |library, _cx| library.father.clone()).ok();
                    if let Some(father) = father {
                        let _ = father.update_in(cx, |main_window, window, cx| {
                            main_window.close_media(window, cx)
                        });
                    }
                }
            }
        });
        let this = cx.weak_entity();
        let sort_popup = cx.new(|cx| {
            let mut button = PopupButton::new("library-sort-by")
                .override_icon(AppIcon::ArrowDownUp)
                .tooltip("Sort by")
                .on_select_changed(move |sort_by, _window, app| {
                    log_if_err!(this.update(app, |this, cx| {
                        this.change_sort_by(sort_by);
                        cx.notify();
                    }));
                });
            button.set_selected(Some(MediaSortBy::Path), cx);
            button
        });
        let prefetch_ratio = settings
            .resolve(|settings| &settings.thumbnail_prefetch_ratio)
            .clamp(0.0, 4.0);
        Library {
            media_list: MediaList::new(Vec::new(), MediaSortBy::Path),
            sort_popup,
            thumbnails: HashMap::new(),
            father,
            client: None,
            list_scroll_handle: UniformListScrollHandle::new(),
            thumbnail_size: ThumbnailSize::Px256,
            width: px(200.),
            prefetch_ratio,
            editor: None,
            _listen_media_task,
        }
    }

    pub fn open(&mut self, editor: Entity<Editor>, cx: &mut Context<Self>) {
        self.editor = Some(editor);
        cx.notify();
    }

    pub(super) fn close(&mut self, cx: &mut Context<Self>) {
        self.editor = None;
        cx.notify();
    }

    fn apply_sync(
        &mut self,
        list: Vec<LibraryItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let old_selected = self
            .editor
            .as_ref()
            .map(|editor| editor.read(cx).get_selected_media());

        self.media_list.replace(list);

        // Drop GPU thumbnails for media that left the list
        let present: HashSet<Arc<Media>> = self
            .media_list
            .list
            .iter()
            .filter_map(|entry| entry.media().cloned())
            .collect();
        let stale: Vec<_> = self
            .thumbnails
            .keys()
            .filter(|media| !present.contains(*media))
            .cloned()
            .collect();
        for media in stale {
            if let Some(ThumbnailState::Loaded(image)) = self.thumbnails.remove(&media) {
                log_if_err!(
                    window
                        .drop_image(image)
                        .context("Failed to drop stale thumbnail texture in Library")
                );
            }
        }

        let mut need_close_selected = false;
        if let Some(selected) = old_selected {
            let found = self
                .media_list
                .list
                .iter()
                .find(|entry| entry.path() == selected.path.as_path());
            match found {
                // Still valid: only trigger reload media
                Some(LibraryItem::Media { media: updated, .. }) => {
                    if updated.as_ref() != selected.as_ref() {
                        let updated = updated.clone();
                        if let Some(editor) = &self.editor {
                            if editor.read(cx).get_selected_media().path == updated.path {
                                let editor = editor.clone();
                                editor.update(cx, |editor, cx| {
                                    if let Err(e) = editor.reload_media(updated, cx) {
                                        warn!("Failed to reload media: {e:#}");
                                    }
                                });
                            }
                        };
                    }
                }
                // Missing: close and alert user
                Some(LibraryItem::Missing { .. }) | None => {
                    let path = selected.path.display().to_string();
                    window.show_alert(cx, move || {
                        Alert::new().title("Media missing").description(format!(
                            "{path} is no longer in the project folder. \n\
                            Its edits are kept and will be restored if the file comes back."
                        ))
                    });
                    need_close_selected = true;
                }
            }
        }
        cx.notify();
        need_close_selected
    }

    fn fetch_thumbs(
        &mut self,
        new_visible: HashSet<Arc<Media>>,
        cx: &mut Context<Self>,
        window: &mut Window,
    ) {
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
        let client = self.client.clone().unwrap();
        let size = self.thumbnail_size;
        for media in added.into_iter() {
            self.thumbnails
                .insert(media.clone(), ThumbnailState::Loading(size));
            let client = client.clone();
            cx.spawn(async move |this, cx| {
                let thumb = client.request(media.clone(), size).await;
                log_if_err!(
                    this.update(cx, |this, cx| {
                        let Some(slot) = this.thumbnails.get_mut(&media) else {
                            return;
                        };
                        if !matches!(*slot, ThumbnailState::Loading(current) if current == size) {
                            // Avoid cover other state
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
                    .context("Failed to store fetched thumbnail into Library")
                );
            })
            .detach();
        }
        for media in removed.into_iter() {
            if let Some(old) = self.thumbnails.remove(&media) {
                match old {
                    ThumbnailState::Loaded(old) => {
                        log_if_err!(
                            window
                                .drop_image(old)
                                .context("Failed to drop old thumbnail texture in Library")
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    fn change_sort_by(&mut self, new: MediaSortBy) {
        self.media_list.change_sort_by(new);
    }

    fn _change_thumbnail_size(
        &mut self,
        new: ThumbnailSize,
        cx: &mut Context<Self>,
        window: &mut Window,
    ) {
        if self.thumbnail_size == new {
            return;
        }

        self.thumbnail_size = new;
        for (_, state) in self.thumbnails.drain() {
            // TODO: Avoid show loading item when fetching new thumbs
            if let ThumbnailState::Loaded(image) = state {
                log_if_err!(
                    window
                        .drop_image(image)
                        .context("Failed to drop old thumbnail texture in Library")
                );
            }
        }
        cx.notify();
    }

    fn select_media(&mut self, new: Arc<Media>, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            let old = editor.read(cx).get_selected_media();
            if old.path == new.path {
                return;
            }
        }
        let Some(father) = &self.father.upgrade() else {
            return;
        };
        father.update(cx, |this, cx| {
            this.open_media(new, cx);
        })
    }
}

impl Render for Library {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let medias_len = self.media_list.list.len();
        let selected_media = self
            .editor
            .as_ref()
            .map(|editor| editor.read(cx).get_selected_media());
        let this = cx.weak_entity();
        div()
            .v_flex()
            .size_full()
            .child(
                panel_header()
                    .child(Text::new("Library").title())
                    .child(self.sort_popup.clone()),
            )
            .child(
                ResizeSensitive::new()
                    .size_full()
                    .on_resize({
                        let this = this.clone();
                        move |bounds, _window, app| {
                            let width = bounds.size.width;
                            log_if_err!(
                                this.update(app, |library, cx| {
                                    if library.width != width {
                                        library.width = width;
                                        cx.notify();
                                    }
                                })
                                .context("Failed to update Library panel width")
                            );
                        }
                    })
                    .child(media_list(
                        medias_len,
                        selected_media,
                        this,
                        self.list_scroll_handle.clone(),
                        self.width,
                        self.prefetch_ratio,
                    )),
            )
    }
}

fn media_list(
    medias_len: usize,
    selected_media: Option<Arc<Media>>,
    this: WeakEntity<Library>,
    scroll_handle: UniformListScrollHandle,
    width: Pixels,
    prefetch_ratio: f32,
) -> AnyElement {
    const MEDIA_CARD_SIZE: Size<Pixels> = Size {
        width: px(176.),
        height: px(160.),
    };
    const MEDIA_GRID_GAP: Pixels = px(4.);

    ScrollArea::new(scroll_handle.clone())
        .id("library-scrollbar")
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
            CardGrid::new("library-grid")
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
                            .read_with(app, |library, _| {
                                let total = library.media_list.list.len();
                                let start = range.start.min(total);
                                let end = range.end.min(total);
                                let margin =
                                    ((end - start) as f32 * prefetch_ratio * 0.5).round() as usize;
                                (start.saturating_sub(margin)..(end + margin).min(total))
                                    .filter_map(|i| library.media_list.list.get(i))
                                    .filter_map(|entry| entry.media().cloned())
                                    .collect::<HashSet<_>>()
                            })
                            .unwrap();
                        let this = this.clone();
                        window.defer(app, move |window, app| {
                            log_if_err!(
                                this.update(app, |library, cx| {
                                    library.fetch_thumbs(prefetch, cx, window);
                                })
                                .context("Failed to fetch thumbnails for Library")
                            );
                        });
                    }
                })
                .render_item(move |index, _window, app| {
                    let Some((entry, thumb, is_selected)) = this
                        .read_with(app, |library, _| {
                            let entry = library.media_list.list.get(index)?.clone();
                            let thumb = entry
                                .media()
                                .and_then(|media| library.thumbnails.get(media).cloned());
                            // Use path rather than media to avoid select state change when media updated
                            let is_selected = selected_media
                                .as_ref()
                                .is_some_and(|selected| selected.path.as_path() == entry.path());
                            Some((entry, thumb, is_selected))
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
                    let theme = get_theme(app);
                    let mut card = MediaCard::new(
                        SharedString::from(format!("library-{}", path.display())),
                        MEDIA_CARD_SIZE,
                        THUMB_RATIO,
                    )
                    .subtitle(title.clone())
                    .tooltip(title)
                    .selected(is_selected);

                    match entry {
                        LibraryItem::Media {
                            media,
                            has_saved_edits,
                        } => {
                            if matches!(thumb, Some(ThumbnailState::Loading(_)) | None) {
                                card = card.overlay(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(theme.radii.large)
                                        .bg(theme.colors.background.card)
                                        .child(Loading::new().size(px(32.))),
                                );
                            }
                            card = card.thumbnail(match thumb {
                                Some(ThumbnailState::Loaded(image)) => Some(image),
                                _ => None,
                            });
                            if has_saved_edits {
                                card = card.overlay(
                                    div()
                                        .id("grading-edits-saved")
                                        .absolute()
                                        .top(px(3.))
                                        .left(px(3.))
                                        .p_1()
                                        .rounded(theme.radii.medium)
                                        .shadow_lg()
                                        .hover(|style| {
                                            style.bg(theme.colors.interactive.hover.alpha(0.5))
                                        })
                                        .child(
                                            img(TextureAsset::ColorWheelRing.texture())
                                                .size(px(12.)),
                                        )
                                        .tooltip_text("Grading edits saved"),
                                );
                            }
                            let this = this.clone();
                            card.on_click(move |_event, _window, app| {
                                let media = media.clone();
                                log_if_err!(
                                    this.update(app, |library, cx| {
                                        library.select_media(media, cx);
                                    })
                                    .context("Failed to select media in Library")
                                );
                            })
                            .into_any_element()
                        }
                        LibraryItem::Missing { path } => card
                            .overlay(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(theme.radii.large)
                                    .bg(theme.colors.background.card)
                                    .child(
                                        Icon::new(AppIcon::ImageExclamationPoint)
                                            .text_color(theme.colors.text.secondary)
                                            .size(px(32.)),
                                    ),
                            )
                            .on_click(move |_event, window, app| {
                                let description = format!(
                                    "{} is missing from the project folder. \n\
                                     Its edits are kept and will be restored if \
                                     the file comes back.",
                                    path.display()
                                );
                                window.show_alert(app, move || {
                                    Alert::new()
                                        .title("Media missing")
                                        .description(description.clone())
                                });
                            })
                            .into_any_element(),
                    }
                }),
        )
        .into_any_element()
}
