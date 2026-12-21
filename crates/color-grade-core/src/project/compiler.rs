use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use anyhow::Context;

use super::{GeneratorNodeKind, NodeKind, NormalNodeAttr, Source, Workflow};
use crate::color::{aces_cct, curve, hsv};
use crate::math::spline;
use crate::project::workflow::MergeNodeKind;
use crate::render::{
    self, BlendMode, BrightnessMask, CPUColorPipeline, Op, PointwiseOp, RenderList, Slot,
};

pub(super) struct Compiler {
    optimize: bool,
}

impl Compiler {
    pub(super) fn new(optimize: bool) -> Self {
        Self { optimize }
    }

    pub(super) fn compile(
        &self,
        workflow: &Workflow,
        color_pipe: &CPUColorPipeline,
    ) -> anyhow::Result<RenderList> {
        // Stage 1: Validate workflow
        let Some(useful_nodes) = workflow.prepare_compile() else {
            // not finished, give up compiling
            anyhow::bail!("Workflow not finished");
        };

        // Stage 2: Lower workflow to IR
        let ir = Lowerer::new(workflow, useful_nodes, color_pipe)
            .lower()?
            .verify()?;

        // Stage 3: Optimize pass
        let ir = if self.optimize {
            let ir = PointwiseFusing::new(ir).optimize()?.verify()?;
            DeadCodeElimination::new(ir).optimize()?.verify()?
        } else {
            ir
        };
        let ir = ir.verify_materializable()?;

        // Stage 4: Schedule instructions
        let sequence = ir.schedule()?;

        // Stage 5: Materialize IR with scheduled sequence.
        //      Do slot allocation ("Reg allocation") here.
        Materializer::new(&ir, sequence).materialize()
    }
}

struct DeadCodeElimination {
    ir: IR,
}

impl DeadCodeElimination {
    fn new(ir: IR) -> Self {
        Self { ir }
    }

    fn optimize(mut self) -> anyhow::Result<IR> {
        let def_use = IRDefUse::build(&self.ir)?;
        let live = def_use.live_instructions(&self.ir)?;
        for (index, instruction) in self.ir.instructions.iter_mut().enumerate() {
            if instruction.is_some() && !live.contains(&InstructionId(index)) {
                *instruction = None;
            }
        }
        Ok(self.ir)
    }
}

struct PointwiseFusing {
    ir: IR,
}

