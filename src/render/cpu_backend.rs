use std::sync::Arc;
use std::time::Instant;

use anyhow::Context;
use bytemuck::{cast_slice, cast_slice_mut};
use rayon::ThreadPool;
use rayon::iter::{IndexedParallelIterator, ParallelIterator};
use rayon::prelude::*;
use zstd::bulk::{Compressor, Decompressor};

use super::cpu_color_pipe::CPUColorPipeline;
use super::cpu_kernel::{self, CPUFrame};
use super::{
    BackendFrame, MediaTransform, Op, RenderBackend, RenderList, RenderedFrame, ScopeGraph,
};
use crate::media::DecodedImage;
use crate::project::{OpenProgress, OpenStage};
use crate::settings::get_settings;
use crate::trace::TraceEvent;

struct SourceChunk {
    /// Uncompressed length, in f32 values.
    len: usize,
    /// Compressed bytes
    data: Vec<u8>,
}

struct CompressedSource {
    compression_level: i32,
    width: usize,
    height: usize,
    chunk_rows: usize,
    chunks: Vec<SourceChunk>,
}

/// The cached working-space source for one media.
enum PreparedSource {
    Plain(CPUFrame),
    Compressed(CompressedSource),
}

/// The high-performance CPU backend implementation.
/// Different with ScalarBackend, this implementation introduced many optimization
/// to improve its performance on CPU.
pub struct CPUBackend {
    thread_pool: Arc<ThreadPool>,
    color_pipe: CPUColorPipeline,
}

impl CPUBackend {
    pub fn new(thread_pool: Arc<ThreadPool>) -> Self {
        let color_pipe = CPUColorPipeline::new();
        Self {
            thread_pool,
            color_pipe,
        }
    }

    fn rows_per_tile(&self, width: usize, height: usize) -> usize {
        let threads = self.thread_pool.current_num_threads();
        if width * height < 4096 {
            return height;
        };
        height.div_ceil(threads * 4).max(1)
    }

    fn execute_tile(
        &self,
        list: &RenderList,
        from: &[f32],
        cpu_frame: &mut [f32],
        rendered: &mut [u8],
        width: usize,
        height: usize,
        pixel_offset: usize,
        detail: &mut TraceEvent,
    ) -> anyhow::Result<()> {
        let tile_len = from.len();
        let RenderList {
            slot_count,
            ops,
            input,
            output,
        } = &*list;
        // TODO: Use sequent arena.
        let mut slots: Vec<Vec<f32>> = vec![vec![0.0; tile_len]; *slot_count];
        detail.mark("Alloc");
        detail.set_param("slots", *slot_count);

        // Prepare input: the source is already in working space.
        let input_index = input.id() as usize;
        let seed = slots.get_mut(input_index).with_context(|| {
            format!("input slot {input_index} out of range (slot_count = {slot_count})")
        })?;
        seed.copy_from_slice(from);
        detail.mark("Seed");

        // Execute body
        for op in ops {
            match op {
                Op::Pointwise {
                    from,
                    to,
                    operations,
                } => {
                    if from == to {
                        cpu_kernel::apply_pointwise(
                            &mut slots[from.to_index()],
                            operations,
                            width,
                            height,
                            pixel_offset,
                        );
                    } else {
                        let (target, remains) = get_mut_slot(&mut slots, to.to_index());
                        let source = get_slot(&remains, to.to_index(), from.to_index());
                        target.copy_from_slice(source);
                        cpu_kernel::apply_pointwise(
                            target,
                            operations,
                            width,
                            height,
                            pixel_offset,
                        );
                    }
                }
                Op::Merge { fg, bg, to, mode } => {
                    assert!(to != fg && to != bg);
                    let (target, remains) = get_mut_slot(&mut slots, to.to_index());
                    let foreground = get_slot(&remains, to.to_index(), fg.to_index());
                    let background = get_slot(&remains, to.to_index(), bg.to_index());
                    cpu_kernel::merge(foreground, background, *mode, target)?;
                }
                Op::Mix { base, from, to } => {
                    assert!(to != base && !from.contains(to));
                    let (target, remains) = get_mut_slot(&mut slots, to.to_index());
                    let base = get_slot(&remains, to.to_index(), base.to_index());
                    let branches: Vec<&[f32]> = from
                        .iter()
                        .map(|slot| get_slot(&remains, to.to_index(), slot.to_index()))
                        .collect();
                    cpu_kernel::mix(base, &branches, target)?;
                }
                Op::Generate { to, generator } => {
                    cpu_kernel::generate(generator, &mut slots[to.to_index()]);
                }
            }
        }
        detail.mark("Ops");
        detail.set_param("ops", ops.len());

        // Take output
        let output = &mut slots[output.id() as usize];
        self.color_pipe.apply_output(output);
        detail.mark("Output");

        cpu_frame.copy_from_slice(output);
        cpu_kernel::render_frame(output, true, rendered, pixel_offset);
        detail.mark("Encode");
        Ok(())
    }
}

