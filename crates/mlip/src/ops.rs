//! Forward and analytical reverse-mode primitives with zero-allocation buffer reuse,
//! fused bias + SiLU + pre-activation save, and runtime-checked vForce / Rayon dispatch.

use rayon::prelude::*;

use crate::gemm::{Backend, linear_nn, linear_nt};
use crate::simd::multiversion;
use crate::weights::{LinearLayer, Mlp, MlpNorm, RmsNorm};

const PAR_ELEM_THRESHOLD: usize = 32_768;

#[cfg(all(target_os = "macos", feature = "accelerate"))]
unsafe extern "C" {
    /// Apple Accelerate vForce vectorized expf: `z[i] = expf(x[i])` for `i in 0..*n`.
    fn vvexpf(z: *mut f32, x: *const f32, n: *const i32);
}

#[inline]
pub fn use_rayon(backend: Backend, threads: usize, len: usize) -> bool {
    // Keep small elementwise passes serial around Accelerate GEMMs. The heavier
    // SiLU kernels schedule independent vForce calls between GEMMs separately.
    matches!(backend.cpu_fallback(), Backend::Faer) && threads > 1 && len >= PAR_ELEM_THRESHOLD
}

#[inline]
pub fn resize_uninit_zero(buf: &mut Vec<f32>, len: usize) {
    if buf.len() < len {
        buf.resize(len, 0.0);
    } else {
        buf.truncate(len);
    }
}

/// Branchless, auto-vectorizable FP32 `exp(x)` (~1–2 ULP accuracy on `[-87.3, 88.0]`).
///
/// Eliminates slow scalar libm `expf` calls (especially on Windows MSVC UCRT) so LLVM
/// compiles `sigmoid`, `silu`, and `silu_bwd` into packed AVX2/NEON FMA loops.
#[inline(always)]
pub(crate) fn fast_exp_f32(x: f32) -> f32 {
    const LOG2_E: f32 = std::f32::consts::LOG2_E;
    // Cody-Waite split of ln(2) in f32: LN2_HI + LN2_LO == ln(2) to ~45 bits.
    const LN2_HI: f32 = 0.693_145_75;
    const LN2_LO: f32 = 1.428_606_8e-6;
    // Clamp so k = round(xc * log2(e)) stays in [-126, 127] and 2^k * p(r) never overflows.
    let xc = x.clamp(-87.336_54, 88.0);
    let kf = (xc * LOG2_E).round();
    let r = (xc - kf * LN2_HI) - kf * LN2_LO;
    // Degree-6 Taylor polynomial for exp(r) on [-ln(2)/2, ln(2)/2] (< 2 ULP).
    let p = (((((1.0_f32 / 720.0 * r + 1.0_f32 / 120.0) * r + 1.0_f32 / 24.0) * r
        + 1.0_f32 / 6.0)
        * r
        + 0.5)
        * r
        + 1.0)
        * r
        + 1.0;
    let exp_bits = ((kf as i32 + 127) as u32) << 23;
    p * f32::from_bits(exp_bits)
}

#[inline(always)]
pub fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + fast_exp_f32(-x))
}

#[inline(always)]
pub fn silu(x: f32) -> f32 {
    x * sigmoid(x)
}

#[inline(always)]
pub fn silu_bwd(x: f32, dy: f32) -> f32 {
    let s = sigmoid(x);
    dy * s * (1.0 + x * (1.0 - s))
}

#[cfg(all(target_os = "macos", feature = "accelerate"))]
const VFORCE_CHUNK: usize = 2048;

#[cfg(all(target_os = "macos", feature = "accelerate"))]
#[inline]
fn exp_neg_vforce(x: &[f32], out: &mut [f32; VFORCE_CHUNK]) {
    assert!(x.len() <= VFORCE_CHUNK);
    let mut neg = [0.0; VFORCE_CHUNK];
    for (n, &v) in neg.iter_mut().zip(x) {
        *n = -v;
    }
    // SAFETY: both arrays hold at least x.len() elements and do not alias.
    unsafe { vvexpf(out.as_mut_ptr(), neg.as_ptr(), &(x.len() as i32)) };
}