impl PointwiseFusing {
    pub fn new(ir: IR) -> Self {
        Self { ir }
    }
    pub fn optimize(mut self) -> anyhow::Result<IR> {
        let mut def_use = IRDefUse::build(&self.ir)?;
        for instruction_id in self.ir.schedule()? {
            let pre_instruction_id = {
                let Some(instruction) = self.ir.instructions[instruction_id.0].as_ref() else {
                    continue;
                };
                let IRInstruction::Pointwise { from, .. } = instruction else {
                    // cannot fuse non-pointwise instructions
                    continue;
                };
                if *from == self.ir.output {
                    // The producer defines the observable return value and cannot be removed.
                    // This indicates that current instruction is just a dead code.
                    continue;
                }
                if def_use.values[from.0].consumer.len() != 1 {
                    // Other consumers still need the producer's output.
                    continue;
                }
                let Some(pre_instruction_id) = def_use.values[from.0].producer else {
                    // instruction's input comes from "input"
                    continue;
                };
                let Some(pre_instruction) = self.ir.instructions[pre_instruction_id.0].as_ref()
                else {
                    continue;
                };
                let IRInstruction::Pointwise { .. } = pre_instruction else {
                    // previous instruction is not pointwise
                    continue;
                };
                pre_instruction_id
            };

            // Move both instructions out; the producer's slot becomes `None`.
            let current = self.ir.instructions[instruction_id.0]
                .take()
                .expect("scheduled instruction must be active");
            let previous = self.ir.instructions[pre_instruction_id.0]
                .take()
                .expect("producer must be active");

            let (operations, from, to) = match (previous, current) {
                (
                    IRInstruction::Pointwise {
                        ops: mut previous_ops,
                        from: previous_from,
                        ..
                    },
                    IRInstruction::Pointwise {
                        ops: current_ops,
                        to: current_to,
                        ..
                    },
                ) => {
                    previous_ops.extend(current_ops);
                    (previous_ops, previous_from, current_to)
                }
                _ => unreachable!("both instructions were checked to be pointwise"),
            };

            self.ir.instructions[instruction_id.0] = Some(IRInstruction::Pointwise {
                ops: operations,
                from,
                to,
            });
            // Rebuild def-use because ir has changed
            // TODO: Optimize this rebuild
            def_use = IRDefUse::build(&self.ir)?;
        }
        self.ir = self.ir.verify()?;
        Ok(self.ir)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ValueId(usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct InstructionId(usize);

#[derive(Debug, Clone)]
enum IRInstruction {
    Pointwise {
        ops: Vec<PointwiseOp>,
        from: ValueId,
        to: ValueId,
    },
    Merge {
        bg: ValueId,
        fg: ValueId,
        to: ValueId,
        mode: BlendMode,
    },
    Mix {
        branches: Vec<ValueId>,
        base: ValueId,
        to: ValueId,
    },
    Generate {
        generator: render::Generator,
        to: ValueId,
    },
}

impl IRInstruction {
    fn inputs(&self) -> Vec<ValueId> {
        match self {
            IRInstruction::Merge { bg, fg, .. } => vec![*bg, *fg],
            IRInstruction::Mix { branches, base, .. } => {
                let mut inputs = branches.clone();
                inputs.push(*base);
                inputs
            }
            IRInstruction::Pointwise { from, .. } => {
                vec![*from]
            }
            IRInstruction::Generate { .. } => Vec::new(),
        }
    }
    fn outputs(&self) -> Vec<ValueId> {
        match self {
            IRInstruction::Merge { to, .. } => vec![*to],
            IRInstruction::Mix { to, .. } => {
                vec![*to]
            }
            IRInstruction::Pointwise { to, .. } => {
                vec![*to]
            }
            IRInstruction::Generate { to, .. } => vec![*to],
        }
    }
}

#[derive(Clone)]
struct IRDefUseEntry {
    producer: Option<InstructionId>,
    consumer: Vec<InstructionId>,
}

/// Def use analysis for IR
struct IRDefUse {
    /// ValueId -> Entry
    values: Vec<IRDefUseEntry>,
}

impl IRDefUse {
    fn build(ir: &IR) -> anyhow::Result<Self> {
        let mut values = vec![
            IRDefUseEntry {
                producer: None,
                consumer: Vec::new()
            };
            ir.max_value_id
        ];
        // First collect every definition. Uses are validated in a second pass so
        // the IR does not have to store producers before their consumers.
        for (index, instruction) in ir.instructions.iter().enumerate() {
            let Some(instruction) = instruction else {
                continue;
            };
            let id = InstructionId(index);
            for output in instruction.outputs() {
                let output = output.0;
                anyhow::ensure!(
                    output < ir.max_value_id,
                    "Defined value %{} out of bound {}",
                    output,
                    ir.max_value_id
                );
                anyhow::ensure!(
                    values[output].producer.is_none() && output != ir.input.0,
                    "Assign to value %{} multiple times",
                    output
                );
                values[output].producer = Some(id);
            }
        }

        for (index, instruction) in ir.instructions.iter().enumerate() {
            let Some(instruction) = instruction else {
                continue;
            };
            let id = InstructionId(index);
            for &input in &instruction.inputs() {
                anyhow::ensure!(
                    input.0 < ir.max_value_id,
                    "Use value %{} out of bound {}",
                    input.0,
                    ir.max_value_id
                );
                anyhow::ensure!(
                    input == ir.input || values[input.0].producer.is_some(),
                    "Use undefined value %{}",
                    input.0
                );
                if values[input.0].consumer.contains(&id) {
                    continue;
                };
                values[input.0].consumer.push(id);
            }
        }
        Ok(Self { values })
    }

    fn live_instructions(&self, ir: &IR) -> anyhow::Result<HashSet<InstructionId>> {
        let mut live = HashSet::new();
        let mut values = vec![ir.output];
        while let Some(value) = values.pop() {
            if value == ir.input {
                continue;
            }
            let producer = self.values[value.0]
                .producer
                .with_context(|| format!("Value %{} has no producer", value.0))?;
            if !live.insert(producer) {
                continue;
            }
            let instruction = ir.instructions[producer.0]
                .as_ref()
                .context("Value producer is not active")?;
            values.extend(instruction.inputs().iter().copied());
        }
        Ok(live)
    }
}

#[derive(Debug)]
struct IR {
    /// `None` marks an instruction removed by an optimization pass. The slot is
    /// kept so that instruction ids (which are indices) stay stable.
    instructions: Vec<Option<IRInstruction>>,
    input: ValueId,
    output: ValueId,
    /// Point to next available value id
    max_value_id: usize,
}

impl IR {
    fn new() -> Self {
        let input = ValueId(0);
        Self {
            instructions: Vec::new(),
            input,
            output: input,
            max_value_id: 1usize, // %0 is occupied by input and output
        }
    }

    fn new_value(&mut self) -> ValueId {
        let output = ValueId(self.max_value_id);
        self.max_value_id += 1;
        output
    }

    fn push(&mut self, instruction: IRInstruction) {
        self.instructions.push(Some(instruction));
    }

    fn verify(self) -> anyhow::Result<IR> {
        // Verify input and output
        anyhow::ensure!(self.input.0 < self.max_value_id, "IR input is out of range");
        anyhow::ensure!(
            self.output.0 < self.max_value_id,
            "IR output is out of range"
        );
        anyhow::ensure!(
            self.instructions
                .iter()
                .flatten()
                .any(|i| i.outputs().iter().any(|output| *output == self.output))
                || self.output == self.input,
            "IR output %{} is not produced by any instruction or input",
            self.output.0
        );
        // Verify values
        IRDefUse::build(&self).with_context(|| format!("Failed to verify IR: {}", self))?;
        // Verify operand count
        for (index, instruction) in self.instructions.iter().enumerate() {
            let Some(instruction) = instruction else {
                continue;
            };
            match instruction {
                IRInstruction::Pointwise { ops, .. } => {
                    anyhow::ensure!(!ops.is_empty(), "pointwise #{index} has no operations");
                }
                IRInstruction::Merge { .. } => {
                    // Pass: Nothing to verify
                }
                IRInstruction::Mix { branches, .. } => {
                    anyhow::ensure!(branches.len() >= 2, "mix # {index} has less than 2 layers");
                }
                IRInstruction::Generate { .. } => {
                    // Pass: Nothing to verify
                }
            }
        }
        // Verify the active instruction graph is acyclic.
        self.schedule()?;
        Ok(self)
    }

    /// Verify if all code is useful.
    /// Containing dead code is allowed as intermediate IR, but not allowed before materialized.
    fn verify_materializable(self) -> anyhow::Result<IR> {
        let def_use = IRDefUse::build(&self)?;
        let live = def_use.live_instructions(&self)?;
        let dead: Vec<usize> = self
            .instructions
            .iter()
            .enumerate()
            .filter_map(|(index, instruction)| {
                (instruction.is_some() && !live.contains(&InstructionId(index))).then_some(index)
            })
            .collect();
        anyhow::ensure!(dead.is_empty(), "IR contains dead instructions: {dead:?}");
        Ok(self)
    }

    /// Use kahn LIFO to schedule instructions
    /// TODO: use a better scheduler algorithm
    fn schedule(&self) -> anyhow::Result<Vec<InstructionId>> {
        let def_use = IRDefUse::build(self)?;

        let mut indegree = vec![0usize; self.instructions.len()];
        let mut active_count = 0;
        for (index, instruction) in self.instructions.iter().enumerate() {
            let Some(instruction) = instruction else {
                continue;
            };
            active_count += 1;
            let mut producers = HashSet::new();
            for input in &instruction.inputs() {
                if let Some(producer) = def_use.values[input.0].producer {
                    producers.insert(producer);
                }
            }
            indegree[index] = producers.len();
        }

        let mut ready: Vec<InstructionId> = self
            .instructions
            .iter()
            .enumerate()
            .filter(|(index, instruction)| instruction.is_some() && indegree[*index] == 0)
            .map(|(index, _)| InstructionId(index))
            .collect();
        let mut res = Vec::with_capacity(active_count);

        while let Some(instruction_id) = ready.pop() {
            res.push(instruction_id);
            let instruction = self.instructions[instruction_id.0]
                .as_ref()
                .expect("scheduled instruction must be active");
            for output in instruction.outputs() {
                for &consumer in &def_use.values[output.0].consumer {
                    indegree[consumer.0] -= 1;
                    if indegree[consumer.0] == 0 {
                        ready.push(consumer);
                    }
                }
            }
        }

        anyhow::ensure!(res.len() == active_count, "instruction IR contains a cycle");
        Ok(res)
    }
}

impl fmt::Display for IR {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "ir(%{}) {{", self.input.0)?;

        for instruction in self.instructions.iter().flatten() {
            assert_eq!(
                instruction.outputs().len(),
                1,
                "Can only print Instruction with one output"
            );
            write!(f, "  %{} = ", instruction.outputs()[0].0)?;
            let print_inputs = match instruction {
                IRInstruction::Pointwise { ops, .. } => {
                    write!(f, "pointwise [")?;
                    for (operation_index, operation) in ops.iter().enumerate() {
                        if operation_index != 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{operation}")?;
                    }
                    write!(f, "]")?;
                    true
                }
                IRInstruction::Merge { mode, .. } => {
                    match mode {
                        BlendMode::Normal => write!(f, "merge.normal")?,
                        BlendMode::Add => write!(f, "merge.add")?,
                        BlendMode::Subtract => write!(f, "merge.subtract")?,
                        BlendMode::Multiply => write!(f, "merge.multiply")?,
                        BlendMode::Screen => write!(f, "merge.screen")?,
                        BlendMode::Overlay => write!(f, "merge.overlay")?,
                        BlendMode::Difference => write!(f, "merge.difference")?,
                        BlendMode::Darken => write!(f, "merge.darken")?,
                        BlendMode::Lighten => write!(f, "merge.lighten")?,
                    }
                    true
                }
                IRInstruction::Mix { base, branches, .. } => {
                    write!(f, "mix base %{}, branches [", base.0)?;
                    for (index, branch) in branches.iter().enumerate() {
                        if index != 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "%{}", branch.0)?;
                    }
                    write!(f, "]")?;
                    false
                }
                IRInstruction::Generate { generator, .. } => {
                    match generator {
                        render::Generator::Solid { color } => {
                            write!(f, "generate.solid({color:?})")?;
                        }
                    }
                    false
                }
            };

            if print_inputs {
                for (input_index, input) in instruction.inputs().iter().enumerate() {
                    if input_index == 0 {
                        write!(f, " ")?;
                    } else {
                        write!(f, ", ")?;
                    }
                    write!(f, "%{}", input.0)?;
                }
            }
            writeln!(f)?;
        }

        writeln!(f, "  ret %{}", self.output.0)?;
        write!(f, "}}")
    }
}

