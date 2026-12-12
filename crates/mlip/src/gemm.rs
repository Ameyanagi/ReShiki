//! Dense SGEMM and compute-backend selection across macOS Metal/Accelerate,
//! cross-platform wgpu (DX12 / Vulkan / Metal) GPUs, and multi-threaded faer CPU.

#[cfg(feature = "engine")]
use faer::linalg::matmul::matmul;
#[cfg(feature = "engine")]
use faer::{Accum, MatMut, MatRef, Par};
use serde::{Deserialize, Serialize};

/// User-facing compute preference stored in ReShiki Settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputeDevice {
    /// Route automatically: native Metal for every graph on macOS; wgpu for graphs with
    /// >= 64 edges elsewhere; fast CPU for tiny molecules or when no GPU adapter is present.
    #[default]
    Auto,
    /// Always prefer GPU (Metal on macOS, wgpu DX12/Vulkan on Windows/Linux).
    Gpu,
    /// Always run on CPU (Accelerate AMX on macOS, multi-threaded faer elsewhere).
    Cpu,
}

impl ComputeDevice {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Gpu, Self::Cpu];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Gpu => "GPU",
            Self::Cpu => "CPU",
        }
    }
}

/// Concrete execution backend selected for an `OrbModel` instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    #[cfg(all(target_os = "macos", feature = "metal"))]
    MetalFp32,
    #[cfg(all(target_os = "macos", feature = "metal"))]
    MetalFp16,
    #[cfg(feature = "wgpu")]
    WgpuFp32,
    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    Accelerate,
    Faer,
}

impl Backend {
    pub fn default_cpu() -> Self {
        #[cfg(all(target_os = "macos", feature = "accelerate"))]
        {
            Self::Accelerate
        }
        #[cfg(not(all(target_os = "macos", feature = "accelerate")))]
        {
            Self::Faer
        }
    }

    pub fn default_fast() -> Self {
        Self::default_cpu()
    }

    pub fn is_metal(self) -> bool {
        #[cfg(all(target_os = "macos", feature = "metal"))]
        {
            matches!(self, Self::MetalFp32 | Self::MetalFp16)
        }
        #[cfg(not(all(target_os = "macos", feature = "metal")))]
        {
            false
        }
    }

    pub fn is_metal_fp16(self) -> bool {
        #[cfg(all(target_os = "macos", feature = "metal"))]
        {
            matches!(self, Self::MetalFp16)
        }
        #[cfg(not(all(target_os = "macos", feature = "metal")))]
        {
            false
        }
    }

    pub fn is_wgpu(self) -> bool {
        #[cfg(feature = "wgpu")]
        {
            matches!(self, Self::WgpuFp32)
        }
        #[cfg(not(feature = "wgpu"))]
        {
            false
        }
    }

    pub fn is_gpu(self) -> bool {
        self.is_metal() || self.is_wgpu()
    }

    /// CPU backend used for tiny head MLPs (or small-graph auto routing).
    pub fn cpu_fallback(self) -> Self {
        match self {
            #[cfg(all(target_os = "macos", feature = "metal"))]
            Self::MetalFp32 | Self::MetalFp16 => Self::default_cpu(),
            #[cfg(feature = "wgpu")]
            Self::WgpuFp32 => Self::default_cpu(),
            other => other,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            #[cfg(all(target_os = "macos", feature = "metal"))]
            Self::MetalFp32 => "metal-fp32",
            #[cfg(all(target_os = "macos", feature = "metal"))]
            Self::MetalFp16 => "metal-fp16",
            #[cfg(feature = "wgpu")]
            Self::WgpuFp32 => "wgpu-fp32",
            #[cfg(all(target_os = "macos", feature = "accelerate"))]
            Self::Accelerate => "accelerate",
            Self::Faer => "faer",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            #[cfg(all(target_os = "macos", feature = "metal"))]
            Self::MetalFp32 => "Metal FP32",
            #[cfg(all(target_os = "macos", feature = "metal"))]
            Self::MetalFp16 => "Metal FP16",
            #[cfg(feature = "wgpu")]
            Self::WgpuFp32 => "GPU (wgpu FP32)",
            #[cfg(all(target_os = "macos", feature = "accelerate"))]
            Self::Accelerate => "CPU (Accelerate AMX)",
            Self::Faer => "CPU (faer)",
        }
    }
}

