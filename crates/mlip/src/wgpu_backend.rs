//! Cross-platform `wgpu` GPU compute backend for OrbMol / Orb-v3 MLIPs.
//!
//! Runs on Windows (DX12 / Vulkan), Linux (Vulkan), and macOS (Metal) across
//! discrete (NVIDIA, AMD, Intel) and onboard/integrated GPUs with zero vendor SDKs.
//!
//! * Every weight GEMM is an NT product against a pre-laid-out weight (`W` for the
//!   forward pass, `Wᵀ` for the backward pass), stored as exact binary16 pairs when the
//!   checkpoint is FP16 (half the weight bandwidth, bit-identical values) and always
//!   accumulated in FP32. Small row counts (atoms, few-edge graphs) stream the weights
//!   with a split-K "skinny" kernel; larger ones use register-blocked vec4 tiles.
//! * Bias, SiLU (+ saved pre-activation), SiLU backward, the split-edge sender/receiver
//!   gather and the attention-gate gradient are fused into GEMM epilogues.
//! * Bind groups are cached per (pipeline, buffers), so steady-state evaluations create
//!   none; the cache is dropped whenever a workspace buffer is reallocated.
//! * The forward and backward passes are each recorded into one command buffer and
//!   split into several submissions only for very large batches (Windows TDR safety).
//! * Segment sums are deterministic, zero-atomic CSR kernels.

#![cfg(feature = "wgpu")]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

use bytemuck::{Pod, Zeroable};

use crate::model::{MemoryMode, OrbError};
use crate::weights::{InteractionWeights, LinearLayer, MlpNorm, OrbWeights, WeightRef};

const WGSL_SOURCE: &str = include_str!("wgpu_kernels.wgsl");
const GEMM_TEMPLATE: &str = include_str!("wgpu_gemm.wgsl");

/// Row-block sizes of the generated skinny (small-M) GEMM kernels.
pub const SKINNY_ROW_BLOCKS: [u32; 2] = [4, 8];

const B_DECL_F32: &str = r"@group(0) @binding(2) var<storage, read> gb: array<vec4<f32>>;
fn load_b4(i: u32) -> vec4<f32> {
    return gb[i];
}
fn load_b8_lo(i: u32) -> vec4<f32> {
    return gb[2u * i];
}
fn load_b8_hi(i: u32) -> vec4<f32> {
    return gb[2u * i + 1u];
}
";

const B_DECL_F16: &str = r"@group(0) @binding(2) var<storage, read> gb: array<vec2<u32>>;
@group(0) @binding(2) var<storage, read> gb8: array<vec4<u32>>;
fn load_b4(i: u32) -> vec4<f32> {
    let v = gb[i];
    return vec4<f32>(unpack2x16float(v.x), unpack2x16float(v.y));
}
fn load_b8_lo(i: u32) -> vec4<f32> {
    let v = gb8[i];
    return vec4<f32>(unpack2x16float(v.x), unpack2x16float(v.y));
}
fn load_b8_hi(i: u32) -> vec4<f32> {
    let v = gb8[i];
    return vec4<f32>(unpack2x16float(v.z), unpack2x16float(v.w));
}
";

/// WGSL source of the vec4 / FP16-weight GEMM module (`f16_weights` selects packed
/// binary16 `B` storage expanded with `unpack2x16float`).
#[doc(hidden)]
pub fn gemm_wgsl_source(f16_weights: bool) -> String {
    let b_decl = if f16_weights { B_DECL_F16 } else { B_DECL_F32 };
    let skinny: String = SKINNY_ROW_BLOCKS
        .iter()
        .map(|&mt| skinny_kernel(mt))
        .collect();
    GEMM_TEMPLATE
        .replace("//@B_DECL@", b_decl)
        .replace("//@SKINNY@", &skinny)
}

/// Fully unrolled skinny NT kernel for row blocks of `mt` rows, so the MT accumulators
/// stay in registers without relying on the driver compiler to unroll a private array.
/// Each workgroup streams 8 rows of `B`; its 32 lanes split K in 8-element chunks.
/// Row blocks run along `x` so the blocks sharing one `B` slice execute together and
/// hit L2 instead of re-streaming the weights from DRAM. The 32 lane partials are
/// reduced through LDS (XOR-swizzled, `8 * 32 * mt` floats, at most the 16 KiB WebGPU
/// baseline: larger workgroup arrays crash some AMD Vulkan pipeline compilers) in a
/// fixed order, so results are deterministic. Requires K % 8 == 0.
fn skinny_kernel(mt: u32) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = write!(
        s,
        r"var<workgroup> sred{mt}: array<f32, {lds}>;

@compute @workgroup_size(256, 1, 1)
fn k_gemm_nt_skinny{mt}(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {{
    let m_rows = params.p0;
    let n_cols = params.p1;
    let k_len = params.p2;
    let lane = tid & 31u;
    let nl = tid >> 5u;
    let m0 = wg.x * {mt}u;
    let n = wg.y * 8u + nl;
    let k8 = k_len >> 3u;
    let k4 = k_len >> 2u;
    let b_base = min(n, n_cols - 1u) * k8;
",
        lds = 8 * 32 * mt
    );
    for i in 0..mt {
        let _ = writeln!(s, "    let a{i} = min(m0 + {i}u, m_rows - 1u) * k4;");
        let _ = writeln!(s, "    var c{i} = vec4<f32>(0.0);");
    }
    s.push_str(
        r"    for (var q: u32 = lane; q < k8; q = q + 32u) {
        let bl = load_b8_lo(b_base + q);
        let bh = load_b8_hi(b_base + q);
",
    );
    for i in 0..mt {
        let _ = writeln!(
            s,
            "        c{i} = fma(ga[a{i} + 2u * q + 1u], bh, fma(ga[a{i} + 2u * q], bl, c{i}));"
        );
    }
    s.push_str("    }\n");
    for i in 0..mt {
        let _ = writeln!(
            s,
            "    sred{mt}[(nl * {mt}u + {i}u) * 32u + (lane ^ ((nl * {mt}u + {i}u) & 31u))] = (c{i}.x + c{i}.y) + (c{i}.z + c{i}.w);"
        );
    }
    let _ = write!(
        s,
        r"    workgroupBarrier();
    if (tid < {rows}u) {{
        let col = tid / {mt}u;
        let i = tid % {mt}u;
        let base = tid * 32u;
        let swz = tid & 31u;
        var sum = 0.0;
        for (var l: u32 = 0u; l < 32u; l = l + 1u) {{
            sum = sum + sred{mt}[base + (l ^ swz)];
        }}
        let m = m0 + i;
        let nn = wg.y * 8u + col;
        if (m < m_rows && nn < n_cols) {{
            epilogue(m, nn, sum);
        }}
    }}
}}
",
        rows = 8 * mt
    );
    s
}

/// GEMMs with at most this many rows stream the weights with the skinny kernel.
const SKINNY_MAX_M: usize = 96;
/// Row block of the skinny kernel used by the runner (4 beats 8 on every measured shape).
const SKINNY_MT: u32 = 4;
/// From this many rows the 128x64 tile beats the 64x64 tile.
const TALL_TILE_MIN_M: usize = 512;
/// GEMM work per queue submission before a large batch is split into several submissions,
/// keeping each command buffer far below the 2 s Windows TDR watchdog even on slow iGPUs.
const SUBMIT_FLOP_BUDGET: f64 = 60e9;

const EPI_BIAS: u32 = 1;
const EPI_SILU: u32 = 2;
const EPI_SAVE_PRE: u32 = 4;
const EPI_SILU_BWD: u32 = 8;
const EPI_GATHER: u32 = 16;
const EPI_ATTN: u32 = 32;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct Params {
    p0: u32,
    p1: u32,
    p2: u32,
    p3: u32,
    f0: f32,
    f1: f32,
    f2: f32,
    pad: f32,
}

/// Process-wide allocation counter: every (re)allocated GPU buffer gets a fresh id, so
/// bind groups cached under the old id can never alias a new buffer.
static NEXT_BUF_ID: AtomicU64 = AtomicU64::new(1);

fn next_buf_id() -> u64 {
    NEXT_BUF_ID.fetch_add(1, Ordering::Relaxed)
}

struct GpuBuf {
    buf: Option<wgpu::Buffer>,
    cap_bytes: u64,
    id: u64,
}

impl GpuBuf {
    fn empty() -> Self {
        Self {
            buf: None,
            cap_bytes: 0,
            id: 0,
        }
    }

    fn from_bytes(device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8], label: &str) -> Self {
        let byte_len = (data.len().max(16) as u64).next_multiple_of(16);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: byte_len,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !data.is_empty() {
            queue.write_buffer(&buf, 0, data);
        }
        Self {
            buf: Some(buf),
            cap_bytes: byte_len,
            id: next_buf_id(),
        }
    }

    fn from_f32(device: &wgpu::Device, queue: &wgpu::Queue, data: &[f32], label: &str) -> Self {
        Self::from_bytes(device, queue, bytemuck::cast_slice(data), label)
    }

    fn ensure_bytes(&mut self, device: &wgpu::Device, min_bytes: usize) -> Result<(), OrbError> {
        // 16-byte granularity: GEMM operands are bound as `array<vec4<..>>`.
        let req = (min_bytes.max(16) as u64).next_multiple_of(16);
        if self.cap_bytes >= req && self.buf.is_some() {
            return Ok(());
        }
        let max_buf = device.limits().max_storage_buffer_binding_size as u64;
        if req > max_buf {
            return Err(OrbError::Gpu(format!(
                "requested GPU buffer ({req} bytes) exceeds adapter storage buffer limit ({max_buf} bytes)"
            )));
        }
        let alloc = req
            .max(self.cap_bytes.saturating_mul(2))
            .min(max_buf / 16 * 16)
            .max(req);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("orb-wgpu-ws"),
            size: alloc,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        self.buf = Some(buf);
        self.cap_bytes = alloc;
        self.id = next_buf_id();
        Ok(())
    }

    fn ensure_f32(&mut self, device: &wgpu::Device, count: usize) -> Result<(), OrbError> {
        let bytes = count
            .checked_mul(4)
            .ok_or_else(|| OrbError::Gpu("GPU buffer size overflow".into()))?;
        self.ensure_bytes(device, bytes)
    }

    fn ensure_u32(&mut self, device: &wgpu::Device, count: usize) -> Result<(), OrbError> {
        self.ensure_f32(device, count)
    }

    fn raw(&self) -> Result<&wgpu::Buffer, OrbError> {
        self.buf
            .as_ref()
            .ok_or_else(|| OrbError::Gpu("uninitialized GPU buffer".into()))
    }

    fn clear(&mut self) {
        self.buf = None;
        self.cap_bytes = 0;
        self.id = 0;
    }
}

struct ReadbackBuf {
    buf: Option<wgpu::Buffer>,
    cap_bytes: u64,
}

impl ReadbackBuf {
    fn empty() -> Self {
        Self {
            buf: None,
            cap_bytes: 0,
        }
    }

    fn ensure_bytes(
        &mut self,
        device: &wgpu::Device,
        min_bytes: usize,
    ) -> Result<&wgpu::Buffer, OrbError> {
        let req = (min_bytes.max(4) as u64).next_multiple_of(4);
        if self.cap_bytes < req || self.buf.is_none() {
            let alloc = req
                .max(self.cap_bytes.saturating_mul(2))
                .next_multiple_of(4);
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("orb-wgpu-readback"),
                size: alloc,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.buf = Some(buf);
            self.cap_bytes = alloc;
        }
        self.buf
            .as_ref()
            .ok_or_else(|| OrbError::Gpu("uninitialized readback buffer".into()))
    }

    fn clear(&mut self) {
        self.buf = None;
        self.cap_bytes = 0;
    }
}

/// Dynamic uniform ring buffer holding all `Params` structs of one forward or backward pass.
struct ParamRing {
    align: usize,
    staging: Vec<u8>,
    /// Bytes of `staging` already uploaded by an earlier (chunked) submission.
    uploaded: usize,
    buf: GpuUniform,
}

