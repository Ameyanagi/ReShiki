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
    /// Route automatically: native GPU for medium/large graphs (>= 100 edges),
    /// fast CPU for tiny molecules or when no GPU adapter is present.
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

/// Probe the best available `wgpu` GPU adapter without allocating model weights.
#[cfg(feature = "wgpu")]
pub fn probe_wgpu_adapter() -> Option<WgpuAdapterSummary> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok()?;
    let info = adapter.get_info();
    let is_software = matches!(info.device_type, wgpu::DeviceType::Cpu);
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
    #[cfg(all(target_os = "macos", feature = "accelerate"))]
    let cpu_label = "Apple Accelerate AMX".to_owned();
    #[cfg(not(all(target_os = "macos", feature = "accelerate")))]
    let cpu_label = format!(
        "faer CPU ({} threads)",
        std::thread::available_parallelism().map_or(1, usize::from)
    );

    #[cfg(feature = "wgpu")]
    if let Some(adapter) = probe_wgpu_adapter() {
        #[cfg(all(target_os = "macos", feature = "metal"))]
        let api = "Metal (MPS)".to_owned();
        #[cfg(not(all(target_os = "macos", feature = "metal")))]
        let api = format!("{} (wgpu)", adapter.backend);

        let kind = if adapter.is_integrated {
            " · iGPU"
        } else {
            ""
        };
        let summary = format!("{} · {}{kind}", adapter.name, api);
        return HardwareInfo {
            summary,
            gpu_available: true,
            gpu_name: Some(adapter.name),
            gpu_api: Some(api),
            cpu_label,
        };
    }

    #[cfg(all(target_os = "macos", feature = "metal"))]
    {
        HardwareInfo {
            summary: format!("Apple GPU · Metal (MPS) · {cpu_label}"),
            gpu_available: true,
            gpu_name: Some("Apple GPU".into()),
            gpu_api: Some("Metal (MPS)".into()),
            cpu_label,
        }
    }

    #[cfg(not(all(target_os = "macos", feature = "metal")))]
    HardwareInfo {
        summary: format!("{cpu_label} (no GPU adapter detected)"),
        gpu_available: false,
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
                let par = if threads <= 1 {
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
                let par = if threads <= 1 {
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