/// Fused bias addition + optional pre-activation copy + SiLU in-place.
pub fn bias_and_silu_inplace(
    backend: Backend,
    threads: usize,
    buf: &mut [f32],
    bias: &[f32],
    save_pre: Option<&mut [f32]>,
) {
    assert_eq!(buf.len() % bias.len(), 0);
    silu_forward(backend, threads, buf, Some(bias), save_pre);
}

/// Apply SiLU after bias/projections have already been added.
pub fn silu_inplace_with_save(
    backend: Backend,
    threads: usize,
    buf: &mut [f32],
    save_pre: Option<&mut [f32]>,
) {
    silu_forward(backend, threads, buf, None, save_pre);
}

fn silu_forward(
    _backend: Backend,
    threads: usize,
    buf: &mut [f32],
    bias: Option<&[f32]>,
    save_pre: Option<&mut [f32]>,
) {
    if let Some(ref pre) = save_pre {
        assert_eq!(pre.len(), buf.len());
    }
    // Choose the math kernel once for the whole tensor, including short final tasks.
    let dim = bias.map_or(1, <[f32]>::len);
    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    let vforce = matches!(_backend.cpu_fallback(), Backend::Accelerate)
        && buf.len() >= 256
        && dim <= VFORCE_CHUNK;
    let run = |values: &mut [f32], pre: Option<&mut [f32]>| {
        #[cfg(all(target_os = "macos", feature = "accelerate"))]
        if vforce {
            if let Some(bias) = bias {
                add_bias_rows(values, bias);
            }
            if let Some(pre) = pre {
                pre.copy_from_slice(values);
            }
            let mut ex = [0.0; VFORCE_CHUNK];
            for xs in values.chunks_mut(VFORCE_CHUNK) {
                exp_neg_vforce(xs, &mut ex);
                for (x, &e) in xs.iter_mut().zip(&ex) {
                    *x /= 1.0 + e;
                }
            }
            return;
        }
        if let Some(bias) = bias {
            bias_silu_rows(values, bias, pre);
        } else {
            if let Some(pre) = pre {
                pre.copy_from_slice(values);
            }
            silu_slice(values);
        }
    };
    // Whole rows keep the bias aligned. Each task writes its own activation and cache slices.
    let chunk = rows_per_task(dim) * dim;
    if threads > 1 && buf.len() >= PAR_ELEM_THRESHOLD {
        match save_pre {
            Some(pre) => buf
                .par_chunks_mut(chunk)
                .zip(pre.par_chunks_mut(chunk))
                .for_each(|(xs, pre)| run(xs, Some(pre))),
            None => buf.par_chunks_mut(chunk).for_each(|xs| run(xs, None)),
        }
    } else {
        run(buf, save_pre);
    }
}

/// Elements per Rayon task for row-wise elementwise kernels.
const TASK_ELEMS: usize = 16_384;

#[inline]
fn rows_per_task(dim: usize) -> usize {
    (TASK_ELEMS / dim.max(1)).max(1)
}

multiversion! {
    fn bias_silu_rows(buf: &mut [f32], bias: &[f32], pre: Option<&mut [f32]>) {
        let dim = bias.len();
        match pre {
            Some(pre) => {
                for (row, pre_row) in buf.chunks_exact_mut(dim).zip(pre.chunks_exact_mut(dim)) {
                    for ((y, p), &b) in row.iter_mut().zip(pre_row.iter_mut()).zip(bias) {
                        let v = *y + b;
                        *p = v;
                        *y = silu(v);
                    }
                }
            }
            None => {
                for row in buf.chunks_exact_mut(dim) {
                    for (y, &b) in row.iter_mut().zip(bias) {
                        *y = silu(*y + b);
                    }
                }
            }
        }
    }
}

multiversion! {
    fn silu_slice(buf: &mut [f32]) {
        for v in buf {
            *v = silu(*v);
        }
    }
}

multiversion! {
    fn silu_bwd_slice(dx: &mut [f32], pre: &[f32]) {
        for (g, &p) in dx.iter_mut().zip(pre) {
            *g = silu_bwd(p, *g);
        }
    }
}

multiversion! {
    fn add_bias_rows(out: &mut [f32], bias: &[f32]) {
        for row in out.chunks_exact_mut(bias.len()) {
            for (y, &b) in row.iter_mut().zip(bias) {
                *y += b;
            }
        }
    }
}

