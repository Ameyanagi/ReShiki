//! Native Apple Metal GNN backend for `orb-rs`.
//!
//! Encodes the OrbMol encoder + 5 interaction layers forward into ONE `MTLCommandBuffer`
//! and (for conservative models) the backward pass into ONE more, over Apple Silicon
//! unified shared memory with zero atomics. Dense layers use the bridge's simdgroup-matrix
//! GEMMs with fused bias/SiLU epilogues; weights are stored as FP16 when that is lossless.

#![cfg(all(target_os = "macos", feature = "metal"))]

use std::ffi::{CStr, c_char, c_int, c_void};

use crate::model::{MemoryMode, OrbError};
use crate::weights::{InteractionWeights, LinearLayer, MlpNorm, OrbWeights};

#[repr(C)]
struct OrbMetalContext {
    _opaque: [u8; 0],
}

unsafe extern "C" {
    fn orb_metal_create() -> *mut OrbMetalContext;
    fn orb_metal_destroy(ctx: *mut OrbMetalContext);
    fn orb_metal_working_set(ctx: *mut OrbMetalContext) -> u64;
    fn orb_metal_device_name(ctx: *mut OrbMetalContext, out_buf: *mut c_char, max_len: usize);

    fn orb_metal_buf_alloc(ctx: *mut OrbMetalContext, byte_len: usize) -> *mut c_void;
    fn orb_metal_buf_from_bytes(
        ctx: *mut OrbMetalContext,
        ptr: *const c_void,
        byte_len: usize,
    ) -> *mut c_void;
    fn orb_metal_buf_from_f32_as_f16(
        ctx: *mut OrbMetalContext,
        ptr: *const f32,
        count: usize,
        lossless_only: c_int,
    ) -> *mut c_void;
    fn orb_metal_buf_contents(buf_ptr: *mut c_void) -> *mut c_void;
    fn orb_metal_buf_free(buf_ptr: *mut c_void);

    fn orb_metal_cmd_begin(ctx: *mut OrbMetalContext) -> *mut c_void;
    fn orb_metal_cmd_commit_and_wait(ctx: *mut OrbMetalContext, cmd_ptr: *mut c_void) -> c_int;
    fn orb_metal_cmd_discard(ctx: *mut OrbMetalContext, cmd_ptr: *mut c_void);

    fn orb_metal_prewarm(ctx: *mut OrbMetalContext, b_half: c_int) -> c_int;
    fn orb_metal_gemm(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        b_f16: c_int,
        epi: c_int,
        m: u32,
        n: u32,
        k: u32,
        a: *mut c_void,
        b: *mut c_void,
        c: *mut c_void,
        bias: *mut c_void,
        aux: *mut c_void,
        save_aux: u32,
        senders: *mut c_void,
        receivers: *mut c_void,
        p_send: *mut c_void,
        p_recv: *mut c_void,
    );
    fn orb_metal_edge_basis(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        basis: *mut c_void,
        dst: *mut c_void,
        edges: u32,
    );
    fn orb_metal_fill_zero(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        dst: *mut c_void,
        len: u32,
    );
    fn orb_metal_copy(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        src: *mut c_void,
        dst: *mut c_void,
        len: u32,
    );
    fn orb_metal_add_bias(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        out_ptr: *mut c_void,
        bias_ptr: *mut c_void,
        rows: u32,
        dim: u32,
    );
    fn orb_metal_add_inplace(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        a_ptr: *mut c_void,
        b_ptr: *mut c_void,
        len: u32,
    );
    fn orb_metal_rms_norm_fwd(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        x_ptr: *mut c_void,
        w_ptr: *mut c_void,
        y_ptr: *mut c_void,
        inv_rms_ptr: *mut c_void,
        rows: u32,
        dim: u32,
        eps: f32,
    );
    fn orb_metal_rms_norm_bwd(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        x_ptr: *mut c_void,
        w_ptr: *mut c_void,
        inv_rms_ptr: *mut c_void,
        dy_ptr: *mut c_void,
        dx_ptr: *mut c_void,
        rows: u32,
        dim: u32,
    );
    fn orb_metal_attn_fwd(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        edges_ptr: *mut c_void,
        attn_w_ptr: *mut c_void,
        sig_recv_ptr: *mut c_void,
        sig_send_ptr: *mut c_void,
        bias_recv: f32,
        bias_send: f32,
        n_edges: u32,
        d: u32,
    );
    fn orb_metal_seg_sum_fwd(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        updated_edges_ptr: *mut c_void,
        sig_send_ptr: *mut c_void,
        sig_recv_ptr: *mut c_void,
        cutoffs_ptr: *mut c_void,
        send_ptr_buf: *mut c_void,
        send_idx_buf: *mut c_void,
        recv_ptr_buf: *mut c_void,
        recv_idx_buf: *mut c_void,
        nodes_ptr: *mut c_void,
        node_mlp_in_ptr: *mut c_void,
        n_nodes: u32,
        d: u32,
    );
    fn orb_metal_node_no_edges(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        nodes_ptr: *mut c_void,
        out_ptr: *mut c_void,
        n_nodes: u32,
        d: u32,
    );
    fn orb_metal_node_split3(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        d_in_ptr: *mut c_void,
        d_nodes_ptr: *mut c_void,
        d_recv_agg_ptr: *mut c_void,
        d_sent_agg_ptr: *mut c_void,
        n_nodes: u32,
        d: u32,
    );
    fn orb_metal_seg_sum_bwd_attn(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        d_edges_ptr: *mut c_void,
        updated_edges_ptr: *mut c_void,
        d_recv_agg_ptr: *mut c_void,
        d_sent_agg_ptr: *mut c_void,
        senders_ptr: *mut c_void,
        receivers_ptr: *mut c_void,
        sig_recv_ptr: *mut c_void,
        sig_send_ptr: *mut c_void,
        cutoffs_ptr: *mut c_void,
        d_updated_edges_ptr: *mut c_void,
        d_cutoffs_ptr: *mut c_void,
        attn_w_ptr: *mut c_void,
        n_edges: u32,
        d: u32,
    );
    fn orb_metal_seg_sum_dh0(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        d_h0_ptr: *mut c_void,
        send_ptr_buf: *mut c_void,
        send_idx_buf: *mut c_void,
        recv_ptr_buf: *mut c_void,
        recv_idx_buf: *mut c_void,
        d_hs_ptr: *mut c_void,
        d_hr_ptr: *mut c_void,
        n_nodes: u32,
        h: u32,
    );
}

struct MetalBuf {
    ptr: *mut c_void,
    byte_cap: usize,
    /// Element type of a weight buffer (`true` = FP16); activations are always FP32.
    f16: bool,
}

impl Default for MetalBuf {
    fn default() -> Self {
        Self {
            ptr: std::ptr::null_mut(),
            byte_cap: 0,
            f16: false,
        }
    }
}

