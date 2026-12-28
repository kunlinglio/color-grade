use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt;
use uuid::Uuid;

use crate::theme::get_theme;

use super::{Button, Dialog, ScrollArea, Text};

pub struct Alert {
    id: Uuid,
    title: SharedString,
    description: Option<SharedString>,
    ok_text: SharedString,
    cancel_text: Option<SharedString>,
    on_ok: Option<Rc<dyn Fn(&mut Window, &mut App) -> bool>>,
    scroll_handle: ScrollHandle,
}

impl Alert {
    pub fn new() -> Self {
        Self {
            id: Uuid::new_v4(),
            title: SharedString::default(),
            description: None,
            ok_text: "OK".into(),
            cancel_text: None,
            on_ok: None,
            scroll_handle: ScrollHandle::default(),
        }
    }
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn show_cancel(mut self, text: impl Into<SharedString>) -> Self {
        self.cancel_text = Some(text.into());
        self
    }

    pub fn ok_text(mut self, text: impl Into<SharedString>) -> Self {
        self.ok_text = text.into();
        self
    }

    pub fn on_ok(mut self, handler: impl Fn(&mut Window, &mut App) -> bool + 'static) -> Self {
        self.on_ok = Some(Rc::new(handler));
        self
    }
}

impl Dialog for Alert {
    fn id(&self) -> ElementId {
        self.id.into()
    }
    fn render(&self, app: &mut App, close: Rc<dyn Fn(&mut Window, &mut App)>) -> Div {
        let theme = get_theme(app);
        let on_ok = self.on_ok.clone();
        let confirm = move |window: &mut Window, cx: &mut App| {
            on_ok.as_ref().map_or(true, |on_ok| on_ok(window, cx))
        };
        div()
            .v_flex()
            .gap_2()
            .p_4()
            .pt_3p5()
            .bg(theme.colors.background.surface)
            .child(Text::new(self.title.clone()).title())
            .when_some(self.description.clone(), |this, description| {
                this.child(
                    ScrollArea::new(self.scroll_handle.clone())
                        .id("alert-scrollbar")
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .id("alert-description")
                                .size_full()
                                .track_scroll(&self.scroll_handle)
                                .overflow_y_scroll()
                                .child(Text::new(description).content()),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_4()
                    .when_some(self.description.clone(), |this, description| {
                        this.child(
                            Button::new("alert-copy")
                                .normal()
                                .min_w(px(60.))
                                .child("Copy")
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        description.to_string(),
                                    ))
                                }),
                        )
                        .child(div().flex_1())
                    })
                    .when_some(self.cancel_text.clone(), |this, text| {
                        let close = close.clone();
                        this.child(
                            Button::new("alert-cancel")
                                .normal()
                                .min_w(px(60.))
                                .bg(theme.colors.background.elevated)
                                .child(text.clone())
                                .on_click(move |_, window, cx| close(window, cx)),
                        )
                    })
                    .child(
                        Button::new("alert-ok")
                            .min_w(px(60.))
                            .primary()
                            .child(self.ok_text.clone())
                            .on_click({
                                let confirm = confirm.clone();
                                let close = close.clone();
                                move |_, window, cx| {
                                    if confirm(window, cx) {
                                        close(window, cx);
                                    }
                                }
                            }),
                    ),
            )
    }
}
