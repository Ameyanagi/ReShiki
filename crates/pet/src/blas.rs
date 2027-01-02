//! Frozen linear layer and its input derivative, both row-major.

pub(super) fn linear(
    x: &[f32],
    w: &[f32],
    dst: &mut [f32],
    m: usize,
    k: usize,
    n: usize,
    forward: bool,
) {
    assert_eq!(x.len(), m * k);
    assert_eq!(w.len(), n * k);
    assert_eq!(dst.len(), m * n);
    if dst.is_empty() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        #[link(name = "Accelerate", kind = "framework")]
        unsafe extern "C" {
            fn cblas_sgemm(
                layout: i32,
                trans_a: i32,
                trans_b: i32,
                m: i32,
                n: i32,
                k: i32,
                alpha: f32,
                a: *const f32,
                lda: i32,
                b: *const f32,
                ldb: i32,
                beta: f32,
                c: *mut f32,
                ldc: i32,
            );
        }
        const ROW_MAJOR: i32 = 101;
        const NO_TRANS: i32 = 111;
        const TRANS: i32 = 112;
        let multiply = |column: usize, output: &mut [f32]| {
            let width = output.len() / m;
            let offset = if forward { column * k } else { column };
            debug_assert!(column + width <= n);
            // SAFETY: Full dense extents are checked above and the graph
            // dimensions fit in i32. A forward panel selects weight rows,
            // while an adjoint panel selects columns with the original stride.
            // Each call owns a disjoint, contiguous output panel.
            unsafe {
                cblas_sgemm(
                    ROW_MAJOR,
                    NO_TRANS,
                    if forward { TRANS } else { NO_TRANS },
                    m as i32,
                    width as i32,
                    k as i32,
                    1.,
                    x.as_ptr(),
                    k as i32,
                    w[offset..].as_ptr(),
                    if forward { k } else { n } as i32,
                    0.,
                    output.as_mut_ptr(),
                    width as i32,
                );
            }
        };
        // For a few atoms, streaming a large node matrix dominates. Four
        // independent column panels let Accelerate use more memory bandwidth.
        // Leave larger GEMMs to the system's own threading heuristic.
        if m <= 32 && k * n >= 1_048_576 && n.is_multiple_of(4) {
            use rayon::prelude::*;
            let width = n / 4;
            let mut panels = vec![0.; m * n];
            panels
                .par_chunks_exact_mut(m * width)
                .enumerate()
                .for_each(|(i, panel)| multiply(i * width, panel));
            for (i, panel) in panels.chunks_exact(m * width).enumerate() {
                for (row, values) in dst.chunks_exact_mut(n).zip(panel.chunks_exact(width)) {
                    row[i * width..(i + 1) * width].copy_from_slice(values);
                }
            }
        } else {
            multiply(0, dst);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        use faer::{Accum, MatMut, MatRef, Par, linalg::matmul::matmul};
        let a = MatRef::from_row_major_slice(x, m, k);
        let b = if forward {
            MatRef::from_row_major_slice(w, n, k).transpose()
        } else {
            MatRef::from_row_major_slice(w, k, n)
        };
        let out = MatMut::from_row_major_slice_mut(dst, m, n);
        let par = if m * k * n < 1_000_000 {
            Par::Seq
        } else {
            Par::rayon(0)
        };
        matmul(out, Accum::Replace, a, b, 1.0f32, par);
    }
}