impl Drop for MetalBuf {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { orb_metal_buf_free(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

impl MetalBuf {
    fn from_f32(ctx: *mut OrbMetalContext, data: &[f32]) -> Self {
        let byte_len = std::mem::size_of_val(data);
        let ptr = unsafe { orb_metal_buf_from_bytes(ctx, data.as_ptr().cast(), byte_len) };
        assert!(!ptr.is_null(), "Metal buffer allocation failed");
        Self {
            ptr,
            byte_cap: byte_len.max(16),
            f16: false,
        }
    }

    /// FP16 weight buffer. With `lossless_only`, returns `None` unless every value is exactly
    /// representable in FP16 (true for weights shipped as FP16 checkpoints).
    fn from_f32_as_f16(
        ctx: *mut OrbMetalContext,
        data: &[f32],
        lossless_only: bool,
    ) -> Option<Self> {
        let ptr = unsafe {
            orb_metal_buf_from_f32_as_f16(
                ctx,
                data.as_ptr(),
                data.len(),
                c_int::from(lossless_only),
            )
        };
        (!ptr.is_null()).then(|| Self {
            ptr,
            byte_cap: (data.len() * 2).max(16),
            f16: true,
        })
    }

    fn ensure_bytes(&mut self, ctx: *mut OrbMetalContext, byte_len: usize) -> Result<(), OrbError> {
        // Slack for whole GEMM row tiles: the fast GEMM path reads/writes up to 63 padding rows
        // of up to 1024 floats past the logical end (it falls back to a guarded kernel otherwise).
        const ROW_TILE_SLACK: usize = 64 * 1024 * 4;
        let need = byte_len.max(16) + ROW_TILE_SLACK;
        if self.ptr.is_null() || self.byte_cap < need {
            // Leave room for small changes to the neighbor count on later frames.
            let need = if self.ptr.is_null() {
                need
            } else {
                need.next_multiple_of(64 * 1024)
            };
            let ptr = unsafe { orb_metal_buf_alloc(ctx, need) };
            if ptr.is_null() {
                return Err(OrbError::Metal(format!(
                    "Metal buffer allocation failed ({need} bytes)"
                )));
            }
            if !self.ptr.is_null() {
                unsafe { orb_metal_buf_free(self.ptr) };
            }
            self.ptr = ptr;
            self.byte_cap = need;
        }
        Ok(())
    }

    #[inline]
    fn ensure_f32(&mut self, ctx: *mut OrbMetalContext, count: usize) -> Result<(), OrbError> {
        let bytes = count
            .checked_mul(4)
            .ok_or_else(|| OrbError::Metal("f32 buffer size overflow".into()))?;
        self.ensure_bytes(ctx, bytes)
    }

    #[inline]
    fn ensure_u32(&mut self, ctx: *mut OrbMetalContext, count: usize) -> Result<(), OrbError> {
        self.ensure_f32(ctx, count)
    }

    #[inline]
    fn as_f32_slice(&self, count: usize) -> &[f32] {
        assert!(count * 4 <= self.byte_cap);
        if count == 0 {
            return &[];
        }
        unsafe {
            let p = orb_metal_buf_contents(self.ptr) as *const f32;
            std::slice::from_raw_parts(p, count)
        }
    }

    #[inline]
    fn as_f32_mut_slice(&mut self, count: usize) -> &mut [f32] {
        assert!(count * 4 <= self.byte_cap);
        if count == 0 {
            return &mut [];
        }
        unsafe {
            let p = orb_metal_buf_contents(self.ptr) as *mut f32;
            std::slice::from_raw_parts_mut(p, count)
        }
    }

    #[inline]
    fn as_u32_mut_slice(&mut self, count: usize) -> &mut [u32] {
        assert!(count * 4 <= self.byte_cap);
        if count == 0 {
            return &mut [];
        }
        unsafe {
            let p = orb_metal_buf_contents(self.ptr) as *mut u32;
            std::slice::from_raw_parts_mut(p, count)
        }
    }
}

struct MetalLinear {
    in_dim: usize,
    out_dim: usize,
    /// `(in, out)` transposed for the forward GEMM `x W^T`.
    weight_t: MetalBuf,
    /// `(out, in)` for the backward GEMM `dy W`.
    weight: MetalBuf,
    bias: MetalBuf,
}

struct MetalMlpNorm {
    layers: Vec<MetalLinear>,
    norm_weight: MetalBuf,
    norm_dim: usize,
    norm_eps: f32,
}

/// A dense weight `W (out, in)` stored both as `W^T` (forward) and `W` (backward).
struct MetalWeight {
    t: MetalBuf,
    w: MetalBuf,
}

struct MetalLayer {
    edge_h: usize,
    edge_d: usize,
    w_edge: MetalWeight,
    w_send: MetalWeight,
    w_recv: MetalWeight,
    edge_first_bias: MetalBuf,
    edge_tail: Vec<MetalLinear>,
    edge_norm_weight: MetalBuf,
    edge_norm_eps: f32,
    node_mlp: MetalMlpNorm,
    /// Always FP32 `(2, D)` for exact attention gate precision.
    attn_weight: MetalBuf,
    attn_bias: [f32; 2],
}

#[derive(Default)]
struct MetalMlpNormCache {
    pre_acts: Vec<MetalBuf>,
    norm_in: MetalBuf,
    inv_rms: MetalBuf,
}

#[derive(Default)]
struct MetalEdgeMlpCache {
    pre0: MetalBuf,
    tail_pre: Vec<MetalBuf>,
    norm_in: MetalBuf,
    inv_rms: MetalBuf,
}

#[derive(Default)]
struct MetalFastLayerCache {
    node_mlp: MetalMlpNormCache,
    edge_mlp: MetalEdgeMlpCache,
    updated_edges: MetalBuf,
    sig_recv: MetalBuf,
    sig_send: MetalBuf,
}

#[derive(Default)]
struct MetalCheckpointLayer {
    nodes_c: MetalBuf,
    edges_in: MetalBuf,
    node_mlp: MetalMlpNormCache,
    sig_recv: MetalBuf,
    sig_send: MetalBuf,
}

#[derive(Default)]
struct NodeProjections {
    send: MetalBuf,
    recv: MetalBuf,
}

#[derive(Default)]
struct MetalWorkspace {
    // Shared CPU/GPU inputs
    node_in: MetalBuf,
    edge_in: MetalBuf,
    graph_shape: Option<(usize, usize)>,
    cutoffs: MetalBuf,
    senders: MetalBuf,
    receivers: MetalBuf,
    send_ptr: MetalBuf,
    send_idx: MetalBuf,
    recv_ptr: MetalBuf,
    recv_idx: MetalBuf,
    cond_biases: Vec<MetalBuf>,

    // Latents & outputs
    nodes: MetalBuf,
    edges: MetalBuf,
    enc_node_norm_in: MetalBuf,
    enc_node_inv_rms: MetalBuf,
    enc_edge_cache: MetalMlpNormCache,

    // Layer temporaries
    tmp_sig_recv: MetalBuf,
    tmp_sig_send: MetalBuf,
    projections: NodeProjections,
    // Layer zero depends on the ordered embeddings and its conditioning bias,
    // never on coordinates or neighbor lists. Keep one completed set.
    initial_shape: Option<(usize, usize)>,
    initial_nodes: MetalBuf,
    initial_projections: NodeProjections,
    updated_edges: MetalBuf,
    updated_nodes: MetalBuf,
    node_mlp_in: MetalBuf,
    scratch_a: MetalBuf,
    scratch_b: MetalBuf,
    recompute_edge_cache: MetalEdgeMlpCache,

    // Backward temporaries
    d_nodes: MetalBuf,
    d_edges: MetalBuf,
    d_cutoffs: MetalBuf,
    d_node_mlp_in: MetalBuf,
    d_norm_tmp: MetalBuf,
    d_recv_agg: MetalBuf,
    d_sent_agg: MetalBuf,
    d_updated_edges: MetalBuf,
    d_hs: MetalBuf,
    d_hr: MetalBuf,
    // Forward reads the compact basis before backward writes its gradients.
    basis_or_gradient: MetalBuf,

    // Per-layer caches
    fast_caches: Vec<MetalFastLayerCache>,
    checkpoints: Vec<MetalCheckpointLayer>,
}

pub struct MetalRunner {
    ctx: *mut OrbMetalContext,
    /// Store every dense weight as FP16 (lossy for FP32 checkpoints). Otherwise weights are
    /// stored as FP16 only when that is exact, e.g. for compact FP16 checkpoints.
    pub use_fp16: bool,
    pub device_name: String,
    fast_row_limit: usize,
    encoder_node: MetalMlpNorm,
    encoder_edge: MetalMlpNorm,
    layers: Vec<MetalLayer>,
    ws: MetalWorkspace,
}

// SAFETY: Metal devices, command queues, and MTLBuffers are thread-safe in Apple's Metal API,
// and `MetalRunner` is exclusively accessed under a `Mutex` inside `OrbModel`.
unsafe impl Send for MetalRunner {}

struct CmdGuard {
    ctx: *mut OrbMetalContext,
    ptr: *mut c_void,
}

impl CmdGuard {
    fn begin(ctx: *mut OrbMetalContext) -> Result<Self, OrbError> {
        let ptr = unsafe { orb_metal_cmd_begin(ctx) };
        if ptr.is_null() {
            return Err(OrbError::Metal(
                "failed to create Metal command buffer".into(),
            ));
        }
        Ok(Self { ctx, ptr })
    }

    fn commit_and_wait(mut self, err_msg: &'static str) -> Result<(), OrbError> {
        let p = std::mem::replace(&mut self.ptr, std::ptr::null_mut());
        if unsafe { orb_metal_cmd_commit_and_wait(self.ctx, p) } != 0 {
            return Err(OrbError::Metal(err_msg.into()));
        }
        Ok(())
    }
}

impl Drop for CmdGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // End the open encoder and release an uncommitted command buffer on early error.
            unsafe { orb_metal_cmd_discard(self.ctx, self.ptr) };
        }
    }
}

