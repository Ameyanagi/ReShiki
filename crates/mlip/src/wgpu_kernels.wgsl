// Cross-platform FP32 WGSL compute kernels for ReShiki OrbMol / Orb-v3 MLIPs.
// Runs on Windows (DX12 / Vulkan), Linux (Vulkan), and macOS (Metal) across
// discrete (NVIDIA, AMD, Intel) and onboard/integrated GPUs.
// Every entry point uses <= 7 storage buffers and 2D workgroup grids to stay
// strictly within WebGPU/Vulkan baseline limits on all adapters.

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

fn orb_sigmoid(x: f32) -> f32 {
    return 1.0 / (1.0 + exp(-x));
}

fn orb_silu(x: f32) -> f32 {
    return x / (1.0 + exp(-x));
}

// ============================================================================
// 1. High-throughput 64x64 tiled FP32 SGEMM (16x16 workgroup, 4x4 reg tile)
//    NT: C(M,N) = A(M,K) @ B(N,K)^T + beta * C(M,N)
//    NN: C(M,N) = A(M,K) @ B(K,N)   + beta * C(M,N)
// ============================================================================

@group(0) @binding(1) var<storage, read> gemm_a: array<f32>;
@group(0) @binding(2) var<storage, read> gemm_b: array<f32>;
@group(0) @binding(3) var<storage, read_write> gemm_c: array<f32>;

// Shared tiles with +1 padding to eliminate 32-bank shared-memory conflicts:
// As is 64x17 (row-major [m][k]), Bs is 16x65 (row-major [k][n])
var<workgroup> tile_a: array<f32, 1088>;
var<workgroup> tile_b: array<f32, 1040>;

