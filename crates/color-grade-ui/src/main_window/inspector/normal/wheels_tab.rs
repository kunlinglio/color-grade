use anyhow::Context as _;
use gpui_kit::base::StyledExt;
use gpui_kit::*;

use color_grade_core::project::{NormalNodeAttr, NormalNodeAttrDiff, WorkflowDiff};
use crate::components::{ColorWheel, SliderRange, SliderWithField, Text};

use super::super::{Inspector, new_slider_field};

pub(super) struct WheelsTab {
    global: Entity<ColorWheel>,
    shadows: Entity<ColorWheel>,
    highlights: Entity<ColorWheel>,
    midtones: Entity<ColorWheel>,
    shadow_stop: Entity<SliderWithField>,
    highlight_stop: Entity<SliderWithField>,
    falloff_stop: Entity<SliderWithField>,
}

impl WheelsTab {
    pub(super) fn new(
        attr: NormalNodeAttr,
        window: &mut Window,
        cx: &mut Context<Inspector>,
    ) -> Self {
        let father = cx.weak_entity();
        let global = cx.new(|cx| {
            ColorWheel::new("global", attr.global, cx).on_change({
                let father = father.clone();
                move |new, window, cx| {
                    log_if_err!(
                        father
                            .update(cx, |this, cx| {
                                let Some(editor) = this.editor() else {
                                    return;
                                };
                                let Some(node_id) = editor.read(cx).get_selected_node() else {
                                    return;
                                };
                                let diff = WorkflowDiff::NormalAttr(
                                    node_id,
                                    NormalNodeAttrDiff {
                                        global: Some(new),
                                        ..Default::default()
                                    },
                                );
                                let id = cx.entity_id();
                                if let Err(e) =
                                    editor.update(cx, |state, cx| state.update(diff, id, cx))
                                {
                                    warn!("Failed to apply color wheel: {e:#}");
                                    if let Some(panel) = this.panel_mut() {
                                        panel.sync(&editor, window, cx);
                                    }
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
                                let Some(editor) = this.editor() else {
                                    return;
                                };
                                let Some(node_id) = editor.read(cx).get_selected_node() else {
                                    return;
                                };
                                let diff = WorkflowDiff::NormalAttr(
                                    node_id,
                                    NormalNodeAttrDiff {
                                        shadows: Some(new),
                                        ..Default::default()
                                    },
                                );
                                let id = cx.entity_id();
                                if let Err(e) =
                                    editor.update(cx, |state, cx| state.update(diff, id, cx))
                                {
                                    warn!("Failed to apply color wheel: {e:#}");
                                    if let Some(panel) = this.panel_mut() {
                                        panel.sync(&editor, window, cx);
                                    }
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
                                let Some(editor) = this.editor() else {
                                    return;
                                };
                                let Some(node_id) = editor.read(cx).get_selected_node() else {
                                    return;
                                };
                                let diff = WorkflowDiff::NormalAttr(
                                    node_id,
                                    NormalNodeAttrDiff {
                                        highlights: Some(new),
                                        ..Default::default()
                                    },
                                );
                                let id = cx.entity_id();
                                if let Err(e) =
                                    editor.update(cx, |state, cx| state.update(diff, id, cx))
                                {
                                    warn!("Failed to apply color wheel: {e:#}");
                                    if let Some(panel) = this.panel_mut() {
                                        panel.sync(&editor, window, cx);
                                    }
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
                                let Some(editor) = this.editor() else {
                                    return;
                                };
                                let Some(node_id) = editor.read(cx).get_selected_node() else {
                                    return;
                                };

                                let diff = WorkflowDiff::NormalAttr(
                                    node_id,
                                    NormalNodeAttrDiff {
                                        midtones: Some(new),
                                        ..Default::default()
                                    },
                                );
                                let id = cx.entity_id();
                                if let Err(e) =
                                    editor.update(cx, |state, cx| state.update(diff, id, cx))
                                {
                                    warn!("Failed to apply color wheel: {e:#}");
                                    if let Some(panel) = this.panel_mut() {
                                        panel.sync(&editor, window, cx);
                                    }
                                }
                            })
                            .context("Failed to apply the color wheel")
                    );
                }
            })
        });
        let shadow_stop = new_slider_field(
            "Shadow Edge",
            attr.shadow_stop,
            SliderRange {
                min: -8.0,
                max: -0.1,
                step: 0.1,
            },
            Some("stops"),
            |node_id, value| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        shadow_stop: Some(value),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        let highlight_stop = new_slider_field(
            "Highlight Edge",
            attr.highlight_stop,
            SliderRange {
                min: 0.1,
                max: 8.0,
                step: 0.1,
            },
            Some("stops"),
            |node_id, value| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        highlight_stop: Some(value),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        let falloff_stop = new_slider_field(
            "Falloff",
            attr.falloff_stop,
            SliderRange {
                min: 0.1,
                max: 4.0,
                step: 0.1,
            },
            Some("stops"),
            |node_id, value| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        falloff_stop: Some(value),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        Self {
            global,
            shadows,
            highlights,
            midtones,
            shadow_stop,
            highlight_stop,
            falloff_stop,
        }
    }

    pub(super) fn sync(
        &mut self,
        attr: NormalNodeAttr,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) {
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
        self.shadow_stop.update(cx, |field, cx| {
            field.set_value(attr.shadow_stop, window, cx)
        });
        self.highlight_stop.update(cx, |field, cx| {
            field.set_value(attr.highlight_stop, window, cx)
        });
        self.falloff_stop.update(cx, |field, cx| {
            field.set_value(attr.falloff_stop, window, cx)
        });
    }

    pub(super) fn render(&self) -> impl IntoIterator<Item = AnyElement> {
        let content = div()
            .v_flex()
            .w_full()
            .max_w(px(400.0))
            .mx_auto()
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

        [
            content.into_any_element(),
            self.shadow_stop.clone().into_any_element(),
            self.highlight_stop.clone().into_any_element(),
            self.falloff_stop.clone().into_any_element(),
        ]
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
