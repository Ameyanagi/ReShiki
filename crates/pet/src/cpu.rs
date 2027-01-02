//! Parallel FP32 CPU inference, using Accelerate on macOS and faer elsewhere.
use crate::{
    input::{Input, Readback},
    program::{EDGE, HEAD, HEADS, Kernel, Matrix, Program, Step},
};
use rayon::prelude::*;

pub(super) struct Cpu {
    pub weights: Vec<f32>,
    pub buffers: Vec<Vec<f32>>,
    pub max_words: usize,
}

impl Cpu {
    pub fn run<'a>(&'a mut self, data: &Input, program: &Program) -> Result<Readback<'a>, String> {
        let retained = self.buffers.iter().map(Vec::capacity);
        let mut spare = program
            .reuse_slack(retained, self.max_words)
            .unwrap_or_else(|| {
                self.buffers.clear();
                0
            });
        self.buffers.resize_with(program.sizes.len(), Vec::new);
        for (v, &n) in self.buffers.iter_mut().zip(&program.sizes) {
            if n > v.len() {
                // Nothing survives between evaluations. A budgeted reallocation
                // would charge the old and new buffers at the same time.
                let extra = if v.is_empty() { 0 } else { (n / 20).min(spare) };
                spare -= extra;
                *v = Vec::new();
                v.try_reserve_exact(n + extra)
                    .map_err(|_| "PET could not allocate its CPU workspace")?;
                v.resize(n + extra, 0.);
            }
        }
        for step in &program.steps {
            let slot = step.out.slot;
            let mut dst = std::mem::take(&mut self.buffers[slot]);
            self.execute(*step, data, &mut dst[..step.out.len()]);
            self.buffers[slot] = dst;
        }
        let get = |m: Matrix| &self.buffers[m.slot][..m.len()];
        let o = program.outputs;
        Ok(Readback {
            node: get(o.node).into(),
            edge: get(o.edge).into(),
            vector_grad: get(o.vector_grad).into(),
            log_cutoff_grad: get(o.log_cutoff_grad).into(),
        })
    }

    fn execute(&self, step: Step, data: &Input, dst: &mut [f32]) {
        use Kernel::*;
        let w = &self.weights;
        let Step {
            kernel,
            inputs,
            out,
        } = step;
        let [x, y, z, t] = inputs.map(|a| &self.buffers[a.slot][..a.len()]);
        let cols = out.cols;
        let width = inputs[0].cols;
        match kernel {
            Embed { table, neighbors } => {
                for (i, row) in dst.chunks_exact_mut(cols).enumerate() {
                    let atom = if neighbors {
                        data.neighbors[i] as usize
                    } else {
                        i
                    };
                    let start = table + data.nodes[atom] as usize * cols;
                    row.copy_from_slice(&w[start..start + cols]);
                }
            }
            EdgeFeatures { weight, table } => {
                let weights = w[weight..weight + 4 * EDGE].as_chunks::<4>().0;
                rows(dst, EDGE, |e, row| {
                    let [a, b, c, d] = data.edges[e];
                    let offset = table + data.nodes[data.neighbors[e] as usize] as usize * EDGE;
                    for ((v, &[x, y, z, t]), &bias) in
                        row.iter_mut().zip(weights).zip(&w[offset..offset + EDGE])
                    {
                        *v = a * x + b * y + c * z + d * t + bias;
                    }
                });
            }
            VectorGrad { weight } => {
                let weights = w[weight..weight + 4 * EDGE].as_chunks::<4>().0;
                // A four-value output here still costs a full 512-entry dot product.
                split_rows(dst, 4, 256, |i, row| {
                    let grad = &x[i * EDGE..(i + 1) * EDGE];
                    let mut sum = [0.; 4];
                    for (f, &d) in weights.iter().zip(grad) {
                        for j in 0..4 {
                            sum[j] += f[j] * d;
                        }
                    }
                    row.copy_from_slice(&sum);
                });
            }
            Linear { weight, bias } => {
                let weights = &w[weight..weight + width * cols];
                if out.rows == 0 {
                    return;
                }
                crate::blas::linear(x, weights, dst, out.rows, width, cols, bias.is_some());
                if let Some(b) = bias {
                    let bias = &w[b..b + cols];
                    split_rows(dst, cols, 131_072, |_, row| {
                        for (v, &add) in row.iter_mut().zip(bias) {
                            *v += add;
                        }
                    });
                }
            }
            Add => {
                split_rows(dst, cols, 131_072, |i, row| {
                    let start = i * cols;
                    let end = start + cols;
                    for ((v, &a), &b) in row.iter_mut().zip(&x[start..end]).zip(&y[start..end]) {
                        *v = a + b;
                    }
                });
            }
            Stack => {
                dst[..x.len()].copy_from_slice(x);
                dst[x.len()..].copy_from_slice(y);
            }
            Slice { start } => dst.copy_from_slice(&x[start..start + out.len()]),
            Silu => rows(dst, cols, |i, row| {
                let src = &x[i * cols..(i + 1) * cols];
                sigmoid_into(row, src);
                for (v, &a) in row.iter_mut().zip(src) {
                    *v *= a;
                }
            }),
            SiluGrad => rows(dst, cols, |i, row| {
                let src = &x[i * cols..(i + 1) * cols];
                let grad = &y[i * cols..(i + 1) * cols];
                sigmoid_into(row, src);
                for ((v, &a), &g) in row.iter_mut().zip(src).zip(grad) {
                    *v = g * *v * (1. + a * (1. - *v));
                }
            }),
            CenterAffine { table, bias } => rows(dst, cols, |i, row| {
                let r = inverse_rms(&x[i * width..][..width]);
                let base = table + data.nodes[i] as usize * cols;
                let v = &y[i * cols..][..cols];
                for j in 0..cols {
                    row[j] = (v[j] + w[base + j]) * r + w[bias + j];
                }
            }),
            CenterScale => rows(dst, cols, |i, row| {
                let r = inverse_rms(&x[i * width..][..width]);
                let g = &y[i * cols..][..cols];
                for j in 0..cols {
                    row[j] = g[j] * r;
                }
            }),
            CenterGrad { bias } => rows(dst, cols, |i, row| {
                let src = &x[i * cols..][..cols];
                let r = inverse_rms(src);
                let h = &y[i * 4 * cols..][..4 * cols];
                let g = &z[i * 4 * cols..][..4 * cols];
                let mut acc = [0f32; 8];
                for j in 0..4 * cols {
                    acc[j % 8] += (h[j] - w[bias + j]) * g[j];
                }
                let scale = -acc.iter().sum::<f32>() * r * r / cols as f32;
                for j in 0..cols {
                    row[j] = src[j] * scale;
                }
            }),
            GatedLinear { .. } | GatedAdjoint { .. } | SiluAdjoint { .. } => {
                unreachable!("Metal-only dense kernel")
            }
            Gate => rows(dst, cols, |i, row| {
                let src = &x[i * width..(i + 1) * width];
                let (v, g) = src.split_at(cols);
                sigmoid_into(row, g);
                for (o, &val) in row.iter_mut().zip(v) {
                    *o *= val;
                }
            }),
            GateGrad => rows(dst, cols, |i, row| {
                let h = cols / 2;
                let src = &x[i * cols..(i + 1) * cols];
                let grad = &y[i * h..(i + 1) * h];
                let (dv, dg) = row.split_at_mut(h);
                sigmoid_into(dv, &src[h..]);
                for j in 0..h {
                    let s = dv[j];
                    dv[j] = grad[j] * s;
                    dg[j] = dv[j] * src[j] * (1. - s);
                }
            }),
            RmsNorm { scale } => {
                let gain = &w[scale..scale + cols];
                rows(dst, cols, |i, row| {
                    let src = &x[i * cols..][..cols];
                    let r = inverse_rms(src);
                    for j in 0..cols {
                        row[j] = src[j] * r * gain[j];
                    }
                });
            }
            RmsNormGrad { scale } => {
                let gain = &w[scale..scale + cols];
                rows(dst, cols, |i, row| {
                    let src = &x[i * cols..][..cols];
                    let grad = &y[i * cols..][..cols];
                    let r = inverse_rms(src);
                    for j in 0..cols {
                        row[j] = grad[j] * gain[j];
                    }
                    let dr = dot(src, row) / cols as f32 * r * r;
                    for j in 0..cols {
                        row[j] = (row[j] - src[j] * dr) * r;
                    }
                });
            }
            Pair | PairGrad => {
                let pairs = data.pairs.len();
                let backward = matches!(kernel, PairGrad);
                rows(dst, EDGE, |i, row| {
                    let index = if backward {
                        data.directions[i] as usize / 2
                    } else {
                        i % pairs
                    };
                    let [a, b] = data.pairs[index].map(|v| v as usize);
                    let left = &x[a * EDGE..][..EDGE];
                    let right = &x[b * EDGE..][..EDGE];
                    let mut means = [0.; 8];
                    for (l, r) in left.as_chunks::<8>().0.iter().zip(right.as_chunks::<8>().0) {
                        for j in 0..8 {
                            means[j] += l[j] + r[j];
                        }
                    }
                    let mean = means.iter().sum::<f32>() / (2 * EDGE) as f32;
                    let mut vars = [0.; 8];
                    for (l, r) in left.as_chunks::<8>().0.iter().zip(right.as_chunks::<8>().0) {
                        for j in 0..8 {
                            vars[j] +=
                                (l[j] - mean) * (l[j] - mean) + (r[j] - mean) * (r[j] - mean);
                        }
                    }
                    let inv = 1. / (vars.iter().sum::<f32>() / (2 * EDGE) as f32 + 1e-5).sqrt();
                    if backward {
                        let ds = &y[index * EDGE..][..EDGE];
                        let dd = &y[(index + pairs) * EDGE..][..EDGE];
                        let mut sums = [0.; 8];
                        let mut projs = [0.; 8];
                        for j in 0..EDGE {
                            sums[j % 8] += ds[j];
                            projs[j % 8] += ((left[j] - mean) + (right[j] - mean)) * ds[j]
                                + (left[j] - right[j]) * dd[j];
                        }
                        let avg = sums.iter().sum::<f32>() / EDGE as f32;
                        let proj = projs.iter().sum::<f32>() / (EDGE * 2) as f32 * inv * inv;
                        let sign = if i == a { 1. } else { -1. };
                        let src = if i == a { left } else { right };
                        for j in 0..EDGE {
                            row[j] = (ds[j] + sign * dd[j] - avg - (src[j] - mean) * proj) * inv;
                        }
                    } else if i < pairs {
                        for j in 0..EDGE {
                            row[j] = ((left[j] - mean) + (right[j] - mean)) * inv;
                        }
                    } else {
                        for j in 0..EDGE {
                            row[j] = (left[j] - right[j]) * inv;
                        }
                    }
                });
            }
            PairCombine => {
                rows(dst, cols, |i, row| {
                    let direction = data.directions[i] as usize;
                    let t = direction / 2;
                    let even = &x[t * cols..][..cols];
                    let odd = &y[t * cols..][..cols];
                    let sign = if direction.is_multiple_of(2) { 1. } else { -1. };
                    for j in 0..cols {
                        row[j] = even[j] + sign * odd[j];
                    }
                });
            }
            PairCombineGrad { difference } => {
                rows(dst, cols, |i, row| {
                    let [a, b] = data.pairs[i].map(|v| v as usize);
                    let left = &x[a * cols..][..cols];
                    let right = &x[b * cols..][..cols];
                    let sign = if difference { -1. } else { 1. };
                    for j in 0..cols {
                        row[j] = left[j] + sign * right[j];
                    }
                });
            }
            Readout { weight, bias } => {
                let weights = &w[weight..weight + EDGE];
                for (v, row) in dst.iter_mut().zip(x.as_chunks::<EDGE>().0) {
                    *v = dot(row, weights) + w[bias];
                }
            }
            Seed { weight, edges } => {
                let weights = &w[weight..weight + EDGE];
                for (i, row) in dst.as_chunks_mut::<EDGE>().0.iter_mut().enumerate() {
                    let factor = if edges {
                        data.cutoff[data.nodes.len() + i]
                    } else {
                        1.
                    };
                    for (v, &a) in row.iter_mut().zip(weights) {
                        *v = factor * a;
                    }
                }
            }
            Scores | Context | ScoreGrad | QkvGrad | LogCutoffGrad => {
                attention(kernel, data, x, y, z, t, dst)
            }
        }
    }
}

