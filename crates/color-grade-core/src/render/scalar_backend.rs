use std::sync::Arc;

use anyhow::{Context, bail};
use async_trait::async_trait;

use color_grade_executor::{ThreadPool, yield_now};

use super::cpu_color_pipe::CPUColorPipeline;
use super::cpu_kernel::{self, CPUFrame};
use super::render_backend::RenderBackend;
use super::render_backend::ScopeGraph;
use super::render_list::{Op, RenderList, Slot};
use super::{BackendFrame, MediaTransform, OutputColorSpace, RenderedFrame};
use crate::diagnostics::TraceEvent;
use crate::media::DecodedImage;
use crate::project::{OpenProgress, OpenStage};
use crate::settings::MonitorOutputTransform;

/// The most basic render backend. It deliberately favors prioritize over
/// performance and serves as the reference implementation for regression tests
/// against optimized backends.
pub struct ScalarBackend {
    color_pipe: Arc<CPUColorPipeline>,
}

impl ScalarBackend {
    pub fn new(thread_pool: &ThreadPool) -> Self {
        Self {
            color_pipe: CPUColorPipeline::shared(thread_pool),
        }
    }

    fn execute(&self, list: RenderList, source: &CPUFrame) -> anyhow::Result<cpu_kernel::CPUFrame> {
        list.verify().context("invalid render list")?;
        let RenderList {
            slot_count,
            ops,
            input,
            output,
        } = list;

        // Slots are stored as `Option<ScalarFrame>` so that reading a slot that was
        // never written is reported instead of silently producing garbage.
        let mut slots: Vec<Option<cpu_kernel::CPUFrame>> = vec![None; slot_count];

        // Prepare input: the source is already in working space.
        let input_index = input.id() as usize;
        let seed = slots.get_mut(input_index).with_context(|| {
            format!("input slot {input_index} out of range (slot_count = {slot_count})")
        })?;
        *seed = Some((*source).clone());

        // Execute body
        for (op_index, op) in ops.iter().enumerate() {
            match op {
                Op::Pointwise {
                    from,
                    to,
                    operations,
                } => {
                    if from == to {
                        let frame = slot_mut(&mut slots, *to, op_index, "to")?;
                        cpu_kernel::apply_pointwise(
                            &mut frame.rgba,
                            operations,
                            frame.width,
                            frame.height,
                            0,
                        );
                    } else {
                        let mut value = read_slot(&slots, *from, op_index, "from")?.clone();
                        cpu_kernel::apply_pointwise(
                            &mut value.rgba,
                            operations,
                            value.width,
                            value.height,
                            0,
                        );
                        write_slot(&mut slots, *to, value, op_index)?;
                    }
                }
                Op::Merge { fg, bg, to, mode } => {
                    let foreground = read_slot(&slots, *fg, op_index, "fg")?;
                    let background = read_slot(&slots, *bg, op_index, "bg")?;
                    let mut to_frame = CPUFrame::new(foreground.width, foreground.height);
                    cpu_kernel::merge(
                        &foreground.rgba,
                        &background.rgba,
                        *mode,
                        &mut to_frame.rgba,
                    )?;
                    write_slot(&mut slots, *to, to_frame, op_index)?;
                }
                Op::Mix { base, from, to } => {
                    let base = read_slot(&slots, *base, op_index, "base")?;
                    let branches = from
                        .iter()
                        .map(|slot| {
                            read_slot(&slots, *slot, op_index, "from")
                                .and_then(|frame| Ok(frame.rgba.as_slice()))
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?;
                    let mut to_frame = CPUFrame::new(base.width, base.height);
                    cpu_kernel::mix(&base.rgba, &branches, &mut to_frame.rgba)?;

                    write_slot(&mut slots, *to, to_frame, op_index)?;
                }
                Op::Generate { to, generator } => {
                    let mut frame = CPUFrame::new(source.width, source.height);
                    cpu_kernel::generate(generator, &mut frame.rgba);
                    write_slot(&mut slots, *to, frame, op_index)?;
                }
            }
        }

        // Take output
        let output_index = output.id() as usize;
        let len = slots.len();
        slots
            .get_mut(output_index)
            .with_context(|| {
                format!("output slot {output_index} out of range (slot_count = {len})")
            })?
            .take()
            .with_context(|| format!("output slot {output_index} was never written"))
    }
}

/// Read a slot, failing if it is out of range or was never written.
fn read_slot<'a>(
    slots: &'a [Option<cpu_kernel::CPUFrame>],
    slot: Slot,
    op_index: usize,
    name: &str,
) -> anyhow::Result<&'a cpu_kernel::CPUFrame> {
    let index = slot.id() as usize;
    match slots.get(index) {
        Some(Some(frame)) => Ok(frame),
        Some(None) => bail!("op #{op_index} reads uninitialized slot {index} ({name})"),
        None => bail!(
            "op #{op_index} reads {name} slot {index} out of range (slot_count = {})",
            slots.len()
        ),
    }
}