/// Summary of the local machine's MLIP compute capabilities for Settings UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareInfo {
    pub summary: String,
    pub gpu_available: bool,
    pub auto_prefers_gpu: bool,
    pub gpu_name: Option<String>,
    pub gpu_api: Option<String>,
    pub cpu_label: String,
}

#[cfg(feature = "wgpu")]
pub struct WgpuAdapterSummary {
    pub name: String,
    pub backend: String,
    pub is_integrated: bool,
    pub is_software: bool,
}

/// `wgpu` graphics APIs to enumerate: every primary backend (Vulkan, DX12, Metal) by
/// default, or the one named by `RESHIKI_MLIP_WGPU_BACKEND` (`vulkan`, `dx12`, `metal`,
/// `gl`) so Windows Vulkan and DX12 can be compared on the same adapter.
#[cfg(feature = "wgpu")]
pub fn wgpu_backends() -> wgpu::Backends {
    match std::env::var("RESHIKI_MLIP_WGPU_BACKEND")
        .map(|v| v.trim().to_ascii_lowercase())
        .as_deref()
    {
        Ok("vulkan") => wgpu::Backends::VULKAN,
        Ok("dx12" | "d3d12") => wgpu::Backends::DX12,
        Ok("metal") => wgpu::Backends::METAL,
        Ok("gl" | "opengl") => wgpu::Backends::GL,
        _ => wgpu::Backends::PRIMARY,
    }
}

/// Probe the best available `wgpu` GPU adapter without allocating model weights.
#[cfg(feature = "wgpu")]
pub fn probe_wgpu_adapter() -> Option<WgpuAdapterSummary> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu_backends(),
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok()?;
    let info = adapter.get_info();
    let is_software = matches!(
        info.device_type,
        wgpu::DeviceType::Cpu | wgpu::DeviceType::VirtualGpu
    );
    if is_software {
        return None;
    }
    let backend = match info.backend {
        wgpu::Backend::Vulkan => "Vulkan",
        wgpu::Backend::Metal => "Metal",
        wgpu::Backend::Dx12 => "DX12",
        wgpu::Backend::Gl => "OpenGL",
        _ => "GPU",
    }
    .to_owned();
    Some(WgpuAdapterSummary {
        name: info.name,
        backend,
        is_integrated: matches!(info.device_type, wgpu::DeviceType::IntegratedGpu),
        is_software,
    })
}