multiversion! {
    /// `dst[i] += src[i]`.
    pub fn add_assign(dst: &mut [f32], src: &[f32]) {
        for (a, &b) in dst.iter_mut().zip(src) {
            *a += b;
        }
    }
}

/// Parallel `dst += src` for large activation buffers.
pub fn add_assign_par(threads: usize, dst: &mut [f32], src: &[f32]) {
    assert_eq!(dst.len(), src.len());
    if threads > 1 && dst.len() >= PAR_ELEM_THRESHOLD {
        dst.par_chunks_mut(TASK_ELEMS)
            .zip(src.par_chunks(TASK_ELEMS))
            .for_each(|(d, s)| add_assign(d, s));
    } else {
        add_assign(dst, src);
    }
}

multiversion! {
    fn rms_fwd_rows(x: &[f32], y: &mut [f32], inv: &mut [f32], weight: &[f32], eps: f32) {
        let d = weight.len();
        let inv_d = 1.0_f32 / (d as f32);
        for ((xr, yr), r_out) in x.chunks_exact(d).zip(y.chunks_exact_mut(d)).zip(inv.iter_mut()) {
            let sq = crate::simd::dot(xr, xr);
            let r_inv = 1.0_f32 / (sq * inv_d + eps).sqrt();
            *r_out = r_inv;
            for ((o, &v), &w) in yr.iter_mut().zip(xr).zip(weight) {
                *o = w * v * r_inv;
            }
        }
    }
}

multiversion! {
    fn rms_bwd_rows(x: &[f32], dy: &[f32], inv: &[f32], dx: &mut [f32], weight: &[f32]) {
        let d = weight.len();
        let inv_d = 1.0_f32 / (d as f32);
        for (((xr, dyr), dxr), &r_inv) in x
            .chunks_exact(d)
            .zip(dy.chunks_exact(d))
            .zip(dx.chunks_exact_mut(d))
            .zip(inv)
        {
            // dot(dy * w, x) with independent lanes so it vectorizes.
            let mut acc = [0.0_f32; 16];
            let (xc, xt) = xr.as_chunks::<16>();
            let (gc, gt) = dyr.as_chunks::<16>();
            let (wc, wt) = weight.as_chunks::<16>();
            for ((xv, gv), wv) in xc.iter().zip(gc).zip(wc) {
                for l in 0..16 {
                    acc[l] += gv[l] * wv[l] * xv[l];
                }
            }
            let mut dot = crate::simd::reduce16(acc);
            for ((xv, gv), wv) in xt.iter().zip(gt).zip(wt) {
                dot += gv * wv * xv;
            }
            let coeff = r_inv * r_inv * dot * inv_d;
            for (((o, &g), &w), &v) in dxr.iter_mut().zip(dyr).zip(weight).zip(xr) {
                *o = r_inv * (g * w - coeff * v);
            }
        }
    }
}

/// In-place vectorized SiLU backward: `dx[i] *= sig(pre[i]) * (1 + pre[i] * (1 - sig(pre[i])))`.
pub fn silu_bwd_inplace(_backend: Backend, threads: usize, dx: &mut [f32], pre: &[f32]) {
    assert_eq!(dx.len(), pre.len());
    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    let vforce = matches!(_backend.cpu_fallback(), Backend::Accelerate) && dx.len() >= 256;
    let run = |(grad, pre): (&mut [f32], &[f32])| {
        #[cfg(all(target_os = "macos", feature = "accelerate"))]
        if vforce {
            let mut ex = [0.0; VFORCE_CHUNK];
            for (g, p) in grad.chunks_mut(VFORCE_CHUNK).zip(pre.chunks(VFORCE_CHUNK)) {
                exp_neg_vforce(p, &mut ex);
                for ((y, &x), &e) in g.iter_mut().zip(p).zip(&ex) {
                    let s = 1.0 / (1.0 + e);
                    *y *= s * (1.0 + x * (1.0 - s));
                }
            }
            return;
        }
        silu_bwd_slice(grad, pre);
    };
    if threads > 1 && dx.len() >= PAR_ELEM_THRESHOLD {
        dx.par_chunks_mut(TASK_ELEMS)
            .zip(pre.par_chunks(TASK_ELEMS))
            .for_each(run);
    } else {
        run((dx, pre));
    }
}