impl Drop for MetalRunner {
    fn drop(&mut self) {
        // Drop workspace and layer buffers; each MTLBuffer holds its own strong reference to MTLDevice.
        self.ws = MetalWorkspace::default();
        self.layers.clear();
        self.encoder_node.layers.clear();
        self.encoder_edge.layers.clear();
        if !self.ctx.is_null() {
            unsafe { orb_metal_destroy(self.ctx) };
            self.ctx = std::ptr::null_mut();
        }
    }
}

fn upload_buf(ctx: *mut OrbMetalContext, data: &[f32], force_fp16: bool) -> MetalBuf {
    MetalBuf::from_f32_as_f16(ctx, data, !force_fp16)
        .unwrap_or_else(|| MetalBuf::from_f32(ctx, data))
}

/// Upload a row-major `(out, in)` weight and its transpose.
fn upload_weight(
    ctx: *mut OrbMetalContext,
    w: &[f32],
    out_dim: usize,
    in_dim: usize,
    force_fp16: bool,
) -> MetalWeight {
    // Each simdgroup_load reads an 8x8 fragment. Pack the two orientations
    // once at upload so the 64 elements of each fragment are contiguous.
    let mut t = vec![0.0_f32; w.len()];
    let mut packed = Vec::new();
    let backward = if out_dim.is_multiple_of(8) && in_dim.is_multiple_of(8) {
        packed.reserve_exact(w.len());
        for o in (0..out_dim).step_by(8) {
            for i in (0..in_dim).step_by(8) {
                let tile = &mut t[i * out_dim + o * 8..][..64];
                for r in 0..8 {
                    let row = &w[(o + r) * in_dim + i..][..8];
                    packed.extend_from_slice(row);
                    for c in 0..8 {
                        tile[c * 8 + r] = row[c];
                    }
                }
            }
        }
        packed.as_slice()
    } else {
        // The guarded shader uses row-major weights for non-tiled shapes.
        for (o, row) in w.chunks_exact(in_dim).enumerate() {
            for (i, &v) in row.iter().enumerate() {
                t[i * out_dim + o] = v;
            }
        }
        w
    };
    MetalWeight {
        t: upload_buf(ctx, &t, force_fp16),
        w: upload_buf(ctx, backward, force_fp16),
    }
}

fn upload_linear(ctx: *mut OrbMetalContext, l: &LinearLayer, use_fp16: bool) -> MetalLinear {
    let MetalWeight { t, w } =
        upload_weight(ctx, l.weight.as_slice(), l.out_dim, l.in_dim, use_fp16);
    MetalLinear {
        in_dim: l.in_dim,
        out_dim: l.out_dim,
        weight_t: t,
        weight: w,
        bias: MetalBuf::from_f32(ctx, l.bias.as_slice()),
    }
}

fn upload_mlp_norm(ctx: *mut OrbMetalContext, mn: &MlpNorm, use_fp16: bool) -> MetalMlpNorm {
    MetalMlpNorm {
        layers: mn
            .mlp
            .layers
            .iter()
            .map(|l| upload_linear(ctx, l, use_fp16))
            .collect(),
        norm_weight: MetalBuf::from_f32(ctx, mn.norm.weight.as_slice()),
        norm_dim: mn.norm.dim,
        norm_eps: mn.norm.eps,
    }
}

fn upload_layer(
    ctx: *mut OrbMetalContext,
    layer: &InteractionWeights,
    use_fp16: bool,
) -> MetalLayer {
    let (h, d) = (layer.edge_first.out_dim, layer.edge_first.latent_dim);
    MetalLayer {
        edge_h: h,
        edge_d: d,
        w_edge: upload_weight(ctx, &layer.edge_first.w_edge, h, d, use_fp16),
        w_send: upload_weight(ctx, &layer.edge_first.w_send, h, d, use_fp16),
        w_recv: upload_weight(ctx, &layer.edge_first.w_recv, h, d, use_fp16),
        edge_first_bias: MetalBuf::from_f32(ctx, layer.edge_first.bias.as_slice()),
        edge_tail: layer
            .edge_tail
            .iter()
            .map(|l| upload_linear(ctx, l, use_fp16))
            .collect(),
        edge_norm_weight: MetalBuf::from_f32(ctx, layer.edge_norm.weight.as_slice()),
        edge_norm_eps: layer.edge_norm.eps,
        node_mlp: upload_mlp_norm(ctx, &layer.node_mlp, use_fp16),
        attn_weight: MetalBuf::from_f32(ctx, &layer.attn_weight),
        attn_bias: layer.attn_bias,
    }
}

/// Sender and receiver order change independently. Reuse a resident index
/// only when its entire ordered edge list still matches, including duplicates.
fn update_csr(
    same_shape: bool,
    nodes: &[usize],
    resident: &mut [u32],
    offsets: &mut [u32],
    indices: &mut [u32],
) {
    if same_shape && resident.iter().zip(nodes).all(|(&a, &b)| a as usize == b) {
        return;
    }
    // The inclusive sum gives each row's end. Fill in reverse so the row
    // ends become starts, preserving accumulation order without scratch.
    offsets.fill(0);
    for (dst, &node) in resident.iter_mut().zip(nodes) {
        *dst = node as u32;
        offsets[node] += 1;
    }
    let mut end = 0;
    for offset in &mut *offsets {
        end += *offset;
        *offset = end;
    }
    for (i, &node) in nodes.iter().enumerate().rev() {
        offsets[node] -= 1;
        indices[offsets[node] as usize] = i as u32;
    }
}

/// Fused GEMM epilogue (mirrors the MSL `EPI_*` constants). Pointers are Metal buffers.
#[derive(Clone, Copy)]
enum Epi {
    /// `C = acc`
    Store,
    /// `C += acc`
    Accum,
    /// `C = acc + bias`
    Bias(*mut c_void),
    /// `pre = acc + bias; C = silu(pre)`, saving `pre` when the pointer is non-null.
    BiasSilu { bias: *mut c_void, pre: *mut c_void },
    /// `C = acc * silu'(pre)`
    SiluBwd(*mut c_void),
    /// First split edge-MLP layer:
    /// `pre = acc + bias + p_send[sender] + p_recv[receiver]; C = silu(pre)`.
    EdgeSilu {
        bias: *mut c_void,
        pre: *mut c_void,
        senders: *mut c_void,
        receivers: *mut c_void,
        p_send: *mut c_void,
        p_recv: *mut c_void,
    },
}

/// `C (m x n) = A (m x k) * W (k x n)` with weights from `upload_weight`.
#[allow(clippy::too_many_arguments)]
fn gemm(
    ctx: *mut OrbMetalContext,
    cmd: *mut c_void,
    m: usize,
    n: usize,
    k: usize,
    a: *mut c_void,
    w: &MetalBuf,
    c: *mut c_void,
    epi: Epi,
) {
    let null = std::ptr::null_mut();
    let (code, bias, aux, senders, receivers, p_send, p_recv) = match epi {
        Epi::Store => (0, null, null, null, null, null, null),
        Epi::Accum => (1, null, null, null, null, null, null),
        Epi::Bias(bias) => (2, bias, null, null, null, null, null),
        Epi::BiasSilu { bias, pre } => (3, bias, pre, null, null, null, null),
        Epi::SiluBwd(pre) => (4, null, pre, null, null, null, null),
        Epi::EdgeSilu {
            bias,
            pre,
            senders,
            receivers,
            p_send,
            p_recv,
        } => (5, bias, pre, senders, receivers, p_send, p_recv),
    };
    let save_aux =
        u32::from(matches!(epi, Epi::BiasSilu { .. } | Epi::EdgeSilu { .. }) && !aux.is_null());
    unsafe {
        orb_metal_gemm(
            ctx,
            cmd,
            c_int::from(w.f16),
            code,
            m as u32,
            n as u32,
            k as u32,
            a,
            w.ptr,
            c,
            bias,
            aux,
            save_aux,
            senders,
            receivers,
            p_send,
            p_recv,
        );
    }
}

