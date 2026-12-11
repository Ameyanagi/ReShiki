// High-throughput FP32-accumulating GEMM kernels for the `wgpu` OrbMol backend.
//
//   C(M,N) = A(M,K) @ B(N,K)^T  (+ beta*C) (+ fused epilogue)
//
// Every weight GEMM is expressed as NT: the backward pass binds the pre-transposed
// copy of the weight, so `B` rows are always K-contiguous and load as `vec4`.
// `B` is either FP32 (`array<vec4<f32>>`) or exact binary16 pairs packed in
// `array<vec2<u32>>` (expanded with `unpack2x16float`, which every WebGPU
// adapter supports without `SHADER_F16`); accumulation is always FP32.
//
// Requires K % 8 == 0 and N % 8 == 0 (checked when the runner is created; other
// models stay on CPU). The host substitutes the `B` declaration and appends the generated
// skinny kernels at the two marker comments below.

struct Params {
    p0: u32,
    p1: u32,
    p2: u32,
    p3: u32,
    f0: f32,
    f1: f32,
    f2: f32,
    f32_pad: f32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> ga: array<vec4<f32>>;
//@B_DECL@
@group(0) @binding(3) var<storage, read_write> gc: array<f32>;
@group(0) @binding(4) var<storage, read> gbias: array<f32>;
@group(0) @binding(5) var<storage, read_write> gpre: array<f32>;
@group(0) @binding(6) var<storage, read> gpsr: array<f32>;
@group(0) @binding(7) var<storage, read> gsr: array<u32>;

const EPI_BIAS: u32 = 1u;
const EPI_SILU: u32 = 2u;
const EPI_SAVE_PRE: u32 = 4u;
const EPI_SILU_BWD: u32 = 8u;
const EPI_GATHER: u32 = 16u;
const EPI_ATTN: u32 = 32u;

fn gemm_silu(x: f32) -> f32 {
    return x / (1.0 + exp(-x));
}

// Fused epilogue for output element (m, n):
//   v = acc (+ beta*C) (+ bias[n]) (+ p_send[s(m)] + p_recv[r(m)])
//   SILU: pre = v (optionally saved), v = silu(v)
//   SILU_BWD: v *= silu'(pre[m, n])
//   ATTN: v += d_attn[m, 0] * w_attn[0, n] + d_attn[m, 1] * w_attn[1, n]
//         (gpre holds [d_cutoffs (M) | d_attn (2M)], gbias holds w_attn (2, N))
fn epilogue(m: u32, n: u32, acc: f32) {
    let ncols = params.p1;
    let flags = params.p3;
    let idx = m * ncols + n;
    var v = acc;
    if (params.f0 != 0.0) {
        v = fma(params.f0, gc[idx], v);
    }
    if ((flags & EPI_BIAS) != 0u) {
        v = v + gbias[n];
    }
    if ((flags & EPI_GATHER) != 0u) {
        // gpsr rows are [p_send (N) | p_recv (N)]; gsr = [senders (M) | receivers (M)].
        let s = gsr[m];
        let r = gsr[params.p0 + m];
        v = v + gpsr[s * 2u * ncols + n] + gpsr[r * 2u * ncols + ncols + n];
    }
    if ((flags & EPI_SILU) != 0u) {
        if ((flags & EPI_SAVE_PRE) != 0u) {
            gpre[idx] = v;
        }
        v = gemm_silu(v);
    }
    if ((flags & EPI_ATTN) != 0u) {
        let dr = gpre[params.p0 + 2u * m];
        let ds = gpre[params.p0 + 2u * m + 1u];
        v = v + dr * gbias[n] + ds * gbias[ncols + n];
    }
    if ((flags & EPI_SILU_BWD) != 0u) {
        let x = gpre[idx];
        let s = 1.0 / (1.0 + exp(-x));
        v = v * (s * (1.0 + x * (1.0 - s)));
    }
    gc[idx] = v;
}

// ---------------------------------------------------------------------------
// Tiled kernel for large M: 64x64 output tile, 256 threads, 4x4 per thread,
// BK = 16, register-prefetched double buffering, vec4 global loads.
// ---------------------------------------------------------------------------

const TS: u32 = 68u; // 64 + 4 padding keeps vec4 alignment and spreads LDS banks

var<workgroup> ta: array<f32, 1088>; // [16][68]  (k-major, m contiguous)
var<workgroup> tb: array<f32, 1088>; // [16][68]  (k-major, n contiguous)

fn lds_a4(i: u32) -> vec4<f32> {
    return vec4<f32>(ta[i], ta[i + 1u], ta[i + 2u], ta[i + 3u]);
}

fn lds_b4(i: u32) -> vec4<f32> {
    return vec4<f32>(tb[i], tb[i + 1u], tb[i + 2u], tb[i + 3u]);
}

@compute @workgroup_size(256, 1, 1)
fn k_gemm_nt_tiled(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {
    let m_rows = params.p0;
    let n_cols = params.p1;
    let k_len = params.p2;

    let row_base = wg.y * 64u;
    let col_base = wg.x * 64u;
    let lr = tid >> 2u;          // 0..63 loader row
    let lk = (tid & 3u) * 4u;    // 0,4,8,12 loader k offset
    let tx = tid & 15u;          // 4 output cols
    let ty = tid >> 4u;          // 4 output rows

    let a_row = row_base + lr;
    let b_row = col_base + lr;
    let a_ok = a_row < m_rows;
    let b_ok = b_row < n_cols;
    let a_base = a_row * k_len;
    let b_base = b_row * k_len;

    var acc0 = vec4<f32>(0.0);
    var acc1 = vec4<f32>(0.0);
    var acc2 = vec4<f32>(0.0);
    var acc3 = vec4<f32>(0.0);

    var pa = vec4<f32>(0.0);
    var pb = vec4<f32>(0.0);
    if (a_ok && lk < k_len) {
        pa = ga[(a_base + lk) >> 2u];
    }
    if (b_ok && lk < k_len) {
        pb = load_b4((b_base + lk) >> 2u);
    }

    let num_tiles = (k_len + 15u) / 16u;
    for (var t: u32 = 0u; t < num_tiles; t = t + 1u) {
        ta[(lk + 0u) * TS + lr] = pa.x;
        ta[(lk + 1u) * TS + lr] = pa.y;
        ta[(lk + 2u) * TS + lr] = pa.z;
        ta[(lk + 3u) * TS + lr] = pa.w;
        tb[(lk + 0u) * TS + lr] = pb.x;
        tb[(lk + 1u) * TS + lr] = pb.y;
        tb[(lk + 2u) * TS + lr] = pb.z;
        tb[(lk + 3u) * TS + lr] = pb.w;
        workgroupBarrier();

        let kn = (t + 1u) * 16u + lk;
        pa = vec4<f32>(0.0);
        pb = vec4<f32>(0.0);
        if (a_ok && kn < k_len) {
            pa = ga[(a_base + kn) >> 2u];
        }
        if (b_ok && kn < k_len) {
            pb = load_b4((b_base + kn) >> 2u);
        }

        for (var kk: u32 = 0u; kk < 16u; kk = kk + 1u) {
            let av = lds_a4(kk * TS + ty * 4u);
            let bv = lds_b4(kk * TS + tx * 4u);
            acc0 = fma(vec4<f32>(av.x), bv, acc0);
            acc1 = fma(vec4<f32>(av.y), bv, acc1);
            acc2 = fma(vec4<f32>(av.z), bv, acc2);
            acc3 = fma(vec4<f32>(av.w), bv, acc3);
        }
        workgroupBarrier();
    }

    let r0 = row_base + ty * 4u;
    let c0 = col_base + tx * 4u;
    if (c0 >= n_cols) {
        return;
    }
    let rows = array<vec4<f32>, 4>(acc0, acc1, acc2, acc3);
    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        let m = r0 + i;
        if (m < m_rows) {
            let v = rows[i];
            epilogue(m, c0 + 0u, v.x);
            epilogue(m, c0 + 1u, v.y);
            epilogue(m, c0 + 2u, v.z);
            epilogue(m, c0 + 3u, v.w);
        }
    }
}

// ---------------------------------------------------------------------------
// Tall tile variant: 128x64 output tile, 256 threads, 8x4 per thread.
// ---------------------------------------------------------------------------

const TSA: u32 = 132u;

var<workgroup> ta2: array<f32, 2112>; // [16][132]
var<workgroup> tb2: array<f32, 1088>; // [16][68]

@compute @workgroup_size(256, 1, 1)
fn k_gemm_nt_tiled128(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {
    let m_rows = params.p0;
    let n_cols = params.p1;
    let k_len = params.p2;

    let row_base = wg.y * 128u;
    let col_base = wg.x * 64u;
    let lr = tid >> 2u;
    let lk = (tid & 3u) * 4u;
    let tx = tid & 15u;
    let ty = tid >> 4u;

    let a_row0 = row_base + lr;
    let a_row1 = row_base + 64u + lr;
    let b_row = col_base + lr;
    let a_ok0 = a_row0 < m_rows;
    let a_ok1 = a_row1 < m_rows;
    let b_ok = b_row < n_cols;
    let a_base0 = a_row0 * k_len;
    let a_base1 = a_row1 * k_len;
    let b_base = b_row * k_len;

    var acc0 = vec4<f32>(0.0);
    var acc1 = vec4<f32>(0.0);
    var acc2 = vec4<f32>(0.0);
    var acc3 = vec4<f32>(0.0);
    var acc4 = vec4<f32>(0.0);
    var acc5 = vec4<f32>(0.0);
    var acc6 = vec4<f32>(0.0);
    var acc7 = vec4<f32>(0.0);

    var pa0 = vec4<f32>(0.0);
    var pa1 = vec4<f32>(0.0);
    var pb = vec4<f32>(0.0);
    if (a_ok0 && lk < k_len) { pa0 = ga[(a_base0 + lk) >> 2u]; }
    if (a_ok1 && lk < k_len) { pa1 = ga[(a_base1 + lk) >> 2u]; }
    if (b_ok && lk < k_len) { pb = load_b4((b_base + lk) >> 2u); }

    let num_tiles = (k_len + 15u) / 16u;
    for (var t: u32 = 0u; t < num_tiles; t = t + 1u) {
        ta2[(lk + 0u) * TSA + lr] = pa0.x;
        ta2[(lk + 1u) * TSA + lr] = pa0.y;
        ta2[(lk + 2u) * TSA + lr] = pa0.z;
        ta2[(lk + 3u) * TSA + lr] = pa0.w;
        ta2[(lk + 0u) * TSA + 64u + lr] = pa1.x;
        ta2[(lk + 1u) * TSA + 64u + lr] = pa1.y;
        ta2[(lk + 2u) * TSA + 64u + lr] = pa1.z;
        ta2[(lk + 3u) * TSA + 64u + lr] = pa1.w;
        tb2[(lk + 0u) * TS + lr] = pb.x;
        tb2[(lk + 1u) * TS + lr] = pb.y;
        tb2[(lk + 2u) * TS + lr] = pb.z;
        tb2[(lk + 3u) * TS + lr] = pb.w;
        workgroupBarrier();

        let kn = (t + 1u) * 16u + lk;
        pa0 = vec4<f32>(0.0);
        pa1 = vec4<f32>(0.0);
        pb = vec4<f32>(0.0);
        if (kn < k_len) {
            if (a_ok0) { pa0 = ga[(a_base0 + kn) >> 2u]; }
            if (a_ok1) { pa1 = ga[(a_base1 + kn) >> 2u]; }
            if (b_ok) { pb = load_b4((b_base + kn) >> 2u); }
        }

        for (var kk: u32 = 0u; kk < 16u; kk = kk + 1u) {
            let ai = kk * TSA + ty * 8u;
            let av0 = vec4<f32>(ta2[ai], ta2[ai + 1u], ta2[ai + 2u], ta2[ai + 3u]);
            let av1 = vec4<f32>(ta2[ai + 4u], ta2[ai + 5u], ta2[ai + 6u], ta2[ai + 7u]);
            let bi = kk * TS + tx * 4u;
            let bv = vec4<f32>(tb2[bi], tb2[bi + 1u], tb2[bi + 2u], tb2[bi + 3u]);
            acc0 = fma(vec4<f32>(av0.x), bv, acc0);
            acc1 = fma(vec4<f32>(av0.y), bv, acc1);
            acc2 = fma(vec4<f32>(av0.z), bv, acc2);
            acc3 = fma(vec4<f32>(av0.w), bv, acc3);
            acc4 = fma(vec4<f32>(av1.x), bv, acc4);
            acc5 = fma(vec4<f32>(av1.y), bv, acc5);
            acc6 = fma(vec4<f32>(av1.z), bv, acc6);
            acc7 = fma(vec4<f32>(av1.w), bv, acc7);
        }
        workgroupBarrier();
    }

    let r0 = row_base + ty * 8u;
    let c0 = col_base + tx * 4u;
    if (c0 >= n_cols) {
        return;
    }
    let rows = array<vec4<f32>, 8>(acc0, acc1, acc2, acc3, acc4, acc5, acc6, acc7);
    for (var i: u32 = 0u; i < 8u; i = i + 1u) {
        let m = r0 + i;
        if (m < m_rows) {
            let v = rows[i];
            epilogue(m, c0 + 0u, v.x);
            epilogue(m, c0 + 1u, v.y);
            epilogue(m, c0 + 2u, v.z);
            epilogue(m, c0 + 3u, v.w);
        }
    }
}

// ---------------------------------------------------------------------------
// Skinny kernels for small M (generated per row-block size MT): each workgroup
// streams 8 rows of B with 32 lanes splitting K, keeps MT row accumulators in
// registers, then reduces the 32 lane partials through LDS in a fixed order.
// ---------------------------------------------------------------------------

//@SKINNY@
