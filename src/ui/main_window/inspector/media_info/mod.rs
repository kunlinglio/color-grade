mod info_tab;
mod transform_tab;

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::*;
use strum::EnumIter;

use crate::media::Media;
use crate::render::MediaTransform;
use crate::ui::components::{HorizontalSelect, Icon, SelectOption};

use super::{Inspector, Panel};

use info_tab::InfoTab;
use transform_tab::TransformTab;

#[derive(Clone, Copy, PartialEq, Eq, EnumIter)]
enum TabTag {
    Info,
    Transform,
}

impl SelectOption for TabTag {
    fn id(self) -> &'static str {
        match self {
            Self::Info => "media-info",
            Self::Transform => "media-transform",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        match self {
            Self::Info => Icon::new(IconName::Info),
            Self::Transform => Icon::new(IconName::Layers2),
        }
    }
}

pub(super) struct MediaPanel {
    active: TabTag,
    info: InfoTab,
    transform: TransformTab,
}

impl MediaPanel {
    pub(super) fn new(
        media: Arc<Media>,
        transform: MediaTransform,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) -> Self {
        Self {
            active: TabTag::Info,
            info: InfoTab::new(media.clone()),
            transform: TransformTab::new(media, transform, cx, window),
        }
    }

    pub(super) fn sync(
        &mut self,
        media: Arc<Media>,
        transform: MediaTransform,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) {
        self.info.sync(media.clone());
        self.transform.sync(media, transform, cx, window);
    }

    pub(super) fn render(
        &self,
        father: WeakEntity<Inspector>,
        transform: MediaTransform,
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        let current = self.active;
        let tab_bar = div()
            .p_1()
            .pt_1p5()
            .w_full()
            .flex()
            .justify_center()
            .child(
                HorizontalSelect::<TabTag>::new()
                    .select(current)
                    .dot_if(move |tag| tag == TabTag::Transform && !transform.is_identity())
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
        };
        (Some(tab_bar), content)
    }
}