// Keep small activations local. Parallelize independent rows only, so
// reductions within each row produce the same FP32 results.
fn rows(dst: &mut [f32], cols: usize, operation: impl Fn(usize, &mut [f32]) + Send + Sync) {
    // Additions and bias are bandwidth-bound, so use a larger minimum
    // chunk there than for nonlinearities and normalization.
    split_rows(dst, cols, 16_384, operation);
}
fn split_rows(
    dst: &mut [f32],
    cols: usize,
    grain: usize,
    operation: impl Fn(usize, &mut [f32]) + Send + Sync,
) {
    if dst.len() < grain * 2 {
        dst.chunks_exact_mut(cols)
            .enumerate()
            .for_each(|(i, row)| operation(i, row));
    } else {
        dst.par_chunks_exact_mut(cols)
            .with_min_len(grain.div_ceil(cols))
            .enumerate()
            .for_each(|(i, row)| operation(i, row));
    }
}

#[inline]
fn sigmoid_into(dst: &mut [f32], x: &[f32]) {
    debug_assert_eq!(dst.len(), x.len());
    #[cfg(target_os = "macos")]
    {
        #[link(name = "Accelerate", kind = "framework")]
        unsafe extern "C" {
            fn vvexpf(out: *mut f32, x: *const f32, n: *const i32);
        }
        for (o, f) in dst.chunks_mut(512).zip(x.chunks(512)) {
            let mut neg = [0f32; 512];
            for (v, &a) in neg.iter_mut().zip(f) {
                *v = -a;
            }
            // SAFETY: The temporary has 512 initialized elements. The
            // disjoint output slice is exactly the length passed to vForce.
            unsafe {
                vvexpf(o.as_mut_ptr(), neg.as_ptr(), &(o.len() as i32));
            }
            for a in o {
                *a = 1. / (1. + *a);
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    for (o, &q) in dst.iter_mut().zip(x) {
        *o = 1. / (1. + (-q).exp());
    }
}

fn inverse_rms(x: &[f32]) -> f32 {
    1. / (dot(x, x) / x.len() as f32 + f32::EPSILON).sqrt()
}

// Attention heads, normalization and readout rows are multiples of eight.
#[inline]
fn dot(x: &[f32], y: &[f32]) -> f32 {
    debug_assert!(x.len().is_multiple_of(8) && x.len() == y.len());
    let mut acc = [0.; 8];
    for (a, b) in x.as_chunks::<8>().0.iter().zip(y.as_chunks::<8>().0) {
        for i in 0..8 {
            acc[i] += a[i] * b[i];
        }
    }
    acc.iter().sum()
}

fn attention(
    op: Kernel,
    data: &Input,
    qkv: &[f32],
    p: &[f32],
    dy: &[f32],
    ds: &[f32],
    dst: &mut [f32],
) {
    use Kernel::*;
    // Each head sees only its own center and all its outgoing edges.
    // Matrices are stored in head-major order within a neighborhood.
    let scale = 1. / (HEAD as f32).sqrt();
    // Every head and query sees the same log cutoff per key. A zero
    // cutoff stays at negative infinity, masking the key in the softmax.
    let logs: Vec<f32> = if matches!(op, Scores) {
        data.cutoff.iter().map(|v| v.ln()).collect()
    } else {
        vec![]
    };
    if matches!(op, LogCutoffGrad) {
        dst.fill(0.);
    }
    // Output is either a ragged array of scores, one gradient per edge,
    // or token rows (centers first, followed by outgoing edges). Split all
    // three layouts at the same neighborhood boundary. No atomics or
    // cross-thread accumulation is required.
    let stride = match op {
        Context => EDGE,
        QkvGrad => 3 * EDGE,
        _ => 0,
    };
    let n = data.nodes.len();
    let (nodes, tail) = dst.split_at_mut(n * stride);
    let work = (&data.tokens[..n], nodes, tail);
    let compute = |(meta, nodes, tail): (&[[u32; 4]], &mut [f32], &mut [f32])| {
        let [first_atom, first_edge, _, first_score] = meta[0].map(|n| n as usize);
        for &[atom, first, count, base] in meta {
            let len = count as usize;
            let token = |j: usize| {
                if j == 0 {
                    atom as usize
                } else {
                    first as usize + j - 1
                }
            };
            for h in 0..HEADS {
                let qkv_base = |j| token(j) * (3 * EDGE) + h * HEAD;
                let output = |j| token(j) * EDGE + h * HEAD;
                for i in 0..len {
                    let start = base as usize + (h * len + i) * len;
                    let qi = qkv_base(i);
                    let oi = output(i);
                    match op {
                        Scores => {
                            let scores = &mut tail[start - first_score..start - first_score + len];
                            let mut max = f32::NEG_INFINITY;
                            for (j, v) in scores.iter_mut().enumerate() {
                                let k = qkv_base(j) + EDGE;
                                let a = dot(&qkv[qi..qi + HEAD], &qkv[k..k + HEAD]);
                                *v = a * scale + logs[token(j)];
                                max = max.max(*v);
                            }
                            let mut denom = 0.;
                            for v in &mut *scores {
                                *v = (*v - max).exp();
                                denom += *v;
                            }
                            for v in scores {
                                *v /= denom;
                            }
                        }
                        Context => {
                            let row = if i == 0 {
                                &mut nodes[oi - first_atom * EDGE..][..HEAD]
                            } else {
                                &mut tail[oi - first_edge * EDGE..][..HEAD]
                            };
                            let mut result = [0.; HEAD];
                            for j in 0..len {
                                let v = qkv_base(j) + 2 * EDGE;
                                let values = &qkv[v..v + HEAD];
                                let a = p[start + j];
                                for k in 0..HEAD {
                                    result[k] += a * values[k];
                                }
                            }
                            row.copy_from_slice(&result);
                        }
                        ScoreGrad => {
                            let dp = &mut tail[start - first_score..start - first_score + len];
                            let mut mu = 0.;
                            for j in 0..len {
                                let v = qkv_base(j) + 2 * EDGE;
                                dp[j] = dot(&dy[oi..oi + HEAD], &qkv[v..v + HEAD]);
                                mu += dp[j] * p[start + j];
                            }
                            for j in 0..len {
                                dp[j] = (dp[j] - mu) * p[start + j];
                            }
                        }
                        QkvGrad => {
                            // Gather all three gradients for one destination.
                            // Accumulate in source order and write each value once.
                            const CHUNK: usize = 16;
                            let row = if i == 0 {
                                &mut nodes[qi - first_atom * stride..][..2 * EDGE + HEAD]
                            } else {
                                &mut tail[qi - first_edge * stride..][..2 * EDGE + HEAD]
                            };
                            let column = base as usize + h * len * len + i;
                            for b in (0..HEAD).step_by(CHUNK) {
                                let mut dq = [0.; CHUNK];
                                let mut dk = [0.; CHUNK];
                                let mut dv = [0.; CHUNK];
                                for j in 0..len {
                                    let from = qkv_base(j) + b;
                                    let grad = &dy[output(j) + b..][..CHUNK];
                                    let src = &qkv[from..][..EDGE + CHUNK];
                                    let a = ds[start + j] * scale;
                                    let k = ds[column + j * len] * scale;
                                    let v = p[column + j * len];
                                    for t in 0..CHUNK {
                                        dq[t] += a * src[EDGE + t];
                                        dk[t] += k * src[t];
                                        dv[t] += v * grad[t];
                                    }
                                }
                                row[b..][..CHUNK].copy_from_slice(&dq);
                                row[EDGE + b..][..CHUNK].copy_from_slice(&dk);
                                row[2 * EDGE + b..][..CHUNK].copy_from_slice(&dv);
                            }
                        }
                        LogCutoffGrad => {
                            for j in 1..len {
                                tail[token(j) - first_edge] += qkv[start + j];
                            }
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }
    };
    if n < 4 || data.scores < 16_384 || matches!(op, LogCutoffGrad) {
        compute(work);
    } else {
        rayon::iter::split(work, |(meta, nodes, tail)| {
            if meta.len() <= 1 {
                return ((meta, nodes, tail), None);
            }
            let (left, right) = meta.split_at(meta.len() / 2);
            let (left_nodes, right_nodes) = nodes.split_at_mut(left.len() * stride);
            let mid = if stride == 0 {
                (right[0][3] - left[0][3]) as usize
            } else {
                (right[0][1] - left[0][1]) as usize * stride
            };
            let (left_tail, right_tail) = tail.split_at_mut(mid);
            (
                (left, left_nodes, left_tail),
                Some((right, right_nodes, right_tail)),
            )
        })
        .for_each(compute);
    }
}
