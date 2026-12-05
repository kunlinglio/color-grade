use gpui_kit::*;

use crate::project::NormalNodeAttr;
use crate::ui::components::ColorWheel;

use super::super::Inspector;

pub(super) struct WheelsTab {
    offset: Entity<ColorWheel>,
}

impl WheelsTab {
    pub(super) fn new(cx: &mut App) -> Self {
        let offset = cx.new(|cx| ColorWheel::new("offset", [0.0, 0.0], cx));
        Self { offset }
    }

    pub(super) fn sync(
        &mut self,
        _attr: NormalNodeAttr,
        _cx: &mut Context<Inspector>,
        _window: &mut Window,
    ) {
    }

    pub(super) fn render(&self) -> impl IntoIterator<Item = AnyElement> {
        [div()
            .size(px(200.))
            .child(self.offset.clone())
            .into_any_element()]
    }
}
