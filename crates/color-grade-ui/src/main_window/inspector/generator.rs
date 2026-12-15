use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

use color_grade_core::project::{GeneratorNodeKind, WorkflowDiff};
use crate::components::{SliderRange, SliderWithField};

use super::{Inspector, new_slider_field};

pub(super) struct GeneratorPanel {
    /// Keep the full kind so a slider callback can rebuild the whole value.
    current: Rc<Cell<GeneratorNodeKind>>,
    red_slider: Entity<SliderWithField>,
    green_slider: Entity<SliderWithField>,
    blue_slider: Entity<SliderWithField>,
}

impl GeneratorPanel {
    pub(super) fn new(
        kind: &GeneratorNodeKind,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) -> Self {
        let shared = Rc::new(Cell::new(*kind));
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
                move |node_id, value| {
                    let mut kind = shared.get();
                    let GeneratorNodeKind::Solid { color } = &mut kind;
                    color[channel] = value.round().clamp(0.0, 255.0) as u8;
                    shared.set(kind);
                    WorkflowDiff::GeneratorAttr(node_id, kind)
                },
                window,
                cx,
            )
        };
        let color = match kind {
            GeneratorNodeKind::Solid { color } => color,
        };
        let red_slider = make(0, "Red", color[0]);
        let green_slider = make(1, "Green", color[1]);
        let blue_slider = make(2, "Blue", color[2]);
        Self {
            current: shared,
            red_slider,
            green_slider,
            blue_slider,
        }
    }

    pub(super) fn sync(
        &mut self,
        kind: GeneratorNodeKind,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) {
        self.current.set(kind);
        let color = match kind {
            GeneratorNodeKind::Solid { color } => color,
        };
        self.red_slider
            .update(cx, |field, cx| field.set_value(color[0] as f32, window, cx));
        self.green_slider
            .update(cx, |field, cx| field.set_value(color[1] as f32, window, cx));
        self.blue_slider
            .update(cx, |field, cx| field.set_value(color[2] as f32, window, cx));
    }

    pub(super) fn render(
        &self,
        _father: WeakEntity<Inspector>,
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        (
            None,
            vec![
                self.red_slider.clone().into_any_element(),
                self.green_slider.clone().into_any_element(),
                self.blue_slider.clone().into_any_element(),
            ],
        )
    }
}
