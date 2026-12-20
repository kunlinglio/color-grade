use std::collections::{HashMap, HashSet};

use anyhow::Context as _;
use gpui::prelude::*;
use gpui::*;
use gpui_base::StyledExt;

use crate::assets::AppIcon;
use crate::components::{Button, Icon, ResizeSensitive, Text};
use crate::main_window::editor::{self, Editor};
use crate::main_window::panel_header;
use color_grade_core::project::{
    EdgeTarget, GeneratorNodeKind, NodeId, NodeKind, Source, WorkflowDiff, WorkflowTopoDiff,
};

use super::NODES_PADDING;
use super::edge::Edge;
use super::hud::NodePosHud;
use super::node_card::{NodeCard, PortId};
use super::port::{DraggedEdge, InputAnchor, InputPort, OutputAnchor, OutputPort};

pub struct Nodes {
    state: NodesState,
    /// The graph's bounds in window coordinates
    bounds: Bounds<Pixels>,
    /// Keyboard shortcuts for the graph (delete, ...) arrive here.
    focus_handle: FocusHandle,
}

enum NodesState {
    Inactive,
    Active {
        editor: Entity<Editor>,

        _listen_select_change: Subscription,
        _listen_topo_change: Subscription,
        _listen_node_pos_change: Subscription,

        cache: WorkFlowCache,
    },
}

/// Cached node cards, to avoid query workflow and rebuild everything
/// from scratch every render pass.
struct WorkFlowCache {
    node_cards: HashMap<NodeId, Entity<NodeCard>>,
    edge_cache: HashMap<(Source, NodeId, PortId), Entity<Edge>>,
    last_edge: Option<Entity<Edge>>,
    graph_input_port: Entity<OutputPort>,
    graph_output_port: Entity<InputPort>,
    pos_hud: Entity<NodePosHud>,
}