/// Add bias vector to every row of `out`.
pub fn add_bias_inplace(backend: Backend, threads: usize, out: &mut [f32], bias: &[f32]) {
    let dim = bias.len();
    assert_eq!(out.len() % dim, 0);
    if use_rayon(backend, threads, out.len()) {
        out.par_chunks_mut(rows_per_task(dim) * dim)
            .for_each(|rows| add_bias_rows(rows, bias));
    } else {
        add_bias_rows(out, bias);
    }
}

/// Forward pass of `Y = X @ W^T + b` into `out`.
pub fn linear_fwd(
    backend: Backend,
    threads: usize,
    layer: &LinearLayer,
    x: &[f32],
    rows: usize,
    out: &mut [f32],
) {
    linear_nt(
        backend,
        threads,
        rows,
        layer.out_dim,
        layer.in_dim,
        x,
        layer.weight_ref(),
        out,
        false,
    );
    add_bias_inplace(backend, threads, out, layer.bias.as_slice());
}

/// Backward pass `dX = dY @ W` (weights are frozen).
pub fn linear_bwd(
    backend: Backend,
    threads: usize,
    layer: &LinearLayer,
    dy: &[f32],
    rows: usize,
    dx: &mut [f32],
) {
    linear_nn(
        backend,
        threads,
        rows,
        layer.in_dim,
        layer.out_dim,
        dy,
        layer.weight_ref(),
        dx,
        false,
    );
}

/// Reusable ping-pong scratch pair for MLP forward/backward without per-eval allocation.
#[derive(Default)]
pub struct MlpScratch {
    pub a: Vec<f32>,
    pub b: Vec<f32>,
}

/// Saved hidden pre-activations for MLP backward pass (reusable buffers).
#[derive(Default)]
pub struct MlpCache {
    pub pre_acts: Vec<Vec<f32>>,
}

/// Forward pass of SiLU MLP into `out`, reusing `scratch` and optionally `cache`.
#[allow(clippy::too_many_arguments)]
pub fn mlp_fwd_into(
    backend: Backend,
    threads: usize,
    mlp: &Mlp,
    x: &[f32],
    rows: usize,
    out: &mut Vec<f32>,
    scratch: &mut MlpScratch,
    mut cache: Option<&mut MlpCache>,
) {
    let n_layers = mlp.layers.len();
    assert!(n_layers >= 1);

    if let Some(ref mut c) = cache {
        let needed = n_layers - 1;
        if c.pre_acts.len() < needed {
            c.pre_acts.resize_with(needed, Vec::new);
        }
    }

    if n_layers == 1 {
        let layer = &mlp.layers[0];
        resize_uninit_zero(out, rows * layer.out_dim);
        linear_fwd(backend, threads, layer, x, rows, out);
        return;
    }

    // Layer 0: x -> scratch.a
    let l0 = &mlp.layers[0];
    resize_uninit_zero(&mut scratch.a, rows * l0.out_dim);
    linear_nt(
        backend,
        threads,
        rows,
        l0.out_dim,
        l0.in_dim,
        x,
        l0.weight_ref(),
        &mut scratch.a,
        false,
    );
    let pre0 = cache.as_deref_mut().map(|c| {
        resize_uninit_zero(&mut c.pre_acts[0], rows * l0.out_dim);
        c.pre_acts[0].as_mut_slice()
    });
    bias_and_silu_inplace(backend, threads, &mut scratch.a, l0.bias.as_slice(), pre0);

    let mut cur_is_a = true;
    for idx in 1..n_layers {
        let layer = &mlp.layers[idx];
        let is_last = idx + 1 == n_layers;
        if is_last {
            resize_uninit_zero(out, rows * layer.out_dim);
            let src = if cur_is_a { &scratch.a } else { &scratch.b };
            linear_fwd(backend, threads, layer, src, rows, out);
        } else if cur_is_a {
            resize_uninit_zero(&mut scratch.b, rows * layer.out_dim);
            linear_nt(
                backend,
                threads,
                rows,
                layer.out_dim,
                layer.in_dim,
                &scratch.a,
                layer.weight_ref(),
                &mut scratch.b,
                false,
            );
            let pre = cache.as_deref_mut().map(|c| {
                resize_uninit_zero(&mut c.pre_acts[idx], rows * layer.out_dim);
                c.pre_acts[idx].as_mut_slice()
            });
            bias_and_silu_inplace(backend, threads, &mut scratch.b, layer.bias.as_slice(), pre);
            cur_is_a = false;
        } else {
            resize_uninit_zero(&mut scratch.a, rows * layer.out_dim);
            linear_nt(
                backend,
                threads,
                rows,
                layer.out_dim,
                layer.in_dim,
                &scratch.b,
                layer.weight_ref(),
                &mut scratch.a,
                false,
            );
            let pre = cache.as_deref_mut().map(|c| {
                resize_uninit_zero(&mut c.pre_acts[idx], rows * layer.out_dim);
                c.pre_acts[idx].as_mut_slice()
            });
            bias_and_silu_inplace(backend, threads, &mut scratch.a, layer.bias.as_slice(), pre);
            cur_is_a = true;
        }
    }
}

