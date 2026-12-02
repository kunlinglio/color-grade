use std::collections::{HashMap, HashSet};

use anyhow::Context as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::project::{
    EdgeTarget, GeneratorMode, NodeId, NodeKind, Source, WorkflowDiff, WorkflowDiffPayload,
    WorkflowTopoChange,
};
use crate::ui::components::{Button, Icon, ResizeSensitive, Text};
use crate::ui::get_theme;
use crate::ui::main_window::panel_header;
use crate::ui::main_window::state::{self, EditState};

use super::NODES_PADDING;
use super::edge::Edge;
use super::hud::NodePosHud;
use super::node_card::{NodeCard, PortId};
use super::port::{DraggedEdge, InputAnchor, InputPort, OutputAnchor, OutputPort};

pub struct Nodes {
    edit_state: Entity<EditState>,
    state: NodesState,
    /// The graph's bounds in window coordinates
    bounds: Bounds<Pixels>,
    pos_hud: Entity<NodePosHud>,
    graph_input_port: Entity<OutputPort>,
    graph_output_port: Entity<InputPort>,
    /// Keyboard shortcuts for the graph (delete, ...) arrive here.
    focus_handle: FocusHandle,
}

enum NodesState {
    Inactive,
    Active {
        /// Cached node cards, to avoid query workflow and rebuild everything
        /// from scratch every render pass.
        node_cards: HashMap<NodeId, Entity<NodeCard>>,
        edge_cache: HashMap<(Source, NodeId, PortId), Entity<Edge>>,
        last_edge: Option<Entity<Edge>>,
    },
}

