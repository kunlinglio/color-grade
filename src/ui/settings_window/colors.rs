use gpui_kit::*;

use crate::ui::components::Text;

pub(super) struct ColorsTab {}

impl ColorsTab {
    pub(super) fn new() -> Self {
        Self {}
    }
}

impl Render for ColorsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Text::new("Colors Tab").content()
    }
}
