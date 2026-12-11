//! Cached one-shot SGEMM micro-probe for `ComputeDevice::Auto` on `wgpu` adapters.
//!
//! Integrated/onboard GPUs (e.g. Intel UHD / Iris Xe, older AMD iGPUs) and virtualized
//! adapters can be substantially slower than multi-threaded `faer` CPU SGEMM, while also
//! paying shader-compilation and weight-upload startup latency on every worker launch.
//!
//! Rather than hardcoding vendor blocklists, `Auto` runs a single representative
//! `edge_mlp` SGEMM (`512 x 1024 x 256`) on the candidate `wgpu` adapter vs `faer` CPU,
//! caches the verdict keyed by adapter/driver/thread fingerprint, and skips `wgpu`
//! initialization completely on subsequent runs whenever CPU wins.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Bump whenever the WGSL SGEMM kernel or probe workload changes materially so
/// cached verdicts are automatically refreshed on upgrade.
pub const PROBE_VERSION: u32 = 1;

/// Minimum `cpu_ms / gpu_ms` ratio required for `Auto` to choose an integrated/other GPU
/// (pays back per-session shader compilation, weight upload, and readback overhead).
pub const INTEGRATED_REQUIRED_SPEEDUP: f64 = 1.30;

/// Minimum `cpu_ms / gpu_ms` ratio required for `Auto` to choose a discrete GPU
/// (catches slow entry-level laptop dGPUs or driver-throttled adapters).
pub const DISCRETE_REQUIRED_SPEEDUP: f64 = 1.15;

#[cfg(any(test, all(feature = "engine", feature = "wgpu")))]
const MAX_CACHE_ENTRIES: usize = 16;

/// Hardware & driver fingerprint for one cached GPU-vs-CPU probe verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeKey {
    pub probe_version: u32,
    pub adapter_name: String,
    pub vendor: u32,
    pub device_id: u32,
    pub device_type: String,
    pub backend: String,
    pub driver: String,
    pub driver_info: String,
    pub cpu_threads: usize,
}

/// Cached outcome of comparing `wgpu` FP32 SGEMM against CPU `faer` SGEMM.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuProbeVerdict {
    pub key: ProbeKey,
    pub prefer_gpu: bool,
    pub gpu_ms: f64,
    pub cpu_ms: f64,
    pub required_speedup: f64,
}

impl GpuProbeVerdict {
    /// How many times faster GPU was than CPU (`cpu_ms / gpu_ms`).
    pub fn gpu_speedup(&self) -> f64 {
        if self.gpu_ms.is_finite() && self.gpu_ms > 0.0 && self.cpu_ms.is_finite() {
            self.cpu_ms / self.gpu_ms
        } else {
            0.0
        }
    }

    /// How many times faster CPU was than GPU (`gpu_ms / cpu_ms`).
    pub fn cpu_speedup(&self) -> f64 {
        if self.cpu_ms.is_finite() && self.cpu_ms > 0.0 && self.gpu_ms.is_finite() {
            self.gpu_ms / self.cpu_ms
        } else {
            0.0
        }
    }
}

/// Required GPU speedup over CPU for `Auto` to select a given adapter class.
pub fn required_speedup_for(device_type: &str) -> f64 {
    if device_type == "discrete" {
        DISCRETE_REQUIRED_SPEEDUP
    } else {
        INTEGRATED_REQUIRED_SPEEDUP
    }
}

/// Decide whether `Auto` should prefer GPU given measured SGEMM timings in ms.
pub fn should_prefer_gpu(device_type: &str, gpu_ms: f64, cpu_ms: f64) -> bool {
    if !gpu_ms.is_finite() || gpu_ms <= 0.0 || !cpu_ms.is_finite() || cpu_ms <= 0.0 {
        return false;
    }
    cpu_ms >= gpu_ms * required_speedup_for(device_type)
}

/// Default MLIP CPU thread count: one per physical core. SMT siblings share the FMA
/// units and the memory bandwidth that bound the GNN, so they only add contention.
pub fn default_auto_threads() -> usize {
    physical_cores()
}

/// Physical CPU cores available to this process (logical CPUs when unknown).
pub fn physical_cores() -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CORES.get_or_init(|| {
        let logical = std::thread::available_parallelism().map_or(1, |n| n.get());
        num_cpus::get_physical().clamp(1, logical)
    })
}

