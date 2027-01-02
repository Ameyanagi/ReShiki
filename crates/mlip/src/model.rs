//! High-speed, low-memory native Rust OrbMol GNS engine with:
//! - Apple Metal GPU acceleration (custom simdgroup-matrix GEMMs with fused epilogues, FP16 weight storage)
//! - Apple Accelerate (AMX) and pure-Rust `faer` CPU backends
//! - Exact algebraic split of `edge_mlp` first layer (25% fewer FLOPs, zero E x 3D concat)
//! - Disjoint-supergraph multi-geometry batching (`evaluate_batch`, `evaluate_energy_batch`, `hessian_batched`)
//! - Energy-only fast path (`evaluate_energy_only` skips backward & caches)
//! - Consolidated zero-allocation `OrbWorkspace` + optional `MemoryMode::Checkpoint`
//! - Fail-closed input validation & f64 geometry/energy accumulation.

mod radial;

use radial::RadialTable;
use std::f32::consts::TAU;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;
use thiserror::Error;

use crate::gemm::{Backend, ComputeDevice, linear_nn, linear_nt, sgemm_nn_beta, sgemm_nt};
use crate::graph_ops::{self, AttnBwd, Csr, Gates};
#[cfg(all(target_os = "macos", feature = "metal"))]
use crate::metal_backend::MetalRunner;
use crate::ops::{
    MlpCache, MlpNormCache, MlpScratch, add_assign_par, add_bias_inplace, bessel_with_deriv,
    bias_and_silu_inplace, mlp_bwd_into, mlp_fwd_into, mlp_norm_bwd_into, mlp_norm_fwd_into,
    poly_cutoff_with_deriv, resize_uninit_zero, rms_norm_bwd_into, rms_norm_fwd_into,
    silu_bwd_inplace, silu_inplace_with_save, spherical_harmonics_l3, spherical_harmonics_l3_bwd,
};
use crate::physics::{
    direct_coulomb_fwd_bwd, remove_net_force_and_torque, zbl_energy_and_forces_offset,
};
use crate::weights::{InteractionWeights, OrbWeights};
#[cfg(feature = "wgpu")]
use crate::wgpu_backend::WgpuRunner;

#[derive(Debug, Error)]
pub enum OrbError {
    #[error("system must contain at least one atom")]
    EmptySystem,
    #[error("atomic_numbers length ({0}) != positions length ({1})")]
    LengthMismatch(usize, usize),
    #[error("unsupported atomic number Z={0} (supported range: 1..=117)")]
    UnsupportedAtomicNumber(u8),
    #[error("non-finite input value in {0}")]
    NonFiniteInput(&'static str),
    #[error("atoms {0} and {1} are too close ({2:.2e} Å < 1e-4 Å)")]
    CoincidentAtoms(usize, usize, f64),
    #[error("Metal GPU error: {0}")]
    Metal(String),
    #[error("GPU compute error: {0}")]
    Gpu(String),
    #[error("unsupported electronic state for this model: {0}")]
    UnsupportedDomain(String),
    #[error(
        "finite-difference Hessians require FP32 compute precision (FP16 activation noise breaks second derivatives)"
    )]
    UnsupportedPrecisionForHessian,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemoryMode {
    /// Keep per-layer edge pre-activations in a reused workspace for maximum speed.
    #[default]
    Fast,
    /// Save layer inputs and replay edge MLPs during backward to reduce memory.
    /// Metal keeps the edge encoder and final layer in existing scratch buffers.
    Checkpoint,
}

#[derive(Debug, Clone, Copy)]
pub struct BatchItem<'a> {
    pub atomic_numbers: &'a [u8],
    pub positions_ang: &'a [[f64; 3]],
    pub total_charge: f32,
    pub spin_multiplicity: f32,
    /// Optional 3×3 periodic lattice matrix (row vectors `a`, `b`, `c` in Å).
    /// `None` evaluates an isolated non-periodic molecule.
    pub cell_ang: Option<[[f64; 3]; 3]>,
}

#[derive(Debug, Clone)]
pub struct EvalOutput {
    /// Total absolute energy in eV (computed in f64 for sub-meV precision).
    pub energy_ev: f64,
    /// Interaction energy (before reference atom energies) in eV.
    pub interaction_energy_ev: f64,
    /// Forces in eV/Å, shape `(n_atoms, 3)` (empty when `evaluate_energy_only` is called).
    pub forces_ev_per_ang: Vec<[f64; 3]>,
    /// Optional per-atom latent charges (for `orbmol-v2`).
    pub latent_charges: Option<Vec<f32>>,
    /// Number of directed graph edges built within cutoff.
    pub n_edges: usize,
    /// Backend that executed this graph batch, including Auto routing and fallback.
    pub backend: Backend,
    /// Symmetric Cauchy stress `σ_αβ = (1/V) dE/dε_αβ` in eV/Å³ (ASE sign convention:
    /// negative under compression). Present for periodic conservative evaluations with forces.
    pub stress_ev_per_ang3: Option<[[f64; 3]; 3]>,
}

/// eV/Å³ → GPa.
pub const EV_PER_ANG3_TO_GPA: f64 = 160.217_663_4;

impl EvalOutput {
    /// [`Self::stress_ev_per_ang3`] in GPa.
    pub fn stress_gpa(&self) -> Option<[[f64; 3]; 3]> {
        self.stress_ev_per_ang3
            .map(|s| s.map(|row| row.map(|v| v * EV_PER_ANG3_TO_GPA)))
    }

    /// Hydrostatic pressure `P = -tr(σ)/3` in GPa (positive under compression).
    pub fn pressure_gpa(&self) -> Option<f64> {
        self.stress_gpa()
            .map(|s| -(s[0][0] + s[1][1] + s[2][2]) / 3.0)
    }
}

/// `|det(cell)|`, the unit-cell volume in Å³ (rows are lattice vectors).
fn cell_volume(cell: [[f64; 3]; 3]) -> f64 {
    let [a, b, c] = cell;
    (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0]))
        .abs()
}

/// Result of a batched central-difference Hessian evaluation.
#[derive(Debug, Clone)]
pub struct HessianOutput {
    /// Distinct backends used by the displacement batches, in execution order.
    pub backends: Vec<Backend>,
    /// Symmetrized Cartesian Hessian (`3N x 3N` row-major, in `eV/Å²`).
    pub hessian_ev_per_ang2: Vec<f64>,
    /// Optional `3N x 3` Cartesian dipole derivative tensor (`∂μ/∂R` in `e = e·bohr/bohr`),
    /// computed from center-of-mass-referenced latent atomic charges at zero extra evaluations.
    pub dipole_derivatives_e: Option<Vec<[f64; 3]>>,
}

/// Center-of-mass-referenced molecular dipole moment in `e·Å` from latent atomic charges.
fn latent_dipole_e_ang(
    positions_ang: &[[f64; 3]],
    charges: &[f32],
    masses_amu: &[f64],
) -> [f64; 3] {
    let mut total_mass = 0.0_f64;
    let mut com = [0.0_f64; 3];
    for (p, &m) in positions_ang.iter().zip(masses_amu) {
        total_mass += m;
        com[0] += m * p[0];
        com[1] += m * p[1];
        com[2] += m * p[2];
    }
    if total_mass > 0.0 {
        com[0] /= total_mass;
        com[1] /= total_mass;
        com[2] /= total_mass;
    }
    let mut mu = [0.0_f64; 3];
    for (p, &q) in positions_ang.iter().zip(charges) {
        let q = f64::from(q);
        mu[0] += q * (p[0] - com[0]);
        mu[1] += q * (p[1] - com[1]);
        mu[2] += q * (p[2] - com[2]);
    }
    mu
}

/// Center-of-mass-referenced molecular dipole moment in `e·bohr` from latent atomic charges.
pub fn latent_dipole_e_bohr(
    positions_ang: &[[f64; 3]],
    charges: &[f32],
    masses_amu: &[f64],
) -> [f64; 3] {
    let mu_ang = latent_dipole_e_ang(positions_ang, charges, masses_amu);
    let inv_bohr = 1.0 / reshiki_qcdata::ANGSTROM_PER_BOHR;
    [
        mu_ang[0] * inv_bohr,
        mu_ang[1] * inv_bohr,
        mu_ang[2] * inv_bohr,
    ]
}

#[derive(Default)]
struct EdgeMlpCache {
    pre0: Vec<f32>,
    tail_pre: Vec<Vec<f32>>,
    norm_in: Vec<f32>,
    inv_rms: Vec<f32>,
}

#[derive(Default)]
struct LayerFastCache {
    node_mlp: MlpNormCache,
    edge_mlp: EdgeMlpCache,
    updated_edges: Vec<f32>,
    sig_recv: Vec<f32>,
    sig_send: Vec<f32>,
}

#[derive(Default)]
struct LayerCheckpoint {
    /// Conditioned `nodes` entering this layer (N * D)
    nodes_c: Vec<f32>,
    /// `edges` entering this layer (E * D)
    edges_in: Vec<f32>,
    /// Node MLP is tiny (N rows), so keep its cache directly
    node_mlp: MlpNormCache,
    sig_recv: Vec<f32>,
    sig_send: Vec<f32>,
}

type Neighbor = (f64, usize, [f32; 3]);

/// Consolidated reusable scratch arena eliminating per-evaluation heap allocations
/// and duplicate edge/node scratch buffers.
#[derive(Default)]
pub struct OrbWorkspace {
    // Batched disjoint supergraph
    senders: Vec<usize>,
    receivers: Vec<usize>,
    vectors: Vec<[f32; 3]>,
    lengths: Vec<f32>,
    nbrs: Vec<Neighbor>,
    periodic_rows: Vec<PeriodicRow>,
    shell: Option<PeriodicShell>,
    node_offsets: Vec<usize>,
    edge_offsets: Vec<usize>,
    /// Edges grouped by sender / receiver for deterministic parallel scatter-adds.
    send_csr: Csr,
    recv_csr: Csr,
    /// Per-edge cutoff-weighted attention factors for the current layer.
    gate_ra: Vec<f32>,
    gate_sa: Vec<f32>,
    gate_sig_recv: Vec<f32>,
    gate_sig_send: Vec<f32>,

    // Edge featurization
    edge_in: Vec<f32>,
    cutoffs: Vec<f32>,
    d_cutoffs_dr: Vec<f32>,
    saved_bessel: Vec<[f32; 8]>,
    saved_dbessel: Vec<[f32; 8]>,
    saved_sh: Vec<[f32; 16]>,
    unit_vecs: Vec<[f32; 3]>,

    // Node & edge latents
    node_in: Vec<f32>,
    nodes: Vec<f32>,
    edges: Vec<f32>,
    enc_node_cache: MlpNormCache,
    enc_edge_cache: MlpNormCache,

    // Layer temporaries (consolidated: single `mlp_scratch` shared by node & edge MLPs!)
    attn_logits: Vec<f32>,
    p_send: Vec<f32>,
    p_recv: Vec<f32>,
    updated_edges: Vec<f32>,
    updated_nodes: Vec<f32>,
    sent_agg: Vec<f32>,
    recv_agg: Vec<f32>,
    node_mlp_in: Vec<f32>,
    mlp_scratch: MlpScratch,
    recompute_edge_cache: EdgeMlpCache,

    // Backward temporaries (d_h0 eliminated by reusing mlp_scratch.a/b!)
    d_nodes: Vec<f32>,
    d_edges: Vec<f32>,
    d_cutoffs: Vec<f32>,
    d_node_mlp_in: Vec<f32>,
    d_norm_tmp: Vec<f32>,
    d_recv_agg: Vec<f32>,
    d_sent_agg: Vec<f32>,
    d_updated_edges: Vec<f32>,
    d_attn_logits: Vec<f32>,
    d_hs: Vec<f32>,
    d_hr: Vec<f32>,
    d_edge_in: Vec<f32>,

    // Head caches & scratch
    q_raw: Vec<f32>,
    q_cache: MlpCache,
    e_in: Vec<f32>,
    e_raw: Vec<f32>,
    e_cache: MlpCache,
    d_e_in: Vec<f32>,
    d_nodes_from_q: Vec<f32>,
    f_raw: Vec<f32>,

    // Per-layer caches (CPU path)
    fast_caches: Vec<LayerFastCache>,
    checkpoints: Vec<LayerCheckpoint>,
}

