use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::project::{
    Node, NodeId, NodeKind, Source, WorkflowDiff, WorkflowDiffPayload, WorkflowTopoChange,
};
use crate::ui::components::{Button, Icon, Outline, Text};
use crate::ui::get_theme;
use crate::ui::main_window::state::EditState;

use super::edge::Edge;
use super::hud::{NodePosHud, PosInfo};
use super::port::{InputAnchor, InputPort, OutputAnchor, OutputPort};
use super::{NODES_PADDING, Nodes};

const NODE_ADD_GAP: f32 = 32.;

pub(super) type PortId = usize;

pub(super) struct NodeCard {
    id: NodeId,
    father: WeakEntity<Nodes>,
    selected: bool,
    pos: (f32, f32),
    kind: NodeCardKind,
    /// Used to notify select and pos changed
    edit_state: Entity<EditState>,
    /// States to support drag
    drag: DragState,
    /// Weak ref to Hud for update
    pos_hud: WeakEntity<NodePosHud>,
    output_port: Entity<OutputPort>,
    /// The add-node buttons sit outside the card, so a group hover on the card
    /// cannot keep them visible. Track the card and each button separately.
    card_hovered: bool,
    serial_hovered: bool,
    parallel_hovered: bool,
}

enum DragState {
    Empty,
    Dragging {
        start_pos: (f32, f32),
        start_cursor: Point<Pixels>,
    },
}

enum NodeCardKind {
    Normal { input: Entity<InputPort> },
    Merge { inputs: Vec<Entity<InputPort>> },
    Generator {},
}

impl NodeCardKind {
    fn of(
        node: &Node,
        this: WeakEntity<NodeCard>,
        father: WeakEntity<Nodes>,
        cx: &mut Context<NodeCard>,
    ) -> Self {
        let input = |port: PortId, cx: &mut Context<NodeCard>| {
            cx.new(|cx| InputPort::new(InputAnchor::Card(this.clone(), port), father.clone(), cx))
        };
        match &node.kind {
            NodeKind::Normal { .. } => NodeCardKind::Normal {
                input: input(0, cx),
            },
            NodeKind::Merge { sources, .. } => NodeCardKind::Merge {
                inputs: (0..sources.len()).map(|port| input(port, cx)).collect(),
            },
            NodeKind::Generator { .. } => NodeCardKind::Generator {},
        }
    }

    fn sync(
        &mut self,
        node: &Node,
        this: WeakEntity<NodeCard>,
        father: WeakEntity<Nodes>,
        cx: &mut Context<NodeCard>,
    ) {
        match (&mut *self, &node.kind) {
            (NodeCardKind::Normal { .. }, NodeKind::Normal { .. })
            | (NodeCardKind::Generator {}, NodeKind::Generator { .. }) => {}
            (NodeCardKind::Merge { inputs }, NodeKind::Merge { sources, .. }) => {
                *inputs = (0..(sources.len()))
                    .map(|port| {
                        cx.new(|cx| {
                            InputPort::new(
                                InputAnchor::Card(this.clone(), port),
                                father.clone(),
                                cx,
                            )
                        })
                    })
                    .collect()
            }
            // The node changed kind, so none of the old ports fit.
            _ => *self = Self::of(node, this, father, cx),
        }
    }

    fn inputs(&self) -> &[Entity<InputPort>] {
        match self {
            NodeCardKind::Normal { input } => std::slice::from_ref(input),
            NodeCardKind::Merge { inputs } => inputs,
            NodeCardKind::Generator {} => &[],
        }
    }
}

impl NodeCard {
    pub(super) fn new(
        node: &Node,
        edit_state: Entity<EditState>,
        selected: bool,
        pos_hud: WeakEntity<NodePosHud>,
        father: WeakEntity<Nodes>,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = cx.weak_entity();
        let kind = NodeCardKind::of(node, this.clone(), father.clone(), cx);
        let output_port =
            cx.new(|cx| OutputPort::new(OutputAnchor::Card(this.clone()), father.clone(), cx));
        Self {
            id: node.node_id,
            selected: selected,
            pos: node.pos,
            kind,
            edit_state,
            drag: DragState::Empty,
            pos_hud,
            father,
            output_port,
            card_hovered: false,
            serial_hovered: false,
            parallel_hovered: false,
        }
    }
    pub(super) fn sync(&mut self, node: &Node, selected: bool, cx: &mut Context<Self>) {
        self.selected = selected;
        // To avoid sync interrupt dragging
        if !matches!(self.drag, DragState::Dragging { .. }) {
            self.pos = node.pos;
        }
        let this = cx.weak_entity();
        let father = self.father.clone();
        self.kind.sync(node, this, father, cx);
    }

    pub(super) fn inputs(&self) -> &[Entity<InputPort>] {
        self.kind.inputs()
    }

