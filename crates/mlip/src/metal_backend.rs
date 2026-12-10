//! Native Apple Metal + MetalPerformanceShaders (MPS) GNN backend for `orb-rs`.
//!
//! Runs the entire OrbMol encoder + 5 interaction layers forward in ONE `MTLCommandBuffer`
//! and (for conservative models) the entire backward pass in ONE `MTLCommandBuffer`, over
//! Apple Silicon unified shared memory with zero atomics and optional FP16 tensor cores.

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
    ) -> *mut c_void;
    fn orb_metal_buf_contents(buf_ptr: *mut c_void) -> *mut c_void;
    fn orb_metal_buf_free(buf_ptr: *mut c_void);

    fn orb_metal_cmd_begin(ctx: *mut OrbMetalContext) -> *mut c_void;
    fn orb_metal_cmd_commit_and_wait(cmd_ptr: *mut c_void) -> c_int;

    fn orb_metal_gemm(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        trans_a: c_int,
        trans_b: c_int,
        m: u32,
        n: u32,
        k: u32,
        a_buf_ptr: *mut c_void,
        a_f16: c_int,
        b_buf_ptr: *mut c_void,
        b_f16: c_int,
        c_buf_ptr: *mut c_void,
        beta: f64,
    );

    fn orb_metal_f32_to_f16(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        src_ptr: *mut c_void,
        dst_ptr: *mut c_void,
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
    fn orb_metal_bias_silu_save(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        buf_ptr: *mut c_void,
        bias_ptr: *mut c_void,
        pre_ptr: *mut c_void,
        rows: u32,
        dim: u32,
        save_pre: u32,
    );
    fn orb_metal_split_edge_add_silu(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        h0_ptr: *mut c_void,
        bias_ptr: *mut c_void,
        p_send_ptr: *mut c_void,
        p_recv_ptr: *mut c_void,
        senders_ptr: *mut c_void,
        receivers_ptr: *mut c_void,
        pre0_ptr: *mut c_void,
        n_edges: u32,
        h: u32,
        save_pre: u32,
    );
    fn orb_metal_silu_bwd(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        dx_ptr: *mut c_void,
        pre_ptr: *mut c_void,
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
    fn orb_metal_attn_sigmoid(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        logits_ptr: *mut c_void,
        sig_recv_ptr: *mut c_void,
        sig_send_ptr: *mut c_void,
        bias_recv: f32,
        bias_send: f32,
        n_edges: u32,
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
        sent_agg_ptr: *mut c_void,
        recv_agg_ptr: *mut c_void,
        n_nodes: u32,
        d: u32,
    );
    fn orb_metal_node_concat3(
        ctx: *mut OrbMetalContext,
        cmd_ptr: *mut c_void,
        nodes_ptr: *mut c_void,
        recv_agg_ptr: *mut c_void,
        sent_agg_ptr: *mut c_void,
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
        d_attn_logits_ptr: *mut c_void,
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
    fn orb_metal_copy_buf(
        cmd_ptr: *mut c_void,
        src_ptr: *mut c_void,
        dst_ptr: *mut c_void,
        byte_len: usize,
    );
    fn orb_metal_fill_zero(cmd_ptr: *mut c_void, dst_ptr: *mut c_void, byte_len: usize);
}

struct MetalBuf {
    ptr: *mut c_void,
    byte_cap: usize,
}

impl Default for MetalBuf {
    fn default() -> Self {
        Self {
            ptr: std::ptr::null_mut(),
            byte_cap: 0,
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
        }
    }

    fn from_f32_as_f16(ctx: *mut OrbMetalContext, data: &[f32]) -> Self {
        let byte_len = data.len() * 2;
        let ptr = unsafe { orb_metal_buf_from_f32_as_f16(ctx, data.as_ptr(), data.len()) };
        assert!(!ptr.is_null(), "Metal FP16 buffer allocation failed");
        Self {
            ptr,
            byte_cap: byte_len.max(16),
        }
    }

    fn ensure_bytes(&mut self, ctx: *mut OrbMetalContext, byte_len: usize) -> Result<(), OrbError> {
        let need = byte_len.max(16);
        if self.ptr.is_null() || self.byte_cap < need {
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
        let bytes = count
            .checked_mul(4)
            .ok_or_else(|| OrbError::Metal("u32 buffer size overflow".into()))?;
        self.ensure_bytes(ctx, bytes)
    }

    #[inline]
    fn ensure_f16(&mut self, ctx: *mut OrbMetalContext, count: usize) -> Result<(), OrbError> {
        let bytes = count
            .checked_mul(2)
            .ok_or_else(|| OrbError::Metal("f16 buffer size overflow".into()))?;
        self.ensure_bytes(ctx, bytes)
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
    weight: MetalBuf,
    bias: MetalBuf,
}

struct MetalMlpNorm {
    layers: Vec<MetalLinear>,
    norm_weight: MetalBuf,
    norm_dim: usize,
    norm_eps: f32,
}

struct MetalLayer {
    edge_h: usize,
    edge_d: usize,
    w_edge: MetalBuf,
    w_send: MetalBuf,
    w_recv: MetalBuf,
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
struct MetalWorkspace {
    // Shared CPU/GPU inputs
    node_in: MetalBuf,
    edge_in: MetalBuf,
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
    attn_logits: MetalBuf,
    tmp_sig_recv: MetalBuf,
    tmp_sig_send: MetalBuf,
    p_send: MetalBuf,
    p_recv: MetalBuf,
    updated_edges: MetalBuf,
    updated_nodes: MetalBuf,
    sent_agg: MetalBuf,
    recv_agg: MetalBuf,
    node_mlp_in: MetalBuf,
    scratch_a: MetalBuf,
    scratch_b: MetalBuf,
    act_f16: MetalBuf,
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
    d_attn_logits: MetalBuf,
    d_hs: MetalBuf,
    d_hr: MetalBuf,
    d_edge_in: MetalBuf,

    // Per-layer caches
    fast_caches: Vec<MetalFastLayerCache>,
    checkpoints: Vec<MetalCheckpointLayer>,
}

pub struct MetalRunner {
    ctx: *mut OrbMetalContext,
    pub use_fp16: bool,
    pub device_name: String,
    encoder_node: MetalMlpNorm,
    encoder_edge: MetalMlpNorm,
    layers: Vec<MetalLayer>,
    ws: MetalWorkspace,
}

// SAFETY: Metal devices, command queues, and MTLBuffers are thread-safe in Apple's Metal API,
// and `MetalRunner` is exclusively accessed under a `Mutex` inside `OrbModel`.
unsafe impl Send for MetalRunner {}

struct CmdGuard {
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
        Ok(Self { ptr })
    }

    fn commit_and_wait(mut self, err_msg: &'static str) -> Result<(), OrbError> {
        let p = self.ptr;
        self.ptr = std::ptr::null_mut();
        let rc = unsafe { orb_metal_cmd_commit_and_wait(p) };
        if rc != 0 {
            return Err(OrbError::Metal(err_msg.into()));
        }
        Ok(())
    }
}

impl Drop for CmdGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // Release an uncommitted command buffer cleanly on early error return.
            unsafe { orb_metal_buf_free(self.ptr) };
            self.ptr = std::ptr::null_mut();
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

fn upload_weight(ctx: *mut OrbMetalContext, data: &[f32], use_fp16: bool) -> MetalBuf {
    if use_fp16 {
        MetalBuf::from_f32_as_f16(ctx, data)
    } else {
        MetalBuf::from_f32(ctx, data)
    }
}

fn upload_linear(ctx: *mut OrbMetalContext, l: &LinearLayer, use_fp16: bool) -> MetalLinear {
    MetalLinear {
        in_dim: l.in_dim,
        out_dim: l.out_dim,
        weight: upload_weight(ctx, l.weight.as_slice(), use_fp16),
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
    MetalLayer {
        edge_h: layer.edge_first.out_dim,
        edge_d: layer.edge_first.latent_dim,
        w_edge: upload_weight(ctx, &layer.edge_first.w_edge, use_fp16),
        w_send: upload_weight(ctx, &layer.edge_first.w_send, use_fp16),
        w_recv: upload_weight(ctx, &layer.edge_first.w_recv, use_fp16),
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

/// Build sender & receiver CSR index arrays on CPU (`<0.05 ms`).
fn build_csr(
    n_nodes: usize,
    senders: &[usize],
    receivers: &[usize],
    send_ptr: &mut [u32],
    send_idx: &mut [u32],
    recv_ptr: &mut [u32],
    recv_idx: &mut [u32],
) {
    send_ptr.fill(0);
    recv_ptr.fill(0);
    for &s in senders {
        send_ptr[s + 1] += 1;
    }
    for &r in receivers {
        recv_ptr[r + 1] += 1;
    }
    for i in 0..n_nodes {
        send_ptr[i + 1] += send_ptr[i];
        recv_ptr[i + 1] += recv_ptr[i];
    }
    let mut s_cur = send_ptr[..n_nodes].to_vec();
    let mut r_cur = recv_ptr[..n_nodes].to_vec();
    for (e, (&s, &r)) in senders.iter().zip(receivers.iter()).enumerate() {
        let eu = e as u32;
        send_idx[s_cur[s] as usize] = eu;
        s_cur[s] += 1;
        recv_idx[r_cur[r] as usize] = eu;
        r_cur[r] += 1;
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
        let layers = weights
            .gnn_stacks
            .iter()
            .map(|l| upload_layer(ctx, l, use_fp16))
            .collect();

        Ok(Self {
            ctx,
            use_fp16,
            device_name,
            encoder_node,
            encoder_edge,
            layers,
            ws: MetalWorkspace::default(),
        })
    }

    pub fn trim_workspace(&mut self) {
        self.ws = MetalWorkspace::default();
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn encode_gemm(
        ctx: *mut OrbMetalContext,
        cmd: *mut c_void,
        use_fp16: bool,
        act_f16: &mut MetalBuf,
        trans_b: bool,
        m: usize,
        n: usize,
        k: usize,
        a_buf: &MetalBuf,
        b_buf: &MetalBuf,
        c_buf: &MetalBuf,
        beta: f64,
    ) -> Result<(), OrbError> {
        if m == 0 || n == 0 || k == 0 {
            return Ok(());
        }
        if use_fp16 {
            let a_len = m * k;
            act_f16.ensure_f16(ctx, a_len)?;
            unsafe {
                orb_metal_f32_to_f16(ctx, cmd, a_buf.ptr, act_f16.ptr, a_len as u32);
                orb_metal_gemm(
                    ctx,
                    cmd,
                    0,
                    i32::from(trans_b),
                    m as u32,
                    n as u32,
                    k as u32,
                    act_f16.ptr,
                    1,
                    b_buf.ptr,
                    1,
                    c_buf.ptr,
                    beta,
                );
            }
        } else {
            unsafe {
                orb_metal_gemm(
                    ctx,
                    cmd,
                    0,
                    i32::from(trans_b),
                    m as u32,
                    n as u32,
                    k as u32,
                    a_buf.ptr,
                    0,
                    b_buf.ptr,
                    0,
                    c_buf.ptr,
                    beta,
                );
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_mlp_norm_fwd(
        ctx: *mut OrbMetalContext,
        cmd: *mut c_void,
        use_fp16: bool,
        mn: &MetalMlpNorm,
        input: &MetalBuf,
        rows: usize,
        out: &mut MetalBuf,
        scratch_a: &mut MetalBuf,
        scratch_b: &mut MetalBuf,
        act_f16: &mut MetalBuf,
        cache: Option<&mut MetalMlpNormCache>,
        tmp_norm_in: &mut MetalBuf,
        tmp_inv_rms: &mut MetalBuf,
    ) -> Result<(), OrbError> {
        if rows == 0 {
            return Ok(());
        }
        let n_lin = mn.layers.len();
        assert!(n_lin >= 1);

        let (norm_in_buf, inv_rms_buf, mut pre_acts_opt) = match cache {
            Some(c) => {
                if c.pre_acts.len() < n_lin.saturating_sub(1) {
                    c.pre_acts
                        .resize_with(n_lin.saturating_sub(1), MetalBuf::default);
                }
                (&mut c.norm_in, &mut c.inv_rms, Some(&mut c.pre_acts))
            }
            None => (tmp_norm_in, tmp_inv_rms, None),
        };

        let mut cur_src: u8 = 0;
        for (idx, lin) in mn.layers.iter().enumerate() {
            let is_last = idx + 1 == n_lin;
            let src_ptr: *const MetalBuf = match cur_src {
                0 => input,
                1 => scratch_a,
                _ => scratch_b,
            };
            if is_last {
                norm_in_buf.ensure_f32(ctx, rows * lin.out_dim)?;
                Self::encode_gemm(
                    ctx,
                    cmd,
                    use_fp16,
                    act_f16,
                    true,
                    rows,
                    lin.out_dim,
                    lin.in_dim,
                    unsafe { &*src_ptr },
                    &lin.weight,
                    norm_in_buf,
                    0.0,
                )?;
                unsafe {
                    orb_metal_add_bias(
                        ctx,
                        cmd,
                        norm_in_buf.ptr,
                        lin.bias.ptr,
                        rows as u32,
                        lin.out_dim as u32,
                    );
                }
            } else {
                let dst_is_a = cur_src != 1;
                let dst_buf = if dst_is_a {
                    &mut *scratch_a
                } else {
                    &mut *scratch_b
                };
                dst_buf.ensure_f32(ctx, rows * lin.out_dim)?;
                Self::encode_gemm(
                    ctx,
                    cmd,
                    use_fp16,
                    act_f16,
                    true,
                    rows,
                    lin.out_dim,
                    lin.in_dim,
                    unsafe { &*src_ptr },
                    &lin.weight,
                    dst_buf,
                    0.0,
                )?;
                let (pre_ptr, save_flag) = if let Some(ref mut pres) = pre_acts_opt {
                    pres[idx].ensure_f32(ctx, rows * lin.out_dim)?;
                    (pres[idx].ptr, 1u32)
                } else {
                    (std::ptr::null_mut(), 0u32)
                };
                unsafe {
                    orb_metal_bias_silu_save(
                        ctx,
                        cmd,
                        dst_buf.ptr,
                        lin.bias.ptr,
                        pre_ptr,
                        rows as u32,
                        lin.out_dim as u32,
                        save_flag,
                    );
                }
                cur_src = if dst_is_a { 1 } else { 2 };
            }
        }

        out.ensure_f32(ctx, rows * mn.norm_dim)?;
        inv_rms_buf.ensure_f32(ctx, rows)?;
        unsafe {
            orb_metal_rms_norm_fwd(
                ctx,
                cmd,
                norm_in_buf.ptr,
                mn.norm_weight.ptr,
                out.ptr,
                inv_rms_buf.ptr,
                rows as u32,
                mn.norm_dim as u32,
                mn.norm_eps,
            );
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_mlp_norm_bwd(
        ctx: *mut OrbMetalContext,
        cmd: *mut c_void,
        use_fp16: bool,
        mn: &MetalMlpNorm,
        cache: &MetalMlpNormCache,
        dy: &MetalBuf,
        rows: usize,
        dx_out: &mut MetalBuf,
        d_norm_tmp: &mut MetalBuf,
        scratch_a: &mut MetalBuf,
        scratch_b: &mut MetalBuf,
        act_f16: &mut MetalBuf,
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

        if n_lin == 1 {
            let lin = &mn.layers[0];
            dx_out.ensure_f32(ctx, rows * lin.in_dim)?;
            Self::encode_gemm(
                ctx,
                cmd,
                use_fp16,
                act_f16,
                false,
                rows,
                lin.in_dim,
                lin.out_dim,
                d_norm_tmp,
                &lin.weight,
                dx_out,
                0.0,
            )?;
            return Ok(());
        }

        let last = &mn.layers[n_lin - 1];
        scratch_a.ensure_f32(ctx, rows * last.in_dim)?;
        Self::encode_gemm(
            ctx,
            cmd,
            use_fp16,
            act_f16,
            false,
            rows,
            last.in_dim,
            last.out_dim,
            d_norm_tmp,
            &last.weight,
            scratch_a,
            0.0,
        )?;
        unsafe {
            orb_metal_silu_bwd(
                ctx,
                cmd,
                scratch_a.ptr,
                cache.pre_acts[n_lin - 2].ptr,
                (rows * last.in_dim) as u32,
            );
        }

        let mut cur_is_a = true;
        for idx in (0..(n_lin - 1)).rev() {
            let lin = &mn.layers[idx];
            if idx == 0 {
                dx_out.ensure_f32(ctx, rows * lin.in_dim)?;
                let src = if cur_is_a { &*scratch_a } else { &*scratch_b };
                Self::encode_gemm(
                    ctx,
                    cmd,
                    use_fp16,
                    act_f16,
                    false,
                    rows,
                    lin.in_dim,
                    lin.out_dim,
                    src,
                    &lin.weight,
                    dx_out,
                    0.0,
                )?;
            } else if cur_is_a {
                scratch_b.ensure_f32(ctx, rows * lin.in_dim)?;
                Self::encode_gemm(
                    ctx,
                    cmd,
                    use_fp16,
                    act_f16,
                    false,
                    rows,
                    lin.in_dim,
                    lin.out_dim,
                    scratch_a,
                    &lin.weight,
                    scratch_b,
                    0.0,
                )?;
                unsafe {
                    orb_metal_silu_bwd(
                        ctx,
                        cmd,
                        scratch_b.ptr,
                        cache.pre_acts[idx - 1].ptr,
                        (rows * lin.in_dim) as u32,
                    );
                }
                cur_is_a = false;
            } else {
                scratch_a.ensure_f32(ctx, rows * lin.in_dim)?;
                Self::encode_gemm(
                    ctx,
                    cmd,
                    use_fp16,
                    act_f16,
                    false,
                    rows,
                    lin.in_dim,
                    lin.out_dim,
                    scratch_b,
                    &lin.weight,
                    scratch_a,
                    0.0,
                )?;
                unsafe {
                    orb_metal_silu_bwd(
                        ctx,
                        cmd,
                        scratch_a.ptr,
                        cache.pre_acts[idx - 1].ptr,
                        (rows * lin.in_dim) as u32,
                    );
                }
                cur_is_a = true;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_edge_mlp_fwd(
        ctx: *mut OrbMetalContext,
        cmd: *mut c_void,
        use_fp16: bool,
        layer: &MetalLayer,
        nodes_c: &MetalBuf,
        edges_in: &MetalBuf,
        senders: &MetalBuf,
        receivers: &MetalBuf,
        n_nodes: usize,
        n_edges: usize,
        p_send: &mut MetalBuf,
        p_recv: &mut MetalBuf,
        scratch_a: &mut MetalBuf,
        scratch_b: &mut MetalBuf,
        act_f16: &mut MetalBuf,
        out: &mut MetalBuf,
        cache: &mut MetalEdgeMlpCache,
        save_cache: bool,
    ) -> Result<(), OrbError> {
        if n_edges == 0 {
            return Ok(());
        }
        let d = layer.edge_d;
        let h = layer.edge_h;

        p_send.ensure_f32(ctx, n_nodes * h)?;
        p_recv.ensure_f32(ctx, n_nodes * h)?;
        Self::encode_gemm(
            ctx,
            cmd,
            use_fp16,
            act_f16,
            true,
            n_nodes,
            h,
            d,
            nodes_c,
            &layer.w_send,
            p_send,
            0.0,
        )?;
        Self::encode_gemm(
            ctx,
            cmd,
            use_fp16,
            act_f16,
            true,
            n_nodes,
            h,
            d,
            nodes_c,
            &layer.w_recv,
            p_recv,
            0.0,
        )?;

        scratch_a.ensure_f32(ctx, n_edges * h)?;
        Self::encode_gemm(
            ctx,
            cmd,
            use_fp16,
            act_f16,
            true,
            n_edges,
            h,
            d,
            edges_in,
            &layer.w_edge,
            scratch_a,
            0.0,
        )?;

        let (pre0_ptr, save_flag) = if save_cache {
            cache.pre0.ensure_f32(ctx, n_edges * h)?;
            (cache.pre0.ptr, 1u32)
        } else {
            (std::ptr::null_mut(), 0u32)
        };
        unsafe {
            orb_metal_split_edge_add_silu(
                ctx,
                cmd,
                scratch_a.ptr,
                layer.edge_first_bias.ptr,
                p_send.ptr,
                p_recv.ptr,
                senders.ptr,
                receivers.ptr,
                pre0_ptr,
                n_edges as u32,
                h as u32,
                save_flag,
            );
        }

        let n_tail = layer.edge_tail.len();
        assert!(n_tail >= 1);
        if save_cache && cache.tail_pre.len() < n_tail - 1 {
            cache.tail_pre.resize_with(n_tail - 1, MetalBuf::default);
        }

        let mut cur_is_a = true;
        for (idx, lin) in layer.edge_tail.iter().enumerate() {
            let is_last = idx + 1 == n_tail;
            if is_last {
                cache.norm_in.ensure_f32(ctx, n_edges * lin.out_dim)?;
                let src = if cur_is_a { &*scratch_a } else { &*scratch_b };
                Self::encode_gemm(
                    ctx,
                    cmd,
                    use_fp16,
                    act_f16,
                    true,
                    n_edges,
                    lin.out_dim,
                    lin.in_dim,
                    src,
                    &lin.weight,
                    &cache.norm_in,
                    0.0,
                )?;
                unsafe {
                    orb_metal_add_bias(
                        ctx,
                        cmd,
                        cache.norm_in.ptr,
                        lin.bias.ptr,
                        n_edges as u32,
                        lin.out_dim as u32,
                    );
                }
            } else if cur_is_a {
                scratch_b.ensure_f32(ctx, n_edges * lin.out_dim)?;
                Self::encode_gemm(
                    ctx,
                    cmd,
                    use_fp16,
                    act_f16,
                    true,
                    n_edges,
                    lin.out_dim,
                    lin.in_dim,
                    scratch_a,
                    &lin.weight,
                    scratch_b,
                    0.0,
                )?;
                let (pre_ptr, sf) = if save_cache {
                    cache.tail_pre[idx].ensure_f32(ctx, n_edges * lin.out_dim)?;
                    (cache.tail_pre[idx].ptr, 1u32)
                } else {
                    (std::ptr::null_mut(), 0u32)
                };
                unsafe {
                    orb_metal_bias_silu_save(
                        ctx,
                        cmd,
                        scratch_b.ptr,
                        lin.bias.ptr,
                        pre_ptr,
                        n_edges as u32,
                        lin.out_dim as u32,
                        sf,
                    );
                }
                cur_is_a = false;
            } else {
                scratch_a.ensure_f32(ctx, n_edges * lin.out_dim)?;
                Self::encode_gemm(
                    ctx,
                    cmd,
                    use_fp16,
                    act_f16,
                    true,
                    n_edges,
                    lin.out_dim,
                    lin.in_dim,
                    scratch_b,
                    &lin.weight,
                    scratch_a,
                    0.0,
                )?;
                let (pre_ptr, sf) = if save_cache {
                    cache.tail_pre[idx].ensure_f32(ctx, n_edges * lin.out_dim)?;
                    (cache.tail_pre[idx].ptr, 1u32)
                } else {
                    (std::ptr::null_mut(), 0u32)
                };
                unsafe {
                    orb_metal_bias_silu_save(
                        ctx,
                        cmd,
                        scratch_a.ptr,
                        lin.bias.ptr,
                        pre_ptr,
                        n_edges as u32,
                        lin.out_dim as u32,
                        sf,
                    );
                }
                cur_is_a = true;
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

    #[allow(clippy::too_many_arguments)]
    fn encode_edge_mlp_bwd(
        ctx: *mut OrbMetalContext,
        cmd: *mut c_void,
        use_fp16: bool,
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
        act_f16: &mut MetalBuf,
        d_hs: &mut MetalBuf,
        d_hr: &mut MetalBuf,
        d_edges: &mut MetalBuf,
        d_nodes: &mut MetalBuf,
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

        let n_tail = layer.edge_tail.len();
        let dh0_is_a: bool = if n_tail == 1 {
            let lin = &layer.edge_tail[0];
            scratch_a.ensure_f32(ctx, n_edges * h)?;
            Self::encode_gemm(
                ctx,
                cmd,
                use_fp16,
                act_f16,
                false,
                n_edges,
                lin.in_dim,
                lin.out_dim,
                d_norm_tmp,
                &lin.weight,
                scratch_a,
                0.0,
            )?;
            true
        } else {
            let last = &layer.edge_tail[n_tail - 1];
            scratch_a.ensure_f32(ctx, n_edges * last.in_dim)?;
            Self::encode_gemm(
                ctx,
                cmd,
                use_fp16,
                act_f16,
                false,
                n_edges,
                last.in_dim,
                last.out_dim,
                d_norm_tmp,
                &last.weight,
                scratch_a,
                0.0,
            )?;
            unsafe {
                orb_metal_silu_bwd(
                    ctx,
                    cmd,
                    scratch_a.ptr,
                    cache.tail_pre[n_tail - 2].ptr,
                    (n_edges * last.in_dim) as u32,
                );
            }

            let mut cur_is_a = true;
            for idx in (0..(n_tail - 1)).rev() {
                let lin = &layer.edge_tail[idx];
                if cur_is_a {
                    scratch_b.ensure_f32(ctx, n_edges * lin.in_dim)?;
                    Self::encode_gemm(
                        ctx,
                        cmd,
                        use_fp16,
                        act_f16,
                        false,
                        n_edges,
                        lin.in_dim,
                        lin.out_dim,
                        scratch_a,
                        &lin.weight,
                        scratch_b,
                        0.0,
                    )?;
                    if idx > 0 {
                        unsafe {
                            orb_metal_silu_bwd(
                                ctx,
                                cmd,
                                scratch_b.ptr,
                                cache.tail_pre[idx - 1].ptr,
                                (n_edges * lin.in_dim) as u32,
                            );
                        }
                    }
                    cur_is_a = false;
                } else {
                    scratch_a.ensure_f32(ctx, n_edges * lin.in_dim)?;
                    Self::encode_gemm(
                        ctx,
                        cmd,
                        use_fp16,
                        act_f16,
                        false,
                        n_edges,
                        lin.in_dim,
                        lin.out_dim,
                        scratch_b,
                        &lin.weight,
                        scratch_a,
                        0.0,
                    )?;
                    if idx > 0 {
                        unsafe {
                            orb_metal_silu_bwd(
                                ctx,
                                cmd,
                                scratch_a.ptr,
                                cache.tail_pre[idx - 1].ptr,
                                (n_edges * lin.in_dim) as u32,
                            );
                        }
                    }
                    cur_is_a = true;
                }
            }
            cur_is_a
        };

        let d_h0_buf = if dh0_is_a { &*scratch_a } else { &*scratch_b };
        unsafe {
            orb_metal_silu_bwd(ctx, cmd, d_h0_buf.ptr, cache.pre0.ptr, (n_edges * h) as u32);
        }

        Self::encode_gemm(
            ctx,
            cmd,
            use_fp16,
            act_f16,
            false,
            n_edges,
            d,
            h,
            d_h0_buf,
            &layer.w_edge,
            d_edges,
            1.0,
        )?;

        d_hs.ensure_f32(ctx, n_nodes * h)?;
        d_hr.ensure_f32(ctx, n_nodes * h)?;
        unsafe {
            orb_metal_seg_sum_dh0(
                ctx,
                cmd,
                d_h0_buf.ptr,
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

        Self::encode_gemm(
            ctx,
            cmd,
            use_fp16,
            act_f16,
            false,
            n_nodes,
            d,
            h,
            d_hs,
            &layer.w_send,
            d_nodes,
            1.0,
        )?;
        Self::encode_gemm(
            ctx,
            cmd,
            use_fp16,
            act_f16,
            false,
            n_nodes,
            d,
            h,
            d_hr,
            &layer.w_recv,
            d_nodes,
            1.0,
        )?;
        Ok(())
    }

    /// Execute encoder + 5 interaction layers in ONE Metal command buffer.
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
        // Fail closed before any u32 grid/index arithmetic in MSL shaders or MPS descriptors.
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
        let use_fp16 = self.use_fp16;
        let use_checkpoint = need_bwd && memory_mode == MemoryMode::Checkpoint;
        let n_layers = self.layers.len();
        let ws = &mut self.ws;

        ws.node_in.ensure_f32(ctx, n_nodes * d)?;
        ws.node_in
            .as_f32_mut_slice(n_nodes * d)
            .copy_from_slice(node_in);

        if n_edges > 0 {
            ws.edge_in.ensure_f32(ctx, n_edges * 128)?;
            ws.edge_in
                .as_f32_mut_slice(n_edges * 128)
                .copy_from_slice(edge_in);
            ws.cutoffs.ensure_f32(ctx, n_edges)?;
            ws.cutoffs
                .as_f32_mut_slice(n_edges)
                .copy_from_slice(cutoffs);

            ws.senders.ensure_u32(ctx, n_edges)?;
            let s_dst = ws.senders.as_u32_mut_slice(n_edges);
            for (dst, &src) in s_dst.iter_mut().zip(senders) {
                *dst = src as u32;
            }
            ws.receivers.ensure_u32(ctx, n_edges)?;
            let r_dst = ws.receivers.as_u32_mut_slice(n_edges);
            for (dst, &src) in r_dst.iter_mut().zip(receivers) {
                *dst = src as u32;
            }

            ws.send_ptr.ensure_u32(ctx, n_nodes + 1)?;
            ws.send_idx.ensure_u32(ctx, n_edges)?;
            ws.recv_ptr.ensure_u32(ctx, n_nodes + 1)?;
            ws.recv_idx.ensure_u32(ctx, n_edges)?;
            build_csr(
                n_nodes,
                senders,
                receivers,
                ws.send_ptr.as_u32_mut_slice(n_nodes + 1),
                ws.send_idx.as_u32_mut_slice(n_edges),
                ws.recv_ptr.as_u32_mut_slice(n_nodes + 1),
                ws.recv_idx.as_u32_mut_slice(n_edges),
            );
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
                if ws.checkpoints.len() < n_layers {
                    ws.checkpoints
                        .resize_with(n_layers, MetalCheckpointLayer::default);
                }
            } else if ws.fast_caches.len() < n_layers {
                ws.fast_caches
                    .resize_with(n_layers, MetalFastLayerCache::default);
            }
        }

        let cmd_guard = CmdGuard::begin(ctx)?;
        let cmd = cmd_guard.ptr;

        Self::encode_mlp_norm_fwd(
            ctx,
            cmd,
            use_fp16,
            &self.encoder_node,
            &ws.node_in,
            n_nodes,
            &mut ws.nodes,
            &mut ws.scratch_a,
            &mut ws.scratch_b,
            &mut ws.act_f16,
            None,
            &mut ws.enc_node_norm_in,
            &mut ws.enc_node_inv_rms,
        )?;

        if n_edges > 0 {
            let save_enc_edge = need_bwd && !use_checkpoint;
            Self::encode_mlp_norm_fwd(
                ctx,
                cmd,
                use_fp16,
                &self.encoder_edge,
                &ws.edge_in,
                n_edges,
                &mut ws.edges,
                &mut ws.scratch_a,
                &mut ws.scratch_b,
                &mut ws.act_f16,
                if save_enc_edge {
                    Some(&mut ws.enc_edge_cache)
                } else {
                    None
                },
                &mut ws.enc_node_norm_in,
                &mut ws.enc_node_inv_rms,
            )?;
        }

        ws.sent_agg.ensure_f32(ctx, n_nodes * d)?;
        ws.recv_agg.ensure_f32(ctx, n_nodes * d)?;
        ws.node_mlp_in.ensure_f32(ctx, n_nodes * 3 * d)?;
        ws.updated_nodes.ensure_f32(ctx, n_nodes * d)?;
        if n_edges > 0 {
            ws.attn_logits.ensure_f32(ctx, n_edges * 2)?;
        }

        for (layer_idx, layer) in self.layers.iter().enumerate() {
            if cond_biases[layer_idx].is_some() {
                if cond_per_node {
                    unsafe {
                        orb_metal_add_inplace(
                            ctx,
                            cmd,
                            ws.nodes.ptr,
                            ws.cond_biases[layer_idx].ptr,
                            (n_nodes * d) as u32,
                        );
                    }
                } else {
                    unsafe {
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

            if use_checkpoint {
                let ckpt = &mut ws.checkpoints[layer_idx];
                ckpt.nodes_c.ensure_f32(ctx, n_nodes * d)?;
                unsafe {
                    orb_metal_copy_buf(cmd, ws.nodes.ptr, ckpt.nodes_c.ptr, n_nodes * d * 4);
                }
                if n_edges > 0 {
                    ckpt.edges_in.ensure_f32(ctx, n_edges * d)?;
                    unsafe {
                        orb_metal_copy_buf(cmd, ws.edges.ptr, ckpt.edges_in.ptr, n_edges * d * 4);
                    }
                }
            }

            if n_edges > 0 {
                unsafe {
                    orb_metal_gemm(
                        ctx,
                        cmd,
                        0,
                        1,
                        n_edges as u32,
                        2,
                        d as u32,
                        ws.edges.ptr,
                        0,
                        layer.attn_weight.ptr,
                        0,
                        ws.attn_logits.ptr,
                        0.0,
                    );
                }
            }

            if need_bwd && !use_checkpoint {
                let fc = &mut ws.fast_caches[layer_idx];
                if n_edges > 0 {
                    fc.sig_recv.ensure_f32(ctx, n_edges)?;
                    fc.sig_send.ensure_f32(ctx, n_edges)?;
                    unsafe {
                        orb_metal_attn_sigmoid(
                            ctx,
                            cmd,
                            ws.attn_logits.ptr,
                            fc.sig_recv.ptr,
                            fc.sig_send.ptr,
                            layer.attn_bias[0],
                            layer.attn_bias[1],
                            n_edges as u32,
                        );
                    }
                    Self::encode_edge_mlp_fwd(
                        ctx,
                        cmd,
                        use_fp16,
                        layer,
                        &ws.nodes,
                        &ws.edges,
                        &ws.senders,
                        &ws.receivers,
                        n_nodes,
                        n_edges,
                        &mut ws.p_send,
                        &mut ws.p_recv,
                        &mut ws.scratch_a,
                        &mut ws.scratch_b,
                        &mut ws.act_f16,
                        &mut fc.updated_edges,
                        &mut fc.edge_mlp,
                        true,
                    )?;
                    unsafe {
                        orb_metal_seg_sum_fwd(
                            ctx,
                            cmd,
                            fc.updated_edges.ptr,
                            fc.sig_send.ptr,
                            fc.sig_recv.ptr,
                            ws.cutoffs.ptr,
                            ws.send_ptr.ptr,
                            ws.send_idx.ptr,
                            ws.recv_ptr.ptr,
                            ws.recv_idx.ptr,
                            ws.sent_agg.ptr,
                            ws.recv_agg.ptr,
                            n_nodes as u32,
                            d as u32,
                        );
                    }
                } else {
                    unsafe {
                        orb_metal_fill_zero(cmd, ws.sent_agg.ptr, n_nodes * d * 4);
                        orb_metal_fill_zero(cmd, ws.recv_agg.ptr, n_nodes * d * 4);
                    }
                }

                unsafe {
                    orb_metal_node_concat3(
                        ctx,
                        cmd,
                        ws.nodes.ptr,
                        ws.recv_agg.ptr,
                        ws.sent_agg.ptr,
                        ws.node_mlp_in.ptr,
                        n_nodes as u32,
                        d as u32,
                    );
                }
                Self::encode_mlp_norm_fwd(
                    ctx,
                    cmd,
                    use_fp16,
                    &layer.node_mlp,
                    &ws.node_mlp_in,
                    n_nodes,
                    &mut ws.updated_nodes,
                    &mut ws.scratch_a,
                    &mut ws.scratch_b,
                    &mut ws.act_f16,
                    Some(&mut fc.node_mlp),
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
                    if n_edges > 0 {
                        orb_metal_add_inplace(
                            ctx,
                            cmd,
                            ws.edges.ptr,
                            fc.updated_edges.ptr,
                            (n_edges * d) as u32,
                        );
                    }
                }
            } else {
                if n_edges > 0 {
                    let (sig_recv_ptr, sig_send_ptr) = if use_checkpoint {
                        let ckpt = &mut ws.checkpoints[layer_idx];
                        ckpt.sig_recv.ensure_f32(ctx, n_edges)?;
                        ckpt.sig_send.ensure_f32(ctx, n_edges)?;
                        (ckpt.sig_recv.ptr, ckpt.sig_send.ptr)
                    } else {
                        ws.tmp_sig_recv.ensure_f32(ctx, n_edges)?;
                        ws.tmp_sig_send.ensure_f32(ctx, n_edges)?;
                        (ws.tmp_sig_recv.ptr, ws.tmp_sig_send.ptr)
                    };
                    unsafe {
                        orb_metal_attn_sigmoid(
                            ctx,
                            cmd,
                            ws.attn_logits.ptr,
                            sig_recv_ptr,
                            sig_send_ptr,
                            layer.attn_bias[0],
                            layer.attn_bias[1],
                            n_edges as u32,
                        );
                    }
                    Self::encode_edge_mlp_fwd(
                        ctx,
                        cmd,
                        use_fp16,
                        layer,
                        &ws.nodes,
                        &ws.edges,
                        &ws.senders,
                        &ws.receivers,
                        n_nodes,
                        n_edges,
                        &mut ws.p_send,
                        &mut ws.p_recv,
                        &mut ws.scratch_a,
                        &mut ws.scratch_b,
                        &mut ws.act_f16,
                        &mut ws.updated_edges,
                        &mut ws.recompute_edge_cache,
                        false,
                    )?;
                    unsafe {
                        orb_metal_seg_sum_fwd(
                            ctx,
                            cmd,
                            ws.updated_edges.ptr,
                            sig_send_ptr,
                            sig_recv_ptr,
                            ws.cutoffs.ptr,
                            ws.send_ptr.ptr,
                            ws.send_idx.ptr,
                            ws.recv_ptr.ptr,
                            ws.recv_idx.ptr,
                            ws.sent_agg.ptr,
                            ws.recv_agg.ptr,
                            n_nodes as u32,
                            d as u32,
                        );
                    }
                } else {
                    unsafe {
                        orb_metal_fill_zero(cmd, ws.sent_agg.ptr, n_nodes * d * 4);
                        orb_metal_fill_zero(cmd, ws.recv_agg.ptr, n_nodes * d * 4);
                    }
                }

                unsafe {
                    orb_metal_node_concat3(
                        ctx,
                        cmd,
                        ws.nodes.ptr,
                        ws.recv_agg.ptr,
                        ws.sent_agg.ptr,
                        ws.node_mlp_in.ptr,
                        n_nodes as u32,
                        d as u32,
                    );
                }
                Self::encode_mlp_norm_fwd(
                    ctx,
                    cmd,
                    use_fp16,
                    &layer.node_mlp,
                    &ws.node_mlp_in,
                    n_nodes,
                    &mut ws.updated_nodes,
                    &mut ws.scratch_a,
                    &mut ws.scratch_b,
                    &mut ws.act_f16,
                    if use_checkpoint {
                        Some(&mut ws.checkpoints[layer_idx].node_mlp)
                    } else {
                        None
                    },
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
                    if n_edges > 0 {
                        orb_metal_add_inplace(
                            ctx,
                            cmd,
                            ws.edges.ptr,
                            ws.updated_edges.ptr,
                            (n_edges * d) as u32,
                        );
                    }
                }
            }
        }

        cmd_guard.commit_and_wait("Metal forward command buffer failed")?;
        Ok(ws.nodes.as_f32_slice(n_nodes * d))
    }

    /// Execute backward pass through 5 interaction layers + `encoder_edge` in ONE Metal command buffer.
    /// Returns `(d_edge_in, d_cutoffs)` slices directly from unified memory.
    #[allow(clippy::too_many_arguments)]
    pub fn run_gnn_backward(
        &mut self,
        d_nodes_in: &[f32],
        n_nodes: usize,
        n_edges: usize,
        d: usize,
        memory_mode: MemoryMode,
    ) -> Result<(&[f32], &[f32]), OrbError> {
        let ctx = self.ctx;
        let use_fp16 = self.use_fp16;
        let use_checkpoint = memory_mode == MemoryMode::Checkpoint;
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
        ws.d_attn_logits.ensure_f32(ctx, n_edges * 2)?;

        let cmd_guard = CmdGuard::begin(ctx)?;
        let cmd = cmd_guard.ptr;

        unsafe {
            orb_metal_fill_zero(cmd, ws.d_edges.ptr, n_edges * d * 4);
            orb_metal_fill_zero(cmd, ws.d_cutoffs.ptr, n_edges * 4);
        }

        for (layer_idx, layer) in self.layers.iter().enumerate().rev() {
            if use_checkpoint {
                let ckpt = &ws.checkpoints[layer_idx];
                Self::encode_mlp_norm_bwd(
                    ctx,
                    cmd,
                    use_fp16,
                    &layer.node_mlp,
                    &ckpt.node_mlp,
                    &ws.d_nodes,
                    n_nodes,
                    &mut ws.d_node_mlp_in,
                    &mut ws.d_norm_tmp,
                    &mut ws.scratch_a,
                    &mut ws.scratch_b,
                    &mut ws.act_f16,
                )?;
                Self::encode_edge_mlp_fwd(
                    ctx,
                    cmd,
                    use_fp16,
                    layer,
                    &ckpt.nodes_c,
                    &ckpt.edges_in,
                    &ws.senders,
                    &ws.receivers,
                    n_nodes,
                    n_edges,
                    &mut ws.p_send,
                    &mut ws.p_recv,
                    &mut ws.scratch_a,
                    &mut ws.scratch_b,
                    &mut ws.act_f16,
                    &mut ws.updated_edges,
                    &mut ws.recompute_edge_cache,
                    true,
                )?;
            } else {
                let fc = &ws.fast_caches[layer_idx];
                Self::encode_mlp_norm_bwd(
                    ctx,
                    cmd,
                    use_fp16,
                    &layer.node_mlp,
                    &fc.node_mlp,
                    &ws.d_nodes,
                    n_nodes,
                    &mut ws.d_node_mlp_in,
                    &mut ws.d_norm_tmp,
                    &mut ws.scratch_a,
                    &mut ws.scratch_b,
                    &mut ws.act_f16,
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

            let (ue_ptr, sr_ptr, ss_ptr) = if use_checkpoint {
                let ckpt = &ws.checkpoints[layer_idx];
                (ws.updated_edges.ptr, ckpt.sig_recv.ptr, ckpt.sig_send.ptr)
            } else {
                let fc = &ws.fast_caches[layer_idx];
                (fc.updated_edges.ptr, fc.sig_recv.ptr, fc.sig_send.ptr)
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
                    ws.d_attn_logits.ptr,
                    n_edges as u32,
                    d as u32,
                );
                orb_metal_gemm(
                    ctx,
                    cmd,
                    0,
                    0,
                    n_edges as u32,
                    d as u32,
                    2,
                    ws.d_attn_logits.ptr,
                    0,
                    layer.attn_weight.ptr,
                    0,
                    ws.d_edges.ptr,
                    1.0,
                );
            }

            let edge_cache_ref = if use_checkpoint {
                &ws.recompute_edge_cache
            } else {
                &ws.fast_caches[layer_idx].edge_mlp
            };
            Self::encode_edge_mlp_bwd(
                ctx,
                cmd,
                use_fp16,
                layer,
                edge_cache_ref,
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
                &mut ws.act_f16,
                &mut ws.d_hs,
                &mut ws.d_hr,
                &mut ws.d_edges,
                &mut ws.d_nodes,
            )?;
        }

        if use_checkpoint {
            Self::encode_mlp_norm_fwd(
                ctx,
                cmd,
                use_fp16,
                &self.encoder_edge,
                &ws.edge_in,
                n_edges,
                &mut ws.updated_edges,
                &mut ws.scratch_a,
                &mut ws.scratch_b,
                &mut ws.act_f16,
                Some(&mut ws.enc_edge_cache),
                &mut ws.enc_node_norm_in,
                &mut ws.enc_node_inv_rms,
            )?;
        }
        Self::encode_mlp_norm_bwd(
            ctx,
            cmd,
            use_fp16,
            &self.encoder_edge,
            &ws.enc_edge_cache,
            &ws.d_edges,
            n_edges,
            &mut ws.d_edge_in,
            &mut ws.d_norm_tmp,
            &mut ws.scratch_a,
            &mut ws.scratch_b,
            &mut ws.act_f16,
        )?;

        cmd_guard.commit_and_wait("Metal backward command buffer failed")?;
        Ok((
            ws.d_edge_in.as_f32_slice(n_edges * 128),
            ws.d_cutoffs.as_f32_slice(n_edges),
        ))
    }
}