/// Small cells can contain multiple images of the same atom within the cutoff.
fn periodic_images(
    frac: &[[f64; 3]],
    cell: [[f64; 3]; 3],
    reach: [f64; 3],
    s: usize,
    r_max2: f64,
    min_d2: f64,
    out: &mut Vec<Neighbor>,
) -> Result<(), OrbError> {
    let [a, b, c] = cell;
    let fs = frac[s];
    // Project onto each face normal before forming Cartesian displacements.
    // A shift k can only contribute if |df + k| * face_height <= cutoff.
    // Keep the existing image cap and lexicographic order for tied shells.
    let shifts = |df: f64, limit: f64| {
        let lo = (-limit - df).ceil() as i32;
        let hi = (limit - df).floor() as i32;
        lo.max(-24)..=hi.min(24)
    };
    for (r, fr) in frac.iter().enumerate() {
        let df0 = fr[0] - fs[0];
        let df1 = fr[1] - fs[1];
        let df2 = fr[2] - fs[2];
        let ys = shifts(df1, reach[1]);
        let zs = shifts(df2, reach[2]);
        for ia in shifts(df0, reach[0]) {
            let sa = df0 + (ia as f64);
            let bx0 = sa * a[0];
            let by0 = sa * a[1];
            let bz0 = sa * a[2];
            for ib in ys.clone() {
                let sb = df1 + (ib as f64);
                let bx1 = bx0 + sb * b[0];
                let by1 = by0 + sb * b[1];
                let bz1 = bz0 + sb * b[2];
                for ic in zs.clone() {
                    if s == r && ia == 0 && ib == 0 && ic == 0 {
                        continue;
                    }
                    let sc = df2 + (ic as f64);
                    let vx = bx1 + sc * c[0];
                    let vy = by1 + sc * c[1];
                    let vz = bz1 + sc * c[2];
                    let d2 = vx * vx + vy * vy + vz * vz;
                    if d2 < min_d2 {
                        return Err(OrbError::CoincidentAtoms(s, r, d2.sqrt()));
                    }
                    if d2 < r_max2 {
                        out.push((d2, r, [vx as f32, vy as f32, vz as f32]));
                    }
                }
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct PeriodicRow {
    selected: Vec<Neighbor>,
    candidates: Vec<usize>,
}

// Verlet shell for cells where each pair has at most one image inside
// cutoff + skin. Never cache the truncated top-k graph: ranks can change
// even for arbitrarily small displacements.
struct PeriodicShell {
    cell: [[f64; 3]; 3],
    reference: Vec<[f64; 3]>,
    radius: f64,
}

impl PeriodicShell {
    const SKIN: f64 = 0.8;
    const MAX_ROW: usize = 256;

    fn valid(&self, frac: &[[f64; 3]], cell: [[f64; 3]; 3], radius: f64) -> bool {
        self.cell == cell
            && self.radius == radius
            && self.reference.len() == frac.len()
            && self.reference.iter().zip(frac).all(|(&old, &new)| {
                let v = wrapped_vector(old, new, cell);
                v[0] * v[0] + v[1] * v[1] + v[2] * v[2] < (Self::SKIN * 0.5).powi(2)
            })
    }
}

// Component-wise wrapping is sufficient here because the shell is narrower
// than half every face spacing. Recompute the shift when an atom crosses a face.
fn wrapped_vector(s: [f64; 3], r: [f64; 3], cell: [[f64; 3]; 3]) -> [f64; 3] {
    let [x, y, z] = std::array::from_fn(|k| {
        let df = r[k] - s[k];
        df - df.round()
    });
    std::array::from_fn(|k| x * cell[0][k] + y * cell[1][k] + z * cell[2][k])
}

struct PeriodicBins {
    dims: [usize; 3],
    atoms: Vec<Vec<usize>>,
}

impl PeriodicBins {
    /// A fractional bin spans at least the cutoff along its face normal. Even for
    /// triclinic cells, a neighbor can therefore only lie in the same or an adjacent
    /// bin along each axis. Two bins suffice: both adjacent bins then have the
    /// same index but different image shifts. Only one image can be within the
    /// cutoff because each face spacing exceeds twice the cutoff.
    fn new(frac: &[[f64; 3]], heights: [f64; 3], radius: f64) -> Option<Self> {
        // Bound storage for sparse cells and leave room for rounding at bin faces.
        let limit = (frac.len() as f64).cbrt().ceil() as usize;
        let width = radius.max(1e-4) * (1.0 + 1e-10);
        let dims = heights.map(|h| ((h / width) as usize).min(limit));
        if dims.iter().any(|&n| n < 2) {
            return None;
        }

        let mut bins = Self {
            dims,
            atoms: vec![Vec::new(); dims.iter().product()],
        };
        for (i, &f) in frac.iter().enumerate() {
            let [x, y, z] = bins.locate(f);
            bins.atoms[(x * dims[1] + y) * dims[2] + z].push(i);
        }
        Some(bins)
    }

    fn locate(&self, f: [f64; 3]) -> [usize; 3] {
        // rem_euclid(1.0) can round to 1.0 for a tiny negative coordinate.
        std::array::from_fn(|k| ((f[k] * self.dims[k] as f64) as usize).min(self.dims[k] - 1))
    }

    fn neighbors(
        &self,
        frac: &[[f64; 3]],
        cell: [[f64; 3]; 3],
        s: usize,
        radius2: f64,
        min_d2: f64,
        out: &mut Vec<Neighbor>,
    ) -> Result<(), OrbError> {
        let fs = frac[s];
        let [a, b, c] = cell;
        let center = self.locate(fs);
        let [xs, ys, zs] = std::array::from_fn(|k| {
            let i = center[k];
            let n = self.dims[k];
            [
                if i == 0 { (n - 1, -1.0) } else { (i - 1, 0.0) },
                (i, 0.0),
                if i + 1 == n { (0, 1.0) } else { (i + 1, 0.0) },
            ]
        });

        for (x, ia) in xs {
            for (y, ib) in ys {
                for (z, ic) in zs {
                    let bin = (x * self.dims[1] + y) * self.dims[2] + z;
                    for &r in &self.atoms[bin] {
                        if s == r {
                            continue;
                        }
                        // Match the subtraction, image shift and summation order of the full scan.
                        let sa = frac[r][0] - fs[0] + ia;
                        let sb = frac[r][1] - fs[1] + ib;
                        let sc = frac[r][2] - fs[2] + ic;
                        let vx = sa * a[0] + sb * b[0] + sc * c[0];
                        let vy = sa * a[1] + sb * b[1] + sc * c[1];
                        let vz = sa * a[2] + sb * b[2] + sc * c[2];
                        let d2 = vx * vx + vy * vy + vz * vz;
                        if d2 < radius2.max(min_d2) {
                            out.push((d2, r, [vx as f32, vy as f32, vz as f32]));
                        }
                    }
                }
            }
        }

        // Restore receiver order before the unstable nearest-neighbor selection,
        // including the first reported pair when several atoms coincide.
        out.sort_unstable_by_key(|&(_, r, _)| r);
        if let Some(&(d2, r, _)) = out.iter().find(|&&(d2, _, _)| d2 < min_d2) {
            return Err(OrbError::CoincidentAtoms(s, r, d2.sqrt()));
        }
        Ok(())
    }
}

pub struct OrbModel {
    radial: Option<RadialTable>,
    pub weights: OrbWeights,
    pub backend: Backend,
    pub threads: usize,
    pub memory_mode: MemoryMode,
    /// When true (default in `ComputeDevice::Auto`), small wgpu graphs run on CPU to
    /// avoid dispatch overhead and runtime GPU failures fall back to CPU.
    pub auto_route_small_cpu: bool,
    /// Sticky runtime fallback set if an `Auto` GPU dispatch fails once, preventing
    /// repeated GPU failures on subsequent optimization steps.
    runtime_force_cpu: AtomicBool,
    workspace: Mutex<OrbWorkspace>,
    /// Dedicated pool (one worker per requested thread, capped at physical cores).
    pool: std::sync::Arc<rayon::ThreadPool>,
    #[cfg(all(target_os = "macos", feature = "metal"))]
    metal: Mutex<Option<MetalRunner>>,
    #[cfg(feature = "wgpu")]
    wgpu: Mutex<Option<WgpuRunner>>,
}

/// Threads an evaluation actually uses: SMT siblings share the FMA units and memory
/// bandwidth that bound the GNN, so requests beyond the physical core count only contend.
fn effective_threads(threads: usize) -> usize {
    threads.clamp(1, crate::gpu_probe::physical_cores())
}

impl OrbModel {
    pub fn new(weights: OrbWeights, backend: Backend, threads: usize) -> Self {
        Self::with_memory_mode(weights, backend, threads, MemoryMode::Fast)
    }

    pub fn with_memory_mode(
        weights: OrbWeights,
        backend: Backend,
        threads: usize,
        memory_mode: MemoryMode,
    ) -> Self {
        let threads = effective_threads(threads);
        Self {
            radial: RadialTable::configured(&weights),
            weights,
            backend,
            threads,
            memory_mode,
            auto_route_small_cpu: false,
            runtime_force_cpu: AtomicBool::new(false),
            workspace: Mutex::new(OrbWorkspace::default()),
            pool: crate::gemm::mlip_pool(threads),
            #[cfg(all(target_os = "macos", feature = "metal"))]
            metal: Mutex::new(None),
            #[cfg(feature = "wgpu")]
            wgpu: Mutex::new(None),
        }
    }

    /// Construct an `OrbModel` from a user-facing `ComputeDevice` preference,
    /// automatically probing GPU backends and falling back cleanly to CPU.
    pub fn from_device(
        weights: OrbWeights,
        device: ComputeDevice,
        threads: usize,
        memory_mode: MemoryMode,
    ) -> Self {
        #[cfg_attr(
            not(any(all(target_os = "macos", feature = "metal"), feature = "wgpu")),
            allow(unused_variables)
        )]
        let auto_route = device == ComputeDevice::Auto;
        let threads = effective_threads(threads);
        if device == ComputeDevice::Cpu {
            return Self::with_memory_mode(weights, Backend::default_cpu(), threads, memory_mode);
        }

        // Prefer native Metal on macOS.
        #[cfg(all(target_os = "macos", feature = "metal"))]
        {
            if let Ok(runner) = MetalRunner::new(&weights, false) {
                return Self {
                    radial: RadialTable::configured(&weights),
                    weights,
                    backend: Backend::MetalFp32,
                    threads,
                    memory_mode,
                    auto_route_small_cpu: auto_route,
                    runtime_force_cpu: AtomicBool::new(false),
                    workspace: Mutex::new(OrbWorkspace::default()),
                    pool: crate::gemm::mlip_pool(threads),
                    metal: Mutex::new(Some(runner)),
                    #[cfg(feature = "wgpu")]
                    wgpu: Mutex::new(None),
                };
            }
        }

        // Cross-platform wgpu (DX12 / Vulkan / Metal) for Windows, Linux, and fallback.
        // In `Auto`, `new_for_device` runs a cached SGEMM micro-probe first and skips
        // onboard/slow GPUs before compiling full GNN shaders or uploading weights.
        // A fresh remembered CPU verdict skips creating a `wgpu` instance at all.
        #[cfg(feature = "wgpu")]
        if !(auto_route && crate::gpu_probe::cached_auto_prefers_cpu(threads))
            && let Ok(runner) = WgpuRunner::new_for_device(&weights, device, threads)
        {
            return Self {
                radial: RadialTable::configured(&weights),
                weights,
                backend: Backend::WgpuFp32,
                threads,
                memory_mode,
                auto_route_small_cpu: auto_route,
                runtime_force_cpu: AtomicBool::new(false),
                workspace: Mutex::new(OrbWorkspace::default()),
                pool: crate::gemm::mlip_pool(threads),
                #[cfg(all(target_os = "macos", feature = "metal"))]
                metal: Mutex::new(None),
                wgpu: Mutex::new(Some(runner)),
            };
        }

        Self::with_memory_mode(weights, Backend::default_cpu(), threads, memory_mode)
    }

    /// Radial evaluation mode selected when the model was loaded.
    pub fn radial_mode(&self) -> &'static str {
        if self.radial.is_some() {
            "hermite"
        } else {
            "direct"
        }
    }

    /// Eagerly initialize backend resources (e.g. GPU shader compilation & weight upload)
    /// so load/setup timing can be measured independently from inference timing.
    pub fn init_backend(&self) -> Result<(), OrbError> {
        #[cfg(all(target_os = "macos", feature = "metal"))]
        if self.backend.is_metal() {
            let mut slot = self.metal.lock().unwrap();
            if slot.is_none() {
                let runner = MetalRunner::new(&self.weights, self.backend.is_metal_fp16())?;
                *slot = Some(runner);
            }
        }
        #[cfg(feature = "wgpu")]
        if self.backend.is_wgpu() {
            let mut slot = self.wgpu.lock().unwrap();
            if slot.is_none() {
                let runner = WgpuRunner::new(&self.weights)?;
                *slot = Some(runner);
            }
        }
        Ok(())
    }

    /// Backend currently used for evaluations, accounting for sticky runtime CPU fallback.
    pub fn active_backend(&self) -> Backend {
        if self.runtime_force_cpu.load(Ordering::Relaxed) {
            self.backend.cpu_fallback()
        } else {
            self.backend
        }
    }

    pub fn device_description(&self) -> String {
        if self.runtime_force_cpu.load(Ordering::Relaxed) {
            return self.backend.cpu_fallback().display_label().to_owned();
        }
        #[cfg(all(target_os = "macos", feature = "metal"))]
        if self.backend.is_metal()
            && let Some(ref runner) = *self.metal.lock().unwrap()
        {
            return format!("{} ({})", runner.device_name, self.backend.display_label());
        }
        #[cfg(feature = "wgpu")]
        if self.backend.is_wgpu()
            && let Some(ref runner) = *self.wgpu.lock().unwrap()
        {
            return format!("{} ({} FP32)", runner.device_name(), runner.backend_name());
        }
        self.backend.display_label().to_owned()
    }

    /// Bind groups the `wgpu` runner has created so far (`None` before it exists).
    /// Repeated evaluations of the same graph size reuse cached bind groups.
    #[doc(hidden)]
    pub fn wgpu_bind_groups_created(&self) -> Option<u64> {
        #[cfg(feature = "wgpu")]
        if let Some(ref runner) = *self.wgpu.lock().unwrap() {
            return Some(runner.bind_groups_created());
        }
        None
    }

    pub fn metal_device_name(&self) -> Option<String> {
        #[cfg(all(target_os = "macos", feature = "metal"))]
        {
            if let Some(ref runner) = *self.metal.lock().unwrap() {
                return Some(runner.device_name.clone());
            }
        }
        None
    }

    /// Release cached CPU and GPU activation workspaces (reclaims memory on worker idle).
    pub fn trim_workspace(&self) {
        *self.workspace.lock().unwrap() = OrbWorkspace::default();
        #[cfg(all(target_os = "macos", feature = "metal"))]
        if let Some(ref mut runner) = *self.metal.lock().unwrap() {
            runner.trim_workspace();
        }
        #[cfg(feature = "wgpu")]
        if let Some(ref mut runner) = *self.wgpu.lock().unwrap() {
            runner.trim_workspace();
        }
    }

    fn validate_inputs(
        atomic_numbers: &[u8],
        positions_ang: &[[f64; 3]],
        total_charge: f32,
        spin_multiplicity: f32,
    ) -> Result<(), OrbError> {
        if atomic_numbers.is_empty() {
            return Err(OrbError::EmptySystem);
        }
        if atomic_numbers.len() != positions_ang.len() {
            return Err(OrbError::LengthMismatch(
                atomic_numbers.len(),
                positions_ang.len(),
            ));
        }
        for &z in atomic_numbers {
            if z == 0 || z > 117 {
                return Err(OrbError::UnsupportedAtomicNumber(z));
            }
        }
        for p in positions_ang {
            if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
                return Err(OrbError::NonFiniteInput("positions"));
            }
        }
        if !total_charge.is_finite() {
            return Err(OrbError::NonFiniteInput("total_charge"));
        }
        if !spin_multiplicity.is_finite() {
            return Err(OrbError::NonFiniteInput("spin_multiplicity"));
        }
        Ok(())
    }

    /// Validate and invert a 3×3 periodic lattice matrix (rows `a`, `b`, `c` in Å).
    /// Returns `(inv_cell, [h_a, h_b, h_c])` where `frac = pos * inv_cell` and `h_k` are
    /// the perpendicular distances between opposite faces of the unit cell.
    fn validate_and_invert_cell(
        cell: [[f64; 3]; 3],
    ) -> Result<([[f64; 3]; 3], [f64; 3]), OrbError> {
        for row in &cell {
            if !row[0].is_finite() || !row[1].is_finite() || !row[2].is_finite() {
                return Err(OrbError::NonFiniteInput("cell"));
            }
        }
        let a = cell[0];
        let b = cell[1];
        let c = cell[2];
        let cross = |u: [f64; 3], v: [f64; 3]| -> [f64; 3] {
            [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ]
        };
        let dot = |u: [f64; 3], v: [f64; 3]| -> f64 { u[0] * v[0] + u[1] * v[1] + u[2] * v[2] };
        let norm = |u: [f64; 3]| -> f64 { dot(u, u).sqrt() };

        let bc = cross(b, c);
        let ca = cross(c, a);
        let ab = cross(a, b);
        let det = dot(a, bc);
        let vol = det.abs();
        if !vol.is_finite() || vol < 1e-6 {
            return Err(OrbError::UnsupportedDomain(
                "periodic unit cell is degenerate (volume < 1e-6 Å³)".into(),
            ));
        }
        let inv_det = 1.0 / det;
        // Row-vector convention: cart = frac * cell, so frac = cart * inv_cell.
        // Columns of inv_cell are (b×c)/det, (c×a)/det, (a×b)/det.
        let inv_cell = [
            [bc[0] * inv_det, ca[0] * inv_det, ab[0] * inv_det],
            [bc[1] * inv_det, ca[1] * inv_det, ab[1] * inv_det],
            [bc[2] * inv_det, ca[2] * inv_det, ab[2] * inv_det],
        ];
        let h_a = vol / norm(bc).max(1e-12);
        let h_b = vol / norm(ca).max(1e-12);
        let h_c = vol / norm(ab).max(1e-12);
        if h_a < 0.25 || h_b < 0.25 || h_c < 0.25 {
            return Err(OrbError::UnsupportedDomain(
                "periodic unit cell is too thin or severely skewed (face spacing < 0.25 Å)".into(),
            ));
        }
        Ok((inv_cell, [h_a, h_b, h_c]))
    }

    /// Build disjoint supergraph across `items` (non-periodic or full 3D PBC) with f64
    /// geometry differences before f32 cast.
    fn build_graph_batch(
        &self,
        items: &[BatchItem<'_>],
        ws: &mut OrbWorkspace,
    ) -> Result<(), OrbError> {
        let r_max = self.weights.config.radius as f64;
        let r_max2 = r_max * r_max;
        let min_d2 = 1e-8_f64; // (1e-4 Å)^2 guard against coincident atoms
        let max_nn = self.weights.config.max_num_neighbors;

        ws.senders.clear();
        ws.receivers.clear();
        ws.vectors.clear();
        ws.lengths.clear();
        ws.node_offsets.clear();
        ws.edge_offsets.clear();
        ws.node_offsets.push(0);
        ws.edge_offsets.push(0);

        let mut node_base = 0usize;
        for item in items {
            let pos = item.positions_ang;
            let n = pos.len();
            if let Some(cell) = item.cell_ang {
                let (inv_cell, heights) = Self::validate_and_invert_cell(cell)?;
                // Allow for rounding at a face. The Cartesian test decides membership.
                let reach = heights.map(|h| r_max.max(1e-4) / h + 1e-10);
                let mut frac = Vec::with_capacity(n);
                for p in pos {
                    let fa =
                        (p[0] * inv_cell[0][0] + p[1] * inv_cell[1][0] + p[2] * inv_cell[2][0])
                            .rem_euclid(1.0);
                    let fb =
                        (p[0] * inv_cell[0][1] + p[1] * inv_cell[1][1] + p[2] * inv_cell[2][1])
                            .rem_euclid(1.0);
                    let fc =
                        (p[0] * inv_cell[0][2] + p[1] * inv_cell[1][2] + p[2] * inv_cell[2][2])
                            .rem_euclid(1.0);
                    frac.push([fa, fb, fc]);
                }

                let parallel = n >= 64 && self.threads > 1;
                let shell_radius = r_max + PeriodicShell::SKIN;
                let cacheable = parallel
                    && items.len() == 1
                    && n >= 128
                    && heights
                        .iter()
                        .all(|&h| h > 2.0 * shell_radius * (1.0 + 1e-10));
                // Invalidate before changing any rows in case the scan fails.
                let previous = ws
                    .shell
                    .take()
                    .filter(|old| cacheable && old.valid(&frac, cell, r_max));
                let search = if cacheable { shell_radius } else { r_max };
                let bins = if previous.is_none() {
                    PeriodicBins::new(&frac, heights, search)
                } else {
                    None
                };
                let neighbors = |s: usize,
                                 row: &mut Vec<Neighbor>,
                                 candidates: &mut Vec<usize>|
                 -> Result<(), OrbError> {
                    row.clear();
                    if previous.is_some() {
                        for &r in candidates.iter() {
                            let [x, y, z] = wrapped_vector(frac[s], frac[r], cell);
                            let d2 = x * x + y * y + z * z;
                            if d2 < min_d2 {
                                return Err(OrbError::CoincidentAtoms(s, r, d2.sqrt()));
                            }
                            if d2 < r_max2 {
                                row.push((d2, r, [x as f32, y as f32, z as f32]));
                            }
                        }
                    } else if let Some(bins) = &bins {
                        bins.neighbors(&frac, cell, s, search * search, min_d2, row)?;
                        if cacheable {
                            candidates.clear();
                            candidates
                                .extend(row.iter().take(PeriodicShell::MAX_ROW + 1).map(|v| v.1));
                            row.retain(|v| v.0 < r_max2);
                        }
                    } else {
                        periodic_images(&frac, cell, reach, s, r_max2, min_d2, row)?;
                    }
                    if row.len() > max_nn {
                        row.select_nth_unstable_by(max_nn, |x, y| x.0.total_cmp(&y.0));
                        row.truncate(max_nn);
                    }
                    Ok(())
                };
                // Keep only selected vectors and a bounded list of candidate IDs.
                // Large temporary vectors stay in per-worker scratch.
                if parallel {
                    ws.periodic_rows.resize_with(n, PeriodicRow::default);
                    if let Some(Err(err)) = ws
                        .periodic_rows
                        .par_iter_mut()
                        .enumerate()
                        .with_min_len(16)
                        .map_init(Vec::new, |scratch, (s, row)| {
                            neighbors(s, scratch, &mut row.candidates)?;
                            row.selected.clone_from(scratch);
                            Ok::<_, OrbError>(())
                        })
                        .find_first(Result::is_err)
                    {
                        return Err(err);
                    }
                }
                // Preserve sender order and tie-breaking in the final graph.
                for s in 0..n {
                    let row = if parallel {
                        &ws.periodic_rows[s].selected
                    } else {
                        neighbors(s, &mut ws.nbrs, &mut Vec::new())?;
                        &ws.nbrs
                    };
                    for &(d2, r, v) in row {
                        ws.senders.push(node_base + s);
                        ws.receivers.push(node_base + r);
                        ws.vectors.push(v);
                        ws.lengths.push(d2.sqrt() as f32);
                    }
                }
                ws.shell = previous.or_else(|| {
                    (cacheable
                        && bins.is_some()
                        && ws
                            .periodic_rows
                            .iter()
                            .all(|row| row.candidates.len() <= PeriodicShell::MAX_ROW))
                    .then_some(PeriodicShell {
                        cell,
                        reference: frac,
                        radius: r_max,
                    })
                });
            } else {
                for s in 0..n {
                    ws.nbrs.clear();
                    let ps = pos[s];
                    for (r, pr) in pos.iter().enumerate() {
                        if s == r {
                            continue;
                        }
                        let vx = pr[0] - ps[0];
                        let vy = pr[1] - ps[1];
                        let vz = pr[2] - ps[2];
                        let d2 = vx * vx + vy * vy + vz * vz;
                        if d2 < min_d2 {
                            return Err(OrbError::CoincidentAtoms(s, r, d2.sqrt()));
                        }
                        if d2 < r_max2 {
                            ws.nbrs.push((d2, r, [vx as f32, vy as f32, vz as f32]));
                        }
                    }
                    if ws.nbrs.len() > max_nn {
                        ws.nbrs
                            .select_nth_unstable_by(max_nn, |a, b| a.0.total_cmp(&b.0));
                        ws.nbrs.truncate(max_nn);
                    }
                    for &(d2, r, v) in &ws.nbrs {
                        ws.senders.push(node_base + s);
                        ws.receivers.push(node_base + r);
                        ws.vectors.push(v);
                        ws.lengths.push(d2.sqrt() as f32);
                    }
                }
            }
            node_base += n;
            ws.node_offsets.push(node_base);
            ws.edge_offsets.push(ws.senders.len());
        }
        Ok(())
    }

    fn charge_spin_cond(&self, total_charge: f32, spin_multiplicity: f32) -> Option<Vec<f32>> {
        let cw = self.weights.charge_w.as_ref()?.as_slice();
        let sw = self.weights.spin_w.as_ref()?.as_slice();
        let quarter = cw.len();
        let mut out = vec![0.0_f32; quarter * 4];

        for i in 0..quarter {
            let p = total_charge * cw[i] * TAU;
            let (s, c) = p.sin_cos();
            out[i] = s;
            out[quarter + i] = c;
        }
        if spin_multiplicity != 0.0 {
            for i in 0..quarter {
                let p = spin_multiplicity * sw[i] * TAU;
                let (s, c) = p.sin_cos();
                out[2 * quarter + i] = s;
                out[3 * quarter + i] = c;
            }
        }
        Some(out)
    }

    fn layer_cond_bias(layer: &InteractionWeights, cond: Option<&[f32]>) -> Option<Vec<f32>> {
        let proj = layer.cond_node_proj.as_ref()?;
        let c = cond?;
        let w = proj.weight.as_slice();
        let mut bias = proj.bias.as_slice().to_vec();
        // The validated latent width is a multiple of four. Interleave independent
        // rows so each dot product keeps its original summation order.
        let d = proj.in_dim;
        let (outputs, _) = bias.as_chunks_mut::<4>();
        for (out, rows) in outputs.iter_mut().zip(w.chunks_exact(4 * d)) {
            let mut acc = *out;
            for (j, &v) in c.iter().enumerate() {
                for k in 0..4 {
                    acc[k] += rows[k * d + j] * v;
                }
            }
            *out = acc;
        }
        Some(bias)
    }

    /// Build conditioning biases per layer: either `(D,)` broadcast (when all items share charge/spin)
    /// or `(N_tot * D,)` per-node bias (for heterogeneous batches).
    fn build_cond_biases(
        &self,
        items: &[BatchItem<'_>],
        node_offsets: &[usize],
    ) -> (Vec<Option<Vec<f32>>>, bool) {
        let n_layers = self.weights.gnn_stacks.len();
        if !self.weights.config.has_charge_spin_cond {
            return (vec![None; n_layers], false);
        }
        let first_q = items[0].total_charge;
        let first_s = items[0].spin_multiplicity;
        let uniform = items
            .iter()
            .all(|it| it.total_charge == first_q && it.spin_multiplicity == first_s);
        if uniform {
            let cond = self.charge_spin_cond(first_q, first_s);
            let biases = self
                .weights
                .gnn_stacks
                .iter()
                .map(|l| Self::layer_cond_bias(l, cond.as_deref()))
                .collect();
            (biases, false)
        } else {
            let n_tot = *node_offsets.last().unwrap();
            let d = self.weights.config.latent_dim;
            let conds: Vec<Option<Vec<f32>>> = items
                .iter()
                .map(|it| self.charge_spin_cond(it.total_charge, it.spin_multiplicity))
                .collect();
            let mut per_layer = Vec::with_capacity(n_layers);
            for layer in &self.weights.gnn_stacks {
                if layer.cond_node_proj.is_none() {
                    per_layer.push(None);
                    continue;
                }
                let mut buf = vec![0.0_f32; n_tot * d];
                for (m, cond_opt) in conds.iter().enumerate() {
                    if let Some(b) = Self::layer_cond_bias(layer, cond_opt.as_deref()) {
                        for i in node_offsets[m]..node_offsets[m + 1] {
                            buf[i * d..(i + 1) * d].copy_from_slice(&b);
                        }
                    }
                }
                per_layer.push(Some(buf));
            }
            (per_layer, true)
        }
    }

    /// Run split `edge_mlp` forward: `nodes_c (N, D)` + `edges_in (E, D)` -> `out (E, D)`.
    #[allow(clippy::too_many_arguments)]
    fn run_edge_mlp_fwd(
        backend: Backend,
        threads: usize,
        layer: &InteractionWeights,
        nodes_c: &[f32],
        edges_in: &[f32],
        senders: &[usize],
        receivers: &[usize],
        n: usize,
        n_edges: usize,
        p_send: &mut Vec<f32>,
        p_recv: &mut Vec<f32>,
        scratch: &mut MlpScratch,
        out: &mut Vec<f32>,
        cache: &mut EdgeMlpCache,
        save_cache: bool,
    ) {
        let d = layer.edge_first.latent_dim;
        let h = layer.edge_first.out_dim;
        if n_edges == 0 {
            out.clear();
            return;
        }

        resize_uninit_zero(p_send, n * h);
        resize_uninit_zero(p_recv, n * h);
        linear_nt(
            backend,
            threads,
            n,
            h,
            d,
            nodes_c,
            layer.edge_first.send_ref(),
            p_send,
            false,
        );
        linear_nt(
            backend,
            threads,
            n,
            h,
            d,
            nodes_c,
            layer.edge_first.recv_ref(),
            p_recv,
            false,
        );

        resize_uninit_zero(&mut scratch.a, n_edges * h);
        linear_nt(
            backend,
            threads,
            n_edges,
            h,
            d,
            edges_in,
            layer.edge_first.edge_ref(),
            &mut scratch.a,
            false,
        );

        let bias = layer.edge_first.bias.as_slice();
        let pre0_opt = if save_cache {
            resize_uninit_zero(&mut cache.pre0, n_edges * h);
            Some(cache.pre0.as_mut_slice())
        } else {
            None
        };
        if matches!(backend.cpu_fallback(), Backend::Faer) {
            graph_ops::edge_first_act(
                threads,
                &mut scratch.a,
                pre0_opt,
                bias,
                p_send,
                p_recv,
                senders,
                receivers,
            );
        } else {
            for e in 0..n_edges {
                let ps = &p_send[senders[e] * h..(senders[e] + 1) * h];
                let pr = &p_recv[receivers[e] * h..(receivers[e] + 1) * h];
                let dst = &mut scratch.a[e * h..(e + 1) * h];
                for j in 0..h {
                    dst[j] += bias[j] + ps[j] + pr[j];
                }
            }
            silu_inplace_with_save(backend, threads, &mut scratch.a, pre0_opt);
        }

        let n_tail = layer.edge_tail.len();
        assert!(n_tail >= 1);
        if save_cache && cache.tail_pre.len() < n_tail - 1 {
            cache.tail_pre.resize_with(n_tail - 1, Vec::new);
        }

        let mut cur_is_a = true;
        for (idx, lin) in layer.edge_tail.iter().enumerate() {
            let is_last = idx + 1 == n_tail;
            if is_last {
                resize_uninit_zero(&mut cache.norm_in, n_edges * lin.out_dim);
                let src = if cur_is_a { &scratch.a } else { &scratch.b };
                linear_nt(
                    backend,
                    threads,
                    n_edges,
                    lin.out_dim,
                    lin.in_dim,
                    src,
                    lin.weight_ref(),
                    &mut cache.norm_in,
                    false,
                );
                add_bias_inplace(backend, threads, &mut cache.norm_in, lin.bias.as_slice());
            } else if cur_is_a {
                resize_uninit_zero(&mut scratch.b, n_edges * lin.out_dim);
                linear_nt(
                    backend,
                    threads,
                    n_edges,
                    lin.out_dim,
                    lin.in_dim,
                    &scratch.a,
                    lin.weight_ref(),
                    &mut scratch.b,
                    false,
                );
                let pre = if save_cache {
                    resize_uninit_zero(&mut cache.tail_pre[idx], n_edges * lin.out_dim);
                    Some(cache.tail_pre[idx].as_mut_slice())
                } else {
                    None
                };
                bias_and_silu_inplace(backend, threads, &mut scratch.b, lin.bias.as_slice(), pre);
                cur_is_a = false;
            } else {
                resize_uninit_zero(&mut scratch.a, n_edges * lin.out_dim);
                linear_nt(
                    backend,
                    threads,
                    n_edges,
                    lin.out_dim,
                    lin.in_dim,
                    &scratch.b,
                    lin.weight_ref(),
                    &mut scratch.a,
                    false,
                );
                let pre = if save_cache {
                    resize_uninit_zero(&mut cache.tail_pre[idx], n_edges * lin.out_dim);
                    Some(cache.tail_pre[idx].as_mut_slice())
                } else {
                    None
                };
                bias_and_silu_inplace(backend, threads, &mut scratch.a, lin.bias.as_slice(), pre);
                cur_is_a = true;
            }
        }

        rms_norm_fwd_into(
            backend,
            &layer.edge_norm,
            &cache.norm_in,
            n_edges,
            threads,
            out,
            &mut cache.inv_rms,
        );
    }

    /// Run split `edge_mlp` backward, accumulating directly into `d_edges` and `d_nodes`
    /// while reusing `scratch.a/b` (eliminating any separate `d_h0` buffer).
    #[allow(clippy::too_many_arguments)]
    fn run_edge_mlp_bwd(
        backend: Backend,
        threads: usize,
        layer: &InteractionWeights,
        cache: &EdgeMlpCache,
        d_updated_edges: &[f32],
        graph: (&Csr, &Csr),
        n: usize,
        n_edges: usize,
        d_norm_tmp: &mut Vec<f32>,
        scratch: &mut MlpScratch,
        d_hs: &mut Vec<f32>,
        d_hr: &mut Vec<f32>,
        d_edges: &mut [f32],
        d_nodes: &mut [f32],
    ) {
        if n_edges == 0 {
            return;
        }
        let d = layer.edge_first.latent_dim;
        let h = layer.edge_first.out_dim;

        rms_norm_bwd_into(
            backend,
            &layer.edge_norm,
            &cache.norm_in,
            &cache.inv_rms,
            d_updated_edges,
            n_edges,
            threads,
            d_norm_tmp,
        );

        let n_tail = layer.edge_tail.len();
        let dh0_is_a: bool = if n_tail == 1 {
            let lin = &layer.edge_tail[0];
            resize_uninit_zero(&mut scratch.a, n_edges * h);
            linear_nn(
                backend,
                threads,
                n_edges,
                lin.in_dim,
                lin.out_dim,
                d_norm_tmp,
                lin.weight_ref(),
                &mut scratch.a,
                false,
            );
            true
        } else {
            let last = &layer.edge_tail[n_tail - 1];
            resize_uninit_zero(&mut scratch.a, n_edges * last.in_dim);
            linear_nn(
                backend,
                threads,
                n_edges,
                last.in_dim,
                last.out_dim,
                d_norm_tmp,
                last.weight_ref(),
                &mut scratch.a,
                false,
            );
            silu_bwd_inplace(
                backend,
                threads,
                &mut scratch.a,
                &cache.tail_pre[n_tail - 2],
            );

            let mut cur_is_a = true;
            for idx in (0..(n_tail - 1)).rev() {
                let lin = &layer.edge_tail[idx];
                if cur_is_a {
                    resize_uninit_zero(&mut scratch.b, n_edges * lin.in_dim);
                    linear_nn(
                        backend,
                        threads,
                        n_edges,
                        lin.in_dim,
                        lin.out_dim,
                        &scratch.a,
                        lin.weight_ref(),
                        &mut scratch.b,
                        false,
                    );
                    if idx > 0 {
                        silu_bwd_inplace(
                            backend,
                            threads,
                            &mut scratch.b,
                            &cache.tail_pre[idx - 1],
                        );
                    }
                    cur_is_a = false;
                } else {
                    resize_uninit_zero(&mut scratch.a, n_edges * lin.in_dim);
                    linear_nn(
                        backend,
                        threads,
                        n_edges,
                        lin.in_dim,
                        lin.out_dim,
                        &scratch.b,
                        lin.weight_ref(),
                        &mut scratch.a,
                        false,
                    );
                    if idx > 0 {
                        silu_bwd_inplace(
                            backend,
                            threads,
                            &mut scratch.a,
                            &cache.tail_pre[idx - 1],
                        );
                    }
                    cur_is_a = true;
                }
            }
            cur_is_a
        };

        let d_h0: &mut Vec<f32> = if dh0_is_a {
            &mut scratch.a
        } else {
            &mut scratch.b
        };
        silu_bwd_inplace(backend, threads, d_h0, &cache.pre0);

        linear_nn(
            backend,
            threads,
            n_edges,
            d,
            h,
            d_h0,
            layer.edge_first.edge_ref(),
            d_edges,
            true,
        );

        resize_uninit_zero(d_hs, n * h);
        resize_uninit_zero(d_hr, n * h);
        graph_ops::gather(threads, d_hs, &d_h0[..n_edges * h], None, graph.0);
        graph_ops::gather(threads, d_hr, &d_h0[..n_edges * h], None, graph.1);
        linear_nn(
            backend,
            threads,
            n,
            d,
            h,
            d_hs,
            layer.edge_first.send_ref(),
            d_nodes,
            true,
        );
        linear_nn(
            backend,
            threads,
            n,
            d,
            h,
            d_hr,
            layer.edge_first.recv_ref(),
            d_nodes,
            true,
        );
    }

    /// Validate the state at session open and for direct or batched evaluations.
    /// OMat has no spin input. Keep the actual electron parity for neutral
    /// structures, without interpreting an energy as a spin-state splitting.
    pub fn validate_electronic_state(
        &self,
        atomic_numbers: &[u8],
        charge: f32,
        multiplicity: f32,
    ) -> Result<(), OrbError> {
        if multiplicity < 1.0 {
            return Err(OrbError::UnsupportedDomain(
                "spin multiplicity must be at least 1".into(),
            ));
        }
        if self.weights.config.has_charge_spin_cond {
            return Ok(());
        }
        if crate::catalog::is_omat_checkpoint(&self.weights.sha256) {
            if charge != 0. {
                return Err(OrbError::UnsupportedDomain(
                    "Orb-v3 OMat requires a neutral structure. Use a charge-aware model for ions."
                        .into(),
                ));
            }
            let odd = atomic_numbers.iter().fold(0, |parity, z| parity ^ (z & 1));
            if multiplicity != 1. + f32::from(odd) {
                return Err(OrbError::UnsupportedDomain(
                    "Orb-v3 OMat is spin-independent. Use the lowest multiplicity consistent with the electron count, or choose a spin-aware model.".into(),
                ));
            }
        } else if charge.abs() > 1e-4 || (multiplicity - 1.0).abs() > 1e-4 {
            return Err(OrbError::UnsupportedDomain(format!(
                "model `{}` supports only neutral closed-shell states (charge 0, multiplicity 1); got charge {charge}, multiplicity {multiplicity}",
                self.weights.config.kind
            )));
        }
        Ok(())
    }

    /// Evaluate energy and forces (and optional latent charges) for a single non-periodic molecule.
    pub fn evaluate(
        &self,
        atomic_numbers: &[u8],
        positions_ang: &[[f64; 3]],
        total_charge: f32,
        spin_multiplicity: f32,
    ) -> Result<EvalOutput, OrbError> {
        let item = BatchItem {
            atomic_numbers,
            positions_ang,
            total_charge,
            spin_multiplicity,
            cell_ang: None,
        };
        let mut res = self.evaluate_batch_impl(&[item], true)?;
        Ok(res.pop().unwrap())
    }

    /// Evaluate energy and analytical conservative forces under full 3D periodic boundary
    /// conditions (`cell_ang` rows are lattice vectors `a`, `b`, `c` in Å).
    pub fn evaluate_periodic(
        &self,
        atomic_numbers: &[u8],
        positions_ang: &[[f64; 3]],
        cell_ang: [[f64; 3]; 3],
        total_charge: f32,
        spin_multiplicity: f32,
    ) -> Result<EvalOutput, OrbError> {
        let item = BatchItem {
            atomic_numbers,
            positions_ang,
            total_charge,
            spin_multiplicity,
            cell_ang: Some(cell_ang),
        };
        let mut res = self.evaluate_batch_impl(&[item], true)?;
        Ok(res.pop().unwrap())
    }

    /// Energy-only fast path (skips backward pass & activation caches; ~2x faster for single-point
    /// energy screening and conformer ranking).
    pub fn evaluate_energy_only(
        &self,
        atomic_numbers: &[u8],
        positions_ang: &[[f64; 3]],
        total_charge: f32,
        spin_multiplicity: f32,
    ) -> Result<EvalOutput, OrbError> {
        let item = BatchItem {
            atomic_numbers,
            positions_ang,
            total_charge,
            spin_multiplicity,
            cell_ang: None,
        };
        let mut res = self.evaluate_batch_impl(&[item], false)?;
        Ok(res.pop().unwrap())
    }

    /// Energy-only fast path under full 3D periodic boundary conditions.
    pub fn evaluate_periodic_energy_only(
        &self,
        atomic_numbers: &[u8],
        positions_ang: &[[f64; 3]],
        cell_ang: [[f64; 3]; 3],
        total_charge: f32,
        spin_multiplicity: f32,
    ) -> Result<EvalOutput, OrbError> {
        let item = BatchItem {
            atomic_numbers,
            positions_ang,
            total_charge,
            spin_multiplicity,
            cell_ang: Some(cell_ang),
        };
        let mut res = self.evaluate_batch_impl(&[item], false)?;
        Ok(res.pop().unwrap())
    }

    /// Batched energy + forces evaluation across multiple geometries packed into one disjoint supergraph.
    pub fn evaluate_batch(&self, items: &[BatchItem<'_>]) -> Result<Vec<EvalOutput>, OrbError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        self.evaluate_batch_impl(items, true)
    }

    /// Batched energy-only evaluation across multiple geometries (ideal for `Task::Conformers`).
    pub fn evaluate_energy_batch(
        &self,
        items: &[BatchItem<'_>],
    ) -> Result<Vec<EvalOutput>, OrbError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        self.evaluate_batch_impl(items, false)
    }

    /// Streaming batched central-difference Cartesian Hessian (`3N x 3N` row-major, in `eV/Å²`).
    /// Generates and evaluates displaced `+/-` pairs chunk-by-chunk (`O(batch_size * N)` staging RAM)
    /// and rejects FP16 activation backends (which introduce ~0.5 eV/Å² FD noise).
    pub fn hessian_batched(
        &self,
        atomic_numbers: &[u8],
        positions_ang: &[[f64; 3]],
        total_charge: f32,
        spin_multiplicity: f32,
        step_ang: f64,
        batch_size: usize,
    ) -> Result<Vec<f64>, OrbError> {
        let masses: Vec<f64> = atomic_numbers
            .iter()
            .map(|&z| crate::vibrational::standard_atomic_mass(z))
            .collect();
        Ok(self
            .hessian_with_dipole_derivatives_batched(
                atomic_numbers,
                positions_ang,
                &masses,
                total_charge,
                spin_multiplicity,
                step_ang,
                batch_size,
            )?
            .hessian_ev_per_ang2)
    }

    /// Streaming batched central-difference Cartesian Hessian (`3N x 3N` row-major, in `eV/Å²`)
    /// together with the `3N x 3` dipole derivative tensor (`∂μ/∂R`, in `e = e·bohr/bohr`)
    /// computed at zero extra evaluation cost from latent atomic charges when the model
    /// provides them (e.g., OrbMol-v2).
    #[allow(clippy::too_many_arguments)]
    pub fn hessian_with_dipole_derivatives_batched(
        &self,
        atomic_numbers: &[u8],
        positions_ang: &[[f64; 3]],
        masses_amu: &[f64],
        total_charge: f32,
        spin_multiplicity: f32,
        step_ang: f64,
        batch_size: usize,
    ) -> Result<HessianOutput, OrbError> {
        if self.backend.is_metal_fp16() {
            return Err(OrbError::UnsupportedPrecisionForHessian);
        }
        Self::validate_inputs(
            atomic_numbers,
            positions_ang,
            total_charge,
            spin_multiplicity,
        )?;
        let n = atomic_numbers.len();
        if masses_amu.len() != n || masses_amu.iter().any(|&m| !m.is_finite() || m <= 0.0) {
            return Err(OrbError::NonFiniteInput(
                "masses must be finite, positive, and match atom count",
            ));
        }
        central_diff_hessian_and_dipole_batched(
            positions_ang,
            masses_amu,
            step_ang,
            batch_size,
            |chunk_pos| {
                let batch_items: Vec<BatchItem<'_>> = chunk_pos
                    .iter()
                    .map(|pos| BatchItem {
                        atomic_numbers,
                        positions_ang: pos.as_slice(),
                        total_charge,
                        spin_multiplicity,
                        cell_ang: None,
                    })
                    .collect();
                self.evaluate_batch(&batch_items)
            },
        )
    }

    fn evaluate_batch_impl(
        &self,
        items: &[BatchItem<'_>],
        compute_forces: bool,
    ) -> Result<Vec<EvalOutput>, OrbError> {
        self.pool.install(|| {
            let force_cpu = self.runtime_force_cpu.load(Ordering::Relaxed);
            match self.evaluate_batch_with_mode(items, compute_forces, force_cpu) {
                Ok(out) => Ok(out),
                Err(OrbError::Gpu(_) | OrbError::Metal(_))
                    if self.auto_route_small_cpu && !force_cpu =>
                {
                    self.runtime_force_cpu.store(true, Ordering::Relaxed);
                    self.evaluate_batch_with_mode(items, compute_forces, true)
                }
                Err(err) => Err(err),
            }
        })
    }

    fn evaluate_batch_with_mode(
        &self,
        items: &[BatchItem<'_>],
        compute_forces: bool,
        force_cpu: bool,
    ) -> Result<Vec<EvalOutput>, OrbError> {
        for item in items {
            Self::validate_inputs(
                item.atomic_numbers,
                item.positions_ang,
                item.total_charge,
                item.spin_multiplicity,
            )?;
            self.validate_electronic_state(
                item.atomic_numbers,
                item.total_charge,
                item.spin_multiplicity,
            )?;
            if item.cell_ang.is_some() && self.weights.energy_head.charge_conditioned {
                return Err(OrbError::UnsupportedDomain(format!(
                    "model `{}` uses non-periodic direct Coulomb and does not support periodic boundary conditions; use Orb-v3 OMat for crystals and slabs",
                    self.weights.config.kind
                )));
            }
        }

        let b_len = items.len();
        let d = self.weights.config.latent_dim;
        let is_conservative = self.weights.config.conservative;
        let need_bwd = compute_forces && is_conservative;

        let mut ws_guard = self.workspace.lock().unwrap();
        let ws = &mut *ws_guard;

        self.build_graph_batch(items, ws)?;
        let n_tot = *ws.node_offsets.last().unwrap();
        let n_edges = ws.senders.len();

        // CPU and wgpu switch to checkpointing above ~600 MiB of activations.
        // Metal applies its own budget based on the device working set.
        let effective_memory_mode = if need_bwd && n_edges > 12_000 {
            MemoryMode::Checkpoint
        } else {
            self.memory_mode
        };
        let use_checkpoint = need_bwd && effective_memory_mode == MemoryMode::Checkpoint;

        // Native Metal wins even for water. In Auto mode, wgpu needs at least 64
        // edges to amortize GPU submission and readback on DX12 and Vulkan.
        let backend =
            if force_cpu || (self.auto_route_small_cpu && self.backend.is_wgpu() && n_edges < 64) {
                self.backend.cpu_fallback()
            } else {
                self.backend
            };
        let use_metal = backend.is_metal();

        // 1. Edge featurization
        let r_max = self.weights.config.rbf_r_max;
        let prefactor = self.weights.config.rbf_prefactor;
        // A Metal SIMD group expands the 8 radial × 16 angular features
        // immediately before the edge encoder. CPU/wgpu use the full input.
        let width = if use_metal { 24 } else { 128 };
        resize_uninit_zero(&mut ws.edge_in, n_edges * width);
        resize_uninit_zero(&mut ws.cutoffs, n_edges);
        if need_bwd {
            resize_uninit_zero(&mut ws.d_cutoffs_dr, n_edges);
            ws.saved_bessel.resize(n_edges, [0.0; 8]);
            ws.saved_dbessel.resize(n_edges, [0.0; 8]);
            ws.saved_sh.resize(n_edges, [0.0; 16]);
            ws.unit_vecs.resize(n_edges, [0.0; 3]);
        }

        for e in 0..n_edges {
            let dist = ws.lengths[e];
            let inv_d = 1.0 / dist;
            let v = ws.vectors[e];
            let ux = v[0] * inv_d;
            let uy = v[1] * inv_d;
            let uz = v[2] * inv_d;

            let (c, dc) = poly_cutoff_with_deriv(dist, r_max);
            let (b, db) = match &self.radial {
                Some(table) => table.evaluate(dist, &self.weights.bessel_weights, prefactor),
                None => bessel_with_deriv(dist, &self.weights.bessel_weights, prefactor),
            };
            let sh = spherical_harmonics_l3(ux, uy, uz);

            ws.cutoffs[e] = c;
            let dst = &mut ws.edge_in[e * width..(e + 1) * width];
            if use_metal {
                dst[..8].copy_from_slice(&b.map(|v| c * v));
                dst[8..].copy_from_slice(&sh);
            } else {
                for k in 0..8 {
                    let cb = c * b[k];
                    for m in 0..16 {
                        dst[k * 16 + m] = cb * sh[m];
                    }
                }
            }

            if need_bwd {
                ws.d_cutoffs_dr[e] = dc;
                ws.saved_bessel[e] = b;
                ws.saved_dbessel[e] = db;
                ws.saved_sh[e] = sh;
                ws.unit_vecs[e] = [ux, uy, uz];
            }
        }

        // 2. Node initial embedding
        resize_uninit_zero(&mut ws.node_in, n_tot * d);
        let atom_emb = self.weights.atom_emb.as_slice();
        let mut cursor = 0usize;
        for item in items {
            for &z in item.atomic_numbers {
                let zu = z as usize;
                ws.node_in[cursor * d..(cursor + 1) * d]
                    .copy_from_slice(&atom_emb[zu * d..(zu + 1) * d]);
                cursor += 1;
            }
        }

        // 3. Charge/spin conditioning biases
        let (cond_biases, cond_per_node) = self.build_cond_biases(items, &ws.node_offsets);

        // 4. Encoder + 5x AttentionInteractionNetwork (Metal GPU, wgpu GPU, OR CPU)
        let use_wgpu = backend.is_wgpu();
        let use_gpu = use_metal || use_wgpu;
        #[cfg(all(target_os = "macos", feature = "metal"))]
        if use_metal {
            self.init_backend()?;
            let mut metal_slot = self.metal.lock().unwrap();
            let runner = metal_slot.as_mut().unwrap();
            let nodes_slice = runner.run_gnn_forward(
                &ws.node_in,
                &ws.edge_in,
                &ws.cutoffs,
                &ws.senders,
                &ws.receivers,
                &cond_biases,
                cond_per_node,
                n_tot,
                n_edges,
                d,
                need_bwd,
                self.memory_mode,
            )?;
            resize_uninit_zero(&mut ws.nodes, n_tot * d);
            ws.nodes.copy_from_slice(nodes_slice);
        }
        #[cfg(feature = "wgpu")]
        if use_wgpu {
            self.init_backend()?;
            let mut wgpu_slot = self.wgpu.lock().unwrap();
            let runner = wgpu_slot.as_mut().unwrap();
            let nodes_slice = runner.run_gnn_forward(
                &ws.node_in,
                &ws.edge_in,
                &ws.cutoffs,
                &ws.senders,
                &ws.receivers,
                &cond_biases,
                cond_per_node,
                n_tot,
                n_edges,
                d,
                need_bwd,
                effective_memory_mode,
            )?;
            resize_uninit_zero(&mut ws.nodes, n_tot * d);
            ws.nodes.copy_from_slice(nodes_slice);
        }

        if !use_gpu {
            ws.send_csr.build(n_tot, &ws.senders);
            ws.recv_csr.build(n_tot, &ws.receivers);
            mlp_norm_fwd_into(
                self.backend,
                self.threads,
                &self.weights.encoder_node,
                &ws.node_in,
                n_tot,
                &mut ws.nodes,
                &mut ws.mlp_scratch,
                &mut ws.enc_node_cache,
                false,
            );
            if n_edges > 0 {
                // In Checkpoint mode, skip saving encoder_edge pre-acts (~28 MiB saved on Ritonavir)
                // and recompute encoder_edge right before its backward pass!
                mlp_norm_fwd_into(
                    self.backend,
                    self.threads,
                    &self.weights.encoder_edge,
                    &ws.edge_in,
                    n_edges,
                    &mut ws.edges,
                    &mut ws.mlp_scratch,
                    &mut ws.enc_edge_cache,
                    need_bwd && !use_checkpoint,
                );
            } else {
                ws.edges.clear();
            }

            let n_layers = self.weights.gnn_stacks.len();
            if need_bwd {
                if use_checkpoint {
                    if ws.checkpoints.len() < n_layers {
                        ws.checkpoints
                            .resize_with(n_layers, LayerCheckpoint::default);
                    }
                } else if ws.fast_caches.len() < n_layers {
                    ws.fast_caches
                        .resize_with(n_layers, LayerFastCache::default);
                }
            }

            for (layer_idx, layer) in self.weights.gnn_stacks.iter().enumerate() {
                if let Some(ref bias) = cond_biases[layer_idx] {
                    if cond_per_node {
                        for (a, &b) in ws.nodes.iter_mut().zip(bias.iter()) {
                            *a += b;
                        }
                    } else {
                        for row in ws.nodes.chunks_exact_mut(d) {
                            for j in 0..d {
                                row[j] += bias[j];
                            }
                        }
                    }
                }

                if use_checkpoint {
                    let ckpt = &mut ws.checkpoints[layer_idx];
                    resize_uninit_zero(&mut ckpt.nodes_c, n_tot * d);
                    ckpt.nodes_c.copy_from_slice(&ws.nodes);
                    resize_uninit_zero(&mut ckpt.edges_in, n_edges * d);
                    ckpt.edges_in.copy_from_slice(&ws.edges);
                }

                resize_uninit_zero(&mut ws.attn_logits, n_edges * 2);
                if n_edges > 0 {
                    sgemm_nt(
                        self.backend,
                        self.threads,
                        n_edges,
                        2,
                        d,
                        &ws.edges,
                        &layer.attn_weight,
                        &mut ws.attn_logits,
                    );
                }

                // Attention gates: saved for backward (Fast cache or checkpoint) or transient.
                let save_fast = need_bwd && !use_checkpoint;
                resize_uninit_zero(&mut ws.gate_ra, n_edges);
                resize_uninit_zero(&mut ws.gate_sa, n_edges);
                {
                    let (sig_recv, sig_send) = if save_fast {
                        let fc = &mut ws.fast_caches[layer_idx];
                        (&mut fc.sig_recv, &mut fc.sig_send)
                    } else if use_checkpoint {
                        let ckpt = &mut ws.checkpoints[layer_idx];
                        (&mut ckpt.sig_recv, &mut ckpt.sig_send)
                    } else {
                        (&mut ws.gate_sig_recv, &mut ws.gate_sig_send)
                    };
                    resize_uninit_zero(sig_recv, n_edges);
                    resize_uninit_zero(sig_send, n_edges);
                    graph_ops::attention_gates(
                        &ws.attn_logits,
                        layer.attn_bias,
                        &ws.cutoffs,
                        Gates {
                            sig_recv,
                            sig_send,
                            ra: &mut ws.gate_ra,
                            sa: &mut ws.gate_sa,
                        },
                    );
                }

                let (updated_edges, edge_cache, save_edge_cache) = if save_fast {
                    let fc = &mut ws.fast_caches[layer_idx];
                    (&mut fc.updated_edges, &mut fc.edge_mlp, true)
                } else {
                    (&mut ws.updated_edges, &mut ws.recompute_edge_cache, false)
                };
                Self::run_edge_mlp_fwd(
                    self.backend,
                    self.threads,
                    layer,
                    &ws.nodes,
                    &ws.edges,
                    &ws.senders,
                    &ws.receivers,
                    n_tot,
                    n_edges,
                    &mut ws.p_send,
                    &mut ws.p_recv,
                    &mut ws.mlp_scratch,
                    updated_edges,
                    edge_cache,
                    save_edge_cache,
                );
                let updated_edges: &[f32] = if save_fast {
                    &ws.fast_caches[layer_idx].updated_edges
                } else {
                    &ws.updated_edges
                };

                resize_uninit_zero(&mut ws.sent_agg, n_tot * d);
                resize_uninit_zero(&mut ws.recv_agg, n_tot * d);
                let ue = &updated_edges[..n_edges * d];
                graph_ops::gather(
                    self.threads,
                    &mut ws.sent_agg,
                    ue,
                    Some(&ws.gate_sa),
                    &ws.send_csr,
                );
                graph_ops::gather(
                    self.threads,
                    &mut ws.recv_agg,
                    ue,
                    Some(&ws.gate_ra),
                    &ws.recv_csr,
                );

                resize_uninit_zero(&mut ws.node_mlp_in, n_tot * 3 * d);
                for i in 0..n_tot {
                    let dst = &mut ws.node_mlp_in[i * 3 * d..(i + 1) * 3 * d];
                    dst[0..d].copy_from_slice(&ws.nodes[i * d..(i + 1) * d]);
                    dst[d..2 * d].copy_from_slice(&ws.recv_agg[i * d..(i + 1) * d]);
                    dst[2 * d..3 * d].copy_from_slice(&ws.sent_agg[i * d..(i + 1) * d]);
                }

                let (node_cache, save_node_cache) = if save_fast {
                    (&mut ws.fast_caches[layer_idx].node_mlp, true)
                } else if use_checkpoint {
                    (&mut ws.checkpoints[layer_idx].node_mlp, true)
                } else {
                    (&mut ws.enc_node_cache, false)
                };
                mlp_norm_fwd_into(
                    self.backend,
                    self.threads,
                    &layer.node_mlp,
                    &ws.node_mlp_in,
                    n_tot,
                    &mut ws.updated_nodes,
                    &mut ws.mlp_scratch,
                    node_cache,
                    save_node_cache,
                );

                add_assign_par(self.threads, &mut ws.nodes, &ws.updated_nodes);
                let updated_edges: &[f32] = if save_fast {
                    &ws.fast_caches[layer_idx].updated_edges
                } else {
                    &ws.updated_edges
                };
                add_assign_par(self.threads, &mut ws.edges, &updated_edges[..n_edges * d]);
            }
        }

        // 5. Per-molecule reference energy and ZBL pair repulsion in f64
        let mut ref_energies = Vec::with_capacity(b_len);
        let mut zbl_energies = Vec::with_capacity(b_len);
        let mut zbl_forces_all = Vec::with_capacity(b_len);
        let mut zbl_virials = Vec::with_capacity(b_len);

        for (m, item) in items.iter().enumerate() {
            let n0 = ws.node_offsets[m];
            let e0 = ws.edge_offsets[m];
            let e1 = ws.edge_offsets[m + 1];

            let mut ref_e = 0.0_f64;
            for &z in item.atomic_numbers {
                ref_e += self.weights.energy_head.reference_energies[z as usize];
            }
            ref_energies.push(ref_e);

            let (ze, zf, zw) = zbl_energy_and_forces_offset(
                &self.weights.config,
                &self.weights.zbl_covalent_radii,
                item.atomic_numbers,
                &ws.senders[e0..e1],
                &ws.receivers[e0..e1],
                &ws.vectors[e0..e1],
                &ws.lengths[e0..e1],
                n0,
                compute_forces,
            );
            zbl_energies.push(ze);
            zbl_forces_all.push(zf);
            zbl_virials.push(zw);
        }

        // 6. Direct model (orbmol-v1-direct)
        if !is_conservative {
            let mut mean_nodes = vec![0.0_f32; b_len * d];
            for m in 0..b_len {
                let n0 = ws.node_offsets[m];
                let n1 = ws.node_offsets[m + 1];
                let inv_n = 1.0_f32 / ((n1 - n0) as f32);
                let dst = &mut mean_nodes[m * d..(m + 1) * d];
                for i in n0..n1 {
                    let row = &ws.nodes[i * d..(i + 1) * d];
                    for (dst_v, &src_v) in dst.iter_mut().zip(row) {
                        *dst_v += src_v;
                    }
                }
                for v in dst.iter_mut() {
                    *v *= inv_n;
                }
            }
            mlp_fwd_into(
                self.backend,
                self.threads,
                &self.weights.energy_head.mlp,
                &mean_nodes,
                b_len,
                &mut ws.e_raw,
                &mut ws.mlp_scratch,
                None,
            );
            let e_norm = &self.weights.energy_head.normalizer;

            let f_head = self.weights.force_head.as_ref().unwrap();
            if compute_forces {
                mlp_fwd_into(
                    self.backend,
                    self.threads,
                    &f_head.mlp,
                    &ws.nodes,
                    n_tot,
                    &mut ws.f_raw,
                    &mut ws.mlp_scratch,
                    None,
                );
            }

            let mut results = Vec::with_capacity(b_len);
            for (m, item) in items.iter().enumerate() {
                let n0 = ws.node_offsets[m];
                let n1 = ws.node_offsets[m + 1];
                let nm = n1 - n0;
                let e_nn = ((ws.e_raw[m] as f64) * (e_norm.std as f64) + (e_norm.mean as f64))
                    * (nm as f64);
                let interaction_energy = e_nn + zbl_energies[m];
                let total_energy = interaction_energy + ref_energies[m];
                let forces = if compute_forces {
                    let mut f_pred = vec![[0.0_f64; 3]; nm];
                    for (local_i, slot) in f_pred.iter_mut().enumerate() {
                        let gi = n0 + local_i;
                        *slot = [
                            (ws.f_raw[gi * 3] * f_head.normalizer.std + f_head.normalizer.mean)
                                as f64,
                            (ws.f_raw[gi * 3 + 1] * f_head.normalizer.std + f_head.normalizer.mean)
                                as f64,
                            (ws.f_raw[gi * 3 + 2] * f_head.normalizer.std + f_head.normalizer.mean)
                                as f64,
                        ];
                    }
                    remove_net_force_and_torque(item.positions_ang, &mut f_pred);
                    for (slot, zf) in f_pred.iter_mut().zip(&zbl_forces_all[m]) {
                        slot[0] += zf[0];
                        slot[1] += zf[1];
                        slot[2] += zf[2];
                    }
                    f_pred
                } else {
                    Vec::new()
                };
                results.push(EvalOutput {
                    energy_ev: total_energy,
                    interaction_energy_ev: interaction_energy,
                    forces_ev_per_ang: forces,
                    latent_charges: None,
                    n_edges: ws.edge_offsets[m + 1] - ws.edge_offsets[m],
                    backend,
                    stress_ev_per_ang3: None,
                });
            }
            return Ok(results);
        }

        // 7. Conservative models (orbmol-v2 or orb-v3-conservative-*)
        let mut interaction_energies = vec![0.0_f64; b_len];
        let mut latent_charges_all: Vec<Option<Vec<f32>>> = vec![None; b_len];
        let mut coulomb_d_pos_all: Vec<Option<Vec<[f64; 3]>>> = vec![None; b_len];

        if self.weights.energy_head.charge_conditioned {
            let q_head = self.weights.latent_charge_head.as_ref().unwrap();
            mlp_fwd_into(
                self.backend,
                self.threads,
                &q_head.mlp,
                &ws.nodes,
                n_tot,
                &mut ws.q_raw,
                &mut ws.mlp_scratch,
                if compute_forces {
                    Some(&mut ws.q_cache)
                } else {
                    None
                },
            );

            let mut charges_all = vec![0.0_f32; n_tot];
            for (m, item) in items.iter().enumerate() {
                let n0 = ws.node_offsets[m];
                let n1 = ws.node_offsets[m + 1];
                let inv_n = 1.0_f32 / ((n1 - n0) as f32);
                let mean_q: f32 = ws.q_raw[n0..n1].iter().sum::<f32>() * inv_n;
                let shift = item.total_charge * inv_n;
                for (dst_q, &raw_q) in charges_all[n0..n1].iter_mut().zip(&ws.q_raw[n0..n1]) {
                    *dst_q = raw_q - mean_q + shift;
                }
                latent_charges_all[m] = Some(charges_all[n0..n1].to_vec());
            }

            let in_dim = d + 1;
            resize_uninit_zero(&mut ws.e_in, n_tot * in_dim);
            for (i, &q) in charges_all.iter().enumerate() {
                ws.e_in[i * in_dim..i * in_dim + d].copy_from_slice(&ws.nodes[i * d..(i + 1) * d]);
                ws.e_in[i * in_dim + d] = q;
            }
            mlp_fwd_into(
                self.backend,
                self.threads,
                &self.weights.energy_head.mlp,
                &ws.e_in,
                n_tot,
                &mut ws.e_raw,
                &mut ws.mlp_scratch,
                if compute_forces {
                    Some(&mut ws.e_cache)
                } else {
                    None
                },
            );

            let e_norm = &self.weights.energy_head.normalizer;
            let k_coul = self.weights.config.coulomb_constant.unwrap_or(14.3996);
            let mut d_q_coul_all = if compute_forces {
                vec![0.0_f32; n_tot]
            } else {
                Vec::new()
            };

            for (m, item) in items.iter().enumerate() {
                let n0 = ws.node_offsets[m];
                let n1 = ws.node_offsets[m + 1];
                let mut e_nn = 0.0_f64;
                for &v in &ws.e_raw[n0..n1] {
                    e_nn += (v as f64) * (e_norm.std as f64) + (e_norm.mean as f64);
                }
                let (e_coul, d_q_coul, d_pos_coul) = direct_coulomb_fwd_bwd(
                    k_coul,
                    &charges_all[n0..n1],
                    item.positions_ang,
                    compute_forces,
                );
                interaction_energies[m] = e_nn + e_coul + zbl_energies[m];
                if compute_forces {
                    d_q_coul_all[n0..n1].copy_from_slice(&d_q_coul);
                    coulomb_d_pos_all[m] = Some(d_pos_coul);
                }
            }

            if compute_forces {
                let d_e_raw = vec![e_norm.std; n_tot];
                mlp_bwd_into(
                    self.backend,
                    self.threads,
                    &self.weights.energy_head.mlp,
                    &ws.e_cache,
                    &d_e_raw,
                    n_tot,
                    &mut ws.d_e_in,
                    &mut ws.mlp_scratch,
                );
                resize_uninit_zero(&mut ws.d_nodes, n_tot * d);
                let mut d_q = vec![0.0_f32; n_tot];
                for i in 0..n_tot {
                    ws.d_nodes[i * d..(i + 1) * d]
                        .copy_from_slice(&ws.d_e_in[i * in_dim..i * in_dim + d]);
                    d_q[i] = ws.d_e_in[i * in_dim + d] + d_q_coul_all[i];
                }
                let mut d_q_raw = vec![0.0_f32; n_tot];
                for m in 0..b_len {
                    let n0 = ws.node_offsets[m];
                    let n1 = ws.node_offsets[m + 1];
                    let inv_n = 1.0_f32 / ((n1 - n0) as f32);
                    let mean_dq: f32 = d_q[n0..n1].iter().sum::<f32>() * inv_n;
                    for i in n0..n1 {
                        d_q_raw[i] = d_q[i] - mean_dq;
                    }
                }
                mlp_bwd_into(
                    self.backend,
                    self.threads,
                    &q_head.mlp,
                    &ws.q_cache,
                    &d_q_raw,
                    n_tot,
                    &mut ws.d_nodes_from_q,
                    &mut ws.mlp_scratch,
                );
                for (a, &b) in ws.d_nodes.iter_mut().zip(&ws.d_nodes_from_q) {
                    *a += b;
                }
            }
        } else {
            let mut mean_nodes = vec![0.0_f32; b_len * d];
            for m in 0..b_len {
                let n0 = ws.node_offsets[m];
                let n1 = ws.node_offsets[m + 1];
                let inv_n = 1.0_f32 / ((n1 - n0) as f32);
                let dst = &mut mean_nodes[m * d..(m + 1) * d];
                for i in n0..n1 {
                    let row = &ws.nodes[i * d..(i + 1) * d];
                    for (dst_v, &src_v) in dst.iter_mut().zip(row) {
                        *dst_v += src_v;
                    }
                }
                for v in dst.iter_mut() {
                    *v *= inv_n;
                }
            }
            mlp_fwd_into(
                self.backend,
                self.threads,
                &self.weights.energy_head.mlp,
                &mean_nodes,
                b_len,
                &mut ws.e_raw,
                &mut ws.mlp_scratch,
                if compute_forces {
                    Some(&mut ws.e_cache)
                } else {
                    None
                },
            );
            let e_norm = &self.weights.energy_head.normalizer;
            for m in 0..b_len {
                let nm = (ws.node_offsets[m + 1] - ws.node_offsets[m]) as f64;
                let e_nn = ((ws.e_raw[m] as f64) * (e_norm.std as f64) + (e_norm.mean as f64)) * nm;
                interaction_energies[m] = e_nn + zbl_energies[m];
            }

            if compute_forces {
                let d_e_raw: Vec<f32> = (0..b_len)
                    .map(|m| e_norm.std * ((ws.node_offsets[m + 1] - ws.node_offsets[m]) as f32))
                    .collect();
                mlp_bwd_into(
                    self.backend,
                    self.threads,
                    &self.weights.energy_head.mlp,
                    &ws.e_cache,
                    &d_e_raw,
                    b_len,
                    &mut ws.d_e_in,
                    &mut ws.mlp_scratch,
                );
                resize_uninit_zero(&mut ws.d_nodes, n_tot * d);
                for m in 0..b_len {
                    let n0 = ws.node_offsets[m];
                    let n1 = ws.node_offsets[m + 1];
                    let inv_n = 1.0_f32 / ((n1 - n0) as f32);
                    for i in n0..n1 {
                        for j in 0..d {
                            ws.d_nodes[i * d + j] = ws.d_e_in[m * d + j] * inv_n;
                        }
                    }
                }
            }
        }

        // Early return for energy-only conservative evaluation!
        if !compute_forces {
            let mut results = Vec::with_capacity(b_len);
            for m in 0..b_len {
                results.push(EvalOutput {
                    energy_ev: interaction_energies[m] + ref_energies[m],
                    interaction_energy_ev: interaction_energies[m],
                    forces_ev_per_ang: Vec::new(),
                    latent_charges: latent_charges_all[m].take(),
                    n_edges: ws.edge_offsets[m + 1] - ws.edge_offsets[m],
                    backend,
                    stress_ev_per_ang3: None,
                });
            }
            return Ok(results);
        }

        // 8. Backward through 5x AttentionInteractionNetwork + encoder_edge (GPU OR CPU)
        if n_edges > 0 {
            #[cfg(feature = "wgpu")]
            if use_wgpu {
                let mut wgpu_slot = self.wgpu.lock().unwrap();
                let runner = wgpu_slot.as_mut().unwrap();
                let (d_edge_in_s, d_cutoffs_s) = runner.run_gnn_backward(
                    &ws.d_nodes,
                    n_tot,
                    n_edges,
                    d,
                    effective_memory_mode,
                )?;
                resize_uninit_zero(&mut ws.d_edge_in, n_edges * 128);
                ws.d_edge_in.copy_from_slice(d_edge_in_s);
                resize_uninit_zero(&mut ws.d_cutoffs, n_edges);
                ws.d_cutoffs.copy_from_slice(d_cutoffs_s);
            }

            if !use_gpu {
                resize_uninit_zero(&mut ws.d_edges, n_edges * d);
                ws.d_edges.fill(0.0);
                resize_uninit_zero(&mut ws.d_cutoffs, n_edges);
                ws.d_cutoffs.fill(0.0);
                resize_uninit_zero(&mut ws.d_recv_agg, n_tot * d);
                resize_uninit_zero(&mut ws.d_sent_agg, n_tot * d);
                resize_uninit_zero(&mut ws.d_updated_edges, n_edges * d);
                resize_uninit_zero(&mut ws.d_attn_logits, n_edges * 2);

                for (layer_idx, layer) in self.weights.gnn_stacks.iter().enumerate().rev() {
                    if use_checkpoint {
                        let ckpt = &ws.checkpoints[layer_idx];
                        mlp_norm_bwd_into(
                            self.backend,
                            self.threads,
                            &layer.node_mlp,
                            &ckpt.node_mlp,
                            &ws.d_nodes,
                            n_tot,
                            &mut ws.d_node_mlp_in,
                            &mut ws.d_norm_tmp,
                            &mut ws.mlp_scratch,
                        );
                        Self::run_edge_mlp_fwd(
                            self.backend,
                            self.threads,
                            layer,
                            &ckpt.nodes_c,
                            &ckpt.edges_in,
                            &ws.senders,
                            &ws.receivers,
                            n_tot,
                            n_edges,
                            &mut ws.p_send,
                            &mut ws.p_recv,
                            &mut ws.mlp_scratch,
                            &mut ws.updated_edges,
                            &mut ws.recompute_edge_cache,
                            true,
                        );
                    } else {
                        let fc = &ws.fast_caches[layer_idx];
                        mlp_norm_bwd_into(
                            self.backend,
                            self.threads,
                            &layer.node_mlp,
                            &fc.node_mlp,
                            &ws.d_nodes,
                            n_tot,
                            &mut ws.d_node_mlp_in,
                            &mut ws.d_norm_tmp,
                            &mut ws.mlp_scratch,
                        );
                    }

                    for i in 0..n_tot {
                        let src = &ws.d_node_mlp_in[i * 3 * d..(i + 1) * 3 * d];
                        let dn = &mut ws.d_nodes[i * d..(i + 1) * d];
                        for j in 0..d {
                            dn[j] += src[j];
                        }
                        ws.d_recv_agg[i * d..(i + 1) * d].copy_from_slice(&src[d..2 * d]);
                        ws.d_sent_agg[i * d..(i + 1) * d].copy_from_slice(&src[2 * d..3 * d]);
                    }

                    ws.d_updated_edges.copy_from_slice(&ws.d_edges);
                    let (updated_edges_ref, sig_recv_ref, sig_send_ref) = if use_checkpoint {
                        let ckpt = &ws.checkpoints[layer_idx];
                        (
                            ws.updated_edges.as_slice(),
                            ckpt.sig_recv.as_slice(),
                            ckpt.sig_send.as_slice(),
                        )
                    } else {
                        let fc = &ws.fast_caches[layer_idx];
                        (
                            fc.updated_edges.as_slice(),
                            fc.sig_recv.as_slice(),
                            fc.sig_send.as_slice(),
                        )
                    };

                    graph_ops::attention_bwd(
                        self.threads,
                        &AttnBwd {
                            senders: &ws.senders[..n_edges],
                            receivers: &ws.receivers[..n_edges],
                            cutoffs: &ws.cutoffs[..n_edges],
                            sig_recv: &sig_recv_ref[..n_edges],
                            sig_send: &sig_send_ref[..n_edges],
                            updated_edges: &updated_edges_ref[..n_edges * d],
                            d_recv_agg: &ws.d_recv_agg[..n_tot * d],
                            d_sent_agg: &ws.d_sent_agg[..n_tot * d],
                        },
                        &mut ws.d_updated_edges[..n_edges * d],
                        &mut ws.d_cutoffs[..n_edges],
                        &mut ws.d_attn_logits[..n_edges * 2],
                    );

                    sgemm_nn_beta(
                        self.backend,
                        self.threads,
                        n_edges,
                        d,
                        2,
                        &ws.d_attn_logits,
                        &layer.attn_weight,
                        &mut ws.d_edges,
                        1.0,
                    );

                    let edge_cache_ref = if use_checkpoint {
                        &ws.recompute_edge_cache
                    } else {
                        &ws.fast_caches[layer_idx].edge_mlp
                    };
                    Self::run_edge_mlp_bwd(
                        self.backend,
                        self.threads,
                        layer,
                        edge_cache_ref,
                        &ws.d_updated_edges,
                        (&ws.send_csr, &ws.recv_csr),
                        n_tot,
                        n_edges,
                        &mut ws.d_norm_tmp,
                        &mut ws.mlp_scratch,
                        &mut ws.d_hs,
                        &mut ws.d_hr,
                        &mut ws.d_edges,
                        &mut ws.d_nodes,
                    );
                }

                // Recompute encoder_edge right before its backward in Checkpoint mode!
                if use_checkpoint {
                    mlp_norm_fwd_into(
                        self.backend,
                        self.threads,
                        &self.weights.encoder_edge,
                        &ws.edge_in,
                        n_edges,
                        &mut ws.updated_edges,
                        &mut ws.mlp_scratch,
                        &mut ws.enc_edge_cache,
                        true,
                    );
                }
                mlp_norm_bwd_into(
                    self.backend,
                    self.threads,
                    &self.weights.encoder_edge,
                    &ws.enc_edge_cache,
                    &ws.d_edges,
                    n_edges,
                    &mut ws.d_edge_in,
                    &mut ws.d_norm_tmp,
                    &mut ws.mlp_scratch,
                );
            }
        }

        // Read Metal's completed gradients in place. The runner guard keeps
        // the shared buffers alive through the force and virial calculation.
        let gradients = (ws.d_edge_in.as_slice(), ws.d_cutoffs.as_slice());
        #[cfg(all(target_os = "macos", feature = "metal"))]
        let mut metal_slot;
        #[cfg(all(target_os = "macos", feature = "metal"))]
        let gradients = if use_metal && n_edges > 0 {
            metal_slot = self.metal.lock().unwrap();
            metal_slot.as_mut().unwrap().run_gnn_backward(
                &ws.d_nodes,
                n_tot,
                n_edges,
                d,
                self.memory_mode,
            )?
        } else {
            gradients
        };
        let (d_edge_in, d_cutoffs) = gradients;

        // 9. Backward through edge featurization, accumulating the per-structure
        // edge virial W_αβ = Σ_e v_α ∂E/∂v_β for periodic items.
        // Edge derivatives are independent. Only the scatter into atom forces
        // and the virial sum below must follow the original order.
        // Each unit vector is read for the last time here, so reuse its slot.
        ws.unit_vecs
            .par_iter_mut()
            .enumerate()
            .with_min_len(256)
            .for_each(|(e, grad)| {
                let dist = ws.lengths[e];
                let c = ws.cutoffs[e];
                let dc_dr = ws.d_cutoffs_dr[e];
                let b = &ws.saved_bessel[e];
                let db = &ws.saved_dbessel[e];
                let sh = &ws.saved_sh[e];
                let u = *grad;
                let df = &d_edge_in[e * 128..(e + 1) * 128];

                let mut d_c = d_cutoffs[e];
                let mut d_b = [0.0_f32; 8];
                let mut d_sh = [0.0_f32; 16];

                for k in 0..8 {
                    let bk = b[k];
                    let mut sum_m = 0.0_f32;
                    for m in 0..16 {
                        let df_km = df[k * 16 + m];
                        sum_m += df_km * sh[m];
                        d_sh[m] += df_km * (c * bk);
                    }
                    d_c += sum_m * bk;
                    d_b[k] = c * sum_m;
                }

                let mut d_dist = d_c * dc_dr;
                for k in 0..8 {
                    d_dist += d_b[k] * db[k];
                }

                let d_u = spherical_harmonics_l3_bwd(u[0], u[1], u[2], &d_sh);
                let dot_du_u = d_u[0] * u[0] + d_u[1] * u[1] + d_u[2] * u[2];
                let inv_d = 1.0 / dist;
                *grad = std::array::from_fn(|k| d_dist * u[k] + (d_u[k] - dot_du_u * u[k]) * inv_d);
            });
        let mut d_pos = vec![[0.0_f64; 3]; n_tot];
        let mut virials = zbl_virials;
        for (m, item) in items.iter().enumerate() {
            let periodic = item.cell_ang.is_some();
            for e in ws.edge_offsets[m]..ws.edge_offsets[m + 1] {
                let [dvx, dvy, dvz] = ws.unit_vecs[e].map(f64::from);
                let s = ws.senders[e];
                let r = ws.receivers[e];
                d_pos[r][0] += dvx;
                d_pos[r][1] += dvy;
                d_pos[r][2] += dvz;
                d_pos[s][0] -= dvx;
                d_pos[s][1] -= dvy;
                d_pos[s][2] -= dvz;

                if periodic {
                    let v = ws.vectors[e];
                    let dv = [dvx, dvy, dvz];
                    for (row, &v_a) in virials[m].iter_mut().zip(&v) {
                        for (w, &dv_b) in row.iter_mut().zip(&dv) {
                            *w += (v_a as f64) * dv_b;
                        }
                    }
                }
            }
        }

        let mut results = Vec::with_capacity(b_len);
        for m in 0..b_len {
            let n0 = ws.node_offsets[m];
            let n1 = ws.node_offsets[m + 1];
            let nm = n1 - n0;
            let mut forces = vec![[0.0_f64; 3]; nm];
            for local_i in 0..nm {
                let gi = n0 + local_i;
                let c_grad = coulomb_d_pos_all[m]
                    .as_ref()
                    .map(|g| g[local_i])
                    .unwrap_or([0.0; 3]);
                forces[local_i] = [
                    -d_pos[gi][0] - c_grad[0] + zbl_forces_all[m][local_i][0],
                    -d_pos[gi][1] - c_grad[1] + zbl_forces_all[m][local_i][1],
                    -d_pos[gi][2] - c_grad[2] + zbl_forces_all[m][local_i][2],
                ];
            }
            results.push(EvalOutput {
                energy_ev: interaction_energies[m] + ref_energies[m],
                interaction_energy_ev: interaction_energies[m],
                forces_ev_per_ang: forces,
                latent_charges: latent_charges_all[m].take(),
                n_edges: ws.edge_offsets[m + 1] - ws.edge_offsets[m],
                backend,
                stress_ev_per_ang3: items[m].cell_ang.map(|cell| {
                    let w = virials[m];
                    let inv_v = 1.0 / cell_volume(cell);
                    std::array::from_fn(|a| {
                        std::array::from_fn(|b| 0.5 * (w[a][b] + w[b][a]) * inv_v)
                    })
                }),
            });
        }
        Ok(results)
    }
}

#[cfg(test)]
mod pbc_tests {
    use super::*;
    use crate::catalog::find_catalog;
    use crate::weights::OrbWeights;

    #[test]
    fn periodic_bins_match_full_image_scan() {
        let mut frac = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.02, 0.0],
            [0.99, 0.98, 0.97],
            [0.125, 0.0, 0.0], // on the cubic cutoff
            [0.875, 0.0, 0.0],
            [0.0625, 0.0, 0.0], // equidistant pair across the periodic face
            [0.9375, 0.0, 0.0],
        ];
        for i in 1..=128 {
            // Scramble receiver order and wrap coordinates from outside the unit cell.
            frac.push([0.731, -0.413, 1.119].map(|k: f64| (k * f64::from(i)).rem_euclid(1.0)));
        }
        for cell in [
            [[32., 0., 0.], [0., 32., 0.], [0., 0., 32.]],
            [[16., 1., -2.], [4., 22., 3.], [2., -8., 31.]],
            [[9., 0., 0.], [0., 9., 0.], [0., 0., 9.]],
            [[9., 0., 0.], [1., 10., 0.], [0., 1., 18.]],
        ] {
            let (_, heights) = OrbModel::validate_and_invert_cell(cell).unwrap();
            let bins = PeriodicBins::new(&frac, heights, 4.).unwrap();
            for s in 0..frac.len() {
                let mut got = Vec::new();
                let mut expected = Vec::new();
                bins.neighbors(&frac, cell, s, 16., 1e-8, &mut got).unwrap();
                periodic_images(&frac, cell, [2.; 3], s, 16., 1e-8, &mut expected).unwrap();
                // Compare before truncation: unstable top-k depends on the exact
                // receiver order and f64 distances, especially for tied shells.
                assert_eq!(got, expected, "sender {s}");
            }
        }
        assert!(PeriodicBins::new(&frac, [32., 32., 7.], 4.).is_none());
        assert!(PeriodicBins::new(&frac, [32., 32., 8.], 4.).is_none());
    }

    #[test]
    fn small_cell_image_bounds_preserve_self_images_and_receiver_order() {
        let frac = [[0.; 3], [0.33, 0.8, 0.2], [0.92, 0.04, 0.99]];
        let cell = [[2., 0., 0.], [-1., 2., 0.], [0.5, -0.5, 7.]];
        let (_, heights) = OrbModel::validate_and_invert_cell(cell).unwrap();
        let reach = heights.map(|h| 4. / h + 1e-10);
        for s in 0..frac.len() {
            let mut got = Vec::new();
            let mut expected = Vec::new();
            periodic_images(&frac, cell, reach, s, 16., 1e-8, &mut got).unwrap();
            periodic_images(&frac, cell, [5.; 3], s, 16., 1e-8, &mut expected).unwrap();
            assert!(got.iter().any(|&(_, r, _)| r == s));
            assert_eq!(got, expected);
        }
    }

    #[test]
    fn periodic_bins_report_first_coincident_receiver_across_faces() {
        let mut frac = vec![[0.5; 3]; 64];
        frac[0] = [0.; 3];
        frac[1] = [1e-6, 0., 0.];
        frac[2] = [0.999999, 0., 0.];
        let cell = [[32., 0., 0.], [0., 32., 0.], [0., 0., 32.]];
        let bins = PeriodicBins::new(&frac, [32.; 3], 4.).unwrap();
        assert!(matches!(
            bins.neighbors(&frac, cell, 0, 16., 1e-8, &mut Vec::new()),
            Err(OrbError::CoincidentAtoms(0, 1, d)) if d == 32e-6
        ));
    }

    #[test]
    fn validate_and_invert_cell_handles_triclinic_and_rejects_degenerate() {
        // Triclinic / hexagonal Pt(111)-like cell
        let cell = [[5.54, 0.0, 0.0], [2.77, 4.7978, 0.0], [0.0, 0.0, 18.0]];
        let (inv, heights) = OrbModel::validate_and_invert_cell(cell).expect("valid hex cell");
        // Verify cell * inv == I
        for (i, row) in cell.iter().enumerate() {
            for j in 0..3 {
                let s: f64 = row
                    .iter()
                    .zip(&inv)
                    .map(|(&c_ik, inv_k)| c_ik * inv_k[j])
                    .sum();
                let expected = if i == j { 1.0 } else { 0.0 };
                assert!((s - expected).abs() < 1e-12);
            }
        }
        assert!((heights[0] - 4.7978).abs() < 1e-3);
        assert!((heights[1] - 4.7978).abs() < 1e-3);
        assert!((heights[2] - 18.0).abs() < 1e-9);

        // Degenerate zero-volume cell must be rejected
        let bad = [[5.0, 0.0, 0.0], [5.0, 0.0, 0.0], [0.0, 0.0, 5.0]];
        assert!(OrbModel::validate_and_invert_cell(bad).is_err());
    }

    #[test]
    fn parallel_periodic_neighbors_match_serial_rows_and_first_error() {
        let Some(path) = find_catalog("orb-v3-conservative-20-omat")
            .and_then(|entry| entry.installed_path())
            .filter(|p| p.is_file())
        else {
            return;
        };
        let weights = OrbWeights::load(&path).unwrap();
        let serial = OrbModel::new(weights.clone(), Backend::default_cpu(), 1);
        let parallel = OrbModel::new(weights, Backend::default_cpu(), 4);
        let mut one = OrbWorkspace::default();
        let mut many = OrbWorkspace::default();
        let mut pos: Vec<_> = (0..128)
            .map(|i| [i % 4, i / 4 % 4, i / 16].map(|x| x as f64 * 1.5))
            .collect();
        let numbers = [14; 128];
        // Exercise small-cell images, spatial bins, ties, and workspace reuse.
        for (n, side) in [(64, 6.), (128, 16.), (65, 13.)] {
            let batch = [BatchItem {
                atomic_numbers: &numbers[..n],
                positions_ang: &pos[..n],
                total_charge: 0.,
                spin_multiplicity: 1.,
                cell_ang: Some([[side, 0., 0.], [0., side, 0.], [0., 0., side]]),
            }];
            serial.build_graph_batch(&batch, &mut one).unwrap();
            parallel
                .pool
                .install(|| parallel.build_graph_batch(&batch, &mut many))
                .unwrap();
            assert_eq!(one.senders, many.senders);
            assert_eq!(one.receivers, many.receivers);
            assert_eq!(one.vectors, many.vectors);
            assert_eq!(one.lengths, many.lengths);
        }
        pos[60] = pos[3];
        pos[99] = pos[45];
        let cell = [[16., 0., 0.], [0., 16., 0.], [0., 0., 16.]];
        assert!(matches!(
            parallel.evaluate_periodic(&numbers, &pos, cell, 0., 1.),
            Err(OrbError::CoincidentAtoms(3, 60, _))
        ));
    }

    #[test]
    fn periodic_shell_rechecks_distances_order_and_shape() {
        let Some(path) = find_catalog("orb-v3-conservative-20-omat")
            .and_then(|entry| entry.installed_path())
            .filter(|p| p.is_file())
        else {
            return;
        };
        let weights = OrbWeights::load(&path).unwrap();
        let serial = OrbModel::new(weights.clone(), Backend::default_cpu(), 1);
        let cached = OrbModel::new(weights, Backend::default_cpu(), 4);
        let mut fresh = OrbWorkspace::default();
        let mut warm = OrbWorkspace::default();
        let mut cell = [[18., 0., 0.], [2., 17., 0.], [-1., 2., 16.]];
        let mut pos: Vec<_> = (0..216)
            .map(|i| [i % 6, (i / 6) % 6, i / 36].map(|v| v as f64 * 2.75))
            .collect();
        // Negative coordinate crosses the periodic face. A receiver just
        // outside cutoff moves into range. Many equal-distance shells reorder.
        pos[2][0] = 6.1;
        for (step, displacement) in [0., -0.15, -0.29, -0.45, -0.46, -0.5]
            .into_iter()
            .enumerate()
        {
            pos[0][0] = displacement;
            pos[2][0] = 6.1 + displacement;
            if step == 2 {
                pos[15][0] += 2.0 * cell[0][0];
            }
            pos[4][1] = -displacement * 0.5;
            if step == 4 {
                cell[1][0] += 0.1;
            }
            let n = if step == 5 { 215 } else { 216 };
            let numbers = [14; 216];
            let batch = [BatchItem {
                atomic_numbers: &numbers[..n],
                positions_ang: &pos[..n],
                total_charge: 0.,
                spin_multiplicity: 1.,
                cell_ang: Some(cell),
            }];
            serial.build_graph_batch(&batch, &mut fresh).unwrap();
            let old = warm.shell.as_ref().map(|v| v.reference.clone());
            let previous_order = warm.receivers.clone();
            cached
                .pool
                .install(|| cached.build_graph_batch(&batch, &mut warm))
                .unwrap();
            if cached.threads > 1 {
                let current = &warm.shell.as_ref().unwrap().reference;
                assert_eq!(old.as_ref() == Some(current), matches!(step, 1 | 2));
            }
            if step == 1 {
                assert_ne!(warm.receivers, previous_order);
            }
            assert_eq!(warm.senders, fresh.senders);
            assert_eq!(warm.receivers, fresh.receivers);
            assert_eq!(warm.vectors, fresh.vectors);
            assert_eq!(warm.lengths, fresh.lengths);
        }
    }

    #[test]
    fn orb_v3_omat_pbc_invariance_fd_forces_and_gpu_parity() {
        let Some(entry) = find_catalog("orb-v3-conservative-20-omat") else {
            return;
        };
        let Some(path) = entry.installed_path() else {
            return;
        };
        if !path.is_file() {
            return;
        }
        let weights = OrbWeights::load(&path).expect("load orb-v3-omat weights");
        let cpu_model =
            OrbModel::from_device(weights.clone(), ComputeDevice::Cpu, 2, MemoryMode::Fast);
        let gpu_model = OrbModel::from_device(weights, ComputeDevice::Gpu, 2, MemoryMode::Fast);

        // Displaced cubic CsPbI3 perovskite unit cell (a = 6.29 Å, 5 atoms)
        let a = 6.29;
        let cell = [[a, 0.0, 0.0], [0.0, a, 0.0], [0.0, 0.0, a]];
        let numbers = [55u8, 82, 53, 53, 53];
        let pos = [
            [0.05, 0.02, -0.03],
            [a * 0.5 + 0.08, a * 0.5 - 0.04, a * 0.5 + 0.02],
            [a * 0.5, a * 0.5, 0.03],
            [a * 0.5, 0.02, a * 0.5],
            [0.04, a * 0.5, a * 0.5],
        ];

        let out_cpu = cpu_model
            .evaluate_periodic(&numbers, &pos, cell, 0.0, 1.0)
            .expect("CPU PBC eval");
        assert!(out_cpu.energy_ev.is_finite());
        assert!(out_cpu.n_edges > 0);

        // Simulate a wgpu-capable Auto session with a small isolated graph.
        // No GPU initialization is required to exercise its CPU route.
        #[cfg(feature = "wgpu")]
        {
            let mut auto = OrbModel::new(cpu_model.weights.clone(), Backend::WgpuFp32, 2);
            auto.auto_route_small_cpu = true;
            let small = auto.evaluate(&numbers, &pos, 0.0, 1.0).unwrap();
            assert!(small.n_edges < 64);
            assert_eq!(small.backend, Backend::default_cpu());
            assert!(auto.active_backend().is_gpu());
        }

        // 1. Periodic lattice-shift invariance: shifting Pb by (+a, -a, +2a) must keep E and F identical
        let mut shifted = pos;
        shifted[1][0] += a;
        shifted[1][1] -= a;
        shifted[1][2] += 2.0 * a;
        let out_shifted = cpu_model
            .evaluate_periodic(&numbers, &shifted, cell, 0.0, 1.0)
            .expect("shifted PBC eval");
        assert!(
            (out_cpu.energy_ev - out_shifted.energy_ev).abs() < 1e-5,
            "energy shift mismatch: {} vs {}",
            out_cpu.energy_ev,
            out_shifted.energy_ev
        );
        for (f1, f2) in out_cpu
            .forces_ev_per_ang
            .iter()
            .zip(&out_shifted.forces_ev_per_ang)
        {
            for k in 0..3 {
                assert!(
                    (f1[k] - f2[k]).abs() < 1e-5,
                    "force shift mismatch: {f1:?} vs {f2:?}"
                );
            }
        }

        // 2. Net force conservation (sum of conservative periodic forces == 0)
        let mut net_f = [0.0; 3];
        for f in &out_cpu.forces_ev_per_ang {
            net_f[0] += f[0];
            net_f[1] += f[1];
            net_f[2] += f[2];
        }
        assert!(
            net_f[0].abs() < 1e-4 && net_f[1].abs() < 1e-4 && net_f[2].abs() < 1e-4,
            "non-zero net force: {net_f:?}"
        );

        // 3. Analytical vs central finite-difference force on Pb atom along x
        let h = 1e-3;
        let mut p_plus = pos;
        let mut p_minus = pos;
        p_plus[1][0] += h;
        p_minus[1][0] -= h;
        let e_plus = cpu_model
            .evaluate_periodic_energy_only(&numbers, &p_plus, cell, 0.0, 1.0)
            .expect("FD +h")
            .energy_ev;
        let e_minus = cpu_model
            .evaluate_periodic_energy_only(&numbers, &p_minus, cell, 0.0, 1.0)
            .expect("FD -h")
            .energy_ev;
        let f_fd = -(e_plus - e_minus) / (2.0 * h);
        let f_an = out_cpu.forces_ev_per_ang[1][0];
        assert!(
            (f_an - f_fd).abs() < 5e-3,
            "PBC analytical force {f_an:.6} != FD force {f_fd:.6}"
        );

        // 4. GPU vs CPU parity (if Metal/wgpu active)
        if !gpu_model.active_backend().is_gpu() {
            eprintln!("skipping GPU parity: no GPU available");
            return;
        }
        let out_gpu = gpu_model
            .evaluate_periodic(&numbers, &pos, cell, 0.0, 1.0)
            .expect("GPU PBC eval");
        assert!(out_gpu.backend.is_gpu());
        // A runtime fallback after a Metal frame must reconstruct the full
        // 128 features per edge, even when all atom and edge counts match.
        gpu_model.runtime_force_cpu.store(true, Ordering::Relaxed);
        let fallback = gpu_model
            .evaluate_periodic(&numbers, &pos, cell, 0., 1.)
            .unwrap();
        assert_eq!(fallback.backend, out_cpu.backend);
        assert_eq!(fallback.energy_ev, out_cpu.energy_ev);
        assert_eq!(fallback.forces_ev_per_ang, out_cpu.forces_ev_per_ang);
        assert_eq!(fallback.stress_ev_per_ang3, out_cpu.stress_ev_per_ang3);
        assert!(
            (out_cpu.energy_ev - out_gpu.energy_ev).abs() < 1e-3,
            "GPU vs CPU PBC energy mismatch: {} vs {}",
            out_cpu.energy_ev,
            out_gpu.energy_ev
        );
        for (fc, fg) in out_cpu
            .forces_ev_per_ang
            .iter()
            .zip(&out_gpu.forces_ev_per_ang)
        {
            for k in 0..3 {
                assert!(
                    (fc[k] - fg[k]).abs() < 2e-3,
                    "GPU vs CPU PBC force mismatch: {fc:?} vs {fg:?}"
                );
            }
        }
    }

    #[test]
    fn orb_v3_omat_pbc_analytical_stress_matches_finite_difference_strain() {
        let Some(entry) = find_catalog("orb-v3-conservative-20-omat") else {
            return;
        };
        let Some(path) = entry.installed_path().filter(|p| p.is_file()) else {
            return;
        };
        let weights = OrbWeights::load(&path).expect("load orb-v3-omat weights");
        let cpu = OrbModel::from_device(weights.clone(), ComputeDevice::Cpu, 2, MemoryMode::Fast);
        let gpu = OrbModel::from_device(weights, ComputeDevice::Gpu, 2, MemoryMode::Fast);

        // Displaced CsPbI3 perovskite in fractional coordinates (ties broken so the
        // k-nearest-neighbour graph is stable under ±1e-4 strain).
        let numbers = [55u8, 82, 53, 53, 53];
        let frac = [
            [0.008, 0.003, -0.005],
            [0.513, 0.494, 0.503],
            [0.5, 0.502, 0.006],
            [0.497, 0.004, 0.5],
            [0.007, 0.5, 0.493],
        ];
        let a = 6.05; // compressed from ~6.4 Å, so the cell is under clear pressure
        let cubic = [[a, 0.0, 0.0], [0.0, a, 0.0], [0.0, 0.0, a]];
        let triclinic = [[6.3, 0.0, 0.0], [0.85, 6.2, 0.0], [0.45, -0.38, 6.4]];
        let cart = |cell: [[f64; 3]; 3]| -> Vec<[f64; 3]> {
            frac.iter()
                .map(|f| std::array::from_fn(|b| (0..3).map(|k| f[k] * cell[k][b]).sum()))
                .collect()
        };
        // Row-vector homogeneous deformation x' = x (I + D).
        let deform = |rows: &[[f64; 3]], d: [[f64; 3]; 3]| -> Vec<[f64; 3]> {
            rows.iter()
                .map(|x| {
                    std::array::from_fn(|b| x[b] + (0..3).map(|k| x[k] * d[k][b]).sum::<f64>())
                })
                .collect()
        };

        let eps = 1e-4;
        for (label, cell) in [("cubic", cubic), ("triclinic", triclinic)] {
            let pos = cart(cell);
            let out = cpu
                .evaluate_periodic(&numbers, &pos, cell, 0.0, 1.0)
                .expect("PBC eval");
            let stress = out.stress_ev_per_ang3.expect("periodic stress");
            let volume = cell_volume(cell);
            for (i, j) in [(0, 0), (1, 1), (2, 2), (1, 2), (0, 2), (0, 1)] {
                let energy = |sign: f64| {
                    let mut d = [[0.0; 3]; 3];
                    if i == j {
                        d[i][i] = sign * eps;
                    } else {
                        d[i][j] = sign * 0.5 * eps;
                        d[j][i] = sign * 0.5 * eps;
                    }
                    let strained: [[f64; 3]; 3] =
                        deform(&cell, d).try_into().expect("3 lattice rows");
                    cpu.evaluate_periodic_energy_only(
                        &numbers,
                        &deform(&pos, d),
                        strained,
                        0.0,
                        1.0,
                    )
                    .expect("strained eval")
                    .energy_ev
                };
                let fd = (energy(1.0) - energy(-1.0)) / (2.0 * eps * volume);
                assert!(
                    (stress[i][j] - fd).abs() < 2e-4,
                    "{label} σ[{i}][{j}] analytical {:.6} vs FD {fd:.6} eV/Å³",
                    stress[i][j]
                );
            }
            if label == "cubic" {
                let p = out.pressure_gpa().expect("pressure");
                assert!(
                    p > 0.5,
                    "compressed CsPbI3 should be under pressure, got {p} GPa"
                );
            }

            // Molecular evaluations and energy-only evaluations carry no stress.
            assert!(
                cpu.evaluate_periodic_energy_only(&numbers, &pos, cell, 0.0, 1.0)
                    .unwrap()
                    .stress_ev_per_ang3
                    .is_none()
            );

            if !gpu.active_backend().is_gpu() {
                eprintln!("skipping GPU stress parity: no GPU available");
                continue;
            }
            let gpu_eval = gpu
                .evaluate_periodic(&numbers, &pos, cell, 0.0, 1.0)
                .expect("GPU PBC eval");
            assert!(gpu_eval.backend.is_gpu());
            let gpu_stress = gpu_eval.stress_ev_per_ang3.expect("GPU periodic stress");
            for (rc, rg) in stress.iter().zip(&gpu_stress) {
                for (c, g) in rc.iter().zip(rg) {
                    assert!((c - g).abs() < 1e-3, "{label} GPU vs CPU stress {c} vs {g}");
                }
            }
        }
    }

    #[test]
    fn orbmol_v2_rejects_periodic_boundary_conditions() {
        let Some(entry) = find_catalog("orbmol-v2-fp16") else {
            return;
        };
        let Some(path) = entry.installed_path() else {
            return;
        };
        if !path.is_file() {
            return;
        }
        let weights = OrbWeights::load(&path).expect("load orbmol-v2 weights");
        let model = OrbModel::from_device(weights, ComputeDevice::Cpu, 1, MemoryMode::Fast);
        let cell = [[6.0, 0.0, 0.0], [0.0, 6.0, 0.0], [0.0, 0.0, 6.0]];
        let err = model
            .evaluate_periodic(&[6, 1], &[[0.0, 0.0, 0.0], [1.1, 0.0, 0.0]], cell, 0.0, 1.0)
            .unwrap_err();
        assert!(matches!(err, OrbError::UnsupportedDomain(_)));
    }

    #[test]
    fn orb_v3_omat_optimizes_pt111_co_slab_with_frozen_bottom_layer() {
        let Some(entry) = find_catalog("orb-v3-conservative-20-omat") else {
            return;
        };
        let Some(path) = entry.installed_path() else {
            return;
        };
        if !path.is_file() {
            return;
        }
        let weights = OrbWeights::load(&path).expect("load orb-v3-omat weights");
        let model = OrbModel::from_device(weights, ComputeDevice::Auto, 2, MemoryMode::Fast);

        // Exact Pt(111) 2x2x3 slab + top *CO geometry from Studio3D preset (γ = 120°, 4 bottom Pt frozen)
        let d_nn = 2.775;
        let a = 2.0 * d_nn;
        let b_x = -0.5 * a;
        let b_y = 0.5 * 3.0_f64.sqrt() * a;
        let c_z = 18.0;
        let cell = [[a, 0.0, 0.0], [b_x, b_y, 0.0], [0.0, 0.0, c_z]];
        let d_layer = d_nn * (2.0_f64 / 3.0).sqrt();
        let z0 = 2.0;
        let mut numbers = Vec::new();
        let mut pos_ang = Vec::new();
        let shifts = [(0.0, 0.0), (1.0 / 3.0, 1.0 / 6.0), (2.0 / 3.0, 1.0 / 3.0)];
        for (layer, &(su, sv)) in shifts.iter().enumerate() {
            let z = z0 + (layer as f64) * d_layer;
            for iu in 0..2 {
                for iv in 0..2 {
                    let u = (su + (iu as f64) * 0.5).rem_euclid(1.0);
                    let v = (sv + (iv as f64) * 0.5).rem_euclid(1.0);
                    numbers.push(78u8);
                    pos_ang.push([u * a + v * b_x, v * b_y, z]);
                }
            }
        }
        // Top *CO on atom 8 (exact Studio3D preset placement)
        let top_pt = pos_ang[8];
        numbers.push(6u8);
        pos_ang.push([top_pt[0] + 0.04, top_pt[1], top_pt[2] + 1.91]);
        numbers.push(8u8);
        pos_ang.push([top_pt[0] + 0.07, top_pt[1], top_pt[2] + 3.10]);

        let mut pot = crate::potential::OrbPotential::new(&model, numbers.clone(), 0.0, 1.0);
        pot.cell_ang = Some(cell);
        let pos_bohr: Vec<f64> = pos_ang
            .iter()
            .flatten()
            .map(|x| x / reshiki_optimize::ANGSTROM_PER_BOHR)
            .collect();

        let opts = reshiki_optimize::Options {
            method: reshiki_optimize::Method::AncRfo,
            fixed_atoms: vec![0, 1, 2, 3],
            periodic: true,
            max_steps: 40,
            ..Default::default()
        };
        let out = reshiki_optimize::optimize(&mut pot, &numbers, &pos_bohr, &opts, |_| {
            std::ops::ControlFlow::Continue(())
        });
        assert!(
            matches!(
                out.status,
                reshiki_optimize::Status::Converged | reshiki_optimize::Status::MaxSteps
            ),
            "Pt(111)+CO optimization failed: {:?}",
            out.status
        );
        assert!(out.energy <= out.energies[0] + 1e-6);
    }
}

/// Pure central-difference Hessian and COM-referenced dipole-derivative assembler.
/// Shared by `OrbModel::hessian_with_dipole_derivatives_batched` and weights-free unit tests.
fn central_diff_hessian_and_dipole_batched<F>(
    positions_ang: &[[f64; 3]],
    masses_amu: &[f64],
    step_ang: f64,
    batch_size: usize,
    mut eval_batch: F,
) -> Result<HessianOutput, OrbError>
where
    F: FnMut(&[Vec<[f64; 3]>]) -> Result<Vec<EvalOutput>, OrbError>,
{
    let n = positions_ang.len();
    let dim = 3 * n;
    // Ensure chunk_pairs >= 1 so each chunk contains complete (+/-) column pairs.
    let pairs_per_chunk = (batch_size / 2).max(1);
    let mut hess = vec![0.0_f64; dim * dim];
    let mut dipole_derivs: Option<Vec<[f64; 3]>> = Some(vec![[0.0_f64; 3]; dim]);
    let inv_2h = 1.0 / (2.0 * step_ang);

    let mut chunk_pos: Vec<Vec<[f64; 3]>> = Vec::with_capacity(pairs_per_chunk * 2);
    let mut backends = Vec::new();
    let mut col = 0usize;
    while col < dim {
        let end_col = (col + pairs_per_chunk).min(dim);
        chunk_pos.clear();
        for j in col..end_col {
            let atom = j / 3;
            let coord = j % 3;
            let mut p_plus = positions_ang.to_vec();
            p_plus[atom][coord] += step_ang;
            let mut p_minus = positions_ang.to_vec();
            p_minus[atom][coord] -= step_ang;
            chunk_pos.push(p_plus);
            chunk_pos.push(p_minus);
        }
        let outs = eval_batch(&chunk_pos)?;
        // All geometries in a batch share one graph execution.
        if !backends.contains(&outs[0].backend) {
            backends.push(outs[0].backend);
        }
        for (k, j) in (col..end_col).enumerate() {
            let f_plus = &outs[2 * k].forces_ev_per_ang;
            let f_minus = &outs[2 * k + 1].forces_ev_per_ang;
            for a in 0..n {
                for c in 0..3 {
                    let i = 3 * a + c;
                    let val = -(f_plus[a][c] - f_minus[a][c]) * inv_2h;
                    if !val.is_finite() {
                        return Err(OrbError::NonFiniteInput("non-finite Hessian entry"));
                    }
                    hess[i * dim + j] = val;
                }
            }
            if let Some(d_mu) = dipole_derivs.as_mut() {
                if let (Some(q_plus), Some(q_minus)) = (
                    outs[2 * k].latent_charges.as_deref(),
                    outs[2 * k + 1].latent_charges.as_deref(),
                ) {
                    let mu_plus = latent_dipole_e_ang(&chunk_pos[2 * k], q_plus, masses_amu);
                    let mu_minus = latent_dipole_e_ang(&chunk_pos[2 * k + 1], q_minus, masses_amu);
                    let d = [
                        (mu_plus[0] - mu_minus[0]) * inv_2h,
                        (mu_plus[1] - mu_minus[1]) * inv_2h,
                        (mu_plus[2] - mu_minus[2]) * inv_2h,
                    ];
                    if d.iter().all(|v| v.is_finite()) {
                        d_mu[j] = d;
                    } else {
                        dipole_derivs = None;
                    }
                } else {
                    dipole_derivs = None;
                }
            }
        }
        col = end_col;
    }

    // Symmetrize
    for i in 0..dim {
        for j in (i + 1)..dim {
            let avg = 0.5 * (hess[i * dim + j] + hess[j * dim + i]);
            hess[i * dim + j] = avg;
            hess[j * dim + i] = avg;
        }
    }
    Ok(HessianOutput {
        backends,
        hessian_ev_per_ang2: hess,
        dipole_derivatives_e: dipole_derivs,
    })
}

#[cfg(test)]
mod dipole_fd_tests {
    use super::*;

    fn synthetic_ion_eval(pos: &[[f64; 3]], with_charges: bool) -> EvalOutput {
        // Harmonic spring between atoms 0 and 1 along x (k = 10 eV/Å²), atom 2 harmonic to origin.
        let dx = pos[1][0] - pos[0][0];
        let f0x = 10.0 * dx;
        let f1x = -10.0 * dx;
        let forces = vec![
            [f0x, 0.0, 0.0],
            [f1x, 0.0, 0.0],
            [-4.0 * pos[2][0], -2.0 * pos[2][1], -6.0 * pos[2][2]],
        ];
        // Charged ion (Q_tot = +1.0 e) with geometry-dependent charge transfer along (r1x - r0x).
        // q0 + q1 + q2 = 0.65 - 0.15 + 0.50 = +1.00 e (invariant under shift).
        let transfer = 0.2_f64 * dx;
        let charges = with_charges.then(|| {
            vec![
                (0.65 + transfer) as f32,
                (-0.15 - transfer) as f32,
                0.50_f32,
            ]
        });
        EvalOutput {
            energy_ev: 0.0,
            interaction_energy_ev: 0.0,
            forces_ev_per_ang: forces,
            latent_charges: charges,
            n_edges: 0,
            backend: Backend::Faer,
            stress_ev_per_ang3: None,
        }
    }

    #[test]
    fn translated_charged_ion_dipole_and_derivatives_match_analytic() {
        let base_pos = [[0.0_f64, 0.1, -0.2], [1.2, -0.3, 0.4], [-0.5, 0.8, 0.7]];
        let shift = [17.3_f64, -9.4, 4.2];
        let shifted_pos: Vec<[f64; 3]> = base_pos
            .iter()
            .map(|p| [p[0] + shift[0], p[1] + shift[1], p[2] + shift[2]])
            .collect();
        // Distinct unequal masses (e.g. H, D, O) so COM recoil is nontrivial.
        let masses = [1.007_825_f64, 2.014_102, 15.994_915];
        let total_mass: f64 = masses.iter().sum();

        let base_eval = synthetic_ion_eval(&base_pos, true);
        let shifted_eval = synthetic_ion_eval(&shifted_pos, true);
        let q0 = base_eval.latent_charges.as_deref().unwrap();
        let q_shifted = shifted_eval.latent_charges.as_deref().unwrap();

        // 1. Scalar COM-referenced dipole is translation-invariant and depends on isotope masses.
        let dip_base = latent_dipole_e_bohr(&base_pos, q0, &masses);
        let dip_shifted = latent_dipole_e_bohr(&shifted_pos, q_shifted, &masses);
        for c in 0..3 {
            assert!(
                (dip_base[c] - dip_shifted[c]).abs() < 1e-6,
                "COM dipole must be translation-invariant on axis {c}: base={} shifted={}",
                dip_base[c],
                dip_shifted[c]
            );
        }
        let heavier_h_masses = [2.014_102_f64, 2.014_102, 15.994_915];
        let dip_iso = latent_dipole_e_bohr(&base_pos, q0, &heavier_h_masses);
        assert!(
            (dip_base[0] - dip_iso[0]).abs() > 1e-3,
            "charged ion COM dipole should reflect explicit isotope masses"
        );

        // 2. Finite-difference Hessian and dipole derivatives across small chunk boundaries.
        let out_base =
            central_diff_hessian_and_dipole_batched(&base_pos, &masses, 5e-3, 2, |chunk| {
                Ok(chunk.iter().map(|p| synthetic_ion_eval(p, true)).collect())
            })
            .unwrap();
        let out_shifted =
            central_diff_hessian_and_dipole_batched(&shifted_pos, &masses, 5e-3, 16, |chunk| {
                Ok(chunk.iter().map(|p| synthetic_ion_eval(p, true)).collect())
            })
            .unwrap();

        let d_base = out_base.dipole_derivatives_e.as_ref().unwrap();
        let d_shifted = out_shifted.dipole_derivatives_e.as_ref().unwrap();
        assert_eq!(d_base.len(), 9);

        // Translation invariance of dipole derivatives for a charged ion.
        for j in 0..9 {
            for c in 0..3 {
                assert!(
                    (d_base[j][c] - d_shifted[j][c]).abs() < 1e-4,
                    "dipole derivative [{j}][{c}] must be translation-invariant: {} vs {}",
                    d_base[j][c],
                    d_shifted[j][c]
                );
            }
        }

        // Exact analytic derivative:
        //   μ_b = Σ_k q_k (r_{kb} - R_COM,b)
        //   ∂μ_b / ∂r_{ia} = (q_i - Q_tot * m_i / M) δ_{ab} + Σ_k (∂q_k / ∂r_{ia}) (r_{kb} - R_COM,b)
        let mut com = [0.0_f64; 3];
        for (p, &m) in base_pos.iter().zip(&masses) {
            for c in 0..3 {
                com[c] += m * p[c] / total_mass;
            }
        }
        let q_tot: f64 = q0.iter().map(|&q| f64::from(q)).sum();
        let dq_dr0x = [-0.2_f64, 0.2, 0.0];
        let dq_dr1x = [0.2_f64, -0.2, 0.0];
        for i in 0..3 {
            let q_i = f64::from(q0[i]);
            let static_diag = q_i - q_tot * masses[i] / total_mass;
            for a in 0..3 {
                let j = 3 * i + a;
                let dq: [f64; 3] = match (i, a) {
                    (0, 0) => dq_dr0x,
                    (1, 0) => dq_dr1x,
                    _ => [0.0, 0.0, 0.0],
                };
                for b in 0..3 {
                    let mut expected = if a == b { static_diag } else { 0.0 };
                    for k in 0..3 {
                        expected += dq[k] * (base_pos[k][b] - com[b]);
                    }
                    assert!(
                        (d_base[j][b] - expected).abs() < 5e-4,
                        "dmu/dr[{i}][{a}] comp {b}: got {} expected {}",
                        d_base[j][b],
                        expected
                    );
                }
            }
        }

        // Also check Hessian entries for the spring between atoms 0 and 1.
        assert!((out_base.hessian_ev_per_ang2[0] - 10.0).abs() < 1e-6);
        assert!((out_base.hessian_ev_per_ang2[3] + 10.0).abs() < 1e-6);
        assert!((out_base.hessian_ev_per_ang2[3 * 9 + 3] - 10.0).abs() < 1e-6);
    }

    #[test]
    fn missing_latent_charges_yields_none_dipole_derivatives() {
        let pos = [[0.0_f64, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let masses = [1.0_f64, 12.0, 16.0];
        let out = central_diff_hessian_and_dipole_batched(&pos, &masses, 5e-3, 4, |chunk| {
            Ok(chunk.iter().map(|p| synthetic_ion_eval(p, false)).collect())
        })
        .unwrap();
        assert!(out.dipole_derivatives_e.is_none());
    }
}