/// Get mutable access to an initialized slot, for in-place ops.
fn slot_mut<'a>(
    slots: &'a mut [Option<cpu_kernel::CPUFrame>],
    slot: Slot,
    op_index: usize,
    name: &str,
) -> anyhow::Result<&'a mut cpu_kernel::CPUFrame> {
    let index = slot.id() as usize;
    let len = slots.len();
    let cell = slots.get_mut(index).with_context(|| {
        format!("op #{op_index} writes {name} slot {index} out of range (slot_count = {len})")
    })?;
    match cell {
        Some(frame) => Ok(frame),
        None => bail!("op #{op_index} modifies uninitialized slot {index} ({name})"),
    }
}

/// Write a slot, failing if it is out of range.
fn write_slot(
    slots: &mut [Option<cpu_kernel::CPUFrame>],
    slot: Slot,
    frame: cpu_kernel::CPUFrame,
    op_index: usize,
) -> anyhow::Result<()> {
    let index = slot.id() as usize;
    let len = slots.len();
    let dst = slots.get_mut(index).with_context(|| {
        format!("op #{op_index} writes slot {index} out of range (slot_count = {len})")
    })?;
    *dst = Some(frame);
    Ok(())
}

#[async_trait]
impl RenderBackend for ScalarBackend {
    async fn prepare_source(
        &self,
        from: Arc<DecodedImage>,
        transform: &MediaTransform,
        progress: Option<&OpenProgress>,
    ) -> (BackendFrame, TraceEvent) {
        let (in_w, in_h) = from.size();
        let (width, height) = transform.output_size(in_w, in_h);
        let src = from.rgba();
        let mut event = TraceEvent::new("Prepare");
        if let Some(progress) = progress {
            progress.begin(OpenStage::Preparing, 3);
        }
        event.set_param("backend", "scalar");
        event.set_param("image_w", width);
        event.set_param("image_h", height);
        let mut res = CPUFrame::new(width, height);
        for (out_y, row) in res.rgba.chunks_exact_mut(width * 4).enumerate() {
            cpu_kernel::gather_tile(row, out_y, width, src, transform, in_w, in_h);
        }
        if let Some(progress) = progress {
            progress.tick();
        }
        event.mark("Gather & convert");
        yield_now().await;
        let input_trans = self.color_pipe.get_input(from.color_profile());
        CPUColorPipeline::apply(&mut res.rgba, input_trans.as_ref());
        if let Some(progress) = progress {
            progress.tick();
        }
        event.mark("Input transform");
        if let Some(progress) = progress {
            progress.tick();
        }
        (BackendFrame::new(res), event)
    }

