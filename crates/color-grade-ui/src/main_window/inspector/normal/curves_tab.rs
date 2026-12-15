use std::sync::Arc;

use anyhow::Context as _;
use gpui_kit::base::StyledExt;
use gpui_kit::*;
use strum::EnumIter;

use color_grade_core::math::spline;
use color_grade_core::project::{NodeKind, NormalNodeAttr, NormalNodeAttrDiff, WorkflowDiff};
use crate::components::{CurveEditor, HorizontalSelect, SelectOption, Text};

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

fn curve_on_change(
    father: WeakEntity<Inspector>,
    channel: usize,
) -> impl Fn(Vec<spline::CurvePoint>, &mut Window, &mut App) + 'static {
    move |points: Vec<spline::CurvePoint>, window, cx| {
        log_if_err!(
            father
                .update(cx, |this, cx| {
                    let Some(editor) = this.editor() else {
                        return;
                    };
                    let Some(node_id) = editor.read(cx).get_selected_node() else {
                        return;
                    };
                    let rgbw = {
                        let editor = editor.read(cx);
                        let workflow = editor.get_workflow();
                        let Some(node) = workflow.get_node(node_id) else {
                            return;
                        };
                        let NodeKind::Normal { attr, .. } = &node.kind else {
                            return;
                        };
                        let mut rgbw = attr.rgbw.clone();
                        rgbw[channel] = Arc::from(points);
                        rgbw
                    };
                    let diff = WorkflowDiff::NormalAttr(
                        node_id,
                        NormalNodeAttrDiff {
                            rgbw: Some(rgbw),
                            ..Default::default()
                        },
                    );
                    let id = cx.entity_id();
                    if let Err(e) = editor.update(cx, |this, cx| this.update(diff, id, cx)) {
                        warn!("Failed to apply curve: {e:#}");
                        if let Some(panel) = this.panel_mut() {
                            panel.sync(&editor, window, cx);
                        }
                    }
                })
                .context("Failed to apply the curve")
        );
    }
}

impl CurvesTab {
    pub(super) fn new(
        attr: NormalNodeAttr,
        _window: &mut Window,
        cx: &mut Context<Inspector>,
    ) -> Self {
        let father = cx.weak_entity();
        let [r, g, b, w] = attr.rgbw.map(|points| points.to_vec());

        Self {
            channel: CurveChannel::W,
            r: cx.new(|cx| {
                CurveEditor::new(r, CurveChannel::R.color(), cx)
                    .on_change(curve_on_change(father.clone(), 0))
            }),
            g: cx.new(|cx| {
                CurveEditor::new(g, CurveChannel::G.color(), cx)
                    .on_change(curve_on_change(father.clone(), 1))
            }),
            b: cx.new(|cx| {
                CurveEditor::new(b, CurveChannel::B.color(), cx)
                    .on_change(curve_on_change(father.clone(), 2))
            }),
            w: cx.new(|cx| {
                CurveEditor::new(w, CurveChannel::W.color(), cx)
                    .on_change(curve_on_change(father, 3))
            }),
        }
    }

    pub(super) fn sync(
        &mut self,
        attr: NormalNodeAttr,
        cx: &mut Context<Inspector>,
        _window: &mut Window,
    ) {
        let [r, g, b, w] = attr.rgbw.map(|points| points.to_vec());
        self.r.update(cx, |editor, cx| editor.set_points(r, cx));
        self.g.update(cx, |editor, cx| editor.set_points(g, cx));
        self.b.update(cx, |editor, cx| editor.set_points(b, cx));
        self.w.update(cx, |editor, cx| editor.set_points(w, cx));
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
                        let Some(Panel::Normal(panel)) = this.panel_mut() else {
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
