use gpui::*;
use gpui_base::StyledExt;

#[derive(IntoElement)]
pub struct CardGrid {
    card_size: Size<Pixels>,
    width: Pixels,
    gap: Pixels,
    children: Vec<AnyElement>,
    style: StyleRefinement,
}

impl CardGrid {
    pub fn new() -> Self {
        Self {
            card_size: size(px(0.), px(0.)),
            width: px(0.),
            gap: px(0.),
            children: Vec::new(),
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
}

impl Default for CardGrid {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for CardGrid {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for CardGrid {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for CardGrid {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let Self {
            card_size,
            width,
            gap,
            children,
            style,
        } = self;

        let card_w = f32::from(card_size.width).max(1.0);
        let card_h = f32::from(card_size.height);
        let container_w = f32::from(width).max(0.0);
        let min_gap = f32::from(gap).max(0.0);
        let cols = (((container_w + min_gap) / (card_w + min_gap)).floor() as usize).max(1);

        let leftover = (container_w - cols as f32 * card_w).max(0.0);
        let edge_padding = leftover / (2.0 * cols as f32);
        let horizontal_gap = edge_padding * 2.0;

        let mut iter = children.into_iter();
        let mut rows = Vec::new();
        loop {
            let row: Vec<AnyElement> = iter.by_ref().take(cols).collect();
            if row.is_empty() {
                break;
            }
            let row = div()
                .flex()
                .flex_none()
                .items_start()
                .h(px(card_h))
                .gap(px(horizontal_gap))
                .children(row)
                .into_any_element();
            rows.push(row);
        }

        div()
            .v_flex()
            .items_start()
            .w(px(container_w))
            .px(px(edge_padding))
            .gap(px(min_gap))
            .overflow_hidden()
            .children(rows)
            .refine_style(&style)
    }
}