@compute @workgroup_size(16, 8, 1)
fn k_sgemm_nt(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let m = params.p0;
    let n = params.p1;
    let k = params.p2;
    let beta = params.f0;

    let row_base = wg_id.y * 64u;
    let col_base = wg_id.x * 64u;
    let lx = lid.x; // 0..15 -> 4 cols
    let ly = lid.y; // 0..7  -> 8 rows
    let tid = ly * 16u + lx; // 0..127

    var acc0 = vec4<f32>(0.0);
    var acc1 = vec4<f32>(0.0);
    var acc2 = vec4<f32>(0.0);
    var acc3 = vec4<f32>(0.0);
    var acc4 = vec4<f32>(0.0);
    var acc5 = vec4<f32>(0.0);
    var acc6 = vec4<f32>(0.0);
    var acc7 = vec4<f32>(0.0);

    let a_row0 = tid / 16u; // 0..7
    let a_col = tid & 15u;  // 0..15
    let r0 = ly * 8u;
    let c0 = lx * 4u;

    let num_tiles = (k + 15u) / 16u;
    for (var t: u32 = 0u; t < num_tiles; t = t + 1u) {
        let k0 = t * 16u;
        let gk = k0 + a_col;

        // 128 threads load 64x16 tile of A (8 elements per thread)
        for (var i: u32 = 0u; i < 8u; i = i + 1u) {
            let r = a_row0 + i * 8u;
            let gr = row_base + r;
            var val = 0.0;
            if (gr < m && gk < k) {
                val = gemm_a[gr * k + gk];
            }
            tile_a[r * 17u + a_col] = val;
        }

        // 128 threads load 64x16 tile of B (N x K) transposed into tile_b[16][65]
        for (var i: u32 = 0u; i < 8u; i = i + 1u) {
            let bn = a_row0 + i * 8u;
            let gn = col_base + bn;
            var val = 0.0;
            if (gn < n && gk < k) {
                val = gemm_b[gn * k + gk];
            }
            tile_b[a_col * 65u + bn] = val;
        }

        workgroupBarrier();

        for (var kk: u32 = 0u; kk < 16u; kk = kk + 1u) {
            let b_base = kk * 65u + c0;
            let bv = vec4<f32>(
                tile_b[b_base + 0u],
                tile_b[b_base + 1u],
                tile_b[b_base + 2u],
                tile_b[b_base + 3u],
            );
            acc0 = fma(vec4<f32>(tile_a[(r0 + 0u) * 17u + kk]), bv, acc0);
            acc1 = fma(vec4<f32>(tile_a[(r0 + 1u) * 17u + kk]), bv, acc1);
            acc2 = fma(vec4<f32>(tile_a[(r0 + 2u) * 17u + kk]), bv, acc2);
            acc3 = fma(vec4<f32>(tile_a[(r0 + 3u) * 17u + kk]), bv, acc3);
            acc4 = fma(vec4<f32>(tile_a[(r0 + 4u) * 17u + kk]), bv, acc4);
            acc5 = fma(vec4<f32>(tile_a[(r0 + 5u) * 17u + kk]), bv, acc5);
            acc6 = fma(vec4<f32>(tile_a[(r0 + 6u) * 17u + kk]), bv, acc6);
            acc7 = fma(vec4<f32>(tile_a[(r0 + 7u) * 17u + kk]), bv, acc7);
        }

        workgroupBarrier();
    }

    let r_out = row_base + r0;
    let c_out = col_base + c0;
    var rows_acc = array<vec4<f32>, 8>(acc0, acc1, acc2, acc3, acc4, acc5, acc6, acc7);
    if (beta == 0.0) {
        for (var dr: u32 = 0u; dr < 8u; dr = dr + 1u) {
            let gr = r_out + dr;
            if (gr < m) {
                let v = rows_acc[dr];
                let row_off = gr * n + c_out;
                if (c_out + 3u < n) {
                    gemm_c[row_off + 0u] = v.x;
                    gemm_c[row_off + 1u] = v.y;
                    gemm_c[row_off + 2u] = v.z;
                    gemm_c[row_off + 3u] = v.w;
                } else {
                    if (c_out + 0u < n) { gemm_c[row_off + 0u] = v.x; }
                    if (c_out + 1u < n) { gemm_c[row_off + 1u] = v.y; }
                    if (c_out + 2u < n) { gemm_c[row_off + 2u] = v.z; }
                }
            }
        }
    } else {
        for (var dr: u32 = 0u; dr < 8u; dr = dr + 1u) {
            let gr = r_out + dr;
            if (gr < m) {
                let v = rows_acc[dr];
                let row_off = gr * n + c_out;
                if (c_out + 3u < n) {
                    gemm_c[row_off + 0u] = fma(beta, gemm_c[row_off + 0u], v.x);
                    gemm_c[row_off + 1u] = fma(beta, gemm_c[row_off + 1u], v.y);
                    gemm_c[row_off + 2u] = fma(beta, gemm_c[row_off + 2u], v.z);
                    gemm_c[row_off + 3u] = fma(beta, gemm_c[row_off + 3u], v.w);
                } else {
                    if (c_out + 0u < n) { gemm_c[row_off + 0u] = fma(beta, gemm_c[row_off + 0u], v.x); }
                    if (c_out + 1u < n) { gemm_c[row_off + 1u] = fma(beta, gemm_c[row_off + 1u], v.y); }
                    if (c_out + 2u < n) { gemm_c[row_off + 2u] = fma(beta, gemm_c[row_off + 2u], v.z); }
                }
            }
        }
    }
}

