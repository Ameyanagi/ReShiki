//! Forward and analytical reverse-mode primitives with zero-allocation buffer reuse,
//! fused bias + SiLU + pre-activation save, and runtime-checked vForce / Rayon dispatch.

use rayon::prelude::*;

use crate::gemm::{Backend, sgemm_nn, sgemm_nt};
use crate::weights::{LinearLayer, Mlp, MlpNorm, RmsNorm};

const PAR_ELEM_THRESHOLD: usize = 32_768;

#[cfg(all(target_os = "macos", feature = "accelerate"))]
unsafe extern "C" {
    /// Apple Accelerate vForce vectorized expf: `z[i] = expf(x[i])` for `i in 0..*n`.
    fn vvexpf(z: *mut f32, x: *const f32, n: *const i32);
}

#[inline]
pub fn use_rayon(backend: Backend, threads: usize, len: usize) -> bool {
    // Never mix Rayon spinning threads with Apple Accelerate's GCD/AMX thread pool.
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

/// Fused bias addition + optional pre-activation copy + SiLU in-place.
pub fn bias_and_silu_inplace(
    backend: Backend,
    threads: usize,
    buf: &mut [f32],
    bias: &[f32],
    #[cfg_attr(
        not(all(target_os = "macos", feature = "accelerate")),
        allow(unused_mut)
    )]
    mut save_pre: Option<&mut [f32]>,
) {
    let dim = bias.len();
    assert_eq!(buf.len() % dim, 0);
    if let Some(ref pre) = save_pre {
        assert_eq!(pre.len(), buf.len());
    }

    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    if matches!(backend.cpu_fallback(), Backend::Accelerate) && buf.len() >= 256 {
        const CHUNK: usize = 2048;
        let mut neg = [0.0_f32; CHUNK];
        let mut ex = [0.0_f32; CHUNK];
        // Process row-by-row when dim <= CHUNK, else sub-chunks
        if dim <= CHUNK {
            let rows_per_chunk = (CHUNK / dim).max(1);
            let stride = rows_per_chunk * dim;
            let mut offset = 0;
            while offset < buf.len() {
                let end = (offset + stride).min(buf.len());
                let slice = &mut buf[offset..end];
                let n = slice.len();
                for (r_idx, row) in slice.chunks_exact_mut(dim).enumerate() {
                    let base = r_idx * dim;
                    for j in 0..dim {
                        let v = row[j] + bias[j];
                        row[j] = v;
                        neg[base + j] = -v;
                    }
                }
                if let Some(ref mut pre) = save_pre {
                    pre[offset..end].copy_from_slice(slice);
                }
                let n_i32 = i32::try_from(n).expect("vvexpf chunk exceeds i32");
                assert!(n <= CHUNK);
                unsafe {
                    vvexpf(ex.as_mut_ptr(), neg.as_ptr(), &n_i32);
                }
                for i in 0..n {
                    slice[i] /= 1.0 + ex[i];
                }
                offset = end;
            }
            return;
        }
    }

    if use_rayon(backend, threads, buf.len()) {
        if let Some(pre) = save_pre {
            buf.par_chunks_exact_mut(dim)
                .zip(pre.par_chunks_exact_mut(dim))
                .for_each(|(row, pre_row)| {
                    for j in 0..dim {
                        let v = row[j] + bias[j];
                        pre_row[j] = v;
                        row[j] = silu(v);
                    }
                });
        } else {
            buf.par_chunks_exact_mut(dim).for_each(|row| {
                for j in 0..dim {
                    row[j] = silu(row[j] + bias[j]);
                }
            });
        }
    } else if let Some(pre) = save_pre {
        for (row, pre_row) in buf.chunks_exact_mut(dim).zip(pre.chunks_exact_mut(dim)) {
            for j in 0..dim {
                let v = row[j] + bias[j];
                pre_row[j] = v;
                row[j] = silu(v);
            }
        }
    } else {
        for row in buf.chunks_exact_mut(dim) {
            for j in 0..dim {
                row[j] = silu(row[j] + bias[j]);
            }
        }
    }
}