    async fn handle_render(
        &self,
        list: RenderList,
        render_option: OutputColorSpace,
        monitor_output_transform: MonitorOutputTransform,
        source: BackendFrame,
        progress: Option<&OpenProgress>,
    ) -> (BackendFrame, Arc<RenderedFrame>, TraceEvent) {
        let source = source.downcast::<CPUFrame>();
        let mut detail = TraceEvent::new("Critical tile");
        let output_trans = self
            .color_pipe
            .select_output(render_option, monitor_output_transform);
        detail.set_param("monitor_output_transform", output_trans.name());
        detail.set_param("backend", "scalar");
        detail.set_param("ops", list.ops.len());
        detail.set_param("slots", list.slot_count);
        detail.mark("Pool wait");

        if let Some(progress) = progress {
            progress.begin(OpenStage::Rendering, 3);
        }

        detail.mark("Execute");
        yield_now().await;
        let mut buffer = self
            .execute(list, &source)
            .unwrap_or_else(|err| panic!("scalar backend failed to render: {err:#}"));
        if let Some(progress) = progress {
            progress.tick();
        }
        yield_now().await;

        detail.mark("Output");
        output_trans.apply(&mut buffer.rgba);
        if let Some(progress) = progress {
            progress.tick();
        }
        yield_now().await;

        let mut rendered = RenderedFrame::new(buffer.width, buffer.height);
        cpu_kernel::render_frame(&buffer.rgba, true, &mut rendered.bgra, 0);
        detail.mark("Encode");
        if let Some(progress) = progress {
            progress.tick();
        }

        detail.set_param("image_w", buffer.width);
        detail.set_param("image_h", buffer.height);
        (BackendFrame::new(buffer), Arc::new(rendered), detail)
    }

    async fn handle_scope(
        &self,
        from: BackendFrame,
        width: usize,
        height: usize,
        color_space: OutputColorSpace,
    ) -> (ScopeGraph, TraceEvent) {
        let mut detail = TraceEvent::new("Scope graphs");
        detail.set_param("backend", "scalar");
        detail.set_param("width", width);
        detail.set_param("height", height);
        let frame = from.downcast::<cpu_kernel::CPUFrame>();
        yield_now().await;
        let waveform = Arc::new(cpu_kernel::waveform(
            frame.as_ref(),
            width,
            height,
            color_space,
        ));
        detail.mark("Waveform");
        yield_now().await;
        let vectorscope = Arc::new(cpu_kernel::vectorscope(
            frame.as_ref(),
            width,
            height,
            color_space,
        ));
        detail.mark("Vectorscope");
        yield_now().await;
        let (y_histogram, rgb_histogram) =
            cpu_kernel::histogram(frame.as_ref(), width, height, color_space);
        detail.mark("Histogram");
        (
            ScopeGraph {
                waveform,
                vectorscope,
                y_histogram: Arc::new(y_histogram),
                rgb_histogram: Arc::new(rgb_histogram),
            },
            detail,
        )
    }

    fn render_thumbnail(
        &self,
        from: Arc<DecodedImage>,
        monitor_output_transform: MonitorOutputTransform,
    ) -> Arc<RenderedFrame> {
        let mut buffer = CPUFrame::from_frame(&from);

        let input_trans = self.color_pipe.get_input(from.color_profile());
        CPUColorPipeline::apply(&mut buffer.rgba, input_trans.as_ref());
        let output_trans = self
            .color_pipe
            .select_output(OutputColorSpace::DisplayP3, monitor_output_transform);
        output_trans.apply(&mut buffer.rgba);
        let mut rendered = RenderedFrame::new(buffer.width, buffer.height);

        cpu_kernel::render_frame(&buffer.rgba, true, &mut rendered.bgra, 0);
        Arc::new(rendered)
    }

    fn export_frame(&self, from: BackendFrame) -> (Vec<f32>, (usize, usize)) {
        let frame = from.downcast::<cpu_kernel::CPUFrame>();
        (frame.rgba.clone(), (frame.width, frame.height))
    }
}
