use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::ui::get_theme;

use super::Nodes;
use super::port::{InputPort, OutputPort};

pub(super) struct Edge {
    from: WeakEntity<OutputPort>,
    to: WeakEntity<InputPort>,
    /// Hidden while the edge is being dragged away from its input;
    /// the drag ghost stands in for it.
    hidden: bool,
    _subscriptions: Vec<Subscription>,
}

impl Edge {
    pub(super) fn new(
        cx: &mut Context<Self>,
        from: WeakEntity<OutputPort>,
        to: WeakEntity<InputPort>,
    ) -> Self {
        let mut _subscriptions = Vec::new();
        if let Some(port) = from.upgrade() {
            _subscriptions.push(cx.observe(&port, |_, _, cx| cx.notify()));
        }
        if let Some(port) = to.upgrade() {
            _subscriptions.push(cx.observe(&port, |_, _, cx| cx.notify()));
        }
        Self {
            from,
            to,
            _subscriptions,
            hidden: false,
        }
    }

    pub(super) fn hide(&mut self, cx: &mut Context<Self>) {
        self.hidden = true;
        cx.notify();
    }

    pub(super) fn show(&mut self, cx: &mut Context<Self>) {
        self.hidden = false;
        cx.notify();
    }

    pub(super) fn from_port(&self) -> WeakEntity<OutputPort> {
        self.from.clone()
    }

    /// Returns (from, to) in nodes coordinate
    fn anchors(&self, cx: &App) -> Option<(Point<Pixels>, Point<Pixels>)> {
        let from = self.from.upgrade()?.read(cx).position(cx)?;
        let to = self.to.upgrade()?.read(cx).position(cx)?;
        Some((from, to))
    }
}

impl Render for Edge {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.hidden {
            return div();
        }
        let Some((from, to)) = self.anchors(cx) else {
            warn!("Edge failed to query from and to point, skip render");
            return div();
        };

        let theme = get_theme(cx);

        let fx = f32::from(from.x);
        let fy = f32::from(from.y);
        let tx = f32::from(to.x);
        let ty = f32::from(to.y);

        let left = fx.min(tx);
        let top = fy.min(ty);
        let width = (tx - fx).abs().max(1.0);
        let height = (ty - fy).abs().max(1.0);
        let color = theme.colors.text.secondary;

        div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .child(
                canvas(
                    |_bounds, _window, _cx| (),
                    move |bounds, _, window, _cx| {
                        let from = point(
                            px(fx - left) + bounds.origin.x,
                            px(fy - top) + bounds.origin.y,
                        );
                        let to = point(
                            px(tx - left) + bounds.origin.x,
                            px(ty - top) + bounds.origin.y,
                        );

                        let mut builder = PathBuilder::stroke(px(2.));
                        builder.move_to(from);
                        builder.line_to(to);
                        if let Ok(path) = builder.build() {
                            window.paint_path(path, color);
                        }
                    },
                )
                .size_full(),
            )
    }
}

/// The drag ghost of an edge being pulled out of a port.
pub(super) struct EdgeGhost {
    from: WeakEntity<OutputPort>,
    /// The edge lifted off its input for this drag.
    /// It is hidden while the ghost lives.
    lifted: Option<WeakEntity<Edge>>,
    cursor_offset: Point<Pixels>,
    graph: WeakEntity<Nodes>,
}

impl EdgeGhost {
    pub(super) fn new(
        from: WeakEntity<OutputPort>,
        lifted: Option<WeakEntity<Edge>>,
        cursor_offset: Point<Pixels>,
        graph: WeakEntity<Nodes>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| {
            if let Some(edge) = this.lifted.as_ref().and_then(WeakEntity::upgrade) {
                edge.update(cx, |edge, cx| edge.show(cx));
            }
        })
        .detach();
        Self {
            from,
            lifted,
            cursor_offset,
            graph,
        }
    }
}

impl Render for EdgeGhost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let color: Hsla = theme.colors.accent.into();
        let cursor_offset = self.cursor_offset;
        let from = self.from.upgrade();
        let graph = self.graph.upgrade();
        canvas(
            |_bounds, _window, _cx| {},
            move |own_bounds, _, window, cx| {
                let Some(graph) = graph.as_ref() else {
                    return;
                };
                let graph = graph.read(cx);
                let Some(start) = from.as_ref().and_then(|port| port.read(cx).position(cx)) else {
                    return;
                };
                let cursor = clamp_point(own_bounds.origin + cursor_offset, graph.bounds());
                let mut builder = PathBuilder::stroke(px(2.));
                builder.move_to(start + graph.bounds().origin);
                builder.line_to(cursor);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            },
        )
        .into_any_element()
    }
}

fn clamp_point(position: Point<Pixels>, bounds: Bounds<Pixels>) -> Point<Pixels> {
    point(
        position.x.clamp(bounds.left(), bounds.right()),
        position.y.clamp(bounds.top(), bounds.bottom()),
    )
}