struct GpuUniform {
    buf: Option<wgpu::Buffer>,
    cap_bytes: usize,
    id: u64,
}

impl ParamRing {
    fn new(min_align: u32) -> Self {
        let align = (min_align as usize).max(256).next_power_of_two();
        Self {
            align,
            staging: Vec::with_capacity(align * 256),
            uploaded: 0,
            buf: GpuUniform {
                buf: None,
                cap_bytes: 0,
                id: 0,
            },
        }
    }

    fn reset(&mut self) {
        self.staging.clear();
        self.uploaded = 0;
    }

    fn push(&mut self, p: Params) -> u32 {
        let offset = self.staging.len();
        let bytes = bytemuck::bytes_of(&p);
        self.staging.extend_from_slice(bytes);
        let pad = self.align - bytes.len();
        self.staging.resize(self.staging.len() + pad, 0);
        offset as u32
    }

    /// Upload every slot pushed since the last flush (before a submission that uses them).
    fn flush(&mut self, queue: &wgpu::Queue) -> Result<(), OrbError> {
        if self.staging.len() > self.buf.cap_bytes {
            return Err(OrbError::Gpu(format!(
                "uniform parameter ring overflow ({} > {} bytes)",
                self.staging.len(),
                self.buf.cap_bytes
            )));
        }
        if self.staging.len() > self.uploaded
            && let Some(buf) = &self.buf.buf
        {
            queue.write_buffer(buf, self.uploaded as u64, &self.staging[self.uploaded..]);
        }
        self.uploaded = self.staging.len();
        Ok(())
    }

    fn ensure_capacity_for(&mut self, device: &wgpu::Device, max_slots: usize) {
        let needed = (max_slots * self.align).max(self.align);
        if self.buf.cap_bytes < needed || self.buf.buf.is_none() {
            self.buf.buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("orb-wgpu-params"),
                size: needed as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.buf.cap_bytes = needed;
            self.buf.id = next_buf_id();
        }
    }
}

/// Host copy of a weight matrix in the precision it is uploaded with.
enum HostMat {
    F32(Vec<f32>),
    F16(Vec<u16>),
}

fn transpose<T: Copy>(src: &[T], rows: usize, cols: usize) -> Vec<T> {
    let mut out = Vec::with_capacity(src.len());
    for c in 0..cols {
        out.extend((0..rows).map(|r| src[r * cols + c]));
    }
    out
}

/// Row-wise concatenation `[a | b]` of `(rows, ca)` and `(rows, cb)` matrices.
fn hcat<T: Copy>(a: &[T], b: &[T], rows: usize, ca: usize, cb: usize) -> Vec<T> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    for r in 0..rows {
        out.extend_from_slice(&a[r * ca..(r + 1) * ca]);
        out.extend_from_slice(&b[r * cb..(r + 1) * cb]);
    }
    out
}

impl HostMat {
    fn from_ref(w: WeightRef<'_>, f16: bool) -> Self {
        match w.f16 {
            Some(h) if f16 => Self::F16(h.to_vec()),
            _ => Self::F32(w.f32.to_vec()),
        }
    }

    fn transposed(&self, rows: usize, cols: usize) -> Self {
        match self {
            Self::F32(v) => Self::F32(transpose(v, rows, cols)),
            Self::F16(v) => Self::F16(transpose(v, rows, cols)),
        }
    }

    fn vcat(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::F32(a), Self::F32(b)) => Self::F32([a.as_slice(), b].concat()),
            (Self::F16(a), Self::F16(b)) => Self::F16([a.as_slice(), b].concat()),
            _ => unreachable!("mixed weight precision"),
        }
    }

    fn hcat(&self, other: &Self, rows: usize, ca: usize, cb: usize) -> Self {
        match (self, other) {
            (Self::F32(a), Self::F32(b)) => Self::F32(hcat(a, b, rows, ca, cb)),
            (Self::F16(a), Self::F16(b)) => Self::F16(hcat(a, b, rows, ca, cb)),
            _ => unreachable!("mixed weight precision"),
        }
    }

    /// Upload as an NT `B` operand of shape `(rows, k)`.
    fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rows: usize,
        k: usize,
        label: &str,
    ) -> GpuWeight {
        let buf = match self {
            Self::F32(v) => GpuBuf::from_f32(device, queue, v, label),
            Self::F16(v) => {
                // Little-endian pairs: element 2i in the low half, as `unpack2x16float` reads it.
                let packed: Vec<u32> = v
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[lo, hi]| u32::from(lo) | (u32::from(hi) << 16))
                    .collect();
                GpuBuf::from_bytes(device, queue, bytemuck::cast_slice(&packed), label)
            }
        };
        GpuWeight { rows, k, buf }
    }
}

/// NT GEMM `B` operand: row-major `(rows, k)`, FP32 or packed binary16.
struct GpuWeight {
    rows: usize,
    k: usize,
    buf: GpuBuf,
}

struct WgpuLinear {
    in_dim: usize,
    out_dim: usize,
    /// `W` `(out, in)` for `y = x Wᵀ`.
    fwd: GpuWeight,
    /// `Wᵀ` `(in, out)` for `dx = dy W`; absent for layers that are never differentiated.
    bwd: Option<GpuWeight>,
    bias: GpuBuf,
}

impl WgpuLinear {
    fn from_layer(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        l: &LinearLayer,
        f16: bool,
        need_bwd: bool,
    ) -> Self {
        let w = HostMat::from_ref(l.weight_ref(), f16);
        Self {
            in_dim: l.in_dim,
            out_dim: l.out_dim,
            fwd: w.upload(device, queue, l.out_dim, l.in_dim, "orb-w"),
            bwd: need_bwd.then(|| {
                w.transposed(l.out_dim, l.in_dim)
                    .upload(device, queue, l.in_dim, l.out_dim, "orb-wt")
            }),
            bias: GpuBuf::from_f32(device, queue, l.bias.as_slice(), "orb-b"),
        }
    }

    fn bwd(&self) -> Result<&GpuWeight, OrbError> {
        self.bwd
            .as_ref()
            .ok_or_else(|| OrbError::Gpu("missing transposed GPU weight".into()))
    }
}

struct WgpuMlpNorm {
    layers: Vec<WgpuLinear>,
    norm_weight: GpuBuf,
    norm_dim: usize,
    norm_eps: f32,
}

impl WgpuMlpNorm {
    fn from_mlp_norm(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mn: &MlpNorm,
        f16: bool,
        need_bwd: bool,
    ) -> Self {
        Self {
            layers: mn
                .mlp
                .layers
                .iter()
                .map(|l| WgpuLinear::from_layer(device, queue, l, f16, need_bwd))
                .collect(),
            norm_weight: GpuBuf::from_f32(device, queue, mn.norm.weight.as_slice(), "orb-rn-w"),
            norm_dim: mn.norm.dim,
            norm_eps: mn.norm.eps,
        }
    }
}

struct WgpuLayer {
    edge_h: usize,
    /// `W_edge` `(H, D)` and its transpose.
    w_edge: GpuWeight,
    w_edge_t: GpuWeight,
    /// `[W_send; W_recv]` `(2H, D)`: one GEMM gives both node projections.
    w_sr: GpuWeight,
    /// `[W_sendᵀ | W_recvᵀ]` `(D, 2H)`: one GEMM folds both node gradients.
    w_sr_t: GpuWeight,
    edge_bias0: GpuBuf,
    edge_tail: Vec<WgpuLinear>,
    edge_norm_w: GpuBuf,
    edge_norm_dim: usize,
    edge_norm_eps: f32,
    node_mlp: WgpuMlpNorm,
    attn_weight: GpuBuf,
    attn_bias: [f32; 2],
}

impl WgpuLayer {
    fn from_interaction(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        l: &InteractionWeights,
        f16: bool,
    ) -> Self {
        let first = &l.edge_first;
        let (h, d) = (first.out_dim, first.latent_dim);
        let w_edge = HostMat::from_ref(first.edge_ref(), f16);
        let w_send = HostMat::from_ref(first.send_ref(), f16);
        let w_recv = HostMat::from_ref(first.recv_ref(), f16);
        let w_sr_t = w_send
            .transposed(h, d)
            .hcat(&w_recv.transposed(h, d), d, h, h);
        Self {
            edge_h: h,
            w_edge: w_edge.upload(device, queue, h, d, "orb-w-edge"),
            w_edge_t: w_edge
                .transposed(h, d)
                .upload(device, queue, d, h, "orb-w-edge-t"),
            w_sr: w_send
                .vcat(&w_recv)
                .upload(device, queue, 2 * h, d, "orb-w-sr"),
            w_sr_t: w_sr_t.upload(device, queue, d, 2 * h, "orb-w-sr-t"),
            edge_bias0: GpuBuf::from_f32(device, queue, first.bias.as_slice(), "orb-eb0"),
            edge_tail: l
                .edge_tail
                .iter()
                .map(|lin| WgpuLinear::from_layer(device, queue, lin, f16, true))
                .collect(),
            edge_norm_w: GpuBuf::from_f32(device, queue, l.edge_norm.weight.as_slice(), "orb-en-w"),
            edge_norm_dim: l.edge_norm.dim,
            edge_norm_eps: l.edge_norm.eps,
            node_mlp: WgpuMlpNorm::from_mlp_norm(device, queue, &l.node_mlp, f16, true),
            attn_weight: GpuBuf::from_f32(device, queue, &l.attn_weight, "orb-attn-w"),
            attn_bias: l.attn_bias,
        }
    }
}

/// Whether every GEMM dimension fits the vec4 / 8-wide kernels, and whether every weight
/// has an exact binary16 copy (FP16 checkpoints) so it can be streamed at half width.
fn weight_layout(weights: &OrbWeights) -> (bool, bool) {
    let mut structure_ok = true;
    // (rows, k, has binary16 copy) of every uploaded GEMM operand.
    let mut mats: Vec<(usize, usize, bool)> = Vec::new();
    let mlps = [&weights.encoder_node, &weights.encoder_edge]
        .into_iter()
        .chain(weights.gnn_stacks.iter().map(|l| &l.node_mlp));
    for mn in mlps {
        structure_ok &= !mn.mlp.layers.is_empty();
        for l in &mn.mlp.layers {
            mats.push((l.out_dim, l.in_dim, l.weight_ref().f16.is_some()));
        }
    }
    for l in &weights.gnn_stacks {
        let f = &l.edge_first;
        mats.push((f.out_dim, f.latent_dim, f.edge_ref().f16.is_some()));
        mats.push((f.out_dim, f.latent_dim, f.send_ref().f16.is_some()));
        mats.push((f.out_dim, f.latent_dim, f.recv_ref().f16.is_some()));
        structure_ok &= !l.edge_tail.is_empty() && l.attn_weight.len() == 2 * f.latent_dim;
        for t in &l.edge_tail {
            mats.push((t.out_dim, t.in_dim, t.weight_ref().f16.is_some()));
        }
    }
    let dims_ok = structure_ok
        && mats
            .iter()
            .all(|&(rows, k, _)| rows > 0 && k > 0 && rows % 8 == 0 && k % 8 == 0);
    let all_f16 = mats.iter().all(|&(_, _, h)| h);
    (dims_ok, all_f16)
}

struct WgpuMlpNormCache {
    pre_acts: Vec<GpuBuf>,
    norm_in: GpuBuf,
    inv_rms: GpuBuf,
}

impl WgpuMlpNormCache {
    fn new(n_layers: usize) -> Self {
        Self {
            pre_acts: (0..n_layers.saturating_sub(1))
                .map(|_| GpuBuf::empty())
                .collect(),
            norm_in: GpuBuf::empty(),
            inv_rms: GpuBuf::empty(),
        }
    }

    fn clear(&mut self) {
        for p in &mut self.pre_acts {
            p.clear();
        }
        self.norm_in.clear();
        self.inv_rms.clear();
    }
}

struct WgpuEdgeMlpCache {
    pre0: GpuBuf,
    tail_pre: Vec<GpuBuf>,
    norm_in: GpuBuf,
    inv_rms: GpuBuf,
}