struct Lowerer<'workflow> {
    workflow: &'workflow Workflow,
    color_pipe: &'workflow CPUColorPipeline,
    ir: IR,
    outputs: HashMap<usize, ValueId>,
    useful_nodes: HashSet<usize>,
}

impl<'workflow> Lowerer<'workflow> {
    fn new(
        workflow: &'workflow Workflow,
        useful_nodes: HashSet<usize>,
        color_pipe: &'workflow CPUColorPipeline,
    ) -> Self {
        Self {
            workflow,
            color_pipe,
            ir: IR::new(),
            outputs: HashMap::new(),
            useful_nodes,
        }
    }

    fn lower(mut self) -> anyhow::Result<IR> {
        for &node_index in self.workflow.graph().topological_order() {
            if self.useful_nodes.contains(&node_index) {
                self.lower_node(node_index)?;
            }
        }
        self.ir.output = self.value_of(self.workflow.output().expect("Output should connected"));
        Ok(self.ir)
    }

    fn lower_node(&mut self, node_index: usize) -> anyhow::Result<()> {
        let node = &self.workflow.nodes()[node_index];
        let output = match &node.kind {
            NodeKind::Normal { source, attr } => {
                let mut current = self.value_of(source.expect("Normal source must be reachable"));
                let default_attr = NormalNodeAttr::default();
                if attr.temperature != default_attr.temperature || attr.tint != default_attr.tint {
                    let output = self.ir.new_value();
                    self.ir.push(IRInstruction::Pointwise {
                        ops: vec![PointwiseOp::WhiteBalance {
                            temperature: attr.temperature,
                            tint: attr.tint,
                            matrix: aces_cct::white_balance_matrix(attr.temperature, attr.tint),
                        }],
                        from: current,
                        to: output,
                    });
                    current = output;
                }
                if attr.exposure != default_attr.exposure {
                    let output = self.ir.new_value();
                    self.ir.push(IRInstruction::Pointwise {
                        ops: vec![PointwiseOp::Exposure(attr.exposure)],
                        from: current,
                        to: output,
                    });
                    current = output;
                }
                if attr.contrast != default_attr.contrast {
                    let output = self.ir.new_value();
                    self.ir.push(IRInstruction::Pointwise {
                        ops: vec![PointwiseOp::Contrast {
                            contrast: attr.contrast,
                            pivot: attr.contrast_pivot,
                        }],
                        from: current,
                        to: output,
                    });
                    current = output;
                }
                if attr.saturation != default_attr.saturation {
                    let output = self.ir.new_value();
                    self.ir.push(IRInstruction::Pointwise {
                        ops: vec![PointwiseOp::Saturation(attr.saturation)],
                        from: current,
                        to: output,
                    });
                    current = output;
                }
                fn color_delta(offset: [f32; 2]) -> [f32; 3] {
                    const WHEEL_STRENGTH: f32 = 0.35;
                    let [dr, dg, db] = hsv::offset_to_delta(offset);
                    let dy = aces_cct::luma(dr, dg, db);
                    [
                        (dr - dy) * WHEEL_STRENGTH,
                        (dg - dy) * WHEEL_STRENGTH,
                        (db - dy) * WHEEL_STRENGTH,
                    ]
                }
                if attr.global != default_attr.global {
                    let output = self.ir.new_value();
                    let [dr, dg, db] = color_delta(attr.global);
                    self.ir.push(IRInstruction::Pointwise {
                        ops: vec![PointwiseOp::ColorOffset {
                            dr,
                            dg,
                            db,
                            mask: BrightnessMask::Global,
                            shadow_stop: attr.shadow_stop,
                            highlight_stop: attr.highlight_stop,
                            falloff_stop: attr.falloff_stop,
                        }],
                        from: current,
                        to: output,
                    });
                    current = output;
                }
                if attr.shadows != default_attr.shadows {
                    let output = self.ir.new_value();
                    let [dr, dg, db] = color_delta(attr.shadows);
                    self.ir.push(IRInstruction::Pointwise {
                        ops: vec![PointwiseOp::ColorOffset {
                            dr,
                            dg,
                            db,
                            mask: BrightnessMask::Shadows,
                            shadow_stop: attr.shadow_stop,
                            highlight_stop: attr.highlight_stop,
                            falloff_stop: attr.falloff_stop,
                        }],
                        from: current,
                        to: output,
                    });
                    current = output;
                }
                if attr.midtones != default_attr.midtones {
                    let output = self.ir.new_value();
                    let [dr, dg, db] = color_delta(attr.midtones);
                    self.ir.push(IRInstruction::Pointwise {
                        ops: vec![PointwiseOp::ColorOffset {
                            dr,
                            dg,
                            db,
                            mask: BrightnessMask::Midtones,
                            shadow_stop: attr.shadow_stop,
                            highlight_stop: attr.highlight_stop,
                            falloff_stop: attr.falloff_stop,
                        }],
                        from: current,
                        to: output,
                    });
                    current = output;
                }
                if attr.highlights != default_attr.highlights {
                    let output = self.ir.new_value();
                    let [dr, dg, db] = color_delta(attr.highlights);
                    self.ir.push(IRInstruction::Pointwise {
                        ops: vec![PointwiseOp::ColorOffset {
                            dr,
                            dg,
                            db,
                            mask: BrightnessMask::Highlights,
                            shadow_stop: attr.shadow_stop,
                            highlight_stop: attr.highlight_stop,
                            falloff_stop: attr.falloff_stop,
                        }],
                        from: current,
                        to: output,
                    });
                    current = output;
                }

                /// Resolution of a baked tone-curve LUT
                const CURVE_LUT_SIZE: usize = 4096;

                let (min, max) = curve::domain();
                let step = (max - min) / (CURVE_LUT_SIZE - 1) as f32;
                let [r, g, b, w] = &attr.rgbw;
                let [dr, dg, db, dw] = &default_attr.rgbw;
                let bake = |points: &Arc<[spline::CurvePoint]>,
                            identity: &Arc<[spline::CurvePoint]>| {
                    (points != identity).then(|| curve::bake(points.as_ref(), CURVE_LUT_SIZE))
                };
                let r = bake(r, dr);
                let g = bake(g, dg);
                let b = bake(b, db);
                let w = bake(w, dw);

                if r.is_some() || g.is_some() || b.is_some() || w.is_some() {
                    let output = self.ir.new_value();
                    self.ir.push(IRInstruction::Pointwise {
                        ops: vec![PointwiseOp::ToneCurve {
                            min,
                            step,
                            r,
                            g,
                            b,
                            w,
                        }],
                        from: current,
                        to: output,
                    });
                    current = output;
                }

                if attr.vignette_enabled && attr.vignette_amount != default_attr.vignette_amount {
                    let output = self.ir.new_value();
                    self.ir.push(IRInstruction::Pointwise {
                        ops: vec![PointwiseOp::Vignette {
                            amount: attr.vignette_amount,
                            inner_radius: attr.vignette_inner_radius,
                            softness: attr.vignette_softness,
                            ratio: attr.vignette_ratio,
                        }],
                        from: current,
                        to: output,
                    });
                    current = output;
                }

                current
            }
            NodeKind::Merge { sources, kind } => match kind {
                MergeNodeKind::LayerBlend(mode) => {
                    let mut sources = sources.iter().flatten().copied().rev();
                    let mut current =
                        self.value_of(sources.next().expect("Merge must have inputs"));
                    for source in sources {
                        let foreground = self.value_of(source);
                        let output = self.ir.new_value();
                        self.ir.push(IRInstruction::Merge {
                            bg: current,
                            fg: foreground,
                            to: output,
                            mode: *mode,
                        });
                        current = output;
                    }
                    current
                }
                MergeNodeKind::Mixer => {
                    let branches: Vec<Source> = sources.iter().flatten().copied().collect();
                    anyhow::ensure!(branches.len() >= 2, "mixer node needs at least 2 inputs");

                    // Each branch contributes only its own change, measured against the
                    // point the branches diverge at.
                    let base = match self.workflow.graph().nearest_common_ancestor(&branches)? {
                        None => self.ir.input,
                        Some(index) => {
                            let node_id = self.workflow.nodes()[index].node_id;
                            self.value_of(Source::Node(node_id))
                        }
                    };
                    let branches: Vec<ValueId> = branches
                        .iter()
                        .map(|source| self.value_of(*source))
                        .collect();

                    let output = self.ir.new_value();
                    self.ir.push(IRInstruction::Mix {
                        branches,
                        base,
                        to: output,
                    });
                    output
                }
            },
            NodeKind::Generator { kind: mode } => {
                let color = match *mode {
                    GeneratorNodeKind::Solid { color } => color,
                };
                let mut color = color.map(|channel| channel as f32 / u8::MAX as f32);
                self.color_pipe.srgb_to_acescct(&mut color);
                let output = self.ir.new_value();
                self.ir.push(IRInstruction::Generate {
                    generator: render::Generator::Solid { color },
                    to: output,
                });
                output
            }
        };

        self.outputs.insert(node_index, output);
        Ok(())
    }

