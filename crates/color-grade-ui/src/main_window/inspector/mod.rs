mod generator;
mod media_info;
mod merge;
mod normal;

use std::sync::Arc;

use anyhow::Context as _;
use generator::GeneratorPanel;
use gpui_kit::base::StyledExt as _;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use media_info::MediaPanel;
use merge::MergePanel;
use normal::NormalPanel;

use color_grade_core::media::{Media, RawDecodeOptions};
use color_grade_core::project::{NodeId, NodeKind, NormalNodeAttr, WorkflowDiff};
use color_grade_core::render::MediaTransform;
use crate::components::{ScrollArea, SliderRange, SliderWithField, Text};
use crate::main_window::{Editor, editor};

/// Color grading panel
pub struct Inspector {
    scroll_handle: ScrollHandle,
    state: InspectorState,
}

enum InspectorState {
    Inactive,
    Active {
        editor: Entity<Editor>,
        panel: Panel,

        _listen_select_change: Subscription,
        _listen_node_attr_change: Subscription,
        _listen_media_change: Subscription,
    },
}

enum Panel {
    MediaInfo(MediaPanel),
    Normal(NormalPanel),
    Merge(MergePanel),
    Generator(GeneratorPanel),
}

impl Panel {
    fn from_editor(
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Inspector>,
    ) -> Self {
        let editor = editor.read(cx);
        let Some(node_id) = editor.get_selected_node() else {
            let media = editor.get_selected_media();
            let transform = editor.get_transform();
            let decode_options = editor.get_decode_options();
            return Panel::MediaInfo(MediaPanel::new(
                media,
                transform,
                decode_options,
                cx,
                window,
            ));
        };
        let workflow = editor.get_workflow();
        let node = workflow.get_node(node_id).unwrap_or_else(|| {
            panic!(
                "Cannot find node id {} inside workflow {:?}, the workflow may be corrupted",
                node_id, workflow
            )
        });
        let node_kind = node.kind.clone();
        match node_kind {
            NodeKind::Normal { attr, source: _ } => {
                Panel::Normal(NormalPanel::new(&attr, cx, window))
            }
            NodeKind::Merge { kind, .. } => Panel::Merge(MergePanel::new(&kind, cx)),
            NodeKind::Generator { kind } => {
                Panel::Generator(GeneratorPanel::new(&kind, cx, window))
            }
        }
    }

    fn sync(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Inspector>) {
        let editor = editor.read(cx);
        let Some(node_id) = editor.get_selected_node() else {
            let transform = editor.get_transform();
            let decode_options = editor.get_decode_options();
            self.sync_media(
                editor.get_selected_media(),
                transform,
                decode_options,
                window,
                cx,
            );
            cx.notify();
            return;
        };
        let workflow = editor.get_workflow();
        let node = workflow.get_node(node_id).unwrap_or_else(|| {
            panic!(
                "Cannot find node id {} inside workflow {:?}, the workflow may be corrupted",
                node_id, workflow
            )
        });
        self.sync_node(window, node.kind.clone(), cx);
        cx.notify();
    }
    fn sync_node(&mut self, window: &mut Window, node_kind: NodeKind, cx: &mut Context<Inspector>) {
        match node_kind {
            NodeKind::Normal { attr, source: _ } => {
                if let Panel::Normal(panel) = self {
                    panel.sync(attr, cx, window);
                } else {
                    *self = Panel::Normal(NormalPanel::new(&attr, cx, window));
                }
            }
            NodeKind::Merge { kind, .. } => {
                if let Panel::Merge(panel) = self {
                    panel.sync(&kind, cx);
                } else {
                    *self = Panel::Merge(MergePanel::new(&kind, cx));
                }
            }
            NodeKind::Generator { kind } => {
                if let Panel::Generator(panel) = self {
                    panel.sync(kind, cx, window);
                } else {
                    *self = Panel::Generator(GeneratorPanel::new(&kind, cx, window));
                }
            }
        }
    }
    fn sync_media(
        &mut self,
        media: Arc<Media>,
        transform: MediaTransform,
        decode_options: Option<RawDecodeOptions>,
        window: &mut Window,
        cx: &mut Context<Inspector>,
    ) {
        if let Panel::MediaInfo(panel) = self {
            panel.sync(media, transform, decode_options, cx, window);
        } else {
            *self = Panel::MediaInfo(MediaPanel::new(
                media,
                transform,
                decode_options,
                cx,
                window,
            ));
        }
    }
    fn render(
        &self,
        father: WeakEntity<Inspector>,
        normal_attr: Option<NormalNodeAttr>,
        transform: MediaTransform,
        decode_options: Option<RawDecodeOptions>,
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        match self {
            Panel::MediaInfo(panel) => panel.render(father, transform, decode_options),
            Panel::Normal(panel) => panel.render(father, normal_attr),
            Panel::Merge(panel) => panel.render(father),
            Panel::Generator(panel) => panel.render(father),
        }
    }
}

