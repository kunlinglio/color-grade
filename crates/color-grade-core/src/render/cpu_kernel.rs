use std::ops::RangeInclusive;

use xxhash_rust::xxh3::xxh3_64;

use super::{BlendMode, Generator, MediaTransform, OutputColorSpace, PointwiseOp, RenderedFrame};
use crate::color::aces_cct;
use crate::math::fast;
use crate::media::DecodedImage;
use crate::render::BrightnessMask;

/// Fixed 129^3 RGB LUT
///
/// `index = (r * 129 + g) * 129 + b`.
pub(super) struct Lut129 {
    min: f32,
    scale: f32,
    rgb: Box<[[f32; 3]; Lut129::LEN]>,
}

impl Lut129 {
    pub(super) const SIZE: usize = 129;
    pub(super) const LEN: usize = Self::SIZE * Self::SIZE * Self::SIZE;

    pub(super) fn new(
        range: RangeInclusive<f32>,
        mut transform: impl FnMut(&mut [[f32; 3]]) -> anyhow::Result<()>,
    ) -> anyhow::Result<Self> {
        const BLOCK_PIXELS: usize = 4096;

        let (min, max) = range.into_inner();
        let scale = (Self::SIZE - 1) as f32 / (max - min);
        anyhow::ensure!(
            min.is_finite() && max.is_finite() && max > min && scale.is_finite() && scale > 0.0,
            "Invalid LUT input range",
        );
        let mut rgb = vec![[0.0; 3]; Self::LEN].into_boxed_slice();
        for (block, samples) in rgb.chunks_mut(BLOCK_PIXELS).enumerate() {
            for (i, sample) in samples.iter_mut().enumerate() {
                let index = block * BLOCK_PIXELS + i;
                let coordinates = [
                    index / (Self::SIZE * Self::SIZE),
                    (index / Self::SIZE) % Self::SIZE,
                    index % Self::SIZE,
                ];
                *sample = coordinates.map(|coordinate| {
                    min + coordinate as f32 / (Self::SIZE - 1) as f32 * (max - min)
                });
            }
            transform(samples)?;
            anyhow::ensure!(
                samples.iter().flatten().all(|v| v.is_finite()),
                "Non-finite LUT sample"
            );
        }
        let rgb = rgb.try_into().unwrap();
        Ok(Self { min, scale, rgb })
    }

    #[inline(always)]
    pub(super) fn sample(&self, rgb: [f32; 3]) -> [f32; 3] {
        let mut base = [0; 3];
        let mut fraction = [0.0; 3];
        for c in 0..3 {
            let position = ((rgb[c] - self.min) * self.scale).clamp(0.0, (Self::SIZE - 1) as f32);
            base[c] = (position as usize).min(Self::SIZE - 2);
            fraction[c] = position - base[c] as f32;
        }
        // Sort fractional coordinates to select one of the six tetrahedra.
        let mut axes = [0, 1, 2];
        if fraction[axes[0]] < fraction[axes[1]] {
            axes.swap(0, 1);
        }
        if fraction[axes[1]] < fraction[axes[2]] {
            axes.swap(1, 2);
        }
        if fraction[axes[0]] < fraction[axes[1]] {
            axes.swap(0, 1);
        }
        let strides = [Self::SIZE * Self::SIZE, Self::SIZE, 1];
        let i0 = base[0] * strides[0] + base[1] * strides[1] + base[2];
        let i1 = i0 + strides[axes[0]];
        let i2 = i1 + strides[axes[1]];
        let i3 = i0 + strides.iter().sum::<usize>();
        std::array::from_fn(|c| {
            let [a, b, d, e] = [
                self.rgb[i0][c],
                self.rgb[i1][c],
                self.rgb[i2][c],
                self.rgb[i3][c],
            ];
            a + fraction[axes[0]] * (b - a)
                + fraction[axes[1]] * (d - b)
                + fraction[axes[2]] * (e - d)
        })
    }
}

#[inline(always)]
pub(super) fn apply_lut(rgba: &mut [f32], lut: &Lut129) {
    assert!(rgba.len().is_multiple_of(4));
    for px in rgba.chunks_exact_mut(4) {
        let rgb = lut.sample([px[0], px[1], px[2]]);
        px[..3].copy_from_slice(&rgb);
    }
}

/// Intermediate frame representation used between processing steps.
#[derive(Clone, Debug)]
pub(super) struct CPUFrame {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) rgba: Vec<f32>,
}