    pub(super) fn output(&self) -> &Entity<OutputPort> {
        &self.output_port
    }

    pub(super) fn set_input_edge(
        &self,
        port: PortId,
        edge: Option<(Source, WeakEntity<Edge>)>,
        cx: &mut App,
    ) {
        if let Some(input) = self.kind.inputs().get(port) {
            input.update(cx, |input, cx| input.set_edge(edge, cx));
        }
    }

    pub(super) fn set_select(&mut self, select: bool) {
        self.selected = select;
    }

    pub(super) fn id(&self) -> NodeId {
        self.id
    }

    #[inline]
    fn width(&self) -> f32 {
        match self.kind {
            NodeCardKind::Normal { .. } | NodeCardKind::Generator { .. } => 120.,
            NodeCardKind::Merge { .. } => 40.,
        }
    }

    #[inline]
    fn height(&self) -> f32 {
        match self.kind {
            NodeCardKind::Normal { .. } | NodeCardKind::Generator { .. } => 60.,
            NodeCardKind::Merge { .. } => 40.,
        }
    }

    fn clamp_pos(&self, target: (f32, f32), cx: &mut Context<Self>) -> (f32, f32) {
        let size = self
            .father
            .upgrade()
            .expect("Father should not quit")
            .read(cx)
            .size();
        let max_x = (size.0 - self.width() - NODES_PADDING).max(NODES_PADDING);
        let max_y = (size.1 - self.height() - NODES_PADDING).max(NODES_PADDING);
        (
            target.0.clamp(NODES_PADDING, max_x),
            target.1.clamp(NODES_PADDING, max_y),
        )
    }

    fn add_serial_node(&mut self, cx: &mut Context<Self>) {
        let pos = self.clamp_pos((self.pos.0 + self.width() + NODE_ADD_GAP, self.pos.1), cx);
        let diff = WorkflowDiff {
            payload: WorkflowDiffPayload::Topology(WorkflowTopoChange::AddSerialNode {
                from: self.id,
                pos,
            }),
        };
        let father_id = self.father_id();
        if let Err(error) = self
            .edit_state
            .update(cx, |state, cx| state.update(diff, father_id, cx))
        {
            warn!("Failed to add serial node: {error:#}");
        }
    }

    fn add_parallel_node(&mut self, cx: &mut Context<Self>) {
        let pos = self.clamp_pos((self.pos.0, self.pos.1 + self.height() + NODE_ADD_GAP), cx);
        let diff = WorkflowDiff {
            payload: WorkflowDiffPayload::Topology(WorkflowTopoChange::AddParreleNode {
                from: self.id,
                pos,
                node_width: self.width(),
            }),
        };
        let father_id = self.father_id();
        if let Err(error) = self
            .edit_state
            .update(cx, |state, cx| state.update(diff, father_id, cx))
        {
            warn!("Failed to add parallel node: {error:#}");
        }
    }

    fn drag_move(&mut self, event: &DragMoveEvent<NodeId>, cx: &mut Context<Self>) {
        let cur_cursor = event.event.position;
        let DragState::Dragging {
            start_pos,
            start_cursor,
        } = &mut self.drag
        else {
            return;
        };
        let target_pos = (
            start_pos.0 + f32::from(cur_cursor.x - start_cursor.x),
            start_pos.1 + f32::from(cur_cursor.y - start_cursor.y),
        );
        self.pos = self.clamp_pos(target_pos, cx);
        if let Some(hud) = &mut self.pos_hud.upgrade() {
            hud.update(cx, |this, cx| {
                this.update(
                    cx,
                    PosInfo {
                        x: self.pos.0,
                        y: self.pos.1,
                    },
                );
            })
        }
        cx.notify();
    }

    fn drag_finish(&mut self, cx: &mut Context<Self>) {
        let DragState::Dragging { start_pos, .. } = self.drag else {
            return;
        };
        self.drag = DragState::Empty;
        if let Some(hud) = &mut self.pos_hud.upgrade() {
            hud.update(cx, |this, cx| {
                this.clear(cx);
            })
        }
        if self.pos == start_pos {
            return;
        }
        let diff = WorkflowDiff {
            payload: WorkflowDiffPayload::NodePos(self.id, self.pos),
        };
        let father_id = self.father_id();
        if let Err(e) = self
            .edit_state
            .update(cx, |state, cx| state.update(diff, father_id, cx))
        {
            self.pos = start_pos;
            warn!("Failed to update workflow: {:#}", e);
            return;
        };
    }

    fn father_id(&self) -> EntityId {
        self.father
            .upgrade()
            .expect("Father should not quit")
            .entity_id()
    }

    pub(super) fn output_anchor(&self, relative: bool) -> Point<Pixels> {
        let relative_pos = point(px(self.width()), px(self.height() / 2.0));
        if relative {
            relative_pos
        } else {
            relative_pos + point(px(self.pos.0), px(self.pos.1))
        }
    }