pub fn detect_hardware() -> HardwareInfo {
    #[cfg(not(all(target_os = "macos", feature = "accelerate", feature = "metal")))]
    let auto_threads = crate::gpu_probe::default_auto_threads();
    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    let cpu_label = "Apple Accelerate AMX".to_owned();
    #[cfg(not(all(target_os = "macos", feature = "accelerate")))]
    let cpu_label = format!("faer CPU ({auto_threads} threads)");

    #[cfg(feature = "wgpu")]
    {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu_backends(),
            ..Default::default()
        });
        if let Ok(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            }))
        {
            let info = adapter.get_info();
            if !matches!(
                info.device_type,
                wgpu::DeviceType::Cpu | wgpu::DeviceType::VirtualGpu
            ) {
                let is_integrated = matches!(info.device_type, wgpu::DeviceType::IntegratedGpu);
                let kind = if is_integrated { " · iGPU" } else { "" };

                #[cfg(all(target_os = "macos", feature = "metal"))]
                {
                    let api = "Metal".to_owned();
                    let summary = format!("{} · {api}{kind}", info.name);
                    return HardwareInfo {
                        summary,
                        gpu_available: true,
                        auto_prefers_gpu: true,
                        gpu_name: Some(info.name),
                        gpu_api: Some(api),
                        cpu_label,
                    };
                }

                #[cfg(not(all(target_os = "macos", feature = "metal")))]
                {
                    let backend = match info.backend {
                        wgpu::Backend::Vulkan => "Vulkan",
                        wgpu::Backend::Metal => "Metal",
                        wgpu::Backend::Dx12 => "DX12",
                        wgpu::Backend::Gl => "OpenGL",
                        _ => "GPU",
                    };
                    let api = format!("{backend} (wgpu)");
                    #[cfg(feature = "engine")]
                    let verdict = Some(crate::gpu_probe::evaluate_wgpu_adapter(
                        &adapter,
                        auto_threads,
                    ));
                    #[cfg(not(feature = "engine"))]
                    let verdict = crate::gpu_probe::lookup_cached_verdict(
                        &crate::gpu_probe::probe_key_from_adapter(&info, auto_threads),
                    );

                    let (auto_prefers_gpu, summary) = match verdict {
                        Some(v) if !v.prefer_gpu => {
                            let ratio = v.cpu_speedup();
                            let s = if v.gpu_ms > 0.0 && ratio >= 1.1 {
                                format!(
                                    "{} ({backend}{kind}) · Auto uses CPU ({ratio:.1}x faster)",
                                    info.name
                                )
                            } else {
                                format!("{} ({backend}{kind}) · Auto uses CPU", info.name)
                            };
                            (false, s)
                        }
                        Some(v) => {
                            let ratio = v.gpu_speedup();
                            let s = if ratio >= 1.1 {
                                format!("{} · {api}{kind} · {ratio:.1}x faster than CPU", info.name)
                            } else {
                                format!("{} · {api}{kind}", info.name)
                            };
                            (true, s)
                        }
                        None => (true, format!("{} · {api}{kind}", info.name)),
                    };
                    return HardwareInfo {
                        summary,
                        gpu_available: true,
                        auto_prefers_gpu,
                        gpu_name: Some(info.name),
                        gpu_api: Some(api),
                        cpu_label,
                    };
                }
            }
        }
    }

    #[cfg(all(target_os = "macos", feature = "metal"))]
    {
        HardwareInfo {
            summary: format!("Apple GPU · Metal · {cpu_label}"),
            gpu_available: true,
            auto_prefers_gpu: true,
            gpu_name: Some("Apple GPU".into()),
            gpu_api: Some("Metal".into()),
            cpu_label,
        }
    }

    #[cfg(not(all(target_os = "macos", feature = "metal")))]
    HardwareInfo {
        summary: format!("{cpu_label} (no GPU adapter detected)"),
        gpu_available: false,
        auto_prefers_gpu: false,
        gpu_name: None,
        gpu_api: None,
        cpu_label,
    }
}

#[cfg(feature = "engine")]
mod engine_gemm {
    use super::*;

    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    const CBLAS_ROW_MAJOR: i32 = 101;
    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    const CBLAS_NO_TRANS: i32 = 111;
    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    const CBLAS_TRANS: i32 = 112;

    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    unsafe extern "C" {
        fn cblas_sgemm(
            order: i32,
            trans_a: i32,
            trans_b: i32,
            m: i32,
            n: i32,
            k: i32,
            alpha: f32,
            a: *const f32,
            lda: i32,
            b: *const f32,
            ldb: i32,
            beta: f32,
            c: *mut f32,
            ldc: i32,
        );
    }