impl CPUFrame {
    pub(super) fn new(width: usize, height: usize) -> Self {
        let rgba = vec![0.0f32; width * height * 4];
        CPUFrame {
            width,
            height,
            rgba,
        }
    }
    pub(super) fn set_alpha(&mut self) {
        for px in self.rgba.chunks_exact_mut(4) {
            px[3] = 1.0; // let alpha = 1
        }
    }
    /// Convert to f32 and normalize
    pub(super) fn from_frame(frame: &DecodedImage) -> Self {
        let (width, height) = frame.size();
        CPUFrame {
            rgba: frame
                .rgba()
                .iter()
                .map(|&e| e as f32 / u16::MAX as f32)
                .collect(),
            width,
            height,
        }
    }
}

/// Gather one tile of output pixels from the source, applying the geometric
/// transform while converting u16 -> f32.
pub(super) fn gather_tile(
    tile: &mut [f32],
    start_row: usize,
    out_w: usize,
    src: &[u16],
    transform: &MediaTransform,
    in_w: usize,
    in_h: usize,
) {
    if transform.is_identity() {
        let start = start_row * in_w * 4;
        for (dst, &value) in tile.iter_mut().zip(&src[start..]) {
            *dst = value as f32 / u16::MAX as f32;
        }
        return;
    }
    for (row_idx, tile_row) in tile.chunks_exact_mut(out_w * 4).enumerate() {
        let out_y = start_row + row_idx;
        for (out_x, px) in tile_row.chunks_exact_mut(4).enumerate() {
            let (in_x, in_y) = transform.map(out_x, out_y, in_w, in_h);
            let in_index = (in_y * in_w + in_x) * 4;
            for channel in 0..4 {
                px[channel] = src[in_index + channel] as f32 / u16::MAX as f32;
            }
        }
    }
}

