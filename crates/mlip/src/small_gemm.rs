//! Weight-streaming SGEMM for few-row activations (`m <= SMALL_M_MAX`).
//!
//! Node-level layers (`m` = atoms) and the edge layers of tiny molecules multiply a
//! handful of activation rows by large weight matrices, so they are bound by how fast
//! the weights stream from memory rather than by arithmetic. These kernels split the
//! weight matrix across the MLIP thread pool, keep the activations resident in cache,
//! and read binary16 weights when the checkpoint stores them (exact values, half the
//! bytes), widening with F16C and accumulating in FP32.

use rayon::prelude::*;

pub use crate::weights::WeightRef;

/// Largest activation row count routed to the weight-streaming kernels.
pub const SMALL_M_MAX: usize = 256;

/// Whether `small_*` can run `m` rows on this CPU.
#[inline]
pub fn supported(m: usize) -> bool {
    m <= SMALL_M_MAX && crate::simd::CpuFeatures::get().f16c
}

#[derive(Clone, Copy)]
struct SendPtr(*mut f32);
// SAFETY: tasks write disjoint column ranges of the output (see callers).
unsafe impl Send for SendPtr {}
// SAFETY: as above; the pointer itself is only copied.
unsafe impl Sync for SendPtr {}

impl SendPtr {
    /// Method access makes closures capture the whole `Send` wrapper, not the field.
    #[inline(always)]
    fn get(self) -> *mut f32 {
        self.0
    }
}

fn parallel_chunks(threads: usize, n: usize, k: usize, align: usize, min_chunk: usize) -> usize {
    // Small matrices stay on the calling thread: waking the pool costs more than it saves.
    if threads <= 1 || n.saturating_mul(k) < 65_536 {
        return n.next_multiple_of(align).max(align);
    }
    let target_tasks = threads * 2;
    (n.div_ceil(target_tasks))
        .next_multiple_of(align)
        .max(min_chunk)
}

/// `C (m x n) = A (m x k) @ W^T + beta * C` with `W` row-major `(n, k)`. `beta` is 0 or 1.
#[allow(clippy::too_many_arguments)]
pub fn small_nt(
    threads: usize,
    m: usize,
    n: usize,
    k: usize,
    a: &[f32],
    w: WeightRef<'_>,
    c: &mut [f32],
    accumulate: bool,
) {
    assert!(supported(m));
    assert_eq!(a.len(), m * k);
    assert_eq!(w.f32.len(), n * k);
    assert_eq!(c.len(), m * n);
    if let Some(h) = w.f16 {
        assert_eq!(h.len(), n * k);
    }
    let chunk = parallel_chunks(threads, n, k, 4, 8);
    let out = SendPtr(c.as_mut_ptr());
    let run = |o0: usize| {
        let o1 = (o0 + chunk).min(n);
        // SAFETY: CPU features were checked by `supported`; slices hold the asserted
        // lengths; each task writes only columns `o0..o1` of every output row.
        unsafe {
            match w.f16 {
                Some(h) => x86::nt_f16(
                    m,
                    n,
                    k,
                    o0,
                    o1,
                    a.as_ptr(),
                    h.as_ptr(),
                    out.get(),
                    accumulate,
                ),
                None => x86::nt_f32(
                    m,
                    n,
                    k,
                    o0,
                    o1,
                    a.as_ptr(),
                    w.f32.as_ptr(),
                    out.get(),
                    accumulate,
                ),
            }
        }
    };
    if chunk >= n {
        run(0);
    } else {
        (0..n)
            .step_by(chunk)
            .collect::<Vec<_>>()
            .into_par_iter()
            .for_each(run);
    }
}