impl Nodes {
    pub fn new(cx: &mut Context<Self>, edit_state: Entity<EditState>) -> Self {
        cx.subscribe(
            &edit_state,
            |this, _edit_state, _event: &state::SessionChanged, cx| {
                this.sync(cx);
            },
        )
        .detach();
        cx.subscribe(
            &edit_state,
            |this, _edit_state, event: &state::SelectedNodeChanged, cx| {
                let state::SelectedNodeChanged {
                    previous,
                    current,
                    origin,
                } = event;
                let id = cx.entity_id();
                assert_eq!(
                    id, *origin,
                    "The selected node should only be changed by nodes"
                );
                let NodesState::Active { node_cards, .. } = &mut this.state else {
                    return;
                };
                if let Some(previous) = previous {
                    if let Some(card) = node_cards.get(previous) {
                        card.update(cx, |this, cx| {
                            this.set_select(false);
                            cx.notify();
                        })
                    }
                }
                if let Some(current) = current {
                    if let Some(card) = node_cards.get(current) {
                        card.update(cx, |this, cx| {
                            this.set_select(true);
                            cx.notify();
                        })
                    }
                }
            },
        )
        .detach();
        cx.subscribe(
            &edit_state,
            |_this, _edit_state, event: &state::NodePosChanged, cx| {
                let id = cx.entity_id();
                assert_eq!(
                    id, event.origin,
                    "The node position should only be changed by nodes"
                )
                // nothing to do, the node card will update its own select state
            },
        )
        .detach();
        cx.subscribe(
            &edit_state,
            |this, _edit_state, event: &state::WorkflowTopoChanged, cx| {
                assert_eq!(
                    cx.entity_id(),
                    event.origin,
                    "The workflow topology should only be changed by nodes"
                );
                this.sync(cx);
            },
        )
        .detach();
        let pos_hud = cx.new(|_cx| NodePosHud::new());
        let weak_this = cx.weak_entity();
        let graph_input_port =
            cx.new(|cx| OutputPort::new(OutputAnchor::GraphInput, weak_this.clone(), cx));
        let graph_output_port =
            cx.new(|cx| InputPort::new(InputAnchor::GraphOutput, weak_this.clone(), cx));
        Nodes {
            edit_state,
            state: NodesState::Inactive,
            bounds: Bounds::default(),
            pos_hud,
            graph_input_port,
            graph_output_port,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Move keyboard focus into the graph, so its shortcuts reach it.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle.focus(window, cx)
    }

    pub(super) fn port_drag_drop(
        &mut self,
        dragged: &DraggedEdge,
        to: EdgeTarget,
        cx: &mut Context<Self>,
    ) {
        match dragged {
            DraggedEdge::New(from) => {
                self.apply_topology(
                    "connect edge",
                    WorkflowTopoChange::AddEdge { from: *from, to },
                    cx,
                );
            }
            DraggedEdge::Lifted { from, old_to } => {
                self.apply_topology(
                    "move edge",
                    WorkflowTopoChange::ReconnectEdge {
                        old_from: *from,
                        old_to: *old_to,
                        new_from: *from,
                        new_to: to,
                    },
                    cx,
                );
            }
        }
    }

    pub(super) fn port_drag_drop_on_graph(
        &mut self,
        dragged: &DraggedEdge,
        cx: &mut Context<Self>,
    ) {
        let DraggedEdge::Lifted { from, old_to } = dragged else {
            return;
        };
        self.apply_topology(
            "delete edge",
            WorkflowTopoChange::DeleteEdge {
                from: *from,
                to: *old_to,
            },
            cx,
        );
    }

    fn apply_topology(&mut self, what: &str, change: WorkflowTopoChange, cx: &mut Context<Self>) {
        let diff = WorkflowDiff {
            payload: WorkflowDiffPayload::Topology(change),
        };
        let origin = cx.entity_id();
        if let Err(error) = self
            .edit_state
            .update(cx, |state, cx| state.update(diff, origin, cx))
        {
            warn!("Failed to {what}: {error:#}");
        }
    }

    pub(super) fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.edit_state.read(cx).get_selected_node() else {
            return;
        };
        let diff = WorkflowDiff {
            payload: WorkflowDiffPayload::Topology(WorkflowTopoChange::DeleteNode { id }),
        };
        let origin = cx.entity_id();
        let result = self
            .edit_state
            .update(cx, |state, cx| state.update(diff, origin, cx));
        if let Err(error) = result {
            warn!("Failed to delete node {id}: {error:#}");
            return;
        }
        // The node is gone, so nothing is left to select.
        self.edit_state
            .update(cx, |state, cx| state.select_node(None, origin, cx));
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let edit_state = self.edit_state.read(cx);
        let selected_node = edit_state.get_selected_node();
        match edit_state.get_workflow() {
            None => {
                self.state = NodesState::Inactive;
            }
            Some(workflow) => {
                let nodes: Vec<_> = workflow.nodes().iter().map(|node| node.clone()).collect();
                let output = workflow.output();
                if let NodesState::Inactive = &self.state {
                    self.state = NodesState::Active {
                        node_cards: HashMap::new(),
                        edge_cache: HashMap::new(),
                        last_edge: None,
                    };
                }
                let NodesState::Active {
                    node_cards,
                    edge_cache,
                    last_edge,
                } = &mut self.state
                else {
                    unreachable!("Inactive state must have been normalized above");
                };
                let mut outdated: HashSet<_> = node_cards.keys().copied().collect();
                let weak_this = cx.weak_entity();
                let graph_input = self.graph_input_port.clone();
                let graph_output = self.graph_output_port.downgrade();
                // update node cards
                for node in &nodes {
                    let id = node.node_id;
                    let selected = Some(id) == selected_node;
                    match node_cards.get_mut(&id) {
                        Some(card) => {
                            card.update(cx, |this, cx| {
                                this.sync(node, selected, cx);
                                cx.notify();
                            });
                            outdated.remove(&id);
                        }
                        None => {
                            let hud = self.pos_hud.downgrade();
                            let card = cx.new(|cx| {
                                NodeCard::new(
                                    node,
                                    self.edit_state.clone(),
                                    selected,
                                    hud,
                                    weak_this.clone(),
                                    cx,
                                )
                            });
                            node_cards.insert(id, card.clone());
                        }
                    };
                }
                for id in outdated {
                    node_cards.remove(&id);
                }
                // update edge cache
                let mut outdated: HashSet<_> = edge_cache.keys().copied().collect();
                for node in &nodes {
                    let id = node.node_id;
                    let card = node_cards.get(&id).expect("Node has update before");
                    let to_be_handled = match &node.kind {
                        NodeKind::Normal {
                            source: Some(source),
                            ..
                        } => {
                            let port = 0;
                            vec![(port, source)]
                        }
                        NodeKind::Merge { sources, .. } => sources
                            .iter()
                            .enumerate()
                            .flat_map(|(port, source)| {
                                let Some(source) = source else {
                                    return None;
                                };
                                Some((port, source))
                            })
                            .collect(),
                        _ => {
                            vec![]
                        }
                    };
                    for (port, source) in to_be_handled {
                        let from = match source {
                            Source::Input => graph_input.downgrade(),
                            Source::Node(id) => node_cards
                                .get(id)
                                .expect("Node has update before")
                                .read(cx)
                                .output()
                                .downgrade(),
                        };
                        let to = card.read(cx).inputs()[port].downgrade();
                        match edge_cache.get_mut(&(*source, id, port)) {
                            Some(edge) => {
                                edge.update(cx, |this, cx| {
                                    *this = Edge::new(cx, from, to);
                                    cx.notify();
                                });
                                outdated.remove(&(*source, id, port));
                            }
                            None => {
                                let edge = cx.new(|cx| Edge::new(cx, from, to));
                                edge_cache.insert((*source, id, port), edge);
                            }
                        }
                    }
                }
                for id in outdated {
                    edge_cache.remove(&id);
                }
                // handle last edge
                if let Some(output) = output {
                    let from = match &output {
                        Source::Input => graph_input.downgrade(),
                        Source::Node(id) => node_cards
                            .get(id)
                            .expect("Node has update before")
                            .read(cx)
                            .output()
                            .downgrade(),
                    };
                    let to = graph_output.clone();
                    match last_edge {
                        Some(edge) => {
                            edge.update(cx, |this, cx| {
                                *this = Edge::new(cx, from, to);
                                cx.notify();
                            });
                        }
                        None => {
                            let edge = cx.new(|cx| Edge::new(cx, from, to));
                            *last_edge = Some(edge)
                        }
                    }
                } else {
                    *last_edge = None;
                }
                // Tell each input port which edge lands on it.
                for node in &nodes {
                    let Some(card) = node_cards.get(&node.node_id) else {
                        continue;
                    };
                    let sources: Vec<Option<Source>> = match &node.kind {
                        NodeKind::Normal { source, .. } => vec![*source],
                        NodeKind::Merge { sources, .. } => sources.clone(),
                        NodeKind::Generator { .. } => vec![],
                    };
                    for (port, source) in sources.into_iter().enumerate() {
                        let edge = source.and_then(|source| {
                            edge_cache
                                .get(&(source, node.node_id, port))
                                .map(|edge| (source, edge.downgrade()))
                        });
                        card.update(cx, |card, cx| card.set_input_edge(port, edge, cx));
                    }
                }
                let output_edge =
                    output.and_then(|from| last_edge.as_ref().map(|e| (from, e.downgrade())));
                self.graph_output_port
                    .update(cx, |port, cx| port.set_edge(output_edge, cx));
            }
        };
        cx.notify();
    }