pub(super) fn apply_pointwise(
    buffer: &mut [f32],
    operations: &[PointwiseOp],
    width: usize,
    height: usize,
    // The first pixel's index in the whole pixture
    start_index: usize,
) {
    let half_w = width as f32 * 0.5;
    let half_h = height as f32 * 0.5;
    for (local_index, px) in buffer.chunks_exact_mut(4).enumerate() {
        for operation in operations {
            match operation {
                PointwiseOp::Exposure(exposure) => {
                    let factor = fast::exp2(*exposure);
                    for c in &mut px[0..3] {
                        *c = aces_cct::from_linear(aces_cct::to_linear(*c) * factor);
                    }
                }
                // Contrast is a slope in log, so it needs no trip to linear.
                PointwiseOp::Contrast { contrast, pivot } => {
                    for c in &mut px[0..3] {
                        *c = (*c - pivot) * contrast + pivot;
                    }
                }
                PointwiseOp::Saturation(saturation) => {
                    let lin = [
                        aces_cct::to_linear(px[0]),
                        aces_cct::to_linear(px[1]),
                        aces_cct::to_linear(px[2]),
                    ];
                    let y = aces_cct::luma(lin[0], lin[1], lin[2]);
                    for i in 0..3 {
                        px[i] = aces_cct::from_linear(y + saturation * (lin[i] - y));
                    }
                }
                PointwiseOp::WhiteBalance { matrix, .. } => {
                    let lin = [
                        aces_cct::to_linear(px[0]),
                        aces_cct::to_linear(px[1]),
                        aces_cct::to_linear(px[2]),
                    ];
                    let out = aces_cct::apply_white_balance_matrix(matrix, lin);
                    px[0] = aces_cct::from_linear(out[0]);
                    px[1] = aces_cct::from_linear(out[1]);
                    px[2] = aces_cct::from_linear(out[2]);
                }
                PointwiseOp::ColorOffset {
                    dr,
                    dg,
                    db,
                    mask,
                    shadow_stop,
                    highlight_stop,
                    falloff_stop,
                } => {
                    // 0                                                               1
                    // [                                                               ]
                    //              ^      ^                  ^        ^
                    //            s lo    s hi               h lo     h hi
                    // [------------|      ]                                              Shadow Mask
                    //              [      |------------------|        ]                  Midtone Mask
                    //                                        [        |---------------]  Highlight Mask
                    let shadow_lo = aces_cct::cct_from_stops(*shadow_stop - *falloff_stop);
                    let shadow_hi = aces_cct::cct_from_stops(*shadow_stop + *falloff_stop);
                    let highlight_lo = aces_cct::cct_from_stops(*highlight_stop - *falloff_stop);
                    let highlight_hi = aces_cct::cct_from_stops(*highlight_stop + *falloff_stop);
                    let delta = [*dr, *dg, *db];

                    let mut weights = [0.0f32; 3];
                    // Calculate weights per channel for better color wheel UX
                    for i in 0..3 {
                        let value = px[i];
                        let shadows = 1.0 - smoothstep(shadow_lo, shadow_hi, value);
                        let highlights = smoothstep(highlight_lo, highlight_hi, value);
                        weights[i] = match mask {
                            BrightnessMask::Global => 1.0,
                            BrightnessMask::Shadows => shadows,
                            BrightnessMask::Highlights => highlights,
                            BrightnessMask::Midtones => (1.0 - shadows) * (1.0 - highlights),
                        };
                    }

                    let lin = [
                        aces_cct::to_linear(px[0]),
                        aces_cct::to_linear(px[1]),
                        aces_cct::to_linear(px[2]),
                    ];
                    let original_luma = aces_cct::luma(lin[0], lin[1], lin[2]);
                    let mut adjusted = [
                        aces_cct::to_linear(px[0] + delta[0] * weights[0]),
                        aces_cct::to_linear(px[1] + delta[1] * weights[1]),
                        aces_cct::to_linear(px[2] + delta[2] * weights[2]),
                    ];
                    let adjusted_luma = aces_cct::luma(adjusted[0], adjusted[1], adjusted[2]);
                    if original_luma > 0.0 && adjusted_luma > 0.0 {
                        let scale = original_luma / adjusted_luma;
                        for channel in &mut adjusted {
                            *channel *= scale;
                        }
                    }
                    px[0] = aces_cct::from_linear(adjusted[0]);
                    px[1] = aces_cct::from_linear(adjusted[1]);
                    px[2] = aces_cct::from_linear(adjusted[2]);
                }
                PointwiseOp::ToneCurve {
                    min,
                    step,
                    r,
                    g,
                    b,
                    w,
                } => {
                    let min = *min;
                    let step = *step;
                    if let Some(lut) = r {
                        px[0] = lut_lookup(lut, min, step, px[0]);
                    }
                    if let Some(lut) = g {
                        px[1] = lut_lookup(lut, min, step, px[1]);
                    }
                    if let Some(lut) = b {
                        px[2] = lut_lookup(lut, min, step, px[2]);
                    }

                    if let Some(lut) = w {
                        let lin = [
                            aces_cct::to_linear(px[0]),
                            aces_cct::to_linear(px[1]),
                            aces_cct::to_linear(px[2]),
                        ];
                        let y = aces_cct::luma(lin[0], lin[1], lin[2]);
                        if y > 0.0 {
                            let y_cct = aces_cct::from_linear(y);
                            let mapped = lut_lookup(lut, min, step, y_cct);
                            let scale = aces_cct::to_linear(mapped) / y;
                            px[0] = aces_cct::from_linear(lin[0] * scale);
                            px[1] = aces_cct::from_linear(lin[1] * scale);
                            px[2] = aces_cct::from_linear(lin[2] * scale);
                        }
                    }
                }
                PointwiseOp::Vignette {
                    amount,
                    inner_radius,
                    softness,
                    ratio,
                } => {
                    let (amount, inner_radius, softness, ratio) =
                        (*amount, *inner_radius, *softness, *ratio);
                    let ratio = ratio.max(1e-3);
                    let d_max = (half_w / ratio).hypot(half_h);
                    let index = start_index + local_index;
                    let x = (index % width) as f32 + 0.5;
                    let y = (index / width) as f32 + 0.5;
                    let d = ((x - half_w) / ratio).hypot(y - half_h) / d_max;
                    let end = inner_radius + softness.max(1e-4);
                    let t = smoothstep(inner_radius, end, d);
                    let factor = fast::exp2(-amount * t);
                    for c in &mut px[0..3] {
                        *c = aces_cct::from_linear(aces_cct::to_linear(*c) * factor);
                    }
                }
            }
        }
    }
}

#[inline(always)]
fn lut_lookup(lut: &[f32], min: f32, step: f32, x: f32) -> f32 {
    let t = ((x - min) / step).clamp(0.0, (lut.len() - 1) as f32);
    let i = (t as usize).min(lut.len() - 2);
    let f = t - i as f32;
    lut[i] + (lut[i + 1] - lut[i]) * f
}