impl Inspector {
    pub fn new_empty() -> Self {
        Self {
            scroll_handle: ScrollHandle::default(),
            state: InspectorState::Inactive,
        }
    }

    pub(super) fn close(&mut self, cx: &mut Context<Self>) {
        self.state = InspectorState::Inactive;
        cx.notify();
    }

    pub fn open(&mut self, editor: Entity<Editor>, cx: &mut Context<Self>, window: &mut Window) {
        let _listen_select_change = cx.subscribe_in(
            &editor,
            window,
            |this, _editor, _event: &editor::SelectedNodeChanged, window, cx| {
                let InspectorState::Active { editor, panel, .. } = &mut this.state else {
                    unreachable!();
                };
                panel.sync(editor, window, cx);
            },
        );
        let _listen_node_attr_change = cx.subscribe_in(
            &editor,
            window,
            |_this, _editor, event: &editor::NodeAttrChanged, _window, cx| {
                let id = cx.entity_id();
                assert_eq!(
                    id, event.origin,
                    "The selected node attributes should only be changed by inspector"
                );
            },
        );
        let _listen_media_change = cx.subscribe_in(
            &editor,
            window,
            |this, _editor, _event: &editor::MediaChanged, window, cx| {
                let InspectorState::Active { editor, panel, .. } = &mut this.state else {
                    return;
                };
                panel.sync(editor, window, cx);
            },
        );
        let panel = Panel::from_editor(&editor, window, cx);
        self.state = InspectorState::Active {
            panel,
            editor,
            _listen_node_attr_change,
            _listen_select_change,
            _listen_media_change,
        };
        cx.notify();
    }

    pub(super) fn editor(&self) -> Option<Entity<Editor>> {
        let InspectorState::Active { editor, .. } = &self.state else {
            return None;
        };

        Some(editor.clone())
    }

    pub(self) fn panel_mut(&mut self) -> Option<&mut Panel> {
        let InspectorState::Active { panel, .. } = &mut self.state else {
            return None;
        };

        Some(panel)
    }

    fn selected_normal_attr(&self, cx: &App) -> Option<NormalNodeAttr> {
        let InspectorState::Active { editor, .. } = &self.state else {
            return None;
        };
        let state = editor.read(cx);
        let node_id = state.get_selected_node()?;
        match &state.get_workflow().get_node(node_id)?.kind {
            NodeKind::Normal { attr, .. } => Some(attr.clone()),
            _ => None,
        }
    }
}

impl Render for Inspector {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();

        div()
            .v_flex()
            .size_full()
            // .child(panel_header().child(Text::new("Inspector").title()))
            .map(|container| match &self.state {
                InspectorState::Inactive => container.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Text::new("Open a Media to Edit").content())
                        .into_any_element(),
                ),
                InspectorState::Active { editor, panel, .. } => {
                    let normal_attr = self.selected_normal_attr(cx);
                    let editor = editor.read(cx);
                    let (header, content) = panel.render(
                        this.clone(),
                        normal_attr,
                        editor.get_transform(),
                        editor.get_decode_options(),
                    );
                    container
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
            })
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
                        let InspectorState::Active { editor, panel, .. } = &mut this.state else {
                            return;
                        };
                        let Some(node_id) = editor.read(cx).get_selected_node() else {
                            return;
                        };
                        let diff = on_diff(node_id, value);
                        let editor = editor.clone();
                        let id = cx.entity_id();
                        if let Err(e) = editor.update(cx, |this, cx| this.update(diff, id, cx)) {
                            warn!("Failed to apply {} changes: {:#}", label, e);
                            panel.sync(&editor, window, cx);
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
