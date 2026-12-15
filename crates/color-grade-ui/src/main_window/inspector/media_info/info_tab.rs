use std::sync::Arc;

use gpui_kit::*;

use color_grade_core::media::Media;
use crate::components::Text;

use super::super::single_line_item;

pub(super) struct InfoTab {
    media: Arc<Media>,
}

impl InfoTab {
    pub(super) fn new(media: Arc<Media>) -> Self {
        Self { media }
    }

    pub(super) fn sync(&mut self, media: Arc<Media>) {
        self.media = media;
    }

    pub(super) fn render(&self) -> impl IntoIterator<Item = AnyElement> {
        let name = self.media.file_name();
        let path = self.media.path.to_string_lossy().into_owned();
        let format = self.media.format();
        let resolution: SharedString = match self.media.size {
            Some((width, height)) => format!("{} × {}", width, height).into(),
            None => "Unknown".into(),
        };
        let file_size: SharedString = match self.media.file_size {
            Some(size) => format_file_size(size).into(),
            None => "Unknown".into(),
        };
        [
            info_row("Name", name, true),
            info_row("Path", path, true),
            info_row("Format", format, false),
            info_row("Resolution", resolution, false),
            info_row("File Size", file_size, false),
        ]
    }
}

fn info_row(
    name: &'static str,
    value: impl Into<SharedString>,
    ellipsis_middle: bool,
) -> AnyElement {
    let value = Text::new(value)
        .hint()
        .flex_1()
        .min_w_0()
        .text_right()
        .whitespace_nowrap()
        .overflow_hidden();
    let value = if ellipsis_middle {
        value.text_ellipsis_middle()
    } else {
        value.text_ellipsis()
    };
    single_line_item(name, value).into_any_element()
}

fn format_file_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}