/// Optional pre-activation save target for a fused `silu` epilogue.
fn save_target(
    ctx: *mut OrbMetalContext,
    slot: Option<&mut MetalBuf>,
    count: usize,
) -> Result<*mut c_void, OrbError> {
    match slot {
        Some(buf) => {
            buf.ensure_f32(ctx, count)?;
            Ok(buf.ptr)
        }
        None => Ok(std::ptr::null_mut()),
    }
}

impl MetalRunner {
    pub fn new(weights: &OrbWeights, use_fp16: bool) -> Result<Self, OrbError> {
        let ctx = unsafe { orb_metal_create() };
        if ctx.is_null() {
            return Err(OrbError::Metal(
                "failed to initialize Metal device/shaders".into(),
            ));
        }
        let mut name_buf = [0 as c_char; 128];
        unsafe { orb_metal_device_name(ctx, name_buf.as_mut_ptr(), name_buf.len()) };
        let device_name = unsafe { CStr::from_ptr(name_buf.as_ptr()) }
            .to_string_lossy()
            .into_owned();

        let encoder_node = upload_mlp_norm(ctx, &weights.encoder_node, use_fp16);
        let encoder_edge = upload_mlp_norm(ctx, &weights.encoder_edge, use_fp16);
        let layers: Vec<MetalLayer> = weights
            .gnn_stacks
            .iter()
            .map(|l| upload_layer(ctx, l, use_fp16))
            .collect();

        // Compile the GEMM pipelines for every weight precision in use before the first pass.
        let mut f16_flags = [false; 2];
        for mn in [&encoder_node, &encoder_edge] {
            for l in &mn.layers {
                f16_flags[usize::from(l.weight.f16)] = true;
            }
        }
        for l in &layers {
            for w in [&l.w_edge.w, &l.w_send.w, &l.w_recv.w] {
                f16_flags[usize::from(w.f16)] = true;
            }
            for lin in l.edge_tail.iter().chain(&l.node_mlp.layers) {
                f16_flags[usize::from(lin.weight.f16)] = true;
            }
        }
        for (b_half, used) in f16_flags.into_iter().enumerate() {
            if used && unsafe { orb_metal_prewarm(ctx, b_half as c_int) } != 0 {
                unsafe { orb_metal_destroy(ctx) };
                return Err(OrbError::Metal(
                    "failed to compile Metal GEMM pipelines".into(),
                ));
            }
        }

        // Reserve half the recommended working set for the OS and other workloads.
        // Estimate Fast storage in f32s per node or edge: pre-activations,
        // normalized values, and shared encoder/gradient scratch (~80 KiB for Orb).
        let mut row_floats = encoder_edge.layers.iter().map(|l| l.out_dim).sum::<usize>();
        let mut widest = encoder_edge
            .layers
            .iter()
            .map(|l| l.out_dim)
            .max()
            .unwrap_or(0);
        for layer in &layers {
            widest = widest.max(layer.edge_h);
            row_floats += layer.edge_h
                + 2 * layer.edge_d
                + layer.edge_tail.iter().map(|l| l.out_dim).sum::<usize>();
        }
        row_floats += 3 * widest + 2 * encoder_edge.norm_dim;
        let budget = unsafe { orb_metal_working_set(ctx) } as usize / 2;
        let fast_row_limit = budget / (row_floats * size_of::<f32>());

        Ok(Self {
            ctx,
            use_fp16,
            device_name,
            fast_row_limit,
            encoder_node,
            encoder_edge,
            layers,
            ws: MetalWorkspace::default(),
        })
    }

    fn checkpoint(&self, mode: MemoryMode, nodes: usize, edges: usize) -> bool {
        mode == MemoryMode::Checkpoint || nodes + edges > self.fast_row_limit
    }

    pub fn trim_workspace(&mut self) {
        self.ws = MetalWorkspace::default();
    }

    /// `out = RMSNorm(MLP(input))`, optionally caching pre-activations for the backward pass.
    #[allow(clippy::too_many_arguments)]
    fn encode_mlp_norm_fwd(
        ctx: *mut OrbMetalContext,
        cmd: *mut c_void,
        mn: &MetalMlpNorm,
        input: &MetalBuf,
        rows: usize,
        out: &mut MetalBuf,
        scratch_a: &mut MetalBuf,
        scratch_b: &mut MetalBuf,
        cache: Option<&mut MetalMlpNormCache>,
        tmp_norm_in: &mut MetalBuf,
        tmp_inv_rms: &mut MetalBuf,
    ) -> Result<(), OrbError> {
        if rows == 0 {
            return Ok(());
        }
        let n_lin = mn.layers.len();
        assert!(n_lin >= 1);

        let (norm_in, inv_rms, mut pre_acts) = match cache {
            Some(c) => {
                if c.pre_acts.len() < n_lin - 1 {
                    c.pre_acts.resize_with(n_lin - 1, MetalBuf::default);
                }
                (&mut c.norm_in, &mut c.inv_rms, Some(&mut c.pre_acts))
            }
            None => (tmp_norm_in, tmp_inv_rms, None),
        };

        let mut src = input.ptr;
        for (idx, lin) in mn.layers.iter().enumerate() {
            if idx + 1 == n_lin {
                norm_in.ensure_f32(ctx, rows * lin.out_dim)?;
                gemm(
                    ctx,
                    cmd,
                    rows,
                    lin.out_dim,
                    lin.in_dim,
                    src,
                    &lin.weight_t,
                    norm_in.ptr,
                    Epi::Bias(lin.bias.ptr),
                );
            } else {
                let pre = save_target(
                    ctx,
                    pre_acts.as_mut().map(|p| &mut p[idx]),
                    rows * lin.out_dim,
                )?;
                let dst = if idx % 2 == 0 {
                    &mut *scratch_a
                } else {
                    &mut *scratch_b
                };
                dst.ensure_f32(ctx, rows * lin.out_dim)?;
                gemm(
                    ctx,
                    cmd,
                    rows,
                    lin.out_dim,
                    lin.in_dim,
                    src,
                    &lin.weight_t,
                    dst.ptr,
                    Epi::BiasSilu {
                        bias: lin.bias.ptr,
                        pre,
                    },
                );
                src = dst.ptr;
            }
        }

        out.ensure_f32(ctx, rows * mn.norm_dim)?;
        inv_rms.ensure_f32(ctx, rows)?;
        unsafe {
            orb_metal_rms_norm_fwd(
                ctx,
                cmd,
                norm_in.ptr,
                mn.norm_weight.ptr,
                out.ptr,
                inv_rms.ptr,
                rows as u32,
                mn.norm_dim as u32,
                mn.norm_eps,
            );
        }
        Ok(())
    }

    /// Backward of `encode_mlp_norm_fwd` w.r.t. its input (SiLU derivatives fused into GEMMs).
    #[allow(clippy::too_many_arguments)]
    fn encode_mlp_norm_bwd(
        ctx: *mut OrbMetalContext,
        cmd: *mut c_void,
        mn: &MetalMlpNorm,
        cache: &MetalMlpNormCache,
        dy: &MetalBuf,
        rows: usize,
        dx_out: &mut MetalBuf,
        d_norm_tmp: &mut MetalBuf,
        scratch_a: &mut MetalBuf,
        scratch_b: &mut MetalBuf,
    ) -> Result<(), OrbError> {
        if rows == 0 {
            return Ok(());
        }
        let n_lin = mn.layers.len();
        d_norm_tmp.ensure_f32(ctx, rows * mn.norm_dim)?;
        unsafe {
            orb_metal_rms_norm_bwd(
                ctx,
                cmd,
                cache.norm_in.ptr,
                mn.norm_weight.ptr,
                cache.inv_rms.ptr,
                dy.ptr,
                d_norm_tmp.ptr,
                rows as u32,
                mn.norm_dim as u32,
            );
        }

        let mut src = d_norm_tmp.ptr;
        for idx in (0..n_lin).rev() {
            let lin = &mn.layers[idx];
            if idx == 0 {
                dx_out.ensure_f32(ctx, rows * lin.in_dim)?;
                gemm(
                    ctx,
                    cmd,
                    rows,
                    lin.in_dim,
                    lin.out_dim,
                    src,
                    &lin.weight,
                    dx_out.ptr,
                    Epi::Store,
                );
            } else {
                let dst = if idx % 2 == 0 {
                    &mut *scratch_a
                } else {
                    &mut *scratch_b
                };
                dst.ensure_f32(ctx, rows * lin.in_dim)?;
                gemm(
                    ctx,
                    cmd,
                    rows,
                    lin.in_dim,
                    lin.out_dim,
                    src,
                    &lin.weight,
                    dst.ptr,
                    Epi::SiluBwd(cache.pre_acts[idx - 1].ptr),
                );
                src = dst.ptr;
            }
        }
        Ok(())
    }