#[inline(always)]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn generate(generator: &Generator, buffer: &mut [f32]) {
    assert!(buffer.len().is_multiple_of(4));
    match generator {
        Generator::Solid { color } => {
            for px in buffer.chunks_exact_mut(4) {
                px.copy_from_slice(color);
            }
        }
    }
}

pub(super) fn mix(base: &[f32], branches: &[&[f32]], output: &mut [f32]) -> anyhow::Result<()> {
    anyhow::ensure!(branches.len() >= 2, "Mix requires at least two branches");
    anyhow::ensure!(
        output.len() % 4 == 0
            && base.len() == output.len()
            && branches.iter().all(|b| b.len() == output.len()),
        "mix buffers must have the same length"
    );

    for (i, out_px) in output.chunks_exact_mut(4).enumerate() {
        let index = i * 4;
        out_px[0] = base[index];
        out_px[1] = base[index + 1];
        out_px[2] = base[index + 2];
        out_px[3] = base[index + 3];
        for branch in branches {
            out_px[0] += branch[index] - base[index];
            out_px[1] += branch[index + 1] - base[index + 1];
            out_px[2] += branch[index + 2] - base[index + 2];
        }
    }

    Ok(())
}

#[inline]
fn blend_channel(background: f32, foreground: f32, mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Normal => foreground,
        BlendMode::Add => background + foreground,
        BlendMode::Subtract => background - foreground,
        BlendMode::Multiply => background * foreground,
        BlendMode::Screen => 1.0 - (1.0 - background) * (1.0 - foreground),
        BlendMode::Overlay => {
            if background <= 0.5 {
                2.0 * background * foreground
            } else {
                1.0 - 2.0 * (1.0 - background) * (1.0 - foreground)
            }
        }
        BlendMode::Difference => (background - foreground).abs(),
        BlendMode::Darken => background.min(foreground),
        BlendMode::Lighten => background.max(foreground),
    }
}

/// Composite straight-alpha `foreground` over `background` using `mode`.
/// RGB inputs and output are encoded as ACEScct, but blending and alpha
/// compositing are evaluated in linear AP1.
pub(super) fn merge(
    foreground: &[f32],
    background: &[f32],
    mode: BlendMode,
    to: &mut [f32],
) -> anyhow::Result<()> {
    anyhow::ensure!(
        to.len().is_multiple_of(4) && foreground.len() == to.len() && background.len() == to.len(),
        "merge buffers must have the same RGBA length"
    );

    for ((output_px, background_px), foreground_px) in to
        .chunks_exact_mut(4)
        .zip(background.chunks_exact(4))
        .zip(foreground.chunks_exact(4))
    {
        let background_alpha = background_px[3].clamp(0.0, 1.0);
        let foreground_alpha = foreground_px[3].clamp(0.0, 1.0);
        let output_alpha = foreground_alpha + background_alpha * (1.0 - foreground_alpha);

        for channel in 0..3 {
            let background_color = aces_cct::to_linear(background_px[channel]);
            let foreground_color = aces_cct::to_linear(foreground_px[channel]);
            let blended = blend_channel(background_color, foreground_color, mode);
            let premultiplied = background_color * background_alpha * (1.0 - foreground_alpha)
                + foreground_color * foreground_alpha * (1.0 - background_alpha)
                + blended * foreground_alpha * background_alpha;

            output_px[channel] = if output_alpha > f32::EPSILON {
                aces_cct::from_linear(premultiplied / output_alpha)
            } else {
                aces_cct::from_linear(0.0)
            };
        }
        output_px[3] = output_alpha;
    }
    Ok(())
}

