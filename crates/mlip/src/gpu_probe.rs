//! Cached one-shot SGEMM micro-probe for `ComputeDevice::Auto` on `wgpu` adapters.
//!
//! Integrated/onboard GPUs (e.g. Intel UHD / Iris Xe, older AMD iGPUs) and virtualized
//! adapters can be substantially slower than multi-threaded `faer` CPU SGEMM, while also
//! paying shader-compilation and weight-upload startup latency on every worker launch.
//!
//! Rather than hardcoding vendor blocklists, `Auto` times the weight GEMMs of a
//! representative force evaluation (forward and input-gradient products of five
//! interaction layers on a 32-atom / 384-edge graph)
//! with the runner's own `wgpu` kernels against the CPU GEMMs, caches the verdict keyed
//! by adapter/driver/thread fingerprint, and skips `wgpu` initialization completely on
//! subsequent runs whenever CPU wins.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Bump whenever the WGSL SGEMM kernel or probe workload changes materially so
/// cached verdicts are automatically refreshed on upgrade.
pub const PROBE_VERSION: u32 = 2;

/// Minimum `cpu_ms / gpu_ms` GEMM ratio required for `Auto` to choose an integrated/other
/// GPU. The probe times only the weight GEMMs; the GPU also wins the remaining
/// (bandwidth-bound) work, so end-to-end speedups run well above this ratio (Radeon 780M:
/// probe ~1.35x, force evaluations ~1.7x, Hessians ~2.2x). The margin covers per-session
/// shader compilation and weight upload, and shared-memory contention with the CPU.
pub const INTEGRATED_REQUIRED_SPEEDUP: f64 = 1.10;

/// Minimum `cpu_ms / gpu_ms` GEMM ratio required for `Auto` to choose a discrete GPU
/// (rejects only adapters that lose to the CPU outright, e.g. throttled entry-level dGPUs).
pub const DISCRETE_REQUIRED_SPEEDUP: f64 = 1.0;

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
    /// `RESHIKI_MLIP_WGPU_BACKEND` when the verdict was made, so switching the
    /// override (e.g. Vulkan -> DX12) re-evaluates instead of reusing a CPU verdict.
    #[serde(default)]
    pub backend_override: Option<String>,
}

/// Normalized `RESHIKI_MLIP_WGPU_BACKEND` value, if set.
fn wgpu_backend_override() -> Option<String> {
    std::env::var("RESHIKI_MLIP_WGPU_BACKEND")
        .ok()
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty())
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

fn hint_is_fresh_cpu(
    hint: &AutoHint,
    cpu_threads: usize,
    backend_override: Option<&str>,
    now: u64,
) -> bool {
    hint.probe_version == PROBE_VERSION
        && hint.cpu_threads == cpu_threads.max(1)
        && hint.backend_override.as_deref() == backend_override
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
    let backend = wgpu_backend_override();
    auto_hint_path()
        .is_some_and(|path| cached_auto_prefers_cpu_at(&path, cpu_threads, backend.as_deref()))
}

fn cached_auto_prefers_cpu_at(
    path: &Path,
    cpu_threads: usize,
    backend_override: Option<&str>,
) -> bool {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<AutoHint>(&bytes).ok())
        .is_some_and(|hint| hint_is_fresh_cpu(&hint, cpu_threads, backend_override, unix_secs()))
}

/// Remember the `Auto` choice for `cpu_threads` (best effort, atomic replace).
pub fn store_auto_hint(cpu_threads: usize, prefer_gpu: bool, adapter: Option<&str>) {
    if let Some(path) = auto_hint_path() {
        let backend = wgpu_backend_override();
        store_auto_hint_at(&path, cpu_threads, prefer_gpu, adapter, backend.as_deref());
    }
}