/// Backward pass of SiLU MLP into `dx_out`, reusing `scratch`.
#[allow(clippy::too_many_arguments)]
pub fn mlp_bwd_into(
    backend: Backend,
    threads: usize,
    mlp: &Mlp,
    cache: &MlpCache,
    dy: &[f32],
    rows: usize,
    dx_out: &mut Vec<f32>,
    scratch: &mut MlpScratch,
) {
    let n_layers = mlp.layers.len();
    assert!(n_layers >= 1);

    if n_layers == 1 {
        let layer = &mlp.layers[0];
        resize_uninit_zero(dx_out, rows * layer.in_dim);
        linear_bwd(backend, threads, layer, dy, rows, dx_out);
        return;
    }

    // Last layer: dy -> scratch.a
    let last = &mlp.layers[n_layers - 1];
    resize_uninit_zero(&mut scratch.a, rows * last.in_dim);
    linear_bwd(backend, threads, last, dy, rows, &mut scratch.a);
    silu_bwd_inplace(
        backend,
        threads,
        &mut scratch.a,
        &cache.pre_acts[n_layers - 2],
    );

    let mut cur_is_a = true;
    for idx in (0..(n_layers - 1)).rev() {
        let layer = &mlp.layers[idx];
        if idx == 0 {
            resize_uninit_zero(dx_out, rows * layer.in_dim);
            let src = if cur_is_a { &scratch.a } else { &scratch.b };
            linear_bwd(backend, threads, layer, src, rows, dx_out);
        } else if cur_is_a {
            resize_uninit_zero(&mut scratch.b, rows * layer.in_dim);
            linear_bwd(backend, threads, layer, &scratch.a, rows, &mut scratch.b);
            silu_bwd_inplace(backend, threads, &mut scratch.b, &cache.pre_acts[idx - 1]);
            cur_is_a = false;
        } else {
            resize_uninit_zero(&mut scratch.a, rows * layer.in_dim);
            linear_bwd(backend, threads, layer, &scratch.b, rows, &mut scratch.a);
            silu_bwd_inplace(backend, threads, &mut scratch.a, &cache.pre_acts[idx - 1]);
            cur_is_a = true;
        }
    }
}

/// Forward pass of PyTorch `nn.RMSNorm` into `y_out` and `inv_rms_out`.
pub fn rms_norm_fwd_into(
    backend: Backend,
    norm: &RmsNorm,
    x: &[f32],
    rows: usize,
    threads: usize,
    y_out: &mut Vec<f32>,
    inv_rms_out: &mut Vec<f32>,
) {
    let d = norm.dim;
    resize_uninit_zero(y_out, rows * d);
    resize_uninit_zero(inv_rms_out, rows);
    let weight = norm.weight.as_slice();
    let eps = norm.eps;

    let rows_task = rows_per_task(d);
    if use_rayon(backend, threads, y_out.len()) {
        y_out
            .par_chunks_mut(rows_task * d)
            .zip(inv_rms_out.par_chunks_mut(rows_task))
            .zip(x[..rows * d].par_chunks(rows_task * d))
            .for_each(|((yr, ir), xr)| rms_fwd_rows(xr, yr, ir, weight, eps));
    } else {
        rms_fwd_rows(&x[..rows * d], y_out, inv_rms_out, weight, eps);
    }
}

