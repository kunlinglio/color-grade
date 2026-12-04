use gpui_kit::*;

use crate::ui::components::Text;

pub(super) struct PerformanceTab {}
impl PerformanceTab {
    pub(super) fn new() -> Self {
        Self {}
    }
}

impl Render for PerformanceTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Text::new("Performance Tab").content()
    }
}