pub(super) fn histogram(
    from: &CPUFrame,
    width: usize,
    height: usize,
    color_space: OutputColorSpace,
) -> (RenderedFrame, RenderedFrame) {
    assert!(width > 0 && height > 0);
    // Analyze
    let mut r_hist = vec![0 as usize; width];
    let mut g_hist = vec![0 as usize; width];
    let mut b_hist = vec![0 as usize; width];
    let mut y_hist = vec![0 as usize; width];

    for px in from.rgba.chunks_exact(4) {
        let to_slot = |x: f32| {
            (x / 1.0 * (width - 1) as f32)
                .round()
                .clamp(0.0, (width - 1) as f32) as usize
        };
        let y = to_slot(color_space.luma(px[0], px[1], px[2]));
        let r = to_slot(px[0]);
        let g = to_slot(px[1]);
        let b = to_slot(px[2]);

        y_hist[y] += 1;
        r_hist[r] += 1;
        g_hist[g] += 1;
        b_hist[b] += 1;
    }
    // Draw
    // 1. calculate max height
    let rgb_max_height = r_hist
        .iter()
        .chain(g_hist.iter())
        .chain(b_hist.iter())
        .copied()
        .max()
        .unwrap_or(0);
    let y_max_height = y_hist.iter().copied().max().unwrap_or(0);
    let mut rgb_buffer = CPUFrame::new(width, height);
    let mut y_buffer = CPUFrame::new(width, height);
    rgb_buffer.set_alpha();
    y_buffer.set_alpha();

    // 2. calculate bar height for each channel
    if rgb_max_height != 0 {
        r_hist.iter_mut().for_each(|col| {
            *col = (*col as f32 / rgb_max_height as f32 * (height - 1) as f32).round() as usize
        });
        g_hist.iter_mut().for_each(|col| {
            *col = (*col as f32 / rgb_max_height as f32 * (height - 1) as f32).round() as usize
        });
        b_hist.iter_mut().for_each(|col| {
            *col = (*col as f32 / rgb_max_height as f32 * (height - 1) as f32).round() as usize
        });
    }
    if y_max_height != 0 {
        y_hist.iter_mut().for_each(|col| {
            *col = (*col as f32 / y_max_height as f32 * (height - 1) as f32).round() as usize
        });
    }

    // 3. fill pixels
    if rgb_max_height != 0 {
        r_hist.iter().enumerate().for_each(|(x, bar_height)| {
            for row in 0..*bar_height {
                let y = height - 1 - row;
                let index = 4 * (y * width + x);
                rgb_buffer.rgba[index + 0] = 1.0;
            }
        });
        g_hist.iter().enumerate().for_each(|(x, bar_height)| {
            for row in 0..*bar_height {
                let y = height - 1 - row;
                let index = 4 * (y * width + x);
                rgb_buffer.rgba[index + 1] = 1.0;
            }
        });
        b_hist.iter().enumerate().for_each(|(x, bar_height)| {
            for row in 0..*bar_height {
                let y = height - 1 - row;
                let index = 4 * (y * width + x);
                rgb_buffer.rgba[index + 2] = 1.0;
            }
        });
    }
    if y_max_height != 0 {
        y_hist.iter().enumerate().for_each(|(x, bar_height)| {
            for row in 0..*bar_height {
                let y = height - 1 - row;
                let index = 4 * (y * width + x);
                y_buffer.rgba[index + 0] = 1.0;
                y_buffer.rgba[index + 1] = 1.0;
                y_buffer.rgba[index + 2] = 1.0;
            }
        });
    }
    let y_rendered = {
        let mut rendered = RenderedFrame::new(y_buffer.width, y_buffer.height);
        render_frame(&y_buffer.rgba, false, &mut rendered.bgra, 0);
        rendered
    };
    let rgb_rendered = {
        let mut rendered = RenderedFrame::new(rgb_buffer.width, rgb_buffer.height);
        render_frame(&rgb_buffer.rgba, false, &mut rendered.bgra, 0);
        rendered
    };
    (y_rendered, rgb_rendered)
}

pub(super) fn waveform(
    from: &CPUFrame,
    width: usize,
    height: usize,
    color_space: OutputColorSpace,
) -> RenderedFrame {
    assert!(width > 0 && height > 0);
    // TODO: Support RGB waveform
    // Analyze
    let mut density = vec![0u32; width * height];
    for row in from.rgba.chunks_exact(4 * from.width) {
        for (x, px) in row.chunks_exact(4).enumerate() {
            let y = color_space.luma(px[0], px[1], px[2]);
            let scope_x = x * width / from.width;
            let normalized_y = (y / 1.0).clamp(0.0, 1.0);
            let scope_y = ((1.0 - normalized_y) * (height - 1) as f32).round() as usize;
            density[scope_y * width + scope_x] += 1;
        }
    }
    // Draw
    let max_density = density.iter().copied().max().unwrap_or(0);
    let mut buffer = CPUFrame::new(width, height);
    buffer.set_alpha();
    if max_density == 0 {
        let mut rendered = RenderedFrame::new(buffer.width, buffer.height);
        render_frame(&buffer.rgba, false, &mut rendered.bgra, 0);
        return rendered;
    }
    for (y, row) in density.chunks_exact(width).enumerate() {
        for (x, p) in row.iter().enumerate() {
            let density = (1.0 + *p as f32).ln() / (1.0 + max_density as f32).ln();
            let index = (y * width + x) * 4;
            buffer.rgba[index] = density;
            buffer.rgba[index + 1] = density;
            buffer.rgba[index + 2] = density;
        }
    }

    let mut rendered = RenderedFrame::new(buffer.width, buffer.height);
    render_frame(&buffer.rgba, false, &mut rendered.bgra, 0);
    return rendered;
}