@compute @workgroup_size(16, 8, 1)
fn k_sgemm_nn(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let m = params.p0;
    let n = params.p1;
    let k = params.p2;
    let beta = params.f0;

    let row_base = wg_id.y * 64u;
    let col_base = wg_id.x * 64u;
    let lx = lid.x;
    let ly = lid.y;
    let tid = ly * 16u + lx; // 0..127

    var acc0 = vec4<f32>(0.0);
    var acc1 = vec4<f32>(0.0);
    var acc2 = vec4<f32>(0.0);
    var acc3 = vec4<f32>(0.0);
    var acc4 = vec4<f32>(0.0);
    var acc5 = vec4<f32>(0.0);
    var acc6 = vec4<f32>(0.0);
    var acc7 = vec4<f32>(0.0);

    let a_row0 = tid / 16u; // 0..7
    let a_col = tid & 15u;  // 0..15
    let b_k0 = tid / 64u;   // 0..1
    let b_n = tid & 63u;    // 0..63
    let r0 = ly * 8u;
    let c0 = lx * 4u;

    let num_tiles = (k + 15u) / 16u;
    for (var t: u32 = 0u; t < num_tiles; t = t + 1u) {
        let k0 = t * 16u;

        // Load 64x16 tile of A
        let gk_a = k0 + a_col;
        for (var i: u32 = 0u; i < 8u; i = i + 1u) {
            let r = a_row0 + i * 8u;
            let gr = row_base + r;
            var val = 0.0;
            if (gr < m && gk_a < k) {
                val = gemm_a[gr * k + gk_a];
            }
            tile_a[r * 17u + a_col] = val;
        }

        // Load 16x64 tile of B (K x N) into tile_b[16][65]
        let gn = col_base + b_n;
        for (var i: u32 = 0u; i < 8u; i = i + 1u) {
            let bk = b_k0 + i * 2u;
            let gk = k0 + bk;
            var val = 0.0;
            if (gk < k && gn < n) {
                val = gemm_b[gk * n + gn];
            }
            tile_b[bk * 65u + b_n] = val;
        }

        workgroupBarrier();

        for (var kk: u32 = 0u; kk < 16u; kk = kk + 1u) {
            let b_base = kk * 65u + c0;
            let bv = vec4<f32>(
                tile_b[b_base + 0u],
                tile_b[b_base + 1u],
                tile_b[b_base + 2u],
                tile_b[b_base + 3u],
            );
            acc0 = fma(vec4<f32>(tile_a[(r0 + 0u) * 17u + kk]), bv, acc0);
            acc1 = fma(vec4<f32>(tile_a[(r0 + 1u) * 17u + kk]), bv, acc1);
            acc2 = fma(vec4<f32>(tile_a[(r0 + 2u) * 17u + kk]), bv, acc2);
            acc3 = fma(vec4<f32>(tile_a[(r0 + 3u) * 17u + kk]), bv, acc3);
            acc4 = fma(vec4<f32>(tile_a[(r0 + 4u) * 17u + kk]), bv, acc4);
            acc5 = fma(vec4<f32>(tile_a[(r0 + 5u) * 17u + kk]), bv, acc5);
            acc6 = fma(vec4<f32>(tile_a[(r0 + 6u) * 17u + kk]), bv, acc6);
            acc7 = fma(vec4<f32>(tile_a[(r0 + 7u) * 17u + kk]), bv, acc7);
        }

        workgroupBarrier();
    }

    let r_out = row_base + r0;
    let c_out = col_base + c0;
    var rows_acc = array<vec4<f32>, 8>(acc0, acc1, acc2, acc3, acc4, acc5, acc6, acc7);
    if (beta == 0.0) {
        for (var dr: u32 = 0u; dr < 8u; dr = dr + 1u) {
            let gr = r_out + dr;
            if (gr < m) {
                let v = rows_acc[dr];
                let row_off = gr * n + c_out;
                if (c_out + 3u < n) {
                    gemm_c[row_off + 0u] = v.x;
                    gemm_c[row_off + 1u] = v.y;
                    gemm_c[row_off + 2u] = v.z;
                    gemm_c[row_off + 3u] = v.w;
                } else {
                    if (c_out + 0u < n) { gemm_c[row_off + 0u] = v.x; }
                    if (c_out + 1u < n) { gemm_c[row_off + 1u] = v.y; }
                    if (c_out + 2u < n) { gemm_c[row_off + 2u] = v.z; }
                }
            }
        }
    } else {
        for (var dr: u32 = 0u; dr < 8u; dr = dr + 1u) {
            let gr = r_out + dr;
            if (gr < m) {
                let v = rows_acc[dr];
                let row_off = gr * n + c_out;
                if (c_out + 3u < n) {
                    gemm_c[row_off + 0u] = fma(beta, gemm_c[row_off + 0u], v.x);
                    gemm_c[row_off + 1u] = fma(beta, gemm_c[row_off + 1u], v.y);
                    gemm_c[row_off + 2u] = fma(beta, gemm_c[row_off + 2u], v.z);
                    gemm_c[row_off + 3u] = fma(beta, gemm_c[row_off + 3u], v.w);
                } else {
                    if (c_out + 0u < n) { gemm_c[row_off + 0u] = fma(beta, gemm_c[row_off + 0u], v.x); }
                    if (c_out + 1u < n) { gemm_c[row_off + 1u] = fma(beta, gemm_c[row_off + 1u], v.y); }
                    if (c_out + 2u < n) { gemm_c[row_off + 2u] = fma(beta, gemm_c[row_off + 2u], v.z); }
                }
            }
        }
    }
}