impl WgpuEdgeMlpCache {
    fn new(n_tail: usize) -> Self {
        Self {
            pre0: GpuBuf::empty(),
            tail_pre: (0..n_tail.saturating_sub(1))
                .map(|_| GpuBuf::empty())
                .collect(),
            norm_in: GpuBuf::empty(),
            inv_rms: GpuBuf::empty(),
        }
    }

    fn clear(&mut self) {
        self.pre0.clear();
        for p in &mut self.tail_pre {
            p.clear();
        }
        self.norm_in.clear();
        self.inv_rms.clear();
    }
}

struct WgpuLayerFastCache {
    edge_mlp: WgpuEdgeMlpCache,
    updated_edges: GpuBuf,
    sig_recv: GpuBuf,
    sig_send: GpuBuf,
    node_mlp: WgpuMlpNormCache,
}

impl WgpuLayerFastCache {
    fn new(n_tail: usize, n_node_layers: usize) -> Self {
        Self {
            edge_mlp: WgpuEdgeMlpCache::new(n_tail),
            updated_edges: GpuBuf::empty(),
            sig_recv: GpuBuf::empty(),
            sig_send: GpuBuf::empty(),
            node_mlp: WgpuMlpNormCache::new(n_node_layers),
        }
    }

    fn clear(&mut self) {
        self.edge_mlp.clear();
        self.updated_edges.clear();
        self.sig_recv.clear();
        self.sig_send.clear();
        self.node_mlp.clear();
    }
}

struct WgpuLayerCheckpoint {
    nodes_c: GpuBuf,
    edges_in: GpuBuf,
    sig_recv: GpuBuf,
    sig_send: GpuBuf,
    node_mlp: WgpuMlpNormCache,
}

impl WgpuLayerCheckpoint {
    fn new(n_node_layers: usize) -> Self {
        Self {
            nodes_c: GpuBuf::empty(),
            edges_in: GpuBuf::empty(),
            sig_recv: GpuBuf::empty(),
            sig_send: GpuBuf::empty(),
            node_mlp: WgpuMlpNormCache::new(n_node_layers),
        }
    }

    fn clear(&mut self) {
        self.nodes_c.clear();
        self.edges_in.clear();
        self.sig_recv.clear();
        self.sig_send.clear();
        self.node_mlp.clear();
    }
}

struct WgpuWorkspace {
    node_in: GpuBuf,
    edge_in: GpuBuf,
    cutoffs: GpuBuf,
    /// `[senders (E) | receivers (E)]`
    sr: GpuBuf,
    /// `[send_ptr (N+1) | recv_ptr (N+1)]`
    csr_ptr: GpuBuf,
    /// `[send_idx (E) | recv_idx (E)]`
    csr_idx: GpuBuf,
    cond_biases: Vec<GpuBuf>,
    nodes: GpuBuf,
    edges: GpuBuf,
    /// `(N, 2H)` rows `[nodes W_sendᵀ | nodes W_recvᵀ]`
    p_sr: GpuBuf,
    sent_agg: GpuBuf,
    recv_agg: GpuBuf,
    node_mlp_in: GpuBuf,
    updated_nodes: GpuBuf,
    updated_edges: GpuBuf,
    tmp_sig_recv: GpuBuf,
    tmp_sig_send: GpuBuf,
    scratch_a: GpuBuf,
    scratch_b: GpuBuf,
    enc_node_norm_in: GpuBuf,
    enc_node_inv_rms: GpuBuf,
    enc_edge_cache: WgpuMlpNormCache,
    fast_caches: Vec<WgpuLayerFastCache>,
    checkpoints: Vec<WgpuLayerCheckpoint>,
    recomp_edge_cache: WgpuEdgeMlpCache,
    // Backward buffers
    d_nodes: GpuBuf,
    d_edges: GpuBuf,
    d_cut_dattn: GpuBuf,
    d_recv_agg: GpuBuf,
    d_sent_agg: GpuBuf,
    d_node_mlp_in: GpuBuf,
    d_updated_edges: GpuBuf,
    d_norm_tmp: GpuBuf,
    /// `(N, 2H)` rows `[d_h_send | d_h_recv]`
    d_hsr: GpuBuf,
    d_edge_in: GpuBuf,
    // Staging readback buffers
    rb_nodes: ReadbackBuf,
    rb_bwd: ReadbackBuf,
    host_nodes: Vec<f32>,
    host_d_edge_in: Vec<f32>,
    host_d_cutoffs: Vec<f32>,
}

impl WgpuWorkspace {
    fn new(layers: &[WgpuLayer], enc_edge_layers: usize) -> Self {
        let max_tail = layers.iter().map(|l| l.edge_tail.len()).max().unwrap_or(2);
        Self {
            node_in: GpuBuf::empty(),
            edge_in: GpuBuf::empty(),
            cutoffs: GpuBuf::empty(),
            sr: GpuBuf::empty(),
            csr_ptr: GpuBuf::empty(),
            csr_idx: GpuBuf::empty(),
            cond_biases: (0..layers.len()).map(|_| GpuBuf::empty()).collect(),
            nodes: GpuBuf::empty(),
            edges: GpuBuf::empty(),
            p_sr: GpuBuf::empty(),
            sent_agg: GpuBuf::empty(),
            recv_agg: GpuBuf::empty(),
            node_mlp_in: GpuBuf::empty(),
            updated_nodes: GpuBuf::empty(),
            updated_edges: GpuBuf::empty(),
            tmp_sig_recv: GpuBuf::empty(),
            tmp_sig_send: GpuBuf::empty(),
            scratch_a: GpuBuf::empty(),
            scratch_b: GpuBuf::empty(),
            enc_node_norm_in: GpuBuf::empty(),
            enc_node_inv_rms: GpuBuf::empty(),
            enc_edge_cache: WgpuMlpNormCache::new(enc_edge_layers),
            fast_caches: layers
                .iter()
                .map(|l| WgpuLayerFastCache::new(l.edge_tail.len(), l.node_mlp.layers.len()))
                .collect(),
            checkpoints: layers
                .iter()
                .map(|l| WgpuLayerCheckpoint::new(l.node_mlp.layers.len()))
                .collect(),
            recomp_edge_cache: WgpuEdgeMlpCache::new(max_tail),
            d_nodes: GpuBuf::empty(),
            d_edges: GpuBuf::empty(),
            d_cut_dattn: GpuBuf::empty(),
            d_recv_agg: GpuBuf::empty(),
            d_sent_agg: GpuBuf::empty(),
            d_node_mlp_in: GpuBuf::empty(),
            d_updated_edges: GpuBuf::empty(),
            d_norm_tmp: GpuBuf::empty(),
            d_hsr: GpuBuf::empty(),
            d_edge_in: GpuBuf::empty(),
            rb_nodes: ReadbackBuf::empty(),
            rb_bwd: ReadbackBuf::empty(),
            host_nodes: Vec::new(),
            host_d_edge_in: Vec::new(),
            host_d_cutoffs: Vec::new(),
        }
    }

    fn trim(&mut self) {
        for b in [
            &mut self.node_in,
            &mut self.edge_in,
            &mut self.cutoffs,
            &mut self.sr,
            &mut self.csr_ptr,
            &mut self.csr_idx,
            &mut self.nodes,
            &mut self.edges,
            &mut self.p_sr,
            &mut self.sent_agg,
            &mut self.recv_agg,
            &mut self.node_mlp_in,
            &mut self.updated_nodes,
            &mut self.updated_edges,
            &mut self.tmp_sig_recv,
            &mut self.tmp_sig_send,
            &mut self.scratch_a,
            &mut self.scratch_b,
            &mut self.enc_node_norm_in,
            &mut self.enc_node_inv_rms,
            &mut self.d_nodes,
            &mut self.d_edges,
            &mut self.d_cut_dattn,
            &mut self.d_recv_agg,
            &mut self.d_sent_agg,
            &mut self.d_node_mlp_in,
            &mut self.d_updated_edges,
            &mut self.d_norm_tmp,
            &mut self.d_hsr,
            &mut self.d_edge_in,
        ] {
            b.clear();
        }
        for c in &mut self.cond_biases {
            c.clear();
        }
        self.enc_edge_cache.clear();
        for f in &mut self.fast_caches {
            f.clear();
        }
        for c in &mut self.checkpoints {
            c.clear();
        }
        self.recomp_edge_cache.clear();
        self.rb_nodes.clear();
        self.rb_bwd.clear();
        for v in [
            &mut self.host_nodes,
            &mut self.host_d_edge_in,
            &mut self.host_d_cutoffs,
        ] {
            v.clear();
            v.shrink_to_fit();
        }
    }
}

struct PipelineEntry {
    id: u8,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

struct Pipelines {
    gemm_tiled: PipelineEntry,
    gemm_tall: PipelineEntry,
    gemm_skinny: PipelineEntry,
    add_bias: PipelineEntry,
    add_inplace: PipelineEntry,
    copy: PipelineEntry,
    zero: PipelineEntry,
    rms_norm_fwd: PipelineEntry,
    rms_norm_bwd: PipelineEntry,
    attn_fwd: PipelineEntry,
    seg_sum_fwd_one: PipelineEntry,
    seg_sum_dh0_both: PipelineEntry,
    node_concat3: PipelineEntry,
    node_split3: PipelineEntry,
    seg_sum_bwd_one: PipelineEntry,
}

fn make_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    id: u8,
    entry_point: &str,
    storage_readonly: &[bool],
) -> PipelineEntry {
    let mut entries = Vec::with_capacity(1 + storage_readonly.len());
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<Params>() as u64),
        },
        count: None,
    });
    for (i, &ro) in storage_readonly.iter().enumerate() {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: (i + 1) as u32,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: ro },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(entry_point),
        entries: &entries,
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(entry_point),
        bind_group_layouts: &[&layout],
        push_constant_ranges: &[],
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(entry_point),
        layout: Some(&pipeline_layout),
        module,
        entry_point: Some(entry_point),
        compilation_options: wgpu::PipelineCompilationOptions {
            // Every kernel writes its workgroup arrays before reading them.
            zero_initialize_workgroup_memory: false,
            ..Default::default()
        },
        cache: None,
    });
    PipelineEntry {
        id,
        layout,
        pipeline,
    }
}

impl Pipelines {
    fn new(device: &wgpu::Device, f16_weights: bool) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("orb-wgpu-kernels"),
            source: wgpu::ShaderSource::Wgsl(WGSL_SOURCE.into()),
        });
        let gemm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("orb-wgpu-gemm"),
            source: wgpu::ShaderSource::Wgsl(gemm_wgsl_source(f16_weights).into()),
        });
        // A, B, C, bias, pre, p_sr, sr
        const GEMM_RO: [bool; 7] = [true, true, false, true, false, true, true];
        let skinny = format!("k_gemm_nt_skinny{SKINNY_MT}");
        Self {
            gemm_tiled: make_pipeline(device, &gemm, 0, "k_gemm_nt_tiled", &GEMM_RO),
            gemm_tall: make_pipeline(device, &gemm, 1, "k_gemm_nt_tiled128", &GEMM_RO),
            gemm_skinny: make_pipeline(device, &gemm, 2, &skinny, &GEMM_RO),
            add_bias: make_pipeline(device, &module, 3, "k_add_bias", &[false, true]),
            add_inplace: make_pipeline(device, &module, 4, "k_add_inplace", &[false, true]),
            copy: make_pipeline(device, &module, 5, "k_copy", &[false, true]),
            zero: make_pipeline(device, &module, 6, "k_zero", &[false]),
            rms_norm_fwd: make_pipeline(
                device,
                &module,
                7,
                "k_rms_norm_fwd",
                &[true, true, false, false],
            ),
            rms_norm_bwd: make_pipeline(
                device,
                &module,
                8,
                "k_rms_norm_bwd",
                &[true, true, true, true, false],
            ),
            attn_fwd: make_pipeline(
                device,
                &module,
                9,
                "k_attn_fwd",
                &[true, true, false, false],
            ),
            seg_sum_fwd_one: make_pipeline(
                device,
                &module,
                10,
                "k_seg_sum_fwd_one",
                &[true, true, true, true, true, false],
            ),
            seg_sum_dh0_both: make_pipeline(
                device,
                &module,
                11,
                "k_seg_sum_dh0_both",
                &[true, true, true, false],
            ),
            node_concat3: make_pipeline(
                device,
                &module,
                12,
                "k_node_concat3",
                &[true, true, true, false],
            ),
            node_split3: make_pipeline(
                device,
                &module,
                13,
                "k_node_split3",
                &[true, false, false, false],
            ),
            seg_sum_bwd_one: make_pipeline(
                device,
                &module,
                14,
                "k_seg_sum_bwd_one",
                &[true, true, true, true, true, false, false, true],
            ),
        }
    }
}

