use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::Context as _;
use color_grade_core::settings::ProjectSettingsContext;
use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt as _;
use strum::EnumIter;

use crate::assets::AppIcon;
use crate::components::{
    Alert, DialogWindowExt as _, Icon, Loading, PopupButton, ResizeSensitive, ScrollArea,
    SelectOption, Text,
};
use crate::main_window::Editor;
use crate::{Theme, get_theme};
use color_grade_core::media::{self, LibraryItem, Media, MediaSubscription};
use color_grade_core::thumbnail::{ThumbnailManagerClient, ThumbnailSize};

use super::{MainWindow, panel_header};

/// Height / width
/// Use to evaluate height for each thumbnail.
///
const PICTURE_RATIO: f32 = 3.0 / 4.0;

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
            MediaSortBy::Hash => |a, b| match (a, b) {
                (LibraryItem::Media(a), LibraryItem::Media(b)) => a.hash.cmp(&b.hash),
                (LibraryItem::Media(_), LibraryItem::Missing { .. }) => Ordering::Less,
                (LibraryItem::Missing { .. }, LibraryItem::Media(_)) => Ordering::Greater,
                (LibraryItem::Missing { .. }, LibraryItem::Missing { .. }) => {
                    a.path().cmp(b.path())
                }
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
                Some(LibraryItem::Media(updated)) => {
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

    fn change_thumbnail_size(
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
        let theme = get_theme(cx);
        let medias_len = self.media_list.list.len();
        let selected_media = self
            .editor
            .as_ref()
            .map(|editor| editor.read(cx).get_selected_media());
        let this = cx.weak_entity();
        let this_for_resize = this.clone();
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
                    .on_resize(move |bounds, window, app| {
                        let width = f32::from(bounds.size.width);
                        let (width_changed, needs_update) = this_for_resize
                            .read_with(app, |library, _cx| {
                                (
                                    library.width != px(width),
                                    library.thumbnail_size != ThumbnailSize::from_width(width),
                                )
                            })
                            .unwrap_or((false, false));
                        if width_changed {
                            log_if_err!(
                                this_for_resize
                                    .update(app, |library, cx| {
                                        library.width = px(width);
                                        cx.notify();
                                    })
                                    .context("Failed to update Library panel width")
                            );
                        }
                        if !needs_update {
                            return;
                        }
                        let size = ThumbnailSize::from_width(width);
                        let this = this_for_resize.clone();
                        window.defer(app, move |window, app| {
                            log_if_err!(
                                this.update(app, |library, cx| {
                                    library.change_thumbnail_size(size, cx, window);
                                })
                                .context("Failed to apply the new thumbnail size to Library")
                            );
                        });
                    })
                    .child(media_list(
                        theme,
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
    theme: Theme,
    medias_len: usize,
    selected_media: Option<Arc<Media>>,
    this: WeakEntity<Library>,
    scroll_handle: UniformListScrollHandle,
    width: Pixels,
    prefetch_ratio: f32,
) -> AnyElement {
    let list = uniform_list("library_list", medias_len, move |range, window, app| {
        let rows = this
            .read_with(app, |library, _| {
                range
                    .clone()
                    .map(|i| {
                        let entry = library.media_list.list[i].clone();
                        let thumb = entry
                            .media()
                            .and_then(|media| library.thumbnails.get(media).cloned());
                        (entry, thumb)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        let this_for_visible = this.clone();
        if range.len() != 1 || medias_len == 1 {
            let prefetch = this
                .read_with(app, |library, _| {
                    let total = library.media_list.list.len();
                    let start = range.start.min(total);
                    let end = range.end.min(total);
                    let margin = ((end - start) as f32 * prefetch_ratio * 0.5).round() as usize;
                    (start.saturating_sub(margin)..(end + margin).min(total))
                        .filter_map(|i| library.media_list.list.get(i))
                        .filter_map(|entry| entry.media().cloned())
                        .collect::<HashSet<_>>()
                })
                .unwrap();
            // The uniform list often call this callback twice:
            // First for measure element height, second for draw visible element.
            // So we should drop first call, whose range length is always 1.
            window.defer(app, move |window, app| {
                log_if_err!(
                    this_for_visible
                        .update(app, |library, cx| {
                            library.fetch_thumbs(prefetch, cx, window);
                        })
                        .context("Failed to fetch thumbnails for Library")
                );
            });
        }

        rows.into_iter()
            .map(|(entry, thumb)| {
                // Use path rather than media to avoid select state change when media updated
                let is_selected = selected_media
                    .as_ref()
                    .is_some_and(|selected| selected.path.as_path() == entry.path());

                let this = this.clone();

                match entry {
                    LibraryItem::Media(media) => {
                        let path = media.path.clone();
                        media_item(theme, width, is_selected, render_thumb(theme, thumb))
                            .id(format!("media-{}", path.display()))
                            .on_click(move |_event, _window, app| {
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
                    LibraryItem::Missing { path } => {
                        media_item(theme, width, false, render_missing(theme, ))
                            .id(format!("missing-{}", path.display()))
                            .on_click(move |_event, window, app| {
                                let description = format!(
                                    "{} is missing from the project folder. \n\
                                     Its edits are kept and will be restored if the file comes back.",
                                    path.display()
                                );
                                window.show_alert(app, move || {
                                    Alert::new()
                                        .title("Media missing")
                                        .description(description.clone())
                                });
                            })
                            .into_any_element()
                    }
                }
            })
            .collect()
    })
    .track_scroll(&scroll_handle)
    .px_3()
    .size_full();

    ScrollArea::new(scroll_handle)
        .id("library-scrollbar")
        .size_full()
        .keep_view_center(move |width, window, cx| {
            px(f32::from(measure_media_item_height(theme, width, window, cx)) * medias_len as f32)
        })
        .child(list)
        .into_any_element()
}

fn media_item(theme: Theme, width: Pixels, selected: bool, child: impl IntoElement) -> Div {
    let card_width = (width - px(24.0)).max(px(1.0));
    div().w_full().p_1().flex().justify_center().child(
        div()
            .h(card_width * PICTURE_RATIO)
            .p_1()
            .w_full()
            .flex()
            .justify_center()
            .rounded(theme.radii.large)
            .when(selected, |div| div.bg(theme.colors.accent))
            .child(child),
    )
}

/// Measures an item the same way the uniform list does, for the given width.
fn measure_media_item_height(
    theme: Theme,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Pixels {
    // The card height is explicit, so the child does not affect the measurement.
    let mut probe = media_item(theme, width, false, div()).into_any_element();
    probe
        .layout_as_root(
            size(AvailableSpace::MaxContent, AvailableSpace::MinContent),
            window,
            cx,
        )
        .height
}

fn render_missing(theme: Theme) -> AnyElement {
    div()
        .size_full()
        .rounded(theme.radii.small)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_1()
        .child(
            Icon::new(AppIcon::ImageExclamationPoint)
                .text_color(theme.colors.text.secondary)
                .size(px(32.)),
        )
        .into_any_element()
}

fn render_thumb(theme: Theme, thumb: Option<ThumbnailState>) -> AnyElement {
    let bg = div()
        .size_full()
        .rounded(theme.radii.small)
        .flex()
        .items_center()
        .justify_center();
    match thumb {
        Some(ThumbnailState::Loaded(image)) => img(image)
            .h_full()
            .rounded(theme.radii.small)
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
        Some(ThumbnailState::Failed) => bg
            .child(
                Icon::new(AppIcon::ImageOff)
                    .text_color(theme.colors.text.secondary)
                    .size(px(32.)),
            )
            .into_any_element(),
        Some(ThumbnailState::Loading(_)) | None => {
            bg.child(Loading::new().size(px(32.))).into_any_element()
        }
    }
}