    /// Compute `C (M x N) = A (M x K) @ B^T (K x N) + beta * C`, all row-major.
    #[allow(clippy::too_many_arguments)]
    pub fn sgemm_nt_beta(
        backend: Backend,
        threads: usize,
        m: usize,
        n: usize,
        k: usize,
        a: &[f32],
        b: &[f32],
        c: &mut [f32],
        beta: f32,
    ) {
        assert_eq!(a.len(), m.checked_mul(k).expect("sgemm_nt m*k overflow"));
        assert_eq!(b.len(), n.checked_mul(k).expect("sgemm_nt n*k overflow"));
        assert_eq!(c.len(), m.checked_mul(n).expect("sgemm_nt m*n overflow"));
        if m == 0 || n == 0 || k == 0 {
            if beta == 0.0 {
                c.fill(0.0);
            }
            return;
        }

        match backend.cpu_fallback() {
            #[cfg(all(target_os = "macos", feature = "accelerate"))]
            Backend::Accelerate => {
                let m_i = i32::try_from(m).expect("m exceeds i32");
                let n_i = i32::try_from(n).expect("n exceeds i32");
                let k_i = i32::try_from(k).expect("k exceeds i32");
                unsafe {
                    cblas_sgemm(
                        CBLAS_ROW_MAJOR,
                        CBLAS_NO_TRANS,
                        CBLAS_TRANS,
                        m_i,
                        n_i,
                        k_i,
                        1.0,
                        a.as_ptr(),
                        k_i,
                        b.as_ptr(),
                        k_i,
                        beta,
                        c.as_mut_ptr(),
                        n_i,
                    );
                }
            }
            _ => {
                let a_mat = MatRef::from_row_major_slice(a, m, k);
                let b_mat = MatRef::from_row_major_slice(b, n, k);
                let c_mat = MatMut::from_row_major_slice_mut(c, m, n);
                // Small matmuls (e.g. node_mlp / head layers) run faster on one thread
                // than waking a Rayon pool (especially on Windows).
                const FAER_PAR_MIN_OPS: usize = 1_000_000;
                let par =
                    if threads <= 1 || m.saturating_mul(n).saturating_mul(k) < FAER_PAR_MIN_OPS {
                        Par::Seq
                    } else {
                        Par::rayon(threads)
                    };
                let accum = if beta == 0.0 {
                    Accum::Replace
                } else {
                    assert_eq!(beta, 1.0, "faer backend only supports beta 0.0 or 1.0");
                    Accum::Add
                };
                matmul(c_mat, accum, a_mat, b_mat.transpose(), 1.0_f32, par);
            }
        }
    }

