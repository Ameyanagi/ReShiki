//! Parallel, vectorized message-passing kernels over the molecular graph.
//!
//! Scatter-adds are computed per destination node over a CSR index that lists each
//! node's edges in ascending edge order, so every sum is accumulated in exactly the same
//! order as the serial edge loop: results are deterministic and race-free, independent
//! of the thread count.

use rayon::prelude::*;

use crate::ops::silu;
use crate::simd::multiversion;

/// Below this many scalar updates the kernels stay on the calling thread.
const PAR_MIN_WORK: usize = 32_768;

/// Target scalar updates per Rayon task.
const TASK_WORK: usize = 16_384;

#[inline]
fn parallel(threads: usize, work: usize) -> bool {
    threads > 1 && work >= PAR_MIN_WORK
}

#[inline]
fn rows_per_task(width: usize) -> usize {
    (TASK_WORK / width.max(1)).max(1)
}

/// Edge ids grouped by node, ascending within each node.
#[derive(Debug, Default, Clone)]
pub struct Csr {
    pub offsets: Vec<usize>,
    pub edges: Vec<usize>,
}

impl Csr {
    /// Group edge ids `0..keys.len()` by `keys[e]` (a node id below `n_nodes`).
    pub fn build(&mut self, n_nodes: usize, keys: &[usize]) {
        self.offsets.clear();
        self.offsets.resize(n_nodes + 1, 0);
        for &k in keys {
            self.offsets[k + 1] += 1;
        }
        for i in 0..n_nodes {
            self.offsets[i + 1] += self.offsets[i];
        }
        self.edges.clear();
        self.edges.resize(keys.len(), 0);
        let mut next = self.offsets[..n_nodes].to_vec();
        for (e, &k) in keys.iter().enumerate() {
            self.edges[next[k]] = e;
            next[k] += 1;
        }
    }

    #[inline]
    pub fn node(&self, i: usize) -> &[usize] {
        &self.edges[self.offsets[i]..self.offsets[i + 1]]
    }
}

multiversion! {
    fn edge_first_rows(
        rows: &mut [f32],
        pre: Option<&mut [f32]>,
        first_edge: usize,
        bias: &[f32],
        p_send: &[f32],
        p_recv: &[f32],
        senders: &[usize],
        receivers: &[usize],
    ) {
        let h = bias.len();
        let mut pre = pre;
        for (local, row) in rows.chunks_exact_mut(h).enumerate() {
            let e = first_edge + local;
            let ps = &p_send[senders[e] * h..(senders[e] + 1) * h];
            let pr = &p_recv[receivers[e] * h..(receivers[e] + 1) * h];
            match pre.as_deref_mut() {
                Some(pre) => {
                    let pre_row = &mut pre[local * h..(local + 1) * h];
                    for j in 0..h {
                        let v = row[j] + (bias[j] + ps[j] + pr[j]);
                        pre_row[j] = v;
                        row[j] = silu(v);
                    }
                }
                None => {
                    for j in 0..h {
                        row[j] = silu(row[j] + (bias[j] + ps[j] + pr[j]));
                    }
                }
            }
        }
    }
}

/// First `edge_mlp` layer epilogue: `a[e] = silu(a[e] + b + p_send[s] + p_recv[r])`,
/// saving the pre-activation in `pre` when given.
#[allow(clippy::too_many_arguments)]
pub fn edge_first_act(
    threads: usize,
    a: &mut [f32],
    pre: Option<&mut [f32]>,
    bias: &[f32],
    p_send: &[f32],
    p_recv: &[f32],
    senders: &[usize],
    receivers: &[usize],
) {
    let h = bias.len();
    if !parallel(threads, a.len()) {
        edge_first_rows(a, pre, 0, bias, p_send, p_recv, senders, receivers);
        return;
    }
    let rows = rows_per_task(h);
    match pre {
        Some(pre) => a
            .par_chunks_mut(rows * h)
            .zip(pre.par_chunks_mut(rows * h))
            .enumerate()
            .for_each(|(t, (chunk, pre))| {
                edge_first_rows(
                    chunk,
                    Some(pre),
                    t * rows,
                    bias,
                    p_send,
                    p_recv,
                    senders,
                    receivers,
                );
            }),
        None => a
            .par_chunks_mut(rows * h)
            .enumerate()
            .for_each(|(t, chunk)| {
                edge_first_rows(
                    chunk,
                    None,
                    t * rows,
                    bias,
                    p_send,
                    p_recv,
                    senders,
                    receivers,
                );
            }),
    }
}

