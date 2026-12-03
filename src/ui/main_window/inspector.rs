use std::cell::Cell;
use std::rc::Rc;

use anyhow::Context as _;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::color::{PLANCKIAN_MAX_CCT, PLANCKIAN_MIN_CCT, aces_cct::ACES_WHITE_POINT};
use crate::project::{
    GeneratorMode, MergeNodeKind, NodeAttrDiff, NodeId, NodeKind, WorkflowDiff, WorkflowDiffPayload,
};
use crate::render::BlendMode;
use crate::ui::components::{
    CheckBox, PopupButton, SelectOption, SliderRange, SliderWithField, Text,
};
use crate::ui::main_window::{EditState, state};

use super::panel_header;

impl SelectOption for BlendMode {
    fn id(self) -> &'static str {
        match self {
            BlendMode::Normal => "blend-mode-normal",
            BlendMode::Add => "blend-mode-add",
            BlendMode::Subtract => "blend-mode-subtract",
            BlendMode::Multiply => "blend-mode-multiply",
            BlendMode::Screen => "blend-mode-screen",
            BlendMode::Overlay => "blend-mode-overlay",
            BlendMode::Difference => "blend-mode-difference",
            BlendMode::Darken => "blend-mode-darken",
            BlendMode::Lighten => "blend-mode-lighten",
        }
    }
    fn display(self) -> impl IntoElement {
        match self {
            BlendMode::Normal => Text::new("Normal").content(),
            BlendMode::Add => Text::new("Add").content(),
            BlendMode::Subtract => Text::new("Subtract").content(),
            BlendMode::Multiply => Text::new("Multiply").content(),
            BlendMode::Screen => Text::new("Screen").content(),
            BlendMode::Overlay => Text::new("Overlay").content(),
            BlendMode::Difference => Text::new("Difference").content(),
            BlendMode::Darken => Text::new("Darken").content(),
            BlendMode::Lighten => Text::new("Lighten").content(),
        }
    }
}

/// Color grading panel
pub struct Inspector {
    edit_state: Entity<EditState>,
    mode: InspectorMode,
}

enum InspectorMode {
    Empty,
    Normal {
        exposure: Entity<SliderWithField>,
        contrast: Entity<SliderWithField>,
        contrast_pivot: Entity<SliderWithField>,
        saturation: Entity<SliderWithField>,
        temperature: Entity<SliderWithField>,
        tint: Entity<SliderWithField>,
    },
    Merge {
        mode: MergeMode,
    },
    Generator {
        /// To make slider call back get full color for sync
        color: Rc<Cell<[u8; 4]>>,
        red_slider: Entity<SliderWithField>,
        green_slider: Entity<SliderWithField>,
        blue_slider: Entity<SliderWithField>,
    },
}

enum MergeMode {
    Mixer,
    LayerBlend {
        blend_mode: Entity<PopupButton<BlendMode>>,
    },
}

impl MergeMode {
    fn layer_blend(&self) -> bool {
        match self {
            Self::Mixer => false,
            Self::LayerBlend { .. } => true,
        }
    }
    fn change_layer_blend(
        &mut self,
        enabled: bool,
        node_id: NodeId,
        cx: &mut Context<Inspector>,
    ) -> Option<WorkflowDiff> {
        if self.layer_blend() == enabled {
            return None;
        }
        if enabled {
            *self = Self::from_blend_mode(BlendMode::default(), cx);
            Some(WorkflowDiff {
                payload: WorkflowDiffPayload::NodeAttr(
                    node_id,
                    NodeAttrDiff::MergeMode(MergeNodeKind::LayerBlend(BlendMode::default())),
                ),
            })
        } else {
            *self = Self::Mixer;
            Some(WorkflowDiff {
                payload: WorkflowDiffPayload::NodeAttr(
                    node_id,
                    NodeAttrDiff::MergeMode(MergeNodeKind::Mixer),
                ),
            })
        }
    }
    fn from_blend_mode(blend_mode: BlendMode, cx: &mut Context<Inspector>) -> Self {
        let this = cx.weak_entity();
        let blend_mode = cx.new(|_cx| {
            PopupButton::new("merge-blend-mode", Some(blend_mode))
                .min_width(px(135.))
                .on_select_changed(move |new, window, app| {
                    log_if_err!(
                        this.update(app, |this, cx| {
                            let Some(node_id) = this.edit_state.read(cx).get_selected_node() else {
                                return;
                            };
                            let diff = WorkflowDiff {
                                payload: WorkflowDiffPayload::NodeAttr(
                                    node_id,
                                    NodeAttrDiff::MergeMode(MergeNodeKind::LayerBlend(new)),
                                ),
                            };
                            let edit_state = this.edit_state.clone();
                            let id = cx.entity_id();
                            if let Err(e) =
                                edit_state.update(cx, |this, cx| this.update(diff, id, cx))
                            {
                                warn!("Failed to apply blend mode: {:#}", e);
                                this.sync(window, cx);
                            }
                        })
                        .context("Failed to apply the new blend mode to the selected node")
                    );
                })
        });
        MergeMode::LayerBlend { blend_mode }
    }
}

