use gpui_kit::*;

use crate::project::NormalNodeAttr;

use super::super::Inspector;

/// Placeholder for the color-wheel based controls. Kept as a no-op so the
/// tab structure is in place; the actual wheels land here later.
pub(super) struct WheelsTab;

impl WheelsTab {
    pub(super) fn new() -> Self {
        Self
    }

    pub(super) fn sync(
        &mut self,
        _attr: NormalNodeAttr,
        _cx: &mut Context<Inspector>,
        _window: &mut Window,
    ) {
    }

    pub(super) fn render(&self) -> impl IntoIterator<Item = AnyElement> {
        std::iter::empty::<AnyElement>()
    }
}
