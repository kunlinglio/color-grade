use anyhow::Context as _;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::project::{MergeNodeKind, NodeAttrDiff, NodeId, WorkflowDiff, WorkflowDiffPayload};
use crate::render::BlendMode;
use crate::ui::components::{CheckBox, PopupButton, SelectOption, Text};

use super::{Inspector, Panel, single_line_item};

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
    fn display(self, _app: &App) -> impl IntoElement {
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

pub(super) struct MergePanel {
    mode: MergeMode,
}

impl MergePanel {
    pub(super) fn new(kind: &MergeNodeKind, cx: &mut Context<Inspector>) -> Self {
        let mode = match kind {
            MergeNodeKind::Mixer => MergeMode::Mixer,
            MergeNodeKind::LayerBlend(blend_mode) => MergeMode::from_blend_mode(*blend_mode, cx),
        };
        Self { mode }
    }

    pub(super) fn sync(&mut self, kind: &MergeNodeKind, cx: &mut Context<Inspector>) {
        match kind {
            MergeNodeKind::Mixer => self.mode = MergeMode::Mixer,
            MergeNodeKind::LayerBlend(blend_mode) => {
                if let MergeMode::LayerBlend { blend_mode: button } = &self.mode {
                    button.update(cx, |button, cx| button.set_selected(Some(*blend_mode), cx));
                } else {
                    // Changed from mixer to layer blend, rebuild the blend mode selector.
                    self.mode = MergeMode::from_blend_mode(*blend_mode, cx);
                }
            }
        }
    }

    pub(super) fn render(
        &self,
        father: WeakEntity<Inspector>,
    ) -> impl IntoIterator<Item = AnyElement> {
        let layer_blend_row = single_line_item(
            "Use Layer Blender",
            CheckBox::new("use-layer-blende-mode")
                .when(self.mode.layer_blend(), |check_box| check_box.select())
                .on_change(move |enabled, window, app| {
                    log_if_err!(
                        father
                            .update(app, |this, cx| {
                                let Panel::Merge(panel) = &mut this.panel else {
                                    panic!("Inspector mode unmatched");
                                };
                                let Some(node_id) = this.edit_state.read(cx).get_selected_node()
                                else {
                                    return;
                                };
                                let Some(diff) =
                                    panel.mode.change_layer_blend(enabled, node_id, cx)
                                else {
                                    return;
                                };
                                let edit_state = this.edit_state.clone();
                                let id = cx.entity_id();
                                if let Err(e) =
                                    edit_state.update(cx, |this, cx| this.update(diff, id, cx))
                                {
                                    warn!("Failed to apply merge mode changes: {:#}", e);
                                    this.sync(window, cx);
                                };
                                cx.notify();
                            })
                            .context(
                                "Failed to apply the layer blend setting to the selected node"
                            )
                    );
                }),
        );
        let layer_blend_row = layer_blend_row.into_any_element();
        let mode_row = match &self.mode {
            // No more options for Mixer, so no more items
            MergeMode::Mixer => None,
            MergeMode::LayerBlend { blend_mode } => {
                Some(single_line_item("Blende Mode", blend_mode.clone()).into_any_element())
            }
        };
        std::iter::once(layer_blend_row).chain(mode_row)
    }
}