    /// Compute `C (M x N) = A (M x K) @ B (K x N) + beta * C`, all row-major.
    #[allow(clippy::too_many_arguments)]
    pub fn sgemm_nn_beta(
        backend: Backend,
        threads: usize,
        m: usize,
        n: usize,
        k: usize,
        a: &[f32],
        b: &[f32],
        c: &mut [f32],
        beta: f32,
    ) {
        assert_eq!(a.len(), m.checked_mul(k).expect("sgemm_nn m*k overflow"));
        assert_eq!(b.len(), k.checked_mul(n).expect("sgemm_nn k*n overflow"));
        assert_eq!(c.len(), m.checked_mul(n).expect("sgemm_nn m*n overflow"));
        if m == 0 || n == 0 || k == 0 {
            if beta == 0.0 {
                c.fill(0.0);
            }
            return;
        }

        match backend.cpu_fallback() {
            #[cfg(all(target_os = "macos", feature = "accelerate"))]
            Backend::Accelerate => {
                let m_i = i32::try_from(m).expect("m exceeds i32");
                let n_i = i32::try_from(n).expect("n exceeds i32");
                let k_i = i32::try_from(k).expect("k exceeds i32");
                unsafe {
                    cblas_sgemm(
                        CBLAS_ROW_MAJOR,
                        CBLAS_NO_TRANS,
                        CBLAS_NO_TRANS,
                        m_i,
                        n_i,
                        k_i,
                        1.0,
                        a.as_ptr(),
                        k_i,
                        b.as_ptr(),
                        n_i,
                        beta,
                        c.as_mut_ptr(),
                        n_i,
                    );
                }
            }
            _ => {
                let a_mat = MatRef::from_row_major_slice(a, m, k);
                let b_mat = MatRef::from_row_major_slice(b, k, n);
                let c_mat = MatMut::from_row_major_slice_mut(c, m, n);
                const FAER_PAR_MIN_OPS: usize = 1_000_000;
                let par =
                    if threads <= 1 || m.saturating_mul(n).saturating_mul(k) < FAER_PAR_MIN_OPS {
                        Par::Seq
                    } else {
                        Par::rayon(threads)
                    };
                let accum = if beta == 0.0 {
                    Accum::Replace
                } else {
                    assert_eq!(beta, 1.0, "faer backend only supports beta 0.0 or 1.0");
                    Accum::Add
                };
                matmul(c_mat, accum, a_mat, b_mat, 1.0_f32, par);
            }
        }
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn sgemm_nt(
        backend: Backend,
        threads: usize,
        m: usize,
        n: usize,
        k: usize,
        a: &[f32],
        b: &[f32],
        c: &mut [f32],
    ) {
        sgemm_nt_beta(backend, threads, m, n, k, a, b, c, 0.0);
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn sgemm_nn(
        backend: Backend,
        threads: usize,
        m: usize,
        n: usize,
        k: usize,
        a: &[f32],
        b: &[f32],
        c: &mut [f32],
    ) {
        sgemm_nn_beta(backend, threads, m, n, k, a, b, c, 0.0);
    }
}

#[cfg(feature = "engine")]
pub use engine_gemm::{sgemm_nn, sgemm_nn_beta, sgemm_nt, sgemm_nt_beta};

/// `C (m x n) = A (m x k) @ W^T (+ C when `accumulate`)` for a frozen row-major `(n, k)`
/// weight. Few-row products stream the weight (binary16 when exact) across the pool.
#[cfg(feature = "engine")]
#[allow(clippy::too_many_arguments)]
pub fn linear_nt(
    backend: Backend,
    threads: usize,
    m: usize,
    n: usize,
    k: usize,
    a: &[f32],
    w: crate::weights::WeightRef<'_>,
    c: &mut [f32],
    accumulate: bool,
) {
    if m > 0
        && n > 0
        && k > 0
        && matches!(backend.cpu_fallback(), Backend::Faer)
        && crate::small_gemm::supported(m)
    {
        crate::small_gemm::small_nt(threads, m, n, k, a, w, c, accumulate);
    } else {
        let beta = if accumulate { 1.0 } else { 0.0 };
        sgemm_nt_beta(backend, threads, m, n, k, a, w.f32, c, beta);
    }
}

/// `C (m x n) = A (m x k) @ W (+ C when `accumulate`)` for a frozen row-major `(k, n)`
/// weight (the input-gradient product of a linear layer).
#[cfg(feature = "engine")]
#[allow(clippy::too_many_arguments)]
pub fn linear_nn(
    backend: Backend,
    threads: usize,
    m: usize,
    n: usize,
    k: usize,
    a: &[f32],
    w: crate::weights::WeightRef<'_>,
    c: &mut [f32],
    accumulate: bool,
) {
    if m > 0
        && n > 0
        && k > 0
        && matches!(backend.cpu_fallback(), Backend::Faer)
        && crate::small_gemm::supported(m)
    {
        crate::small_gemm::small_nn(threads, m, n, k, a, w, c, accumulate);
    } else {
        let beta = if accumulate { 1.0 } else { 0.0 };
        sgemm_nn_beta(backend, threads, m, n, k, a, w.f32, c, beta);
    }
}

/// Dedicated Rayon pool for MLIP evaluations with `threads` workers (shared per size),
/// so faer and the elementwise kernels never oversubscribe the global pool.
#[cfg(feature = "engine")]
pub fn mlip_pool(threads: usize) -> std::sync::Arc<rayon::ThreadPool> {
    use std::sync::{Arc, Mutex};
    static POOLS: Mutex<Vec<(usize, Arc<rayon::ThreadPool>)>> = Mutex::new(Vec::new());
    let threads = threads.max(1);
    let mut pools = POOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, pool)) = pools.iter().find(|(n, _)| *n == threads) {
        return Arc::clone(pool);
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("mlip-{i}"))
        .build()
        .map(Arc::new)
        .unwrap_or_else(|_| {
            Arc::new(
                rayon::ThreadPoolBuilder::new()
                    .num_threads(1)
                    .build()
                    .expect("single-thread rayon pool"),
            )
        });
    pools.push((threads, Arc::clone(&pool)));
    pool
}
