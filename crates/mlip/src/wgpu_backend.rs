//! Cross-platform `wgpu` FP32 GPU compute backend for OrbMol / Orb-v3 MLIPs.
//!
//! Runs on Windows (DX12 / Vulkan), Linux (Vulkan), and macOS (Metal) across
//! discrete (NVIDIA, AMD, Intel) and onboard/integrated GPUs with zero vendor SDKs.
//! Executes the full GNN forward pass in ONE `CommandEncoder` submission and the
//! full backward pass in ONE `CommandEncoder` submission using deterministic,
//! zero-atomic CSR kernels and 64×64 register-blocked tiled FP32 SGEMM.

#![cfg(feature = "wgpu")]

use std::sync::mpsc;

use bytemuck::{Pod, Zeroable};

use crate::model::{MemoryMode, OrbError};
use crate::weights::{InteractionWeights, LinearLayer, MlpNorm, OrbWeights};

const WGSL_SOURCE: &str = include_str!("wgpu_kernels.wgsl");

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

struct GpuBuf {
    buf: Option<wgpu::Buffer>,
    cap_bytes: u64,
}

impl GpuBuf {
    fn empty() -> Self {
        Self {
            buf: None,
            cap_bytes: 0,
        }
    }

    fn from_f32(device: &wgpu::Device, queue: &wgpu::Queue, data: &[f32], label: &str) -> Self {
        let byte_len = ((data.len().max(1) * 4) as u64).next_multiple_of(4);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: byte_len,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !data.is_empty() {
            queue.write_buffer(&buf, 0, bytemuck::cast_slice(data));
        }
        Self {
            buf: Some(buf),
            cap_bytes: byte_len,
        }
    }

    fn ensure_bytes(
        &mut self,
        device: &wgpu::Device,
        min_bytes: usize,
        extra_usage: wgpu::BufferUsages,
    ) -> Result<(), OrbError> {
        let req = (min_bytes.max(4) as u64).next_multiple_of(4);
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
            .min(max_buf)
            .next_multiple_of(4)
            .min(max_buf);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("orb-wgpu-ws"),
            size: alloc,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC
                | extra_usage,
            mapped_at_creation: false,
        });
        self.buf = Some(buf);
        self.cap_bytes = alloc;
        Ok(())
    }

    fn ensure_f32(&mut self, device: &wgpu::Device, count: usize) -> Result<(), OrbError> {
        let bytes = count
            .checked_mul(4)
            .ok_or_else(|| OrbError::Gpu("GPU buffer size overflow".into()))?;
        self.ensure_bytes(device, bytes, wgpu::BufferUsages::empty())
    }

    fn ensure_u32(&mut self, device: &wgpu::Device, count: usize) -> Result<(), OrbError> {
        let bytes = count
            .checked_mul(4)
            .ok_or_else(|| OrbError::Gpu("GPU buffer size overflow".into()))?;
        self.ensure_bytes(device, bytes, wgpu::BufferUsages::empty())
    }

    fn raw(&self) -> Result<&wgpu::Buffer, OrbError> {
        self.buf
            .as_ref()
            .ok_or_else(|| OrbError::Gpu("uninitialized GPU buffer".into()))
    }

    fn clear(&mut self) {
        self.buf = None;
        self.cap_bytes = 0;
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

/// Dynamic uniform ring buffer holding all `Params` structs for one command encoder submission.
struct ParamRing {
    align: usize,
    staging: Vec<u8>,
    buf: Option<wgpu::Buffer>,
    cap_bytes: usize,
}

impl ParamRing {
    fn new(min_align: u32) -> Self {
        let align = (min_align as usize).max(256).next_power_of_two();
        Self {
            align,
            staging: Vec::with_capacity(align * 256),
            buf: None,
            cap_bytes: 0,
        }
    }

    fn reset(&mut self) {
        self.staging.clear();
    }

    fn push(&mut self, p: Params) -> u32 {
        let offset = self.staging.len();
        let bytes = bytemuck::bytes_of(&p);
        self.staging.extend_from_slice(bytes);
        let pad = self.align - bytes.len();
        self.staging.resize(self.staging.len() + pad, 0);
        offset as u32
    }

    fn upload_into(&self, queue: &wgpu::Queue, buf: &wgpu::Buffer) -> Result<(), OrbError> {
        if self.staging.len() > self.cap_bytes {
            return Err(OrbError::Gpu(format!(
                "uniform parameter ring overflow ({} > {} bytes)",
                self.staging.len(),
                self.cap_bytes
            )));
        }
        if !self.staging.is_empty() {
            queue.write_buffer(buf, 0, &self.staging);
        }
        Ok(())
    }

    fn ensure_capacity_for(&mut self, device: &wgpu::Device, max_slots: usize) -> &wgpu::Buffer {
        let needed = (max_slots * self.align).max(self.align);
        if self.cap_bytes < needed || self.buf.is_none() {
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("orb-wgpu-params"),
                size: needed as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.buf = Some(buf);
            self.cap_bytes = needed;
        }
        self.buf.as_ref().unwrap()
    }
}

struct WgpuLinear {
    in_dim: usize,
    out_dim: usize,
    weight: GpuBuf,
    bias: GpuBuf,
}

impl WgpuLinear {
    fn from_layer(device: &wgpu::Device, queue: &wgpu::Queue, l: &LinearLayer) -> Self {
        Self {
            in_dim: l.in_dim,
            out_dim: l.out_dim,
            weight: GpuBuf::from_f32(device, queue, l.weight.as_slice(), "orb-w"),
            bias: GpuBuf::from_f32(device, queue, l.bias.as_slice(), "orb-b"),
        }
    }
}

struct WgpuMlpNorm {
    layers: Vec<WgpuLinear>,
    norm_weight: GpuBuf,
    norm_dim: usize,
    norm_eps: f32,
}

impl WgpuMlpNorm {
    fn from_mlp_norm(device: &wgpu::Device, queue: &wgpu::Queue, mn: &MlpNorm) -> Self {
        Self {
            layers: mn
                .mlp
                .layers
                .iter()
                .map(|l| WgpuLinear::from_layer(device, queue, l))
                .collect(),
            norm_weight: GpuBuf::from_f32(device, queue, mn.norm.weight.as_slice(), "orb-rn-w"),
            norm_dim: mn.norm.dim,
            norm_eps: mn.norm.eps,
        }
    }
}

struct WgpuLayer {
    edge_h: usize,
    edge_d: usize,
    w_edge: GpuBuf,
    w_send: GpuBuf,
    w_recv: GpuBuf,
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
    ) -> Self {
        Self {
            edge_h: l.edge_first.out_dim,
            edge_d: l.edge_first.latent_dim,
            w_edge: GpuBuf::from_f32(device, queue, &l.edge_first.w_edge, "orb-w-edge"),
            w_send: GpuBuf::from_f32(device, queue, &l.edge_first.w_send, "orb-w-send"),
            w_recv: GpuBuf::from_f32(device, queue, &l.edge_first.w_recv, "orb-w-recv"),
            edge_bias0: GpuBuf::from_f32(device, queue, l.edge_first.bias.as_slice(), "orb-eb0"),
            edge_tail: l
                .edge_tail
                .iter()
                .map(|lin| WgpuLinear::from_layer(device, queue, lin))
                .collect(),
            edge_norm_w: GpuBuf::from_f32(device, queue, l.edge_norm.weight.as_slice(), "orb-en-w"),
            edge_norm_dim: l.edge_norm.dim,
            edge_norm_eps: l.edge_norm.eps,
            node_mlp: WgpuMlpNorm::from_mlp_norm(device, queue, &l.node_mlp),
            attn_weight: GpuBuf::from_f32(device, queue, &l.attn_weight, "orb-attn-w"),
            attn_bias: l.attn_bias,
        }
    }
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
    senders: GpuBuf,
    receivers: GpuBuf,
    send_ptr: GpuBuf,
    send_idx: GpuBuf,
    recv_ptr: GpuBuf,
    recv_idx: GpuBuf,
    cond_biases: Vec<GpuBuf>,
    nodes: GpuBuf,
    edges: GpuBuf,
    p_send: GpuBuf,
    p_recv: GpuBuf,
    sent_agg: GpuBuf,
    recv_agg: GpuBuf,
    node_mlp_in: GpuBuf,
    updated_nodes: GpuBuf,
    updated_edges: GpuBuf,
    tmp_sig_recv: GpuBuf,
    tmp_sig_send: GpuBuf,
    scratch_a: GpuBuf,
    scratch_b: GpuBuf,
    dummy_pre: GpuBuf,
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
    d_hs: GpuBuf,
    d_hr: GpuBuf,
    d_edge_in: GpuBuf,
    // Staging readback buffers
    rb_nodes: ReadbackBuf,
    rb_d_edge_in: ReadbackBuf,
    rb_d_cut: ReadbackBuf,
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
            senders: GpuBuf::empty(),
            receivers: GpuBuf::empty(),
            send_ptr: GpuBuf::empty(),
            send_idx: GpuBuf::empty(),
            recv_ptr: GpuBuf::empty(),
            recv_idx: GpuBuf::empty(),
            cond_biases: (0..layers.len()).map(|_| GpuBuf::empty()).collect(),
            nodes: GpuBuf::empty(),
            edges: GpuBuf::empty(),
            p_send: GpuBuf::empty(),
            p_recv: GpuBuf::empty(),
            sent_agg: GpuBuf::empty(),
            recv_agg: GpuBuf::empty(),
            node_mlp_in: GpuBuf::empty(),
            updated_nodes: GpuBuf::empty(),
            updated_edges: GpuBuf::empty(),
            tmp_sig_recv: GpuBuf::empty(),
            tmp_sig_send: GpuBuf::empty(),
            scratch_a: GpuBuf::empty(),
            scratch_b: GpuBuf::empty(),
            dummy_pre: GpuBuf::empty(),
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
            d_hs: GpuBuf::empty(),
            d_hr: GpuBuf::empty(),
            d_edge_in: GpuBuf::empty(),
            rb_nodes: ReadbackBuf::empty(),
            rb_d_edge_in: ReadbackBuf::empty(),
            rb_d_cut: ReadbackBuf::empty(),
            host_nodes: Vec::new(),
            host_d_edge_in: Vec::new(),
            host_d_cutoffs: Vec::new(),
        }
    }

    fn trim(&mut self) {
        self.node_in.clear();
        self.edge_in.clear();
        self.cutoffs.clear();
        self.senders.clear();
        self.receivers.clear();
        self.send_ptr.clear();
        self.send_idx.clear();
        self.recv_ptr.clear();
        self.recv_idx.clear();
        for c in &mut self.cond_biases {
            c.clear();
        }
        self.nodes.clear();
        self.edges.clear();
        self.p_send.clear();
        self.p_recv.clear();
        self.sent_agg.clear();
        self.recv_agg.clear();
        self.node_mlp_in.clear();
        self.updated_nodes.clear();
        self.updated_edges.clear();
        self.tmp_sig_recv.clear();
        self.tmp_sig_send.clear();
        self.scratch_a.clear();
        self.scratch_b.clear();
        self.dummy_pre.clear();
        self.enc_node_norm_in.clear();
        self.enc_node_inv_rms.clear();
        self.enc_edge_cache.clear();
        for f in &mut self.fast_caches {
            f.clear();
        }
        for c in &mut self.checkpoints {
            c.clear();
        }
        self.recomp_edge_cache.clear();
        self.d_nodes.clear();
        self.d_edges.clear();
        self.d_cut_dattn.clear();
        self.d_recv_agg.clear();
        self.d_sent_agg.clear();
        self.d_node_mlp_in.clear();
        self.d_updated_edges.clear();
        self.d_norm_tmp.clear();
        self.d_hs.clear();
        self.d_hr.clear();
        self.d_edge_in.clear();
        self.rb_nodes.clear();
        self.rb_d_edge_in.clear();
        self.rb_d_cut.clear();
        self.host_nodes.clear();
        self.host_nodes.shrink_to_fit();
        self.host_d_edge_in.clear();
        self.host_d_edge_in.shrink_to_fit();
        self.host_d_cutoffs.clear();
        self.host_d_cutoffs.shrink_to_fit();
    }
}

