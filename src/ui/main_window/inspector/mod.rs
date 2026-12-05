mod generator;
mod merge;
mod normal;

use anyhow::Context as _;
use generator::GeneratorPanel;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use merge::MergePanel;
use normal::NormalPanel;

use crate::project::{NodeAttrDiff, NodeKind, WorkflowDiff, WorkflowDiffPayload};
use crate::ui::components::{SliderRange, SliderWithField, Text};
use crate::ui::main_window::{EditState, state};

use super::panel_header;

/// Color grading panel
pub struct Inspector {
    edit_state: Entity<EditState>,
    panel: Panel,
}

enum Panel {
    Empty,
    Normal(NormalPanel),
    Merge(MergePanel),
    Generator(GeneratorPanel),
}

impl Panel {
    fn sync(&mut self, window: &mut Window, node_kind: NodeKind, cx: &mut Context<Inspector>) {
        match node_kind {
            NodeKind::Normal {
                exposure,
                contrast,
                contrast_pivot,
                saturation,
                temperature,
                tint,
                source: _,
            } => {
                if let Panel::Normal(panel) = self {
                    panel.sync(
                        exposure,
                        contrast,
                        contrast_pivot,
                        saturation,
                        temperature,
                        tint,
                        cx,
                        window,
                    );
                } else {
                    *self = Panel::Normal(NormalPanel::new(
                        exposure,
                        contrast,
                        contrast_pivot,
                        saturation,
                        temperature,
                        tint,
                        cx,
                        window,
                    ));
                }
            }
            NodeKind::Merge { kind, .. } => {
                if let Panel::Merge(panel) = self {
                    panel.sync(&kind, cx);
                } else {
                    *self = Panel::Merge(MergePanel::new(&kind, cx));
                }
            }
            NodeKind::Generator { mode } => {
                if let Panel::Generator(panel) = self {
                    panel.sync(mode, cx, window);
                } else {
                    *self = Panel::Generator(GeneratorPanel::new(mode, cx, window));
                }
            }
        }
    }
}

impl Inspector {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, edit_state: Entity<EditState>) -> Self {
        cx.subscribe_in(
            &edit_state,
            window,
            |this, _edit_state, _event: &state::SessionChanged, window, cx| {
                this.sync(window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &edit_state,
            window,
            |this, _edit_state, _event: &state::SelectedNodeChanged, window, cx| {
                this.sync(window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &edit_state,
            window,
            |_this, _edit_state, event: &state::NodeAttrChanged, _window, cx| {
                let id = cx.entity_id();
                assert_eq!(
                    id, event.origin,
                    "The selected node attributes should only be changed by inspector"
                );
            },
        )
        .detach();
        let mut inspector = Inspector {
            panel: Panel::Empty,
            edit_state,
        };
        // Sync for the first time
        inspector.sync(window, cx);
        inspector
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workflow) = self.edit_state.read(cx).get_workflow() else {
            self.panel = Panel::Empty;
            cx.notify();
            return;
        };
        let Some(node_id) = self.edit_state.read(cx).get_selected_node() else {
            self.panel = Panel::Empty;
            cx.notify();
            return;
        };
        let node = workflow.get_node(node_id).unwrap_or_else(|| {
            panic!(
                "Cannot find node id {} inside workflow {:?}, the workflow may be corrupted",
                node_id, workflow
            )
        });
        self.panel.sync(window, node.kind.clone(), cx);
        cx.notify();
    }
}

impl Render for Inspector {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        div()
            .v_flex()
            .size_full()
            .p_1()
            .gap_1()
            .child(panel_header().child(Text::new("Inspector").title()))
            .child(
                // container for items
                div()
                    .size_full()
                    .gap_2()
                    .p_2()
                    .v_flex()
                    .overflow_y_scrollbar()
                    .map(|container| match &self.panel {
                        Panel::Empty => container
                            .justify_center()
                            .items_center()
                            .child(Text::new("Select a Node to Enable Inspector").content())
                            .into_any_element(),
                        Panel::Normal(panel) => {
                            container.children(panel.render()).into_any_element()
                        }
                        Panel::Merge(panel) => container
                            .children(panel.render(this.clone()))
                            .into_any_element(),
                        Panel::Generator(panel) => {
                            container.children(panel.render()).into_any_element()
                        }
                    }),
            )
    }
}

fn single_line_item(
    name: impl Into<SharedString>,
    component: impl IntoElement,
) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .justify_between()
        .child(Text::new(name).content())
        .child(component)
}

fn new_slider_field(
    label: &'static str,
    value: f32,
    range: SliderRange,
    unit: Option<&'static str>,
    on_diff: impl Fn(f32) -> NodeAttrDiff + 'static,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) -> Entity<SliderWithField> {
    let this = cx.weak_entity();
    cx.new(move |cx| {
        SliderWithField::new(
            label,
            value,
            range,
            move |value, window, app| {
                log_if_err!(
                    this.update(app, |this, cx| {
                        let Some(node_id) = this.edit_state.read(cx).get_selected_node() else {
                            return;
                        };
                        let diff = WorkflowDiff {
                            payload: WorkflowDiffPayload::NodeAttr(node_id, on_diff(value)),
                        };
                        let edit_state = this.edit_state.clone();
                        let id = cx.entity_id();
                        if let Err(e) = edit_state.update(cx, |this, cx| this.update(diff, id, cx))
                        {
                            warn!("Failed to apply {} changes: {:#}", label, e);
                            this.sync(window, cx);
                        }
                    })
                    .with_context(|| format!(
                        "Failed to apply {} change to the selected node",
                        label
                    ))
                );
            },
            window,
            cx,
        )
        .map(|slider| match unit {
            Some(unit) => slider.unit(unit),
            None => slider,
        })
    })
}
