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
    return vec4<f32>(ta[i], ta[i + 16u], ta[i + 32u], ta[i + 48u]);
}

fn lds_b4(i: u32) -> vec4<f32> {
    return vec4<f32>(tb[i], tb[i + 16u], tb[i + 32u], tb[i + 48u]);
}

// A 16x16 grid of threads covers four rows and four columns per thread,
// spaced 16 apart. Adjacent lanes read adjacent B values from shared memory
// and write adjacent columns, including in the fused epilogue. Each WGSL
// matrix column acc[i] holds a vector of four outputs from one row of C.
fn tile_step(kk: u32, tx: u32, ty: u32, acc: mat4x4<f32>) -> mat4x4<f32> {
    let av = lds_a4(kk * TS + ty);
    let bv = lds_b4(kk * TS + tx);
    return mat4x4<f32>(
        fma(vec4<f32>(av.x), bv, acc[0]),
        fma(vec4<f32>(av.y), bv, acc[1]),
        fma(vec4<f32>(av.z), bv, acc[2]),
        fma(vec4<f32>(av.w), bv, acc[3]),
    );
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

    var acc: mat4x4<f32>;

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

        // Unroll the 16 K steps so the driver can schedule shared-memory loads early.
        // Keep the original K order and FP32 FMA chain for each output.
        acc = tile_step(0u, tx, ty, acc);
        acc = tile_step(1u, tx, ty, acc);
        acc = tile_step(2u, tx, ty, acc);
        acc = tile_step(3u, tx, ty, acc);
        acc = tile_step(4u, tx, ty, acc);
        acc = tile_step(5u, tx, ty, acc);
        acc = tile_step(6u, tx, ty, acc);
        acc = tile_step(7u, tx, ty, acc);
        acc = tile_step(8u, tx, ty, acc);
        acc = tile_step(9u, tx, ty, acc);
        acc = tile_step(10u, tx, ty, acc);
        acc = tile_step(11u, tx, ty, acc);
        acc = tile_step(12u, tx, ty, acc);
        acc = tile_step(13u, tx, ty, acc);
        acc = tile_step(14u, tx, ty, acc);
        acc = tile_step(15u, tx, ty, acc);
        workgroupBarrier();
    }

    let r0 = row_base + ty;
    let c0 = col_base + tx;
    if (c0 >= n_cols) {
        return;
    }
    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        let m = r0 + 16u * i;
        if (m < m_rows) {
            let v = acc[i];
            epilogue(m, c0, v.x);
            if (c0 + 16u < n_cols) { epilogue(m, c0 + 16u, v.y); }
            if (c0 + 32u < n_cols) { epilogue(m, c0 + 32u, v.z); }
            if (c0 + 48u < n_cols) { epilogue(m, c0 + 48u, v.w); }
        }
    }
}

// ---------------------------------------------------------------------------
// Skinny kernels for small M (generated per row-block size MT): each workgroup
// streams 8 rows of B with 32 lanes splitting K, keeps MT row accumulators in
// registers, then reduces the 32 lane partials through LDS in a fixed order.
// ---------------------------------------------------------------------------

//@SKINNY@