struct PipelineEntry {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

struct Pipelines {
    sgemm_nt: PipelineEntry,
    sgemm_nn: PipelineEntry,
    add_bias: PipelineEntry,
    add_inplace: PipelineEntry,
    copy: PipelineEntry,
    zero: PipelineEntry,
    bias_silu_save: PipelineEntry,
    silu_bwd: PipelineEntry,
    split_edge_add_silu: PipelineEntry,
    rms_norm_fwd: PipelineEntry,
    rms_norm_bwd: PipelineEntry,
    attn_fwd: PipelineEntry,
    seg_sum_fwd_one: PipelineEntry,
    seg_sum_dh0_one: PipelineEntry,
    node_concat3: PipelineEntry,
    node_split3: PipelineEntry,
    seg_sum_bwd_one: PipelineEntry,
    attn_bwd_add: PipelineEntry,
}

fn make_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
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
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });
    PipelineEntry { layout, pipeline }
}

impl Pipelines {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("orb-wgpu-kernels"),
            source: wgpu::ShaderSource::Wgsl(WGSL_SOURCE.into()),
        });
        Self {
            sgemm_nt: make_pipeline(device, &module, "k_sgemm_nt", &[true, true, false]),
            sgemm_nn: make_pipeline(device, &module, "k_sgemm_nn", &[true, true, false]),
            add_bias: make_pipeline(device, &module, "k_add_bias", &[false, true]),
            add_inplace: make_pipeline(device, &module, "k_add_inplace", &[false, true]),
            copy: make_pipeline(device, &module, "k_copy", &[false, true]),
            zero: make_pipeline(device, &module, "k_zero", &[false]),
            bias_silu_save: make_pipeline(
                device,
                &module,
                "k_bias_silu_save",
                &[false, true, false],
            ),
            silu_bwd: make_pipeline(device, &module, "k_silu_bwd", &[false, true]),
            split_edge_add_silu: make_pipeline(
                device,
                &module,
                "k_split_edge_add_silu",
                &[false, true, true, true, true, true, false],
            ),
            rms_norm_fwd: make_pipeline(
                device,
                &module,
                "k_rms_norm_fwd",
                &[true, true, false, false],
            ),
            rms_norm_bwd: make_pipeline(
                device,
                &module,
                "k_rms_norm_bwd",
                &[true, true, true, true, false],
            ),
            attn_fwd: make_pipeline(device, &module, "k_attn_fwd", &[true, true, false, false]),
            seg_sum_fwd_one: make_pipeline(
                device,
                &module,
                "k_seg_sum_fwd_one",
                &[true, true, true, true, true, false],
            ),
            seg_sum_dh0_one: make_pipeline(
                device,
                &module,
                "k_seg_sum_dh0_one",
                &[true, true, true, false],
            ),
            node_concat3: make_pipeline(
                device,
                &module,
                "k_node_concat3",
                &[true, true, true, false],
            ),
            node_split3: make_pipeline(
                device,
                &module,
                "k_node_split3",
                &[true, false, false, false],
            ),
            seg_sum_bwd_one: make_pipeline(
                device,
                &module,
                "k_seg_sum_bwd_one",
                &[true, true, true, true, true, false, false],
            ),
            attn_bwd_add: make_pipeline(device, &module, "k_attn_bwd_add", &[false, true, true]),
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
        let y = groups.div_ceil(MAX_X);
        (MAX_X, y)
    }
}

fn build_csr(n_nodes: usize, keys: &[usize]) -> (Vec<u32>, Vec<u32>) {
    let mut ptr = vec![0u32; n_nodes + 1];
    for &k in keys {
        ptr[k + 1] += 1;
    }
    for i in 0..n_nodes {
        ptr[i + 1] += ptr[i];
    }
    let mut cursor = ptr[..n_nodes].to_vec();
    let mut idx = vec![0u32; keys.len()];
    for (e, &k) in keys.iter().enumerate() {
        let pos = cursor[k] as usize;
        idx[pos] = e as u32;
        cursor[k] += 1;
    }
    (ptr, idx)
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
    ws: WgpuWorkspace,
}

impl WgpuRunner {
    pub fn new(weights: &OrbWeights) -> Result<Self, OrbError> {
        Self::new_for_device(weights, crate::gemm::ComputeDevice::Gpu, 1)
    }

    /// Initialize a `wgpu` runner for the requested `ComputeDevice`.
    ///
    /// In `ComputeDevice::Auto`, runs (or reads from disk cache) a one-shot SGEMM
    /// micro-probe comparing this adapter against `faer` CPU *before* compiling all
    /// GNN shaders or uploading model weights. If CPU is faster, returns `Err` so
    /// `OrbModel::from_device` falls back immediately to CPU with zero GPU startup cost.
    pub fn new_for_device(
        weights: &OrbWeights,
        device_pref: crate::gemm::ComputeDevice,
        cpu_threads: usize,
    ) -> Result<Self, OrbError> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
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

        let adapter_limits = adapter.limits();
        if adapter_limits.max_storage_buffers_per_shader_stage < 7 {
            return Err(OrbError::Gpu(format!(
                "wgpu adapter supports only {} storage buffers per stage (need >= 7)",
                adapter_limits.max_storage_buffers_per_shader_stage
            )));
        }
        let mut required_limits = wgpu::Limits::downlevel_defaults();
        required_limits.max_storage_buffer_binding_size =
            adapter_limits.max_storage_buffer_binding_size;
        required_limits.max_buffer_size = adapter_limits.max_buffer_size;
        required_limits.max_compute_workgroup_storage_size =
            adapter_limits.max_compute_workgroup_storage_size.min(32768);
        required_limits.max_compute_invocations_per_workgroup = 256;
        required_limits.max_compute_workgroup_size_x = 256;
        required_limits.max_compute_workgroup_size_y = 256;
        required_limits.max_storage_buffers_per_shader_stage =
            adapter_limits.max_storage_buffers_per_shader_stage.min(8);

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("reshiki-mlip-wgpu"),
            required_features: wgpu::Features::empty(),
            required_limits,
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .map_err(|e| OrbError::Gpu(format!("failed to create wgpu device: {e}")))?;

