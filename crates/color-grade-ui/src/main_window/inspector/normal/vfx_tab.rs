use gpui_kit::*;

use color_grade_core::project::{NormalNodeAttr, NormalNodeAttrDiff, WorkflowDiff};
use crate::assets::AppIcon;
use crate::components::{SectionCard, SliderRange, SliderWithField};

use super::super::{Inspector, Panel, new_slider_field};

pub(super) struct VfxTab {
    vignette_enabled: bool,
    vignette_amount: Entity<SliderWithField>,
    vignette_inner_radius: Entity<SliderWithField>,
    vignette_softness: Entity<SliderWithField>,
    vignette_ratio: Entity<SliderWithField>,
}

impl VfxTab {
    pub(super) fn new(
        attr: &NormalNodeAttr,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) -> Self {
        let vignette_amount = new_slider_field(
            "Vignette Amount",
            attr.vignette_amount,
            SliderRange {
                min: -4.0,
                max: 4.0,
                step: 0.01,
            },
            Some("EV"),
            |node_id, value| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        vignette_amount: Some(value),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        let vignette_inner_radius = new_slider_field(
            "Vignette Inner Radius",
            attr.vignette_inner_radius * 100.0,
            SliderRange {
                min: 0.0,
                max: 100.0,
                step: 1.0,
            },
            Some("%"),
            |node_id, value| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        vignette_inner_radius: Some(value / 100.0),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        let vignette_softness = new_slider_field(
            "Vignette Softness",
            attr.vignette_softness * 100.0,
            SliderRange {
                min: 1.0,
                max: 100.0,
                step: 1.0,
            },
            Some("%"),
            |node_id, value| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        vignette_softness: Some(value / 100.0),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        let vignette_ratio = new_slider_field(
            "Vignette Ratio",
            attr.vignette_ratio,
            SliderRange {
                min: 0.25,
                max: 4.0,
                step: 0.01,
            },
            None,
            |node_id, value| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        vignette_ratio: Some(value),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );

        Self {
            vignette_enabled: attr.vignette_enabled,
            vignette_amount,
            vignette_inner_radius,
            vignette_softness,
            vignette_ratio,
        }
    }

    pub(super) fn sync(
        &mut self,
        attr: NormalNodeAttr,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) {
        self.vignette_enabled = attr.vignette_enabled;
        self.vignette_amount.update(cx, |field, cx| {
            field.set_value(attr.vignette_amount, window, cx)
        });
        self.vignette_inner_radius.update(cx, |field, cx| {
            field.set_value(attr.vignette_inner_radius * 100.0, window, cx)
        });
        self.vignette_softness.update(cx, |field, cx| {
            field.set_value(attr.vignette_softness * 100.0, window, cx)
        });
        self.vignette_ratio.update(cx, |field, cx| {
            field.set_value(attr.vignette_ratio, window, cx)
        });
    }

    pub(super) fn render(
        &self,
        father: WeakEntity<Inspector>,
    ) -> impl IntoIterator<Item = AnyElement> {
        let vignette = SectionCard::new("vfx-vignette", "Vignette")
            .icon(AppIcon::Aperture)
            .select(self.vignette_enabled)
            .on_selected_change({
                let father = father.clone();
                move |enabled, window, app| {
                    log_if_err!(father.update(app, |this, cx| {
                        let Some(editor) = this.editor() else {
                            return;
                        };
                        let Some(node_id) = editor.read(cx).get_selected_node() else {
                            return;
                        };
                        let diff = WorkflowDiff::NormalAttr(
                            node_id,
                            NormalNodeAttrDiff {
                                vignette_enabled: Some(enabled),
                                ..Default::default()
                            },
                        );
                        let id = cx.entity_id();
                        if let Err(e) = editor.update(cx, |state, cx| state.update(diff, id, cx)) {
                            warn!("Failed to apply vignette enabled state: {e:#}");
                            if let Some(panel) = this.panel_mut() {
                                panel.sync(&editor, window, cx);
                            }
                            return;
                        }
                        let Some(Panel::Normal(panel)) = this.panel_mut() else {
                            return;
                        };
                        panel.vfx.vignette_enabled = enabled;
                        cx.notify();
                    }));
                }
            })
            .children([
                self.vignette_amount.clone().into_any_element(),
                self.vignette_inner_radius.clone().into_any_element(),
                self.vignette_softness.clone().into_any_element(),
                self.vignette_ratio.clone().into_any_element(),
            ])
            .into_any_element();

        [vignette]
    }
}