// ============================================================================
// 2. Elementwise, bias, SiLU, split-edge fusion
// ============================================================================

@group(0) @binding(1) var<storage, read_write> rw_buf0: array<f32>;
@group(0) @binding(2) var<storage, read> ro_buf1: array<f32>;
@group(0) @binding(3) var<storage, read_write> rw_buf2: array<f32>;

@compute @workgroup_size(256, 1, 1)
fn k_add_bias(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let total = params.p0 * params.p1;
    let dim = params.p1;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= total) { return; }
    rw_buf0[gid] = rw_buf0[gid] + ro_buf1[gid % dim];
}

@compute @workgroup_size(256, 1, 1)
fn k_add_inplace(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let len = params.p0;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= len) { return; }
    rw_buf0[gid] = rw_buf0[gid] + ro_buf1[gid];
}

@compute @workgroup_size(256, 1, 1)
fn k_copy(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let len = params.p0;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= len) { return; }
    rw_buf0[gid] = ro_buf1[gid];
}

@compute @workgroup_size(256, 1, 1)
fn k_zero(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let len = params.p0;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= len) { return; }
    rw_buf0[gid] = 0.0;
}

@compute @workgroup_size(256, 1, 1)
fn k_bias_silu_save(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let total = params.p0 * params.p1;
    let dim = params.p1;
    let save_pre = params.p2;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= total) { return; }
    let v = rw_buf0[gid] + ro_buf1[gid % dim];
    if (save_pre != 0u) {
        rw_buf2[gid] = v;
    }
    rw_buf0[gid] = orb_silu(v);
}

@compute @workgroup_size(256, 1, 1)
fn k_silu_bwd(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let len = params.p0;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= len) { return; }
    let x = ro_buf1[gid];
    let s = orb_sigmoid(x);
    rw_buf0[gid] = rw_buf0[gid] * (s * (1.0 + x * (1.0 - s)));
}

// Split-edge first layer fusion: h0[e,j] = silu(h0[e,j] + bias[j] + p_send[s,j] + p_recv[r,j])
@group(0) @binding(1) var<storage, read_write> se_h0: array<f32>;
@group(0) @binding(2) var<storage, read> se_bias: array<f32>;
@group(0) @binding(3) var<storage, read> se_p_send: array<f32>;
@group(0) @binding(4) var<storage, read> se_p_recv: array<f32>;
@group(0) @binding(5) var<storage, read> se_senders: array<u32>;
@group(0) @binding(6) var<storage, read> se_receivers: array<u32>;
@group(0) @binding(7) var<storage, read_write> se_pre0: array<f32>;

@compute @workgroup_size(256, 1, 1)
fn k_split_edge_add_silu(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let n_edges = params.p0;
    let h = params.p1;
    let save_pre = params.p2;
    let total = n_edges * h;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= total) { return; }
    let e = gid / h;
    let j = gid - e * h;
    let s = se_senders[e];
    let r = se_receivers[e];
    let v = se_h0[gid] + se_bias[j] + se_p_send[s * h + j] + se_p_recv[r * h + j];
    if (save_pre != 0u) {
        se_pre0[gid] = v;
    }
    se_h0[gid] = orb_silu(v);
}

// ============================================================================
// 3. RMSNorm forward & backward (1 workgroup of 256 threads per row)
// ============================================================================

