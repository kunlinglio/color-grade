use gpui_kit::base::StyledExt;
use gpui_kit::*;

use crate::project::NormalNodeAttr;
use crate::ui::components::CurveEditor;

use super::super::Inspector;

/// Curves tab.
pub(super) struct CurvesTab {
    curve: Entity<CurveEditor>,
}

impl CurvesTab {
    pub(super) fn new(
        _attr: NormalNodeAttr,
        _window: &mut Window,
        cx: &mut Context<Inspector>,
    ) -> Self {
        let curve = cx.new(|cx| CurveEditor::new(vec![[0.0, 0.0], [1.0, 1.0]], cx));
        Self { curve }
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
            .v_flex()
            .p_2()
            .max_w(px(400.0))
            .mx_auto()
            .child(div().w_full().aspect_square().child(self.curve.clone()))
            .into_any_element()]
    }
}
