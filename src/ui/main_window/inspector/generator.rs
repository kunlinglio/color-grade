use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

use crate::project::{GeneratorMode, NodeAttrDiff};
use crate::ui::components::{SliderRange, SliderWithField};

use super::{Inspector, new_slider_field};

pub(super) struct GeneratorPanel {
    /// To make slider call back get full color for sync
    color: Rc<Cell<[u8; 4]>>,
    red_slider: Entity<SliderWithField>,
    green_slider: Entity<SliderWithField>,
    blue_slider: Entity<SliderWithField>,
}

impl GeneratorPanel {
    pub(super) fn new(
        mode: GeneratorMode,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) -> Self {
        let color = match mode {
            GeneratorMode::Solid { color } => color,
        };

        let shared = Rc::new(Cell::new(color));
        let mut make = |channel: usize, label: &'static str, value: u8| {
            let shared = shared.clone();
            new_slider_field(
                label,
                value as f32,
                SliderRange {
                    min: 0.0,
                    max: 255.0,
                    step: 1.0,
                },
                None,
                move |value| {
                    let mut color = shared.get();
                    color[channel] = value.round().clamp(0.0, 255.0) as u8;
                    shared.set(color);
                    NodeAttrDiff::GeneratorColor { new_color: color }
                },
                window,
                cx,
            )
        };
        let red_slider = make(0, "Red", color[0]);
        let green_slider = make(1, "Green", color[1]);
        let blue_slider = make(2, "Blue", color[2]);
        Self {
            color: shared,
            red_slider,
            green_slider,
            blue_slider,
        }
    }

    pub(super) fn sync(
        &mut self,
        mode: GeneratorMode,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) {
        let color = match mode {
            GeneratorMode::Solid { color } => color,
        };
        self.color.set(color);
        self.red_slider
            .update(cx, |field, cx| field.set_value(color[0] as f32, window, cx));
        self.green_slider
            .update(cx, |field, cx| field.set_value(color[1] as f32, window, cx));
        self.blue_slider
            .update(cx, |field, cx| field.set_value(color[2] as f32, window, cx));
    }

    pub(super) fn render(&self) -> impl IntoIterator<Item = AnyElement> {
        [
            self.red_slider.clone().into_any_element(),
            self.green_slider.clone().into_any_element(),
            self.blue_slider.clone().into_any_element(),
        ]
    }
}