/// How long a remembered "Auto uses CPU" verdict skips GPU adapter enumeration.
pub const AUTO_HINT_TTL_SECS: u64 = 24 * 60 * 60;

/// Last resolved `Auto` choice, so a CPU verdict opens without creating a `wgpu`
/// instance. Every full adapter evaluation (Settings, or an expired hint) rewrites it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoHint {
    pub probe_version: u32,
    pub cpu_threads: usize,
    pub prefer_gpu: bool,
    pub written_unix_secs: u64,
    #[serde(default)]
    pub adapter: Option<String>,
}

fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Sibling of the probe cache holding the last `Auto` choice.
pub fn auto_hint_path() -> Option<PathBuf> {
    let cache = probe_cache_path()?;
    let stem = cache.file_stem()?.to_string_lossy().into_owned();
    Some(cache.with_file_name(format!("{stem}.auto.json")))
}

fn hint_is_fresh_cpu(hint: &AutoHint, cpu_threads: usize, now: u64) -> bool {
    hint.probe_version == PROBE_VERSION
        && hint.cpu_threads == cpu_threads.max(1)
        && !hint.prefer_gpu
        && now >= hint.written_unix_secs
        && now - hint.written_unix_secs < AUTO_HINT_TTL_SECS
}

/// Whether a fresh remembered verdict says `Auto` should run on CPU with `cpu_threads`.
pub fn cached_auto_prefers_cpu(cpu_threads: usize) -> bool {
    if std::env::var("RESHIKI_MLIP_SKIP_GPU_PROBE")
        .ok()
        .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"))
    {
        return false;
    }
    auto_hint_path().is_some_and(|path| cached_auto_prefers_cpu_at(&path, cpu_threads))
}

fn cached_auto_prefers_cpu_at(path: &Path, cpu_threads: usize) -> bool {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<AutoHint>(&bytes).ok())
        .is_some_and(|hint| hint_is_fresh_cpu(&hint, cpu_threads, unix_secs()))
}

/// Remember the `Auto` choice for `cpu_threads` (best effort, atomic replace).
pub fn store_auto_hint(cpu_threads: usize, prefer_gpu: bool, adapter: Option<&str>) {
    if let Some(path) = auto_hint_path() {
        store_auto_hint_at(&path, cpu_threads, prefer_gpu, adapter);
    }
}

fn store_auto_hint_at(path: &Path, cpu_threads: usize, prefer_gpu: bool, adapter: Option<&str>) {
    let hint = AutoHint {
        probe_version: PROBE_VERSION,
        cpu_threads: cpu_threads.max(1),
        prefer_gpu,
        written_unix_secs: unix_secs(),
        adapter: adapter.map(str::to_owned),
    };
    let (Some(parent), Ok(json)) = (path.parent(), serde_json::to_vec_pretty(&hint)) else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let tmp = parent.join(format!(
        ".mlip-auto-hint.{}.{:?}.tmp",
        std::process::id(),
        std::thread::current().id()
    ));
    if fs::write(&tmp, json).is_err() || fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

/// Path to the on-disk probe cache (`RESHIKI_MLIP_PROBE_CACHE` overrides for tests).
pub fn probe_cache_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("RESHIKI_MLIP_PROBE_CACHE") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    let dirs = directories_next::ProjectDirs::from("org", "reshiki", "ReShiki")?;
    Some(dirs.cache_dir().join("mlip-gpu-probe.json"))
}

fn load_cache_from(path: &Path) -> Vec<GpuProbeVerdict> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