fn dispatch_1d_grid(groups: u32) -> (u32, u32) {
    if groups == 0 {
        return (0, 0);
    }
    const MAX_X: u32 = 65535;
    if groups <= MAX_X {
        (groups, 1)
    } else {
        (MAX_X, groups.div_ceil(MAX_X))
    }
}

fn elementwise_grid(len: usize) -> (u32, u32) {
    dispatch_1d_grid((len as u32).div_ceil(256))
}

fn build_csr(n_nodes: usize, keys: &[usize], ptr: &mut Vec<u32>, idx: &mut Vec<u32>) {
    let base = ptr.len();
    ptr.resize(base + n_nodes + 1, 0);
    let p = &mut ptr[base..];
    for &k in keys {
        p[k + 1] += 1;
    }
    for i in 0..n_nodes {
        p[i + 1] += p[i];
    }
    let mut cursor = p[..n_nodes].to_vec();
    let ibase = idx.len();
    idx.resize(ibase + keys.len(), 0);
    for (e, &k) in keys.iter().enumerate() {
        idx[ibase + cursor[k] as usize] = e as u32;
        cursor[k] += 1;
    }
}

/// Fused GEMM epilogue: flag bits and the operands they read or write.
#[derive(Clone, Copy, Default)]
struct Epi<'a> {
    flags: u32,
    bias: Option<&'a GpuBuf>,
    pre: Option<&'a GpuBuf>,
    psr: Option<&'a GpuBuf>,
    sr: Option<&'a GpuBuf>,
}

impl<'a> Epi<'a> {
    fn bias(bias: &'a GpuBuf) -> Self {
        Self {
            flags: EPI_BIAS,
            bias: Some(bias),
            ..Default::default()
        }
    }

    /// `silu(x + bias)`, saving `x + bias` into `pre` when given.
    fn bias_silu(bias: &'a GpuBuf, pre: Option<&'a GpuBuf>) -> Self {
        Self {
            flags: EPI_BIAS | EPI_SILU | if pre.is_some() { EPI_SAVE_PRE } else { 0 },
            bias: Some(bias),
            pre,
            ..Default::default()
        }
    }