@group(0) @binding(1) var<storage, read> rn_x: array<f32>;
@group(0) @binding(2) var<storage, read> rn_w: array<f32>;
@group(0) @binding(3) var<storage, read_write> rn_y: array<f32>;
@group(0) @binding(4) var<storage, read_write> rn_inv: array<f32>;

var<workgroup> sh_red: array<f32, 256>;

@compute @workgroup_size(256, 1, 1)
fn k_rms_norm_fwd(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let rows = params.p0;
    let dim = params.p1;
    let eps = params.f0;
    let row = wg_id.y * num_wg.x + wg_id.x;
    if (row >= rows) { return; }
    let tid = lid.x;
    let base = row * dim;

    var partial = 0.0;
    for (var j: u32 = tid; j < dim; j = j + 256u) {
        let v = rn_x[base + j];
        partial = partial + v * v;
    }
    sh_red[tid] = partial;
    workgroupBarrier();
    for (var stride: u32 = 128u; stride > 0u; stride = stride >> 1u) {
        if (tid < stride) {
            sh_red[tid] = sh_red[tid] + sh_red[tid + stride];
        }
        workgroupBarrier();
    }
    let r_inv = inverseSqrt(sh_red[0] / f32(dim) + eps);
    if (tid == 0u) {
        rn_inv[row] = r_inv;
    }
    for (var j: u32 = tid; j < dim; j = j + 256u) {
        rn_y[base + j] = rn_w[j] * rn_x[base + j] * r_inv;
    }
}

@group(0) @binding(1) var<storage, read> rnb_x: array<f32>;
@group(0) @binding(2) var<storage, read> rnb_w: array<f32>;
@group(0) @binding(3) var<storage, read> rnb_inv: array<f32>;
@group(0) @binding(4) var<storage, read> rnb_dy: array<f32>;
@group(0) @binding(5) var<storage, read_write> rnb_dx: array<f32>;

@compute @workgroup_size(256, 1, 1)
fn k_rms_norm_bwd(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let rows = params.p0;
    let dim = params.p1;
    let row = wg_id.y * num_wg.x + wg_id.x;
    if (row >= rows) { return; }
    let tid = lid.x;
    let base = row * dim;

    var partial = 0.0;
    for (var j: u32 = tid; j < dim; j = j + 256u) {
        partial = partial + rnb_dy[base + j] * rnb_w[j] * rnb_x[base + j];
    }
    sh_red[tid] = partial;
    workgroupBarrier();
    for (var stride: u32 = 128u; stride > 0u; stride = stride >> 1u) {
        if (tid < stride) {
            sh_red[tid] = sh_red[tid] + sh_red[tid + stride];
        }
        workgroupBarrier();
    }
    let r_inv = rnb_inv[row];
    let coeff = (r_inv * r_inv) * (sh_red[0] / f32(dim));
    for (var j: u32 = tid; j < dim; j = j + 256u) {
        rnb_dx[base + j] = r_inv * (rnb_dy[base + j] * rnb_w[j] - coeff * rnb_x[base + j]);
    }
}

// ============================================================================
// 4. Fused attention logits + sigmoid (1 workgroup per edge, avoids N=2 GEMM)
//    attn_w is (2, D): row 0 = recv, row 1 = send.
// ============================================================================

@group(0) @binding(1) var<storage, read> af_edges: array<f32>;
@group(0) @binding(2) var<storage, read> af_w: array<f32>;
@group(0) @binding(3) var<storage, read_write> af_sig_recv: array<f32>;
@group(0) @binding(4) var<storage, read_write> af_sig_send: array<f32>;

var<workgroup> sh_red2: array<f32, 256>;