#[cfg(any(test, all(feature = "engine", feature = "wgpu")))]
fn save_cache_atomic(path: &Path, entries: &[GpuProbeVerdict]) {
    let Some(parent) = path.parent() else {
        return;
    };
    let Ok(json) = serde_json::to_vec_pretty(entries) else {
        return;
    };
    let tmp_name = format!(
        ".mlip-gpu-probe.{}.{:?}.tmp",
        std::process::id(),
        std::thread::current().id()
    );
    let tmp = parent.join(tmp_name);
    if fs::write(&tmp, &json).is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    // Keep replacement strictly atomic; on Windows a concurrent reader can briefly
    // block rename, so retry a few times rather than truncating the live file.
    for attempt in 0..4 {
        if fs::rename(&tmp, path).is_ok() {
            return;
        }
        if attempt < 3 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let _ = fs::remove_file(&tmp);
}

/// Look up a cached verdict matching `key` from disk.
pub fn lookup_cached_verdict(key: &ProbeKey) -> Option<GpuProbeVerdict> {
    let path = probe_cache_path()?;
    lookup_cached_verdict_at(&path, key)
}

fn lookup_cached_verdict_at(path: &Path, key: &ProbeKey) -> Option<GpuProbeVerdict> {
    load_cache_from(path)
        .into_iter()
        .find(|entry| &entry.key == key)
}

#[cfg(any(test, all(feature = "engine", feature = "wgpu")))]
fn store_cached_verdict_at(path: &Path, verdict: &GpuProbeVerdict) {
    // Only persist measured probe results; keep transient GPU/device failures session-only
    // so a recovered GPU is retried in future sessions.
    if !verdict.gpu_ms.is_finite()
        || verdict.gpu_ms <= 0.0
        || !verdict.cpu_ms.is_finite()
        || verdict.cpu_ms <= 0.0
    {
        return;
    }
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let lock_path = parent.join(".mlip-gpu-probe.lock");
    let Ok(lock_file) = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
    else {
        return;
    };
    if lock_file.lock().is_err() {
        return;
    }
    let mut entries = load_cache_from(path);
    entries.retain(|e| e.key != verdict.key);
    entries.insert(0, verdict.clone());
    entries.truncate(MAX_CACHE_ENTRIES);
    save_cache_atomic(path, &entries);
    let _ = lock_file.unlock();
}

#[cfg(feature = "wgpu")]
pub fn probe_key_from_adapter(info: &wgpu::AdapterInfo, cpu_threads: usize) -> ProbeKey {
    let device_type = match info.device_type {
        wgpu::DeviceType::DiscreteGpu => "discrete",
        wgpu::DeviceType::IntegratedGpu => "integrated",
        wgpu::DeviceType::VirtualGpu => "virtual",
        wgpu::DeviceType::Cpu => "cpu",
        wgpu::DeviceType::Other => "other",
    }
    .to_owned();
    let backend = match info.backend {
        wgpu::Backend::Vulkan => "Vulkan",
        wgpu::Backend::Metal => "Metal",
        wgpu::Backend::Dx12 => "DX12",
        wgpu::Backend::Gl => "OpenGL",
        _ => "GPU",
    }
    .to_owned();
    ProbeKey {
        probe_version: PROBE_VERSION,
        adapter_name: info.name.clone(),
        vendor: info.vendor,
        device_id: info.device,
        device_type,
        backend,
        driver: info.driver.clone(),
        driver_info: info.driver_info.clone(),
        cpu_threads: cpu_threads.max(1),
    }
}

#[cfg(all(feature = "engine", feature = "wgpu"))]
mod live_probe {
    use super::*;
    use std::time::Instant;

    use bytemuck::{Pod, Zeroable};

    use crate::gemm::{Backend, sgemm_nt};

    // Representative OrbMol `edge_mlp` workload: 10 batched SGEMM dispatches in one
    // CommandEncoder submission (matches real forward/backward submission amortization,
    // avoiding false rejections of fast discrete GPUs due to single-dispatch fence latency).
    const PROBE_M: usize = 512;
    const PROBE_N: usize = 1024;
    const PROBE_K: usize = 256;
    const PROBE_DISPATCHES: usize = 10;

    // Minimal single-kernel WGSL matching `k_sgemm_nt` in `wgpu_kernels.wgsl` so
    // the probe does not compile the other 24 GNN pipelines just to decide CPU vs GPU.
    const PROBE_SGEMM_WGSL: &str = r#"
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
@group(0) @binding(1) var<storage, read> gemm_a: array<f32>;
@group(0) @binding(2) var<storage, read> gemm_b: array<f32>;
@group(0) @binding(3) var<storage, read_write> gemm_c: array<f32>;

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

    let row_base = wg_id.y * 64u;
    let col_base = wg_id.x * 64u;
    let lx = lid.x;
    let ly = lid.y;
    let tid = ly * 16u + lx;

    var acc0 = vec4<f32>(0.0);
    var acc1 = vec4<f32>(0.0);
    var acc2 = vec4<f32>(0.0);
    var acc3 = vec4<f32>(0.0);
    var acc4 = vec4<f32>(0.0);
    var acc5 = vec4<f32>(0.0);
    var acc6 = vec4<f32>(0.0);
    var acc7 = vec4<f32>(0.0);

    let a_row0 = tid / 16u;
    let a_col = tid & 15u;
    let r0 = ly * 8u;
    let c0 = lx * 4u;

    let num_tiles = (k + 15u) / 16u;
    for (var t: u32 = 0u; t < num_tiles; t = t + 1u) {
        let k0 = t * 16u;
        let gk = k0 + a_col;

        for (var i: u32 = 0u; i < 8u; i = i + 1u) {
            let r = a_row0 + i * 8u;
            let gr = row_base + r;
            var val = 0.0;
            if (gr < m && gk < k) {
                val = gemm_a[gr * k + gk];
            }
            tile_a[r * 17u + a_col] = val;
        }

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
}
"#;

    #[repr(C)]
    #[derive(Clone, Copy, Default, Pod, Zeroable)]
    struct ProbeParams {
        p0: u32,
        p1: u32,
        p2: u32,
        p3: u32,
        f0: f32,
        f1: f32,
        f2: f32,
        pad: f32,
    }

    fn median_ms(mut samples: Vec<f64>) -> f64 {
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    }

    fn time_gpu_sgemm(adapter: &wgpu::Adapter, a: &[f32], b: &[f32]) -> Option<f64> {
        let adapter_limits = adapter.limits();
        if adapter_limits.max_storage_buffers_per_shader_stage < 7 {
            return None;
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
            label: Some("reshiki-mlip-probe"),
            required_features: wgpu::Features::empty(),
            required_limits,
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .ok()?;

        device.push_error_scope(wgpu::ErrorFilter::Validation);
        device.push_error_scope(wgpu::ErrorFilter::Internal);

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("reshiki-mlip-probe-sgemm"),
            source: wgpu::ShaderSource::Wgsl(PROBE_SGEMM_WGSL.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("probe-k_sgemm_nt"),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("k_sgemm_nt"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });

        let params = ProbeParams {
            p0: PROBE_M as u32,
            p1: PROBE_N as u32,
            p2: PROBE_K as u32,
            ..Default::default()
        };
        let p_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("probe-params"),
            size: std::mem::size_of::<ProbeParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&p_buf, 0, bytemuck::bytes_of(&params));

        let a_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("probe-a"),
            size: (a.len() * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&a_buf, 0, bytemuck::cast_slice(a));

        let b_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("probe-b"),
            size: (b.len() * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&b_buf, 0, bytemuck::cast_slice(b));

        let c_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("probe-c"),
            size: (PROBE_M * PROBE_N * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });

        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: p_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: a_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: b_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: c_buf.as_entire_binding(),
                },
            ],
        });

        let wx = (PROBE_N as u32).div_ceil(64);
        let wy = (PROBE_M as u32).div_ceil(64);

        let run_once = |dispatches: usize| -> f64 {
            let t0 = Instant::now();
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("probe-enc"),
            });
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: None,
                    timestamp_writes: None,
                });
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &bg, &[]);
                for _ in 0..dispatches {
                    pass.dispatch_workgroups(wx, wy, 1);
                }
            }
            queue.submit(Some(enc.finish()));
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            t0.elapsed().as_secs_f64() * 1e3
        };

        // Single-dispatch warmup finishes lazy driver JIT compilation quickly even on slow iGPUs.
        let warmup_ms = run_once(1);
        let internal_err = pollster::block_on(device.pop_error_scope());
        let validation_err = pollster::block_on(device.pop_error_scope());
        if validation_err.is_some() || internal_err.is_some() {
            return None;
        }

        // If a very slow onboard GPU already took >80 ms on a single warmup dispatch,
        // scale down repeat count so probing never stalls startup.
        let iters = if warmup_ms > 80.0 { 1 } else { 3 };
        let mut samples = Vec::with_capacity(iters);
        for _ in 0..iters {
            samples.push(run_once(PROBE_DISPATCHES));
        }
        Some(median_ms(samples))
    }

    fn time_cpu_sgemm(threads: usize, a: &[f32], b: &[f32]) -> f64 {
        let cpu = Backend::default_cpu();
        let mut c = vec![0.0_f32; PROBE_M * PROBE_N];
        // Warmup
        sgemm_nt(cpu, threads, PROBE_M, PROBE_N, PROBE_K, a, b, &mut c);
        let mut samples = Vec::with_capacity(3);
        for _ in 0..3 {
            let t0 = Instant::now();
            for _ in 0..PROBE_DISPATCHES {
                sgemm_nt(cpu, threads, PROBE_M, PROBE_N, PROBE_K, a, b, &mut c);
            }
            samples.push(t0.elapsed().as_secs_f64() * 1e3);
        }
        std::hint::black_box(c[0]);
        median_ms(samples)
    }

    /// Evaluate whether `Auto` should use `adapter` or fall back to CPU `faer`.
    /// Checks the on-disk cache first and runs the one-shot SGEMM micro-probe on miss.
    pub fn evaluate_wgpu_adapter(adapter: &wgpu::Adapter, cpu_threads: usize) -> GpuProbeVerdict {
        let info = adapter.get_info();
        let threads = cpu_threads.max(1);
        let key = probe_key_from_adapter(&info, threads);
        let required_speedup = required_speedup_for(&key.device_type);

        if std::env::var("RESHIKI_MLIP_SKIP_GPU_PROBE")
            .ok()
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"))
        {
            return GpuProbeVerdict {
                key,
                prefer_gpu: true,
                gpu_ms: 1.0,
                cpu_ms: required_speedup,
                required_speedup,
            };
        }

        let cache_path = probe_cache_path();
        if let Some(ref path) = cache_path
            && let Some(cached) = lookup_cached_verdict_at(path, &key)
        {
            store_auto_hint(threads, cached.prefer_gpu, Some(&info.name));
            return cached;
        }

        // Deterministic non-zero inputs so neither driver nor CPU short-circuits zeros.
        let a: Vec<f32> = (0..PROBE_M * PROBE_K)
            .map(|i| (((i * 37 + 11) % 997) as f32) * 0.002 - 1.0)
            .collect();
        let b: Vec<f32> = (0..PROBE_N * PROBE_K)
            .map(|i| (((i * 53 + 7) % 991) as f32) * 0.002 - 1.0)
            .collect();

        let cpu_ms = time_cpu_sgemm(threads, &a, &b);
        let gpu_measured = time_gpu_sgemm(adapter, &a, &b);
        let (prefer_gpu, gpu_ms) = match gpu_measured {
            Some(ms) if ms.is_finite() && ms > 0.0 => {
                (should_prefer_gpu(&key.device_type, ms, cpu_ms), ms)
            }
            _ => (false, 0.0),
        };

        let verdict = GpuProbeVerdict {
            key,
            prefer_gpu,
            gpu_ms,
            cpu_ms,
            required_speedup,
        };
        if gpu_ms > 0.0
            && let Some(ref path) = cache_path
        {
            store_cached_verdict_at(path, &verdict);
            store_auto_hint(threads, verdict.prefer_gpu, Some(&info.name));
        }
        verdict
    }
}

