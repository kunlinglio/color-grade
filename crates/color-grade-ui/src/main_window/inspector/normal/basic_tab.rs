use gpui_kit::*;

use color_grade_core::color::aces_cct::ACES_WHITE_POINT;
use color_grade_core::color::{PLANCKIAN_MAX_CCT, PLANCKIAN_MIN_CCT};
use color_grade_core::project::{NormalNodeAttr, NormalNodeAttrDiff, WorkflowDiff};
use crate::components::{SliderRange, SliderWithField};

use super::super::{Inspector, new_slider_field};

pub(super) struct BasicTab {
    exposure: Entity<SliderWithField>,
    contrast: Entity<SliderWithField>,
    contrast_pivot: Entity<SliderWithField>,
    saturation: Entity<SliderWithField>,
    temperature: Entity<SliderWithField>,
    tint: Entity<SliderWithField>,
}

impl BasicTab {
    pub(super) fn new(
        attr: NormalNodeAttr,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) -> Self {
        let temperature = new_slider_field(
            "Temperature",
            attr.temperature - ACES_WHITE_POINT.0 as f32,
            SliderRange {
                min: PLANCKIAN_MIN_CCT as f32 - ACES_WHITE_POINT.0 as f32,
                max: PLANCKIAN_MAX_CCT as f32 - ACES_WHITE_POINT.0 as f32,
                step: 1.0,
            },
            Some("K"),
            |node_id, relative| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        temperature: Some(relative + ACES_WHITE_POINT.0 as f32),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        let tint = new_slider_field(
            "Tint",
            attr.tint - ACES_WHITE_POINT.1 as f32,
            SliderRange {
                min: -0.1,
                max: 0.1,
                step: 0.0001,
            },
            Some("Δuv"),
            |node_id, relative| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        tint: Some(relative + ACES_WHITE_POINT.1 as f32),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        let exposure = new_slider_field(
            "Exposure",
            attr.exposure,
            SliderRange {
                min: -5.0,
                max: 5.0,
                step: 0.01,
            },
            Some("ev"),
            |node_id, value| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        exposure: Some(value),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        let contrast = new_slider_field(
            "Contrast",
            attr.contrast,
            SliderRange {
                min: 0.25,
                max: 1.75,
                step: 0.01,
            },
            None,
            |node_id, value| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        contrast: Some(value),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        let contrast_pivot = new_slider_field(
            "Contrast Pivot",
            attr.contrast_pivot,
            SliderRange {
                min: 0.0,
                max: 1.0,
                step: 0.01,
            },
            None,
            |node_id, value| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        contrast_pivot: Some(value),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        let saturation = new_slider_field(
            "Saturation",
            attr.saturation,
            SliderRange {
                min: 0.0,
                max: 2.0,
                step: 0.01,
            },
            None,
            |node_id, value| {
                WorkflowDiff::NormalAttr(
                    node_id,
                    NormalNodeAttrDiff {
                        saturation: Some(value),
                        ..Default::default()
                    },
                )
            },
            window,
            cx,
        );
        Self {
            exposure,
            contrast,
            contrast_pivot,
            saturation,
            temperature,
            tint,
        }
    }

    pub(super) fn sync(
        &mut self,
        attr: NormalNodeAttr,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) {
        self.exposure
            .update(cx, |field, cx| field.set_value(attr.exposure, window, cx));
        self.contrast
            .update(cx, |field, cx| field.set_value(attr.contrast, window, cx));
        self.contrast_pivot.update(cx, |field, cx| {
            field.set_value(attr.contrast_pivot, window, cx)
        });
        self.saturation
            .update(cx, |field, cx| field.set_value(attr.saturation, window, cx));
        self.temperature.update(cx, |field, cx| {
            field.set_value(attr.temperature - ACES_WHITE_POINT.0 as f32, window, cx)
        });
        self.tint.update(cx, |field, cx| {
            field.set_value(attr.tint - ACES_WHITE_POINT.1 as f32, window, cx)
        });
    }

    pub(super) fn render(&self) -> impl IntoIterator<Item = AnyElement> {
        [
            self.exposure.clone().into_any_element(),
            self.contrast.clone().into_any_element(),
            self.contrast_pivot.clone().into_any_element(),
            self.saturation.clone().into_any_element(),
            self.temperature.clone().into_any_element(),
            self.tint.clone().into_any_element(),
        ]
    }
}