struct RemainsSlot<'a> {
    before: &'a [Vec<f32>],
    after: &'a [Vec<f32>],
}

fn get_mut_slot<'a>(
    slots: &'a mut [Vec<f32>],
    index: usize,
) -> (&'a mut Vec<f32>, RemainsSlot<'a>) {
    let (left, target_and_right) = slots.split_at_mut(index);
    let (target, right) = target_and_right
        .split_first_mut()
        .expect("output slot out of range");
    (
        target,
        RemainsSlot {
            before: left,
            after: right,
        },
    )
}

fn get_slot<'a>(remains: &'a RemainsSlot, mut_index: usize, index: usize) -> &'a [f32] {
    if index < mut_index {
        &remains.before[index][..]
    } else {
        &remains.after[index - mut_index - 1][..]
    }
}

impl CPUBackend {
    fn render_plain(
        &self,
        list: RenderList,
        source: &CPUFrame,
        progress: Option<&OpenProgress>,
    ) -> (BackendFrame, Arc<RenderedFrame>, TraceEvent) {
        let (width, height) = (source.width, source.height);
        let tile_rows = self.rows_per_tile(width, height);
        let tile_pixels = tile_rows * width;
        let tile_len = tile_pixels * 4;
        let tile_count = source.rgba.len().div_ceil(tile_len);
        if let Some(progress) = progress {
            progress.begin(OpenStage::Rendering, tile_count as u32);
        }
        let threads = self.thread_pool.current_num_threads();
        let mut cpu_frame = CPUFrame::new(width, height);
        let mut rendered_frame = RenderedFrame::new(width, height);
        let render_begin = Instant::now();
        let critical = self.thread_pool.install(|| {
            let tile_progress = progress;
            source
                .rgba
                .par_chunks(tile_len)
                .zip(cpu_frame.rgba.par_chunks_mut(tile_len))
                .zip(rendered_frame.bgra.par_chunks_mut(tile_len))
                .enumerate()
                .map(move |(i, ((from, cpu_frame), rendered))| {
                    let mut detail = TraceEvent::begin_at("Critical tile", render_begin);
                    detail.set_param("index", i);
                    detail.set_param("backend", "cpu");
                    detail.set_param("variant", "plain");
                    detail.set_param("tile_count", tile_count);
                    detail.set_param("threads", threads);
                    detail.set_param("image_w", width);
                    detail.set_param("image_h", height);
                    detail.mark("Pool wait");
                    let pixel_offset = i * tile_pixels;
                    self.execute_tile(
                        &list,
                        from,
                        cpu_frame,
                        rendered,
                        width,
                        height,
                        pixel_offset,
                        &mut detail,
                    )
                    .with_context(|| format!("Failed to render render list on CPUBackend: {list}"))
                    .unwrap_or_else(|e| panic!("CPU tile failed: {e:#}"));
                    if let Some(progress) = tile_progress {
                        progress.tick();
                    }
                    detail
                })
                // Returns the last finished one
                .max_by_key(|detail| detail.total())
                .expect("render produced no tiles")
        });
        (
            BackendFrame::new(cpu_frame),
            Arc::new(rendered_frame),
            critical,
        )
    }