    fn silu_bwd(pre: &'a GpuBuf) -> Self {
        Self {
            flags: EPI_SILU_BWD,
            pre: Some(pre),
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GemmKernel {
    Skinny,
    Tiled,
    Tall,
}

/// GEMM kernel and workgroup grid for an `(m, n)` output.
fn gemm_kernel(m: usize, n: usize) -> (GemmKernel, u32, u32) {
    let (m32, n32) = (m as u32, n as u32);
    if m <= SKINNY_MAX_M {
        (GemmKernel::Skinny, m32.div_ceil(SKINNY_MT), n32.div_ceil(8))
    } else if m >= TALL_TILE_MIN_M {
        (GemmKernel::Tall, n32.div_ceil(64), m32.div_ceil(128))
    } else {
        (GemmKernel::Tiled, n32.div_ceil(64), m32.div_ceil(64))
    }
}

/// Parameter-ring slots for one forward or backward pass (shared, so both passes bind
/// the same ring buffer and reuse each other's cached bind groups).
fn param_slots(n_layers: usize) -> usize {
    n_layers * 96 + 160
}

type BindKey = (u8, [u64; 9]);

/// Bind groups keyed by pipeline and the ids of every bound buffer. Ids are never reused,
/// so a reallocated buffer simply misses the cache; entries left pointing at replaced
/// buffers are pruned shortly after allocations happen, so they don't keep old GPU
/// memory alive, while steady-state passes create no bind groups at all.
#[derive(Default)]
struct BindCache {
    groups: HashMap<BindKey, (wgpu::BindGroup, u64)>,
    /// Index of the current forward or backward pass.
    pass_idx: u64,
    /// `NEXT_BUF_ID` seen at the start of the previous pass.
    seen_alloc: u64,
    /// Last pass during which any GPU buffer was allocated.
    last_alloc_pass: u64,
    created: u64,
}

impl BindCache {
    fn begin_pass(&mut self) {
        self.pass_idx += 1;
        let now = NEXT_BUF_ID.load(Ordering::Relaxed);
        if now != self.seen_alloc {
            self.seen_alloc = now;
            self.last_alloc_pass = self.pass_idx - 1;
        }
        // Forward and backward passes alternate: an entry unused for two passes after
        // recent allocations references a replaced buffer (or a shape no longer in use).
        if self.pass_idx <= self.last_alloc_pass + 3 {
            let keep_from = self.pass_idx.saturating_sub(2);
            self.groups.retain(|_, (_, used)| *used >= keep_from);
        }
    }

    fn clear(&mut self) {
        self.groups.clear();
    }
}

/// Records one forward or backward pass: owns the command encoder, reuses cached bind
/// groups, and splits the work into several submissions when it grows large.
struct Recorder<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    pipes: &'a Pipelines,
    params: &'a mut ParamRing,
    bind_cache: &'a mut BindCache,
    dummy_ro: &'a GpuBuf,
    dummy_rw: &'a GpuBuf,
    label: &'static str,
    encoder: Option<wgpu::CommandEncoder>,
    pass: Option<wgpu::ComputePass<'static>>,
    pending_flops: f64,
}

impl Recorder<'_> {
    fn encoder(&mut self) -> &mut wgpu::CommandEncoder {
        self.pass = None;
        self.encoder.get_or_insert_with(|| {
            self.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some(self.label),
                })
        })
    }

    fn run(
        &mut self,
        entry: &PipelineEntry,
        p: Params,
        bufs: &[&GpuBuf],
        wx: u32,
        wy: u32,
    ) -> Result<(), OrbError> {
        if wx == 0 || wy == 0 {
            return Ok(());
        }
        let offset = self.params.push(p);
        let mut ids = [0u64; 9];
        ids[0] = self.params.buf.id;
        for (slot, b) in ids[1..].iter_mut().zip(bufs) {
            *slot = b.id;
        }
        let key = (entry.id, ids);
        let pass_idx = self.bind_cache.pass_idx;
        if let Some((_, used)) = self.bind_cache.groups.get_mut(&key) {
            *used = pass_idx;
        } else {
            let params_buf = self
                .params
                .buf
                .buf
                .as_ref()
                .ok_or_else(|| OrbError::Gpu("uninitialized parameter ring".into()))?;
            let mut entries = Vec::with_capacity(1 + bufs.len());
            entries.push(wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: params_buf,
                    offset: 0,
                    size: std::num::NonZeroU64::new(std::mem::size_of::<Params>() as u64),
                }),
            });
            for (i, b) in bufs.iter().enumerate() {
                entries.push(wgpu::BindGroupEntry {
                    binding: (i + 1) as u32,
                    resource: b.raw()?.as_entire_binding(),
                });
            }
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &entry.layout,
                entries: &entries,
            });
            self.bind_cache.created += 1;
            self.bind_cache.groups.insert(key, (bg, pass_idx));
        }
        if self.pass.is_none() {
            let label = self.label;
            let pass = self
                .encoder()
                .begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some(label),
                    timestamp_writes: None,
                })
                .forget_lifetime();
            self.pass = Some(pass);
        }
        let pass = self.pass.as_mut().expect("compute pass");
        pass.set_pipeline(&entry.pipeline);
        pass.set_bind_group(0, &self.bind_cache.groups[&key].0, &[offset]);
        pass.dispatch_workgroups(wx, wy, 1);
        Ok(())
    }

    fn elementwise(
        &mut self,
        entry: &PipelineEntry,
        p: Params,
        len: usize,
        bufs: &[&GpuBuf],
    ) -> Result<(), OrbError> {
        let (wx, wy) = elementwise_grid(len);
        self.run(entry, p, bufs, wx, wy)
    }

    /// `C(m, N) = A(m, K) Bᵀ (+ beta C)` with the fused epilogue `epi`.
    fn gemm(
        &mut self,
        m: usize,
        a: &GpuBuf,
        w: &GpuWeight,
        c: &GpuBuf,
        beta: f32,
        epi: Epi<'_>,
    ) -> Result<(), OrbError> {
        let (n, k) = (w.rows, w.k);
        if m == 0 || n == 0 || k == 0 {
            return Ok(());
        }
        let pipes = self.pipes;
        let (kernel, wx, wy) = gemm_kernel(m, n);
        let entry = match kernel {
            GemmKernel::Skinny => &pipes.gemm_skinny,
            GemmKernel::Tiled => &pipes.gemm_tiled,
            GemmKernel::Tall => &pipes.gemm_tall,
        };
        self.pending_flops += 2.0 * (m * n * k) as f64;
        let (ro, rw) = (self.dummy_ro, self.dummy_rw);
        self.run(
            entry,
            Params {
                p0: m as u32,
                p1: n as u32,
                p2: k as u32,
                p3: epi.flags,
                f0: beta,
                ..Default::default()
            },
            &[
                a,
                &w.buf,
                c,
                epi.bias.unwrap_or(ro),
                epi.pre.unwrap_or(rw),
                epi.psr.unwrap_or(ro),
                epi.sr.unwrap_or(ro),
            ],
            wx,
            wy,
        )
    }

    /// Submit what has been recorded so far once it exceeds the per-submission budget.
    fn maybe_split(&mut self) -> Result<(), OrbError> {
        if self.pending_flops >= SUBMIT_FLOP_BUDGET {
            self.submit()?;
        }
        Ok(())
    }

    fn submit(&mut self) -> Result<(), OrbError> {
        self.pass = None;
        self.params.flush(self.queue)?;
        if let Some(encoder) = self.encoder.take() {
            self.queue.submit(Some(encoder.finish()));
        }
        self.pending_flops = 0.0;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn rms_norm_fwd(
        &mut self,
        x: &GpuBuf,
        w: &GpuBuf,
        y: &GpuBuf,
        inv_rms: &GpuBuf,
        rows: usize,
        dim: usize,
        eps: f32,
    ) -> Result<(), OrbError> {
        let (wx, wy) = dispatch_1d_grid(rows as u32);
        let pipes = self.pipes;
        self.run(
            &pipes.rms_norm_fwd,
            Params {
                p0: rows as u32,
                p1: dim as u32,
                f0: eps,
                ..Default::default()
            },
            &[x, w, y, inv_rms],
            wx,
            wy,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn rms_norm_bwd(
        &mut self,
        x: &GpuBuf,
        w: &GpuBuf,
        inv_rms: &GpuBuf,
        dy: &GpuBuf,
        dx: &GpuBuf,
        rows: usize,
        dim: usize,
    ) -> Result<(), OrbError> {
        let (wx, wy) = dispatch_1d_grid(rows as u32);
        let pipes = self.pipes;
        self.run(
            &pipes.rms_norm_bwd,
            Params {
                p0: rows as u32,
                p1: dim as u32,
                ..Default::default()
            },
            &[x, w, inv_rms, dy, dx],
            wx,
            wy,
        )
    }

    /// `out = RMSNorm(MLP(input))`, optionally caching pre-activations for backward.
    #[allow(clippy::too_many_arguments)]
    fn mlp_norm_fwd(
        &mut self,
        mn: &WgpuMlpNorm,
        input: &GpuBuf,
        rows: usize,
        out: &mut GpuBuf,
        scratch_a: &mut GpuBuf,
        scratch_b: &mut GpuBuf,
        cache: Option<&mut WgpuMlpNormCache>,
        tmp_norm_in: &mut GpuBuf,
        tmp_inv_rms: &mut GpuBuf,
    ) -> Result<(), OrbError> {
        if rows == 0 {
            return Ok(());
        }
        let device = self.device;
        let n_lin = mn.layers.len();
        let (mut pre_acts, norm_in, inv_rms) = match cache {
            Some(c) => (Some(&mut c.pre_acts), &mut c.norm_in, &mut c.inv_rms),
            None => (None, tmp_norm_in, tmp_inv_rms),
        };
        let mut cur: u8 = 0; // 0 = input, 1 = scratch_a, 2 = scratch_b
        for (idx, lin) in mn.layers.iter().enumerate() {
            if idx + 1 == n_lin {
                norm_in.ensure_f32(device, rows * lin.out_dim)?;
                let src = match cur {
                    0 => input,
                    1 => &*scratch_a,
                    _ => &*scratch_b,
                };
                self.gemm(rows, src, &lin.fwd, norm_in, 0.0, Epi::bias(&lin.bias))?;
            } else {
                let dst_is_a = cur != 1;
                if dst_is_a {
                    scratch_a.ensure_f32(device, rows * lin.out_dim)?;
                } else {
                    scratch_b.ensure_f32(device, rows * lin.out_dim)?;
                }
                let (src, dst) = if dst_is_a {
                    (if cur == 0 { input } else { &*scratch_b }, &*scratch_a)
                } else {
                    (&*scratch_a, &*scratch_b)
                };
                let pre = match pre_acts.as_deref_mut() {
                    Some(pres) => {
                        pres[idx].ensure_f32(device, rows * lin.out_dim)?;
                        Some(&pres[idx])
                    }
                    None => None,
                };
                self.gemm(
                    rows,
                    src,
                    &lin.fwd,
                    dst,
                    0.0,
                    Epi::bias_silu(&lin.bias, pre),
                )?;
                cur = if dst_is_a { 1 } else { 2 };
            }
        }
        out.ensure_f32(device, rows * mn.norm_dim)?;
        inv_rms.ensure_f32(device, rows)?;
        self.rms_norm_fwd(
            norm_in,
            &mn.norm_weight,
            out,
            inv_rms,
            rows,
            mn.norm_dim,
            mn.norm_eps,
        )
    }

    /// Backward through `RMSNorm(MLP(x))`: `dx_out = d/dx` given `dy`.
    #[allow(clippy::too_many_arguments)]
    fn mlp_norm_bwd(
        &mut self,
        mn: &WgpuMlpNorm,
        cache: &WgpuMlpNormCache,
        dy: &GpuBuf,
        rows: usize,
        dx_out: &mut GpuBuf,
        d_norm_tmp: &mut GpuBuf,
        scratch_a: &mut GpuBuf,
        scratch_b: &mut GpuBuf,
    ) -> Result<(), OrbError> {
        if rows == 0 {
            return Ok(());
        }
        let device = self.device;
        d_norm_tmp.ensure_f32(device, rows * mn.norm_dim)?;
        self.rms_norm_bwd(
            &cache.norm_in,
            &mn.norm_weight,
            &cache.inv_rms,
            dy,
            d_norm_tmp,
            rows,
            mn.norm_dim,
        )?;
        let mut cur: u8 = 0; // 0 = d_norm_tmp, 1 = scratch_a, 2 = scratch_b
        for idx in (0..mn.layers.len()).rev() {
            let lin = &mn.layers[idx];
            let len = rows * lin.in_dim;
            let dst_kind: u8 = if idx == 0 {
                3
            } else if cur == 1 {
                2
            } else {
                1
            };
            match dst_kind {
                1 => scratch_a.ensure_f32(device, len)?,
                2 => scratch_b.ensure_f32(device, len)?,
                _ => dx_out.ensure_f32(device, len)?,
            }
            let src = match cur {
                0 => &*d_norm_tmp,
                1 => &*scratch_a,
                _ => &*scratch_b,
            };
            let dst = match dst_kind {
                1 => &*scratch_a,
                2 => &*scratch_b,
                _ => &*dx_out,
            };
            let epi = if idx > 0 {
                Epi::silu_bwd(&cache.pre_acts[idx - 1])
            } else {
                Epi::default()
            };
            self.gemm(rows, src, lin.bwd()?, dst, 0.0, epi)?;
            cur = dst_kind;
        }
        Ok(())
    }

    /// Edge MLP forward: `out = RMSNorm(tail(silu(e W_eᵀ + b + p_send[s] + p_recv[r])))`.
    #[allow(clippy::too_many_arguments)]
    fn edge_mlp_fwd(
        &mut self,
        layer: &WgpuLayer,
        nodes: &GpuBuf,
        edges: &GpuBuf,
        sr: &GpuBuf,
        n_nodes: usize,
        n_edges: usize,
        p_sr: &mut GpuBuf,
        scratch_a: &mut GpuBuf,
        scratch_b: &mut GpuBuf,
        out: &mut GpuBuf,
        cache: &mut WgpuEdgeMlpCache,
        save_pre: bool,
    ) -> Result<(), OrbError> {
        if n_edges == 0 {
            return Ok(());
        }
        let device = self.device;
        let h = layer.edge_h;
        p_sr.ensure_f32(device, n_nodes * 2 * h)?;
        self.gemm(n_nodes, nodes, &layer.w_sr, p_sr, 0.0, Epi::default())?;

        scratch_a.ensure_f32(device, n_edges * h)?;
        if save_pre {
            cache.pre0.ensure_f32(device, n_edges * h)?;
        }
        let mut epi = Epi::bias_silu(&layer.edge_bias0, save_pre.then_some(&cache.pre0));
        epi.flags |= EPI_GATHER;
        epi.psr = Some(p_sr);
        epi.sr = Some(sr);
        self.gemm(n_edges, edges, &layer.w_edge, scratch_a, 0.0, epi)?;

        let n_tail = layer.edge_tail.len();
        let mut cur_is_a = true;
        for (idx, lin) in layer.edge_tail.iter().enumerate() {
            let src = if cur_is_a { &*scratch_a } else { &*scratch_b };
            if idx + 1 == n_tail {
                cache.norm_in.ensure_f32(device, n_edges * lin.out_dim)?;
                let src = if cur_is_a { &*scratch_a } else { &*scratch_b };
                self.gemm(
                    n_edges,
                    src,
                    &lin.fwd,
                    &cache.norm_in,
                    0.0,
                    Epi::bias(&lin.bias),
                )?;
            } else {
                let _ = src;
                if cur_is_a {
                    scratch_b.ensure_f32(device, n_edges * lin.out_dim)?;
                } else {
                    scratch_a.ensure_f32(device, n_edges * lin.out_dim)?;
                }
                if save_pre {
                    cache.tail_pre[idx].ensure_f32(device, n_edges * lin.out_dim)?;
                }
                let (src, dst) = if cur_is_a {
                    (&*scratch_a, &*scratch_b)
                } else {
                    (&*scratch_b, &*scratch_a)
                };
                let pre = save_pre.then_some(&cache.tail_pre[idx]);
                self.gemm(
                    n_edges,
                    src,
                    &lin.fwd,
                    dst,
                    0.0,
                    Epi::bias_silu(&lin.bias, pre),
                )?;
                cur_is_a = !cur_is_a;
            }
        }

        out.ensure_f32(device, n_edges * layer.edge_norm_dim)?;
        cache.inv_rms.ensure_f32(device, n_edges)?;
        self.rms_norm_fwd(
            &cache.norm_in,
            &layer.edge_norm_w,
            out,
            &cache.inv_rms,
            n_edges,
            layer.edge_norm_dim,
            layer.edge_norm_eps,
        )
    }

    /// Edge MLP backward from `dy`: accumulates into `d_edges` (together with the
    /// attention-gate gradient held in `d_cut_dattn`) and into `d_nodes`.
    #[allow(clippy::too_many_arguments)]
    fn edge_mlp_bwd(
        &mut self,
        layer: &WgpuLayer,
        cache: &WgpuEdgeMlpCache,
        dy: &GpuBuf,
        n_nodes: usize,
        n_edges: usize,
        csr_ptr: &GpuBuf,
        csr_idx: &GpuBuf,
        d_edges: &GpuBuf,
        d_nodes: &GpuBuf,
        d_cut_dattn: &GpuBuf,
        d_norm_tmp: &mut GpuBuf,
        scratch_a: &mut GpuBuf,
        scratch_b: &mut GpuBuf,
        d_hsr: &mut GpuBuf,
    ) -> Result<(), OrbError> {
        if n_edges == 0 {
            return Ok(());
        }
        let device = self.device;
        let h = layer.edge_h;
        d_norm_tmp.ensure_f32(device, n_edges * layer.edge_norm_dim)?;
        self.rms_norm_bwd(
            &cache.norm_in,
            &layer.edge_norm_w,
            &cache.inv_rms,
            dy,
            d_norm_tmp,
            n_edges,
            layer.edge_norm_dim,
        )?;

        // Through the tail; every product also applies the SiLU derivative of the layer
        // below (the first edge layer's pre-activation for the last step).
        let mut cur: u8 = 0; // 0 = d_norm_tmp, 1 = scratch_a, 2 = scratch_b
        for idx in (0..layer.edge_tail.len()).rev() {
            let lin = &layer.edge_tail[idx];
            let dst_is_a = cur != 1;
            if dst_is_a {
                scratch_a.ensure_f32(device, n_edges * lin.in_dim)?;
            } else {
                scratch_b.ensure_f32(device, n_edges * lin.in_dim)?;
            }
            let src = match cur {
                0 => &*d_norm_tmp,
                1 => &*scratch_a,
                _ => &*scratch_b,
            };
            let dst = if dst_is_a { &*scratch_a } else { &*scratch_b };
            let pre = if idx > 0 {
                &cache.tail_pre[idx - 1]
            } else {
                &cache.pre0
            };
            self.gemm(n_edges, src, lin.bwd()?, dst, 0.0, Epi::silu_bwd(pre))?;
            cur = if dst_is_a { 1 } else { 2 };
        }
        let d_h0 = if cur == 1 { &*scratch_a } else { &*scratch_b };

        // d_edges += d_h0 W_edge + d_attn W_attn
        let epi = Epi {
            flags: EPI_ATTN,
            bias: Some(&layer.attn_weight),
            pre: Some(d_cut_dattn),
            ..Default::default()
        };
        self.gemm(n_edges, d_h0, &layer.w_edge_t, d_edges, 1.0, epi)?;

        // d_nodes += [seg_send(d_h0) | seg_recv(d_h0)] [W_send; W_recv]
        d_hsr.ensure_f32(device, n_nodes * 2 * h)?;
        let pipes = self.pipes;
        self.elementwise(
            &pipes.seg_sum_dh0_both,
            Params {
                p0: n_nodes as u32,
                p1: h as u32,
                p2: n_edges as u32,
                ..Default::default()
            },
            n_nodes * 2 * h,
            &[d_h0, csr_ptr, csr_idx, d_hsr],
        )?;
        self.gemm(n_nodes, d_hsr, &layer.w_sr_t, d_nodes, 1.0, Epi::default())
    }

    /// `sent_agg` / `recv_agg` segment sums of the gated updated edges.
    #[allow(clippy::too_many_arguments)]
    fn seg_sums_fwd(
        &mut self,
        updated_edges: &GpuBuf,
        sig_send: &GpuBuf,
        sig_recv: &GpuBuf,
        cutoffs: &GpuBuf,
        csr_ptr: &GpuBuf,
        csr_idx: &GpuBuf,
        sent_agg: &GpuBuf,
        recv_agg: &GpuBuf,
        n_nodes: usize,
        n_edges: usize,
        d: usize,
    ) -> Result<(), OrbError> {
        let pipes = self.pipes;
        for (dir, sig, out) in [(0u32, sig_send, sent_agg), (1u32, sig_recv, recv_agg)] {
            self.elementwise(
                &pipes.seg_sum_fwd_one,
                Params {
                    p0: n_nodes as u32,
                    p1: d as u32,
                    p2: dir,
                    p3: n_edges as u32,
                    ..Default::default()
                },
                n_nodes * d,
                &[updated_edges, sig, cutoffs, csr_ptr, csr_idx, out],
            )?;
        }
        Ok(())
    }
}

/// Wall-clock time (median of 3, ms) for `reps` back-to-back sequences of NT GEMMs
/// `(m, n, k)` recorded into one submission with the runner's own kernels, FP16 weights
/// and device limits. Used by the `Auto` CPU-vs-GPU probe; `None` if the adapter cannot
/// run the kernels.
pub(crate) fn time_gemm_sequence(
    adapter: &wgpu::Adapter,
    shapes: &[(usize, usize, usize)],
    reps: usize,
) -> Option<f64> {
    let (device, queue) = request_mlip_device(adapter, "reshiki-mlip-probe").ok()?;
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    device.push_error_scope(wgpu::ErrorFilter::Internal);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("reshiki-mlip-probe-gemm"),
        source: wgpu::ShaderSource::Wgsl(gemm_wgsl_source(true).into()),
    });
    const GEMM_RO: [bool; 7] = [true, true, false, true, false, true, true];
    let used = |kind: GemmKernel| shapes.iter().any(|&(m, n, _)| gemm_kernel(m, n).0 == kind);
    let skinny = format!("k_gemm_nt_skinny{SKINNY_MT}");
    let pipes: Vec<(GemmKernel, PipelineEntry)> = [
        (GemmKernel::Skinny, skinny.as_str()),
        (GemmKernel::Tiled, "k_gemm_nt_tiled"),
        (GemmKernel::Tall, "k_gemm_nt_tiled128"),
    ]
    .into_iter()
    .enumerate()
    .filter(|(_, (kind, _))| used(*kind))
    .map(|(id, (kind, ep))| {
        (
            kind,
            make_pipeline(&device, &module, id as u8, ep, &GEMM_RO),
        )
    })
    .collect();

    let mut params = ParamRing::new(device.limits().min_uniform_buffer_offset_alignment);
    params.ensure_capacity_for(&device, shapes.len());
    let dummy_ro = GpuBuf::from_bytes(&device, &queue, &[0u8; 16], "probe-dummy-ro");
    let dummy_rw = GpuBuf::from_bytes(&device, &queue, &[0u8; 16], "probe-dummy-rw");
    let mut bind_groups = Vec::with_capacity(shapes.len());
    // Keep every operand alive until the bind groups are dropped.
    let mut operands = Vec::with_capacity(3 * shapes.len());
    for (i, &(m, n, k)) in shapes.iter().enumerate() {
        // Deterministic non-zero inputs so nothing short-circuits on zeros.
        let a: Vec<f32> = (0..m * k)
            .map(|j| (((j * 37 + 11 + i) % 997) as f32) * 0.002 - 1.0)
            .collect();
        let w: Vec<u16> = (0..n * k)
            .map(|j| 0x3800 + ((j * 53 + 7) % 991) as u16)
            .collect();
        let a = GpuBuf::from_f32(&device, &queue, &a, "probe-a");
        let w = HostMat::F16(w).upload(&device, &queue, n, k, "probe-w");
        let mut c = GpuBuf::empty();
        c.ensure_f32(&device, m * n).ok()?;
        let (kind, wx, wy) = gemm_kernel(m, n);
        let entry = &pipes.iter().find(|(kk, _)| *kk == kind)?.1;
        let offset = params.push(Params {
            p0: m as u32,
            p1: n as u32,
            p2: k as u32,
            ..Default::default()
        });
        let storage = [&a, &w.buf, &c, &dummy_ro, &dummy_rw, &dummy_ro, &dummy_ro];
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: params.buf.buf.as_ref()?,
                offset: 0,
                size: std::num::NonZeroU64::new(std::mem::size_of::<Params>() as u64),
            }),
        }];
        for (slot, b) in storage.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry {
                binding: slot as u32 + 1,
                resource: b.raw().ok()?.as_entire_binding(),
            });
        }
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &entry.layout,
            entries: &entries,
        });
        bind_groups.push((&entry.pipeline, bg, offset, wx, wy));
        operands.push((a, w, c));
    }
    params.flush(&queue).ok()?;

    let run = |reps: usize| -> Option<f64> {
        let t0 = std::time::Instant::now();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("probe-enc"),
        });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: None,
                timestamp_writes: None,
            });
            for _ in 0..reps {
                for (pipeline, bg, offset, wx, wy) in &bind_groups {
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, bg, &[*offset]);
                    pass.dispatch_workgroups(*wx, *wy, 1);
                }
            }
        }
        queue.submit(Some(enc.finish()));
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        Some(t0.elapsed().as_secs_f64() * 1e3)
    };

    // One sequence finishes lazy driver compilation even on slow iGPUs.
    let warmup_ms = run(1)?;
    let internal_err = pollster::block_on(device.pop_error_scope());
    let validation_err = pollster::block_on(device.pop_error_scope());
    if validation_err.is_some() || internal_err.is_some() {
        return None;
    }
    // A very slow adapter already lost; don't stall startup measuring it precisely.
    if warmup_ms * reps as f64 > 400.0 {
        return Some(warmup_ms * reps as f64);
    }
    // Integrated GPUs idle at a low clock and need ~100 ms of sustained load to ramp up,
    // which real optimizations and Hessians provide: keep the workload running for at
    // least 150 ms and until the timing stops improving (bounded), then take the median
    // of three.
    let mut prev = run(reps)?;
    let mut spent = prev;
    while spent < 400.0 {
        let t = run(reps)?;
        spent += t;
        let improving = t < 0.97 * prev;
        prev = t;
        if spent >= 150.0 && !improving {
            break;
        }
    }
    let mut samples = [prev, run(reps)?, run(reps)?];
    samples.sort_by(f64::total_cmp);
    Some(samples[1])
}

