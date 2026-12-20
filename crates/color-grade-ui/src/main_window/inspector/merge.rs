use anyhow::Context as _;
use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::components::{CheckBox, PopupButton, SelectOption, Text};
use color_grade_core::project::{MergeNodeKind, NodeId, WorkflowDiff};
use color_grade_core::render::BlendMode;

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
            Some(WorkflowDiff::MergeAttr(
                node_id,
                MergeNodeKind::LayerBlend(BlendMode::default()),
            ))
        } else {
            *self = Self::Mixer;
            Some(WorkflowDiff::MergeAttr(node_id, MergeNodeKind::Mixer))
        }
    }
    fn from_blend_mode(blend_mode: BlendMode, cx: &mut Context<Inspector>) -> Self {
        let this = cx.weak_entity();
        let blend_mode = cx.new(|cx| {
            let mut button = PopupButton::new("merge-blend-mode")
                .min_width(px(135.))
                .tooltip("Blend mode")
                .on_select_changed(move |new, window, app| {
                    log_if_err!(
                        this.update(app, |this, cx| {
                            let Some(editor) = this.editor() else {
                                return;
                            };
                            let Some(node_id) = editor.read(cx).get_selected_node() else {
                                return;
                            };
                            let diff =
                                WorkflowDiff::MergeAttr(node_id, MergeNodeKind::LayerBlend(new));
                            let id = cx.entity_id();
                            if let Err(e) = editor.update(cx, |this, cx| this.update(diff, id, cx))
                            {
                                warn!("Failed to apply blend mode: {:#}", e);
                                if let Some(panel) = this.panel_mut() {
                                    panel.sync(&editor, window, cx);
                                }
                            }
                        })
                        .context("Failed to apply the new blend mode to the selected node")
                    );
                });
            button.set_selected(Some(blend_mode), cx);
            button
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
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        let layer_blend_row = single_line_item(
            "Use Layer Blender",
            CheckBox::new("use-layer-blende-mode")
                .when(self.mode.layer_blend(), |check_box| check_box.select())
                .on_change(move |enabled, window, app| {
                    log_if_err!(
                        father
                            .update(app, |this, cx| {
                                let Some(editor) = this.editor() else {
                                    return;
                                };
                                let Some(node_id) = editor.read(cx).get_selected_node() else {
                                    return;
                                };
                                let Some(Panel::Merge(panel)) = this.panel_mut() else {
                                    unreachable!()
                                };
                                let Some(diff) =
                                    panel.mode.change_layer_blend(enabled, node_id, cx)
                                else {
                                    return;
                                };
                                let id = cx.entity_id();
                                if let Err(e) =
                                    editor.update(cx, |this, cx| this.update(diff, id, cx))
                                {
                                    warn!("Failed to apply merge mode changes: {:#}", e);
                                    if let Some(panel) = this.panel_mut() {
                                        panel.sync(&editor, window, cx);
                                    }
                                };
                                cx.notify();
                            })
                            .context(
                                "Failed to apply the layer blend setting to the selected node"
                            )
                    );
                }),
        );
        let mut content = vec![layer_blend_row.into_any_element()];
        if let MergeMode::LayerBlend { blend_mode } = &self.mode {
            content.push(single_line_item("Blende Mode", blend_mode.clone()).into_any_element());
        }
        // No more options for Mixer
        (None, content)
    }
}
