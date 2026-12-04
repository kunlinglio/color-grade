use gpui_kit::base::StyledExt as _;
use gpui_kit::*;

use crate::ui::components::Text;

pub(super) struct AboutTab {}

impl AboutTab {
    pub(super) fn new() -> Self {
        Self {}
    }
}

impl Render for AboutTab {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .size_full()
            .gap_2()
            .items_center()
            .justify_center()
            .child(Text::new("Color Grade").title())
            .child(Text::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).content())
    }
}