@compute @workgroup_size(256, 1, 1)
fn k_attn_fwd(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let n_edges = params.p0;
    let d = params.p1;
    let bias_recv = params.f0;
    let bias_send = params.f1;
    let e = wg_id.y * num_wg.x + wg_id.x;
    if (e >= n_edges) { return; }
    let tid = lid.x;
    let base = e * d;

    var pr = 0.0;
    var ps = 0.0;
    for (var j: u32 = tid; j < d; j = j + 256u) {
        let ev = af_edges[base + j];
        pr = pr + ev * af_w[j];
        ps = ps + ev * af_w[d + j];
    }
    sh_red[tid] = pr;
    sh_red2[tid] = ps;
    workgroupBarrier();
    for (var stride: u32 = 128u; stride > 0u; stride = stride >> 1u) {
        if (tid < stride) {
            sh_red[tid] = sh_red[tid] + sh_red[tid + stride];
            sh_red2[tid] = sh_red2[tid] + sh_red2[tid + stride];
        }
        workgroupBarrier();
    }
    if (tid == 0u) {
        af_sig_recv[e] = orb_sigmoid(sh_red[0] + bias_recv);
        af_sig_send[e] = orb_sigmoid(sh_red2[0] + bias_send);
    }
}

// ============================================================================
// 5. Deterministic zero-atomic CSR segment sums (single direction per dispatch
//    so storage buffer count stays <= 6)
// ============================================================================

@group(0) @binding(1) var<storage, read> ss_edges: array<f32>;
@group(0) @binding(2) var<storage, read> ss_sig: array<f32>;
@group(0) @binding(3) var<storage, read> ss_cut: array<f32>;
@group(0) @binding(4) var<storage, read> ss_ptr: array<u32>;
@group(0) @binding(5) var<storage, read> ss_idx: array<u32>;
@group(0) @binding(6) var<storage, read_write> ss_out: array<f32>;

@compute @workgroup_size(256, 1, 1)
fn k_seg_sum_fwd_one(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let n_nodes = params.p0;
    let d = params.p1;
    let total = n_nodes * d;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= total) { return; }
    let node = gid / d;
    let j = gid - node * d;
    let b = ss_ptr[node];
    let e_end = ss_ptr[node + 1u];
    var acc = 0.0;
    for (var p: u32 = b; p < e_end; p = p + 1u) {
        let e = ss_idx[p];
        acc = acc + ss_edges[e * d + j] * (ss_sig[e] * ss_cut[e]);
    }
    ss_out[gid] = acc;
}

@group(0) @binding(1) var<storage, read> sd_dh0: array<f32>;
@group(0) @binding(2) var<storage, read> sd_ptr: array<u32>;
@group(0) @binding(3) var<storage, read> sd_idx: array<u32>;
@group(0) @binding(4) var<storage, read_write> sd_out: array<f32>;

@compute @workgroup_size(256, 1, 1)
fn k_seg_sum_dh0_one(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let n_nodes = params.p0;
    let h = params.p1;
    let total = n_nodes * h;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= total) { return; }
    let node = gid / h;
    let j = gid - node * h;
    let b = sd_ptr[node];
    let e_end = sd_ptr[node + 1u];
    var acc = 0.0;
    for (var p: u32 = b; p < e_end; p = p + 1u) {
        let e = sd_idx[p];
        acc = acc + sd_dh0[e * h + j];
    }
    sd_out[gid] = acc;
}

// ============================================================================
// 6. Node concat3 / split3
// ============================================================================

@group(0) @binding(1) var<storage, read> nc_nodes: array<f32>;
@group(0) @binding(2) var<storage, read> nc_recv: array<f32>;
@group(0) @binding(3) var<storage, read> nc_sent: array<f32>;
@group(0) @binding(4) var<storage, read_write> nc_out: array<f32>;

@compute @workgroup_size(256, 1, 1)
fn k_node_concat3(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let n_nodes = params.p0;
    let d = params.p1;
    let total = n_nodes * d;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= total) { return; }
    let i = gid / d;
    let j = gid - i * d;
    let base = i * 3u * d;
    nc_out[base + j] = nc_nodes[gid];
    nc_out[base + d + j] = nc_recv[gid];
    nc_out[base + 2u * d + j] = nc_sent[gid];
}

@group(0) @binding(1) var<storage, read> ns_din: array<f32>;
@group(0) @binding(2) var<storage, read_write> ns_dnodes: array<f32>;
@group(0) @binding(3) var<storage, read_write> ns_drecv: array<f32>;
@group(0) @binding(4) var<storage, read_write> ns_dsent: array<f32>;

