mod generator;
mod media_info;
mod merge;
mod normal;

use std::sync::Arc;

use anyhow::Context as _;
use generator::GeneratorPanel;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use media_info::MediaPanel;
use merge::MergePanel;
use normal::NormalPanel;

use crate::media::Media;
use crate::project::{NodeId, NodeKind, NormalNodeAttr, WorkflowDiff};
use crate::render::MediaTransform;
use crate::ui::components::{ScrollArea, SliderRange, SliderWithField, Text};
use crate::ui::main_window::{EditState, state};

/// Color grading panel
pub struct Inspector {
    edit_state: Entity<EditState>,
    panel: Panel,
    scroll_handle: ScrollHandle,
}

enum Panel {
    Empty,
    MediaInfo(MediaPanel),
    Normal(NormalPanel),
    Merge(MergePanel),
    Generator(GeneratorPanel),
}

impl Panel {
    fn sync(&mut self, window: &mut Window, node_kind: NodeKind, cx: &mut Context<Inspector>) {
        match node_kind {
            NodeKind::Normal { attr, source: _ } => {
                if let Panel::Normal(panel) = self {
                    panel.sync(attr, cx, window);
                } else {
                    *self = Panel::Normal(NormalPanel::new(attr, cx, window));
                }
            }
            NodeKind::Merge { kind, .. } => {
                if let Panel::Merge(panel) = self {
                    panel.sync(&kind, cx);
                } else {
                    *self = Panel::Merge(MergePanel::new(&kind, cx));
                }
            }
            NodeKind::Generator { kind: mode } => {
                if let Panel::Generator(panel) = self {
                    panel.sync(mode, cx, window);
                } else {
                    *self = Panel::Generator(GeneratorPanel::new(mode, cx, window));
                }
            }
        }
    }
    fn sync_media(
        &mut self,
        media: Arc<Media>,
        transform: MediaTransform,
        window: &mut Window,
        cx: &mut Context<Inspector>,
    ) {
        if let Panel::MediaInfo(panel) = self {
            panel.sync(media, transform, cx, window);
        } else {
            *self = Panel::MediaInfo(MediaPanel::new(media, transform, cx, window));
        }
    }
    fn render(
        &self,
        father: WeakEntity<Inspector>,
        normal_attr: Option<NormalNodeAttr>,
        transform: MediaTransform,
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        match self {
            Panel::Empty => (
                None,
                vec![
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Text::new("Select a Node to Enable Inspector").content())
                        .into_any_element(),
                ],
            ),
            Panel::MediaInfo(panel) => panel.render(father, transform),
            Panel::Normal(panel) => panel.render(father, normal_attr),
            Panel::Merge(panel) => panel.render(father),
            Panel::Generator(panel) => panel.render(father),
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
            scroll_handle: ScrollHandle::default(),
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
            match self.edit_state.read(cx).get_selected_media() {
                Some(media) => {
                    let transform = self.edit_state.read(cx).get_transform().unwrap_or_default();
                    self.panel.sync_media(media, transform, window, cx);
                }
                None => self.panel = Panel::Empty,
            }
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

    fn selected_normal_attr(&self, cx: &App) -> Option<NormalNodeAttr> {
        let state = self.edit_state.read(cx);
        let node_id = state.get_selected_node()?;
        match &state.get_workflow()?.get_node(node_id)?.kind {
            NodeKind::Normal { attr, .. } => Some(attr.clone()),
            _ => None,
        }
    }
}

impl Render for Inspector {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let normal_attr = self.selected_normal_attr(cx);
        let transform = self.edit_state.read(cx).get_transform().unwrap_or_default();
        let (header, content) = self.panel.render(this.clone(), normal_attr, transform);

        div()
            .v_flex()
            .size_full()
            // .child(panel_header().child(Text::new("Inspector").title()))
            .when_some(header, |div, header| div.child(header))
            .child(
                // Wrapper container to avoid overflow
                ScrollArea::new(self.scroll_handle.clone())
                    .id("inspector-scrollbar")
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("inspector-scroll")
                            .size_full()
                            .v_flex()
                            .track_scroll(&self.scroll_handle)
                            .overflow_y_scroll()
                            .child(
                                // container for items
                                div()
                                    .flex_none()
                                    .min_h_full()
                                    .w_full()
                                    .v_flex()
                                    .pt_2() // To avoid first item touch the header bar
                                    .px_4()
                                    .pb_4()
                                    .gap_2()
                                    .children(content),
                            ),
                    ),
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
        .gap_2()
        .py_1()
        .child(Text::new(name).content())
        .child(component)
}

fn new_slider_field(
    label: &'static str,
    value: f32,
    range: SliderRange,
    unit: Option<&'static str>,
    on_diff: impl Fn(NodeId, f32) -> WorkflowDiff + 'static,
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
                        let diff = on_diff(node_id, value);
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