pub(super) fn vectorscope(
    from: &CPUFrame,
    width: usize,
    height: usize,
    color_space: OutputColorSpace,
) -> RenderedFrame {
    assert!(width > 0 && height > 0);
    // Analyze
    let size = width.min(height);
    let radius = (size - 1) as f32 / 2.0;
    let center_x = (width - 1) as f32 / 2.0;
    let center_y = (height - 1) as f32 / 2.0;
    let mut density = vec![0u32; width * height];
    for row in from.rgba.chunks_exact(4 * from.width) {
        for px in row.chunks_exact(4) {
            let (cb, cr) = color_space.to_cb_cr(px[0], px[1], px[2]);
            let x = center_x + cb * radius;
            let y = center_y - cr * radius;
            let x = x.round().clamp(0.0, (width - 1) as f32) as usize;
            let y = y.round().clamp(0.0, (height - 1) as f32) as usize;
            density[y * width + x] += 1;
        }
    }
    // Draw
    let mut buffer = CPUFrame::new(width, height);
    buffer.set_alpha();
    let max_density = density.iter().copied().max().unwrap_or(0);
    if max_density == 0 {
        let mut rendered = RenderedFrame::new(buffer.width, buffer.height);
        render_frame(&buffer.rgba, false, &mut rendered.bgra, 0);
        return rendered;
    }
    for (py, row) in density.chunks_exact(width).enumerate() {
        for (px, p) in row.iter().enumerate() {
            let cb = (px as f32 - center_x) / radius;
            let cr = (center_y - py as f32) / radius;
            let (r, g, b) = color_space.from_cb_cr(0.5, cb, cr);
            let (r, g, b) = (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
            // Improve brightness for readability
            let max_channel = r.max(g).max(b);
            let scale = if max_channel > f32::EPSILON {
                1.0 / max_channel
            } else {
                0.0
            };
            let density = (1.0 + *p as f32).ln() / (1.0 + max_density as f32).ln();
            let index = (py * width + px) * 4;
            buffer.rgba[index] = r * density * scale;
            buffer.rgba[index + 1] = g * density * scale;
            buffer.rgba[index + 2] = b * density * scale;
        }
    }
    let mut rendered = RenderedFrame::new(buffer.width, buffer.height);
    render_frame(&buffer.rgba, false, &mut rendered.bgra, 0);
    rendered
}

/// Rendered a internal ScalarFrame into a RenderedFrame for screen.
/// Since RenderedFrame uses 8 bit, we need to add some noise.
pub(super) fn render_frame(frame: &[f32], add_noise: bool, to: &mut [u8], index_offset: usize) {
    assert_eq!(
        to.len(),
        frame.len(),
        "render destination length must match the source RGBA length"
    );
    #[inline(always)]
    fn convert(point: f32, noise: f32) -> u8 {
        (point.clamp(0.0, 1.0) * 255.0 + noise)
            .round()
            .clamp(0.0, 255.0) as u8
    }
    if add_noise {
        for (index, px) in frame.chunks_exact(4).enumerate() {
            let noise = tpdf_noise((index + index_offset) as u64);
            to[index * 4] = convert(px[2], noise); // B
            to[index * 4 + 1] = convert(px[1], noise); // G
            to[index * 4 + 2] = convert(px[0], noise); // R
            to[index * 4 + 3] = convert(px[3], noise); // A
        }
    } else {
        for (index, px) in frame.chunks_exact(4).enumerate() {
            to[index * 4] = convert(px[2], 0.0); // B
            to[index * 4 + 1] = convert(px[1], 0.0); // G
            to[index * 4 + 2] = convert(px[0], 0.0); // R
            to[index * 4 + 3] = convert(px[3], 0.0); // A
        }
    }
}

#[inline(always)]
fn tpdf_noise(key: u64) -> f32 {
    let hash = xxh3_64(&key.to_le_bytes());

    let u1 = (hash & 0xffff) as f32 * (1.0 / 65536.0);
    let u2 = ((hash >> 16) & 0xffff) as f32 * (1.0 / 65536.0);
    u1 + u2 - 1.0
}