impl InspectorMode {
    fn sync_mode(&mut self, window: &mut Window, node_kind: NodeKind, cx: &mut Context<Inspector>) {
        match node_kind {
            NodeKind::Normal {
                exposure: new_exposure,
                contrast: new_contrast,
                contrast_pivot: new_contrast_pivot,
                saturation: new_saturation,
                temperature: new_temperature,
                tint: new_tint,
                ..
            } => {
                if let InspectorMode::Normal {
                    exposure,
                    contrast,
                    contrast_pivot,
                    saturation,
                    temperature,
                    tint,
                } = self
                {
                    exposure.update(cx, |field, cx| field.set_value(new_exposure, window, cx));
                    contrast.update(cx, |field, cx| field.set_value(new_contrast, window, cx));
                    contrast_pivot.update(cx, |field, cx| {
                        field.set_value(new_contrast_pivot, window, cx)
                    });
                    saturation.update(cx, |field, cx| field.set_value(new_saturation, window, cx));
                    temperature.update(cx, |field, cx| {
                        field.set_value(new_temperature - ACES_WHITE_POINT.0 as f32, window, cx)
                    });
                    tint.update(cx, |field, cx| {
                        field.set_value(new_tint - ACES_WHITE_POINT.1 as f32, window, cx)
                    });
                } else {
                    let temperature = new_slider_field(
                        "Temperature",
                        new_temperature - ACES_WHITE_POINT.0 as f32,
                        SliderRange {
                            min: PLANCKIAN_MIN_CCT as f32 - ACES_WHITE_POINT.0 as f32,
                            max: PLANCKIAN_MAX_CCT as f32 - ACES_WHITE_POINT.0 as f32,
                            step: 1.0,
                        },
                        Some("K"),
                        |relative| NodeAttrDiff::Temperature(relative + ACES_WHITE_POINT.0 as f32),
                        window,
                        cx,
                    );
                    let tint = new_slider_field(
                        "Tint",
                        new_tint - ACES_WHITE_POINT.1 as f32,
                        SliderRange {
                            min: -0.1,
                            max: 0.1,
                            step: 0.0001,
                        },
                        Some("Δuv"),
                        |relative| NodeAttrDiff::Tint(relative + ACES_WHITE_POINT.1 as f32),
                        window,
                        cx,
                    );
                    let exposure = new_slider_field(
                        "Exposure",
                        new_exposure,
                        SliderRange {
                            min: -5.0,
                            max: 5.0,
                            step: 0.01,
                        },
                        Some("ev"),
                        NodeAttrDiff::Exposure,
                        window,
                        cx,
                    );
                    let contrast = new_slider_field(
                        "Contrast",
                        new_contrast,
                        SliderRange {
                            min: 0.5,
                            max: 1.5,
                            step: 0.01,
                        },
                        None,
                        NodeAttrDiff::Contrast,
                        window,
                        cx,
                    );
                    let contrast_pivot = new_slider_field(
                        "Contrast Pivot",
                        new_contrast_pivot,
                        SliderRange {
                            min: 0.0,
                            max: 1.0,
                            step: 0.01,
                        },
                        None,
                        NodeAttrDiff::ContrastPivot,
                        window,
                        cx,
                    );
                    let saturation = new_slider_field(
                        "Saturation",
                        new_saturation,
                        SliderRange {
                            min: 0.0,
                            max: 2.0,
                            step: 0.01,
                        },
                        None,
                        NodeAttrDiff::Saturation,
                        window,
                        cx,
                    );
                    *self = InspectorMode::Normal {
                        exposure,
                        contrast,
                        contrast_pivot,
                        saturation,
                        temperature,
                        tint,
                    };
                }
            }
            NodeKind::Merge { kind, .. } => {
                *self = match kind {
                    MergeNodeKind::Mixer => InspectorMode::Merge {
                        mode: MergeMode::Mixer,
                    },
                    MergeNodeKind::LayerBlend(blend_mode) => InspectorMode::Merge {
                        mode: MergeMode::from_blend_mode(blend_mode, cx),
                    },
                }
            }
            NodeKind::Generator { mode } => {
                let color = match mode {
                    GeneratorMode::Solid { color } => color,
                };
                if let InspectorMode::Generator {
                    color: shared,
                    red_slider,
                    green_slider,
                    blue_slider,
                } = self
                {
                    shared.set(color);
                    red_slider.update(cx, |field, cx| field.set_value(color[0] as f32, window, cx));
                    green_slider
                        .update(cx, |field, cx| field.set_value(color[1] as f32, window, cx));
                    blue_slider
                        .update(cx, |field, cx| field.set_value(color[2] as f32, window, cx));
                } else {
                    let shared = Rc::new(Cell::new(color));
                    let mut make = |channel: usize, label: &'static str, value: u8| {
                        let shared = shared.clone();
                        new_slider_field(
                            label,
                            value as f32,
                            SliderRange {
                                min: 0.0,
                                max: 255.0,
                                step: 1.0,
                            },
                            None,
                            move |value| {
                                let mut color = shared.get();
                                color[channel] = value.round().clamp(0.0, 255.0) as u8;
                                shared.set(color);
                                NodeAttrDiff::GeneratorColor { new_color: color }
                            },
                            window,
                            cx,
                        )
                    };
                    let red_slider = make(0, "Red", color[0]);
                    let green_slider = make(1, "Green", color[1]);
                    let blue_slider = make(2, "Blue", color[2]);
                    *self = InspectorMode::Generator {
                        color: shared,
                        red_slider,
                        green_slider,
                        blue_slider,
                    };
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
            mode: InspectorMode::Empty,
            edit_state,
        };
        // Sync for the first time
        inspector.sync(window, cx);
        inspector
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workflow) = self.edit_state.read(cx).get_workflow() else {
            self.mode = InspectorMode::Empty;
            cx.notify();
            return;
        };
        let Some(node_id) = self.edit_state.read(cx).get_selected_node() else {
            self.mode = InspectorMode::Empty;
            cx.notify();
            return;
        };
        let node = workflow.get_node(node_id).unwrap_or_else(|| {
            panic!(
                "Cannot find node id {} inside workflow {:?}, the workflow may be corrupted",
                node_id, workflow
            )
        });
        self.mode.sync_mode(window, node.kind.clone(), cx);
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
                    .map(|container| match &self.mode {
                        InspectorMode::Empty => container
                            .justify_center()
                            .items_center()
                            .child(Text::new("Select a Node to Enable Inspector").content())
                            .into_any_element(),
                        InspectorMode::Normal {
                            exposure,
                            contrast,
                            contrast_pivot,
                            saturation,
                            temperature,
                            tint,
                        } => container
                            .child(exposure.clone())
                            .child(contrast.clone())
                            .child(contrast_pivot.clone())
                            .child(saturation.clone())
                            .child(temperature.clone())
                            .child(tint.clone())
                            .into_any_element(),
                        InspectorMode::Merge { mode } => {
                            let container = container.child(single_line_item(
                                "Use Layer Blender",
                                CheckBox::new("use-layer-blende-mode")
                                    .when(mode.layer_blend(), |check_box| check_box.select())
                                    .on_change(move |enabled, window, app| {
                                        log_if_err!(this.update(app, |this, cx| {
                                            let InspectorMode::Merge { mode } = &mut this.mode
                                            else {
                                                panic!("Inspector mode unmatched")
                                            };
                                            let Some(node_id) =
                                                this.edit_state.read(cx).get_selected_node()
                                            else {
                                                return;
                                            };
                                            let Some(diff) =
                                                mode.change_layer_blend(enabled, node_id, cx)
                                            else {
                                                return;
                                            };
                                            let edit_state = this.edit_state.clone();
                                            let id = cx.entity_id();
                                            if let Err(e) = edit_state
                                                .update(cx, |this, cx| this.update(diff, id, cx))
                                            {
                                                warn!(
                                                    "Failed to apply merge mode changes: {:#}",
                                                    e
                                                );
                                                this.sync(window, cx);
                                            };
                                            cx.notify();
                                        })
                                        .context(
                                            "Failed to apply the layer blend setting to the selected node",
                                        ));
                                    }),
                            ));
                            match mode {
                                // No more options for Mixer, so no more items
                                MergeMode::Mixer => container,
                                MergeMode::LayerBlend { blend_mode } => container
                                    .child(single_line_item("Blende Mode", blend_mode.clone())),
                            }
                            .into_any_element()
                        }
                        InspectorMode::Generator {
                            color: _,
                            red_slider,
                            green_slider,
                            blue_slider,
                        } => container
                            .child(red_slider.clone())
                            .child(green_slider.clone())
                            .child(blue_slider.clone())
                            .into_any_element(),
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
