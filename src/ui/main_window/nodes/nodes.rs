use std::collections::{HashMap, HashSet};

use anyhow::Context as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::project::{
    GeneratorMode, NodeId, NodeKind, Source, WorkflowDiff, WorkflowDiffPayload, WorkflowTopoChange,
};
use crate::ui::components::{Button, Icon, ResizeSensitive, Text};
use crate::ui::get_theme;
use crate::ui::main_window::panel_header;
use crate::ui::main_window::state::{self, EditState};

use super::NODES_PADDING;
use super::edge::{Edge, EdgeTo};
use super::hud::NodePosHud;
use super::node_card::{NodeCard, PortId, render_port};

pub struct Nodes {
    edit_state: Entity<EditState>,
    state: NodesState,
    size: (f32, f32),
    pos_hud: Entity<NodePosHud>,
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
        Nodes {
            edit_state,
            state: NodesState::Inactive,
            size: (0., 0.),
            pos_hud,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Move keyboard focus into the graph, so its shortcuts reach it.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle.focus(window, cx)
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
                // update node cards
                for node in &nodes {
                    let id = node.node_id;
                    let selected = Some(id) == selected_node;
                    match node_cards.get_mut(&id) {
                        Some(card) => {
                            card.update(cx, |this, cx| {
                                this.sync(node, selected);
                                cx.notify();
                            });
                            outdated.remove(&id);
                        }
                        None => {
                            let hud = self.pos_hud.downgrade();
                            let card = cx.new(|_cx| {
                                NodeCard::new(
                                    &node,
                                    self.edit_state.clone(),
                                    selected,
                                    hud,
                                    weak_this.clone(),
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
                        let to_node = node_cards
                            .get(&id)
                            .expect("Node has update before")
                            .downgrade();
                        let to = EdgeTo::Node(port, to_node);
                        match edge_cache.get_mut(&(*source, id, port)) {
                            Some(edge) => {
                                edge.update(cx, |this, cx| {
                                    *this =
                                        Edge::new(cx, source, node_cards, to, weak_this.clone());
                                    cx.notify();
                                });
                                outdated.remove(&(*source, id, port));
                            }
                            None => {
                                let edge = cx.new(|cx| {
                                    Edge::new(cx, source, node_cards, to, weak_this.clone())
                                });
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
                    let to = EdgeTo::Output;
                    match last_edge {
                        Some(edge) => {
                            edge.update(cx, |this, cx| {
                                *this = Edge::new(cx, &output, node_cards, to, weak_this.clone());
                                cx.notify();
                            });
                        }
                        None => {
                            let edge = cx.new(|cx| {
                                Edge::new(cx, &output, node_cards, to, weak_this.clone())
                            });
                            *last_edge = Some(edge)
                        }
                    }
                } else {
                    *last_edge = None;
                }
            }
        };
        cx.notify();
    }

    pub(super) fn size(&self) -> (f32, f32) {
        self.size
    }

    fn add_generator(&mut self, cx: &mut Context<Self>) {
        let pos = (
            (self.size.0 / 2. - 60.).max(NODES_PADDING),
            (self.size.1 / 2. - 30.).max(NODES_PADDING),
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
        point(px(NODES_PADDING), px(self.size.1 / 2.))
    }

    pub(super) fn output_anchor(&self) -> Point<Pixels> {
        point(px(self.size.0 - NODES_PADDING), px(self.size.1 / 2.))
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
                                let width = f32::from(bounds.size.width);
                                let height = f32::from(bounds.size.height);
                                this.size = (width, height);
                            })
                            .context("Failed to update Nodes panel size")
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
                            .child(render_port(self.input_anchor(), &theme))
                            .child(render_port(self.output_anchor(), &theme))
                            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                                match event.keystroke.key.as_str() {
                                    "delete" | "backspace" => this.delete_selected(cx),
                                    _ => {}
                                }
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
