use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use gpui_kit::base::StyledExt as _;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use strum::EnumIter;

use color_grade_core::media::Media;
use color_grade_core::media::{self, MediaSubscription};
use color_grade_core::path::{AbsolutePath, ProjectRelPath};
use color_grade_core::project::ProjectRuntimeHandler;
use color_grade_core::thumbnail::{ThumbnailManagerClient, ThumbnailSize};
use crate::assets::AppIcon;
use crate::components::{
    Alert, DialogWindowExt as _, Icon, Loading, PopupButton, ResizeSensitive, ScrollArea,
    SelectOption, Text,
};
use crate::main_window::Editor;
use crate::{Theme, get_theme};

use super::{MainWindow, panel_header};

/// The constant to control how many thumbnails will be loaded.
/// prefetched thumbs = PREFETCH_RATIO * number of Visible thumbs
const PREFETCH_RATIO: f32 = 1.0;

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

#[derive(Clone)]
enum LibraryEntry {
    Media(Arc<Media>),
    Missing { path: PathBuf },
}

impl LibraryEntry {
    fn path(&self) -> &Path {
        match self {
            LibraryEntry::Media(media) => &media.path,
            LibraryEntry::Missing { path } => path,
        }
    }

    fn media(&self) -> Option<&Arc<Media>> {
        match self {
            LibraryEntry::Media(media) => Some(media),
            LibraryEntry::Missing { .. } => None,
        }
    }
}

/// A sorted list for storing media in a specific order.
#[derive(Clone)]
struct MediaList {
    list: Vec<LibraryEntry>,
    sort_by: MediaSortBy,
}

impl MediaList {
    fn compare_factory(sort_by: &MediaSortBy) -> fn(&LibraryEntry, &LibraryEntry) -> Ordering {
        match sort_by {
            MediaSortBy::Hash => |a, b| match (a, b) {
                (LibraryEntry::Media(a), LibraryEntry::Media(b)) => a.hash.cmp(&b.hash),
                (LibraryEntry::Media(_), LibraryEntry::Missing { .. }) => Ordering::Less,
                (LibraryEntry::Missing { .. }, LibraryEntry::Media(_)) => Ordering::Greater,
                (LibraryEntry::Missing { .. }, LibraryEntry::Missing { .. }) => {
                    a.path().cmp(b.path())
                }
            },
            MediaSortBy::Name => |a, b| a.path().file_name().cmp(&b.path().file_name()),
            MediaSortBy::Path => |a, b| a.path().cmp(b.path()),
        }
    }