/// Backward pass of PyTorch `nn.RMSNorm` into `dx_out`.
#[allow(clippy::too_many_arguments)]
pub fn rms_norm_bwd_into(
    backend: Backend,
    norm: &RmsNorm,
    x: &[f32],
    inv_rms: &[f32],
    dy: &[f32],
    rows: usize,
    threads: usize,
    dx_out: &mut Vec<f32>,
) {
    let d = norm.dim;
    resize_uninit_zero(dx_out, rows * d);
    let weight = norm.weight.as_slice();

    let rows_task = rows_per_task(d);
    if use_rayon(backend, threads, dx_out.len()) {
        dx_out
            .par_chunks_mut(rows_task * d)
            .zip(x[..rows * d].par_chunks(rows_task * d))
            .zip(dy[..rows * d].par_chunks(rows_task * d))
            .zip(inv_rms[..rows].par_chunks(rows_task))
            .for_each(|(((dxr, xr), dyr), ir)| rms_bwd_rows(xr, dyr, ir, dxr, weight));
    } else {
        rms_bwd_rows(
            &x[..rows * d],
            &dy[..rows * d],
            &inv_rms[..rows],
            dx_out,
            weight,
        );
    }
}

#[derive(Default)]
pub struct MlpNormCache {
    pub mlp: MlpCache,
    pub norm_in: Vec<f32>,
    pub inv_rms: Vec<f32>,
}