/// `C (m x n) = A (m x k) @ W + beta * C` with `W` row-major `(k, n)`. `beta` is 0 or 1.
#[allow(clippy::too_many_arguments)]
pub fn small_nn(
    threads: usize,
    m: usize,
    n: usize,
    k: usize,
    a: &[f32],
    w: WeightRef<'_>,
    c: &mut [f32],
    accumulate: bool,
) {
    assert!(supported(m));
    assert_eq!(a.len(), m * k);
    assert_eq!(w.f32.len(), k * n);
    assert_eq!(c.len(), m * n);
    if let Some(h) = w.f16 {
        assert_eq!(h.len(), k * n);
    }
    let chunk = parallel_chunks(threads, n, k, 16, 16);
    let out = SendPtr(c.as_mut_ptr());
    let run = |j0: usize| {
        let j1 = (j0 + chunk).min(n);
        // SAFETY: as in `small_nt`; each task writes only columns `j0..j1`.
        unsafe {
            match w.f16 {
                Some(h) => x86::nn_f16(
                    m,
                    n,
                    k,
                    j0,
                    j1,
                    a.as_ptr(),
                    h.as_ptr(),
                    out.get(),
                    accumulate,
                ),
                None => x86::nn_f32(
                    m,
                    n,
                    k,
                    j0,
                    j1,
                    a.as_ptr(),
                    w.f32.as_ptr(),
                    out.get(),
                    accumulate,
                ),
            }
        }
    };
    if chunk >= n {
        run(0);
    } else {
        (0..n)
            .step_by(chunk)
            .collect::<Vec<_>>()
            .into_par_iter()
            .for_each(run);
    }
}

#[cfg(not(target_arch = "x86_64"))]
mod x86 {
    // `supported` is always false off x86-64, so these are never reached.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn nt_f16(
        _: usize,
        _: usize,
        _: usize,
        _: usize,
        _: usize,
        _: *const f32,
        _: *const u16,
        _: *mut f32,
        _: bool,
    ) {
        unreachable!()
    }
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn nt_f32(
        _: usize,
        _: usize,
        _: usize,
        _: usize,
        _: usize,
        _: *const f32,
        _: *const f32,
        _: *mut f32,
        _: bool,
    ) {
        unreachable!()
    }
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn nn_f16(
        _: usize,
        _: usize,
        _: usize,
        _: usize,
        _: usize,
        _: *const f32,
        _: *const u16,
        _: *mut f32,
        _: bool,
    ) {
        unreachable!()
    }
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn nn_f32(
        _: usize,
        _: usize,
        _: usize,
        _: usize,
        _: usize,
        _: *const f32,
        _: *const f32,
        _: *mut f32,
        _: bool,
    ) {
        unreachable!()
    }
}

#[cfg(target_arch = "x86_64")]
// Register-tile micro-kernels index rows and lanes explicitly.
#[allow(clippy::needless_range_loop)]
mod x86 {
    use std::arch::x86_64::*;

    /// Weight element widened to 8 FP32 lanes.
    trait Lanes: Copy {
        /// # Safety
        /// `p` must point to 8 readable elements and the CPU must support AVX2/F16C.
        unsafe fn load8(p: *const Self) -> __m256;
        fn as_f32(self) -> f32;
    }

    impl Lanes for f32 {
        #[inline]
        #[target_feature(enable = "avx2,fma,f16c")]
        unsafe fn load8(p: *const Self) -> __m256 {
            // SAFETY: caller contract.
            unsafe { _mm256_loadu_ps(p) }
        }
        #[inline(always)]
        fn as_f32(self) -> f32 {
            self
        }
    }

    impl Lanes for u16 {
        #[inline]
        #[target_feature(enable = "avx2,fma,f16c")]
        unsafe fn load8(p: *const Self) -> __m256 {
            // SAFETY: caller contract (8 halves = 16 bytes).
            unsafe { _mm256_cvtph_ps(_mm_loadu_si128(p.cast::<__m128i>())) }
        }
        #[inline(always)]
        fn as_f32(self) -> f32 {
            crate::simd::f16_to_f32(self)
        }
    }