    /// Split `edge_mlp` forward: `nodes_c (N, D)` + `edges_in (E, D)` -> `out (E, D)`.
    #[allow(clippy::too_many_arguments)]
    fn encode_edge_mlp_fwd(
        ctx: *mut OrbMetalContext,
        cmd: *mut c_void,
        layer: &MetalLayer,
        nodes_c: &MetalBuf,
        edges_in: &MetalBuf,
        senders: &MetalBuf,
        receivers: &MetalBuf,
        n_nodes: usize,
        n_edges: usize,
        projections: &mut NodeProjections,
        reuse_projections: bool,
        scratch_a: &mut MetalBuf,
        scratch_b: &mut MetalBuf,
        out: &mut MetalBuf,
        cache: &mut MetalEdgeMlpCache,
        save_cache: bool,
    ) -> Result<(), OrbError> {
        if n_edges == 0 {
            return Ok(());
        }
        let d = layer.edge_d;
        let h = layer.edge_h;

        let NodeProjections {
            send: p_send,
            recv: p_recv,
        } = projections;
        if !reuse_projections {
            p_send.ensure_f32(ctx, n_nodes * h)?;
            p_recv.ensure_f32(ctx, n_nodes * h)?;
            gemm(
                ctx,
                cmd,
                n_nodes,
                h,
                d,
                nodes_c.ptr,
                &layer.w_send.t,
                p_send.ptr,
                Epi::Store,
            );
            gemm(
                ctx,
                cmd,
                n_nodes,
                h,
                d,
                nodes_c.ptr,
                &layer.w_recv.t,
                p_recv.ptr,
                Epi::Store,
            );
        }

        let n_tail = layer.edge_tail.len();
        assert!(n_tail >= 1);
        if save_cache && cache.tail_pre.len() < n_tail - 1 {
            cache.tail_pre.resize_with(n_tail - 1, MetalBuf::default);
        }

        let pre0 = save_target(ctx, save_cache.then_some(&mut cache.pre0), n_edges * h)?;
        scratch_a.ensure_f32(ctx, n_edges * h)?;
        gemm(
            ctx,
            cmd,
            n_edges,
            h,
            d,
            edges_in.ptr,
            &layer.w_edge.t,
            scratch_a.ptr,
            Epi::EdgeSilu {
                bias: layer.edge_first_bias.ptr,
                pre: pre0,
                senders: senders.ptr,
                receivers: receivers.ptr,
                p_send: p_send.ptr,
                p_recv: p_recv.ptr,
            },
        );

        let mut src = scratch_a.ptr;
        for (idx, lin) in layer.edge_tail.iter().enumerate() {
            if idx + 1 == n_tail {
                cache.norm_in.ensure_f32(ctx, n_edges * lin.out_dim)?;
                gemm(
                    ctx,
                    cmd,
                    n_edges,
                    lin.out_dim,
                    lin.in_dim,
                    src,
                    &lin.weight_t,
                    cache.norm_in.ptr,
                    Epi::Bias(lin.bias.ptr),
                );
            } else {
                let pre = save_target(
                    ctx,
                    save_cache.then(|| &mut cache.tail_pre[idx]),
                    n_edges * lin.out_dim,
                )?;
                let dst = if idx % 2 == 0 {
                    &mut *scratch_b
                } else {
                    &mut *scratch_a
                };
                dst.ensure_f32(ctx, n_edges * lin.out_dim)?;
                gemm(
                    ctx,
                    cmd,
                    n_edges,
                    lin.out_dim,
                    lin.in_dim,
                    src,
                    &lin.weight_t,
                    dst.ptr,
                    Epi::BiasSilu {
                        bias: lin.bias.ptr,
                        pre,
                    },
                );
                src = dst.ptr;
            }
        }

        out.ensure_f32(ctx, n_edges * d)?;
        cache.inv_rms.ensure_f32(ctx, n_edges)?;
        unsafe {
            orb_metal_rms_norm_fwd(
                ctx,
                cmd,
                cache.norm_in.ptr,
                layer.edge_norm_weight.ptr,
                out.ptr,
                cache.inv_rms.ptr,
                n_edges as u32,
                d as u32,
                layer.edge_norm_eps,
            );
        }
        Ok(())
    }

    /// Backward of the split `edge_mlp`: accumulates into `d_edges` and `d_nodes`.
    #[allow(clippy::too_many_arguments)]
    fn encode_edge_mlp_bwd(
        ctx: *mut OrbMetalContext,
        cmd: *mut c_void,
        layer: &MetalLayer,
        cache: &MetalEdgeMlpCache,
        d_updated_edges: &MetalBuf,
        send_ptr: &MetalBuf,
        send_idx: &MetalBuf,
        recv_ptr: &MetalBuf,
        recv_idx: &MetalBuf,
        n_nodes: usize,
        n_edges: usize,
        d_norm_tmp: &mut MetalBuf,
        scratch_a: &mut MetalBuf,
        scratch_b: &mut MetalBuf,
        d_hs: &mut MetalBuf,
        d_hr: &mut MetalBuf,
        d_edges: &mut MetalBuf,
        d_nodes: Option<&mut MetalBuf>,
    ) -> Result<(), OrbError> {
        if n_edges == 0 {
            return Ok(());
        }
        let d = layer.edge_d;
        let h = layer.edge_h;

        d_norm_tmp.ensure_f32(ctx, n_edges * d)?;
        unsafe {
            orb_metal_rms_norm_bwd(
                ctx,
                cmd,
                cache.norm_in.ptr,
                layer.edge_norm_weight.ptr,
                cache.inv_rms.ptr,
                d_updated_edges.ptr,
                d_norm_tmp.ptr,
                n_edges as u32,
                d as u32,
            );
        }

        // Tail backward; every GEMM fuses the SiLU derivative of its input pre-activation,
        // ending with `d_h0 = d(first layer pre-activation)`.
        let mut src = d_norm_tmp.ptr;
        for idx in (0..layer.edge_tail.len()).rev() {
            let lin = &layer.edge_tail[idx];
            let pre = if idx == 0 {
                cache.pre0.ptr
            } else {
                cache.tail_pre[idx - 1].ptr
            };
            let dst = if idx % 2 == 0 {
                &mut *scratch_a
            } else {
                &mut *scratch_b
            };
            dst.ensure_f32(ctx, n_edges * lin.in_dim)?;
            gemm(
                ctx,
                cmd,
                n_edges,
                lin.in_dim,
                lin.out_dim,
                src,
                &lin.weight,
                dst.ptr,
                Epi::SiluBwd(pre),
            );
            src = dst.ptr;
        }
        let d_h0 = src;

        gemm(
            ctx,
            cmd,
            n_edges,
            d,
            h,
            d_h0,
            &layer.w_edge.w,
            d_edges.ptr,
            Epi::Accum,
        );

        // At layer zero the node inputs depend only on species, charge and spin.
        // Only the edge gradient can contribute to the position derivatives.
        let Some(d_nodes) = d_nodes else {
            return Ok(());
        };
        d_hs.ensure_f32(ctx, n_nodes * h)?;
        d_hr.ensure_f32(ctx, n_nodes * h)?;
        unsafe {
            orb_metal_seg_sum_dh0(
                ctx,
                cmd,
                d_h0,
                send_ptr.ptr,
                send_idx.ptr,
                recv_ptr.ptr,
                recv_idx.ptr,
                d_hs.ptr,
                d_hr.ptr,
                n_nodes as u32,
                h as u32,
            );
        }

        gemm(
            ctx,
            cmd,
            n_nodes,
            d,
            h,
            d_hs.ptr,
            &layer.w_send.w,
            d_nodes.ptr,
            Epi::Accum,
        );
        gemm(
            ctx,
            cmd,
            n_nodes,
            d,
            h,
            d_hr.ptr,
            &layer.w_recv.w,
            d_nodes.ptr,
            Epi::Accum,
        );
        Ok(())
    }

