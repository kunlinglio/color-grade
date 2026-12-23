use std::fmt;
use std::sync::Arc;

use anyhow::Context;
use serde::{Deserialize, Serialize};
use strum::EnumIter;

/// Render List is an important IR (Intermediate Representation) in render pipeline.
/// It contains:
/// - a sequence of Ops: instructions
/// - max slot count: max "registers" backend can prealloc in ahead
/// - input & output: calling convention, specified which slot can be used
///   for input and output
///   PS: The register move in ISA is pretty cheap but expensive in our case, so we
///       use "Configuration" over "Convention". :)
///
/// Since all backend share one Render List definition, it should not have any
/// assumption to a particular consumer.
///
/// NOTE: Every frames in Intermediate (not all Slots) should follow:
///      - AP1 Color Gamut with D60
///      - ACEScct
///      - RGBA: [f32; 4] precision with straight alpha
#[derive(Debug)]
pub struct RenderList {
    /// The frame buffers slots backend need to pre alloc.
    /// These slots will used as operands in the ops.
    pub slot_count: usize,
    pub ops: Vec<Op>,
    /// The target to copy input to.
    pub input: Slot,
    /// The source to copy output from.
    pub output: Slot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Slot(u32);

impl Slot {
    pub fn new(id: u32) -> Self {
        Self(id)
    }
    pub fn id(&self) -> u32 {
        self.0
    }
    pub fn to_index(&self) -> usize {
        self.0 as usize
    }
    fn inside(&self, slot_count: usize) -> bool {
        (self.0 as usize) < slot_count
    }
}

impl fmt::Display for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "%{}", self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, EnumIter, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    /// Put fg above bg
    #[default]
    Normal,
    Add,
    Subtract,
    Multiply,
    Screen,
    Overlay,
    Difference,
    Darken,
    Lighten,
}