    #[inline]
    #[target_feature(enable = "avx2,fma,f16c")]
    fn hsum(v: __m256) -> f32 {
        let lo = _mm256_castps256_ps128(v);
        let hi = _mm256_extractf128_ps::<1>(v);
        let s = _mm_add_ps(lo, hi);
        let s = _mm_add_ps(s, _mm_movehl_ps(s, s));
        let s = _mm_add_ss(s, _mm_movehdup_ps(s));
        _mm_cvtss_f32(s)
    }

    /// Dot-product tile: `MR` activation rows (from row `i`) times `NR` weight rows
    /// starting at `w` (row stride `k`), written to output columns `o..o + NR`.
    #[inline]
    #[target_feature(enable = "avx2,fma,f16c")]
    #[allow(clippy::too_many_arguments)]
    unsafe fn nt_tile<W: Lanes, const MR: usize, const NR: usize>(
        n: usize,
        k: usize,
        i: usize,
        o: usize,
        a: *const f32,
        w: *const W,
        c: *mut f32,
        accumulate: bool,
    ) {
        // SAFETY: the caller guarantees `i + MR <= m`, `o + NR <= n`, `NR` readable
        // weight rows of `k` elements at `w`, and row strides `k` (A) and `n` (C).
        unsafe {
            let mut acc = [[_mm256_setzero_ps(); NR]; MR];
            let k8 = k & !7;
            let mut kk = 0;
            while kk < k8 {
                let mut av = [_mm256_setzero_ps(); MR];
                for r in 0..MR {
                    av[r] = _mm256_loadu_ps(a.add((i + r) * k + kk));
                }
                for q in 0..NR {
                    let wv = W::load8(w.add(q * k + kk));
                    for r in 0..MR {
                        acc[r][q] = _mm256_fmadd_ps(av[r], wv, acc[r][q]);
                    }
                }
                kk += 8;
            }
            for r in 0..MR {
                for q in 0..NR {
                    let mut s = hsum(acc[r][q]);
                    for t in k8..k {
                        s += *a.add((i + r) * k + t) * (*w.add(q * k + t)).as_f32();
                    }
                    let dst = c.add((i + r) * n + o + q);
                    *dst = if accumulate { *dst + s } else { s };
                }
            }
        }
    }

    #[inline]
    #[target_feature(enable = "avx2,fma,f16c")]
    #[allow(clippy::too_many_arguments)]
    unsafe fn nt_rows<W: Lanes, const NR: usize>(
        m: usize,
        n: usize,
        k: usize,
        o: usize,
        a: *const f32,
        w: *const W,
        c: *mut f32,
        accumulate: bool,
    ) {
        let mut i = 0;
        // SAFETY: tiles stay within `m` rows; see `nt_tile`.
        unsafe {
            while i + 3 <= m {
                nt_tile::<W, 3, NR>(n, k, i, o, a, w, c, accumulate);
                i += 3;
            }
            match m - i {
                2 => nt_tile::<W, 2, NR>(n, k, i, o, a, w, c, accumulate),
                1 => nt_tile::<W, 1, NR>(n, k, i, o, a, w, c, accumulate),
                _ => {}
            }
        }
    }

    /// Output columns `o0..o1` from weight rows `w` (row `o0` first, stride `k`).
    #[inline]
    #[target_feature(enable = "avx2,fma,f16c")]
    #[allow(clippy::too_many_arguments)]
    unsafe fn nt_block<W: Lanes>(
        m: usize,
        n: usize,
        k: usize,
        o0: usize,
        o1: usize,
        a: *const f32,
        w: *const W,
        c: *mut f32,
        accumulate: bool,
    ) {
        let mut o = o0;
        // SAFETY: weight row groups stay within `o0..o1 <= n`.
        unsafe {
            while o + 4 <= o1 {
                nt_rows::<W, 4>(m, n, k, o, a, w.add((o - o0) * k), c, accumulate);
                o += 4;
            }
            while o < o1 {
                nt_rows::<W, 1>(m, n, k, o, a, w.add((o - o0) * k), c, accumulate);
                o += 1;
            }
        }
    }

