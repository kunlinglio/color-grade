use std::ops::Range;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt;

#[derive(IntoElement)]
pub struct CardGrid {
    id: ElementId,
    card_size: Size<Pixels>,
    width: Pixels,
    min_horizontal_gap: Pixels,
    vertical_gap: Pixels,
    item_count: usize,
    scroll_handle: UniformListScrollHandle,
    render_item: Box<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>,
    on_visible_range: Option<Box<dyn Fn(Range<usize>, &mut Window, &mut App)>>,
    style: StyleRefinement,
}

impl CardGrid {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            card_size: size(px(0.), px(0.)),
            width: px(0.),
            min_horizontal_gap: px(0.),
            vertical_gap: px(0.),
            item_count: 0,
            scroll_handle: UniformListScrollHandle::new(),
            render_item: Box::new(|_, _, _| div().into_any_element()),
            on_visible_range: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn card_size(mut self, size: Size<Pixels>) -> Self {
        self.card_size = size;
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn min_horizontal_gap(mut self, gap: Pixels) -> Self {
        self.min_horizontal_gap = gap;
        self
    }

    pub fn vertical_gap(mut self, gap: Pixels) -> Self {
        self.vertical_gap = gap;
        self
    }

    pub fn item_count(mut self, item_count: usize) -> Self {
        self.item_count = item_count;
        self
    }

    pub fn track_scroll(mut self, scroll_handle: &UniformListScrollHandle) -> Self {
        self.scroll_handle = scroll_handle.clone();
        self
    }

    pub fn render_item<E: IntoElement>(
        mut self,
        render: impl Fn(usize, &mut Window, &mut App) -> E + 'static,
    ) -> Self {
        self.render_item =
            Box::new(move |index, window, cx| render(index, window, cx).into_any_element());
        self
    }

    /// Called during prepaint with the currently visible item range.
    ///
    /// Use `window.defer` for state updates: notifying during prepaint is too
    /// late for the current frame.
    pub fn on_visible_range(
        mut self,
        on_visible_range: impl Fn(Range<usize>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_visible_range = Some(Box::new(on_visible_range));
        self
    }

    pub fn cal_content_height(
        card_size: Size<Pixels>,
        min_horizontal_gap: Pixels,
        vertical_gap: Pixels,
        width: Pixels,
        item_count: usize,
    ) -> Pixels {
        let card_w = f32::from(card_size.width).max(1.0);
        let card_h = f32::from(card_size.height).max(0.0);
        let container_w = f32::from(width).max(0.0);
        let min_horizontal_gap = f32::from(min_horizontal_gap).max(0.0);
        let vertical_gap = f32::from(vertical_gap).max(0.0);

        let cols = ((container_w / (card_w + min_horizontal_gap)).floor() as usize).max(1);
        let row_count = item_count.div_ceil(cols);
        px((card_h + vertical_gap) * row_count as f32)
    }
}

impl Styled for CardGrid {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// Observes the list's visible range through `UniformListDecoration`.
///
/// `uniform_list` has no dedicated visible-range callback. Its `render_items`
/// callback cannot be used for this: it is also invoked with a single-row
/// range to measure the first item, and fast layers may split the visible rows
/// into several render runs.
///
/// So we could only use this a little hacking way to get accurate visible-range.
struct VisibleRangeDecoration {
    cols: usize,
    item_count: usize,
    on_visible_range: Box<dyn Fn(Range<usize>, &mut Window, &mut App)>,
}

impl UniformListDecoration for VisibleRangeDecoration {
    fn compute(
        &self,
        visible_range: Range<usize>,
        _bounds: Bounds<Pixels>,
        _scroll_offset: Point<Pixels>,
        _item_height: Pixels,
        _item_count: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let start = (visible_range.start * self.cols).min(self.item_count);
        let end = (visible_range.end * self.cols).min(self.item_count);
        (self.on_visible_range)(start..end, window, cx);
        div().into_any_element()
    }
}

impl RenderOnce for CardGrid {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            card_size,
            width,
            min_horizontal_gap,
            vertical_gap,
            item_count,
            scroll_handle,
            render_item,
            on_visible_range,
            style,
        } = self;

        let card_w = f32::from(card_size.width).max(1.0);
        let card_h = f32::from(card_size.height).max(0.0);
        let container_w = f32::from(width).max(0.0);
        let min_horizontal_gap = f32::from(min_horizontal_gap).max(0.0);
        let vertical_gap = f32::from(vertical_gap).max(0.0);
        let cols = ((container_w / (card_w + min_horizontal_gap)).floor() as usize).max(1);

        let leftover = (container_w - cols as f32 * card_w).max(0.0);
        let edge_padding = leftover / (2.0 * cols as f32);
        let horizontal_gap = edge_padding * 2.0;

        let row_count = item_count.div_ceil(cols);
        let row_height = card_h + vertical_gap;

        uniform_list(id, row_count, move |rows, window, cx| {
            rows.map(|row| {
                let start = row * cols;
                let end = (start + cols).min(item_count);
                let cards = (start..end)
                    .map(|index| render_item(index, window, cx))
                    .collect::<Vec<_>>();
                div().w_full().h(px(row_height)).child(
                    div()
                        .flex()
                        .items_start()
                        .w_full()
                        .h(px(card_h))
                        .px(px(edge_padding))
                        .gap(px(horizontal_gap))
                        .children(cards),
                )
            })
            .collect::<Vec<_>>()
        })
        .track_scroll(&scroll_handle)
        .size_full()
        .when_some(on_visible_range, |list, on_visible_range| {
            list.with_decoration(VisibleRangeDecoration {
                cols,
                item_count,
                on_visible_range,
            })
        })
        .refine_style(&style)
    }
}
