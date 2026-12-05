use gpui_kit::base::StyledExt;
use gpui_kit::*;

use crate::project::NormalNodeAttr;
use crate::ui::components::{ColorWheel, Text};

use super::super::Inspector;

pub(super) struct WheelsTab {
    global: Entity<ColorWheel>,
    shadows: Entity<ColorWheel>,
    highlights: Entity<ColorWheel>,
    midtones: Entity<ColorWheel>,
}

impl WheelsTab {
    pub(super) fn new(cx: &mut Context<Inspector>) -> Self {
        let global = cx.new(|cx| ColorWheel::new("global", [0.0, 0.0], cx));
        let shadows = cx.new(|cx| ColorWheel::new("shadows", [0.0, 0.0], cx));
        let highlights = cx.new(|cx| ColorWheel::new("highlights", [0.0, 0.0], cx));
        let midtones = cx.new(|cx| ColorWheel::new("midtones", [0.0, 0.0], cx));
        Self {
            global,
            shadows,
            highlights,
            midtones,
        }
    }

    pub(super) fn sync(
        &mut self,
        _attr: NormalNodeAttr,
        _cx: &mut Context<Inspector>,
        _window: &mut Window,
    ) {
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
                        .px(px(10.0))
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
                            .px(px(10.0))
                            .child(render_color_wheel(&self.shadows, "Shadows")),
                    )
                    .child(
                        div()
                            .w(relative(0.5))
                            .px(px(10.0))
                            .child(render_color_wheel(&self.highlights, "Highlights")),
                    ),
            )
            // Third line: Midtones
            .child(
                div().flex().w_full().justify_center().child(
                    div()
                        .w(relative(0.5))
                        .px(px(10.0))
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
