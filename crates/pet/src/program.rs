//! The fixed PET-OAM-L v0.1.1 energy network and its input adjoint.
//!
//! A single schedule serves both CPU and Metal. There is no training tape:
//! linear layers need only their frozen weights for the reverse pass. Recycle
//! each activation after its last reader, including the backward kernels.

use crate::Shape;
use crate::weights::Weights;

pub(super) const EDGE: usize = 512;
pub(super) const NODE: usize = 2048;
pub(super) const HEADS: usize = 8;
pub(super) const HEAD: usize = EDGE / HEADS;
// In FP32 words. Keep the default CPU allowance at 6 GiB. A host with
// more headroom may raise it, within the index range of our Metal kernels.
pub(super) const DEFAULT_WORDS: usize = 1536 * 1024 * 1024;
pub(super) const MAX_WORDS: usize = u32::MAX as usize;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Matrix {
    pub slot: usize,
    pub rows: usize,
    pub cols: usize,
}

impl Matrix {
    pub fn len(self) -> usize {
        self.rows * self.cols
    }

    // Keep Metal dispatch and input padding in agreement. Search cells
    // and small groups of relaxations often have just 9–16 centers.
    pub fn tile_rows(self) -> usize {
        match self.rows {
            0..=8 => 8,
            9..=16 => 16,
            _ => 32,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Kernel {
    Embed {
        table: usize,
        neighbors: bool,
    },
    EdgeFeatures {
        weight: usize,
        table: usize,
    },
    VectorGrad {
        weight: usize,
    },
    Linear {
        weight: usize,
        bias: Option<usize>,
    },
    Add,
    Stack,
    Slice {
        start: usize,
    },
    Silu,
    SiluGrad,
    Gate,
    // The planner can build and test Metal schedules on any host. Only
    // the Metal encoder reads these fused projection parameters.
    #[cfg_attr(
        not(all(target_os = "macos", target_arch = "aarch64")),
        expect(dead_code)
    )]
    GatedLinear {
        weight: usize,
        bias: usize,
    },
    CenterAffine {
        table: usize,
        bias: usize,
    },
    CenterGrad {
        bias: usize,
    },
    CenterScale,
    #[cfg_attr(
        not(all(target_os = "macos", target_arch = "aarch64")),
        expect(dead_code)
    )]
    GatedAdjoint {
        weight: usize,
    },
    #[cfg_attr(
        not(all(target_os = "macos", target_arch = "aarch64")),
        expect(dead_code)
    )]
    SiluAdjoint {
        weight: usize,
    },
    GateGrad,
    RmsNorm {
        scale: usize,
    },
    RmsNormGrad {
        scale: usize,
    },
    Scores,
    Context,
    ScoreGrad,
    QkvGrad,
    LogCutoffGrad,
    Pair,
    PairGrad,
    PairCombine,
    PairCombineGrad {
        difference: bool,
    },
    Readout {
        weight: usize,
        bias: usize,
    },
    Seed {
        weight: usize,
        edges: bool,
    },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Step {
    pub kernel: Kernel,
    pub inputs: [Matrix; 4],
    pub out: Matrix,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Outputs {
    pub node: Matrix,
    pub edge: Matrix,
    pub vector_grad: Matrix,
    pub log_cutoff_grad: Matrix,
}

pub(super) struct Program {
    pub steps: Vec<Step>,
    pub sizes: Vec<usize>,
    pub outputs: Outputs,
}

#[derive(Default)]
struct Builder {
    metal: bool,
    steps: Vec<Step>,
}

// This layout is generated from the digest-pinned checkpoint. Check the model
// dimensions while compiling the schedule, before any device access.
fn parameter(name: &str, len: usize) -> usize {
    assert_eq!(Weights::len(name), len, "{name}");
    Weights::offset(name)
}

impl Builder {
    fn emit(&mut self, kernel: Kernel, rows: usize, cols: usize, args: &[Matrix]) -> Matrix {
        let mut inputs = [Matrix::default(); 4];
        inputs[..args.len()].copy_from_slice(args);
        let out = Matrix {
            slot: self.steps.len() + 1,
            rows,
            cols,
        };
        self.steps.push(Step {
            kernel,
            inputs,
            out,
        });
        out
    }

    fn like(&mut self, kernel: Kernel, x: Matrix, args: &[Matrix]) -> Matrix {
        self.emit(kernel, x.rows, x.cols, args)
    }

    fn linear(&mut self, name: &str, x: Matrix, cols: usize) -> Matrix {
        let weight = parameter(&format!("{name}.weight"), cols * x.cols);
        let bias = Some(parameter(&format!("{name}.bias"), cols));
        self.emit(Kernel::Linear { weight, bias }, x.rows, cols, &[x])
    }

    fn add(&mut self, x: Matrix, y: Matrix) -> Matrix {
        assert_eq!((x.rows, x.cols), (y.rows, y.cols));
        self.like(Kernel::Add, x, &[x, y])
    }

    fn norm(&mut self, name: &str, x: Matrix) -> Matrix {
        let scale = parameter(&format!("{name}.weight"), x.cols);
        self.like(Kernel::RmsNorm { scale }, x, &[x])
    }

    fn silu(&mut self, x: Matrix) -> Matrix {
        self.like(Kernel::Silu, x, &[x])
    }

    fn feed_forward(&mut self, prefix: &str, x: Matrix, center: bool) -> Matrix {
        let (norm, mlp) = if center {
            ("norm_center_features", "center_mlp")
        } else {
            ("norm_mlp", "mlp")
        };
        let h = self.norm(&format!("{prefix}.{norm}"), x);
        let h = if self.metal {
            let weight = parameter(&format!("{prefix}.{mlp}.w_in.weight"), 4 * x.cols * x.cols);
            let bias = parameter(&format!("{prefix}.{mlp}.w_in.bias"), 4 * x.cols);
            let whole = self.emit(
                Kernel::GatedLinear { weight, bias },
                x.rows,
                4 * x.cols,
                &[h],
            );
            // Metal writes two contiguous planes, the gated activation
            // followed by sigmoid(gate). Only the adjoint reads both.
            Matrix {
                cols: 2 * x.cols,
                ..whole
            }
        } else {
            let h = self.linear(&format!("{prefix}.{mlp}.w_in"), h, 4 * x.cols);
            self.emit(Kernel::Gate, x.rows, 2 * x.cols, &[h])
        };
        if center && prefix == "gnn_layers.2.trans.layers.1" {
            let weight = Weights::offset("gnn_layers.2.trans.layers.1.center_mlp.w_out.weight");
            let bias = Some(Weights::offset(
                "gnn_layers.2.trans.layers.1.center_mlp.w_out.bias",
            ));
            let residual = self.linear("node_heads.energy.0.0", x, EDGE);
            let projected = self.emit(Kernel::Linear { weight, bias }, x.rows, EDGE, &[h]);
            return self.add(residual, projected);
        }
        let h = self.linear(&format!("{prefix}.{mlp}.w_out"), h, x.cols);
        self.add(x, h)
    }

    fn transformer(
        &mut self,
        name: &str,
        node: Matrix,
        edge: Matrix,
        scores: usize,
    ) -> (Matrix, Matrix) {
        let contraction = self.linear(&format!("{name}.center_contraction"), node, EDGE);
        // One center token per atom followed by all real edge tokens in CSR order.
        let tokens = self.emit(
            Kernel::Stack,
            node.rows + edge.rows,
            EDGE,
            &[contraction, edge],
        );
        let x = self.norm(&format!("{name}.norm_attention"), tokens);
        let qkv = self.linear(&format!("{name}.attention.input_linear"), x, 3 * EDGE);
        let p = self.emit(Kernel::Scores, scores, 1, &[qkv]);
        let context = self.like(Kernel::Context, tokens, &[qkv, p]);
        let projected = self.linear(&format!("{name}.attention.output_linear"), context, EDGE);
        let centers = self.like(Kernel::Slice { start: 0 }, contraction, &[projected]);
        let neighbors = self.like(
            Kernel::Slice {
                start: contraction.len(),
            },
            edge,
            &[projected],
        );
        let center_input = centers;
        let centers = self.linear(&format!("{name}.center_expansion"), center_input, NODE);
        let centers = self.add(node, centers);
        let neighbors = self.add(edge, neighbors);
        // For the first center, the input to the expansion is only 512
        // channels. Recover the full RMS denominator from the residual.
        let centers = if name == "gnn_layers.0.trans.layers.0" {
            let weight = parameter(
                "gnn_layers.0.trans.layers.0.center_mlp.w_in.weight",
                4 * NODE * NODE,
            );
            let bias = parameter("gnn_layers.0.trans.layers.0.center_mlp.w_in.bias", 4 * NODE);
            let table = weight + 4 * NODE * EDGE;
            let zero = table + 4 * NODE * 89;
            let p = self.emit(
                Kernel::Linear {
                    weight,
                    bias: Some(zero),
                },
                centers.rows,
                4 * NODE,
                &[center_input],
            );
            let h = self.like(Kernel::CenterAffine { table, bias }, p, &[centers, p]);
            let h = self.emit(Kernel::Gate, centers.rows, 2 * NODE, &[h]);
            let h = self.linear("gnn_layers.0.trans.layers.0.center_mlp.w_out", h, NODE);
            self.add(centers, h)
        } else {
            self.feed_forward(name, centers, true)
        };
        (centers, self.feed_forward(name, neighbors, false))
    }

    fn head(&mut self, which: &str, x: Matrix) -> Matrix {
        let x = if which == "node" {
            x
        } else {
            self.linear("edge_heads.energy.0.0", x, EDGE)
        };
        let x = self.silu(x);
        let x = self.linear(&format!("{which}_heads.energy.0.2"), x, EDGE);
        let x = self.silu(x);
        let key = format!("{which}_last_layers.energy.0.energy___0");
        let weight = parameter(&format!("{key}.weight"), EDGE);
        let bias = parameter(&format!("{key}.bias"), 1);
        self.emit(Kernel::Readout { weight, bias }, x.rows, 1, &[x])
    }

    fn forward(&mut self, n: usize, e: usize, scores: usize) -> Outputs {
        use Kernel::*;
        let mut node = self.emit(
            Embed {
                table: parameter("node_embedders.0.weight", 89 * NODE),
                neighbors: false,
            },
            n,
            NODE,
            &[],
        );
        let mut message = self.emit(
            Embed {
                table: parameter("edge_embedder.weight", 89 * EDGE),
                neighbors: true,
            },
            e,
            EDGE,
            &[],
        );
        for layer in 0..3 {
            let name = format!("gnn_layers.{layer}");
            let weight = parameter(&format!("{name}.edge_embedder.weight"), EDGE * 4);
            let projection = parameter(
                &format!("{name}.compress.0.weight"),
                if layer == 0 {
                    2 * EDGE * EDGE
                } else {
                    3 * EDGE * EDGE
                },
            );
            let fixed = self.emit(
                EdgeFeatures {
                    weight,
                    table: projection + EDGE * EDGE,
                },
                e,
                EDGE,
                &[],
            );
            let x = if layer == 0 {
                fixed
            } else {
                let bias = parameter(&format!("{name}.compress.0.bias"), EDGE);
                let dynamic = self.like(
                    Linear {
                        weight: projection,
                        bias: Some(bias),
                    },
                    message,
                    &[message],
                );
                self.add(fixed, dynamic)
            };
            let x = self.silu(x);
            let mut edge = self.linear(&format!("{name}.compress.2"), x, EDGE);
            for j in 0..2 {
                (node, edge) =
                    self.transformer(&format!("{name}.trans.layers.{j}"), node, edge, scores);
            }
            // In the sum/difference basis the pair projection is block
            // diagonal. Its two halves operate on only E/2 rows each.
            let paired = self.like(Pair, edge, &[edge]);
            let sums = self.emit(Slice { start: 0 }, e / 2, EDGE, &[paired]);
            let differences = self.emit(Slice { start: sums.len() }, e / 2, EDGE, &[paired]);
            let weight = parameter(
                &format!("combination_mlps.{layer}.0.weight"),
                4 * EDGE * EDGE,
            );
            let bias = Some(parameter(
                &format!("combination_mlps.{layer}.0.bias"),
                2 * EDGE,
            ));
            let even = self.emit(Linear { weight, bias }, e / 2, 2 * EDGE, &[sums]);
            let zero = parameter(&format!("combination_norms.{layer}.bias"), 2 * EDGE);
            let odd = self.emit(
                Linear {
                    weight: weight + 2 * EDGE * EDGE,
                    bias: Some(zero),
                },
                e / 2,
                2 * EDGE,
                &[differences],
            );
            let combo = self.emit(PairCombine, e, 2 * EDGE, &[even, odd]);
            let combo = self.silu(combo);
            let combo = self.linear(&format!("combination_mlps.{layer}.2"), combo, EDGE);
            let sum = self.add(message, edge);
            message = self.add(sum, combo);
        }
        Outputs {
            node: self.head("node", node),
            edge: self.head("edge", message),
            ..Outputs::default()
        }
    }

    fn accumulate(&mut self, dest: &mut Matrix, value: Matrix) {
        *dest = if dest.slot == 0 {
            value
        } else {
            self.add(*dest, value)
        };
    }

    fn backward(&mut self, outputs: &mut Outputs, replay_through: usize) -> Option<usize> {
        use Kernel::*;
        let mut next = None;
        let mut grad = vec![Matrix::default(); self.steps.len() + 1];
        for i in (0..self.steps.len()).rev() {
            let Step {
                kernel,
                inputs: [input, y, _, _],
                out,
            } = self.steps[i];
            let mut x = input;
            // The QKV and edge gate projections are the largest saved activations.
            // Their RMS inputs are already live for the normalization derivative.
            // Recompute only the selected projections, using identical FP32 kernels.
            // On Metal the gate and its sigmoid share one projection.
            // Its consumer sees only the gated half of the allocation.
            if matches!(kernel, Context)
                || matches!(kernel, Gate) && input.cols == 4 * EDGE
                || matches!(kernel, Linear { .. })
                    && input.cols == 2 * EDGE
                    && matches!(self.steps[input.slot - 1].kernel, GatedLinear { .. })
            {
                if out.slot <= replay_through {
                    let linear = self.steps[input.slot - 1];
                    let normalized = linear.inputs[0];
                    let norm = self.steps[normalized.slot - 1];
                    debug_assert!(matches!(linear.kernel, Linear { .. } | GatedLinear { .. }));
                    debug_assert!(matches!(norm.kernel, RmsNorm { .. }));
                    let h = self.like(norm.kernel, normalized, &norm.inputs);
                    x = self.like(linear.kernel, linear.out, &[h]);
                } else {
                    // Reverse traversal leaves the earliest remaining projection.
                    next = Some(out.slot);
                }
            }
            let g = grad[out.slot];
            let dx = match kernel {
                Readout { weight, .. } => self.like(
                    Seed {
                        weight,
                        edges: out == outputs.edge,
                    },
                    x,
                    &[],
                ),
                // All score derivatives, including those of the attention
                // cutoff, are computed together with the context adjoint.
                Scores | Embed { .. } => continue,
                Context => {
                    let ds = self.like(ScoreGrad, y, &[x, y, g]);
                    let df = self.emit(LogCutoffGrad, outputs.edge.rows, 1, &[ds]);
                    self.accumulate(&mut outputs.log_cutoff_grad, df);
                    self.like(QkvGrad, x, &[x, y, g, ds])
                }
                EdgeFeatures { weight, .. } => {
                    let dv = self.emit(VectorGrad { weight }, out.rows, 4, &[g]);
                    self.accumulate(&mut outputs.vector_grad, dv);
                    continue;
                }
                Linear { weight, .. } => {
                    // Each gate or SiLU here feeds only this projection.
                    // Apply its derivative before writing the Metal product,
                    // avoiding a full temporary and a second dispatch.
                    let prev = self.steps[x.slot - 1];
                    match prev.kernel {
                        GatedLinear { .. } => {
                            self.like(GatedAdjoint { weight }, prev.out, &[g, prev.out])
                        }
                        Silu if self.metal => {
                            self.like(SiluAdjoint { weight }, x, &[g, prev.inputs[0]])
                        }
                        _ => self.like(Linear { weight, bias: None }, x, &[g]),
                    }
                }
                // The final SiLU in each head feeds the scalar readout,
                // so it still needs its own derivative.
                Silu if self.metal
                    && matches!(self.steps[g.slot - 1].kernel, SiluAdjoint { .. }) =>
                {
                    g
                }
                Silu => self.like(SiluGrad, x, &[x, g]),
                Gate => self.like(GateGrad, x, &[x, g]),
                GatedLinear { weight, .. } => {
                    // GatedAdjoint returned both pre-activation derivatives.
                    assert_eq!(g.len(), out.len());
                    self.like(Linear { weight, bias: None }, x, &[g])
                }
                CenterAffine { bias, .. } => {
                    // For h = r * (P t + T[z]) + bias, the projection
                    // receives r*g. The residual also changes r = 1/RMS.
                    let d = self.like(CenterScale, y, &[x, g]);
                    self.accumulate(&mut grad[y.slot], d);
                    self.like(CenterGrad { bias }, x, &[x, out, g])
                }
                Add => {
                    self.accumulate(&mut grad[y.slot], g);
                    g
                }
                Slice { start } => {
                    // Each projection splits exactly once into center and edge
                    // rows. In reverse order, save the tail then join both
                    // gradients directly instead of adding two zero-padded copies.
                    let tail = grad[x.slot];
                    grad[x.slot] = if start == 0 {
                        debug_assert_eq!(g.len() + tail.len(), x.len());
                        self.like(Stack, x, &[g, tail])
                    } else {
                        g
                    };
                    continue;
                }
                Stack => {
                    let dy = self.like(Slice { start: x.len() }, y, &[g]);
                    self.accumulate(&mut grad[y.slot], dy);
                    self.like(Slice { start: 0 }, x, &[g])
                }
                Pair => self.like(PairGrad, x, &[x, g]),
                PairCombine => {
                    let odd = self.like(PairCombineGrad { difference: true }, y, &[g]);
                    self.accumulate(&mut grad[y.slot], odd);
                    self.like(PairCombineGrad { difference: false }, x, &[g])
                }
                RmsNorm { scale } => self.like(RmsNormGrad { scale }, x, &[x, g]),
                _ => unreachable!("backward kernel in forward pass"),
            };
            // The derivative belongs to the original forward value.
            self.accumulate(&mut grad[input.slot], dx);
        }
        next
    }

    fn finish(mut self, mut outputs: Outputs) -> Program {
        let mut last = vec![0; self.steps.len() + 1];
        for x in [
            outputs.node,
            outputs.edge,
            outputs.vector_grad,
            outputs.log_cutoff_grad,
        ] {
            last[x.slot] = self.steps.len();
        }
        for (i, step) in self.steps.iter().enumerate().rev() {
            if last[step.out.slot] > i {
                for x in step.inputs {
                    last[x.slot] = last[x.slot].max(i);
                }
            }
        }
        // Assign the largest tensors first. A buffer can hold any smaller
        // tensor whose lifetime does not overlap its other uses. Sorting
        // by capacity keeps the slots stable as coordination changes in MD.
        let mut slots: Vec<Vec<(usize, usize)>> = Vec::new();
        let mut sizes = vec![1];
        let mut map = vec![0; last.len()];
        let mut order: Vec<_> = self
            .steps
            .iter()
            .enumerate()
            .filter(|(i, step)| last[step.out.slot] > *i)
            .map(|(i, step)| (i, step.out))
            .collect();
        order.sort_unstable_by_key(|&(i, m)| (std::cmp::Reverse(m.len()), i));
        for (i, output) in order {
            let end = last[output.slot];
            let slot = slots
                .iter()
                .position(|intervals| intervals.iter().all(|&(a, b)| end < a || b < i))
                .unwrap_or_else(|| {
                    slots.push(Vec::new());
                    sizes.push(output.len().max(1));
                    slots.len() - 1
                });
            slots[slot].push((i, end));
            map[output.slot] = slot + 1;
        }
        self.steps.retain_mut(|step| {
            step.out.slot = map[step.out.slot];
            for x in &mut step.inputs {
                x.slot = map[x.slot];
            }
            step.out.slot != 0
        });
        for x in [
            &mut outputs.node,
            &mut outputs.edge,
            &mut outputs.vector_grad,
            &mut outputs.log_cutoff_grad,
        ] {
            x.slot = map[x.slot];
        }
        if self.metal {
            // The Metal tile loads full input rows. Only real rows are
            // written. Include padding in the workspace budget up front.
            for step in &self.steps {
                if matches!(
                    step.kernel,
                    Kernel::Linear { .. }
                        | Kernel::GatedLinear { .. }
                        | Kernel::GatedAdjoint { .. }
                        | Kernel::SiluAdjoint { .. }
                ) {
                    let x = step.inputs[0];
                    sizes[x.slot] =
                        sizes[x.slot].max(x.rows.next_multiple_of(x.tile_rows()) * x.cols);
                }
            }
        }
        Program {
            steps: self.steps,
            sizes,
            outputs,
        }
    }
}

impl Program {
    // A buffer that was large in the last graph can belong to a much
    // smaller tensor now. Count retained capacities as well as new slots.
    pub fn workspace_words(&self, capacities: impl Iterator<Item = usize>) -> usize {
        self.sizes
            .iter()
            .zip(capacities.chain(std::iter::repeat(0)))
            .map(|(&required, retained)| required.max(retained))
            .sum()
    }

    pub fn reuse_slack(
        &self,
        capacities: impl Iterator<Item = usize>,
        limit: usize,
    ) -> Option<usize> {
        let retained = self.workspace_words(capacities);
        // Do not pin a multi-GiB full-cell allocation when a batch ends
        // or the next structure needs less than half of that storage.
        if retained > (1 << 28) && retained / 2 > self.sizes.iter().sum::<usize>() {
            return None;
        }
        limit.checked_sub(retained)
    }

    pub fn new(shape: &Shape, metal: bool, limit: usize) -> Result<Self, String> {
        // Replan before allocating any activations. The normal path compiles
        // once. Each retry shortens the lifetime of one more saved projection.
        let mut replay_through = 0;
        loop {
            let mut plan = Builder {
                metal,
                ..Default::default()
            };
            let mut outputs = plan.forward(shape.atoms, shape.edges, shape.scores);
            let next = if shape.gradients {
                plan.backward(&mut outputs, replay_through)
            } else {
                None
            };
            let program = plan.finish(outputs);
            let words = program.sizes.iter().map(|&v| v as u64).sum::<u64>();
            if words <= limit as u64 {
                return Ok(program);
            }
            let Some(slot) = next else {
                return Err(format!(
                    "PET requires {:.2} GiB of workspace for this graph ({:.2} GiB available). Use a smaller structure or batch.",
                    words as f64 / (1u64 << 28) as f64,
                    limit as f64 / (1u64 << 28) as f64
                ));
            };
            replay_through = slot;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recompute_only_when_the_full_plan_exceeds_available_storage() {
        for (atoms, edges, scores, mib) in [
            (512, 8192, 1_183_744, 1240),
            (512, 11130, 2_182_560, 1240),
            // Ordered Si, 16 neighbors plus the center token per site.
            (6000, 96_000, 13_872_000, 12_288),
        ] {
            let limit = mib * (1024 * 1024 / size_of::<f32>());
            let shape = Shape {
                atoms,
                edges,
                scores,
                gradients: true,
            };
            for metal in [false, true] {
                let full = Program::new(&shape, metal, MAX_WORDS).unwrap();
                let words = full.sizes.iter().sum::<usize>();
                assert!(words > limit);
                let exact = Program::new(&shape, metal, words).unwrap();
                assert_eq!(exact.steps.len(), full.steps.len());
                let reduced = Program::new(&shape, metal, limit).unwrap();
                assert!(reduced.sizes.iter().sum::<usize>() <= limit);
                assert!(reduced.steps.len() > full.steps.len());
                assert!(Program::new(&shape, metal, 1).is_err());
            }
        }
    }

    #[test]
    #[ignore = "needs RESHIKI_PET_MODEL pointing to PET-OAM-L v0.1.1"]
    fn replayed_projections_preserve_energies_forces_and_stress() {
        use crate::{Device, Frame, Model};
        let frame = Frame {
            numbers: &[79, 46, 8, 8],
            positions: &[
                [0., 0., 0.],
                [1.6, 1.5, 2.2],
                [0.1, 1.8, 1.5],
                [1.9, 0.2, 3.9],
            ],
            cell: [[3.5, 0., 0.], [0.1, 3.4, 0.], [0.2, 0.3, 5.4]],
        };
        for device in [
            Device::Cpu,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Device::Metal,
        ] {
            let mut model =
                Model::load(std::env::var_os("RESHIKI_PET_MODEL").unwrap(), device).unwrap();
            let reference = model.evaluate(frame).unwrap();
            let program = &model.program.as_ref().unwrap().1;
            let steps = program.steps.len();
            let limit = program.sizes.iter().sum::<usize>() * 3 / 4;
            model.limit_workspace(limit * size_of::<f32>());
            let replayed = model.evaluate(frame).unwrap();
            assert!(model.program.as_ref().unwrap().1.steps.len() > steps);
            assert_eq!(reference.energy_ev, replayed.energy_ev);
            assert_eq!(reference.forces_ev_per_ang, replayed.forces_ev_per_ang);
            assert_eq!(reference.stress_gpa, replayed.stress_gpa);
            if device == Device::Cpu {
                model.limit_workspace(1);
                assert!(
                    matches!(&model.backend, crate::Backend::Cpu(cpu) if cpu.buffers.is_empty())
                );
                assert!(model.evaluate(frame).err().unwrap().contains("workspace"));
            }
        }
    }

    #[test]
    fn retained_workspace_counts_growing_and_shrinking_slots() {
        let plan = Program {
            sizes: vec![1, 120, 90, 80],
            steps: vec![],
            outputs: Outputs::default(),
        };
        assert_eq!(plan.workspace_words(std::iter::empty()), 291);
        assert_eq!(plan.workspace_words([1, 150, 60].into_iter()), 321);
        assert_eq!(plan.workspace_words([1, 90, 90, 80, 40].into_iter()), 291);
        assert_eq!(plan.reuse_slack([1, 150, 60].into_iter(), 350), Some(29));
        assert_eq!(plan.reuse_slack([1, 150, 60].into_iter(), 300), None);
        assert_eq!(plan.reuse_slack([1, 1 << 29].into_iter(), MAX_WORDS), None);
    }

    #[test]
    fn recycled_slots_keep_live_values_and_inputs_disjoint() {
        for (n, e, scores) in [
            (1, 0, 8),
            (2, 2, 64),
            (4, 114, 28112),
            (12, 342, 84336),
            (512, 8192, 1183744),
        ] {
            for gradients in [false, true] {
                for metal in [false, true] {
                    let mut builder = Builder {
                        metal,
                        ..Default::default()
                    };
                    let mut outputs = builder.forward(n, e, scores);
                    if gradients {
                        builder.backward(&mut outputs, 0);
                    }
                    let before = builder.steps.clone();
                    let plan = builder.finish(outputs);
                    // Replay writes to each physical buffer against original value
                    // IDs. This covers reuse of larger buffers by smaller outputs.
                    let mut values = vec![0; plan.sizes.len()];
                    let mut live = vec![false; before.len() + 1];
                    for result in [
                        outputs.node,
                        outputs.edge,
                        outputs.vector_grad,
                        outputs.log_cutoff_grad,
                    ] {
                        live[result.slot] = true;
                    }
                    for step in before.iter().rev() {
                        if live[step.out.slot] {
                            for x in step.inputs {
                                live[x.slot] = true;
                            }
                        }
                    }
                    let mut compiled = plan.steps.iter();
                    for original in before.iter().filter(|s| live[s.out.slot]) {
                        let step = compiled.next().unwrap();
                        for (input, source) in step.inputs.iter().zip(original.inputs) {
                            assert_ne!(input.slot, step.out.slot);
                            assert_eq!(values[input.slot], source.slot);
                        }
                        assert_eq!(step.out.len(), original.out.len());
                        assert!(plan.sizes[step.out.slot] >= step.out.len());
                        values[step.out.slot] = original.out.slot;
                    }
                    assert!(compiled.next().is_none());
                    for (m, source) in [
                        (plan.outputs.node, outputs.node),
                        (plan.outputs.edge, outputs.edge),
                        (plan.outputs.vector_grad, outputs.vector_grad),
                        (plan.outputs.log_cutoff_grad, outputs.log_cutoff_grad),
                    ] {
                        assert_eq!(values[m.slot], source.slot);
                    }
                }
            }
        }
    }
}