    pub(super) fn size(&self) -> (f32, f32) {
        (
            f32::from(self.bounds.size.width),
            f32::from(self.bounds.size.height),
        )
    }

    fn add_generator(&mut self, cx: &mut Context<Self>) {
        let (width, height) = self.size();
        let pos = (
            (width / 2. - 60.).max(NODES_PADDING),
            (height / 2. - 30.).max(NODES_PADDING),
        );
        let diff = WorkflowDiff {
            payload: WorkflowDiffPayload::Topology(WorkflowTopoChange::AddGenerator {
                pos,
                mode: GeneratorMode::default(),
            }),
        };
        let origin = cx.entity_id();
        if let Err(error) = self
            .edit_state
            .update(cx, |state, cx| state.update(diff, origin, cx))
        {
            warn!("Failed to add generator: {error:#}");
            return;
        }
    }

    pub(super) fn input_anchor(&self) -> Point<Pixels> {
        point(
            px(NODES_PADDING),
            px(f32::from(self.bounds.size.height) / 2.),
        )
    }

    pub(super) fn output_anchor(&self) -> Point<Pixels> {
        point(
            px(f32::from(self.bounds.size.width) - NODES_PADDING),
            px(f32::from(self.bounds.size.height) / 2.),
        )
    }
}

impl Render for Nodes {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let this = cx.weak_entity();
        div()
            .v_flex()
            .size_full()
            .p_1()
            .child(
                panel_header().child(Text::new("Nodes").title()).child(
                    Button::new("add-generator")
                        .normal()
                        .child(Icon::new(IconName::Plus).text_color(theme.colors.text.secondary))
                        .on_click(cx.listener(|this, _event, _window, cx| {
                            this.add_generator(cx);
                        })),
                ),
            )
            .child(
                ResizeSensitive::new()
                    .flex_1()
                    .on_resize(move |bounds, _window, app| {
                        log_if_err!(
                            this.update(app, |this, _cx| {
                                this.bounds = bounds;
                            })
                            .context("Failed to update Nodes panel bounds")
                        );
                    })
                    .child(match &self.state {
                        NodesState::Inactive => div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Text::new("Select a Media to active nodes").content())
                            .into_any_element(),
                        NodesState::Active {
                            node_cards,
                            edge_cache,
                            last_edge,
                        } => div()
                            .id("nodes-container")
                            .key_context("Nodes")
                            .track_focus(&self.focus_handle)
                            .relative()
                            .size_full()
                            .overflow_hidden()
                            .children(edge_cache.values().cloned())
                            .children(last_edge.iter().cloned())
                            .children(node_cards.values().cloned())
                            .children(
                                node_cards
                                    .values()
                                    .flat_map(|card| card.read(cx).inputs().to_vec()),
                            )
                            .children(
                                node_cards
                                    .values()
                                    .map(|card| card.read(cx).output().clone()),
                            )
                            .child(self.graph_input_port.clone())
                            .child(self.graph_output_port.clone())
                            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                                match event.keystroke.key.as_str() {
                                    "delete" | "backspace" => this.delete_selected(cx),
                                    _ => {}
                                }
                            }))
                            .on_drop(cx.listener(|this, dragged: &DraggedEdge, _window, cx| {
                                this.port_drag_drop_on_graph(dragged, cx)
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _event, window, cx| {
                                    this.focus(window, cx);
                                    let id = cx.entity_id();
                                    this.edit_state
                                        .update(cx, |state, cx| state.select_node(None, id, cx));
                                }),
                            )
                            .into_any_element(),
                    }),
            )
            .child(self.pos_hud.clone())
    }
}
