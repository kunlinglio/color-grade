use gpui_kit::*;

use crate::ui::components::Text;
pub(super) struct UITab {}

impl UITab {
    pub(super) fn new() -> Self {
        Self {}
    }
}

impl Render for UITab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Text::new("UI Tab").content()
    }
}
