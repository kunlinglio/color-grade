use anyhow::Context as _;
use gpui_kit::base::StyledExt;
use gpui_kit::*;

use crate::project::{NodeKind, NormalNodeAttr, NormalNodeAttrDiff, WorkflowDiff};
use crate::ui::components::{ColorWheel, Text};

use super::super::Inspector;

pub(super) struct WheelsTab {
    global: Entity<ColorWheel>,
    shadows: Entity<ColorWheel>,
    highlights: Entity<ColorWheel>,
    midtones: Entity<ColorWheel>,
}

impl WheelsTab {
    pub(super) fn new(attr: NormalNodeAttr, cx: &mut Context<Inspector>) -> Self {
        let father = cx.weak_entity();
        let global = cx.new(|cx| {
            ColorWheel::new("global", attr.global, cx).on_change({
                let father = father.clone();
                move |new, window, cx| {
                    log_if_err!(
                        father
                            .update(cx, |this, cx| {
                                let Some(node_id) = this.edit_state.read(cx).get_selected_node()
                                else {
                                    return;
                                };
                                let diff = WorkflowDiff::NormalAttr(
                                    node_id,
                                    NormalNodeAttrDiff {
                                        global: Some(new),
                                        ..Default::default()
                                    },
                                );
                                let edit_state = this.edit_state.clone();
                                let id = cx.entity_id();
                                if let Err(e) =
                                    edit_state.update(cx, |state, cx| state.update(diff, id, cx))
                                {
                                    warn!("Failed to apply color wheel: {e:#}");
                                    this.sync(window, cx);
                                }
                            })
                            .context("Failed to apply the color wheel")
                    );
                }
            })
        });
        let shadows = cx.new(|cx| {
            ColorWheel::new("shadows", attr.shadows, cx).on_change({
                let father = father.clone();
                move |new, window, cx| {
                    log_if_err!(
                        father
                            .update(cx, |this, cx| {
                                let Some(node_id) = this.edit_state.read(cx).get_selected_node()
                                else {
                                    return;
                                };
                                let diff = WorkflowDiff::NormalAttr(
                                    node_id,
                                    NormalNodeAttrDiff {
                                        shadows: Some(new),
                                        ..Default::default()
                                    },
                                );
                                let edit_state = this.edit_state.clone();
                                let id = cx.entity_id();
                                if let Err(e) =
                                    edit_state.update(cx, |state, cx| state.update(diff, id, cx))
                                {
                                    warn!("Failed to apply color wheel: {e:#}");
                                    this.sync(window, cx);
                                }
                            })
                            .context("Failed to apply the color wheel")
                    );
                }
            })
        });
        let highlights = cx.new(|cx| {
            ColorWheel::new("highlights", attr.highlights, cx).on_change({
                let father = father.clone();
                move |new, window, cx| {
                    log_if_err!(
                        father
                            .update(cx, |this, cx| {
                                let Some(node_id) = this.edit_state.read(cx).get_selected_node()
                                else {
                                    return;
                                };
                                let diff = WorkflowDiff::NormalAttr(
                                    node_id,
                                    NormalNodeAttrDiff {
                                        highlights: Some(new),
                                        ..Default::default()
                                    },
                                );
                                let edit_state = this.edit_state.clone();
                                let id = cx.entity_id();
                                if let Err(e) =
                                    edit_state.update(cx, |state, cx| state.update(diff, id, cx))
                                {
                                    warn!("Failed to apply color wheel: {e:#}");
                                    this.sync(window, cx);
                                }
                            })
                            .context("Failed to apply the color wheel")
                    );
                }
            })
        });
        let midtones = cx.new(|cx| {
            ColorWheel::new("midtones", attr.midtones, cx).on_change({
                let father = father.clone();
                move |new, window, cx| {
                    log_if_err!(
                        father
                            .update(cx, |this, cx| {
                                let Some(node_id) = this.edit_state.read(cx).get_selected_node()
                                else {
                                    return;
                                };

                                let diff = WorkflowDiff::NormalAttr(
                                    node_id,
                                    NormalNodeAttrDiff {
                                        midtones: Some(new),
                                        ..Default::default()
                                    },
                                );
                                let edit_state = this.edit_state.clone();
                                let id = cx.entity_id();
                                if let Err(e) =
                                    edit_state.update(cx, |state, cx| state.update(diff, id, cx))
                                {
                                    warn!("Failed to apply color wheel: {e:#}");
                                    this.sync(window, cx);
                                }
                            })
                            .context("Failed to apply the color wheel")
                    );
                }
            })
        });
        Self {
            global,
            shadows,
            highlights,
            midtones,
        }
    }

    pub(super) fn sync(&mut self, attr: NormalNodeAttr, cx: &mut Context<Inspector>) {
        self.global.update(cx, |this, cx| {
            this.set_value(attr.global, cx);
        });
        self.shadows.update(cx, |this, cx| {
            this.set_value(attr.shadows, cx);
        });
        self.highlights.update(cx, |this, cx| {
            this.set_value(attr.highlights, cx);
        });
        self.midtones.update(cx, |this, cx| {
            this.set_value(attr.midtones, cx);
        });
    }

    pub(super) fn render(&self) -> impl IntoIterator<Item = AnyElement> {
        let content = div()
            .v_flex()
            .w_full()
            .max_w(px(400.0))
            .mx_auto()
            .gap_1()
            // First line: Global
            .child(
                div().flex().w_full().justify_center().child(
                    div()
                        .w(relative(0.5))
                        .px(px(15.0))
                        .child(render_color_wheel(&self.global, "Global")),
                ),
            )
            // Second line: Shadows & Highlights
            .child(
                div()
                    .flex()
                    .w_full()
                    .child(
                        div()
                            .w(relative(0.5))
                            .px(px(15.0))
                            .child(render_color_wheel(&self.shadows, "Shadows")),
                    )
                    .child(
                        div()
                            .w(relative(0.5))
                            .px(px(15.0))
                            .child(render_color_wheel(&self.highlights, "Highlights")),
                    ),
            )
            // Third line: Midtones
            .child(
                div().flex().w_full().justify_center().child(
                    div()
                        .w(relative(0.5))
                        .px(px(15.0))
                        .child(render_color_wheel(&self.midtones, "Midtones")),
                ),
            );

        [content.into_any_element()]
    }
}

fn render_color_wheel(wheel: &Entity<ColorWheel>, label: &'static str) -> Div {
    div()
        .v_flex()
        .items_center()
        .gap_1()
        .w_full()
        .child(div().w_full().aspect_square().child(wheel.clone()))
        .child(Text::new(label).hint())
}
