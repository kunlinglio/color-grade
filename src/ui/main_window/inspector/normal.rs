use gpui_kit::*;

use crate::color::aces_cct::ACES_WHITE_POINT;
use crate::color::{PLANCKIAN_MAX_CCT, PLANCKIAN_MIN_CCT};
use crate::project::NodeAttrDiff;
use crate::ui::components::{SliderRange, SliderWithField};

use super::{Inspector, new_slider_field};

pub(super) struct NormalPanel {
    exposure: Entity<SliderWithField>,
    contrast: Entity<SliderWithField>,
    contrast_pivot: Entity<SliderWithField>,
    saturation: Entity<SliderWithField>,
    temperature: Entity<SliderWithField>,
    tint: Entity<SliderWithField>,
}

impl NormalPanel {
    pub(super) fn new(
        exposure: f32,
        contrast: f32,
        contrast_pivot: f32,
        saturation: f32,
        temperature: f32,
        tint: f32,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) -> Self {
        let temperature = new_slider_field(
            "Temperature",
            temperature - ACES_WHITE_POINT.0 as f32,
            SliderRange {
                min: PLANCKIAN_MIN_CCT as f32 - ACES_WHITE_POINT.0 as f32,
                max: PLANCKIAN_MAX_CCT as f32 - ACES_WHITE_POINT.0 as f32,
                step: 1.0,
            },
            Some("K"),
            |relative| NodeAttrDiff::Temperature(relative + ACES_WHITE_POINT.0 as f32),
            window,
            cx,
        );
        let tint = new_slider_field(
            "Tint",
            tint - ACES_WHITE_POINT.1 as f32,
            SliderRange {
                min: -0.1,
                max: 0.1,
                step: 0.0001,
            },
            Some("Δuv"),
            |relative| NodeAttrDiff::Tint(relative + ACES_WHITE_POINT.1 as f32),
            window,
            cx,
        );
        let exposure = new_slider_field(
            "Exposure",
            exposure,
            SliderRange {
                min: -5.0,
                max: 5.0,
                step: 0.01,
            },
            Some("ev"),
            NodeAttrDiff::Exposure,
            window,
            cx,
        );
        let contrast = new_slider_field(
            "Contrast",
            contrast,
            SliderRange {
                min: 0.25,
                max: 1.75,
                step: 0.01,
            },
            None,
            NodeAttrDiff::Contrast,
            window,
            cx,
        );
        let contrast_pivot = new_slider_field(
            "Contrast Pivot",
            contrast_pivot,
            SliderRange {
                min: 0.0,
                max: 1.0,
                step: 0.01,
            },
            None,
            NodeAttrDiff::ContrastPivot,
            window,
            cx,
        );
        let saturation = new_slider_field(
            "Saturation",
            saturation,
            SliderRange {
                min: 0.0,
                max: 2.0,
                step: 0.01,
            },
            None,
            NodeAttrDiff::Saturation,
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
        exposure: f32,
        contrast: f32,
        contrast_pivot: f32,
        saturation: f32,
        temperature: f32,
        tint: f32,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) {
        self.exposure
            .update(cx, |field, cx| field.set_value(exposure, window, cx));
        self.contrast
            .update(cx, |field, cx| field.set_value(contrast, window, cx));
        self.contrast_pivot
            .update(cx, |field, cx| field.set_value(contrast_pivot, window, cx));
        self.saturation
            .update(cx, |field, cx| field.set_value(saturation, window, cx));
        self.temperature.update(cx, |field, cx| {
            field.set_value(temperature - ACES_WHITE_POINT.0 as f32, window, cx)
        });
        self.tint.update(cx, |field, cx| {
            field.set_value(tint - ACES_WHITE_POINT.1 as f32, window, cx)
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