    /// Execute encoder + 5 interaction layers in ONE Metal command buffer / compute encoder.
    /// `edge_in` contains either 128 features per edge or the compact basis
    /// (8 cutoff-weighted radial components followed by 16 angular components).
    /// Returns a slice view into the shared unified-memory `nodes` buffer `(n_nodes * d)`.
    #[allow(clippy::too_many_arguments)]
    pub fn run_gnn_forward(
        &mut self,
        node_in: &[f32],
        edge_in: &[f32],
        cutoffs: &[f32],
        senders: &[usize],
        receivers: &[usize],
        cond_biases: &[Option<Vec<f32>>],
        cond_per_node: bool,
        n_nodes: usize,
        n_edges: usize,
        d: usize,
        need_bwd: bool,
        memory_mode: MemoryMode,
    ) -> Result<&[f32], OrbError> {
        // Fail closed before any u32 grid/index arithmetic in MSL shaders.
        let max_dim = self
            .layers
            .iter()
            .map(|l| l.edge_h)
            .max()
            .unwrap_or(1024)
            .max(128)
            .max(3 * d);
        if n_edges
            .max(n_nodes)
            .checked_mul(max_dim)
            .is_none_or(|v| v > u32::MAX as usize)
        {
            return Err(OrbError::Metal(format!(
                "graph batch (n_nodes={n_nodes}, n_edges={n_edges}, max_dim={max_dim}) exceeds Metal 32-bit index limit"
            )));
        }

        let ctx = self.ctx;
        let use_checkpoint = need_bwd && self.checkpoint(memory_mode, n_nodes, n_edges);
        let n_layers = self.layers.len();
        let ws = &mut self.ws;

        // Compare against the actual inputs retained in shared memory. Taking
        // the key invalidates it until the GPU has completed this forward pass.
        let first_bias = cond_biases.first().and_then(Option::as_deref);
        let shape = (n_nodes, first_bias.map_or(0, <[f32]>::len));
        let cacheable =
            !use_checkpoint && memory_mode == MemoryMode::Fast && n_edges > 0 && n_layers > 0;
        let reuse_initial = ws.initial_shape.take() == Some(shape)
            && cacheable
            && ws.node_in.as_f32_slice(n_nodes * d) == node_in
            && first_bias.is_none_or(|b| ws.cond_biases[0].as_f32_slice(b.len()) == b);
        if !reuse_initial {
            ws.node_in.ensure_f32(ctx, n_nodes * d)?;
            ws.node_in
                .as_f32_mut_slice(n_nodes * d)
                .copy_from_slice(node_in);
        }

        let compact = edge_in.len() == n_edges * 24;
        if n_edges > 0 {
            ws.edge_in.ensure_f32(ctx, n_edges * 128)?;
            if compact {
                ws.basis_or_gradient.ensure_f32(
                    ctx,
                    if need_bwd {
                        n_edges * 128
                    } else {
                        edge_in.len()
                    },
                )?;
                ws.basis_or_gradient
                    .as_f32_mut_slice(edge_in.len())
                    .copy_from_slice(edge_in);
            } else {
                ws.edge_in
                    .as_f32_mut_slice(n_edges * 128)
                    .copy_from_slice(edge_in);
            }
            ws.cutoffs.ensure_f32(ctx, n_edges)?;
            ws.cutoffs
                .as_f32_mut_slice(n_edges)
                .copy_from_slice(cutoffs);

            let graph_shape = (n_nodes, n_edges);
            let same_shape = ws.graph_shape.take() == Some(graph_shape);
            ws.senders.ensure_u32(ctx, n_edges)?;
            ws.receivers.ensure_u32(ctx, n_edges)?;
            ws.send_ptr.ensure_u32(ctx, n_nodes + 1)?;
            ws.send_idx.ensure_u32(ctx, n_edges)?;
            ws.recv_ptr.ensure_u32(ctx, n_nodes + 1)?;
            ws.recv_idx.ensure_u32(ctx, n_edges)?;
            update_csr(
                same_shape,
                senders,
                ws.senders.as_u32_mut_slice(n_edges),
                ws.send_ptr.as_u32_mut_slice(n_nodes + 1),
                ws.send_idx.as_u32_mut_slice(n_edges),
            );
            update_csr(
                same_shape,
                receivers,
                ws.receivers.as_u32_mut_slice(n_edges),
                ws.recv_ptr.as_u32_mut_slice(n_nodes + 1),
                ws.recv_idx.as_u32_mut_slice(n_edges),
            );
            ws.graph_shape = Some(graph_shape);
        }

        if ws.cond_biases.len() < n_layers {
            ws.cond_biases.resize_with(n_layers, MetalBuf::default);
        }
        for (l, opt_b) in cond_biases.iter().enumerate() {
            if let Some(b) = opt_b {
                ws.cond_biases[l].ensure_f32(ctx, b.len())?;
                ws.cond_biases[l]
                    .as_f32_mut_slice(b.len())
                    .copy_from_slice(b);
            }
        }

        if need_bwd {
            if use_checkpoint {
                // A growing trajectory can cross the Fast workspace budget.
                // Release the previous mode's layer buffers before switching.
                ws.fast_caches.clear();
                if ws.checkpoints.len() < n_layers {
                    ws.checkpoints
                        .resize_with(n_layers, MetalCheckpointLayer::default);
                }
            } else if ws.fast_caches.len() < n_layers {
                ws.checkpoints.clear();
                ws.recompute_edge_cache = MetalEdgeMlpCache::default();
                ws.fast_caches
                    .resize_with(n_layers, MetalFastLayerCache::default);
            }
        }

        let cmd_guard = CmdGuard::begin(ctx)?;
        let cmd = cmd_guard.ptr;

        if reuse_initial {
            unsafe {
                orb_metal_copy(
                    ctx,
                    cmd,
                    ws.initial_nodes.ptr,
                    ws.nodes.ptr,
                    (n_nodes * d) as u32,
                );
            }
        } else {
            Self::encode_mlp_norm_fwd(
                ctx,
                cmd,
                &self.encoder_node,
                &ws.node_in,
                n_nodes,
                &mut ws.nodes,
                &mut ws.scratch_a,
                &mut ws.scratch_b,
                None,
                &mut ws.enc_node_norm_in,
                &mut ws.enc_node_inv_rms,
            )?;
        }

        if n_edges > 0 {
            if compact {
                unsafe {
                    orb_metal_edge_basis(
                        ctx,
                        cmd,
                        ws.basis_or_gradient.ptr,
                        ws.edge_in.ptr,
                        n_edges as u32,
                    );
                }
            }
            // Backward already needs this dedicated cache in both memory modes.
            // Populate it once here instead of replaying the edge encoder.
            Self::encode_mlp_norm_fwd(
                ctx,
                cmd,
                &self.encoder_edge,
                &ws.edge_in,
                n_edges,
                &mut ws.edges,
                &mut ws.scratch_a,
                &mut ws.scratch_b,
                need_bwd.then_some(&mut ws.enc_edge_cache),
                &mut ws.enc_node_norm_in,
                &mut ws.enc_node_inv_rms,
            )?;
        }

        ws.node_mlp_in.ensure_f32(ctx, n_nodes * 3 * d)?;
        ws.updated_nodes.ensure_f32(ctx, n_nodes * d)?;

        for (layer_idx, layer) in self.layers.iter().enumerate() {
            let reuse = layer_idx == 0 && reuse_initial;
            if !reuse && cond_biases[layer_idx].is_some() {
                unsafe {
                    if cond_per_node {
                        orb_metal_add_inplace(
                            ctx,
                            cmd,
                            ws.nodes.ptr,
                            ws.cond_biases[layer_idx].ptr,
                            (n_nodes * d) as u32,
                        );
                    } else {
                        orb_metal_add_bias(
                            ctx,
                            cmd,
                            ws.nodes.ptr,
                            ws.cond_biases[layer_idx].ptr,
                            n_nodes as u32,
                            d as u32,
                        );
                    }
                }
            }

            if layer_idx == 0 && cacheable && !reuse {
                ws.initial_nodes.ensure_f32(ctx, n_nodes * d)?;
                unsafe {
                    orb_metal_copy(
                        ctx,
                        cmd,
                        ws.nodes.ptr,
                        ws.initial_nodes.ptr,
                        (n_nodes * d) as u32,
                    );
                }
            }

            // The last layer's activations survive in the shared scratch cache
            // until backward starts. Only earlier layers need a replay.
            let last = layer_idx + 1 == n_layers;
            if use_checkpoint && !last {
                let ckpt = &mut ws.checkpoints[layer_idx];
                ckpt.nodes_c.ensure_f32(ctx, n_nodes * d)?;
                unsafe {
                    orb_metal_copy(
                        ctx,
                        cmd,
                        ws.nodes.ptr,
                        ckpt.nodes_c.ptr,
                        (n_nodes * d) as u32,
                    );
                }
                if n_edges > 0 {
                    ckpt.edges_in.ensure_f32(ctx, n_edges * d)?;
                    unsafe {
                        orb_metal_copy(
                            ctx,
                            cmd,
                            ws.edges.ptr,
                            ckpt.edges_in.ptr,
                            (n_edges * d) as u32,
                        );
                    }
                }
            }

            // Per-layer destinations: Fast-mode backward needs every layer's activations.
            let fast = need_bwd && !use_checkpoint;
            let (sig_recv, sig_send, updated_edges, edge_cache, node_cache) = if fast {
                let fc = &mut ws.fast_caches[layer_idx];
                (
                    &mut fc.sig_recv,
                    &mut fc.sig_send,
                    &mut fc.updated_edges,
                    &mut fc.edge_mlp,
                    Some(&mut fc.node_mlp),
                )
            } else if use_checkpoint {
                let ckpt = &mut ws.checkpoints[layer_idx];
                (
                    &mut ckpt.sig_recv,
                    &mut ckpt.sig_send,
                    &mut ws.updated_edges,
                    &mut ws.recompute_edge_cache,
                    Some(&mut ckpt.node_mlp),
                )
            } else {
                (
                    &mut ws.tmp_sig_recv,
                    &mut ws.tmp_sig_send,
                    &mut ws.updated_edges,
                    &mut ws.recompute_edge_cache,
                    None,
                )
            };

            if n_edges > 0 {
                sig_recv.ensure_f32(ctx, n_edges)?;
                sig_send.ensure_f32(ctx, n_edges)?;
                unsafe {
                    orb_metal_attn_fwd(
                        ctx,
                        cmd,
                        ws.edges.ptr,
                        layer.attn_weight.ptr,
                        sig_recv.ptr,
                        sig_send.ptr,
                        layer.attn_bias[0],
                        layer.attn_bias[1],
                        n_edges as u32,
                        d as u32,
                    );
                }
                Self::encode_edge_mlp_fwd(
                    ctx,
                    cmd,
                    layer,
                    &ws.nodes,
                    &ws.edges,
                    &ws.senders,
                    &ws.receivers,
                    n_nodes,
                    n_edges,
                    if layer_idx == 0 && cacheable {
                        &mut ws.initial_projections
                    } else {
                        &mut ws.projections
                    },
                    reuse,
                    &mut ws.scratch_a,
                    &mut ws.scratch_b,
                    updated_edges,
                    edge_cache,
                    fast || (use_checkpoint && last),
                )?;
                unsafe {
                    orb_metal_seg_sum_fwd(
                        ctx,
                        cmd,
                        updated_edges.ptr,
                        sig_send.ptr,
                        sig_recv.ptr,
                        ws.cutoffs.ptr,
                        ws.send_ptr.ptr,
                        ws.send_idx.ptr,
                        ws.recv_ptr.ptr,
                        ws.recv_idx.ptr,
                        ws.nodes.ptr,
                        ws.node_mlp_in.ptr,
                        n_nodes as u32,
                        d as u32,
                    );
                }
            } else {
                unsafe {
                    orb_metal_node_no_edges(
                        ctx,
                        cmd,
                        ws.nodes.ptr,
                        ws.node_mlp_in.ptr,
                        n_nodes as u32,
                        d as u32,
                    );
                }
            }
            Self::encode_mlp_norm_fwd(
                ctx,
                cmd,
                &layer.node_mlp,
                &ws.node_mlp_in,
                n_nodes,
                &mut ws.updated_nodes,
                &mut ws.scratch_a,
                &mut ws.scratch_b,
                node_cache,
                &mut ws.enc_node_norm_in,
                &mut ws.enc_node_inv_rms,
            )?;
            unsafe {
                orb_metal_add_inplace(
                    ctx,
                    cmd,
                    ws.nodes.ptr,
                    ws.updated_nodes.ptr,
                    (n_nodes * d) as u32,
                );
                // The last layer only feeds node features to the prediction heads.
                if n_edges > 0 && !last {
                    orb_metal_add_inplace(
                        ctx,
                        cmd,
                        ws.edges.ptr,
                        updated_edges.ptr,
                        (n_edges * d) as u32,
                    );
                }
            }
        }

        cmd_guard.commit_and_wait("Metal forward command buffer failed")?;
        ws.initial_shape = cacheable.then_some(shape);
        Ok(ws.nodes.as_f32_slice(n_nodes * d))
    }

