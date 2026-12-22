use gpui::*;
use gpui_base::StyledExt;

#[derive(IntoElement)]
pub struct CardGrid {
    id: ElementId,
    card_size: Size<Pixels>,
    width: Pixels,
    gap: Pixels,
    item_count: usize,
    scroll_handle: UniformListScrollHandle,
    render_item: Box<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>,
    style: StyleRefinement,
}

impl CardGrid {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            card_size: size(px(0.), px(0.)),
            width: px(0.),
            gap: px(0.),
            item_count: 0,
            scroll_handle: UniformListScrollHandle::new(),
            render_item: Box::new(|_, _, _| div().into_any_element()),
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

    pub fn min_gap(mut self, gap: Pixels) -> Self {
        self.gap = gap;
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

    pub fn content_height(
        card_size: Size<Pixels>,
        gap: Pixels,
        width: Pixels,
        item_count: usize,
    ) -> Pixels {
        let card_w = f32::from(card_size.width).max(1.0);
        let container_w = f32::from(width).max(0.0);
        let gap = f32::from(gap).max(0.0);

        let cols = (((container_w + gap) / (card_w + gap)).floor() as usize).max(1);
        let row_count = item_count.div_ceil(cols);
        let card_h = f32::from(card_size.height).max(0.0);
        let min_gap = f32::from(gap).max(0.0);
        px((card_h + min_gap) * row_count as f32)
    }
}

impl Styled for CardGrid {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for CardGrid {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            card_size,
            width,
            gap,
            item_count,
            scroll_handle,
            render_item,
            style,
        } = self;

        let card_w = f32::from(card_size.width).max(1.0);
        let card_h = f32::from(card_size.height).max(0.0);
        let container_w = f32::from(width).max(0.0);
        let gap = f32::from(gap).max(0.0);
        let cols = (((container_w + gap) / (card_w + gap)).floor() as usize).max(1);

        let leftover = (container_w - cols as f32 * card_w).max(0.0);
        let edge_padding = leftover / (2.0 * cols as f32);
        let horizontal_gap = edge_padding * 2.0;

        let row_count = item_count.div_ceil(cols);
        let row_height = card_h + gap;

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
        .refine_style(&style)
    }
}