multiversion! {
    fn gather_rows(
        out: &mut [f32],
        first_node: usize,
        src: &[f32],
        weights: Option<&[f32]>,
        csr: &Csr,
    ) {
        let d = src.len() / csr.edges.len().max(1);
        for (local, row) in out.chunks_exact_mut(d).enumerate() {
            row.fill(0.0);
            for &e in csr.node(first_node + local) {
                let s = &src[e * d..(e + 1) * d];
                match weights {
                    Some(w) => {
                        let we = w[e];
                        for (o, &v) in row.iter_mut().zip(s) {
                            *o += v * we;
                        }
                    }
                    None => {
                        for (o, &v) in row.iter_mut().zip(s) {
                            *o += v;
                        }
                    }
                }
            }
        }
    }
}

/// `out[i] = sum over edges e of node i (ascending) of weights[e] * src[e]` (`src` is
/// `E x d`, `out` is `N x d`; unweighted when `weights` is `None`).
pub fn gather(threads: usize, out: &mut [f32], src: &[f32], weights: Option<&[f32]>, csr: &Csr) {
    let n = csr.offsets.len() - 1;
    if n == 0 {
        return;
    }
    let d = out.len() / n;
    debug_assert_eq!(src.len(), csr.edges.len() * d);
    if csr.edges.is_empty() {
        out.fill(0.0);
        return;
    }
    if !parallel(threads, src.len()) {
        gather_rows(out, 0, src, weights, csr);
        return;
    }
    // Balance by node count; molecular graphs have similar degrees.
    let rows = rows_per_task(d * (csr.edges.len() / n).max(1));
    out.par_chunks_mut(rows * d)
        .enumerate()
        .for_each(|(t, chunk)| gather_rows(chunk, t * rows, src, weights, csr));
}

/// Attention gates: `sig_* = sigmoid(logit + bias)` and the cutoff-weighted
/// aggregation factors `ra = sig_recv * c`, `sa = sig_send * c`.
pub struct Gates<'a> {
    pub sig_recv: &'a mut [f32],
    pub sig_send: &'a mut [f32],
    pub ra: &'a mut [f32],
    pub sa: &'a mut [f32],
}

multiversion! {
    pub fn attention_gates(logits: &[f32], bias: [f32; 2], cutoffs: &[f32], gates: Gates<'_>) {
        let Gates { sig_recv, sig_send, ra, sa } = gates;
        for (e, &c) in cutoffs.iter().enumerate() {
            let sr = crate::ops::sigmoid(logits[2 * e] + bias[0]);
            let ss = crate::ops::sigmoid(logits[2 * e + 1] + bias[1]);
            sig_recv[e] = sr;
            sig_send[e] = ss;
            ra[e] = sr * c;
            sa[e] = ss * c;
        }
    }
}

/// Per-edge inputs of the attention backward pass.
pub struct AttnBwd<'a> {
    pub senders: &'a [usize],
    pub receivers: &'a [usize],
    pub cutoffs: &'a [f32],
    pub sig_recv: &'a [f32],
    pub sig_send: &'a [f32],
    /// `E x d` updated edges saved by the forward pass.
    pub updated_edges: &'a [f32],
    /// `N x d` gradients of the receive / send aggregations.
    pub d_recv_agg: &'a [f32],
    pub d_sent_agg: &'a [f32],
}