    pub(super) fn input_anchor(&self, port: PortId, relative: bool) -> Point<Pixels> {
        let count = self.kind.inputs().len();
        let y = if count <= 1 {
            self.height() / 2.0
        } else {
            self.height() * (port as f32 + 1.0) / (count as f32 + 1.0)
        };
        let relative_pos = point(px(0.0), px(y));
        if relative {
            relative_pos
        } else {
            relative_pos + point(px(self.pos.0), px(self.pos.1))
        }
    }
}

impl Render for NodeCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let this = cx.weak_entity();
        let add_button_visible =
            self.selected || self.card_hovered || self.serial_hovered || self.parallel_hovered;
        /// Hit box of an add-node button.
        const ADD_BUTTON_HIT_SIZE: f32 = 28.;

        div()
            .id(format!("node-card-{}", self.id))
            .absolute()
            .left(px(self.pos.0))
            .top(px(self.pos.1))
            .w(px(self.width()))
            .h(px(self.height()))
            .rounded(theme.radii.medium)
            .shadow_lg()
            .bg(theme.colors.background.elevated)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.drag = DragState::Dragging {
                        start_pos: this.pos,
                        start_cursor: event.position,
                    };
                    this.edit_state.update(cx, |state, cx| {
                        state.select_node(Some(this.id), this.father_id(), cx);
                    });
                    // The card stops propagation, so the graph has to be
                    // focused from here for its shortcuts to work.
                    if let Some(father) = this.father.upgrade() {
                        father.update(cx, |nodes, cx| nodes.focus(window, cx));
                    }
                    cx.stop_propagation();
                }),
            )
            // we do not need any drag ghost, so construct a empty entity
            .on_drag(self.id, |_id, _point, _window, cx| cx.new(|_| Empty))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<NodeId>, _window, cx| {
                    this.drag_move(event, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    this.drag_finish(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| this.drag_finish(cx)),
            )
            .on_hover(move |hovered, _window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.card_hovered = *hovered;
                    cx.notify();
                });
            })
            .child(match self.kind {
                NodeCardKind::Normal { .. } => {
                    Text::new("Normal Node").content().into_any_element()
                }
                NodeCardKind::Generator { .. } => {
                    Text::new("Generator").content().into_any_element()
                }
                NodeCardKind::Merge { .. } => div()
                    .size_full()
                    .flex()
                    .justify_center()
                    .items_center()
                    .child(
                        Icon::new(IconName::Layers)
                            .size(px(20.))
                            .text_color(theme.colors.text.secondary),
                    )
                    .into_any_element(),
            })
            .when(self.selected, |card| {
                card.child(
                    Outline::new(px(1.5), px(2.5))
                        .color(theme.colors.accent)
                        .radius(theme.radii.medium),
                )
            })
            .when(add_button_visible, |card| {
                // Add serial node button
                card.child(
                    // A hit box to avoid hover state lose when mouse goes between button
                    // and node card.
                    div()
                        .id(format!("add-serial-{}", self.id))
                        .absolute()
                        .left(px(self.width()))
                        .top(px(self.height() / 2.0 - ADD_BUTTON_HIT_SIZE / 2.0))
                        .size(px(ADD_BUTTON_HIT_SIZE))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                            this.serial_hovered = *hovered;
                            cx.notify();
                        }))
                        .child(
                            Button::new(format!("add-serial-button-{}", self.id))
                                .normal()
                                .bg(theme.colors.background.elevated)
                                .size(px(16.))
                                .p_0()
                                .rounded_full()
                                .child(Icon::new(IconName::Plus).size(px(12.)))
                                .on_click(cx.listener(|this, _event, _window, cx| {
                                    this.add_serial_node(cx);
                                })),
                        ),
                )
            })
            .when(
                add_button_visible && matches!(&self.kind, NodeCardKind::Normal { .. }),
                |card| {
                    // Add parallel node button
                    card.child(
                        // A hit box to avoid hover state lose when mouse goes between button
                        // and node card.
                        div()
                            .id(format!("add-parallel-{}", self.id))
                            .absolute()
                            .left(px(self.width() / 2.0 - ADD_BUTTON_HIT_SIZE / 2.0))
                            .top(px(self.height()))
                            .size(px(ADD_BUTTON_HIT_SIZE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                                this.parallel_hovered = *hovered;
                                cx.notify();
                            }))
                            .child(
                                Button::new(format!("add-parallel-button-{}", self.id))
                                    .normal()
                                    .bg(theme.colors.background.elevated)
                                    .size(px(16.))
                                    .p_0()
                                    .rounded_full()
                                    .child(Icon::new(IconName::Plus).size(px(12.)))
                                    .on_click(cx.listener(|this, _event, _window, cx| {
                                        this.add_parallel_node(cx);
                                    })),
                            ),
                    )
                },
            )
    }
}