@compute @workgroup_size(256, 1, 1)
fn k_node_split3(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let n_nodes = params.p0;
    let d = params.p1;
    let total = n_nodes * d;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= total) { return; }
    let i = gid / d;
    let j = gid - i * d;
    let base = i * 3u * d;
    ns_dnodes[gid] = ns_dnodes[gid] + ns_din[base + j];
    ns_drecv[gid] = ns_din[base + d + j];
    ns_dsent[gid] = ns_din[base + 2u * d + j];
}

// ============================================================================
// 7. Backward through segment sums & attention gates (one direction per call,
//    7 storage buffers).
//    Before calling: d_updated_edges is copied from d_edges.
//    Pass 0 (slot=0): recv_agg, receivers, sig_recv -> adds to d_updated_edges,
//                     adds to d_cutoffs, writes d_attn_logits[2*e + 0]
//    Pass 1 (slot=1): sent_agg, senders, sig_send -> adds to d_updated_edges,
//                     adds to d_cutoffs, writes d_attn_logits[2*e + 1]
// ============================================================================

@group(0) @binding(1) var<storage, read> sb_ue: array<f32>;
@group(0) @binding(2) var<storage, read> sb_dagg: array<f32>;
@group(0) @binding(3) var<storage, read> sb_nodes_idx: array<u32>;
@group(0) @binding(4) var<storage, read> sb_sig: array<f32>;
@group(0) @binding(5) var<storage, read> sb_cut: array<f32>;
@group(0) @binding(6) var<storage, read_write> sb_due: array<f32>;
@group(0) @binding(7) var<storage, read_write> sb_dcut_dattn: array<f32>;
// sb_dcut_dattn layout: [0..n_edges) = d_cutoffs, [n_edges..3*n_edges) = d_attn_logits!

@compute @workgroup_size(256, 1, 1)
fn k_seg_sum_bwd_one(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let n_edges = params.p0;
    let d = params.p1;
    let slot = params.p2; // 0 = recv, 1 = send
    let e = wg_id.y * num_wg.x + wg_id.x;
    if (e >= n_edges) { return; }
    let tid = lid.x;

    let node = sb_nodes_idx[e];
    let c = sb_cut[e];
    let sg = sb_sig[e];
    let gate = sg * c;

    var g_part = 0.0;
    for (var j: u32 = tid; j < d; j = j + 256u) {
        let e_idx = e * d + j;
        let dj = sb_dagg[node * d + j];
        let uej = sb_ue[e_idx];
        sb_due[e_idx] = sb_due[e_idx] + dj * gate;
        g_part = g_part + dj * uej;
    }
    sh_red[tid] = g_part;
    workgroupBarrier();
    for (var stride: u32 = 128u; stride > 0u; stride = stride >> 1u) {
        if (tid < stride) {
            sh_red[tid] = sh_red[tid] + sh_red[tid + stride];
        }
        workgroupBarrier();
    }
    if (tid == 0u) {
        let g = sh_red[0];
        sb_dcut_dattn[e] = sb_dcut_dattn[e] + g * sg;
        sb_dcut_dattn[n_edges + 2u * e + slot] = g * c * sg * (1.0 - sg);
    }
}

// Fused attention backward accumulation into d_edges:
// d_edges[e, j] += d_attn[2*e]*w[0,j] + d_attn[2*e+1]*w[1,j]
@group(0) @binding(1) var<storage, read_write> ab_dedges: array<f32>;
@group(0) @binding(2) var<storage, read> ab_dcut_dattn: array<f32>;
@group(0) @binding(3) var<storage, read> ab_w: array<f32>;

@compute @workgroup_size(256, 1, 1)
fn k_attn_bwd_add(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let n_edges = params.p0;
    let d = params.p1;
    let total = n_edges * d;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= total) { return; }
    let e = gid / d;
    let j = gid - e * d;
    let dr = ab_dcut_dattn[n_edges + 2u * e];
    let ds = ab_dcut_dattn[n_edges + 2u * e + 1u];
    ab_dedges[gid] = ab_dedges[gid] + dr * ab_w[j] + ds * ab_w[d + j];
}