impl WorkFlowCache {
    fn new_empty(cx: &mut Context<Nodes>) -> Self {
        let weak_father = cx.weak_entity();
        let graph_input_port =
            cx.new(|cx| OutputPort::new(OutputAnchor::GraphInput, weak_father.clone(), cx));
        let graph_output_port =
            cx.new(|cx| InputPort::new(InputAnchor::GraphOutput, weak_father.clone(), cx));
        let pos_hud = cx.new(|_cx| NodePosHud::new());
        Self {
            node_cards: HashMap::new(),
            edge_cache: HashMap::new(),
            last_edge: None,
            graph_input_port,
            graph_output_port,
            pos_hud,
        }
    }
    fn sync(&mut self, editor: &Entity<Editor>, cx: &mut Context<Nodes>) {
        let editor_ref = editor.read(cx);
        let selected_node = editor_ref.get_selected_node();
        let workflow = editor_ref.get_workflow();
        let nodes: Vec<_> = workflow.nodes().iter().map(|node| node.clone()).collect();
        let output = workflow.output();
        let WorkFlowCache {
            node_cards,
            edge_cache,
            last_edge,
            graph_input_port,
            graph_output_port,
            pos_hud,
        } = self;
        let mut outdated: HashSet<_> = node_cards.keys().copied().collect();
        let weak_father = cx.weak_entity();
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
                    let card = cx.new(|cx| {
                        NodeCard::new(
                            node,
                            editor.clone(),
                            selected,
                            pos_hud.downgrade(),
                            weak_father.clone(),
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
                    Source::Input => graph_input_port.downgrade(),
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
                Source::Input => graph_input_port.downgrade(),
                Source::Node(id) => node_cards
                    .get(id)
                    .expect("Node has update before")
                    .read(cx)
                    .output()
                    .downgrade(),
            };
            let to = graph_output_port.downgrade();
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
        let output_edge = output.and_then(|from| last_edge.as_ref().map(|e| (from, e.downgrade())));
        graph_output_port.update(cx, |port, cx| port.set_edge(output_edge, cx));
        cx.notify();
    }
}

impl Nodes {
    pub fn new_empty(cx: &mut Context<Self>) -> Self {
        Nodes {
            state: NodesState::Inactive,
            bounds: Bounds::default(),
            focus_handle: cx.focus_handle(),
        }
    }

    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        self.state = NodesState::Inactive;
        cx.notify();
    }

    pub fn open(&mut self, editor: Entity<Editor>, cx: &mut Context<Self>) {
        let _listen_select_change = cx.subscribe(
            &editor,
            |this, _editor, event: &editor::SelectedNodeChanged, cx| {
                let editor::SelectedNodeChanged {
                    previous,
                    current,
                    origin,
                } = event;
                let id = cx.entity_id();
                assert_eq!(
                    id, *origin,
                    "The selected node should only be changed by nodes"
                );
                let NodesState::Active {
                    cache: WorkFlowCache { node_cards, .. },
                    ..
                } = &mut this.state
                else {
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
        );
        let _listen_node_pos_change = cx.subscribe(
            &editor,
            |_this, _editor, event: &editor::NodePosChanged, cx| {
                let id = cx.entity_id();
                assert_eq!(
                    id, event.origin,
                    "The node position should only be changed by nodes"
                )
                // nothing to do, the node card will update its own select state
            },
        );
        let _listen_topo_change = cx.subscribe(
            &editor,
            |this, _editor, event: &editor::WorkflowTopoChanged, cx| {
                assert_eq!(
                    cx.entity_id(),
                    event.origin,
                    "The workflow topology should only be changed by nodes"
                );
                let NodesState::Active { editor, cache, .. } = &mut this.state else {
                    unreachable!();
                };
                cache.sync(editor, cx);
            },
        );
        let mut cache = WorkFlowCache::new_empty(cx);
        cache.sync(&editor, cx);
        self.state = NodesState::Active {
            editor,
            _listen_select_change,
            _listen_topo_change,
            _listen_node_pos_change,
            cache,
        };
        cx.notify();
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
                    WorkflowTopoDiff::AddEdge { from: *from, to },
                    cx,
                );
            }
            DraggedEdge::Lifted { from, old_to } => {
                self.apply_topology(
                    "move edge",
                    WorkflowTopoDiff::ReconnectEdge {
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
            WorkflowTopoDiff::DeleteEdge {
                from: *from,
                to: *old_to,
            },
            cx,
        );
    }

    fn apply_topology(&mut self, what: &str, change: WorkflowTopoDiff, cx: &mut Context<Self>) {
        let diff = WorkflowDiff::Topology(change);
        let origin = cx.entity_id();
        let NodesState::Active { editor, .. } = &mut self.state else {
            warn!("Failed to {what}: Nodes is not in active state");
            return;
        };
        if let Err(error) = editor.update(cx, |state, cx| state.update(diff, origin, cx)) {
            warn!("Failed to {what}: {error:#}");
        }
    }

    pub(super) fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let NodesState::Active { editor, .. } = &mut self.state else {
            warn!("Failed to delete selected node: Nodes is not in active state");
            return;
        };
        let Some(id) = editor.read(cx).get_selected_node() else {
            return;
        };
        let diff = WorkflowDiff::Topology(WorkflowTopoDiff::DeleteNode { id });
        let origin = cx.entity_id();
        let result = editor.update(cx, |state, cx| state.update(diff, origin, cx));
        if let Err(error) = result {
            warn!("Failed to delete node {id}: {error:#}");
            return;
        }
        // The node is gone, so nothing is left to select.
        editor.update(cx, |state, cx| state.select_node(None, origin, cx));
    }

    pub(super) fn size(&self) -> (f32, f32) {
        (
            f32::from(self.bounds.size.width),
            f32::from(self.bounds.size.height),
        )
    }

    fn add_generator(&mut self, cx: &mut Context<Self>) {
        let NodesState::Active { editor, .. } = &self.state else {
            warn!("Failed to add generator node: Nodes is not in active state");
            return;
        };
        let (width, height) = self.size();
        let pos = (
            (width / 2. - 60.).max(NODES_PADDING),
            (height / 2. - 30.).max(NODES_PADDING),
        );
        let diff = WorkflowDiff::Topology(WorkflowTopoDiff::AddGenerator {
            pos,
            mode: GeneratorNodeKind::default(),
        });
        let origin = cx.entity_id();
        if let Err(error) = editor.update(cx, |state, cx| state.update(diff, origin, cx)) {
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
        let this = cx.weak_entity();
        div()
            .v_flex()
            .size_full()
            .child(
                panel_header()
                    .pb_0() // Override bottom padding to avoid too wide gap between header and node graph
                    .child(Text::new("Nodes").title())
                    .child(
                        Button::new("add-generator")
                            .normal()
                            .p_1()
                            .tooltip("Add generator node")
                            .child(Icon::new(AppIcon::Plus))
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
                            cache:
                                WorkFlowCache {
                                    node_cards,
                                    edge_cache,
                                    last_edge,
                                    graph_input_port,
                                    graph_output_port,
                                    pos_hud,
                                    ..
                                },
                            ..
                        } => div()
                            .id("nodes-container")
                            .key_context("Nodes")
                            .track_focus(&self.focus_handle)
                            .relative()
                            .size_full()
                            .overflow_hidden()
                            .child(pos_hud.clone())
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
                            .child(graph_input_port.clone())
                            .child(graph_output_port.clone())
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
                                    let NodesState::Active { editor, .. } = &mut this.state else {
                                        return;
                                    };
                                    let id = cx.entity_id();
                                    editor.update(cx, |state, cx| state.select_node(None, id, cx));
                                }),
                            )
                            .into_any_element(),
                    }),
            )
    }
}