multiversion! {
    fn attention_bwd_rows(
        inp: &AttnBwd<'_>,
        first_edge: usize,
        due: &mut [f32],
        d_cutoffs: &mut [f32],
        d_attn: &mut [f32],
    ) {
        let d = inp.updated_edges.len() / inp.cutoffs.len();
        for (local, due_row) in due.chunks_exact_mut(d).enumerate() {
            let e = first_edge + local;
            let s = inp.senders[e];
            let r = inp.receivers[e];
            let c = inp.cutoffs[e];
            let sr = inp.sig_recv[e];
            let ss = inp.sig_send[e];
            let ra = sr * c;
            let sa = ss * c;
            let ue = &inp.updated_edges[e * d..(e + 1) * d];
            let dra = &inp.d_recv_agg[r * d..(r + 1) * d];
            let dsa = &inp.d_sent_agg[s * d..(s + 1) * d];
            let mut acc_r = [0.0_f32; 16];
            let mut acc_s = [0.0_f32; 16];
            let mut j = 0;
            while j + 16 <= d {
                for l in 0..16 {
                    let drj = dra[j + l];
                    let dsj = dsa[j + l];
                    let uej = ue[j + l];
                    due_row[j + l] += drj * ra + dsj * sa;
                    acc_r[l] += drj * uej;
                    acc_s[l] += dsj * uej;
                }
                j += 16;
            }
            let mut gr = crate::simd::reduce16(acc_r);
            let mut gs = crate::simd::reduce16(acc_s);
            while j < d {
                let drj = dra[j];
                let dsj = dsa[j];
                due_row[j] += drj * ra + dsj * sa;
                gr += drj * ue[j];
                gs += dsj * ue[j];
                j += 1;
            }
            d_cutoffs[local] += gr * sr + gs * ss;
            d_attn[2 * local] = gr * c * sr * (1.0 - sr);
            d_attn[2 * local + 1] = gs * c * ss * (1.0 - ss);
        }
    }
}

/// Attention-weighted aggregation backward: accumulates into `due` (`E x d`) and
/// `d_cutoffs`, and writes the attention-logit gradients `d_attn` (`E x 2`).
pub fn attention_bwd(
    threads: usize,
    inp: &AttnBwd<'_>,
    due: &mut [f32],
    d_cutoffs: &mut [f32],
    d_attn: &mut [f32],
) {
    let n_edges = inp.cutoffs.len();
    if n_edges == 0 {
        return;
    }
    let d = inp.updated_edges.len() / n_edges;
    if !parallel(threads, 3 * due.len()) {
        attention_bwd_rows(inp, 0, due, d_cutoffs, d_attn);
        return;
    }
    let rows = rows_per_task(3 * d);
    due.par_chunks_mut(rows * d)
        .zip(d_cutoffs.par_chunks_mut(rows))
        .zip(d_attn.par_chunks_mut(2 * rows))
        .enumerate()
        .for_each(|(t, ((due, dc), da))| attention_bwd_rows(inp, t * rows, due, dc, da));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csr_lists_edges_per_node_in_ascending_order() {
        let mut csr = Csr::default();
        csr.build(4, &[2, 0, 2, 3, 0, 2]);
        assert_eq!(csr.offsets, vec![0, 2, 2, 5, 6]);
        assert_eq!(csr.node(0), &[1, 4]);
        assert_eq!(csr.node(1), &[] as &[usize]);
        assert_eq!(csr.node(2), &[0, 2, 5]);
        assert_eq!(csr.node(3), &[3]);
    }

    #[test]
    fn parallel_gather_is_bitwise_identical_to_serial_scatter() {
        let n = 37;
        let d = 256;
        let keys: Vec<usize> = (0..900).map(|e| (e * 7 + e / 13) % n).collect();
        let src: Vec<f32> = (0..keys.len() * d)
            .map(|i| ((i * 31 % 1009) as f32).sin())
            .collect();
        let w: Vec<f32> = (0..keys.len()).map(|e| (e as f32 * 0.37).cos()).collect();
        let mut serial = vec![0.0_f32; n * d];
        for (e, &k) in keys.iter().enumerate() {
            for j in 0..d {
                serial[k * d + j] += src[e * d + j] * w[e];
            }
        }
        let mut csr = Csr::default();
        csr.build(n, &keys);
        for threads in [1, 8] {
            let mut out = vec![1.0_f32; n * d];
            crate::gemm::mlip_pool(threads)
                .install(|| gather(threads, &mut out, &src, Some(&w), &csr));
            assert!(
                out.iter()
                    .zip(&serial)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
            );
        }
    }
}
