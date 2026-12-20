use std::sync::Arc;

use gpui::{Context, EntityId, EventEmitter};

use color_grade_core::diagnostics::TraceEvent;
use color_grade_core::media::{Media, RawDecodeOptions};
use color_grade_core::project::{NodeId, RenderOption, SessionClient, Workflow, WorkflowDiff};
use color_grade_core::render::{MediaTransform, OutputColorSpace};

/// A edit state shared by multiple panel inside mainwindow.
/// Since they all need to edit on same data structure, so a unified
/// enter is necessary to avoid inconsistency.
///
/// NOTE: We didn't have any access control, so this could cause some
/// conflict under high frequent update requests. But I cannot come up
/// with any good enough solutions, so that's a necessary trade off :(.
pub struct Editor {
    client: SessionClient,
    media: Arc<Media>,
    selected_node: Option<NodeId>,
}

impl Editor {
    pub fn new(client: SessionClient, media: Arc<Media>) -> Self {
        Self {
            client,
            media,
            selected_node: None,
        }
    }
    pub fn get_selected_media(&self) -> Arc<Media> {
        self.media.clone()
    }
    pub fn get_selected_node(&self) -> Option<NodeId> {
        self.selected_node
    }
    pub fn get_workflow(&self) -> &Workflow {
        self.client.get_workflow()
    }
    pub fn get_transform(&self) -> MediaTransform {
        self.client.get_transform()
    }
    pub fn get_decode_options(&self) -> Option<RawDecodeOptions> {
        self.client.get_decode_options()
    }
    pub fn get_render_option(&self) -> RenderOption {
        self.client.get_render_option()
    }
    pub fn effective_output_color_space(&self) -> OutputColorSpace {
        self.client.effective_output_color_space()
    }
    /// Close the underlying session while keeping the cached state for display.
    /// This method is used to debounce when change selected session
    pub fn close_session(&mut self) {
        self.client.close();
    }
    pub fn reload_media(
        &mut self,
        media: Arc<Media>,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let trace = TraceEvent::new("Reload Media");
        self.client.reload_media(media.clone(), trace)?;
        self.media = media;
        cx.emit(MediaChanged);
        cx.notify();
        Ok(())
    }
    /// Apply diff to workflow,
    /// returns if the diff validate
    pub fn update(
        &mut self,
        diff: WorkflowDiff,
        origin: EntityId,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let trace = TraceEvent::new("Subsequent Render");
        self.client.update_workflow(diff.clone(), trace)?;
        match diff {
            WorkflowDiff::NormalAttr(..)
            | WorkflowDiff::MergeAttr(..)
            | WorkflowDiff::GeneratorAttr(..) => {
                cx.emit(NodeAttrChanged { origin });
            }
            WorkflowDiff::NodePos(..) => cx.emit(NodePosChanged { origin }),
            WorkflowDiff::Topology(_) => {
                cx.emit(WorkflowTopoChanged { origin });
            }
        }
        Ok(())
    }
    pub fn update_transform(&mut self, transform: MediaTransform) -> anyhow::Result<()> {
        let trace = TraceEvent::new("Transform Render");
        self.client.update_transform(transform, trace)?;
        Ok(())
    }
    pub fn update_decode_options(
        &mut self,
        options: Option<RawDecodeOptions>,
    ) -> anyhow::Result<()> {
        let trace = TraceEvent::new("Decode Options");
        self.client.update_decode_options(options, trace)?;
        Ok(())
    }
    pub fn update_render_option(&mut self, option: RenderOption) -> anyhow::Result<()> {
        let trace = TraceEvent::new("Render Option");
        self.client.update_render_option(option, trace)?;
        Ok(())
    }
    pub fn select_node(&mut self, id: Option<NodeId>, origin: EntityId, cx: &mut Context<Self>) {
        if let Some(id) = id {
            if let None = self.client.get_workflow().get_node(id) {
                warn!("Selected node not exists");
                return;
            }
        }
        if self.selected_node == id {
            // not changed
            return;
        }
        let previous = self.selected_node;
        self.selected_node = id;
        cx.emit(SelectedNodeChanged {
            previous: previous,
            current: id,
            origin,
        });
    }

    pub fn resize_scope(&self, new_w: usize, new_h: usize, trace: TraceEvent) {
        self.client.resize_scope(new_w, new_h, trace);
    }
}

pub struct SelectedNodeChanged {
    pub origin: EntityId,
    pub previous: Option<NodeId>,
    pub current: Option<NodeId>,
}

pub struct MediaChanged;

pub struct NodeAttrChanged {
    pub origin: EntityId,
}

pub struct NodePosChanged {
    pub origin: EntityId,
}

pub struct WorkflowTopoChanged {
    pub origin: EntityId,
}

impl EventEmitter<SelectedNodeChanged> for Editor {}
impl EventEmitter<MediaChanged> for Editor {}
impl EventEmitter<NodeAttrChanged> for Editor {}
impl EventEmitter<WorkflowTopoChanged> for Editor {}
impl EventEmitter<NodePosChanged> for Editor {}
