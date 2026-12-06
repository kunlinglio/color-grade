use gpui_kit::base::StyledExt;
use gpui_kit::*;
use strum::EnumIter;

use crate::project::NormalNodeAttr;
use crate::ui::components::{CurveEditor, HorizontalSelect, SelectOption, Text};

use super::super::{Inspector, Panel, single_line_item};

#[derive(Clone, Copy, PartialEq, Eq, EnumIter)]
enum CurveChannel {
    R,
    G,
    B,
    W,
}

impl CurveChannel {
    fn color(self) -> Rgba {
        match self {
            Self::R => rgb(0xe06c75),
            Self::G => rgb(0x98c379),
            Self::B => rgb(0x61afef),
            Self::W => rgb(0xe0e0e0),
        }
    }
}

impl SelectOption for CurveChannel {
    fn id(self) -> &'static str {
        match self {
            Self::R => "curve-channel-r",
            Self::G => "curve-channel-g",
            Self::B => "curve-channel-b",
            Self::W => "curve-channel-w",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        match self {
            Self::R => Text::new("R")
                .content()
                .text_color(self.color())
                .font_bold(),
            Self::G => Text::new("G")
                .content()
                .text_color(self.color())
                .font_bold(),
            Self::B => Text::new("B")
                .content()
                .text_color(self.color())
                .font_bold(),
            Self::W => Text::new("W").content().font_bold(),
        }
    }
}

pub(super) struct CurvesTab {
    channel: CurveChannel,
    r: Entity<CurveEditor>,
    g: Entity<CurveEditor>,
    b: Entity<CurveEditor>,
    w: Entity<CurveEditor>,
}

impl CurvesTab {
    pub(super) fn new(
        _attr: NormalNodeAttr,
        _window: &mut Window,
        cx: &mut Context<Inspector>,
    ) -> Self {
        Self {
            channel: CurveChannel::W,
            r: cx.new(|cx| CurveEditor::new(CurveChannel::R.color(), cx)),
            g: cx.new(|cx| CurveEditor::new(CurveChannel::G.color(), cx)),
            b: cx.new(|cx| CurveEditor::new(CurveChannel::B.color(), cx)),
            w: cx.new(|cx| CurveEditor::new(CurveChannel::W.color(), cx)),
        }
    }

    pub(super) fn sync(
        &mut self,
        _attr: NormalNodeAttr,
        _cx: &mut Context<Inspector>,
        _window: &mut Window,
    ) {
    }

    pub(super) fn render(
        &self,
        father: WeakEntity<Inspector>,
    ) -> impl IntoIterator<Item = AnyElement> {
        let active = match self.channel {
            CurveChannel::R => &self.r,
            CurveChannel::G => &self.g,
            CurveChannel::B => &self.b,
            CurveChannel::W => &self.w,
        };

        let header = single_line_item(
            "Curve",
            HorizontalSelect::<CurveChannel>::new()
                .select(self.channel)
                .on_select(move |channel, _window, app| {
                    log_if_err!(father.update(app, |this, cx| {
                        let Panel::Normal(panel) = &mut this.panel else {
                            return;
                        };
                        panel.curves.channel = channel;
                        cx.notify();
                    }));
                }),
        );

        let graph = div().w_full().aspect_square().child(active.clone());

        [div()
            .v_flex()
            .p_2()
            .max_w(px(400.0))
            .mx_auto()
            .gap_1()
            .child(header)
            .child(graph)
            .into_any_element()]
    }
}
