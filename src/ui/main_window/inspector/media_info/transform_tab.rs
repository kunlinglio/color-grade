use std::sync::Arc;

use gpui_kit::*;

use crate::media::Media;

/// Placeholder for the transform tab; not implemented yet.
pub(super) struct TransformTab;

impl TransformTab {
    pub(super) fn new(_media: Arc<Media>) -> Self {
        Self
    }

    pub(super) fn sync(&mut self, _media: Arc<Media>) {}

    pub(super) fn render(&self) -> impl IntoIterator<Item = AnyElement> {
        std::iter::empty()
    }
}
