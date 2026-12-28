use gpui::*;
use gpui_base::StyledExt;

use crate::theme::get_theme;

#[derive(IntoElement)]
pub struct Sparkline {
    values: Vec<f32>,
    capacity: Option<usize>,
    style: StyleRefinement,
}

impl Sparkline {
    pub fn new(values: impl Into<Vec<f32>>) -> Self {
        Self {
            values: values.into(),
            capacity: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn capacity(mut self, capacity: usize) -> Self {
        self.capacity = Some(capacity);
        self
    }
}

impl Styled for Sparkline {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Sparkline {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = get_theme(cx);
        let line_color: Hsla = theme.colors.accent.into();
        let fill_color = line_color.opacity(0.25);
        let Self {
            values,
            capacity,
            style,
        } = self;
        let capacity = capacity.unwrap_or(values.len()).max(2);

        canvas(
            |_, _, _| (),
            move |bounds, _, window, _cx| {
                let values = if values.len() > capacity {
                    &values[values.len() - capacity..]
                } else {
                    &values[..]
                };
                if values.is_empty() {
                    return;
                }
                let max = values.iter().copied().fold(0.0_f32, f32::max);
                let max = if max.is_finite() && max > 0.0 {
                    max
                } else {
                    1.0
                };
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                let step = (w - 2.0) / (capacity - 1) as f32;
                let to_px =
                    |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
                let points: Vec<Point<Pixels>> = values
                    .iter()
                    .enumerate()
                    .map(|(i, value)| {
                        let age = (values.len() - 1 - i) as f32;
                        let ratio = (*value / max).clamp(0.0, 1.0);
                        let y = 1.0 + (h - 2.0) * (1.0 - ratio);
                        to_px(w - 1.0 - step * age, y)
                    })
                    .collect();

                let bottom = to_px(0.0, h - 1.0).y;
                if points.len() >= 2 {
                    let mut area = Vec::with_capacity(points.len() + 2);
                    area.push(point(points[0].x, bottom));
                    area.extend(points.iter().copied());
                    area.push(point(points[points.len() - 1].x, bottom));
                    let mut fill_path = PathBuilder::fill();
                    fill_path.add_polygon(&area, true);
                    if let Ok(path) = fill_path.build() {
                        window.paint_path(path, fill_color);
                    }

                    let mut line = PathBuilder::stroke(px(1.5));
                    line.move_to(points[0]);
                    for pt in &points[1..] {
                        line.line_to(*pt);
                    }
                    if let Ok(path) = line.build() {
                        window.paint_path(path, line_color);
                    }
                } else {
                    let p = points[0];
                    window.paint_quad(fill(
                        Bounds::new(point(p.x - px(1.5), p.y - px(1.5)), size(px(3.), px(3.))),
                        line_color,
                    ));
                }
            },
        )
        .refine_style(&style)
    }
}
