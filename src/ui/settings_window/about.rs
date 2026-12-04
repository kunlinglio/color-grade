use gpui_kit::*;

use crate::ui::components::Text;

pub(super) struct AboutTab {}

impl AboutTab {
    pub(super) fn new() -> Self {
        Self {}
    }
}

impl Render for AboutTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Text::new("About Tab").content()
    }
}
