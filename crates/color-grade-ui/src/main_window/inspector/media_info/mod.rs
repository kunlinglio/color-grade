mod info_tab;
mod raw_tab;
mod transform_tab;

use std::sync::Arc;

use gpui::*;
use strum::EnumIter;

use crate::assets::AppIcon;
use crate::components::{HorizontalSelect, Icon, SelectOption};
use crate::theme::get_theme;
use color_grade_core::media::{Media, RawDecodeOptions};
use color_grade_core::render::MediaTransform;

use super::{Inspector, Panel};

use info_tab::InfoTab;
use raw_tab::RawTab;
use transform_tab::TransformTab;

#[derive(Clone, Copy, PartialEq, Eq, EnumIter)]
enum TabTag {
    Info,
    Transform,
    Raw,
}

impl SelectOption for TabTag {
    fn id(self) -> &'static str {
        match self {
            Self::Info => "media-info",
            Self::Transform => "media-transform",
            Self::Raw => "media-raw",
        }
    }

    fn display(self, app: &App) -> impl IntoElement {
        let size = get_theme(app).typography.subtitle;
        match self {
            Self::Info => Icon::new(AppIcon::Info).size(size),
            Self::Transform => Icon::new(AppIcon::Layers2).size(size),
            Self::Raw => Icon::new(AppIcon::Opacity).size(size),
        }
    }

    fn tooltip(self) -> Option<&'static str> {
        Some(match self {
            Self::Info => "Media info",
            Self::Transform => "Transform",
            Self::Raw => "RAW",
        })
    }
}

pub(super) struct MediaPanel {
    active: TabTag,

    info: InfoTab,
    transform: TransformTab,
    raw: Option<RawTab>,
}

impl MediaPanel {
    pub(super) fn new(
        media: Arc<Media>,
        transform: MediaTransform,
        decode_options: Option<RawDecodeOptions>,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) -> Self {
        let raw = if media.is_raw() {
            Some(RawTab::new(decode_options.unwrap_or_default(), cx))
        } else {
            None
        };
        Self {
            active: TabTag::Info,
            info: InfoTab::new(media.clone()),
            transform: TransformTab::new(media, transform, cx, window),
            raw,
        }
    }

    pub(super) fn sync(
        &mut self,
        media: Arc<Media>,
        transform: MediaTransform,
        decode_options: Option<RawDecodeOptions>,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) {
        self.info.sync(media.clone());
        self.transform.sync(media.clone(), transform, cx, window);
        if media.is_raw() {
            let raw_options = decode_options.unwrap_or_default();
            if self.raw.is_none() {
                self.raw = Some(RawTab::new(raw_options, cx));
            } else if let Some(raw) = &mut self.raw {
                raw.sync(raw_options, cx);
            }
        } else {
            self.raw = None;
            if self.active == TabTag::Raw {
                self.active = TabTag::Info;
            }
        }
    }

    pub(super) fn render(
        &self,
        father: WeakEntity<Inspector>,
        transform: MediaTransform,
        decode_options: Option<RawDecodeOptions>,
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        let current = self.active;
        let is_raw = self.raw.is_some();
        let has_raw_changes =
            decode_options.is_some_and(|options| options != RawDecodeOptions::default());
        let tab_bar = div()
            .p_1()
            .pt_1p5()
            .w_full()
            .flex()
            .justify_center()
            .child(
                HorizontalSelect::<TabTag>::new()
                    .select(current)
                    .visible_if(move |tag| tag != TabTag::Raw || is_raw)
                    .dot_if(move |tag| {
                        (tag == TabTag::Transform && !transform.is_identity())
                            || (tag == TabTag::Raw && has_raw_changes)
                    })
                    .on_select({
                        let father = father.clone();
                        move |tag, _window, app| {
                            log_if_err!(father.update(app, |this, cx| {
                                let Some(Panel::MediaInfo(panel)) = this.panel_mut() else {
                                    return;
                                };
                                panel.active = tag;
                                cx.notify();
                            }));
                        }
                    }),
            )
            .into_any_element();
        let content: Vec<AnyElement> = match current {
            TabTag::Info => self.info.render().into_iter().collect(),
            TabTag::Transform => self.transform.render().into_iter().collect(),
            TabTag::Raw => self
                .raw
                .as_ref()
                .map(|raw| raw.render().into_iter().collect())
                .unwrap_or_default(),
        };
        (Some(tab_bar), content)
    }
}