#[cfg(all(feature = "engine", feature = "wgpu"))]
pub use live_probe::evaluate_wgpu_adapter;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_key(device_type: &str, driver_info: &str, cpu_threads: usize) -> ProbeKey {
        ProbeKey {
            probe_version: PROBE_VERSION,
            adapter_name: "Intel(R) UHD Graphics".into(),
            vendor: 0x8086,
            device_id: 0x9a49,
            device_type: device_type.into(),
            backend: "DX12".into(),
            driver: "Intel".into(),
            driver_info: driver_info.into(),
            cpu_threads,
        }
    }

    #[test]
    fn auto_hint_skips_gpu_only_for_fresh_matching_cpu_verdicts() {
        let dir = std::env::temp_dir().join(format!(
            "reshiki-mlip-hint-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = dir.join("probe.auto.json");
        let _ = fs::remove_dir_all(&dir);
        assert!(!cached_auto_prefers_cpu_at(&path, 8));

        store_auto_hint_at(&path, 8, false, Some("iGPU"));
        assert!(cached_auto_prefers_cpu_at(&path, 8));
        // A different thread count was never measured.
        assert!(!cached_auto_prefers_cpu_at(&path, 4));

        store_auto_hint_at(&path, 8, true, Some("dGPU"));
        assert!(!cached_auto_prefers_cpu_at(&path, 8));

        let now = unix_secs();
        let mut hint = AutoHint {
            probe_version: PROBE_VERSION,
            cpu_threads: 8,
            prefer_gpu: false,
            written_unix_secs: now - AUTO_HINT_TTL_SECS - 1,
            adapter: None,
        };
        assert!(
            !hint_is_fresh_cpu(&hint, 8, now),
            "expired hints re-check the GPU"
        );
        hint.written_unix_secs = now + 60;
        assert!(
            !hint_is_fresh_cpu(&hint, 8, now),
            "clock skew re-checks the GPU"
        );
        hint.written_unix_secs = now;
        hint.probe_version += 1;
        assert!(!hint_is_fresh_cpu(&hint, 8, now));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn physical_cores_is_positive_and_bounded_by_logical_cpus() {
        let logical = std::thread::available_parallelism().map_or(1, |n| n.get());
        assert!((1..=logical).contains(&physical_cores()));
        assert_eq!(default_auto_threads(), physical_cores());
    }

    #[test]
    fn decision_thresholds_distinguish_integrated_and_discrete_gpus() {
        // Integrated GPU slower than CPU -> reject
        assert!(!should_prefer_gpu("integrated", 42.0, 8.0));
        // Integrated GPU barely faster (1.2x < 1.3x margin) -> reject
        assert!(!should_prefer_gpu("integrated", 10.0, 12.0));
        // Fast integrated APU (2.5x faster than CPU) -> accept
        assert!(should_prefer_gpu("integrated", 4.0, 10.0));

        // Discrete GPU at 1.2x -> accept (>= 1.15x margin)
        assert!(should_prefer_gpu("discrete", 10.0, 12.0));
        // Weak discrete GPU slower than CPU -> reject
        assert!(!should_prefer_gpu("discrete", 15.0, 10.0));

        // Invalid timings always fail closed to CPU
        assert!(!should_prefer_gpu("discrete", 0.0, 10.0));
        assert!(!should_prefer_gpu("discrete", f64::NAN, 10.0));
        assert!(!should_prefer_gpu("discrete", f64::INFINITY, 10.0));
        assert!(!should_prefer_gpu("integrated", 2.0, 0.0));
    }

    #[test]
    fn cache_roundtrips_and_invalidates_on_driver_or_thread_change() {
        let dir = std::env::temp_dir().join(format!(
            "reshiki-mlip-probe-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = dir.join("mlip-gpu-probe.json");
        let _ = fs::remove_dir_all(&dir);

        let key1 = sample_key("integrated", "31.0.101.4502", 8);
        let verdict1 = GpuProbeVerdict {
            key: key1.clone(),
            prefer_gpu: false,
            gpu_ms: 48.0,
            cpu_ms: 9.6,
            required_speedup: INTEGRATED_REQUIRED_SPEEDUP,
        };
        store_cached_verdict_at(&path, &verdict1);

        let got = lookup_cached_verdict_at(&path, &key1).expect("cached verdict");
        assert!(!got.prefer_gpu);
        assert!((got.cpu_speedup() - 5.0).abs() < 1e-9);

        // Driver update invalidates cache lookup.
        let key_driver = sample_key("integrated", "32.0.101.6000", 8);
        assert!(lookup_cached_verdict_at(&path, &key_driver).is_none());

        // Different thread count invalidates cache lookup.
        let key_threads = sample_key("integrated", "31.0.101.4502", 4);
        assert!(lookup_cached_verdict_at(&path, &key_threads).is_none());

        // Storing a second adapter/driver keeps both entries in the cache.
        let verdict2 = GpuProbeVerdict {
            key: key_driver.clone(),
            prefer_gpu: true,
            gpu_ms: 3.0,
            cpu_ms: 9.6,
            required_speedup: INTEGRATED_REQUIRED_SPEEDUP,
        };
        store_cached_verdict_at(&path, &verdict2);
        assert!(lookup_cached_verdict_at(&path, &key1).is_some());
        assert!(
            lookup_cached_verdict_at(&path, &key_driver)
                .unwrap()
                .prefer_gpu
        );

        // Failed probes (gpu_ms == 0.0) stay session-only and are never persisted.
        let key_failed = sample_key("discrete", "transient-error", 8);
        let verdict_failed = GpuProbeVerdict {
            key: key_failed.clone(),
            prefer_gpu: false,
            gpu_ms: 0.0,
            cpu_ms: 8.0,
            required_speedup: DISCRETE_REQUIRED_SPEEDUP,
        };
        store_cached_verdict_at(&path, &verdict_failed);
        assert!(lookup_cached_verdict_at(&path, &key_failed).is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