pub use crate::gemm::{WgpuAdapterSummary, probe_wgpu_adapter as probe_adapter};

pub struct WgpuRunner {
    device: wgpu::Device,
    queue: wgpu::Queue,
    device_name: String,
    backend_name: String,
    pipelines: Pipelines,
    encoder_node: WgpuMlpNorm,
    encoder_edge: WgpuMlpNorm,
    layers: Vec<WgpuLayer>,
    params: ParamRing,
    bind_cache: BindCache,
    dummy_ro: GpuBuf,
    dummy_rw: GpuBuf,
    ws: WgpuWorkspace,
    /// Widest per-row activation of any GEMM (scratch buffers hold `rows x max_width`).
    max_width: usize,
    /// Widest RMSNorm (sizes the norm-gradient scratch).
    max_norm_dim: usize,
}

/// Request a device whose limits cover every kernel (8 storage buffers per stage).
pub(crate) fn request_mlip_device(
    adapter: &wgpu::Adapter,
    label: &str,
) -> Result<(wgpu::Device, wgpu::Queue), OrbError> {
    let adapter_limits = adapter.limits();
    if adapter_limits.max_storage_buffers_per_shader_stage < 8 {
        return Err(OrbError::Gpu(format!(
            "wgpu adapter supports only {} storage buffers per stage (need >= 8)",
            adapter_limits.max_storage_buffers_per_shader_stage
        )));
    }
    let mut required_limits = wgpu::Limits::downlevel_defaults();
    required_limits.max_storage_buffer_binding_size =
        adapter_limits.max_storage_buffer_binding_size;
    required_limits.max_buffer_size = adapter_limits.max_buffer_size;
    required_limits.max_compute_workgroup_storage_size =
        adapter_limits.max_compute_workgroup_storage_size.min(16384);
    required_limits.max_compute_invocations_per_workgroup = 256;
    required_limits.max_compute_workgroup_size_x = 256;
    required_limits.max_compute_workgroup_size_y = 256;
    required_limits.max_storage_buffers_per_shader_stage = 8;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some(label),
        required_features: wgpu::Features::empty(),
        required_limits,
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
    }))
    .map_err(|e| OrbError::Gpu(format!("failed to create wgpu device: {e}")))
}

impl WgpuRunner {
    pub fn new(weights: &OrbWeights) -> Result<Self, OrbError> {
        Self::new_for_device(weights, crate::gemm::ComputeDevice::Gpu, 1)
    }