    /// Execute backward pass through 5 interaction layers + `encoder_edge` in ONE Metal command buffer.
    /// Returns `(d_edge_in, d_cutoffs)` slices directly from unified memory.
    pub fn run_gnn_backward(
        &mut self,
        d_nodes_in: &[f32],
        n_nodes: usize,
        n_edges: usize,
        d: usize,
        memory_mode: MemoryMode,
    ) -> Result<(&[f32], &[f32]), OrbError> {
        let ctx = self.ctx;
        let use_checkpoint = self.checkpoint(memory_mode, n_nodes, n_edges);
        let ws = &mut self.ws;

        if n_edges == 0 {
            return Ok((&[], &[]));
        }

        ws.d_nodes.ensure_f32(ctx, n_nodes * d)?;
        ws.d_nodes
            .as_f32_mut_slice(n_nodes * d)
            .copy_from_slice(d_nodes_in);

        ws.d_edges.ensure_f32(ctx, n_edges * d)?;
        ws.d_cutoffs.ensure_f32(ctx, n_edges)?;
        ws.d_recv_agg.ensure_f32(ctx, n_nodes * d)?;
        ws.d_sent_agg.ensure_f32(ctx, n_nodes * d)?;
        ws.d_updated_edges.ensure_f32(ctx, n_edges * d)?;

        let cmd_guard = CmdGuard::begin(ctx)?;
        let cmd = cmd_guard.ptr;

        unsafe {
            orb_metal_fill_zero(ctx, cmd, ws.d_edges.ptr, (n_edges * d) as u32);
            orb_metal_fill_zero(ctx, cmd, ws.d_cutoffs.ptr, n_edges as u32);
        }

        for (layer_idx, layer) in self.layers.iter().enumerate().rev() {
            let node_cache = if use_checkpoint {
                &ws.checkpoints[layer_idx].node_mlp
            } else {
                &ws.fast_caches[layer_idx].node_mlp
            };
            Self::encode_mlp_norm_bwd(
                ctx,
                cmd,
                &layer.node_mlp,
                node_cache,
                &ws.d_nodes,
                n_nodes,
                &mut ws.d_node_mlp_in,
                &mut ws.d_norm_tmp,
                &mut ws.scratch_a,
                &mut ws.scratch_b,
            )?;
            if use_checkpoint && layer_idx + 1 < self.layers.len() {
                let ckpt = &ws.checkpoints[layer_idx];
                Self::encode_edge_mlp_fwd(
                    ctx,
                    cmd,
                    layer,
                    &ckpt.nodes_c,
                    &ckpt.edges_in,
                    &ws.senders,
                    &ws.receivers,
                    n_nodes,
                    n_edges,
                    &mut ws.projections,
                    false,
                    &mut ws.scratch_a,
                    &mut ws.scratch_b,
                    &mut ws.updated_edges,
                    &mut ws.recompute_edge_cache,
                    true,
                )?;
            }

            unsafe {
                orb_metal_node_split3(
                    ctx,
                    cmd,
                    ws.d_node_mlp_in.ptr,
                    ws.d_nodes.ptr,
                    ws.d_recv_agg.ptr,
                    ws.d_sent_agg.ptr,
                    n_nodes as u32,
                    d as u32,
                );
            }

            let (ue_ptr, sr_ptr, ss_ptr, edge_cache) = if use_checkpoint {
                let ckpt = &ws.checkpoints[layer_idx];
                (
                    ws.updated_edges.ptr,
                    ckpt.sig_recv.ptr,
                    ckpt.sig_send.ptr,
                    &ws.recompute_edge_cache,
                )
            } else {
                let fc = &ws.fast_caches[layer_idx];
                (
                    fc.updated_edges.ptr,
                    fc.sig_recv.ptr,
                    fc.sig_send.ptr,
                    &fc.edge_mlp,
                )
            };
            unsafe {
                orb_metal_seg_sum_bwd_attn(
                    ctx,
                    cmd,
                    ws.d_edges.ptr,
                    ue_ptr,
                    ws.d_recv_agg.ptr,
                    ws.d_sent_agg.ptr,
                    ws.senders.ptr,
                    ws.receivers.ptr,
                    sr_ptr,
                    ss_ptr,
                    ws.cutoffs.ptr,
                    ws.d_updated_edges.ptr,
                    ws.d_cutoffs.ptr,
                    layer.attn_weight.ptr,
                    n_edges as u32,
                    d as u32,
                );
            }

            Self::encode_edge_mlp_bwd(
                ctx,
                cmd,
                layer,
                edge_cache,
                &ws.d_updated_edges,
                &ws.send_ptr,
                &ws.send_idx,
                &ws.recv_ptr,
                &ws.recv_idx,
                n_nodes,
                n_edges,
                &mut ws.d_norm_tmp,
                &mut ws.scratch_a,
                &mut ws.scratch_b,
                &mut ws.d_hs,
                &mut ws.d_hr,
                &mut ws.d_edges,
                (layer_idx != 0).then_some(&mut ws.d_nodes),
            )?;
        }

        Self::encode_mlp_norm_bwd(
            ctx,
            cmd,
            &self.encoder_edge,
            &ws.enc_edge_cache,
            &ws.d_edges,
            n_edges,
            &mut ws.basis_or_gradient,
            &mut ws.d_norm_tmp,
            &mut ws.scratch_a,
            &mut ws.scratch_b,
        )?;

        cmd_guard.commit_and_wait("Metal backward command buffer failed")?;
        Ok((
            ws.basis_or_gradient.as_f32_slice(n_edges * 128),
            ws.d_cutoffs.as_f32_slice(n_edges),
        ))
    }
}