/// Fused in-place SiLU (assuming pre-act already has bias/projections added and optionally saved).
pub fn silu_inplace_with_save(
    backend: Backend,
    threads: usize,
    buf: &mut [f32],
    mut save_pre: Option<&mut [f32]>,
) {
    if let Some(ref mut pre) = save_pre {
        assert_eq!(pre.len(), buf.len());
        pre.copy_from_slice(buf);
    }

    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    if matches!(backend.cpu_fallback(), Backend::Accelerate) && buf.len() >= 256 {
        const CHUNK: usize = 2048;
        let mut neg = [0.0_f32; CHUNK];
        let mut ex = [0.0_f32; CHUNK];
        for slice in buf.chunks_mut(CHUNK) {
            let n = slice.len();
            for i in 0..n {
                neg[i] = -slice[i];
            }
            let n_i32 = i32::try_from(n).expect("vvexpf chunk exceeds i32");
            unsafe {
                vvexpf(ex.as_mut_ptr(), neg.as_ptr(), &n_i32);
            }
            for i in 0..n {
                slice[i] /= 1.0 + ex[i];
            }
        }
        return;
    }

    if use_rayon(backend, threads, buf.len()) {
        buf.par_chunks_mut(4096).for_each(|chunk| {
            for v in chunk {
                *v = silu(*v);
            }
        });
    } else {
        for v in buf {
            *v = silu(*v);
        }
    }
}

/// In-place vectorized SiLU backward: `dx[i] *= sig(pre[i]) * (1 + pre[i] * (1 - sig(pre[i])))`.
pub fn silu_bwd_inplace(backend: Backend, threads: usize, dx: &mut [f32], pre: &[f32]) {
    assert_eq!(dx.len(), pre.len());
    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    if matches!(backend.cpu_fallback(), Backend::Accelerate) && dx.len() >= 256 {
        const CHUNK: usize = 2048;
        let mut neg = [0.0_f32; CHUNK];
        let mut ex = [0.0_f32; CHUNK];
        for (g_slice, p_slice) in dx.chunks_mut(CHUNK).zip(pre.chunks(CHUNK)) {
            let n = g_slice.len();
            for i in 0..n {
                neg[i] = -p_slice[i];
            }
            let n_i32 = i32::try_from(n).expect("vvexpf chunk exceeds i32");
            unsafe {
                vvexpf(ex.as_mut_ptr(), neg.as_ptr(), &n_i32);
            }
            for i in 0..n {
                let s = 1.0 / (1.0 + ex[i]);
                g_slice[i] *= s * (1.0 + p_slice[i] * (1.0 - s));
            }
        }
        return;
    }

    if use_rayon(backend, threads, dx.len()) {
        dx.par_chunks_mut(4096)
            .zip(pre.par_chunks(4096))
            .for_each(|(g_chunk, p_chunk)| {
                for (g, &p) in g_chunk.iter_mut().zip(p_chunk) {
                    *g = silu_bwd(p, *g);
                }
            });
    } else {
        for (g, &p) in dx.iter_mut().zip(pre) {
            *g = silu_bwd(p, *g);
        }
    }
}