    fn value_of(&self, source: Source) -> ValueId {
        match source {
            Source::Input => self.ir.input,
            Source::Node(id) => {
                let index = self
                    .workflow
                    .graph()
                    .index_of(id)
                    .expect("Source node must exist");
                self.outputs
                    .get(&index)
                    .copied()
                    .expect(&format!("Source node {id} is not lowered"))
            }
        }
    }
}

struct SlotAllocator {
    using_slots: Vec<usize>,
}

impl SlotAllocator {
    fn new() -> Self {
        Self {
            using_slots: Vec::new(),
        }
    }

    fn slot_count(&self) -> usize {
        self.using_slots.len()
    }

    fn alloc(&mut self) -> Slot {
        let index = match self.using_slots.iter().position(|&uses| uses == 0) {
            Some(index) => index,
            None => {
                self.using_slots.push(0);
                self.using_slots.len() - 1
            }
        };
        self.using_slots[index] += 1;
        Slot::new(index as u32)
    }

    fn dup(&mut self, slot: Slot) -> Slot {
        let index = slot.id() as usize;
        assert!(self.using_slots[index] > 0, "duplicating an unused slot");
        self.using_slots[index] += 1;
        slot
    }

    fn free(&mut self, slot: Slot) {
        let index = slot.id() as usize;
        assert!(self.using_slots[index] > 0, "freeing an unused slot");
        self.using_slots[index] -= 1;
    }