#[cfg(all(test, target_arch = "aarch64"))]
mod tests {
    use super::*;

    #[test]
    fn cached_csr_handles_reordered_edges_and_duplicate_receivers() {
        let mut resident = [0; 6];
        let mut offsets = [0; 5];
        let mut indices = [0; 6];
        let old = [2, 1, 2, 1, 3, 2];
        let new = [1, 2, 1, 2, 2, 3];
        for (i, nodes) in [old, old, new, new].into_iter().enumerate() {
            update_csr(i > 0, &nodes, &mut resident, &mut offsets, &mut indices);
            assert_eq!(resident, nodes.map(|n| n as u32));
            assert_eq!(offsets, [0, 0, 2, 5, 6]);
            assert_eq!(
                indices,
                if i < 2 {
                    [1, 3, 0, 2, 5, 4]
                } else {
                    [0, 2, 1, 3, 4, 5]
                }
            );
        }
        let mut expanded = [0; 6];
        update_csr(false, &new, &mut resident, &mut expanded, &mut indices);
        assert_eq!(expanded, [0, 0, 2, 5, 6, 6]);
    }

    #[test]
    fn metal_edge_basis_matches_outer_product() {
        let ctx = unsafe { orb_metal_create() };
        if ctx.is_null() {
            return;
        }
        // Eleven edges exercise a partial threadgroup.
        let basis: Vec<_> = (0..11 * 24).map(|i| (i as f32 - 50.) / 37.).collect();
        let input = MetalBuf::from_f32(ctx, &basis);
        let mut output = MetalBuf::default();
        output.ensure_f32(ctx, 11 * 128).unwrap();
        let cmd = CmdGuard::begin(ctx).unwrap();
        unsafe { orb_metal_edge_basis(ctx, cmd.ptr, input.ptr, output.ptr, 11) };
        cmd.commit_and_wait("edge basis failed").unwrap();
        for (i, &value) in output.as_f32_slice(11 * 128).iter().enumerate() {
            let start = (i / 128) * 24;
            assert_eq!(value, basis[start + i / 16 % 8] * basis[start + 8 + i % 16]);
        }
        unsafe { orb_metal_destroy(ctx) };
    }

    #[test]
    fn metal_gemm_matches_both_weight_orientations() {
        let ctx = unsafe { orb_metal_create() };
        if ctx.is_null() {
            // A headless Mac may have no Metal device.
            return;
        }
        // Tiny direct tiles, a partially occupied tile, and guarded kernels
        // with both packed and non-aligned weights. Integer sums are exact.
        for (m, n, k) in [
            (3, 128, 256),
            (13, 128, 256),
            (9, 40, 24),
            (5, 19, 13),
            // 14 row tiles exercise both reordered groups and a partial tail.
            (417, 1024, 16),
        ] {
            let w: Vec<_> = (0..n * k).map(|i| (i % 17) as f32 - 8.0).collect();
            let weight = upload_weight(ctx, &w, n, k, false);
            for (matrix, cols, inner, transposed) in
                [(&weight.t, n, k, true), (&weight.w, k, n, false)]
            {
                let mut a = MetalBuf::default();
                a.ensure_f32(ctx, m * inner).unwrap();
                for (i, x) in a.as_f32_mut_slice(m * inner).iter_mut().enumerate() {
                    *x = (i % 11) as f32 - 5.0;
                }
                let mut c = MetalBuf::default();
                c.ensure_f32(ctx, m * cols).unwrap();
                let cmd = CmdGuard::begin(ctx).unwrap();
                gemm(
                    ctx,
                    cmd.ptr,
                    m,
                    cols,
                    inner,
                    a.ptr,
                    matrix,
                    c.ptr,
                    Epi::Store,
                );
                cmd.commit_and_wait("test GEMM failed").unwrap();
                let input = a.as_f32_slice(m * inner);
                let output = c.as_f32_slice(m * cols);
                for row in 0..m {
                    for col in 0..cols {
                        let expected: f32 = (0..inner)
                            .map(|i| {
                                let index = if transposed { col * k + i } else { i * k + col };
                                input[row * inner + i] * w[index]
                            })
                            .sum();
                        assert_eq!(output[row * cols + col], expected);
                    }
                }
            }
        }
        unsafe { orb_metal_destroy(ctx) };
    }

    #[test]
    fn edge_gradient_sums_preserve_channel_order_and_empty_rows() {
        let ctx = unsafe { orb_metal_create() };
        if ctx.is_null() {
            return;
        }
        let indices = |values: &[u32]| {
            let mut buf = MetalBuf::default();
            buf.ensure_u32(ctx, values.len()).unwrap();
            buf.as_u32_mut_slice(values.len()).copy_from_slice(values);
            buf
        };
        let sp = indices(&[0, 2, 2, 3]);
        let si = indices(&[0, 1, 2]);
        let rp = indices(&[0, 0, 2, 3]);
        let ri = indices(&[2, 0, 1]);
        for width in [7, 12, 1024] {
            let values: Vec<_> = (0..3 * width).map(|i| i as f32).collect();
            let input = MetalBuf::from_f32(ctx, &values);
            let mut sent = MetalBuf::default();
            let mut received = MetalBuf::default();
            sent.ensure_f32(ctx, values.len()).unwrap();
            received.ensure_f32(ctx, values.len()).unwrap();
            let cmd = CmdGuard::begin(ctx).unwrap();
            unsafe {
                orb_metal_seg_sum_dh0(
                    ctx,
                    cmd.ptr,
                    input.ptr,
                    sp.ptr,
                    si.ptr,
                    rp.ptr,
                    ri.ptr,
                    sent.ptr,
                    received.ptr,
                    3,
                    width as u32,
                );
            }
            cmd.commit_and_wait("edge gradient sums failed").unwrap();
            let s = sent.as_f32_slice(values.len());
            let r = received.as_f32_slice(values.len());
            for j in 0..width {
                let [a, b, c] = [values[j], values[width + j], values[2 * width + j]];
                assert_eq!([s[j], s[width + j], s[2 * width + j]], [a + b, 0., c]);
                assert_eq!([r[j], r[width + j], r[2 * width + j]], [0., c + a, b]);
            }
        }
        unsafe { orb_metal_destroy(ctx) };
    }
}