    /// Widen `len` binary16 values into `dst`.
    #[inline]
    #[target_feature(enable = "avx2,fma,f16c")]
    unsafe fn widen_into(src: *const u16, dst: *mut f32, len: usize) {
        let mut t = 0;
        // SAFETY: `src` and `dst` hold `len` elements.
        unsafe {
            while t + 8 <= len {
                _mm256_storeu_ps(dst.add(t), u16::load8(src.add(t)));
                t += 8;
            }
            while t < len {
                *dst.add(t) = (*src.add(t)).as_f32();
                t += 1;
            }
        }
    }

    thread_local! {
        static SCRATCH: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Run `f` with this thread's reusable widening buffer of at least `len` values.
    fn with_scratch(len: usize, f: impl FnOnce(&mut [f32])) {
        SCRATCH.with(|cell| match cell.try_borrow_mut() {
            Ok(mut buf) => {
                if buf.len() < len {
                    buf.resize(len, 0.0);
                }
                f(&mut buf[..len]);
            }
            // Re-entered on the same thread (nested pool work): use a private buffer.
            Err(_) => f(&mut vec![0.0; len]),
        });
    }

    /// Weight rows widened per group when several activation tiles reuse them.
    const NT_GROUP: usize = 16;

    /// # Safety
    /// AVX2, FMA and F16C must be available; `a` holds `m x k`, `w` holds `n x k`, `c`
    /// holds `m x n`, and no other thread touches columns `lo..hi` of `c`.
    #[target_feature(enable = "avx2,fma,f16c")]
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn nt_f32(
        m: usize,
        n: usize,
        k: usize,
        lo: usize,
        hi: usize,
        a: *const f32,
        w: *const f32,
        c: *mut f32,
        accumulate: bool,
    ) {
        // SAFETY: forwarded caller contract.
        unsafe { nt_block::<f32>(m, n, k, lo, hi, a, w.add(lo * k), c, accumulate) }
    }

    /// # Safety
    /// As [`nt_f32`] with binary16 weights.
    #[target_feature(enable = "avx2,fma,f16c")]
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn nt_f16(
        m: usize,
        n: usize,
        k: usize,
        lo: usize,
        hi: usize,
        a: *const f32,
        w: *const u16,
        c: *mut f32,
        accumulate: bool,
    ) {
        // SAFETY: forwarded caller contract; the scratch holds `NT_GROUP * k` values.
        unsafe {
            if m <= 3 {
                // One activation tile: every weight element is used once, so widen in
                // registers and stream half the bytes.
                return nt_block::<u16>(m, n, k, lo, hi, a, w.add(lo * k), c, accumulate);
            }
            with_scratch(NT_GROUP * k, |scratch| {
                let mut o = lo;
                while o < hi {
                    let rows = NT_GROUP.min(hi - o);
                    widen_into(w.add(o * k), scratch.as_mut_ptr(), rows * k);
                    nt_block::<f32>(m, n, k, o, o + rows, a, scratch.as_ptr(), c, accumulate);
                    o += rows;
                }
            });
        }
    }

    /// Outer-product tile: `MR` rows x 16 output columns, streaming `k` weight rows
    /// of stride `ldw` starting at `w` (column `j` of the output).
    #[inline]
    #[target_feature(enable = "avx2,fma,f16c")]
    #[allow(clippy::too_many_arguments)]
    unsafe fn nn_tile16<W: Lanes, const MR: usize>(
        n: usize,
        k: usize,
        ldw: usize,
        i: usize,
        j: usize,
        a: *const f32,
        w: *const W,
        c: *mut f32,
        accumulate: bool,
    ) {
        // SAFETY: `i + MR <= m`, `j + 16 <= n`, `k` weight rows of 16 readable values
        // at stride `ldw`, A stride `k`, C stride `n`.
        unsafe {
            let mut acc = [[_mm256_setzero_ps(); 2]; MR];
            if accumulate {
                for r in 0..MR {
                    acc[r][0] = _mm256_loadu_ps(c.add((i + r) * n + j));
                    acc[r][1] = _mm256_loadu_ps(c.add((i + r) * n + j + 8));
                }
            }
            for o in 0..k {
                let w0 = W::load8(w.add(o * ldw));
                let w1 = W::load8(w.add(o * ldw + 8));
                for r in 0..MR {
                    let b = _mm256_broadcast_ss(&*a.add((i + r) * k + o));
                    acc[r][0] = _mm256_fmadd_ps(b, w0, acc[r][0]);
                    acc[r][1] = _mm256_fmadd_ps(b, w1, acc[r][1]);
                }
            }
            for r in 0..MR {
                _mm256_storeu_ps(c.add((i + r) * n + j), acc[r][0]);
                _mm256_storeu_ps(c.add((i + r) * n + j + 8), acc[r][1]);
            }
        }
    }

    #[inline]
    #[target_feature(enable = "avx2,fma,f16c")]
    #[allow(clippy::too_many_arguments)]
    unsafe fn nn_panel<W: Lanes>(
        m: usize,
        n: usize,
        k: usize,
        ldw: usize,
        j: usize,
        a: *const f32,
        w: *const W,
        c: *mut f32,
        accumulate: bool,
    ) {
        let mut i = 0;
        // SAFETY: tiles stay within `m` rows; see `nn_tile16`.
        unsafe {
            while i + 6 <= m {
                nn_tile16::<W, 6>(n, k, ldw, i, j, a, w, c, accumulate);
                i += 6;
            }
            match m - i {
                5 => nn_tile16::<W, 5>(n, k, ldw, i, j, a, w, c, accumulate),
                4 => nn_tile16::<W, 4>(n, k, ldw, i, j, a, w, c, accumulate),
                3 => nn_tile16::<W, 3>(n, k, ldw, i, j, a, w, c, accumulate),
                2 => nn_tile16::<W, 2>(n, k, ldw, i, j, a, w, c, accumulate),
                1 => nn_tile16::<W, 1>(n, k, ldw, i, j, a, w, c, accumulate),
                _ => {}
            }
        }
    }

    /// Ragged trailing columns (e.g. the energy head's `latent_dim + 1` inputs).
    #[inline]
    #[target_feature(enable = "avx2,fma,f16c")]
    #[allow(clippy::too_many_arguments)]
    unsafe fn nn_ragged<W: Lanes>(
        m: usize,
        n: usize,
        k: usize,
        j0: usize,
        j1: usize,
        a: *const f32,
        w: *const W,
        c: *mut f32,
        accumulate: bool,
    ) {
        // SAFETY: indices stay within `m x k` (A), `k x n` (W) and `m x n` (C).
        unsafe {
            for jj in j0..j1 {
                for r in 0..m {
                    let mut s = 0.0_f32;
                    for o in 0..k {
                        s += *a.add(r * k + o) * (*w.add(o * n + jj)).as_f32();
                    }
                    let dst = c.add(r * n + jj);
                    *dst = if accumulate { *dst + s } else { s };
                }
            }
        }
    }

    /// # Safety
    /// AVX2, FMA and F16C must be available; `a` holds `m x k`, `w` holds `k x n`, `c`
    /// holds `m x n`, and no other thread touches columns `lo..hi` of `c`.
    #[target_feature(enable = "avx2,fma,f16c")]
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn nn_f32(
        m: usize,
        n: usize,
        k: usize,
        lo: usize,
        hi: usize,
        a: *const f32,
        w: *const f32,
        c: *mut f32,
        accumulate: bool,
    ) {
        let mut j = lo;
        // SAFETY: forwarded caller contract.
        unsafe {
            while j + 16 <= hi {
                nn_panel::<f32>(m, n, k, n, j, a, w.add(j), c, accumulate);
                j += 16;
            }
            nn_ragged::<f32>(m, n, k, j, hi, a, w, c, accumulate);
        }
    }

    /// # Safety
    /// As [`nn_f32`] with binary16 weights.
    #[target_feature(enable = "avx2,fma,f16c")]
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn nn_f16(
        m: usize,
        n: usize,
        k: usize,
        lo: usize,
        hi: usize,
        a: *const f32,
        w: *const u16,
        c: *mut f32,
        accumulate: bool,
    ) {
        let mut j = lo;
        // SAFETY: forwarded caller contract; the scratch holds a `k x 16` panel.
        unsafe {
            if m <= 6 {
                while j + 16 <= hi {
                    nn_panel::<u16>(m, n, k, n, j, a, w.add(j), c, accumulate);
                    j += 16;
                }
            } else {
                with_scratch(k * 16, |panel| {
                    while j + 16 <= hi {
                        for o in 0..k {
                            widen_into(w.add(o * n + j), panel.as_mut_ptr().add(o * 16), 16);
                        }
                        nn_panel::<f32>(m, n, k, 16, j, a, panel.as_ptr(), c, accumulate);
                        j += 16;
                    }
                });
            }
            nn_ragged::<u16>(m, n, k, j, hi, a, w, c, accumulate);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn halves(v: &[f32]) -> Vec<u16> {
        v.iter()
            .map(|&x| crate::simd::f32_to_f16_exact(x).expect("exact half"))
            .collect()
    }

    fn data(len: usize, seed: usize) -> Vec<f32> {
        // Multiples of 1/64 in [-2, 2] are exact in binary16.
        (0..len)
            .map(|i| (((i * 37 + seed * 101) % 257) as f32 - 128.0) / 64.0)
            .collect()
    }

    #[test]
    fn small_kernels_match_f64_reference_for_ragged_shapes() {
        if !supported(1) {
            eprintln!("skipping: CPU lacks AVX2/FMA/F16C");
            return;
        }
        for &(m, n, k) in &[
            (1, 4, 8),
            (3, 7, 13),
            (5, 33, 257),
            (6, 48, 64),
            (13, 1024, 256),
            (21, 257, 300),
            (64, 96, 1024),
        ] {
            let a = data(m * k, 1);
            for threads in [1, 4] {
                // NT: W is (n, k).
                let w = data(n * k, 2);
                let h = halves(&w);
                for (half, accumulate) in [(false, false), (true, false), (true, true)] {
                    let mut c = data(m * n, 3);
                    let c0 = c.clone();
                    let wr = WeightRef {
                        f32: &w,
                        f16: half.then_some(h.as_slice()),
                    };
                    small_nt(threads, m, n, k, &a, wr, &mut c, accumulate);
                    for i in 0..m {
                        for o in 0..n {
                            let mut s: f64 = (0..k)
                                .map(|t| f64::from(a[i * k + t]) * f64::from(w[o * k + t]))
                                .sum();
                            if accumulate {
                                s += f64::from(c0[i * n + o]);
                            }
                            let got = f64::from(c[i * n + o]);
                            assert!((got - s).abs() < 1e-3, "nt m={m} n={n} k={k}: {got} vs {s}");
                        }
                    }
                }
                // NN: W is (k, n).
                let w = data(k * n, 4);
                let h = halves(&w);
                for (half, accumulate) in [(false, false), (true, false), (true, true)] {
                    let mut c = data(m * n, 5);
                    let c0 = c.clone();
                    let wr = WeightRef {
                        f32: &w,
                        f16: half.then_some(h.as_slice()),
                    };
                    small_nn(threads, m, n, k, &a, wr, &mut c, accumulate);
                    for i in 0..m {
                        for j in 0..n {
                            let mut s: f64 = (0..k)
                                .map(|t| f64::from(a[i * k + t]) * f64::from(w[t * n + j]))
                                .sum();
                            if accumulate {
                                s += f64::from(c0[i * n + j]);
                            }
                            let got = f64::from(c[i * n + j]);
                            assert!((got - s).abs() < 1e-3, "nn m={m} n={n} k={k}: {got} vs {s}");
                        }
                    }
                }
            }
        }
    }
}