    fn is_own(&self, slot: Slot) -> bool {
        self.using_slots[slot.id() as usize] == 1
    }
}

struct Materializer<'ir> {
    ir: &'ir IR,
    sequence: Vec<InstructionId>,
    allocator: SlotAllocator,
    /// Value -> Slot
    value_slots: Vec<Option<Slot>>,
    /// Reference count for Values in IR
    use_counts: Vec<usize>,
    ops: Vec<Op>,
}

impl<'ir> Materializer<'ir> {
    fn new(ir: &'ir IR, sequence: Vec<InstructionId>) -> Self {
        let mut use_counts = vec![0usize; ir.max_value_id];
        for &instruction_id in &sequence {
            let instruction = ir.instructions[instruction_id.0]
                .as_ref()
                .expect("scheduled instruction must be active");
            for input in &instruction.inputs() {
                use_counts[input.0] += 1;
            }
        }
        // Keep the program output alive for RenderList's epilogue.
        use_counts[ir.output.0] += 1;

        Self {
            ir,
            sequence,
            allocator: SlotAllocator::new(),
            value_slots: vec![None; ir.max_value_id],
            use_counts,
            ops: Vec::new(),
        }
    }

    fn materialize(mut self) -> anyhow::Result<RenderList> {
        let input_slot = self.allocator.alloc();
        // A workflow that never reads the input has no use for the input value
        if self.use_counts[self.ir.input.0] > 0 {
            self.bind_value(&self.ir.input, input_slot)?;
        }

        for instruction_id in self.sequence.clone() {
            let instruction = self.ir.instructions[instruction_id.0]
                .as_ref()
                .expect("scheduled instruction must be active");
            let find_slot = |value: &ValueId| {
                self.value_slots[value.0]
                    .with_context(|| format!("value {} has no materialized slot", value.0))
            };

            match instruction {
                IRInstruction::Pointwise { ops, from, to } => {
                    let input = find_slot(from)?;
                    let output = if self.allocator.is_own(input) {
                        self.allocator.dup(input)
                    } else {
                        self.allocator.alloc()
                    };
                    self.ops.push(Op::Pointwise {
                        from: input,
                        to: output,
                        operations: ops.clone(),
                    });
                    self.allocator.free(input);
                    self.bind_value(to, output)?;
                }
                IRInstruction::Merge { mode, bg, fg, to } => {
                    let output = self.allocator.alloc();
                    let fg = find_slot(fg)?;
                    let bg = find_slot(bg)?;
                    self.ops.push(Op::Merge {
                        fg,
                        bg,
                        to: output,
                        mode: *mode,
                    });
                    self.allocator.free(fg);
                    self.allocator.free(bg);
                    self.bind_value(to, output)?;
                }
                IRInstruction::Mix { branches, base, to } => {
                    let output = self.allocator.alloc();
                    let from = branches
                        .iter()
                        .map(|branch| {
                            let slot = find_slot(branch)?;
                            self.allocator.free(slot);
                            Ok(slot)
                        })
                        .collect::<anyhow::Result<Vec<Slot>>>()?;
                    let base = find_slot(base)?;
                    self.ops.push(Op::Mix {
                        base,
                        from,
                        to: output,
                    });
                    self.allocator.free(base);
                    self.bind_value(to, output)?;
                }
                IRInstruction::Generate { generator, to } => {
                    let output = self.allocator.alloc();
                    self.ops.push(Op::Generate {
                        to: output,
                        generator: *generator,
                    });
                    self.bind_value(to, output)?;
                }
            };
        }

        let output_slot = self.value_slots[self.ir.output.0].context("IR output has no slot")?;
        let result = RenderList {
            input: input_slot,
            output: output_slot,
            slot_count: self.allocator.slot_count(),
            ops: self.ops,
        };
        result
            .verify()
            .with_context(|| format!("compiled to an illegal render list {result:?}"))?;
        Ok(result)
    }

    /// Bind a slot to a value and increase the slot's ref count for all users
    fn bind_value(&mut self, value: &ValueId, slot: Slot) -> anyhow::Result<()> {
        let uses = self.use_counts[value.0];
        assert!(uses > 0, "materialized value {} has no uses", value.0);
        assert!(self.value_slots[value.0].is_none(), "value bound twice");
        for _ in 1..uses {
            self.allocator.dup(slot);
        }
        self.value_slots[value.0] = Some(slot);
        Ok(())
    }
}