impl fmt::Display for BlendMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            BlendMode::Normal => "normal",
            BlendMode::Add => "add",
            BlendMode::Subtract => "subtract",
            BlendMode::Multiply => "multiply",
            BlendMode::Screen => "screen",
            BlendMode::Overlay => "overlay",
            BlendMode::Difference => "difference",
            BlendMode::Darken => "darken",
            BlendMode::Lighten => "lighten",
        };
        f.write_str(name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PointwiseOp {
    Exposure(f32),
    Contrast {
        contrast: f32,
        pivot: f32,
    },
    Saturation(f32),
    WhiteBalance {
        // For print
        temperature: f32,
        tint: f32,
        /// White balance matrix in *linear* AP1.
        /// The real used payload
        matrix: [[f32; 3]; 3],
    },
    ColorOffset {
        dr: f32,
        dg: f32,
        db: f32,
        mask: BrightnessMask,
        /// Shadow/midtone boundary in stops relative to middle gray.
        shadow_stop: f32,
        /// Midtone/highlight boundary in stops relative to middle gray.
        highlight_stop: f32,
        /// Width of each zone's smooth transition, in stops.
        falloff_stop: f32,
    },
    /// Per-channel tone curves, baked into composite lookup tables mapping
    /// ACEScct -> ACEScct over a fixed stops range
    ToneCurve {
        /// ACEScct value mapped to the curve's x = 0
        min: f32,
        /// ACEScct per LUT entry: `(max - min) / (len - 1)`.
        step: f32,
        r: Option<Arc<[f32]>>,
        g: Option<Arc<[f32]>>,
        b: Option<Arc<[f32]>>,
        w: Option<Arc<[f32]>>,
    },
    /// Darken pixels toward the frame edges.
    Vignette {
        amount: f32,
        inner_radius: f32,
        softness: f32,
        ratio: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BrightnessMask {
    Global,
    Shadows,
    Midtones,
    Highlights,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Generator {
    /// A flat color already converted into the working space (ACEScct).
    Solid { color: [f32; 4] },
}

#[derive(Debug)]
pub enum Op {
    /// TODO: Make input and output convert a legal pointwise op.
    ///       e.g. u8 -> f32 ... f32 -> u8
    Pointwise {
        from: Slot,
        to: Slot,
        operations: Vec<PointwiseOp>,
    },
    Merge {
        fg: Slot,
        bg: Slot,
        to: Slot,
        mode: BlendMode,
    },
    Mix {
        base: Slot,
        from: Vec<Slot>,
        to: Slot,
    },
    Generate {
        to: Slot,
        generator: Generator,
    },
}

impl RenderList {
    /// Verify that every op only uses in-range slots, does not alias its
    /// destination with an operand it reads, and is otherwise well formed.
    pub fn verify(&self) -> anyhow::Result<()> {
        self.check_slot(&self.input, "input")?;
        self.check_slot(&self.output, "output")?;
        for (index, op) in self.ops.iter().enumerate() {
            self.verify_op(op)
                .with_context(|| format!("invalid op #{index}: {op:?}"))?;
        }
        Ok(())
    }

    fn verify_op(&self, op: &Op) -> anyhow::Result<()> {
        match op {
            Op::Pointwise {
                from,
                to,
                operations,
            } => {
                self.check_slot(from, "from")?;
                self.check_slot(to, "to")?;
                anyhow::ensure!(
                    !operations.is_empty(),
                    "Pointwise must contain at least one operation"
                );
            }
            Op::Merge { fg, bg, to, .. } => {
                self.check_slot(fg, "fg")?;
                self.check_slot(bg, "bg")?;
                self.check_slot(to, "to")?;
                anyhow::ensure!(
                    to != fg && to != bg,
                    "Merge destination {to} must differ from its operands \
                     (fg = {fg}, bg = {bg})"
                );
            }
            Op::Mix { base, from, to } => {
                self.check_slot(base, "base")?;
                anyhow::ensure!(from.len() >= 2, "Mix requires at least two branches");
                for (index, slot) in from.iter().enumerate() {
                    self.check_slot(slot, &format!("from: %{index}"))?;
                }
                self.check_slot(to, "to")?;
                anyhow::ensure!(
                    to != base,
                    "Mix destination {to} must differ from its base {base}"
                );
                anyhow::ensure!(
                    !from.contains(&to),
                    "Mix destination {to} must not be one of its branches"
                );
            }
            Op::Generate { to, .. } => {
                self.check_slot(to, "to")?;
            }
        }
        Ok(())
    }

    fn check_slot(&self, slot: &Slot, name: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            slot.inside(self.slot_count),
            "{name} slot {} is out of range (slot_count = {})",
            slot.id(),
            self.slot_count
        );
        Ok(())
    }

    pub fn identity() -> Self {
        RenderList {
            slot_count: 1,
            ops: Vec::new(),
            input: Slot::new(0),
            output: Slot::new(0),
        }
    }
}

impl fmt::Display for PointwiseOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PointwiseOp::Exposure(value) => write!(f, "exposure({value:?})"),
            PointwiseOp::Contrast { contrast, pivot } => {
                write!(f, "contrast({contrast:?}, pivot={pivot:?})")
            }
            PointwiseOp::Saturation(value) => write!(f, "saturation({value:?})"),
            PointwiseOp::WhiteBalance {
                temperature, tint, ..
            } => write!(f, "white_balance(temp={temperature:?}, tint={tint:?})"),
            PointwiseOp::ColorOffset {
                dr,
                dg,
                db,
                mask,
                shadow_stop,
                highlight_stop,
                falloff_stop,
            } => {
                write!(
                    f,
                    "color_offset(dr={dr}, dg={dg}, db={db}, mask={}, shadow_stop={shadow_stop}, highlight_stop={highlight_stop}, falloff_stop={falloff_stop})",
                    match mask {
                        BrightnessMask::Global => "global",
                        BrightnessMask::Highlights => "highlights",
                        BrightnessMask::Midtones => "midtones",
                        BrightnessMask::Shadows => "shadows",
                    }
                )
            }
            PointwiseOp::ToneCurve {
                min,
                step,
                r,
                g,
                b,
                w,
            } => {
                write!(
                    f,
                    "tone_curve(min={min}, step={step}, r={}, g={}, b={}, w={})",
                    r.as_deref().map_or(0, |s| s.len()),
                    g.as_deref().map_or(0, |s| s.len()),
                    b.as_deref().map_or(0, |s| s.len()),
                    w.as_deref().map_or(0, |s| s.len()),
                )
            }
            PointwiseOp::Vignette {
                amount,
                inner_radius,
                softness,
                ratio,
            } => write!(
                f,
                "vignette(amount={amount}, inner_radius={inner_radius}, softness={softness}, ratio={ratio})"
            ),
        }
    }
}

impl fmt::Display for RenderList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "render_list({}, slots = {}) {{",
            self.input, self.slot_count
        )?;
        for op in &self.ops {
            match op {
                Op::Pointwise {
                    from,
                    to,
                    operations,
                } => {
                    write!(f, "  {to} = pointwise [")?;
                    for (index, operation) in operations.iter().enumerate() {
                        if index != 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{operation}")?;
                    }
                    writeln!(f, "] {from}")?;
                }
                Op::Merge { fg, bg, to, mode } => {
                    writeln!(f, "  {to} = merge.{mode} {bg}, {fg}")?;
                }
                Op::Mix { base, from, to } => {
                    write!(f, "  {to} = mix base {base}, branches [")?;
                    for (index, branch) in from.iter().enumerate() {
                        if index != 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{branch}")?;
                    }
                    writeln!(f, "]")?;
                }
                Op::Generate { to, generator } => match generator {
                    Generator::Solid { color } => {
                        writeln!(f, "  {to} = generate.solid({color:?})")?;
                    }
                },
            }
        }
        writeln!(f, "  ret {}", self.output)?;
        write!(f, "}}")
    }
}