    fn render_compressed(
        &self,
        list: RenderList,
        source: &CompressedSource,
        progress: Option<&OpenProgress>,
    ) -> (BackendFrame, Arc<RenderedFrame>, TraceEvent) {
        let (width, height) = (source.width, source.height);
        let tile_pixels = source.chunk_rows * width;
        let tile_len = tile_pixels * 4;
        let tile_count = source.chunks.len();
        if let Some(progress) = progress {
            progress.begin(OpenStage::Rendering, tile_count as u32);
        }
        let threads = self.thread_pool.current_num_threads();
        let compression = source.compression_level;
        let mut cpu_frame = CPUFrame::new(width, height);
        let mut rendered_frame = RenderedFrame::new(width, height);
        let render_begin = Instant::now();
        let critical = self.thread_pool.install(|| {
            let tile_progress = progress;
            source
                .chunks
                .par_iter()
                .zip(cpu_frame.rgba.par_chunks_mut(tile_len))
                .zip(rendered_frame.bgra.par_chunks_mut(tile_len))
                .enumerate()
                .map(move |(i, ((chunk, cpu_frame), rendered))| {
                    let mut detail = TraceEvent::begin_at("Critical tile", render_begin);
                    detail.set_param("index", i);
                    detail.set_param("backend", "cpu");
                    detail.set_param("variant", "compressed");
                    detail.set_param("compression", compression);
                    detail.set_param("tile_count", tile_count);
                    detail.set_param("threads", threads);
                    detail.set_param("image_w", width);
                    detail.set_param("image_h", height);
                    detail.mark("Pool wait");

                    let mut tile = vec![0.0f32; chunk.len];
                    let mut decompressor = Decompressor::new().expect("create zstd decompressor");
                    decompressor
                        .decompress_to_buffer(&chunk.data, cast_slice_mut(&mut tile))
                        .unwrap_or_else(|e| panic!("decompress source chunk failed: {e}"));
                    detail.mark("Decompress");

                    let pixel_offset = i * tile_pixels;
                    self.execute_tile(
                        &list,
                        &tile,
                        cpu_frame,
                        rendered,
                        width,
                        height,
                        pixel_offset,
                        &mut detail,
                    )
                    .with_context(|| format!("Failed to render render list on CPUBackend: {list}"))
                    .unwrap_or_else(|e| panic!("CPU tile failed: {e:#}"));
                    if let Some(progress) = tile_progress {
                        progress.tick();
                    }
                    detail
                })
                // Returns the last finished one
                .max_by_key(|detail| detail.total())
                .expect("render produced no tiles")
        });
        (
            BackendFrame::new(cpu_frame),
            Arc::new(rendered_frame),
            critical,
        )
    }
}

impl RenderBackend for CPUBackend {
    fn prepare_source(
        &self,
        from: Arc<DecodedImage>,
        transform: &MediaTransform,
        progress: Option<&OpenProgress>,
    ) -> (BackendFrame, TraceEvent) {
        let (in_w, in_h) = from.size();
        let (width, height) = transform.output_size(in_w, in_h);
        let color_pipe = &self.color_pipe;
        let icc = from.icc();
        let src = from.rgba();

        let chunk_rows = self.rows_per_tile(width, height);
        let tile_len = chunk_rows * width * 4;
        let tile_count = height.div_ceil(chunk_rows);

        if let Some(progress) = progress {
            progress.begin(OpenStage::Preparing, tile_count as u32);
        }

        let (source, mut event) = match get_settings()
            .memory_expectation
            .source_cache_compression_level()
        {
            Some(level) => {
                let prepare_begin = Instant::now();
                let (chunks, mut event) = self.thread_pool.install(|| {
                    let prepared = (0..tile_count)
                        .into_par_iter()
                        .map(|tile_idx| {
                            let mut event = TraceEvent::begin_at("Prepare chunk", prepare_begin);
                            event.mark("Pool wait");
                            let start_row = tile_idx * chunk_rows;
                            let rows = chunk_rows.min(height - start_row);
                            let mut tile = vec![0.0f32; rows * width * 4];
                            cpu_kernel::gather_tile(
                                &mut tile, start_row, width, src, transform, in_w, in_h,
                            );
                            event.mark("Gather & convert");
                            color_pipe.apply_input(&mut tile, icc);
                            event.mark("Input transform");
                            if let Some(progress) = progress {
                                progress.tick();
                            }
                            let mut compressor =
                                Compressor::new(level).expect("create zstd compressor");
                            let mut data = compressor
                                .compress(cast_slice(&tile))
                                .expect("compress source chunk");
                            data.shrink_to_fit();
                            event.mark("Compress");
                            (
                                SourceChunk {
                                    len: tile.len(),
                                    data,
                                },
                                event,
                            )
                        })
                        .collect::<Vec<_>>();

                    let mut event = prepared
                        .iter()
                        .max_by_key(|(_, event)| event.total())
                        .map(|(_, event)| event.clone())
                        .expect("at least one source chunk");
                    event.set_param("chunk_count", tile_count);
                    let chunks = prepared.into_iter().map(|(chunk, _)| chunk).collect();
                    (chunks, event)
                });
                event.set_param("variant", "compressed");
                event.set_param("compression", level);
                (
                    PreparedSource::Compressed(CompressedSource {
                        compression_level: level,
                        width,
                        height,
                        chunk_rows,
                        chunks,
                    }),
                    event,
                )
            }
            None => {
                let prepare_begin = Instant::now();
                let mut frame = CPUFrame::new(width, height);
                let mut event = self.thread_pool.install(|| {
                    frame
                        .rgba
                        .par_chunks_mut(tile_len)
                        .enumerate()
                        .map(|(tile_idx, tile)| {
                            let mut event = TraceEvent::begin_at("Prepare chunk", prepare_begin);
                            event.mark("Pool wait");
                            let start_row = tile_idx * chunk_rows;
                            cpu_kernel::gather_tile(
                                tile, start_row, width, src, transform, in_w, in_h,
                            );
                            event.mark("Gather & convert");
                            color_pipe.apply_input(tile, icc);
                            event.mark("Input transform");
                            if let Some(progress) = progress {
                                progress.tick();
                            }
                            event
                        })
                        .max_by_key(|event| event.total())
                        .expect("at least one source chunk")
                });
                event.set_param("variant", "plain");
                event.set_param("chunk_count", tile_count);
                (PreparedSource::Plain(frame), event)
            }
        };

        event.set_param("backend", "cpu");
        event.set_param("threads", self.thread_pool.current_num_threads());
        event.set_param("image_w", width);
        event.set_param("image_h", height);
        (BackendFrame::new(source), event)
    }