        device.push_error_scope(wgpu::ErrorFilter::Validation);
        device.push_error_scope(wgpu::ErrorFilter::Internal);
        let pipelines = Pipelines::new(&device);
        let internal_err = pollster::block_on(device.pop_error_scope());
        let validation_err = pollster::block_on(device.pop_error_scope());
        if let Some(err) = validation_err.or(internal_err) {
            return Err(OrbError::Gpu(format!(
                "failed to compile wgpu compute pipelines: {err}"
            )));
        }
        let encoder_node = WgpuMlpNorm::from_mlp_norm(&device, &queue, &weights.encoder_node);
        let encoder_edge = WgpuMlpNorm::from_mlp_norm(&device, &queue, &weights.encoder_edge);
        let layers: Vec<WgpuLayer> = weights
            .gnn_stacks
            .iter()
            .map(|l| WgpuLayer::from_interaction(&device, &queue, l))
            .collect();
        let params = ParamRing::new(device.limits().min_uniform_buffer_offset_alignment);
        let ws = WgpuWorkspace::new(&layers, encoder_edge.layers.len());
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
            ws,
        })
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn backend_name(&self) -> &str {
        &self.backend_name
    }

    pub fn trim_workspace(&mut self) {
        self.ws.trim();
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch(
        device: &wgpu::Device,
        pass: &mut wgpu::ComputePass<'_>,
        params_buf: &wgpu::Buffer,
        param_offset: u32,
        entry: &PipelineEntry,
        buffers: &[&wgpu::Buffer],
        wx: u32,
        wy: u32,
    ) {
        if wx == 0 || wy == 0 {
            return;
        }
        let p_entry = wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: params_buf,
                offset: 0,
                size: std::num::NonZeroU64::new(std::mem::size_of::<Params>() as u64),
            }),
        };
        fn b_entry<'a>(i: usize, buf: &'a wgpu::Buffer) -> wgpu::BindGroupEntry<'a> {
            wgpu::BindGroupEntry {
                binding: (i + 1) as u32,
                resource: buf.as_entire_binding(),
            }
        }
        let bg = match buffers {
            [b0] => device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &entry.layout,
                entries: &[p_entry, b_entry(0, b0)],
            }),
            [b0, b1] => device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &entry.layout,
                entries: &[p_entry, b_entry(0, b0), b_entry(1, b1)],
            }),
            [b0, b1, b2] => device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &entry.layout,
                entries: &[p_entry, b_entry(0, b0), b_entry(1, b1), b_entry(2, b2)],
            }),
            [b0, b1, b2, b3] => device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &entry.layout,
                entries: &[
                    p_entry,
                    b_entry(0, b0),
                    b_entry(1, b1),
                    b_entry(2, b2),
                    b_entry(3, b3),
                ],
            }),
            [b0, b1, b2, b3, b4] => device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &entry.layout,
                entries: &[
                    p_entry,
                    b_entry(0, b0),
                    b_entry(1, b1),
                    b_entry(2, b2),
                    b_entry(3, b3),
                    b_entry(4, b4),
                ],
            }),
            [b0, b1, b2, b3, b4, b5] => device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &entry.layout,
                entries: &[
                    p_entry,
                    b_entry(0, b0),
                    b_entry(1, b1),
                    b_entry(2, b2),
                    b_entry(3, b3),
                    b_entry(4, b4),
                    b_entry(5, b5),
                ],
            }),
            [b0, b1, b2, b3, b4, b5, b6] => device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &entry.layout,
                entries: &[
                    p_entry,
                    b_entry(0, b0),
                    b_entry(1, b1),
                    b_entry(2, b2),
                    b_entry(3, b3),
                    b_entry(4, b4),
                    b_entry(5, b5),
                    b_entry(6, b6),
                ],
            }),
            _ => {
                let mut bg_entries = Vec::with_capacity(1 + buffers.len());
                bg_entries.push(p_entry);
                for (i, buf) in buffers.iter().enumerate() {
                    bg_entries.push(b_entry(i, buf));
                }
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &entry.layout,
                    entries: &bg_entries,
                })
            }
        };
        pass.set_pipeline(&entry.pipeline);
        pass.set_bind_group(0, &bg, &[param_offset]);
        pass.dispatch_workgroups(wx, wy, 1);
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_gemm(
        device: &wgpu::Device,
        pass: &mut wgpu::ComputePass<'_>,
        pipelines: &Pipelines,
        params: &mut ParamRing,
        params_buf: &wgpu::Buffer,
        trans_b: bool,
        m: usize,
        n: usize,
        k: usize,
        a: &GpuBuf,
        b: &GpuBuf,
        c: &GpuBuf,
        beta: f32,
    ) -> Result<(), OrbError> {
        if m == 0 || n == 0 || k == 0 {
            return Ok(());
        }
        let off = params.push(Params {
            p0: m as u32,
            p1: n as u32,
            p2: k as u32,
            f0: beta,
            ..Default::default()
        });
        let entry = if trans_b {
            &pipelines.sgemm_nt
        } else {
            &pipelines.sgemm_nn
        };
        let wx = (n as u32).div_ceil(64);
        let wy = (m as u32).div_ceil(64);
        Self::dispatch(
            device,
            pass,
            params_buf,
            off,
            entry,
            &[a.raw()?, b.raw()?, c.raw()?],
            wx,
            wy,
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_mlp_norm_fwd(
        device: &wgpu::Device,
        pass: &mut wgpu::ComputePass<'_>,
        pipelines: &Pipelines,
        params: &mut ParamRing,
        params_buf: &wgpu::Buffer,
        mn: &WgpuMlpNorm,
        input: &GpuBuf,
        rows: usize,
        out: &mut GpuBuf,
        scratch_a: &mut GpuBuf,
        scratch_b: &mut GpuBuf,
        dummy_pre: &GpuBuf,
        cache: Option<&mut WgpuMlpNormCache>,
        tmp_norm_in: &mut GpuBuf,
        tmp_inv_rms: &mut GpuBuf,
    ) -> Result<(), OrbError> {
        if rows == 0 {
            return Ok(());
        }
        let n_lin = mn.layers.len();
        let (mut pre_acts_opt, norm_in_buf, inv_rms_buf) = match cache {
            Some(c) => (Some(&mut c.pre_acts), &mut c.norm_in, &mut c.inv_rms),
            None => (None, tmp_norm_in, tmp_inv_rms),
        };

        let mut cur_src: u8 = 0; // 0 = input, 1 = scratch_a, 2 = scratch_b
        for (idx, lin) in mn.layers.iter().enumerate() {
            let is_last = idx + 1 == n_lin;
            if is_last {
                norm_in_buf.ensure_f32(device, rows * lin.out_dim)?;
                let src = match cur_src {
                    0 => input,
                    1 => &*scratch_a,
                    _ => &*scratch_b,
                };
                Self::encode_gemm(
                    device,
                    pass,
                    pipelines,
                    params,
                    params_buf,
                    true,
                    rows,
                    lin.out_dim,
                    lin.in_dim,
                    src,
                    &lin.weight,
                    norm_in_buf,
                    0.0,
                )?;
                let off = params.push(Params {
                    p0: rows as u32,
                    p1: lin.out_dim as u32,
                    ..Default::default()
                });
                let (wx, wy) = dispatch_1d_grid(((rows * lin.out_dim) as u32).div_ceil(256));
                Self::dispatch(
                    device,
                    pass,
                    params_buf,
                    off,
                    &pipelines.add_bias,
                    &[norm_in_buf.raw()?, lin.bias.raw()?],
                    wx,
                    wy,
                );
            } else {
                let dst_is_a = cur_src != 1;
                if dst_is_a {
                    scratch_a.ensure_f32(device, rows * lin.out_dim)?;
                } else {
                    scratch_b.ensure_f32(device, rows * lin.out_dim)?;
                }
                let (src_ref, dst_ref) = if dst_is_a {
                    let s = if cur_src == 0 { input } else { &*scratch_b };
                    (s, &*scratch_a)
                } else {
                    (&*scratch_a, &*scratch_b)
                };
                Self::encode_gemm(
                    device,
                    pass,
                    pipelines,
                    params,
                    params_buf,
                    true,
                    rows,
                    lin.out_dim,
                    lin.in_dim,
                    src_ref,
                    &lin.weight,
                    dst_ref,
                    0.0,
                )?;
                let (pre_buf, save_flag) = if let Some(ref mut pres) = pre_acts_opt {
                    pres[idx].ensure_f32(device, rows * lin.out_dim)?;
                    (pres[idx].raw()?, 1u32)
                } else {
                    (dummy_pre.raw()?, 0u32)
                };
                let off = params.push(Params {
                    p0: rows as u32,
                    p1: lin.out_dim as u32,
                    p2: save_flag,
                    ..Default::default()
                });
                let (wx, wy) = dispatch_1d_grid(((rows * lin.out_dim) as u32).div_ceil(256));
                Self::dispatch(
                    device,
                    pass,
                    params_buf,
                    off,
                    &pipelines.bias_silu_save,
                    &[dst_ref.raw()?, lin.bias.raw()?, pre_buf],
                    wx,
                    wy,
                );
                cur_src = if dst_is_a { 1 } else { 2 };
            }
        }

        out.ensure_f32(device, rows * mn.norm_dim)?;
        inv_rms_buf.ensure_f32(device, rows)?;
        let off = params.push(Params {
            p0: rows as u32,
            p1: mn.norm_dim as u32,
            f0: mn.norm_eps,
            ..Default::default()
        });
        let (wx, wy) = dispatch_1d_grid(rows as u32);
        Self::dispatch(
            device,
            pass,
            params_buf,
            off,
            &pipelines.rms_norm_fwd,
            &[
                norm_in_buf.raw()?,
                mn.norm_weight.raw()?,
                out.raw()?,
                inv_rms_buf.raw()?,
            ],
            wx,
            wy,
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_mlp_norm_bwd(
        device: &wgpu::Device,
        pass: &mut wgpu::ComputePass<'_>,
        pipelines: &Pipelines,
        params: &mut ParamRing,
        params_buf: &wgpu::Buffer,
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
        let n_lin = mn.layers.len();
        d_norm_tmp.ensure_f32(device, rows * mn.norm_dim)?;
        let off = params.push(Params {
            p0: rows as u32,
            p1: mn.norm_dim as u32,
            ..Default::default()
        });
        let (wx, wy) = dispatch_1d_grid(rows as u32);
        Self::dispatch(
            device,
            pass,
            params_buf,
            off,
            &pipelines.rms_norm_bwd,
            &[
                cache.norm_in.raw()?,
                mn.norm_weight.raw()?,
                cache.inv_rms.raw()?,
                dy.raw()?,
                d_norm_tmp.raw()?,
            ],
            wx,
            wy,
        );

        if n_lin == 1 {
            let lin = &mn.layers[0];
            dx_out.ensure_f32(device, rows * lin.in_dim)?;
            Self::encode_gemm(
                device,
                pass,
                pipelines,
                params,
                params_buf,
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
        scratch_a.ensure_f32(device, rows * last.in_dim)?;
        Self::encode_gemm(
            device,
            pass,
            pipelines,
            params,
            params_buf,
            false,
            rows,
            last.in_dim,
            last.out_dim,
            d_norm_tmp,
            &last.weight,
            scratch_a,
            0.0,
        )?;
        let len = (rows * last.in_dim) as u32;
        let off = params.push(Params {
            p0: len,
            ..Default::default()
        });
        let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
        Self::dispatch(
            device,
            pass,
            params_buf,
            off,
            &pipelines.silu_bwd,
            &[scratch_a.raw()?, cache.pre_acts[n_lin - 2].raw()?],
            wx,
            wy,
        );

        let mut cur_is_a = true;
        for idx in (0..(n_lin - 1)).rev() {
            let lin = &mn.layers[idx];
            if idx == 0 {
                dx_out.ensure_f32(device, rows * lin.in_dim)?;
                let src = if cur_is_a { &*scratch_a } else { &*scratch_b };
                Self::encode_gemm(
                    device,
                    pass,
                    pipelines,
                    params,
                    params_buf,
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
                scratch_b.ensure_f32(device, rows * lin.in_dim)?;
                Self::encode_gemm(
                    device,
                    pass,
                    pipelines,
                    params,
                    params_buf,
                    false,
                    rows,
                    lin.in_dim,
                    lin.out_dim,
                    scratch_a,
                    &lin.weight,
                    scratch_b,
                    0.0,
                )?;
                let len = (rows * lin.in_dim) as u32;
                let off = params.push(Params {
                    p0: len,
                    ..Default::default()
                });
                let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
                Self::dispatch(
                    device,
                    pass,
                    params_buf,
                    off,
                    &pipelines.silu_bwd,
                    &[scratch_b.raw()?, cache.pre_acts[idx - 1].raw()?],
                    wx,
                    wy,
                );
                cur_is_a = false;
            } else {
                scratch_a.ensure_f32(device, rows * lin.in_dim)?;
                Self::encode_gemm(
                    device,
                    pass,
                    pipelines,
                    params,
                    params_buf,
                    false,
                    rows,
                    lin.in_dim,
                    lin.out_dim,
                    scratch_b,
                    &lin.weight,
                    scratch_a,
                    0.0,
                )?;
                let len = (rows * lin.in_dim) as u32;
                let off = params.push(Params {
                    p0: len,
                    ..Default::default()
                });
                let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
                Self::dispatch(
                    device,
                    pass,
                    params_buf,
                    off,
                    &pipelines.silu_bwd,
                    &[scratch_a.raw()?, cache.pre_acts[idx - 1].raw()?],
                    wx,
                    wy,
                );
                cur_is_a = true;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_edge_mlp_fwd(
        device: &wgpu::Device,
        pass: &mut wgpu::ComputePass<'_>,
        pipelines: &Pipelines,
        params: &mut ParamRing,
        params_buf: &wgpu::Buffer,
        layer: &WgpuLayer,
        nodes: &GpuBuf,
        edges: &GpuBuf,
        senders: &GpuBuf,
        receivers: &GpuBuf,
        n_nodes: usize,
        n_edges: usize,
        p_send: &mut GpuBuf,
        p_recv: &mut GpuBuf,
        scratch_a: &mut GpuBuf,
        scratch_b: &mut GpuBuf,
        dummy_pre: &GpuBuf,
        out: &mut GpuBuf,
        cache: &mut WgpuEdgeMlpCache,
        save_pre: bool,
    ) -> Result<(), OrbError> {
        if n_edges == 0 {
            return Ok(());
        }
        let d = layer.edge_d;
        let h = layer.edge_h;
        p_send.ensure_f32(device, n_nodes * h)?;
        p_recv.ensure_f32(device, n_nodes * h)?;
        scratch_a.ensure_f32(device, n_edges * h)?;

        Self::encode_gemm(
            device,
            pass,
            pipelines,
            params,
            params_buf,
            true,
            n_nodes,
            h,
            d,
            nodes,
            &layer.w_send,
            p_send,
            0.0,
        )?;
        Self::encode_gemm(
            device,
            pass,
            pipelines,
            params,
            params_buf,
            true,
            n_nodes,
            h,
            d,
            nodes,
            &layer.w_recv,
            p_recv,
            0.0,
        )?;
        Self::encode_gemm(
            device,
            pass,
            pipelines,
            params,
            params_buf,
            true,
            n_edges,
            h,
            d,
            edges,
            &layer.w_edge,
            scratch_a,
            0.0,
        )?;

        let (pre0_buf, save_flag) = if save_pre {
            cache.pre0.ensure_f32(device, n_edges * h)?;
            (cache.pre0.raw()?, 1u32)
        } else {
            (dummy_pre.raw()?, 0u32)
        };
        let off = params.push(Params {
            p0: n_edges as u32,
            p1: h as u32,
            p2: save_flag,
            ..Default::default()
        });
        let (wx, wy) = dispatch_1d_grid(((n_edges * h) as u32).div_ceil(256));
        Self::dispatch(
            device,
            pass,
            params_buf,
            off,
            &pipelines.split_edge_add_silu,
            &[
                scratch_a.raw()?,
                layer.edge_bias0.raw()?,
                p_send.raw()?,
                p_recv.raw()?,
                senders.raw()?,
                receivers.raw()?,
                pre0_buf,
            ],
            wx,
            wy,
        );

        let n_tail = layer.edge_tail.len();
        let mut cur_is_a = true;
        for (idx, lin) in layer.edge_tail.iter().enumerate() {
            let is_last = idx + 1 == n_tail;
            if is_last {
                cache.norm_in.ensure_f32(device, n_edges * lin.out_dim)?;
                let src = if cur_is_a { &*scratch_a } else { &*scratch_b };
                Self::encode_gemm(
                    device,
                    pass,
                    pipelines,
                    params,
                    params_buf,
                    true,
                    n_edges,
                    lin.out_dim,
                    lin.in_dim,
                    src,
                    &lin.weight,
                    &cache.norm_in,
                    0.0,
                )?;
                let off = params.push(Params {
                    p0: n_edges as u32,
                    p1: lin.out_dim as u32,
                    ..Default::default()
                });
                let (wx, wy) = dispatch_1d_grid(((n_edges * lin.out_dim) as u32).div_ceil(256));
                Self::dispatch(
                    device,
                    pass,
                    params_buf,
                    off,
                    &pipelines.add_bias,
                    &[cache.norm_in.raw()?, lin.bias.raw()?],
                    wx,
                    wy,
                );
            } else {
                if cur_is_a {
                    scratch_b.ensure_f32(device, n_edges * lin.out_dim)?;
                } else {
                    scratch_a.ensure_f32(device, n_edges * lin.out_dim)?;
                }
                let (src, dst) = if cur_is_a {
                    (&*scratch_a, &*scratch_b)
                } else {
                    (&*scratch_b, &*scratch_a)
                };
                Self::encode_gemm(
                    device,
                    pass,
                    pipelines,
                    params,
                    params_buf,
                    true,
                    n_edges,
                    lin.out_dim,
                    lin.in_dim,
                    src,
                    &lin.weight,
                    dst,
                    0.0,
                )?;
                let (pre_buf, sf) = if save_pre {
                    cache.tail_pre[idx].ensure_f32(device, n_edges * lin.out_dim)?;
                    (cache.tail_pre[idx].raw()?, 1u32)
                } else {
                    (dummy_pre.raw()?, 0u32)
                };
                let off = params.push(Params {
                    p0: n_edges as u32,
                    p1: lin.out_dim as u32,
                    p2: sf,
                    ..Default::default()
                });
                let (wx, wy) = dispatch_1d_grid(((n_edges * lin.out_dim) as u32).div_ceil(256));
                Self::dispatch(
                    device,
                    pass,
                    params_buf,
                    off,
                    &pipelines.bias_silu_save,
                    &[dst.raw()?, lin.bias.raw()?, pre_buf],
                    wx,
                    wy,
                );
                cur_is_a = !cur_is_a;
            }
        }

        out.ensure_f32(device, n_edges * layer.edge_norm_dim)?;
        cache.inv_rms.ensure_f32(device, n_edges)?;
        let off = params.push(Params {
            p0: n_edges as u32,
            p1: layer.edge_norm_dim as u32,
            f0: layer.edge_norm_eps,
            ..Default::default()
        });
        let (wx, wy) = dispatch_1d_grid(n_edges as u32);
        Self::dispatch(
            device,
            pass,
            params_buf,
            off,
            &pipelines.rms_norm_fwd,
            &[
                cache.norm_in.raw()?,
                layer.edge_norm_w.raw()?,
                out.raw()?,
                cache.inv_rms.raw()?,
            ],
            wx,
            wy,
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_edge_mlp_bwd(
        device: &wgpu::Device,
        pass: &mut wgpu::ComputePass<'_>,
        pipelines: &Pipelines,
        params: &mut ParamRing,
        params_buf: &wgpu::Buffer,
        layer: &WgpuLayer,
        cache: &WgpuEdgeMlpCache,
        dy: &GpuBuf,
        n_nodes: usize,
        n_edges: usize,
        send_ptr: &GpuBuf,
        send_idx: &GpuBuf,
        recv_ptr: &GpuBuf,
        recv_idx: &GpuBuf,
        d_edges: &GpuBuf,
        d_nodes: &GpuBuf,
        d_norm_tmp: &mut GpuBuf,
        scratch_a: &mut GpuBuf,
        scratch_b: &mut GpuBuf,
        d_hs: &mut GpuBuf,
        d_hr: &mut GpuBuf,
    ) -> Result<(), OrbError> {
        if n_edges == 0 {
            return Ok(());
        }
        let d = layer.edge_d;
        let h = layer.edge_h;
        let n_tail = layer.edge_tail.len();

        d_norm_tmp.ensure_f32(device, n_edges * layer.edge_norm_dim)?;
        let off = params.push(Params {
            p0: n_edges as u32,
            p1: layer.edge_norm_dim as u32,
            ..Default::default()
        });
        let (wx, wy) = dispatch_1d_grid(n_edges as u32);
        Self::dispatch(
            device,
            pass,
            params_buf,
            off,
            &pipelines.rms_norm_bwd,
            &[
                cache.norm_in.raw()?,
                layer.edge_norm_w.raw()?,
                cache.inv_rms.raw()?,
                dy.raw()?,
                d_norm_tmp.raw()?,
            ],
            wx,
            wy,
        );

        let dh0_is_a = if n_tail == 1 {
            let lin = &layer.edge_tail[0];
            scratch_a.ensure_f32(device, n_edges * lin.in_dim)?;
            Self::encode_gemm(
                device,
                pass,
                pipelines,
                params,
                params_buf,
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
            scratch_a.ensure_f32(device, n_edges * last.in_dim)?;
            Self::encode_gemm(
                device,
                pass,
                pipelines,
                params,
                params_buf,
                false,
                n_edges,
                last.in_dim,
                last.out_dim,
                d_norm_tmp,
                &last.weight,
                scratch_a,
                0.0,
            )?;
            let len = (n_edges * last.in_dim) as u32;
            let off = params.push(Params {
                p0: len,
                ..Default::default()
            });
            let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
            Self::dispatch(
                device,
                pass,
                params_buf,
                off,
                &pipelines.silu_bwd,
                &[scratch_a.raw()?, cache.tail_pre[n_tail - 2].raw()?],
                wx,
                wy,
            );

            let mut cur_is_a = true;
            for idx in (0..(n_tail - 1)).rev() {
                let lin = &layer.edge_tail[idx];
                if cur_is_a {
                    scratch_b.ensure_f32(device, n_edges * lin.in_dim)?;
                    Self::encode_gemm(
                        device,
                        pass,
                        pipelines,
                        params,
                        params_buf,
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
                        let len = (n_edges * lin.in_dim) as u32;
                        let off = params.push(Params {
                            p0: len,
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
                        Self::dispatch(
                            device,
                            pass,
                            params_buf,
                            off,
                            &pipelines.silu_bwd,
                            &[scratch_b.raw()?, cache.tail_pre[idx - 1].raw()?],
                            wx,
                            wy,
                        );
                    }
                    cur_is_a = false;
                } else {
                    scratch_a.ensure_f32(device, n_edges * lin.in_dim)?;
                    Self::encode_gemm(
                        device,
                        pass,
                        pipelines,
                        params,
                        params_buf,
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
                        let len = (n_edges * lin.in_dim) as u32;
                        let off = params.push(Params {
                            p0: len,
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
                        Self::dispatch(
                            device,
                            pass,
                            params_buf,
                            off,
                            &pipelines.silu_bwd,
                            &[scratch_a.raw()?, cache.tail_pre[idx - 1].raw()?],
                            wx,
                            wy,
                        );
                    }
                    cur_is_a = true;
                }
            }
            cur_is_a
        };

        let d_h0_buf = if dh0_is_a { &*scratch_a } else { &*scratch_b };
        let len = (n_edges * h) as u32;
        let off = params.push(Params {
            p0: len,
            ..Default::default()
        });
        let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
        Self::dispatch(
            device,
            pass,
            params_buf,
            off,
            &pipelines.silu_bwd,
            &[d_h0_buf.raw()?, cache.pre0.raw()?],
            wx,
            wy,
        );

        Self::encode_gemm(
            device,
            pass,
            pipelines,
            params,
            params_buf,
            false,
            n_edges,
            d,
            h,
            d_h0_buf,
            &layer.w_edge,
            d_edges,
            1.0,
        )?;

        d_hs.ensure_f32(device, n_nodes * h)?;
        d_hr.ensure_f32(device, n_nodes * h)?;
        let (wx, wy) = dispatch_1d_grid(((n_nodes * h) as u32).div_ceil(256));
        let off_s = params.push(Params {
            p0: n_nodes as u32,
            p1: h as u32,
            ..Default::default()
        });
        Self::dispatch(
            device,
            pass,
            params_buf,
            off_s,
            &pipelines.seg_sum_dh0_one,
            &[
                d_h0_buf.raw()?,
                send_ptr.raw()?,
                send_idx.raw()?,
                d_hs.raw()?,
            ],
            wx,
            wy,
        );
        let off_r = params.push(Params {
            p0: n_nodes as u32,
            p1: h as u32,
            ..Default::default()
        });
        Self::dispatch(
            device,
            pass,
            params_buf,
            off_r,
            &pipelines.seg_sum_dh0_one,
            &[
                d_h0_buf.raw()?,
                recv_ptr.raw()?,
                recv_idx.raw()?,
                d_hr.raw()?,
            ],
            wx,
            wy,
        );

        Self::encode_gemm(
            device,
            pass,
            pipelines,
            params,
            params_buf,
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
            device,
            pass,
            pipelines,
            params,
            params_buf,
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

    fn readback_f32(
        device: &wgpu::Device,
        rb: &wgpu::Buffer,
        n_elems: usize,
        out: &mut Vec<f32>,
    ) -> Result<(), OrbError> {
        let byte_len = (n_elems * 4) as u64;
        let slice = rb.slice(0..byte_len);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv()
            .map_err(|e| OrbError::Gpu(format!("wgpu readback channel failed: {e}")))?
            .map_err(|e| OrbError::Gpu(format!("wgpu map_async failed: {e}")))?;
        {
            let mapped = slice.get_mapped_range();
            let floats: &[f32] = bytemuck::cast_slice(&mapped);
            out.clear();
            out.extend_from_slice(floats);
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
            return Err(OrbError::Gpu(format!(
                "graph batch (n_nodes={n_nodes}, n_edges={n_edges}, max_dim={max_dim}) exceeds 32-bit GPU index limit"
            )));
        }

        let use_checkpoint = need_bwd && memory_mode == MemoryMode::Checkpoint;
        let n_layers = self.layers.len();
        let device = &self.device;
        let queue = &self.queue;
        let ws = &mut self.ws;

        ws.dummy_pre.ensure_f32(device, 4)?;
        ws.node_in.ensure_f32(device, n_nodes * d)?;
        queue.write_buffer(ws.node_in.raw()?, 0, bytemuck::cast_slice(node_in));

        if n_edges > 0 {
            ws.edge_in.ensure_f32(device, n_edges * 128)?;
            queue.write_buffer(ws.edge_in.raw()?, 0, bytemuck::cast_slice(edge_in));
            ws.cutoffs.ensure_f32(device, n_edges)?;
            queue.write_buffer(ws.cutoffs.raw()?, 0, bytemuck::cast_slice(cutoffs));

            let senders_u32: Vec<u32> = senders.iter().map(|&s| s as u32).collect();
            let receivers_u32: Vec<u32> = receivers.iter().map(|&r| r as u32).collect();
            ws.senders.ensure_u32(device, n_edges)?;
            ws.receivers.ensure_u32(device, n_edges)?;
            queue.write_buffer(ws.senders.raw()?, 0, bytemuck::cast_slice(&senders_u32));
            queue.write_buffer(ws.receivers.raw()?, 0, bytemuck::cast_slice(&receivers_u32));

            let (s_ptr, s_idx) = build_csr(n_nodes, senders);
            let (r_ptr, r_idx) = build_csr(n_nodes, receivers);
            ws.send_ptr.ensure_u32(device, n_nodes + 1)?;
            ws.send_idx.ensure_u32(device, n_edges)?;
            ws.recv_ptr.ensure_u32(device, n_nodes + 1)?;
            ws.recv_idx.ensure_u32(device, n_edges)?;
            queue.write_buffer(ws.send_ptr.raw()?, 0, bytemuck::cast_slice(&s_ptr));
            queue.write_buffer(ws.send_idx.raw()?, 0, bytemuck::cast_slice(&s_idx));
            queue.write_buffer(ws.recv_ptr.raw()?, 0, bytemuck::cast_slice(&r_ptr));
            queue.write_buffer(ws.recv_idx.raw()?, 0, bytemuck::cast_slice(&r_idx));
        }

        for (i, cb_opt) in cond_biases.iter().enumerate().take(n_layers) {
            if let Some(cb) = cb_opt {
                ws.cond_biases[i].ensure_f32(device, cb.len())?;
                queue.write_buffer(ws.cond_biases[i].raw()?, 0, bytemuck::cast_slice(cb));
            }
        }

        ws.nodes.ensure_f32(device, n_nodes * d)?;
        ws.sent_agg.ensure_f32(device, n_nodes * d)?;
        ws.recv_agg.ensure_f32(device, n_nodes * d)?;
        ws.node_mlp_in.ensure_f32(device, n_nodes * 3 * d)?;
        ws.updated_nodes.ensure_f32(device, n_nodes * d)?;
        if n_edges > 0 {
            ws.edges.ensure_f32(device, n_edges * d)?;
            ws.updated_edges.ensure_f32(device, n_edges * d)?;
        }

        // Pre-size uniform ring buffer generously for all dispatches in forward pass.
        self.params.reset();
        let params_buf = self
            .params
            .ensure_capacity_for(device, n_layers * 64 + 128)
            .clone();

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("orb-wgpu-fwd"),
        });

        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("orb-wgpu-fwd-pass"),
                timestamp_writes: None,
            });

            Self::encode_mlp_norm_fwd(
                device,
                &mut pass,
                &self.pipelines,
                &mut self.params,
                &params_buf,
                &self.encoder_node,
                &ws.node_in,
                n_nodes,
                &mut ws.nodes,
                &mut ws.scratch_a,
                &mut ws.scratch_b,
                &ws.dummy_pre,
                None,
                &mut ws.enc_node_norm_in,
                &mut ws.enc_node_inv_rms,
            )?;
            if n_edges > 0 {
                Self::encode_mlp_norm_fwd(
                    device,
                    &mut pass,
                    &self.pipelines,
                    &mut self.params,
                    &params_buf,
                    &self.encoder_edge,
                    &ws.edge_in,
                    n_edges,
                    &mut ws.edges,
                    &mut ws.scratch_a,
                    &mut ws.scratch_b,
                    &ws.dummy_pre,
                    if need_bwd {
                        Some(&mut ws.enc_edge_cache)
                    } else {
                        None
                    },
                    &mut ws.enc_node_norm_in,
                    &mut ws.enc_node_inv_rms,
                )?;
            }

            for (layer_idx, layer) in self.layers.iter().enumerate() {
                if cond_biases.get(layer_idx).is_some_and(Option::is_some) {
                    if cond_per_node {
                        let len = (n_nodes * d) as u32;
                        let off = self.params.push(Params {
                            p0: len,
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.add_inplace,
                            &[ws.nodes.raw()?, ws.cond_biases[layer_idx].raw()?],
                            wx,
                            wy,
                        );
                    } else {
                        let off = self.params.push(Params {
                            p0: n_nodes as u32,
                            p1: d as u32,
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(((n_nodes * d) as u32).div_ceil(256));
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.add_bias,
                            &[ws.nodes.raw()?, ws.cond_biases[layer_idx].raw()?],
                            wx,
                            wy,
                        );
                    }
                }

                if use_checkpoint {
                    let ckpt = &mut ws.checkpoints[layer_idx];
                    ckpt.nodes_c.ensure_f32(device, n_nodes * d)?;
                    {
                        let len = (n_nodes * d) as u32;
                        let off = self.params.push(Params {
                            p0: len,
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.copy,
                            &[ckpt.nodes_c.raw()?, ws.nodes.raw()?],
                            wx,
                            wy,
                        );
                    }
                    if n_edges > 0 {
                        ckpt.edges_in.ensure_f32(device, n_edges * d)?;
                        let len = (n_edges * d) as u32;
                        let off = self.params.push(Params {
                            p0: len,
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.copy,
                            &[ckpt.edges_in.raw()?, ws.edges.raw()?],
                            wx,
                            wy,
                        );
                    }
                }

                if need_bwd && !use_checkpoint {
                    let fc = &mut ws.fast_caches[layer_idx];
                    if n_edges > 0 {
                        fc.sig_recv.ensure_f32(device, n_edges)?;
                        fc.sig_send.ensure_f32(device, n_edges)?;
                        let off = self.params.push(Params {
                            p0: n_edges as u32,
                            p1: d as u32,
                            f0: layer.attn_bias[0],
                            f1: layer.attn_bias[1],
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(n_edges as u32);
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.attn_fwd,
                            &[
                                ws.edges.raw()?,
                                layer.attn_weight.raw()?,
                                fc.sig_recv.raw()?,
                                fc.sig_send.raw()?,
                            ],
                            wx,
                            wy,
                        );

                        Self::encode_edge_mlp_fwd(
                            device,
                            &mut pass,
                            &self.pipelines,
                            &mut self.params,
                            &params_buf,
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
                            &ws.dummy_pre,
                            &mut fc.updated_edges,
                            &mut fc.edge_mlp,
                            true,
                        )?;

                        let (wx, wy) = dispatch_1d_grid(((n_nodes * d) as u32).div_ceil(256));
                        let off_s = self.params.push(Params {
                            p0: n_nodes as u32,
                            p1: d as u32,
                            ..Default::default()
                        });
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off_s,
                            &self.pipelines.seg_sum_fwd_one,
                            &[
                                fc.updated_edges.raw()?,
                                fc.sig_send.raw()?,
                                ws.cutoffs.raw()?,
                                ws.send_ptr.raw()?,
                                ws.send_idx.raw()?,
                                ws.sent_agg.raw()?,
                            ],
                            wx,
                            wy,
                        );
                        let off_r = self.params.push(Params {
                            p0: n_nodes as u32,
                            p1: d as u32,
                            ..Default::default()
                        });
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off_r,
                            &self.pipelines.seg_sum_fwd_one,
                            &[
                                fc.updated_edges.raw()?,
                                fc.sig_recv.raw()?,
                                ws.cutoffs.raw()?,
                                ws.recv_ptr.raw()?,
                                ws.recv_idx.raw()?,
                                ws.recv_agg.raw()?,
                            ],
                            wx,
                            wy,
                        );
                    } else {
                        let len = (n_nodes * d) as u32;
                        let off = self.params.push(Params {
                            p0: len,
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.zero,
                            &[ws.sent_agg.raw()?],
                            wx,
                            wy,
                        );
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.zero,
                            &[ws.recv_agg.raw()?],
                            wx,
                            wy,
                        );
                    }

                    let (wx, wy) = dispatch_1d_grid(((n_nodes * d) as u32).div_ceil(256));
                    let off = self.params.push(Params {
                        p0: n_nodes as u32,
                        p1: d as u32,
                        ..Default::default()
                    });
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off,
                        &self.pipelines.node_concat3,
                        &[
                            ws.nodes.raw()?,
                            ws.recv_agg.raw()?,
                            ws.sent_agg.raw()?,
                            ws.node_mlp_in.raw()?,
                        ],
                        wx,
                        wy,
                    );
                    Self::encode_mlp_norm_fwd(
                        device,
                        &mut pass,
                        &self.pipelines,
                        &mut self.params,
                        &params_buf,
                        &layer.node_mlp,
                        &ws.node_mlp_in,
                        n_nodes,
                        &mut ws.updated_nodes,
                        &mut ws.scratch_a,
                        &mut ws.scratch_b,
                        &ws.dummy_pre,
                        Some(&mut fc.node_mlp),
                        &mut ws.enc_node_norm_in,
                        &mut ws.enc_node_inv_rms,
                    )?;
                    let len_n = (n_nodes * d) as u32;
                    let off_n = self.params.push(Params {
                        p0: len_n,
                        ..Default::default()
                    });
                    let (wx_n, wy_n) = dispatch_1d_grid(len_n.div_ceil(256));
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off_n,
                        &self.pipelines.add_inplace,
                        &[ws.nodes.raw()?, ws.updated_nodes.raw()?],
                        wx_n,
                        wy_n,
                    );
                    if n_edges > 0 {
                        let len_e = (n_edges * d) as u32;
                        let off_e = self.params.push(Params {
                            p0: len_e,
                            ..Default::default()
                        });
                        let (wx_e, wy_e) = dispatch_1d_grid(len_e.div_ceil(256));
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off_e,
                            &self.pipelines.add_inplace,
                            &[ws.edges.raw()?, fc.updated_edges.raw()?],
                            wx_e,
                            wy_e,
                        );
                    }
                } else {
                    if n_edges > 0 {
                        let (sig_recv, sig_send) = if use_checkpoint {
                            let ckpt = &mut ws.checkpoints[layer_idx];
                            ckpt.sig_recv.ensure_f32(device, n_edges)?;
                            ckpt.sig_send.ensure_f32(device, n_edges)?;
                            (ckpt.sig_recv.raw()?, ckpt.sig_send.raw()?)
                        } else {
                            ws.tmp_sig_recv.ensure_f32(device, n_edges)?;
                            ws.tmp_sig_send.ensure_f32(device, n_edges)?;
                            (ws.tmp_sig_recv.raw()?, ws.tmp_sig_send.raw()?)
                        };
                        let off = self.params.push(Params {
                            p0: n_edges as u32,
                            p1: d as u32,
                            f0: layer.attn_bias[0],
                            f1: layer.attn_bias[1],
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(n_edges as u32);
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.attn_fwd,
                            &[
                                ws.edges.raw()?,
                                layer.attn_weight.raw()?,
                                sig_recv,
                                sig_send,
                            ],
                            wx,
                            wy,
                        );

                        Self::encode_edge_mlp_fwd(
                            device,
                            &mut pass,
                            &self.pipelines,
                            &mut self.params,
                            &params_buf,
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
                            &ws.dummy_pre,
                            &mut ws.updated_edges,
                            &mut ws.recomp_edge_cache,
                            false,
                        )?;

                        let (sig_recv, sig_send) = if use_checkpoint {
                            (
                                ws.checkpoints[layer_idx].sig_recv.raw()?,
                                ws.checkpoints[layer_idx].sig_send.raw()?,
                            )
                        } else {
                            (ws.tmp_sig_recv.raw()?, ws.tmp_sig_send.raw()?)
                        };
                        let (wx, wy) = dispatch_1d_grid(((n_nodes * d) as u32).div_ceil(256));
                        let off_s = self.params.push(Params {
                            p0: n_nodes as u32,
                            p1: d as u32,
                            ..Default::default()
                        });
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off_s,
                            &self.pipelines.seg_sum_fwd_one,
                            &[
                                ws.updated_edges.raw()?,
                                sig_send,
                                ws.cutoffs.raw()?,
                                ws.send_ptr.raw()?,
                                ws.send_idx.raw()?,
                                ws.sent_agg.raw()?,
                            ],
                            wx,
                            wy,
                        );
                        let off_r = self.params.push(Params {
                            p0: n_nodes as u32,
                            p1: d as u32,
                            ..Default::default()
                        });
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off_r,
                            &self.pipelines.seg_sum_fwd_one,
                            &[
                                ws.updated_edges.raw()?,
                                sig_recv,
                                ws.cutoffs.raw()?,
                                ws.recv_ptr.raw()?,
                                ws.recv_idx.raw()?,
                                ws.recv_agg.raw()?,
                            ],
                            wx,
                            wy,
                        );
                    } else {
                        let len = (n_nodes * d) as u32;
                        let off = self.params.push(Params {
                            p0: len,
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.zero,
                            &[ws.sent_agg.raw()?],
                            wx,
                            wy,
                        );
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.zero,
                            &[ws.recv_agg.raw()?],
                            wx,
                            wy,
                        );
                    }

                    let (wx, wy) = dispatch_1d_grid(((n_nodes * d) as u32).div_ceil(256));
                    let off = self.params.push(Params {
                        p0: n_nodes as u32,
                        p1: d as u32,
                        ..Default::default()
                    });
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off,
                        &self.pipelines.node_concat3,
                        &[
                            ws.nodes.raw()?,
                            ws.recv_agg.raw()?,
                            ws.sent_agg.raw()?,
                            ws.node_mlp_in.raw()?,
                        ],
                        wx,
                        wy,
                    );
                    Self::encode_mlp_norm_fwd(
                        device,
                        &mut pass,
                        &self.pipelines,
                        &mut self.params,
                        &params_buf,
                        &layer.node_mlp,
                        &ws.node_mlp_in,
                        n_nodes,
                        &mut ws.updated_nodes,
                        &mut ws.scratch_a,
                        &mut ws.scratch_b,
                        &ws.dummy_pre,
                        if use_checkpoint {
                            Some(&mut ws.checkpoints[layer_idx].node_mlp)
                        } else {
                            None
                        },
                        &mut ws.enc_node_norm_in,
                        &mut ws.enc_node_inv_rms,
                    )?;
                    let len_n = (n_nodes * d) as u32;
                    let off_n = self.params.push(Params {
                        p0: len_n,
                        ..Default::default()
                    });
                    let (wx_n, wy_n) = dispatch_1d_grid(len_n.div_ceil(256));
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off_n,
                        &self.pipelines.add_inplace,
                        &[ws.nodes.raw()?, ws.updated_nodes.raw()?],
                        wx_n,
                        wy_n,
                    );
                    if n_edges > 0 {
                        let len_e = (n_edges * d) as u32;
                        let off_e = self.params.push(Params {
                            p0: len_e,
                            ..Default::default()
                        });
                        let (wx_e, wy_e) = dispatch_1d_grid(len_e.div_ceil(256));
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off_e,
                            &self.pipelines.add_inplace,
                            &[ws.edges.raw()?, ws.updated_edges.raw()?],
                            wx_e,
                            wy_e,
                        );
                    }
                }
            }
        }

        let out_bytes = n_nodes * d * 4;
        let rb = ws.rb_nodes.ensure_bytes(device, out_bytes)?;
        encoder.copy_buffer_to_buffer(ws.nodes.raw()?, 0, rb, 0, out_bytes as u64);

        self.params.upload_into(queue, &params_buf)?;
        queue.submit(Some(encoder.finish()));

        Self::readback_f32(
            device,
            ws.rb_nodes.buf.as_ref().unwrap(),
            n_nodes * d,
            &mut ws.host_nodes,
        )?;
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

        self.params.reset();
        let params_buf = self
            .params
            .ensure_capacity_for(device, self.layers.len() * 80 + 128)
            .clone();

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("orb-wgpu-bwd"),
        });

        encoder.clear_buffer(ws.d_edges.raw()?, 0, Some((n_edges * d * 4) as u64));
        encoder.clear_buffer(ws.d_cut_dattn.raw()?, 0, Some((n_edges * 3 * 4) as u64));

        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("orb-wgpu-bwd-pass"),
                timestamp_writes: None,
            });

            for (layer_idx, layer) in self.layers.iter().enumerate().rev() {
                if use_checkpoint {
                    let ckpt = &ws.checkpoints[layer_idx];
                    Self::encode_mlp_norm_bwd(
                        device,
                        &mut pass,
                        &self.pipelines,
                        &mut self.params,
                        &params_buf,
                        &layer.node_mlp,
                        &ckpt.node_mlp,
                        &ws.d_nodes,
                        n_nodes,
                        &mut ws.d_node_mlp_in,
                        &mut ws.d_norm_tmp,
                        &mut ws.scratch_a,
                        &mut ws.scratch_b,
                    )?;
                    let (wx, wy) = dispatch_1d_grid(((n_nodes * d) as u32).div_ceil(256));
                    let off = self.params.push(Params {
                        p0: n_nodes as u32,
                        p1: d as u32,
                        ..Default::default()
                    });
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off,
                        &self.pipelines.node_split3,
                        &[
                            ws.d_node_mlp_in.raw()?,
                            ws.d_nodes.raw()?,
                            ws.d_recv_agg.raw()?,
                            ws.d_sent_agg.raw()?,
                        ],
                        wx,
                        wy,
                    );

                    // Recompute edge_mlp forward for this layer from checkpointed (nodes_c, edges_in)
                    Self::encode_edge_mlp_fwd(
                        device,
                        &mut pass,
                        &self.pipelines,
                        &mut self.params,
                        &params_buf,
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
                        &ws.dummy_pre,
                        &mut ws.updated_edges,
                        &mut ws.recomp_edge_cache,
                        true,
                    )?;

                    // Seed d_updated_edges = d_edges
                    {
                        let len = (n_edges * d) as u32;
                        let off = self.params.push(Params {
                            p0: len,
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.copy,
                            &[ws.d_updated_edges.raw()?, ws.d_edges.raw()?],
                            wx,
                            wy,
                        );
                    }
                    let (wx_e, wy_e) = dispatch_1d_grid(n_edges as u32);
                    let off_r = self.params.push(Params {
                        p0: n_edges as u32,
                        p1: d as u32,
                        p2: 0,
                        ..Default::default()
                    });
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off_r,
                        &self.pipelines.seg_sum_bwd_one,
                        &[
                            ws.updated_edges.raw()?,
                            ws.d_recv_agg.raw()?,
                            ws.receivers.raw()?,
                            ckpt.sig_recv.raw()?,
                            ws.cutoffs.raw()?,
                            ws.d_updated_edges.raw()?,
                            ws.d_cut_dattn.raw()?,
                        ],
                        wx_e,
                        wy_e,
                    );
                    let off_s = self.params.push(Params {
                        p0: n_edges as u32,
                        p1: d as u32,
                        p2: 1,
                        ..Default::default()
                    });
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off_s,
                        &self.pipelines.seg_sum_bwd_one,
                        &[
                            ws.updated_edges.raw()?,
                            ws.d_sent_agg.raw()?,
                            ws.senders.raw()?,
                            ckpt.sig_send.raw()?,
                            ws.cutoffs.raw()?,
                            ws.d_updated_edges.raw()?,
                            ws.d_cut_dattn.raw()?,
                        ],
                        wx_e,
                        wy_e,
                    );

                    // d_edges += d_attn @ attn_weight
                    let (wx_ab, wy_ab) = dispatch_1d_grid(((n_edges * d) as u32).div_ceil(256));
                    let off_ab = self.params.push(Params {
                        p0: n_edges as u32,
                        p1: d as u32,
                        ..Default::default()
                    });
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off_ab,
                        &self.pipelines.attn_bwd_add,
                        &[
                            ws.d_edges.raw()?,
                            ws.d_cut_dattn.raw()?,
                            layer.attn_weight.raw()?,
                        ],
                        wx_ab,
                        wy_ab,
                    );

                    Self::encode_edge_mlp_bwd(
                        device,
                        &mut pass,
                        &self.pipelines,
                        &mut self.params,
                        &params_buf,
                        layer,
                        &ws.recomp_edge_cache,
                        &ws.d_updated_edges,
                        n_nodes,
                        n_edges,
                        &ws.send_ptr,
                        &ws.send_idx,
                        &ws.recv_ptr,
                        &ws.recv_idx,
                        &ws.d_edges,
                        &ws.d_nodes,
                        &mut ws.d_norm_tmp,
                        &mut ws.scratch_a,
                        &mut ws.scratch_b,
                        &mut ws.d_hs,
                        &mut ws.d_hr,
                    )?;
                } else {
                    let fc = &ws.fast_caches[layer_idx];
                    Self::encode_mlp_norm_bwd(
                        device,
                        &mut pass,
                        &self.pipelines,
                        &mut self.params,
                        &params_buf,
                        &layer.node_mlp,
                        &fc.node_mlp,
                        &ws.d_nodes,
                        n_nodes,
                        &mut ws.d_node_mlp_in,
                        &mut ws.d_norm_tmp,
                        &mut ws.scratch_a,
                        &mut ws.scratch_b,
                    )?;
                    let (wx, wy) = dispatch_1d_grid(((n_nodes * d) as u32).div_ceil(256));
                    let off = self.params.push(Params {
                        p0: n_nodes as u32,
                        p1: d as u32,
                        ..Default::default()
                    });
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off,
                        &self.pipelines.node_split3,
                        &[
                            ws.d_node_mlp_in.raw()?,
                            ws.d_nodes.raw()?,
                            ws.d_recv_agg.raw()?,
                            ws.d_sent_agg.raw()?,
                        ],
                        wx,
                        wy,
                    );

                    {
                        let len = (n_edges * d) as u32;
                        let off = self.params.push(Params {
                            p0: len,
                            ..Default::default()
                        });
                        let (wx, wy) = dispatch_1d_grid(len.div_ceil(256));
                        Self::dispatch(
                            device,
                            &mut pass,
                            &params_buf,
                            off,
                            &self.pipelines.copy,
                            &[ws.d_updated_edges.raw()?, ws.d_edges.raw()?],
                            wx,
                            wy,
                        );
                    }
                    let (wx_e, wy_e) = dispatch_1d_grid(n_edges as u32);
                    let off_r = self.params.push(Params {
                        p0: n_edges as u32,
                        p1: d as u32,
                        p2: 0,
                        ..Default::default()
                    });
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off_r,
                        &self.pipelines.seg_sum_bwd_one,
                        &[
                            fc.updated_edges.raw()?,
                            ws.d_recv_agg.raw()?,
                            ws.receivers.raw()?,
                            fc.sig_recv.raw()?,
                            ws.cutoffs.raw()?,
                            ws.d_updated_edges.raw()?,
                            ws.d_cut_dattn.raw()?,
                        ],
                        wx_e,
                        wy_e,
                    );
                    let off_s = self.params.push(Params {
                        p0: n_edges as u32,
                        p1: d as u32,
                        p2: 1,
                        ..Default::default()
                    });
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off_s,
                        &self.pipelines.seg_sum_bwd_one,
                        &[
                            fc.updated_edges.raw()?,
                            ws.d_sent_agg.raw()?,
                            ws.senders.raw()?,
                            fc.sig_send.raw()?,
                            ws.cutoffs.raw()?,
                            ws.d_updated_edges.raw()?,
                            ws.d_cut_dattn.raw()?,
                        ],
                        wx_e,
                        wy_e,
                    );

                    let (wx_ab, wy_ab) = dispatch_1d_grid(((n_edges * d) as u32).div_ceil(256));
                    let off_ab = self.params.push(Params {
                        p0: n_edges as u32,
                        p1: d as u32,
                        ..Default::default()
                    });
                    Self::dispatch(
                        device,
                        &mut pass,
                        &params_buf,
                        off_ab,
                        &self.pipelines.attn_bwd_add,
                        &[
                            ws.d_edges.raw()?,
                            ws.d_cut_dattn.raw()?,
                            layer.attn_weight.raw()?,
                        ],
                        wx_ab,
                        wy_ab,
                    );

                    Self::encode_edge_mlp_bwd(
                        device,
                        &mut pass,
                        &self.pipelines,
                        &mut self.params,
                        &params_buf,
                        layer,
                        &fc.edge_mlp,
                        &ws.d_updated_edges,
                        n_nodes,
                        n_edges,
                        &ws.send_ptr,
                        &ws.send_idx,
                        &ws.recv_ptr,
                        &ws.recv_idx,
                        &ws.d_edges,
                        &ws.d_nodes,
                        &mut ws.d_norm_tmp,
                        &mut ws.scratch_a,
                        &mut ws.scratch_b,
                        &mut ws.d_hs,
                        &mut ws.d_hr,
                    )?;
                }
            }

            // Backward through encoder_edge
            Self::encode_mlp_norm_bwd(
                device,
                &mut pass,
                &self.pipelines,
                &mut self.params,
                &params_buf,
                &self.encoder_edge,
                &ws.enc_edge_cache,
                &ws.d_edges,
                n_edges,
                &mut ws.d_edge_in,
                &mut ws.d_norm_tmp,
                &mut ws.scratch_a,
                &mut ws.scratch_b,
            )?;
        }

        let de_bytes = n_edges * 128 * 4;
        let dc_bytes = n_edges * 4;
        let rb_de = ws.rb_d_edge_in.ensure_bytes(device, de_bytes)?;
        encoder.copy_buffer_to_buffer(ws.d_edge_in.raw()?, 0, rb_de, 0, de_bytes as u64);
        let rb_dc = ws.rb_d_cut.ensure_bytes(device, dc_bytes)?;
        encoder.copy_buffer_to_buffer(ws.d_cut_dattn.raw()?, 0, rb_dc, 0, dc_bytes as u64);

        self.params.upload_into(queue, &params_buf)?;
        queue.submit(Some(encoder.finish()));

        Self::readback_f32(
            device,
            ws.rb_d_edge_in.buf.as_ref().unwrap(),
            n_edges * 128,
            &mut ws.host_d_edge_in,
        )?;
        Self::readback_f32(
            device,
            ws.rb_d_cut.buf.as_ref().unwrap(),
            n_edges,
            &mut ws.host_d_cutoffs,
        )?;
        Ok((&ws.host_d_edge_in, &ws.host_d_cutoffs))
    }
}