#[allow(clippy::too_many_arguments)]
pub fn mlp_norm_fwd_into(
    backend: Backend,
    threads: usize,
    block: &MlpNorm,
    x: &[f32],
    rows: usize,
    out: &mut Vec<f32>,
    scratch: &mut MlpScratch,
    cache: &mut MlpNormCache,
    save_cache: bool,
) {
    mlp_fwd_into(
        backend,
        threads,
        &block.mlp,
        x,
        rows,
        &mut cache.norm_in,
        scratch,
        if save_cache {
            Some(&mut cache.mlp)
        } else {
            None
        },
    );
    rms_norm_fwd_into(
        backend,
        &block.norm,
        &cache.norm_in,
        rows,
        threads,
        out,
        &mut cache.inv_rms,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn mlp_norm_bwd_into(
    backend: Backend,
    threads: usize,
    block: &MlpNorm,
    cache: &MlpNormCache,
    dy: &[f32],
    rows: usize,
    dx_out: &mut Vec<f32>,
    d_norm_scratch: &mut Vec<f32>,
    scratch: &mut MlpScratch,
) {
    rms_norm_bwd_into(
        backend,
        &block.norm,
        &cache.norm_in,
        &cache.inv_rms,
        dy,
        rows,
        threads,
        d_norm_scratch,
    );
    mlp_bwd_into(
        backend,
        threads,
        &block.mlp,
        &cache.mlp,
        d_norm_scratch,
        rows,
        dx_out,
        scratch,
    );
}

/// Polynomial envelope cutoff (`p = 4`) matching `nn_util.get_cutoff`.
#[inline]
pub fn poly_cutoff_with_deriv(r: f32, r_max: f32) -> (f32, f32) {
    if r >= r_max {
        return (0.0, 0.0);
    }
    let u = r / r_max;
    let u2 = u * u;
    let u3 = u2 * u;
    let u4 = u2 * u2;
    let u5 = u4 * u;
    let u6 = u3 * u3;
    let c = 1.0 - 15.0 * u4 + 24.0 * u5 - 10.0 * u6;
    let dc_dr = (-60.0 * u3 + 120.0 * u4 - 60.0 * u5) / r_max;
    (c, dc_dr)
}

/// Bessel radial basis (`num_bases = 8`) with derivative wrt distance `r`.
#[inline]
pub fn bessel_with_deriv(r: f32, weights: &[f32; 8], prefactor: f32) -> ([f32; 8], [f32; 8]) {
    let mut b = [0.0_f32; 8];
    let mut db = [0.0_f32; 8];
    let inv_r = 1.0 / r;
    let inv_r2 = inv_r * inv_r;
    for k in 0..8 {
        let w = weights[k];
        let wr = w * r;
        let (s, c) = wr.sin_cos();
        b[k] = prefactor * s * inv_r;
        db[k] = prefactor * (wr * c - s) * inv_r2;
    }
    (b, db)
}

/// Real spherical harmonics `lmax = 3`, component normalization (`sqrt(2l + 1)`),
/// evaluated at unit vector `(x, y, z)`. Matches `e3nn` / `orb_models.common.models.angular`.
#[inline]
pub fn spherical_harmonics_l3(x: f32, y: f32, z: f32) -> [f32; 16] {
    let sqrt3 = 3.0_f32.sqrt();
    let sqrt5 = 5.0_f32.sqrt();
    let sqrt7 = 7.0_f32.sqrt();
    let s5_6 = (5.0_f32 / 6.0).sqrt();
    let s3_8 = (3.0_f32 / 8.0).sqrt();

    let y2 = y * y;
    let x2z2 = x * x + z * z;

    let sh_2_0 = sqrt3 * x * z;
    let sh_2_1 = sqrt3 * x * y;
    let sh_2_2 = y2 - 0.5 * x2z2;
    let sh_2_3 = sqrt3 * y * z;
    let sh_2_4 = 0.5 * sqrt3 * (z * z - x * x);

    let q = 4.0 * y2 - x2z2;
    let sh_3_0 = s5_6 * (sh_2_0 * z + sh_2_4 * x);
    let sh_3_1 = sqrt5 * sh_2_0 * y;
    let sh_3_2 = s3_8 * q * x;
    let sh_3_3 = 0.5 * y * (2.0 * y2 - 3.0 * x2z2);
    let sh_3_4 = s3_8 * z * q;
    let sh_3_5 = sqrt5 * sh_2_4 * y;
    let sh_3_6 = s5_6 * (sh_2_4 * z - sh_2_0 * x);

    [
        1.0,
        sqrt3 * x,
        sqrt3 * y,
        sqrt3 * z,
        sqrt5 * sh_2_0,
        sqrt5 * sh_2_1,
        sqrt5 * sh_2_2,
        sqrt5 * sh_2_3,
        sqrt5 * sh_2_4,
        sqrt7 * sh_3_0,
        sqrt7 * sh_3_1,
        sqrt7 * sh_3_2,
        sqrt7 * sh_3_3,
        sqrt7 * sh_3_4,
        sqrt7 * sh_3_5,
        sqrt7 * sh_3_6,
    ]
}

/// Backward pass of `spherical_harmonics_l3`: given `(x, y, z)` (unit vector) and `d_sh[16]`,
/// returns `(d_x, d_y, d_z)` wrt the unit vector components.
#[inline]
pub fn spherical_harmonics_l3_bwd(x: f32, y: f32, z: f32, d_sh: &[f32; 16]) -> [f32; 3] {
    let sqrt3 = 3.0_f32.sqrt();
    let sqrt5 = 5.0_f32.sqrt();
    let sqrt7 = 7.0_f32.sqrt();
    let s5_6 = (5.0_f32 / 6.0).sqrt();
    let s3_8 = (3.0_f32 / 8.0).sqrt();

    let y2 = y * y;
    let x2 = x * x;
    let z2 = z * z;
    let x2z2 = x2 + z2;

    let sh_2_0 = sqrt3 * x * z;
    let sh_2_4 = 0.5 * sqrt3 * (z2 - x2);
    let q = 4.0 * y2 - x2z2;

    let g1_0 = sqrt3 * d_sh[1];
    let g1_1 = sqrt3 * d_sh[2];
    let g1_2 = sqrt3 * d_sh[3];

    let g2_0 = sqrt5 * d_sh[4];
    let g2_1 = sqrt5 * d_sh[5];
    let g2_2 = sqrt5 * d_sh[6];
    let g2_3 = sqrt5 * d_sh[7];
    let g2_4 = sqrt5 * d_sh[8];

    let g3_0 = sqrt7 * d_sh[9];
    let g3_1 = sqrt7 * d_sh[10];
    let g3_2 = sqrt7 * d_sh[11];
    let g3_3 = sqrt7 * d_sh[12];
    let g3_4 = sqrt7 * d_sh[13];
    let g3_5 = sqrt7 * d_sh[14];
    let g3_6 = sqrt7 * d_sh[15];

    let ds20_dx = sqrt3 * z;
    let ds20_dz = sqrt3 * x;
    let ds24_dx = -sqrt3 * x;
    let ds24_dz = sqrt3 * z;

    let mut dx = g1_0 + g2_0 * ds20_dx + g2_1 * (sqrt3 * y) + g2_2 * (-x) + g2_4 * ds24_dx;
    let mut dy = g1_1 + g2_1 * (sqrt3 * x) + g2_2 * (2.0 * y) + g2_3 * (sqrt3 * z);
    let mut dz = g1_2 + g2_0 * ds20_dz + g2_2 * (-z) + g2_3 * (sqrt3 * y) + g2_4 * ds24_dz;

    dx += g3_0 * s5_6 * (ds20_dx * z + ds24_dx * x + sh_2_4);
    dz += g3_0 * s5_6 * (ds20_dz * z + sh_2_0 + ds24_dz * x);

    dx += g3_1 * sqrt5 * ds20_dx * y;
    dy += g3_1 * sqrt5 * sh_2_0;
    dz += g3_1 * sqrt5 * ds20_dz * y;

    dx += g3_2 * s3_8 * (q - 2.0 * x2);
    dy += g3_2 * s3_8 * (8.0 * y * x);
    dz += g3_2 * s3_8 * (-2.0 * z * x);

    dx += g3_3 * (-3.0 * y * x);
    dy += g3_3 * (3.0 * y2 - 1.5 * x2z2);
    dz += g3_3 * (-3.0 * y * z);

    dx += g3_4 * s3_8 * (-2.0 * x * z);
    dy += g3_4 * s3_8 * (8.0 * y * z);
    dz += g3_4 * s3_8 * (q - 2.0 * z2);

    dx += g3_5 * sqrt5 * ds24_dx * y;
    dy += g3_5 * sqrt5 * sh_2_4;
    dz += g3_5 * sqrt5 * ds24_dz * y;

    dx += g3_6 * s5_6 * (ds24_dx * z - ds20_dx * x - sh_2_0);
    dz += g3_6 * s5_6 * (ds24_dz * z + sh_2_4 - ds20_dz * x);

    [dx, dy, dz]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_silu_matches_serial_with_partial_tasks() {
        // 129 rows per task, then one short row. Neither the task target nor the
        // vForce block size is a multiple of the bias width.
        let bias: Vec<_> = (0..127).map(|i| i as f32 / 64.0 - 1.0).collect();
        let input: Vec<_> = (0..259 * bias.len())
            .map(|i| (i % 251) as f32 / 16.0 - 8.0)
            .collect();
        for backend in [
            Backend::Faer,
            #[cfg(all(target_os = "macos", feature = "accelerate"))]
            Backend::Accelerate,
        ] {
            let mut expected = input.clone();
            let mut pre = vec![0.0; input.len()];
            bias_and_silu_inplace(backend, 1, &mut expected, &bias, Some(&mut pre));
            let mut grad = input.clone();
            silu_bwd_inplace(backend, 1, &mut grad, &pre);

            crate::gemm::mlip_pool(4).install(|| {
                let mut values = input.clone();
                let mut saved = vec![0.0; input.len()];
                bias_and_silu_inplace(backend, 4, &mut values, &bias, Some(&mut saved));
                assert_eq!(saved, pre);
                assert_eq!(values, expected);
                let mut dx = input.clone();
                silu_bwd_inplace(backend, 4, &mut dx, &saved);
                assert_eq!(dx, grad);

                values.copy_from_slice(&pre);
                silu_inplace_with_save(backend, 4, &mut values, None);
                assert_eq!(values, expected);
            });
        }
    }

    #[test]
    fn fast_exp_f32_matches_libm_within_3e_7_relative_error() {
        let mut max_rel = 0.0_f32;
        for i in -8000..=8000 {
            let x = (i as f32) * 0.01;
            let got = fast_exp_f32(x);
            let expected = x.exp();
            let rel = (got - expected).abs() / expected;
            if rel > max_rel {
                max_rel = rel;
            }
            assert!(
                rel < 3e-7,
                "x={x}: fast_exp_f32={got} vs exp={expected} (rel={rel:.2e})"
            );
        }
        assert!(max_rel < 3e-7, "max_rel={max_rel:.2e}");
        assert!((fast_exp_f32(0.0) - 1.0).abs() < 1e-6);
        // Sigmoid stays finite and accurate at extreme tails.
        assert!((sigmoid(100.0) - 1.0).abs() < 1e-6);
        assert!(sigmoid(-100.0) >= 0.0 && sigmoid(-100.0) < 1e-6);
        assert!(silu(-100.0).is_finite() && silu(100.0).is_finite());
        assert!(silu_bwd(-100.0, 1.0).is_finite() && silu_bwd(100.0, 1.0).is_finite());
    }
}
