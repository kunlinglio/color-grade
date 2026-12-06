use gpui_kit::*;

use crate::project::NormalNodeAttr;
use crate::ui::components::Text;

/// Curves tab.
///
/// Only the tab shell for now; the curve editor and its attributes come next.
pub(super) struct CurvesTab {}

impl CurvesTab {
    pub(super) fn new(_attr: NormalNodeAttr) -> Self {
        Self {}
    }

    pub(super) fn sync(&mut self, _attr: NormalNodeAttr) {}

    pub(super) fn render(&self) -> impl IntoIterator<Item = AnyElement> {
        [div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .child(Text::new("Curve editor is not implemented yet").hint())
            .into_any_element()]
    }
}