    fn new(mut list: Vec<LibraryEntry>, sort_by: MediaSortBy) -> Self {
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

    fn replace(&mut self, by: Vec<Arc<Media>>) {
        self.list = by.into_iter().map(LibraryEntry::Media).collect();
        self.list.sort_by(Self::compare_factory(&self.sort_by));
    }

    fn upsert(&mut self, entry: LibraryEntry) -> Option<LibraryEntry> {
        if let Some(index) = self.list.iter().position(|e| e.path() == entry.path()) {
            let old = std::mem::replace(&mut self.list[index], entry);
            self.list.sort_by(Self::compare_factory(&self.sort_by));
            Some(old)
        } else {
            let compare = Self::compare_factory(&self.sort_by);
            let index = self
                .list
                .binary_search_by(|e| compare(e, &entry))
                .unwrap_or_else(|i| i);
            self.list.insert(index, entry);
            None
        }
    }

    fn remove(&mut self, path: &Path) -> Option<LibraryEntry> {
        let index = self.list.iter().position(|e| e.path() == path)?;
        Some(self.list.remove(index))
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

    editor: Option<Entity<Editor>>,

    _listen_media_task: Task<()>,
}

impl Library {
    pub fn new(
        mut media_sub: MediaSubscription,
        thumb_client: ThumbnailManagerClient,
        father: WeakEntity<MainWindow>,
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
            while let Some(e) = media_sub.get().await {
                match e {
                    media::Event::Sync(list) => {
                        log_if_err!(
                            this.update(cx, |library, cx| {
                                library.media_list.replace(list);
                                cx.notify();
                            })
                            .context("Failed to update synced media list into Library")
                        );
                    }
                    media::Event::Add(media) => {
                        log_if_err!(
                            this.update_in(cx, |this, window, cx| {
                                let old =
                                    this.media_list.upsert(LibraryEntry::Media(media.clone()));
                                if let Some(LibraryEntry::Media(old)) = old {
                                    if let Some(ThumbnailState::Loaded(thumb)) =
                                        this.thumbnails.remove(&old)
                                    {
                                        log_if_err!(
                                            window
                                                .drop_image(thumb)
                                                .context("Failed to drop old thumbnail")
                                        );
                                    };
                                }
                                this.reload_if_selected(media, cx);
                                cx.notify();
                            })
                            .context("Failed to add newly scanned media into Library")
                        );
                    }
                    media::Event::Remove(media) => {
                        let Ok(was_selected) = this.read_with(cx, |this, cx| {
                            this.editor.as_ref().is_some_and(|editor| {
                                editor.read(cx).get_selected_media().path == media.path
                            })
                        }) else {
                            warn!("Failed to read library");
                            continue;
                        };
                        log_if_err!(
                            this.update_in(cx, |library, window, cx| {
                                if let Some(LibraryEntry::Media(old)) =
                                    library.media_list.remove(&media.path)
                                {
                                    if let Some(ThumbnailState::Loaded(thumb)) =
                                        library.thumbnails.remove(&old)
                                    {
                                        log_if_err!(
                                            window
                                                .drop_image(thumb)
                                                .context("Failed to drop old thumbnail")
                                        );
                                    }
                                }
                                cx.notify();
                            })
                            .context("failed to remove media from Library")
                        );

                        if was_selected {
                            log_if_err!(
                                this.update_in(cx, |_this, window, cx| {
                                    let path = media.path.display().to_string();
                                    window.show_alert(cx, move || {
                                        Alert::new().title("Media missing").description(format!(
                                            "{path} is no longer in the project folder. \n\
                                            Its edits are kept and will be restored if the file comes back."
                                        ))
                                    });
                                })
                                .context("failed to show missing media dialog")
                            );
                            let father = this.update(cx, |library, _cx| library.father.clone()).ok();
                            if let Some(father) = father {
                                let _ = father.update_in(cx, |main_window, _window, cx| {
                                    main_window.close_media(cx)
                                });
                            }
                        } else if let Some(library) = this.upgrade() {
                            Self::sync_missing_data(&library, cx).await;
                        }
                    }
                    media::Event::Changed(media) => {
                        log_if_err!(
                            this.update_in(cx, |this, window, cx| {
                                let old =
                                    this.media_list.upsert(LibraryEntry::Media(media.clone()));
                                if let Some(LibraryEntry::Media(old)) = old {
                                    if let Some(ThumbnailState::Loaded(thumb)) =
                                        this.thumbnails.remove(&old)
                                    {
                                        log_if_err!(
                                            window
                                                .drop_image(thumb)
                                                .context("Failed to drop old thumbnail")
                                        );
                                    };
                                }
                                this.reload_if_selected(media, cx);
                                cx.notify();
                            })
                            .context("Failed to update changed media in Library")
                        );
                    }
                    media::Event::ScanFinished => {
                        if let Some(library) = this.upgrade() {
                            Self::sync_missing_data(&library, cx).await;
                        }
                    }
                };
            }
        });
        let this = cx.weak_entity();
        let sort_popup = cx.new(|cx| {
            let mut button = PopupButton::new("library-sort-by")
                .override_icon(AppIcon::ArrowDownUp)
                .on_select_changed(move |sort_by, _window, app| {
                    log_if_err!(this.update(app, |this, cx| {
                        this.change_sort_by(sort_by);
                        cx.notify();
                    }));
                });
            button.set_selected(Some(MediaSortBy::Path), cx);
            button
        });
        Library {
            media_list: MediaList::new(Vec::new(), MediaSortBy::Path),
            sort_popup,
            thumbnails: HashMap::new(),
            father,
            client: None,
            list_scroll_handle: UniformListScrollHandle::new(),
            thumbnail_size: ThumbnailSize::Px256,
            editor: None,
            width: px(200.),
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

    fn get_father_runtime(&self, cx: &App) -> Option<ProjectRuntimeHandler> {
        self.father
            .upgrade()
            .map(|main_window| main_window.read(cx).runtime.clone())
    }

    pub(super) async fn sync_missing_data(this: &Entity<Library>, cx: &mut AsyncApp) {
        let runtime = this.update(cx, |library, cx| library.get_father_runtime(cx));
        if let Some(runtime) = runtime {
            let edited = runtime.list_edited_media().await;
            let _ = this.update(cx, |library, cx| {
                library.apply_edited_media(edited, cx);
            });
        }
    }

    fn apply_edited_media(&mut self, edited: Vec<ProjectRelPath>, cx: &mut Context<Self>) {
        let Some(root) = self
            .father
            .upgrade()
            .map(|main_window| main_window.read(cx).path.clone())
        else {
            return;
        };
        let edited: HashSet<PathBuf> = edited
            .into_iter()
            .map(|rel_path| root.resolve(&rel_path))
            .collect();
        let media_paths: HashSet<AbsolutePath> = self
            .media_list
            .list
            .iter()
            .filter_map(|entry| entry.media().map(|media| media.path.clone()))
            .collect();
        self.media_list.list.retain(|entry| match entry {
            LibraryEntry::Media(_) => true,
            LibraryEntry::Missing { path } => {
                edited.contains(path) && !media_paths.contains(path.as_path())
            }
        });
        let present: HashSet<PathBuf> = self
            .media_list
            .list
            .iter()
            .map(|entry| entry.path().to_path_buf())
            .collect();
        for path in edited {
            if !present.contains(&path) {
                self.media_list.upsert(LibraryEntry::Missing { path });
            }
        }
        cx.notify();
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

    fn reload_if_selected(&self, media: Arc<Media>, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        if editor.read(cx).get_selected_media().path != media.path {
            return;
        }
        let editor = editor.clone();
        editor.update(cx, |editor, cx| {
            if let Err(e) = editor.reload_media(media, cx) {
                warn!("Failed to reload media: {e:#}");
            }
        });
    }
}

impl Render for Library {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let medias_len = self.media_list.list.len();
        let selected_media = self
            .editor
            .as_ref()
            .and_then(|editor| Some(editor.read(cx).get_selected_media()));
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
                    let margin = ((end - start) as f32 * PREFETCH_RATIO * 0.5).round() as usize;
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
                    LibraryEntry::Media(media) => {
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
                    LibraryEntry::Missing { path } => {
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
        .keep_view_center(medias_len, move |width, window, cx| {
            measure_media_item_height(theme, width, window, cx)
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
