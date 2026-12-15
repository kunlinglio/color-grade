use gpui_kit::prelude::*;
use gpui_kit::*;

use color_grade_core::project::{EdgeTarget, Source};
use crate::{Theme, get_theme};

use super::Nodes;
use super::edge::{Edge, EdgeGhost};
use super::node_card::{NodeCard, PortId};

pub(super) const PORT_SIZE: f32 = 5.;

#[derive(Clone, Copy)]
pub(super) enum DraggedEdge {
    New(Source),
    Lifted { from: Source, old_to: EdgeTarget },
}

pub(super) enum InputAnchor {
    Card(WeakEntity<NodeCard>, PortId),
    GraphOutput,
}

pub(super) struct InputPort {
    anchor: InputAnchor,
    edge: Option<(Source, WeakEntity<Edge>)>,
    father: WeakEntity<Nodes>,

    _listen_node_card_sub: Option<Subscription>,
}

impl InputPort {
    pub(super) fn new(
        anchor: InputAnchor,
        father: WeakEntity<Nodes>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = match &anchor {
            InputAnchor::Card(card, _) => {
                if let Some(card) = &card.upgrade() {
                    Some(cx.observe(card, |_this, _new, cx| cx.notify()))
                } else {
                    None
                }
            }
            InputAnchor::GraphOutput => {
                if let Some(graph) = &father.upgrade() {
                    Some(cx.observe(graph, |_this, _new, cx| cx.notify()))
                } else {
                    None
                }
            }
        };
        Self {
            anchor,
            edge: None,
            father,
            _listen_node_card_sub: subscription,
        }
    }

    pub(super) fn set_edge(
        &mut self,
        edge: Option<(Source, WeakEntity<Edge>)>,
        cx: &mut Context<Self>,
    ) {
        self.edge = edge;
        cx.notify();
    }

    pub(super) fn position(&self, cx: &App) -> Option<Point<Pixels>> {
        match &self.anchor {
            InputAnchor::Card(card, port) => {
                Some(card.upgrade()?.read(cx).input_anchor(*port, false))
            }
            InputAnchor::GraphOutput => Some(self.father.upgrade()?.read(cx).output_anchor()),
        }
    }

    fn target(&self, cx: &App) -> Option<EdgeTarget> {
        match &self.anchor {
            InputAnchor::Card(card, port) => {
                Some(EdgeTarget::Node(card.upgrade()?.read(cx).id(), *port))
            }
            InputAnchor::GraphOutput => Some(EdgeTarget::Output),
        }
    }
}

impl Render for InputPort {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let Some(center) = self.position(cx) else {
            return div().into_any_element();
        };
        let Some(target) = self.target(cx) else {
            return div().into_any_element();
        };
        let hover_bg: Hsla = theme.colors.accent.into();
        let graph = self.father.clone();

        let lifted = self.edge.clone().and_then(|(from, edge)| {
            let from_port = edge.upgrade()?.read(cx).from_port();
            Some((
                DraggedEdge::Lifted {
                    from,
                    old_to: target,
                },
                edge,
                from_port,
            ))
        });

        port_dot(format!("port-in-{target:?}"), center, &theme)
            .drag_over::<DraggedEdge>(move |style, _: &DraggedEdge, _window, _cx| {
                style.bg(hover_bg)
            })
            .when_some(lifted, |port, (dragged, edge, from_port)| {
                let graph = graph.clone();
                port.on_drag(
                    dragged,
                    move |_: &DraggedEdge, cursor_offset, _window, cx| {
                        let _ = edge.update(cx, |edge, cx| edge.hide(cx));
                        cx.new(|cx| {
                            EdgeGhost::new(
                                from_port.clone(),
                                Some(edge.clone()),
                                cursor_offset,
                                graph.clone(),
                                cx,
                            )
                        })
                    },
                )
            })
            .on_drop(move |dragged: &DraggedEdge, _window, cx| {
                let _ = graph.update(cx, |nodes, cx| nodes.port_drag_drop(dragged, target, cx));
            })
            .into_any_element()
    }
}

pub(super) enum OutputAnchor {
    Card(WeakEntity<NodeCard>),
    GraphInput,
}

pub(super) struct OutputPort {
    anchor: OutputAnchor,
    father: WeakEntity<Nodes>,

    _listen_node_card_sub: Option<Subscription>,
}

impl OutputPort {
    pub(super) fn new(
        anchor: OutputAnchor,
        father: WeakEntity<Nodes>,
        cx: &mut Context<Self>,
    ) -> Self {
        let _listen_node_card_sub = match &anchor {
            OutputAnchor::Card(card) => {
                if let Some(card) = &card.upgrade() {
                    Some(cx.observe(card, |_this, _new, cx| cx.notify()))
                } else {
                    None
                }
            }
            OutputAnchor::GraphInput => {
                if let Some(graph) = &father.upgrade() {
                    Some(cx.observe(graph, |_this, _new, cx| cx.notify()))
                } else {
                    None
                }
            }
        };
        Self {
            anchor,
            father,
            _listen_node_card_sub,
        }
    }

    pub(super) fn position(&self, cx: &App) -> Option<Point<Pixels>> {
        match &self.anchor {
            OutputAnchor::Card(card) => Some(card.upgrade()?.read(cx).output_anchor(false)),
            OutputAnchor::GraphInput => Some(self.father.upgrade()?.read(cx).input_anchor()),
        }
    }

    fn source(&self, cx: &App) -> Option<Source> {
        match &self.anchor {
            OutputAnchor::Card(card) => Some(Source::Node(card.upgrade()?.read(cx).id())),
            OutputAnchor::GraphInput => Some(Source::Input),
        }
    }
}

impl Render for OutputPort {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let Some(center) = self.position(cx) else {
            return div().into_any_element();
        };
        let Some(from) = self.source(cx) else {
            return div().into_any_element();
        };
        let graph = self.father.clone();
        let this = cx.weak_entity();

        port_dot(format!("port-out-{from:?}"), center, &theme)
            .on_drag(
                DraggedEdge::New(from),
                move |_: &DraggedEdge, cursor_offset, _window, cx| {
                    cx.new(|cx| {
                        EdgeGhost::new(this.clone(), None, cursor_offset, graph.clone(), cx)
                    })
                },
            )
            .into_any_element()
    }
}

fn port_dot(id: impl Into<ElementId>, center: Point<Pixels>, theme: &Theme) -> Stateful<Div> {
    let hover_bg: Hsla = theme.colors.accent.into();
    div()
        .id(id)
        .absolute()
        .left(center.x - px(PORT_SIZE / 2.))
        .top(center.y - px(PORT_SIZE / 2.))
        .size(px(PORT_SIZE))
        .rounded_full()
        .bg(theme.colors.background.inverse)
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg))
        // The graph behind the port must not see the press.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