/// Add bias vector to every row of `out`.
pub fn add_bias_inplace(backend: Backend, threads: usize, out: &mut [f32], bias: &[f32]) {
    let dim = bias.len();
    assert_eq!(out.len() % dim, 0);
    if use_rayon(backend, threads, out.len()) {
        out.par_chunks_exact_mut(dim).for_each(|row| {
            for (y, &b) in row.iter_mut().zip(bias) {
                *y += b;
            }
        });
    } else {
        for row in out.chunks_exact_mut(dim) {
            for (y, &b) in row.iter_mut().zip(bias) {
                *y += b;
            }
        }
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
    sgemm_nt(
        backend,
        threads,
        rows,
        layer.out_dim,
        layer.in_dim,
        x,
        layer.weight.as_slice(),
        out,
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
    sgemm_nn(
        backend,
        threads,
        rows,
        layer.in_dim,
        layer.out_dim,
        dy,
        layer.weight.as_slice(),
        dx,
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
    sgemm_nt(
        backend,
        threads,
        rows,
        l0.out_dim,
        l0.in_dim,
        x,
        l0.weight.as_slice(),
        &mut scratch.a,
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
            sgemm_nt(
                backend,
                threads,
                rows,
                layer.out_dim,
                layer.in_dim,
                &scratch.a,
                layer.weight.as_slice(),
                &mut scratch.b,
            );
            let pre = cache.as_deref_mut().map(|c| {
                resize_uninit_zero(&mut c.pre_acts[idx], rows * layer.out_dim);
                c.pre_acts[idx].as_mut_slice()
            });
            bias_and_silu_inplace(backend, threads, &mut scratch.b, layer.bias.as_slice(), pre);
            cur_is_a = false;
        } else {
            resize_uninit_zero(&mut scratch.a, rows * layer.out_dim);
            sgemm_nt(
                backend,
                threads,
                rows,
                layer.out_dim,
                layer.in_dim,
                &scratch.b,
                layer.weight.as_slice(),
                &mut scratch.a,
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
    let inv_d = 1.0_f32 / (d as f32);
    resize_uninit_zero(y_out, rows * d);
    resize_uninit_zero(inv_rms_out, rows);
    let weight = norm.weight.as_slice();
    let eps = norm.eps;

    if use_rayon(backend, threads, y_out.len()) {
        y_out
            .par_chunks_exact_mut(d)
            .zip(inv_rms_out.par_iter_mut())
            .enumerate()
            .for_each(|(r, (yr, r_out))| {
                let xr = &x[r * d..(r + 1) * d];
                let mut sq = 0.0_f32;
                for &v in xr {
                    sq += v * v;
                }
                let r_inv = 1.0_f32 / (sq * inv_d + eps).sqrt();
                *r_out = r_inv;
                for j in 0..d {
                    yr[j] = weight[j] * xr[j] * r_inv;
                }
            });
    } else {
        for r in 0..rows {
            let xr = &x[r * d..(r + 1) * d];
            let yr = &mut y_out[r * d..(r + 1) * d];
            let mut sq = 0.0_f32;
            for &v in xr {
                sq += v * v;
            }
            let r_inv = 1.0_f32 / (sq * inv_d + eps).sqrt();
            inv_rms_out[r] = r_inv;
            for j in 0..d {
                yr[j] = weight[j] * xr[j] * r_inv;
            }
        }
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
    let inv_d = 1.0_f32 / (d as f32);
    resize_uninit_zero(dx_out, rows * d);
    let weight = norm.weight.as_slice();

    if use_rayon(backend, threads, dx_out.len()) {
        dx_out
            .par_chunks_exact_mut(d)
            .enumerate()
            .for_each(|(r, dxr)| {
                let xr = &x[r * d..(r + 1) * d];
                let dyr = &dy[r * d..(r + 1) * d];
                let r_inv = inv_rms[r];
                let r_inv2 = r_inv * r_inv;
                let mut dot = 0.0_f32;
                for j in 0..d {
                    dot += dyr[j] * weight[j] * xr[j];
                }
                let coeff = r_inv2 * dot * inv_d;
                for j in 0..d {
                    dxr[j] = r_inv * (dyr[j] * weight[j] - coeff * xr[j]);
                }
            });
    } else {
        for r in 0..rows {
            let xr = &x[r * d..(r + 1) * d];
            let dyr = &dy[r * d..(r + 1) * d];
            let dxr = &mut dx_out[r * d..(r + 1) * d];
            let r_inv = inv_rms[r];
            let r_inv2 = r_inv * r_inv;
            let mut dot = 0.0_f32;
            for j in 0..d {
                dot += dyr[j] * weight[j] * xr[j];
            }
            let coeff = r_inv2 * dot * inv_d;
            for j in 0..d {
                dxr[j] = r_inv * (dyr[j] * weight[j] - coeff * xr[j]);
            }
        }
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
