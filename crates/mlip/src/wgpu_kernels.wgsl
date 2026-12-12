// Cross-platform FP32 WGSL compute kernels for ReShiki OrbMol / Orb-v3 MLIPs.
// Runs on Windows (DX12 / Vulkan), Linux (Vulkan), and macOS (Metal) across
// discrete (NVIDIA, AMD, Intel) and onboard/integrated GPUs.
// Every entry point uses <= 8 storage buffers and 2D workgroup grids to stay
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
// 2. Elementwise (bias / SiLU epilogues are fused into the GEMMs in wgpu_gemm.wgsl)
// ============================================================================

@group(0) @binding(1) var<storage, read_write> rw_buf0: array<f32>;
@group(0) @binding(2) var<storage, read> ro_buf1: array<f32>;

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

// ss_ptr = [send_ptr (N+1) | recv_ptr (N+1)], ss_idx = [send_idx (E) | recv_idx (E)];
// p2 selects the direction (0 = senders, 1 = receivers), p3 = n_edges.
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
    let ptr_off = params.p2 * (n_nodes + 1u);
    let idx_off = params.p2 * params.p3;
    let b = ss_ptr[ptr_off + node];
    let e_end = ss_ptr[ptr_off + node + 1u];
    var acc = 0.0;
    for (var p: u32 = b; p < e_end; p = p + 1u) {
        let e = ss_idx[idx_off + p];
        acc = acc + ss_edges[e * d + j] * (ss_sig[e] * ss_cut[e]);
    }
    ss_out[gid] = acc;
}

@group(0) @binding(1) var<storage, read> sd_dh0: array<f32>;
@group(0) @binding(2) var<storage, read> sd_ptr: array<u32>;
@group(0) @binding(3) var<storage, read> sd_idx: array<u32>;
@group(0) @binding(4) var<storage, read_write> sd_out: array<f32>;

// Both directions in one pass: sd_out is (N, 2H) with rows [d_h_send | d_h_recv], the
// A operand of the fused `d_nodes += d_hsr @ [W_send | W_recv]` GEMM. p2 = n_edges.
@compute @workgroup_size(256, 1, 1)
fn k_seg_sum_dh0_both(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let n_nodes = params.p0;
    let h = params.p1;
    let h2 = 2u * h;
    let total = n_nodes * h2;
    let gid = (wg_id.y * num_wg.x + wg_id.x) * 256u + lid.x;
    if (gid >= total) { return; }
    let node = gid / h2;
    let jj = gid - node * h2;
    let dir = jj / h;
    let j = jj - dir * h;
    let ptr_off = dir * (n_nodes + 1u);
    let idx_off = dir * params.p2;
    let b = sd_ptr[ptr_off + node];
    let e_end = sd_ptr[ptr_off + node + 1u];
    var acc = 0.0;
    for (var p: u32 = b; p < e_end; p = p + 1u) {
        let e = sd_idx[idx_off + p];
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
// 7. Backward through segment sums & attention gates (one direction per call).
//    sb_nodes_idx = [senders (E) | receivers (E)].
//    Pass 0 (slot=0, recv): seeds d_updated_edges = d_edges + ..., adds to
//                           d_cutoffs, writes d_attn_logits[2*e + 0]
//    Pass 1 (slot=1, send): adds to d_updated_edges and d_cutoffs, writes
//                           d_attn_logits[2*e + 1]
// ============================================================================

@group(0) @binding(1) var<storage, read> sb_ue: array<f32>;
@group(0) @binding(2) var<storage, read> sb_dagg: array<f32>;
@group(0) @binding(3) var<storage, read> sb_nodes_idx: array<u32>;
@group(0) @binding(4) var<storage, read> sb_sig: array<f32>;
@group(0) @binding(5) var<storage, read> sb_cut: array<f32>;
@group(0) @binding(6) var<storage, read_write> sb_due: array<f32>;
@group(0) @binding(7) var<storage, read_write> sb_dcut_dattn: array<f32>;
@group(0) @binding(8) var<storage, read> sb_dedges: array<f32>;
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

    let node = sb_nodes_idx[(1u - slot) * n_edges + e];
    let c = sb_cut[e];
    let sg = sb_sig[e];
    let gate = sg * c;

    var g_part = 0.0;
    for (var j: u32 = tid; j < d; j = j + 256u) {
        let e_idx = e * d + j;
        let dj = sb_dagg[node * d + j];
        let uej = sb_ue[e_idx];
        var prev = 0.0;
        if (slot == 0u) {
            prev = sb_dedges[e_idx];
        } else {
            prev = sb_due[e_idx];
        }
        sb_due[e_idx] = prev + dj * gate;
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