    fn handle_render(
        &self,
        list: RenderList,
        source: BackendFrame,
        progress: Option<&OpenProgress>,
    ) -> (BackendFrame, Arc<RenderedFrame>, TraceEvent) {
        list.verify().expect("invalid render list");
        let source = source.downcast::<PreparedSource>();
        match source.as_ref() {
            PreparedSource::Plain(frame) => self.render_plain(list, frame, progress),
            PreparedSource::Compressed(compressed) => {
                self.render_compressed(list, compressed, progress)
            }
        }
    }

    /// NOTE: Since single thread is < 100ms drawing scopes, we do not use multithread to draw it.
    fn handle_scope(
        &self,
        from: BackendFrame,
        width: usize,
        height: usize,
    ) -> (ScopeGraph, TraceEvent) {
        let frame = from.downcast::<CPUFrame>();
        let spawn_at = Instant::now();
        let (
            ((waveform, waveform_event), (vectorscope, vectorscope_event)),
            ((y_histogram, rgb_histogram), histogram_event),
        ) = self.thread_pool.install(|| {
            rayon::join(
                || {
                    rayon::join(
                        || {
                            let mut event = TraceEvent::begin_at("Scope task", spawn_at);
                            event.set_param("task", "Waveform");
                            event.mark("Pool wait");
                            let waveform = cpu_kernel::waveform(frame.as_ref(), width, height);
                            event.mark("Draw");
                            (waveform, event)
                        },
                        || {
                            let mut event = TraceEvent::begin_at("Scope task", spawn_at);
                            event.set_param("task", "Vectorscope");
                            event.mark("Pool wait");
                            let vectorscope =
                                cpu_kernel::vectorscope(frame.as_ref(), width, height);
                            event.mark("Draw");
                            (vectorscope, event)
                        },
                    )
                },
                || {
                    let mut event = TraceEvent::begin_at("Scope task", spawn_at);
                    event.set_param("task", "Histogram");
                    event.mark("Pool wait");
                    let histograms = cpu_kernel::histogram(frame.as_ref(), width, height);
                    event.mark("Draw");
                    (histograms, event)
                },
            )
        });
        let mut slowest = [waveform_event, vectorscope_event, histogram_event]
            .into_iter()
            .max_by_key(|event| event.total())
            .expect("at least one scope task");
        slowest.set_param("backend", "cpu");
        slowest.set_param("width", width);
        slowest.set_param("height", height);
        (
            ScopeGraph {
                waveform: Arc::new(waveform),
                vectorscope: Arc::new(vectorscope),
                y_histogram: Arc::new(y_histogram),
                rgb_histogram: Arc::new(rgb_histogram),
            },
            slowest,
        )
    }

    /// NOTE: This is rendered in single thread.
    fn render_thumbnail(&self, from: Arc<DecodedImage>) -> Arc<RenderedFrame> {
        let mut buffer = CPUFrame::from_frame(&from);
        self.color_pipe.apply_input(&mut buffer.rgba, from.icc());
        self.color_pipe.apply_output(&mut buffer.rgba);
        let mut rendered = RenderedFrame::new(buffer.width, buffer.height);
        cpu_kernel::render_frame(&buffer.rgba, true, &mut rendered.bgra, 0);
        Arc::new(rendered)
    }
}