    /// Initialize a `wgpu` runner for the requested `ComputeDevice`.
    ///
    /// In `ComputeDevice::Auto`, runs (or reads from disk cache) a one-shot GEMM
    /// micro-probe comparing this adapter against `faer` CPU *before* compiling all
    /// GNN shaders or uploading model weights. If CPU is faster, returns `Err` so
    /// `OrbModel::from_device` falls back immediately to CPU with zero GPU startup cost.
    pub fn new_for_device(
        weights: &OrbWeights,
        device_pref: crate::gemm::ComputeDevice,
        cpu_threads: usize,
    ) -> Result<Self, OrbError> {
        let (dims_ok, all_f16) = weight_layout(weights);
        if !dims_ok {
            return Err(OrbError::Gpu(
                "model dimensions are not supported by the wgpu GEMM kernels".into(),
            ));
        }
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: crate::gemm::wgpu_backends(),
            ..Default::default()
        });
        let auto = device_pref == crate::gemm::ComputeDevice::Auto;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .map_err(|e| {
            if auto {
                crate::gpu_probe::store_auto_hint(cpu_threads, false, None);
            }
            OrbError::Gpu(format!("no compatible wgpu GPU adapter: {e}"))
        })?;

        let info = adapter.get_info();
        if matches!(
            info.device_type,
            wgpu::DeviceType::Cpu | wgpu::DeviceType::VirtualGpu
        ) {
            if auto {
                crate::gpu_probe::store_auto_hint(cpu_threads, false, Some(&info.name));
            }
            return Err(OrbError::Gpu(
                "skipping software/virtual wgpu adapter (CPU faer is faster)".into(),
            ));
        }

        if auto {
            let verdict = crate::gpu_probe::evaluate_wgpu_adapter(&adapter, cpu_threads);
            if !verdict.prefer_gpu {
                return Err(OrbError::Gpu(format!(
                    "skipping slower wgpu adapter {} ({:.1} ms vs {:.1} ms CPU)",
                    info.name, verdict.gpu_ms, verdict.cpu_ms
                )));
            }
        }

        let (device, queue) = request_mlip_device(&adapter, "reshiki-mlip-wgpu")?;

        device.push_error_scope(wgpu::ErrorFilter::Validation);
        device.push_error_scope(wgpu::ErrorFilter::Internal);
        let pipelines = Pipelines::new(&device, all_f16);
        let internal_err = pollster::block_on(device.pop_error_scope());
        let validation_err = pollster::block_on(device.pop_error_scope());
        if let Some(err) = validation_err.or(internal_err) {
            return Err(OrbError::Gpu(format!(
                "failed to compile wgpu compute pipelines: {err}"
            )));
        }
        let encoder_node =
            WgpuMlpNorm::from_mlp_norm(&device, &queue, &weights.encoder_node, all_f16, false);
        let encoder_edge =
            WgpuMlpNorm::from_mlp_norm(&device, &queue, &weights.encoder_edge, all_f16, true);
        let layers: Vec<WgpuLayer> = weights
            .gnn_stacks
            .iter()
            .map(|l| WgpuLayer::from_interaction(&device, &queue, l, all_f16))
            .collect();
        let params = ParamRing::new(device.limits().min_uniform_buffer_offset_alignment);
        let ws = WgpuWorkspace::new(&layers, encoder_edge.layers.len());
        let mlps = || {
            [&encoder_node, &encoder_edge]
                .into_iter()
                .chain(layers.iter().map(|l| &l.node_mlp))
        };
        let max_width = mlps()
            .flat_map(|mn| mn.layers.iter())
            .chain(layers.iter().flat_map(|l| l.edge_tail.iter()))
            .map(|lin| lin.in_dim.max(lin.out_dim))
            .chain(layers.iter().map(|l| 2 * l.edge_h))
            .max()
            .unwrap_or(0);
        let max_norm_dim = mlps()
            .map(|mn| mn.norm_dim)
            .chain(layers.iter().map(|l| l.edge_norm_dim))
            .max()
            .unwrap_or(0);
        let dummy_ro = GpuBuf::from_bytes(&device, &queue, &[0u8; 16], "orb-dummy-ro");
        let dummy_rw = GpuBuf::from_bytes(&device, &queue, &[0u8; 16], "orb-dummy-rw");
        let backend_name = match info.backend {
            wgpu::Backend::Vulkan => "Vulkan",
            wgpu::Backend::Metal => "Metal",
            wgpu::Backend::Dx12 => "DX12",
            wgpu::Backend::Gl => "OpenGL",
            _ => "GPU",
        }
        .to_owned();

        Ok(Self {
            device,
            queue,
            device_name: info.name,
            backend_name,
            pipelines,
            encoder_node,
            encoder_edge,
            layers,
            params,
            bind_cache: BindCache::default(),
            dummy_ro,
            dummy_rw,
            ws,
            max_width,
            max_norm_dim,
        })
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn backend_name(&self) -> &str {
        &self.backend_name
    }

    /// Bind groups created so far (steady-state evaluations add none).
    pub fn bind_groups_created(&self) -> u64 {
        self.bind_cache.created
    }

    pub fn trim_workspace(&mut self) {
        self.ws.trim();
        self.bind_cache.clear();
    }

    fn readback(
        device: &wgpu::Device,
        rb: &wgpu::Buffer,
        n_elems: usize,
        mut sink: impl FnMut(&[f32]),
    ) -> Result<(), OrbError> {
        let byte_len = (n_elems * 4) as u64;
        let slice = rb.slice(0..byte_len);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| OrbError::Gpu(format!("wgpu device poll failed: {e}")))?;
        rx.recv()
            .map_err(|e| OrbError::Gpu(format!("wgpu readback channel failed: {e}")))?
            .map_err(|e| OrbError::Gpu(format!("wgpu map_async failed: {e}")))?;
        {
            let mapped = slice.get_mapped_range();
            sink(bytemuck::cast_slice(&mapped));
        }
        rb.unmap();
        Ok(())
    }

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
        let max_dim = self.max_width.max(128).max(3 * d);
        if n_edges
            .max(n_nodes)
            .checked_mul(max_dim)
            .is_none_or(|v| v > u32::MAX as usize)
        {
            return Err(OrbError::Gpu(format!(
                "graph batch (n_nodes={n_nodes}, n_edges={n_edges}, max_dim={max_dim}) exceeds 32-bit GPU index limit"
            )));
        }

        self.bind_cache.begin_pass();
        let use_checkpoint = need_bwd && memory_mode == MemoryMode::Checkpoint;
        let n_layers = self.layers.len();
        let device = &self.device;
        let queue = &self.queue;
        let ws = &mut self.ws;

        ws.node_in.ensure_f32(device, n_nodes * d)?;
        queue.write_buffer(ws.node_in.raw()?, 0, bytemuck::cast_slice(node_in));

        if n_edges > 0 {
            ws.edge_in.ensure_f32(device, n_edges * 128)?;
            queue.write_buffer(ws.edge_in.raw()?, 0, bytemuck::cast_slice(edge_in));
            ws.cutoffs.ensure_f32(device, n_edges)?;
            queue.write_buffer(ws.cutoffs.raw()?, 0, bytemuck::cast_slice(cutoffs));

            let sr: Vec<u32> = senders.iter().chain(receivers).map(|&s| s as u32).collect();
            ws.sr.ensure_u32(device, 2 * n_edges)?;
            queue.write_buffer(ws.sr.raw()?, 0, bytemuck::cast_slice(&sr));

            let mut ptr = Vec::with_capacity(2 * (n_nodes + 1));
            let mut idx = Vec::with_capacity(2 * n_edges);
            build_csr(n_nodes, senders, &mut ptr, &mut idx);
            build_csr(n_nodes, receivers, &mut ptr, &mut idx);
            ws.csr_ptr.ensure_u32(device, ptr.len())?;
            ws.csr_idx.ensure_u32(device, idx.len())?;
            queue.write_buffer(ws.csr_ptr.raw()?, 0, bytemuck::cast_slice(&ptr));
            queue.write_buffer(ws.csr_idx.raw()?, 0, bytemuck::cast_slice(&idx));
        }

        for (i, cb_opt) in cond_biases.iter().enumerate().take(n_layers) {
            if let Some(cb) = cb_opt {
                ws.cond_biases[i].ensure_f32(device, cb.len())?;
                queue.write_buffer(ws.cond_biases[i].raw()?, 0, bytemuck::cast_slice(cb));
            }
        }

        // Size the ping-pong scratch for the widest activation up front, so it is never
        // reallocated mid-pass (which would orphan bind groups made earlier in the pass).
        let rows = n_nodes.max(n_edges);
        ws.scratch_a.ensure_f32(device, rows * self.max_width)?;
        ws.scratch_b.ensure_f32(device, rows * self.max_width)?;
        ws.nodes.ensure_f32(device, n_nodes * d)?;
        ws.sent_agg.ensure_f32(device, n_nodes * d)?;
        ws.recv_agg.ensure_f32(device, n_nodes * d)?;
        ws.node_mlp_in.ensure_f32(device, n_nodes * 3 * d)?;
        ws.updated_nodes.ensure_f32(device, n_nodes * d)?;
        if n_edges > 0 {
            ws.edges.ensure_f32(device, n_edges * d)?;
            ws.updated_edges.ensure_f32(device, n_edges * d)?;
        }

        self.params.reset();
        self.params
            .ensure_capacity_for(device, param_slots(self.layers.len()));

        let mut rec = Recorder {
            device,
            queue,
            pipes: &self.pipelines,
            params: &mut self.params,
            bind_cache: &mut self.bind_cache,
            dummy_ro: &self.dummy_ro,
            dummy_rw: &self.dummy_rw,
            label: "orb-wgpu-fwd",
            encoder: None,
            pass: None,
            pending_flops: 0.0,
        };
        let pipes = &self.pipelines;

        rec.mlp_norm_fwd(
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
        if n_edges > 0 {
            rec.mlp_norm_fwd(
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

        for (layer_idx, layer) in self.layers.iter().enumerate() {
            if cond_biases.get(layer_idx).is_some_and(Option::is_some) {
                let len = n_nodes * d;
                if cond_per_node {
                    rec.elementwise(
                        &pipes.add_inplace,
                        Params {
                            p0: len as u32,
                            ..Default::default()
                        },
                        len,
                        &[&ws.nodes, &ws.cond_biases[layer_idx]],
                    )?;
                } else {
                    rec.elementwise(
                        &pipes.add_bias,
                        Params {
                            p0: n_nodes as u32,
                            p1: d as u32,
                            ..Default::default()
                        },
                        len,
                        &[&ws.nodes, &ws.cond_biases[layer_idx]],
                    )?;
                }
            }

            if use_checkpoint {
                let ckpt = &mut ws.checkpoints[layer_idx];
                ckpt.nodes_c.ensure_f32(device, n_nodes * d)?;
                let len = n_nodes * d;
                rec.elementwise(
                    &pipes.copy,
                    Params {
                        p0: len as u32,
                        ..Default::default()
                    },
                    len,
                    &[&ckpt.nodes_c, &ws.nodes],
                )?;
                if n_edges > 0 {
                    ckpt.edges_in.ensure_f32(device, n_edges * d)?;
                    let len = n_edges * d;
                    rec.elementwise(
                        &pipes.copy,
                        Params {
                            p0: len as u32,
                            ..Default::default()
                        },
                        len,
                        &[&ckpt.edges_in, &ws.edges],
                    )?;
                }
            }

            // Where this layer's gates, edge-MLP activations and updated edges live:
            // per-layer caches in Fast mode, shared scratch otherwise.
            let fast = need_bwd && !use_checkpoint;
            if n_edges > 0 {
                let (sig_recv, sig_send) = if fast {
                    let fc = &mut ws.fast_caches[layer_idx];
                    fc.sig_recv.ensure_f32(device, n_edges)?;
                    fc.sig_send.ensure_f32(device, n_edges)?;
                    (&fc.sig_recv, &fc.sig_send)
                } else if use_checkpoint {
                    let ckpt = &mut ws.checkpoints[layer_idx];
                    ckpt.sig_recv.ensure_f32(device, n_edges)?;
                    ckpt.sig_send.ensure_f32(device, n_edges)?;
                    (&ckpt.sig_recv, &ckpt.sig_send)
                } else {
                    ws.tmp_sig_recv.ensure_f32(device, n_edges)?;
                    ws.tmp_sig_send.ensure_f32(device, n_edges)?;
                    (&ws.tmp_sig_recv, &ws.tmp_sig_send)
                };
                let (wx, wy) = dispatch_1d_grid(n_edges as u32);
                rec.run(
                    &pipes.attn_fwd,
                    Params {
                        p0: n_edges as u32,
                        p1: d as u32,
                        f0: layer.attn_bias[0],
                        f1: layer.attn_bias[1],
                        ..Default::default()
                    },
                    &[&ws.edges, &layer.attn_weight, sig_recv, sig_send],
                    wx,
                    wy,
                )?;

                let (updated_edges, edge_cache) = if fast {
                    let fc = &mut ws.fast_caches[layer_idx];
                    (&mut fc.updated_edges, &mut fc.edge_mlp)
                } else {
                    (&mut ws.updated_edges, &mut ws.recomp_edge_cache)
                };
                rec.edge_mlp_fwd(
                    layer,
                    &ws.nodes,
                    &ws.edges,
                    &ws.sr,
                    n_nodes,
                    n_edges,
                    &mut ws.p_sr,
                    &mut ws.scratch_a,
                    &mut ws.scratch_b,
                    updated_edges,
                    edge_cache,
                    fast,
                )?;

                let (updated_edges, sig_recv, sig_send) = if fast {
                    let fc = &ws.fast_caches[layer_idx];
                    (&fc.updated_edges, &fc.sig_recv, &fc.sig_send)
                } else if use_checkpoint {
                    let ckpt = &ws.checkpoints[layer_idx];
                    (&ws.updated_edges, &ckpt.sig_recv, &ckpt.sig_send)
                } else {
                    (&ws.updated_edges, &ws.tmp_sig_recv, &ws.tmp_sig_send)
                };
                rec.seg_sums_fwd(
                    updated_edges,
                    sig_send,
                    sig_recv,
                    &ws.cutoffs,
                    &ws.csr_ptr,
                    &ws.csr_idx,
                    &ws.sent_agg,
                    &ws.recv_agg,
                    n_nodes,
                    n_edges,
                    d,
                )?;
            } else {
                let len = n_nodes * d;
                for agg in [&ws.sent_agg, &ws.recv_agg] {
                    rec.elementwise(
                        &pipes.zero,
                        Params {
                            p0: len as u32,
                            ..Default::default()
                        },
                        len,
                        &[agg],
                    )?;
                }
            }

            rec.elementwise(
                &pipes.node_concat3,
                Params {
                    p0: n_nodes as u32,
                    p1: d as u32,
                    ..Default::default()
                },
                n_nodes * d,
                &[&ws.nodes, &ws.recv_agg, &ws.sent_agg, &ws.node_mlp_in],
            )?;
            let node_cache = if fast {
                Some(&mut ws.fast_caches[layer_idx].node_mlp)
            } else if use_checkpoint {
                Some(&mut ws.checkpoints[layer_idx].node_mlp)
            } else {
                None
            };
            rec.mlp_norm_fwd(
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
            let len_n = n_nodes * d;
            rec.elementwise(
                &pipes.add_inplace,
                Params {
                    p0: len_n as u32,
                    ..Default::default()
                },
                len_n,
                &[&ws.nodes, &ws.updated_nodes],
            )?;
            if n_edges > 0 {
                let updated_edges = if fast {
                    &ws.fast_caches[layer_idx].updated_edges
                } else {
                    &ws.updated_edges
                };
                let len_e = n_edges * d;
                rec.elementwise(
                    &pipes.add_inplace,
                    Params {
                        p0: len_e as u32,
                        ..Default::default()
                    },
                    len_e,
                    &[&ws.edges, updated_edges],
                )?;
            }
            rec.maybe_split()?;
        }

        let out_bytes = n_nodes * d * 4;
        let nodes_raw = ws.nodes.raw()?.clone();
        let rb = ws.rb_nodes.ensure_bytes(device, out_bytes)?.clone();
        rec.encoder()
            .copy_buffer_to_buffer(&nodes_raw, 0, &rb, 0, out_bytes as u64);
        rec.submit()?;

        let host = &mut ws.host_nodes;
        Self::readback(device, &rb, n_nodes * d, |v| {
            host.clear();
            host.extend_from_slice(v);
        })?;
        Ok(&ws.host_nodes)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run_gnn_backward(
        &mut self,
        d_nodes_in: &[f32],
        n_nodes: usize,
        n_edges: usize,
        d: usize,
        memory_mode: MemoryMode,
    ) -> Result<(&[f32], &[f32]), OrbError> {
        if n_edges == 0 {
            return Ok((&[], &[]));
        }
        self.bind_cache.begin_pass();
        let use_checkpoint = memory_mode == MemoryMode::Checkpoint;
        let device = &self.device;
        let queue = &self.queue;
        let ws = &mut self.ws;

        ws.d_nodes.ensure_f32(device, n_nodes * d)?;
        queue.write_buffer(ws.d_nodes.raw()?, 0, bytemuck::cast_slice(d_nodes_in));
        ws.d_edges.ensure_f32(device, n_edges * d)?;
        ws.d_cut_dattn.ensure_f32(device, n_edges * 3)?;
        ws.d_recv_agg.ensure_f32(device, n_nodes * d)?;
        ws.d_sent_agg.ensure_f32(device, n_nodes * d)?;
        ws.d_node_mlp_in.ensure_f32(device, n_nodes * 3 * d)?;
        ws.d_updated_edges.ensure_f32(device, n_edges * d)?;
        ws.d_edge_in.ensure_f32(device, n_edges * 128)?;
        ws.d_norm_tmp
            .ensure_f32(device, n_nodes.max(n_edges) * self.max_norm_dim)?;

        self.params.reset();
        self.params
            .ensure_capacity_for(device, param_slots(self.layers.len()));

        let mut rec = Recorder {
            device,
            queue,
            pipes: &self.pipelines,
            params: &mut self.params,
            bind_cache: &mut self.bind_cache,
            dummy_ro: &self.dummy_ro,
            dummy_rw: &self.dummy_rw,
            label: "orb-wgpu-bwd",
            encoder: None,
            pass: None,
            pending_flops: 0.0,
        };
        let pipes = &self.pipelines;
        {
            let enc = rec.encoder();
            enc.clear_buffer(ws.d_edges.raw()?, 0, Some((n_edges * d * 4) as u64));
            enc.clear_buffer(ws.d_cut_dattn.raw()?, 0, Some((n_edges * 3 * 4) as u64));
        }

        for (layer_idx, layer) in self.layers.iter().enumerate().rev() {
            let node_cache = if use_checkpoint {
                &ws.checkpoints[layer_idx].node_mlp
            } else {
                &ws.fast_caches[layer_idx].node_mlp
            };
            rec.mlp_norm_bwd(
                &layer.node_mlp,
                node_cache,
                &ws.d_nodes,
                n_nodes,
                &mut ws.d_node_mlp_in,
                &mut ws.d_norm_tmp,
                &mut ws.scratch_a,
                &mut ws.scratch_b,
            )?;
            rec.elementwise(
                &pipes.node_split3,
                Params {
                    p0: n_nodes as u32,
                    p1: d as u32,
                    ..Default::default()
                },
                n_nodes * d,
                &[
                    &ws.d_node_mlp_in,
                    &ws.d_nodes,
                    &ws.d_recv_agg,
                    &ws.d_sent_agg,
                ],
            )?;

            if use_checkpoint {
                // Recompute this layer's edge MLP from the checkpointed (nodes, edges).
                let ckpt = &ws.checkpoints[layer_idx];
                rec.edge_mlp_fwd(
                    layer,
                    &ckpt.nodes_c,
                    &ckpt.edges_in,
                    &ws.sr,
                    n_nodes,
                    n_edges,
                    &mut ws.p_sr,
                    &mut ws.scratch_a,
                    &mut ws.scratch_b,
                    &mut ws.updated_edges,
                    &mut ws.recomp_edge_cache,
                    true,
                )?;
            }
            let (updated_edges, sig_recv, sig_send, edge_cache) = if use_checkpoint {
                let ckpt = &ws.checkpoints[layer_idx];
                (
                    &ws.updated_edges,
                    &ckpt.sig_recv,
                    &ckpt.sig_send,
                    &ws.recomp_edge_cache,
                )
            } else {
                let fc = &ws.fast_caches[layer_idx];
                (&fc.updated_edges, &fc.sig_recv, &fc.sig_send, &fc.edge_mlp)
            };

            // d_updated_edges = d_edges + gate-weighted aggregate gradients (recv pass
            // seeds from d_edges), plus d_cutoffs and the attention-logit gradients.
            let (wx_e, wy_e) = dispatch_1d_grid(n_edges as u32);
            for (slot, d_agg, sig, seed) in [
                (0u32, &ws.d_recv_agg, sig_recv, &ws.d_edges),
                (1u32, &ws.d_sent_agg, sig_send, &self.dummy_ro),
            ] {
                rec.run(
                    &pipes.seg_sum_bwd_one,
                    Params {
                        p0: n_edges as u32,
                        p1: d as u32,
                        p2: slot,
                        ..Default::default()
                    },
                    &[
                        updated_edges,
                        d_agg,
                        &ws.sr,
                        sig,
                        &ws.cutoffs,
                        &ws.d_updated_edges,
                        &ws.d_cut_dattn,
                        seed,
                    ],
                    wx_e,
                    wy_e,
                )?;
            }

            rec.edge_mlp_bwd(
                layer,
                edge_cache,
                &ws.d_updated_edges,
                n_nodes,
                n_edges,
                &ws.csr_ptr,
                &ws.csr_idx,
                &ws.d_edges,
                &ws.d_nodes,
                &ws.d_cut_dattn,
                &mut ws.d_norm_tmp,
                &mut ws.scratch_a,
                &mut ws.scratch_b,
                &mut ws.d_hsr,
            )?;
            rec.maybe_split()?;
        }

        // Backward through encoder_edge
        rec.mlp_norm_bwd(
            &self.encoder_edge,
            &ws.enc_edge_cache,
            &ws.d_edges,
            n_edges,
            &mut ws.d_edge_in,
            &mut ws.d_norm_tmp,
            &mut ws.scratch_a,
            &mut ws.scratch_b,
        )?;

        // One readback buffer for d_edge_in followed by d_cutoffs: a single map_async.
        let de_len = n_edges * 128;
        let de_bytes = (de_len * 4) as u64;
        let dc_bytes = (n_edges * 4) as u64;
        let d_edge_in = ws.d_edge_in.raw()?.clone();
        let d_cut = ws.d_cut_dattn.raw()?.clone();
        let rb = ws
            .rb_bwd
            .ensure_bytes(device, (de_bytes + dc_bytes) as usize)?
            .clone();
        {
            let enc = rec.encoder();
            enc.copy_buffer_to_buffer(&d_edge_in, 0, &rb, 0, de_bytes);
            enc.copy_buffer_to_buffer(&d_cut, 0, &rb, de_bytes, dc_bytes);
        }
        rec.submit()?;

        let (host_de, host_dc) = (&mut ws.host_d_edge_in, &mut ws.host_d_cutoffs);
        Self::readback(device, &rb, de_len + n_edges, |v| {
            host_de.clear();
            host_de.extend_from_slice(&v[..de_len]);
            host_dc.clear();
            host_dc.extend_from_slice(&v[de_len..]);
        })?;
        Ok((&ws.host_d_edge_in, &ws.host_d_cutoffs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One NT GEMM `C = A Bᵀ` through the runner's own kernel selection, read back to host.
    fn gpu_gemm(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        f16: bool,
        (m, n, k): (usize, usize, usize),
        a: &[f32],
        w: &[f32],
    ) -> Vec<f32> {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gemm-parity"),
            source: wgpu::ShaderSource::Wgsl(gemm_wgsl_source(f16).into()),
        });
        let (kind, wx, wy) = gemm_kernel(m, n);
        assert!(
            kind == GemmKernel::Tall,
            "shape must select k_gemm_nt_tiled128"
        );
        let entry = make_pipeline(
            device,
            &module,
            0,
            "k_gemm_nt_tiled128",
            &[true, true, false, true, false, true, true],
        );
        let host_w = if f16 {
            HostMat::F16(
                w.iter()
                    .map(|&v| crate::simd::f32_to_f16_exact(v).expect("exact binary16"))
                    .collect(),
            )
        } else {
            HostMat::F32(w.to_vec())
        };
        let a_buf = GpuBuf::from_f32(device, queue, a, "parity-a");
        let w_buf = host_w.upload(device, queue, n, k, "parity-w");
        let mut c_buf = GpuBuf::empty();
        c_buf.ensure_f32(device, m * n).expect("alloc C");
        let dummy = GpuBuf::from_bytes(device, queue, &[0u8; 16], "parity-dummy");
        let dummy_rw = GpuBuf::from_bytes(device, queue, &[0u8; 16], "parity-dummy-rw");
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("parity-params"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let p = Params {
            p0: m as u32,
            p1: n as u32,
            p2: k as u32,
            ..Default::default()
        };
        queue.write_buffer(&params, 0, bytemuck::bytes_of(&p));
        let storage = [
            &a_buf, &w_buf.buf, &c_buf, &dummy, &dummy_rw, &dummy, &dummy,
        ];
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: params.as_entire_binding(),
        }];
        for (slot, b) in storage.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry {
                binding: slot as u32 + 1,
                resource: b.raw().expect("buffer").as_entire_binding(),
            });
        }
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &entry.layout,
            entries: &entries,
        });
        let byte_len = (m * n * 4) as u64;
        let rb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("parity-rb"),
            size: byte_len,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&entry.pipeline);
            pass.set_bind_group(0, &bg, &[0]);
            pass.dispatch_workgroups(wx, wy, 1);
        }
        enc.copy_buffer_to_buffer(c_buf.raw().expect("C"), 0, &rb, 0, byte_len);
        queue.submit(Some(enc.finish()));
        let mut out = Vec::new();
        WgpuRunner::readback(device, &rb, m * n, |v| out.extend_from_slice(v)).expect("readback");
        out
    }

    /// `K = 8` is accepted by `weight_layout`, so the 128-row tile must not let its first
    /// 16-wide tile load spill into the next row's inputs.
    #[test]
    fn tall_tile_gemm_matches_cpu_for_k8() {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: crate::gemm::wgpu_backends(),
            ..Default::default()
        });
        let Ok(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        else {
            eprintln!("no wgpu adapter; skipping tall-tile K=8 parity");
            return;
        };
        let Ok((device, queue)) = request_mlip_device(&adapter, "gemm-parity") else {
            eprintln!("wgpu adapter lacks MLIP limits; skipping tall-tile K=8 parity");
            return;
        };

        // M spans a partial 128-row tile; small integers keep every product and sum exact.
        let (m, n, k) = (TALL_TILE_MIN_M + 77, 72, 8);
        let a: Vec<f32> = (0..m * k)
            .map(|i| ((i * 7 + 3) % 11) as f32 - 5.0)
            .collect();
        let w: Vec<f32> = (0..n * k).map(|i| ((i * 5 + 1) % 9) as f32 - 4.0).collect();
        let expected: Vec<f32> = (0..m * n)
            .map(|idx| {
                let (r, c) = (idx / n, idx % n);
                (0..k).map(|j| a[r * k + j] * w[c * k + j]).sum()
            })
            .collect();
        for f16 in [true, false] {
            let got = gpu_gemm(&device, &queue, f16, (m, n, k), &a, &w);
            if let Some(i) = got.iter().zip(&expected).position(|(g, e)| g != e) {
                panic!("f16={f16}: C[{i}] = {} but CPU = {}", got[i], expected[i]);
            }
        }
    }
}