fn store_auto_hint_at(
    path: &Path,
    cpu_threads: usize,
    prefer_gpu: bool,
    adapter: Option<&str>,
    backend_override: Option<&str>,
) {
    let hint = AutoHint {
        probe_version: PROBE_VERSION,
        cpu_threads: cpu_threads.max(1),
        prefer_gpu,
        written_unix_secs: unix_secs(),
        adapter: adapter.map(str::to_owned),
        backend_override: backend_override.map(str::to_owned),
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

    use crate::gemm::{linear_nn, linear_nt, mlip_pool};
    use crate::weights::WeightRef;

    /// The weight GEMMs of one OrbMol interaction layer (`D = 256`, `H = 1024`) on a
    /// typical drug-sized graph (32 atoms, 384 edges): `(rows, out, in)`.
    const PROBE_LAYER: [(usize, usize, usize); 6] = [
        (32, 2048, 256),   // sender/receiver projections
        (384, 1024, 256),  // first edge layer
        (384, 1024, 1024), // edge tail
        (384, 256, 1024),  // edge tail
        (32, 1024, 768),   // node MLP
        (32, 256, 1024),   // node MLP
    ];
    /// Five interaction layers per pass, recorded into one GPU submission.
    const PROBE_LAYERS: usize = 5;

    /// One layer's forward GEMMs followed by its input-gradient GEMMs, as the GPU runs
    /// them: every product is NT, the backward ones against the pre-transposed weight.
    fn gpu_shapes() -> Vec<(usize, usize, usize)> {
        let fwd = PROBE_LAYER.iter().copied();
        let bwd = PROBE_LAYER.iter().map(|&(m, n, k)| (m, k, n));
        fwd.chain(bwd).collect()
    }

    fn time_cpu_gemms(threads: usize) -> f64 {
        let cpu = crate::gemm::Backend::default_cpu();
        let operands: Vec<(Vec<f32>, Vec<f32>, Vec<u16>)> = PROBE_LAYER
            .iter()
            .map(|&(m, n, k)| {
                let a = (0..m * k.max(n))
                    .map(|j| (((j * 37 + 11) % 997) as f32) * 0.002 - 1.0)
                    .collect();
                let h: Vec<u16> = (0..n * k)
                    .map(|j| 0x3800 + ((j * 53 + 7) % 991) as u16)
                    .collect();
                let w = h.iter().map(|&b| crate::simd::f16_to_f32(b)).collect();
                (a, w, h)
            })
            .collect();
        let max_c = PROBE_LAYER
            .iter()
            .map(|&(m, n, k)| m * n.max(k))
            .max()
            .unwrap_or(0);
        let mut c = vec![0.0_f32; max_c];
        let pool = mlip_pool(threads);
        // Forward `y = x Wᵀ` and backward `dx = dy W`, as the CPU evaluator runs them.
        let pass = |c: &mut [f32]| {
            for _ in 0..PROBE_LAYERS {
                for (&(m, n, k), (a, w, h)) in PROBE_LAYER.iter().zip(&operands) {
                    let w = WeightRef::new(w, Some(h));
                    linear_nt(
                        cpu,
                        threads,
                        m,
                        n,
                        k,
                        &a[..m * k],
                        w,
                        &mut c[..m * n],
                        false,
                    );
                }
                for (&(m, n, k), (a, w, h)) in PROBE_LAYER.iter().zip(&operands) {
                    let w = WeightRef::new(w, Some(h));
                    linear_nn(
                        cpu,
                        threads,
                        m,
                        k,
                        n,
                        &a[..m * n],
                        w,
                        &mut c[..m * k],
                        false,
                    );
                }
            }
        };
        pool.install(|| pass(&mut c));
        let mut samples = [0.0; 3];
        for s in &mut samples {
            let t0 = Instant::now();
            pool.install(|| pass(&mut c));
            *s = t0.elapsed().as_secs_f64() * 1e3;
        }
        std::hint::black_box(c[0]);
        samples.sort_by(f64::total_cmp);
        samples[1]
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

        let cpu_ms = time_cpu_gemms(threads);
        let gpu_measured =
            crate::wgpu_backend::time_gemm_sequence(adapter, &gpu_shapes(), PROBE_LAYERS);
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
        assert!(!cached_auto_prefers_cpu_at(&path, 8, None));

        store_auto_hint_at(&path, 8, false, Some("iGPU"), None);
        assert!(cached_auto_prefers_cpu_at(&path, 8, None));
        // A different thread count was never measured.
        assert!(!cached_auto_prefers_cpu_at(&path, 4, None));

        store_auto_hint_at(&path, 8, true, Some("dGPU"), None);
        assert!(!cached_auto_prefers_cpu_at(&path, 8, None));

        let now = unix_secs();
        let mut hint = AutoHint {
            probe_version: PROBE_VERSION,
            cpu_threads: 8,
            prefer_gpu: false,
            written_unix_secs: now - AUTO_HINT_TTL_SECS - 1,
            adapter: None,
            backend_override: None,
        };
        assert!(
            !hint_is_fresh_cpu(&hint, 8, None, now),
            "expired hints re-check the GPU"
        );
        hint.written_unix_secs = now + 60;
        assert!(
            !hint_is_fresh_cpu(&hint, 8, None, now),
            "clock skew re-checks the GPU"
        );
        hint.written_unix_secs = now;
        hint.probe_version += 1;
        assert!(!hint_is_fresh_cpu(&hint, 8, None, now));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_hint_cpu_verdict_is_scoped_to_the_backend_override() {
        let dir = std::env::temp_dir().join(format!(
            "reshiki-mlip-hint-backend-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = dir.join("probe.auto.json");
        let _ = fs::remove_dir_all(&dir);

        // Auto rejected the GPU while the override pinned Vulkan.
        store_auto_hint_at(&path, 8, false, Some("iGPU"), Some("vulkan"));
        assert!(cached_auto_prefers_cpu_at(&path, 8, Some("vulkan")));
        // Switching to DX12, or dropping the override, must re-probe.
        assert!(!cached_auto_prefers_cpu_at(&path, 8, Some("dx12")));
        assert!(!cached_auto_prefers_cpu_at(&path, 8, None));

        // A verdict made without an override does not cover a pinned backend.
        store_auto_hint_at(&path, 8, false, Some("iGPU"), None);
        assert!(cached_auto_prefers_cpu_at(&path, 8, None));
        assert!(!cached_auto_prefers_cpu_at(&path, 8, Some("dx12")));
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
        // Integrated GPU barely faster (1.05x < 1.1x margin) -> reject
        assert!(!should_prefer_gpu("integrated", 10.0, 10.5));
        // Fast integrated APU (1.35x faster than CPU) -> accept
        assert!(should_prefer_gpu("integrated", 10.0, 13.5));

        // Discrete GPU at 1.05x -> accept (>= 1.0x margin)
        assert!(should_prefer_gpu("discrete", 10.0, 10.5));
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
