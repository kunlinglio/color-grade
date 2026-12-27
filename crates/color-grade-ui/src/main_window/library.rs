use std::cmp::Ordering;
use std::sync::Arc;

use anyhow::Context as _;
use color_grade_core::settings::ProjectSettingsContext;
use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt as _;
use strum::EnumIter;

use crate::assets::{AppIcon, TextureAsset};
use crate::components::{
    Alert, DialogWindowExt as _, Icon, MediaCard, PopupButton, SelectOption, Text, TooltipExt as _,
};
use crate::get_theme;
use crate::main_window::Editor;
use color_grade_core::media::{self, LibraryItem, Media, MediaSubscription};
use color_grade_core::thumbnail::ThumbnailManagerClient;

use super::media_pool::{MediaPool, MediaPoolConfig};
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

impl MediaSortBy {
    fn compare_media(&self) -> fn(&LibraryItem, &LibraryItem) -> Ordering {
        match self {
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
}

pub struct Library {
    pool: Entity<MediaPool>,
    sort_popup: Entity<PopupButton<MediaSortBy>>,
    sort_by: MediaSortBy,
    father: WeakEntity<MainWindow>,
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

        let prefetch_ratio = settings
            .resolve(|settings| &settings.thumbnail_prefetch_ratio)
            .clamp(0.0, 4.0);
        let config = MediaPoolConfig {
            card_size: Size {
                width: px(176.),
                height: px(160.),
            },
            min_horizontal_gap: px(4.),
            vertical_gap: px(4.),
            thumb_ratio: THUMB_RATIO,
            prefetch_ratio,
        };
        let pool = cx.new(|_cx| MediaPool::new("library-media-pool", config, thumb_client));
        let sort_by = MediaSortBy::Path;
        Self::apply_sort(&pool, sort_by, cx);
        let weak_this = cx.weak_entity();
        pool.update(cx, |pool, cx| {
            let render_this = weak_this.clone();
            pool.set_render_card(
                move |card, entry, _selected, app| {
                    render_library_card(card, entry, render_this.clone(), app)
                },
                cx,
            );
        });

        let this = cx.weak_entity();
        let sort_popup = cx.new(|cx| {
            let mut button = PopupButton::new("library-sort-by")
                .override_icon(AppIcon::ArrowDownUp)
                .tooltip("Sort by")
                .on_select_changed(move |sort_by, _window, app| {
                    log_if_err!(this.update(app, |this, cx| {
                        this.change_sort_by(sort_by, cx);
                    }));
                });
            button.set_selected(Some(MediaSortBy::Path), cx);
            button
        });
        Library {
            pool,
            sort_popup,
            sort_by,
            father,
            editor: None,
            _listen_media_task,
        }
    }

    fn apply_sort(pool: &Entity<MediaPool>, sort_by: MediaSortBy, cx: &mut App) {
        let compare = sort_by.compare_media();
        pool.update(cx, |pool, cx| {
            pool.set_comparator(move |a, b| compare(a, b), cx);
        });
    }

    fn change_sort_by(&mut self, sort_by: MediaSortBy, cx: &mut Context<Self>) {
        if self.sort_by == sort_by {
            return;
        }
        self.sort_by = sort_by;
        Self::apply_sort(&self.pool, sort_by, cx);
    }

    pub fn open(&mut self, editor: Entity<Editor>, cx: &mut Context<Self>) {
        let selected_path = editor
            .read(cx)
            .get_selected_media()
            .path
            .as_path()
            .to_path_buf();
        self.pool.update(cx, |pool, cx| {
            pool.set_selected(Some(&selected_path), cx);
        });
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
        let dirty = list.iter().any(|entry| entry.edits().dirty);
        let found_selected = old_selected.as_ref().and_then(|selected| {
            list.iter()
                .find(|entry| entry.path() == selected.path.as_path())
                .cloned()
        });

        self.pool
            .update(cx, |pool, cx| pool.set_items(list, window, cx));

        let mut need_close_selected = false;
        if let Some(selected) = old_selected {
            match found_selected {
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
                    window.show_dialog(cx, move || {
                        Alert::new().title("Media missing").description(format!(
                            "{path} is no longer in the project folder. \n\
                            Its edits are kept and will be restored if the file comes back."
                        ))
                    });
                    need_close_selected = true;
                }
            }
        }
        if let Some(father) = self.father.upgrade() {
            father.update(cx, |main_window, cx| main_window.set_dirty(dirty, cx));
        }
        cx.notify();
        need_close_selected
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
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .size_full()
            .child(
                panel_header()
                    .child(Text::new("Library").title())
                    .child(self.sort_popup.clone()),
            )
            .child(self.pool.clone())
    }
}

fn render_library_card(
    card: MediaCard,
    entry: &LibraryItem,
    this: WeakEntity<Library>,
    app: &mut App,
) -> MediaCard {
    let theme = get_theme(app);
    match entry {
        LibraryItem::Media { media, edits } => {
            let media = media.clone();
            card.when(edits.saved, |card| {
                card.overlay(
                    div()
                        .id("grading-edits-saved")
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
            .on_click(move |_event, _window, app| {
                let media = media.clone();
                log_if_err!(
                    this.update(app, |library, cx| {
                        library.select_media(media, cx);
                    })
                    .context("Failed to select media in Library")
                );
            })
        }
        LibraryItem::Missing { path, .. } => {
            let path = path.clone();
            card.thumbnail_placeholder(
                Icon::new(AppIcon::ImageExclamationPoint)
                    .text_color(theme.colors.text.secondary)
                    .size(px(32.)),
            )
            .on_click(move |_event, window, app| {
                let description = format!(
                    "{} is missing from the project folder. \n\
                     Its edits are kept and will be restored if \
                     the file comes back.",
                    path.display()
                );
                window.show_dialog(app, move || {
                    Alert::new()
                        .title("Media missing")
                        .description(description.clone())
                });
            })
        }
    }
}
