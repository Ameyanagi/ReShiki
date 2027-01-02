//! Native OrbMol / Orb-v3 MLIP worker session with optional single-point xTB
//! electronic properties (orbitals, Wiberg–Mayer bond orders, dipole, Mulliken charges)
//! while strictly preserving MLIP energies, gradients, Hessians, and frequencies.

use std::collections::BTreeMap;
use std::time::Instant;

use reshiki_mlip::{
    ComputeDevice, MemoryMode, OrbError, OrbModel, OrbWeights, latent_dipole_e_bohr,
    vibrational::{ThermoParams, analyze_hessian_with_dipole, standard_atomic_mass},
};
use reshiki_qcdata::{
    ANGSTROM_PER_BOHR, AtomicCharges, Beta, ChargeScheme, HARTREE_TO_EV, MlipSettings,
};

#[cfg(not(feature = "engine"))]
use crate::protocol::Hello;
#[cfg(feature = "engine")]
use crate::protocol::OrbitalOutput;
use crate::protocol::{
    self, ArrayHeader, ArrayName, Compute, Computed, ErrorKind, Method, MlipDevice, Open, Opened,
    ResponseError, SessionSettings, Units, VibrationsReport,
};

#[cfg(not(feature = "engine"))]
pub(crate) fn hello_only_mlip() -> Hello {
    Hello {
        protocol: protocol::VERSION,
        engine: Some(protocol::mlip_engine_info()),
        methods: vec![Method::Mlip],
        max_atoms: protocol::MAX_ATOMS,
        max_hessian_atoms: protocol::MAX_HESSIAN_ATOMS,
    }
}

pub(crate) struct MlipSession {
    model: OrbModel,
    model_key: ModelKey,
    // Protocol numerics identify the Open. Backend provenance describes actual work since then.
    numerics: String,
    used_backends: Vec<reshiki_mlip::Backend>,
    open: Open,
    positions_ang: Vec<[f64; 3]>,
    cell_ang: Option<[[f64; 3]; 3]>,
    basis_functions: Option<u32>,
    settings: SessionSettings,
    uhf: u32,
}

/// What a loaded model was built from; a re-open with an equal key reuses it.
#[derive(Clone, PartialEq, Eq)]
struct ModelKey {
    weights_path: String,
    /// Length and modification time of the checkpoint, so a replaced file reloads.
    file_stamp: Option<(u64, std::time::SystemTime)>,
    device: MlipDevice,
    low_memory: bool,
    threads: u32,
}

impl ModelKey {
    fn new(cfg: &protocol::MlipOpen, threads: u32) -> Self {
        let file_stamp = std::fs::metadata(&cfg.weights_path)
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)));
        Self {
            weights_path: cfg.weights_path.clone(),
            file_stamp,
            device: cfg.device,
            low_memory: cfg.low_memory,
            threads,
        }
    }
}

fn map_device(d: MlipDevice) -> ComputeDevice {
    match d {
        MlipDevice::Auto => ComputeDevice::Auto,
        MlipDevice::Gpu => ComputeDevice::Gpu,
        MlipDevice::Cpu => ComputeDevice::Cpu,
    }
}

/// Choose an even number of displaced geometries from the radius-graph edge count.
/// Metal targets 6,000 edges with a minimum batch of 16. Other GPUs use 16
/// geometries, while CPU backends target 2,000 edges to keep activations in cache.
fn hessian_batch_size(backend: reshiki_mlip::Backend, n_edges: usize) -> usize {
    let target = if backend.is_metal() {
        (6_000 / n_edges.max(1)).clamp(16, 64)
    } else if backend.is_gpu() {
        16
    } else {
        (2_000 / n_edges.max(1)).clamp(2, 16)
    };
    // Keep even so each chunk contains complete (+/-) displacement pairs.
    (target / 2).max(1) * 2
}

fn to_angstrom(positions: Vec<[f64; 3]>, units: Units) -> Result<Vec<[f64; 3]>, ResponseError> {
    let mut out = positions;
    if units == Units::Bohr {
        for coord in out.iter_mut().flatten() {
            *coord *= ANGSTROM_PER_BOHR;
            if !coord.is_finite() {
                return Err(ResponseError::new(
                    ErrorKind::Input,
                    "position is out of range in angstrom",
                ));
            }
        }
    }
    Ok(out)
}

fn orb_error(err: OrbError) -> ResponseError {
    let kind = match &err {
        OrbError::UnsupportedAtomicNumber(_) => ErrorKind::UnsupportedElement,
        OrbError::UnsupportedDomain(_) | OrbError::UnsupportedPrecisionForHessian => {
            ErrorKind::Unsupported
        }
        OrbError::EmptySystem | OrbError::LengthMismatch(_, _) | OrbError::NonFiniteInput(_) => {
            ErrorKind::Input
        }
        OrbError::CoincidentAtoms(_, _, _) => ErrorKind::Numerical,
        OrbError::Metal(_) | OrbError::Gpu(_) => ErrorKind::Unavailable,
    };
    ResponseError::new(kind, err.to_string())
}

impl MlipSession {
    /// Open a molecule. `previous` is the worker's earlier MLIP session, whose model is
    /// reused when it was built from the same checkpoint file, device and threads.
    pub(crate) fn open(
        open: Open,
        heap_bytes: usize,
        previous: Option<Self>,
    ) -> Result<(Self, Opened), ResponseError> {
        open.admit(None, None, protocol::MAX_ATOMS)?;
        reshiki_process_heap::begin(heap_bytes);
        let mlip_cfg = open.mlip.as_ref().ok_or_else(|| {
            ResponseError::new(
                ErrorKind::Input,
                "ML Potential session requires mlip config",
            )
        })?;

        let model_key = ModelKey::new(mlip_cfg, open.threads);
        let reused = previous
            .filter(|p| p.model_key.file_stamp.is_some() && p.model_key == model_key)
            .map(|p| p.model);
        let model = match reused {
            Some(model) => model,
            None => {
                let weights = OrbWeights::load(&mlip_cfg.weights_path).map_err(|e| {
                    ResponseError::new(
                        ErrorKind::Unavailable,
                        format!(
                            "failed to load MLIP weights `{}`: {e}",
                            mlip_cfg.weights_path
                        ),
                    )
                })?;
                let memory_mode = if mlip_cfg.low_memory {
                    MemoryMode::Checkpoint
                } else {
                    MemoryMode::Fast
                };
                OrbModel::from_device(
                    weights,
                    map_device(mlip_cfg.device),
                    open.threads.max(1) as usize,
                    memory_mode,
                )
            }
        };
        if let Some(expected_sha) = mlip_cfg.weights_sha256.as_deref()
            && !model.weights.sha256.eq_ignore_ascii_case(expected_sha)
        {
            return Err(ResponseError::new(
                ErrorKind::Unavailable,
                format!(
                    "MLIP checkpoint SHA-256 mismatch for `{}` (expected {expected_sha}, got {})",
                    mlip_cfg.weights_path, model.weights.sha256
                ),
            ));
        }
        if !model.weights.config.conservative {
            return Err(ResponseError::new(
                ErrorKind::Unsupported,
                "direct (non-conservative) MLIP checkpoints are not supported for ReShiki calculations",
            ));
        }

        let electrons: i64 =
            open.numbers.iter().copied().map(i64::from).sum::<i64>() - i64::from(open.charge);
        if electrons < 0 {
            return Err(ResponseError::new(
                ErrorKind::Input,
                "charge leaves a negative electron count",
            ));
        }
        let uhf = open.uhf.unwrap_or((electrons as u32) % 2);
        if i64::from(uhf) > electrons || (i64::from(uhf) % 2) != (electrons % 2) {
            return Err(ResponseError::new(
                ErrorKind::Input,
                "unpaired electrons must match electron parity and cannot exceed total electrons",
            ));
        }

        model
            .validate_electronic_state(&open.numbers, open.charge as f32, (uhf + 1) as f32)
            .map_err(orb_error)?;
        let cell_ang = mlip_cfg.cell_ang;
        if cell_ang.is_some() && model.weights.energy_head.charge_conditioned {
            return Err(ResponseError::new(
                ErrorKind::Unsupported,
                format!(
                    "{} is a molecular MLIP (non-periodic direct Coulomb) and does not support periodic boundary conditions; switch to Orb-v3 OMat",
                    mlip_cfg.model_name
                ),
            ));
        }

        let positions_ang = to_angstrom(open.positions.clone(), open.units)?;

        #[cfg(feature = "engine")]
        let basis_functions = if let Some(ep) = mlip_cfg.electronic_properties {
            let driver_m = match ep {
                reshiki_qcdata::XtbMethod::GXtb => axtb_driver::Method::GxtbV2_0_1,
                _ => axtb_driver::Method::Gfn2,
            };
            let nums: Vec<usize> = open.numbers.iter().map(|&z| usize::from(z)).collect();
            axtb_driver::shell_layout(driver_m, &nums)
                .map(|shells| shells.iter().map(|s| (2 * s.l + 1) as u32).sum())
        } else {
            None
        };
        #[cfg(not(feature = "engine"))]
        let basis_functions = None;

        let sha256 = Some(model.weights.sha256.clone());
        let backend_desc = model.device_description();

        let mlip_settings = MlipSettings {
            model_id: mlip_cfg.model_id.clone(),
            model_name: mlip_cfg.model_name.clone(),
            weights_sha256: sha256,
            backend: Some(backend_desc.clone()),
            electronic_properties: mlip_cfg.electronic_properties,
        };

        let opened = Opened {
            atoms: open.numbers.len(),
            method: Method::Mlip,
            uhf,
            conventions: open.conventions,
            numerics: backend_desc,
            engine_conventions: "orb-fp32".into(),
            basis_functions,
            core_electrons: Vec::new(),
        };
        let settings = SessionSettings {
            charge: open.charge,
            uhf,
            solvent: None,
            scf: Default::default(),
            gfnff: None,
            mlip: Some(mlip_settings),
            threads: open.threads,
        };

        Ok((
            Self {
                model,
                model_key,
                numerics: opened.numerics.clone(),
                used_backends: Vec::new(),
                open,
                positions_ang,
                cell_ang,
                basis_functions,
                settings,
                uhf,
            },
            opened,
        ))
    }

    pub(crate) fn compute(&mut self, compute: Compute) -> Result<Computed, ResponseError> {
        let started = Instant::now();
        let admission;
        let current = if compute.positions.is_some() {
            &compute
        } else {
            admission = Compute {
                positions: Some(self.positions_ang.clone()),
                units: Units::Angstrom,
                ..compute.clone()
            };
            &admission
        };
        self.open
            .admit(Some(current), self.basis_functions, protocol::MAX_ATOMS)?;

        let pos_ang = match compute.positions {
            Some(p) => to_angstrom(p, compute.units)?,
            None => self.positions_ang.clone(),
        };
        let charge_f32 = self.open.charge as f32;
        let mult_f32 = (self.uhf + 1) as f32;

        let need_grad = compute.gradient || compute.hessian.is_some();
        let active_cell = compute.cell_ang.or(self.cell_ang);
        if active_cell.is_some() && compute.hessian.is_some() {
            return Err(ResponseError::new(
                ErrorKind::Unsupported,
                "periodic Hessian / vibrational frequencies are not yet supported for periodic cells",
            ));
        }
        if active_cell.is_some() && self.model.weights.energy_head.charge_conditioned {
            return Err(ResponseError::new(
                ErrorKind::Unsupported,
                "this molecular MLIP (non-periodic direct Coulomb) does not support periodic boundary conditions; switch to Orb-v3 OMat",
            ));
        }
        let eval = match (active_cell, need_grad) {
            (Some(cell), true) => self
                .model
                .evaluate_periodic(&self.open.numbers, &pos_ang, cell, charge_f32, mult_f32)
                .map_err(orb_error)?,
            (Some(cell), false) => self
                .model
                .evaluate_periodic_energy_only(
                    &self.open.numbers,
                    &pos_ang,
                    cell,
                    charge_f32,
                    mult_f32,
                )
                .map_err(orb_error)?,
            (None, true) => self
                .model
                .evaluate(&self.open.numbers, &pos_ang, charge_f32, mult_f32)
                .map_err(orb_error)?,
            (None, false) => self
                .model
                .evaluate_energy_only(&self.open.numbers, &pos_ang, charge_f32, mult_f32)
                .map_err(orb_error)?,
        };

        let energy = eval.energy_ev / HARTREE_TO_EV;
        if !energy.is_finite() || !eval.interaction_energy_ev.is_finite() {
            return Err(ResponseError::new(
                ErrorKind::Numerical,
                "MLIP returned a non-finite energy",
            ));
        }
        let mut energy_terms = BTreeMap::new();
        energy_terms.insert(
            "mlip.interaction".into(),
            eval.interaction_energy_ev / HARTREE_TO_EV,
        );

        let gradient = if need_grad {
            let force_to_grad = -ANGSTROM_PER_BOHR / HARTREE_TO_EV;
            let mut rows = Vec::with_capacity(eval.forces_ev_per_ang.len());
            for f in &eval.forces_ev_per_ang {
                let g = [
                    f[0] * force_to_grad,
                    f[1] * force_to_grad,
                    f[2] * force_to_grad,
                ];
                if !g[0].is_finite() || !g[1].is_finite() || !g[2].is_finite() {
                    return Err(ResponseError::new(
                        ErrorKind::Numerical,
                        "MLIP returned a non-finite force",
                    ));
                }
                rows.push(g);
            }
            Some(rows)
        } else {
            None
        };

        #[cfg_attr(not(feature = "engine"), allow(unused_mut))]
        let mut charges = eval.latent_charges.as_ref().map(|q| AtomicCharges {
            scheme: ChargeScheme::Other("orb_latent".into()),
            values: q.iter().map(|&v| f64::from(v)).collect(),
        });
        #[cfg_attr(not(feature = "engine"), allow(unused_mut))]
        let mut extra_charges = Vec::new();

        let mut hessian_backends = Vec::new();
        let mut hessian = Vec::new();
        let mut dipole_derivatives = Vec::new();
        let mut hessian_method = None;
        let mut normal_modes = Vec::new();
        let mut vibrations = None;
        let mut thermo_result = None;
        let mut resolved_masses: Option<Vec<f64>> = None;

        if let Some(hess_req) = &compute.hessian {
            let hess_masses: Vec<f64> = match &hess_req.masses_amu {
                Some(m) => {
                    if m.len() != self.open.numbers.len()
                        || m.iter().any(|v| !v.is_finite() || *v <= 0.0)
                    {
                        return Err(ResponseError::new(
                            ErrorKind::Input,
                            "MLIP Hessian received invalid explicit atomic masses",
                        ));
                    }
                    m.clone()
                }
                None => self
                    .open
                    .numbers
                    .iter()
                    .map(|&z| standard_atomic_mass(z))
                    .collect(),
            };
            let batch_size = hessian_batch_size(self.model.active_backend(), eval.n_edges);
            let hess_out = self
                .model
                .hessian_with_dipole_derivatives_batched(
                    &self.open.numbers,
                    &pos_ang,
                    &hess_masses,
                    charge_f32,
                    mult_f32,
                    5e-3,
                    batch_size,
                )
                .map_err(orb_error)?;
            hessian_backends = hess_out.backends;
            resolved_masses = Some(hess_masses);
            let scale = (ANGSTROM_PER_BOHR * ANGSTROM_PER_BOHR) / HARTREE_TO_EV;
            hessian = hess_out
                .hessian_ev_per_ang2
                .into_iter()
                .map(|v| v * scale)
                .collect();
            if hessian.iter().any(|v| !v.is_finite()) {
                return Err(ResponseError::new(
                    ErrorKind::Numerical,
                    "MLIP returned a non-finite Hessian entry",
                ));
            }
            hessian_method = Some("batched central finite difference (5e-3 Å)".into());

            let t = &hess_req.thermo;
            let params = ThermoParams {
                temperature_k: t.temperature_k.unwrap_or(298.15),
                pressure_pa: t.pressure_pa.unwrap_or(101_325.0),
                rotor_cutoff_cm1: t.rotor_cutoff_cm1.unwrap_or(50.0),
                imaginary_cutoff_cm1: t.imaginary_cutoff_cm1.unwrap_or(20.0),
                frequency_scale: t.frequency_scale.unwrap_or(1.0),
                symmetry_number: t.symmetry_number,
            };
            let analysis = analyze_hessian_with_dipole(
                &self.open.numbers,
                &pos_ang,
                &hessian,
                hess_out.dipole_derivatives_e.as_deref(),
                hess_req.masses_amu.as_deref(),
                params,
            )
            .map_err(|msg| ResponseError::new(ErrorKind::Numerical, msg))?;
            if let Some(d_mu) = &hess_out.dipole_derivatives_e {
                dipole_derivatives = d_mu.iter().flatten().copied().collect();
            }
            if analysis
                .frequencies_cm1
                .iter()
                .chain(analysis.ir_intensities_km_mol.iter().flatten())
                .chain(&dipole_derivatives)
                .any(|v| !v.is_finite())
            {
                return Err(ResponseError::new(
                    ErrorKind::Numerical,
                    "MLIP vibrational analysis produced a non-finite value",
                ));
            }
            normal_modes = analysis.normal_modes;
            thermo_result = Some(analysis.thermo);
            vibrations = Some(VibrationsReport {
                conventions: "orb-fp32".into(),
                frequencies_cm1: analysis.frequencies_cm1,
                ir_intensities_km_mol: analysis.ir_intensities_km_mol,
                reduced_masses_amu: analysis.reduced_masses_amu,
                force_constants_mdyn_per_angstrom: analysis.force_constants_mdyn_per_angstrom,
                masses_amu: analysis.masses_amu,
                linear: analysis.linear,
                point_group: None,
            });
        }

        // Optional hybrid single-point xTB electronic properties (orbitals, WBOs, dipole, Mulliken charges)
        // at the exact MLIP geometry, strictly keeping MLIP energy/forces/Hessian/vibrations/thermo!
        #[cfg_attr(not(feature = "engine"), allow(unused_mut))]
        let mut orbitals: Option<reshiki_qcdata::Orbitals> = None;
        #[cfg_attr(not(feature = "engine"), allow(unused_mut))]
        let mut bond_orders: Option<Vec<reshiki_qcdata::BondOrder>> = None;
        #[cfg_attr(not(feature = "engine"), allow(unused_mut))]
        let mut dipole_e_bohr: Option<[f64; 3]> = eval.latent_charges.as_deref().and_then(|q| {
            let fallback_masses;
            let masses: &[f64] = match resolved_masses.as_deref() {
                Some(m) => m,
                None => {
                    fallback_masses = self
                        .open
                        .numbers
                        .iter()
                        .map(|&z| standard_atomic_mass(z))
                        .collect::<Vec<f64>>();
                    &fallback_masses
                }
            };
            let dip = latent_dipole_e_bohr(&pos_ang, q, masses);
            dip.iter().all(|v| v.is_finite()).then_some(dip)
        });
        #[cfg_attr(not(feature = "engine"), allow(unused_mut))]
        let mut homo_lumo_gap_ev: Option<f64> = None;
        #[cfg_attr(not(feature = "engine"), allow(unused_mut))]
        let mut rows: Vec<u32> = Vec::new();

        #[cfg(feature = "engine")]
        let mut hybrid_attempted = false;
        #[cfg(feature = "engine")]
        let mut hybrid_ok = false;

        #[cfg(feature = "engine")]
        if let Some(ep_method) = self
            .settings
            .mlip
            .as_ref()
            .and_then(|m| m.electronic_properties)
            && (compute.orbitals != OrbitalOutput::None || compute.bond_orders)
        {
            hybrid_attempted = true;
            let worker_m = match ep_method {
                reshiki_qcdata::XtbMethod::GXtb => Method::Gxtb,
                _ => Method::Gfn2,
            };
            let driver_m = crate::engine::driver_method(worker_m);
            let pos_bohr: Vec<[f64; 3]> = pos_ang
                .iter()
                .map(|p| p.map(|x| x / ANGSTROM_PER_BOHR))
                .collect();
            let req = axtb_driver::Request {
                numbers: self.open.numbers.iter().map(|&z| usize::from(z)).collect(),
                positions: pos_bohr.clone(),
                charge: f64::from(self.open.charge),
                uhf: Some(i64::from(self.uhf)),
                method: Some(driver_m.name().into()),
                conventions: Some("axtb".into()),
                threads: Some(self.open.threads.max(1) as usize),
                ..axtb_driver::Request::default()
            };
            if let Ok(mut calc) = axtb_driver::Calculator::new(&req) {
                rows = self
                    .basis_functions
                    .map(|n| compute.orbitals.coefficient_rows(n))
                    .unwrap_or_default();
                let task_res = axtb_driver::Task::from_request(&axtb_driver::Request {
                    gradient: false,
                    hessian: false,
                    bond_orders: compute.bond_orders,
                    ..axtb_driver::Request::default()
                });
                if let Ok(mut task) = task_res {
                    task.orbitals = !rows.is_empty();
                    match calc.compute(&pos_bohr, &task) {
                        Ok(resp) => {
                            hybrid_ok = true;
                            if let Some(xtb_e) = resp.energy
                                && xtb_e.is_finite()
                            {
                                energy_terms.insert("xtb_sp.energy".into(), xtb_e);
                            }
                            if compute.orbitals != OrbitalOutput::None {
                                match crate::engine::canonical_orbitals(
                                    &resp, worker_m, self.uhf, &rows,
                                ) {
                                    Ok(orb) => orbitals = Some(orb),
                                    Err(err) => {
                                        eprintln!(
                                            "mlip hybrid xTB orbitals skipped: {}",
                                            err.message
                                        );
                                    }
                                }
                            }
                            if let Some(scf) = &resp.scf {
                                if let Some(gap) = scf.homo_lumo_gap
                                    && gap.is_finite()
                                    && gap >= 0.0
                                {
                                    homo_lumo_gap_ev = Some(gap * HARTREE_TO_EV);
                                }
                                if compute.bond_orders
                                    && let Some(mat) = &scf.bond_orders
                                {
                                    let mut pairs = Vec::new();
                                    let n = self.open.numbers.len();
                                    for a in 0..n {
                                        for b in (a + 1)..n {
                                            let order = mat.data[a * mat.cols + b];
                                            if order.is_finite()
                                                && order >= protocol::BOND_ORDER_MIN
                                            {
                                                pairs.push(reshiki_qcdata::BondOrder {
                                                    a: a as u32,
                                                    b: b as u32,
                                                    order,
                                                });
                                            }
                                        }
                                    }
                                    bond_orders = Some(pairs);
                                }
                                if let Some(q) = &resp.charges
                                    && q.len() == self.open.numbers.len()
                                    && q.iter().all(|v| v.is_finite())
                                {
                                    let mulliken = AtomicCharges {
                                        scheme: ChargeScheme::Mulliken,
                                        values: q.clone(),
                                    };
                                    // Put Mulliken charges first so ESP & charge views use them
                                    // while preserving OrbMol latent charges in `extra_charges`.
                                    if let Some(latent) = charges.replace(mulliken) {
                                        extra_charges.push(latent);
                                    }
                                }
                                if let Some(dip) = resp.dipole
                                    && dip.iter().all(|v| v.is_finite())
                                {
                                    dipole_e_bohr = Some(dip);
                                }
                            }
                        }
                        Err(err) => {
                            eprintln!(
                                "mlip hybrid xTB single-point failed (keeping MLIP result): {err}"
                            );
                        }
                    }
                }
            } else {
                eprintln!("mlip hybrid xTB setup failed (keeping MLIP result)");
            }
        }

        let mut arrays = Vec::new();
        let axes = (3 * self.open.numbers.len()) as u32;
        let mut announce = |name, shape: [u32; 2], count| {
            if count > 0 {
                arrays.push(ArrayHeader {
                    name,
                    shape,
                    chunks: protocol::chunk_count(count),
                });
            }
        };
        announce(ArrayName::Hessian, [axes, axes], hessian.len());
        announce(
            ArrayName::DipoleDerivatives,
            [axes, 3],
            dipole_derivatives.len(),
        );
        announce(
            ArrayName::NormalModes,
            [
                vibrations.as_ref().map_or(0, |v| v.frequencies_cm1.len()) as u32,
                axes,
            ],
            normal_modes.len(),
        );
        if let Some(orb) = &orbitals {
            announce(
                ArrayName::CoefficientsAlpha,
                [rows.len() as u32, self.basis_functions.unwrap_or(0)],
                orb.alpha.coefficients.len(),
            );
            if let Beta::Unrestricted(beta) = &orb.beta {
                announce(
                    ArrayName::CoefficientsBeta,
                    [rows.len() as u32, self.basis_functions.unwrap_or(0)],
                    beta.coefficients.len(),
                );
            }
        }

        let mut result_settings = self.settings.clone();
        #[cfg(feature = "engine")]
        if hybrid_attempted
            && !hybrid_ok
            && let Some(mlip) = result_settings.mlip.as_mut()
        {
            mlip.electronic_properties = None;
        }
        #[cfg(not(feature = "engine"))]
        if let Some(mlip) = result_settings.mlip.as_mut() {
            mlip.electronic_properties = None;
        }

        for backend in std::iter::once(eval.backend).chain(hessian_backends) {
            if !self.used_backends.contains(&backend) {
                self.used_backends.push(backend);
            }
        }
        if let Some(mlip) = result_settings.mlip.as_mut() {
            let mut backend = self
                .used_backends
                .iter()
                .map(|backend| {
                    if backend.is_gpu() {
                        self.numerics.as_str()
                    } else {
                        backend.display_label()
                    }
                })
                .collect::<Vec<_>>()
                .join(" + ");
            if self.model.radial_mode() == "hermite" {
                backend.push_str(" · Hermite radial");
            }
            if self.uhf != 0 && !self.model.weights.config.has_charge_spin_cond {
                backend.push_str(" · spin-independent");
            }
            mlip.backend = Some(backend);
        }
        if compute.cell_ang.is_none() {
            self.positions_ang = pos_ang;
        }
        Ok(Computed {
            method: Method::Mlip,
            conventions: self.open.conventions,
            engine_conventions: "orb-fp32".into(),
            numerics: self.numerics.clone(),
            settings: result_settings,
            energy,
            energy_terms,
            gradient,
            charges,
            extra_charges,
            dipole_e_bohr,
            quadrupole_e_bohr2: None,
            bond_orders,
            orbitals,
            homo_lumo_gap_ev,
            near_degenerate: protocol::is_near_degenerate(homo_lumo_gap_ev),
            scf: None,
            composite: None,
            gfnff: None,
            hessian_method,
            vibrations,
            thermo: thermo_result,
            stress_gpa: eval.stress_gpa(),
            arrays,
            seconds: started.elapsed().as_secs_f64(),
            hessian,
            dipole_derivatives,
            normal_modes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Conventions, MlipOpen};

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_worker_uses_accelerate_for_cpu_and_gpu_fallbacks() {
        use reshiki_mlip::Backend;

        assert_eq!(map_device(MlipDevice::Cpu), ComputeDevice::Cpu);
        assert_eq!(Backend::default_cpu(), Backend::Accelerate);
        for gpu in [Backend::MetalFp32, Backend::MetalFp16, Backend::WgpuFp32] {
            assert_eq!(gpu.cpu_fallback(), Backend::Accelerate);
        }
    }

    #[test]
    fn omat_preserves_au13_parity_for_isolated_and_periodic_energies() {
        let entry = reshiki_mlip::find_catalog("orb-v3-conservative-20-omat").unwrap();
        let Some(path) = entry.installed_path().filter(|path| path.is_file()) else {
            eprintln!("skipping Au13 integration: install Orb-v3 OMat weights first");
            return;
        };
        // FCC cuboctahedron, center plus twelve nearest neighbors.
        let d = 2.884 / 2_f64.sqrt();
        let mut positions = vec![[0.; 3]];
        for i in 0..3 {
            for a in [-d, d] {
                for b in [-d, d] {
                    let mut site = [0.; 3];
                    site[(i + 1) % 3] = a;
                    site[(i + 2) % 3] = b;
                    positions.push(site);
                }
            }
        }
        let mut open = Open {
            numbers: vec![79; 13],
            positions,
            units: Units::Angstrom,
            charge: 0,
            uhf: None,
            method: Method::Mlip,
            conventions: Conventions::Axtb,
            solvent: None,
            scf: Default::default(),
            gfnff: None,
            mlip: Some(MlipOpen {
                weights_path: path.to_string_lossy().into_owned(),
                model_id: entry.id.into(),
                model_name: entry.short_label.into(),
                weights_sha256: Some(entry.sha256.into()),
                device: MlipDevice::Cpu,
                low_memory: false,
                electronic_properties: None,
                cell_ang: None,
            }),
            threads: 2,
            heap_bytes: 1 << 34,
        };
        let (mut session, opened) = MlipSession::open(open.clone(), 1 << 34, None).unwrap();
        assert_eq!(opened.uhf, 1);
        let isolated = session.compute(Compute::default()).unwrap();
        #[cfg(target_os = "macos")]
        assert_eq!(session.used_backends, [reshiki_mlip::Backend::Accelerate]);
        assert_eq!((isolated.settings.charge, isolated.settings.uhf), (0, 1));
        assert!(isolated.energy.is_finite());
        assert!(isolated.backend_label().contains("spin-independent"));
        assert!(isolated.stress_gpa.is_none());

        open.uhf = Some(1);
        open.mlip.as_mut().unwrap().cell_ang = Some([[20., 0., 0.], [0., 20., 0.], [0., 0., 20.]]);
        let (mut session, opened) =
            MlipSession::open(open.clone(), 1 << 34, Some(session)).unwrap();
        assert_eq!(opened.uhf, 1);
        let gradient = Compute {
            gradient: true,
            ..Compute::default()
        };
        let periodic = session.compute(gradient.clone()).unwrap();
        assert!((periodic.energy - isolated.energy).abs() < 1e-5);
        assert_eq!(periodic.settings.uhf, 1);
        assert!(
            periodic
                .stress_gpa
                .unwrap()
                .iter()
                .flatten()
                .all(|s| s.is_finite())
        );
        assert_eq!(periodic.gradient.as_ref().unwrap().len(), 13);
        assert!(
            periodic
                .gradient
                .unwrap()
                .iter()
                .flatten()
                .all(|v| v.is_finite())
        );

        // Reusing the model must not carry over the odd-electron annotation.
        let mut even = open.clone();
        even.numbers.pop();
        even.positions.pop();
        even.uhf = Some(0);
        let (mut session, opened) = MlipSession::open(even, 1 << 34, Some(session)).unwrap();
        assert_eq!(opened.uhf, 0);
        let result = session.compute(gradient).unwrap();
        assert!(!result.backend_label().contains("spin-independent"));
        for (charge, uhf, kind) in [
            (0, 0, ErrorKind::Input),
            (0, 3, ErrorKind::Unsupported),
            (1, 0, ErrorKind::Unsupported),
        ] {
            let request = Open {
                charge,
                uhf: Some(uhf),
                ..open.clone()
            };
            let err = MlipSession::open(request, 1 << 34, None).err().unwrap();
            assert_eq!(err.kind, kind, "{}", err.message);
        }
    }

    /// One Orb-v3 OMat session evaluates a strained cell given per request,
    /// returning the same stress as the model, without reopening.
    #[test]
    fn per_request_cell_overrides_the_session_cell_and_returns_stress() {
        let id = "orb-v3-conservative-20-omat";
        let Some(path) = reshiki_mlip::find_catalog(id)
            .and_then(|entry| entry.installed_path())
            .filter(|path| path.is_file())
        else {
            eprintln!("skipping: {id} weights are not installed");
            return;
        };
        let a = 6.29;
        let cell = [[a, 0.0, 0.0], [0.0, a, 0.0], [0.0, 0.0, a]];
        let numbers = vec![55u8, 82, 53, 53, 53];
        let positions = vec![
            [0.05, 0.02, -0.03],
            [a * 0.5 + 0.08, a * 0.5 - 0.04, a * 0.5 + 0.02],
            [a * 0.5, a * 0.5, 0.03],
            [a * 0.5, 0.02, a * 0.5],
            [0.04, a * 0.5, a * 0.5],
        ];
        let open = Open {
            numbers: numbers.clone(),
            positions: positions.clone(),
            units: Units::Angstrom,
            charge: 0,
            uhf: Some(0),
            method: Method::Mlip,
            conventions: Conventions::Axtb,
            solvent: None,
            scf: Default::default(),
            gfnff: None,
            mlip: Some(MlipOpen {
                weights_path: path.to_string_lossy().into_owned(),
                model_id: id.into(),
                model_name: "Orb-v3 OMat".into(),
                weights_sha256: None,
                device: MlipDevice::Cpu,
                low_memory: false,
                electronic_properties: None,
                cell_ang: Some(cell),
            }),
            threads: 2,
            heap_bytes: 1 << 34,
        };
        let (mut session, _) =
            MlipSession::open(open.clone(), 1 << 34, None).expect("open Orb-v3 OMat");
        let gradient = Compute {
            positions: Some(positions.clone()),
            units: Units::Angstrom,
            gradient: true,
            ..Compute::default()
        };
        let at_open = session.compute(gradient.clone()).expect("opened cell");
        assert!(at_open.stress_gpa.is_some());

        let s = 0.97;
        let strained_cell = cell.map(|row| row.map(|x| x * s));
        let strained_positions: Vec<_> = positions.iter().map(|p| p.map(|x| x * s)).collect();
        let strained = session
            .compute(Compute {
                positions: Some(strained_positions.clone()),
                cell_ang: Some(strained_cell),
                ..gradient.clone()
            })
            .expect("strained cell");
        let expected = session
            .model
            .evaluate_periodic(&numbers, &strained_positions, strained_cell, 0.0, 1.0)
            .unwrap();
        assert!((strained.energy * HARTREE_TO_EV - expected.energy_ev).abs() < 1e-9);
        let (got, want) = (strained.stress_gpa.unwrap(), expected.stress_gpa().unwrap());
        for (g, w) in got.iter().flatten().zip(want.iter().flatten()) {
            assert!((g - w).abs() < 1e-9);
        }
        // Compression raises the pressure; the opened cell still applies without an override.
        let pressure = |s: [[f64; 3]; 3]| -(s[0][0] + s[1][1] + s[2][2]) / 3.0;
        assert!(pressure(got) > pressure(at_open.stress_gpa.unwrap()));
        let again = session
            .compute(Compute {
                positions: None,
                ..gradient
            })
            .unwrap();
        assert!((again.energy - at_open.energy).abs() < 1e-12);

        // Energy-only requests carry no stress.
        let energy_only = session.compute(Compute::default()).unwrap();
        assert!(energy_only.stress_gpa.is_none());

        // Simulate an earlier GPU dispatch before a CPU fallback. The client
        // requires numerics to remain equal to the original Open response.
        session.numerics = "Test GPU".into();
        session.used_backends = vec![reshiki_mlip::Backend::WgpuFp32];
        let mixed = session.compute(Compute::default()).unwrap();
        assert_eq!(mixed.numerics, "Test GPU");
        assert_eq!(
            mixed.backend_label(),
            format!("Test GPU + {}", at_open.backend_label())
        );

        // Reuse the checkpoint, but reset both cell and execution history.
        let mut isolated = open;
        isolated.mlip.as_mut().unwrap().cell_ang = None;
        let (mut isolated, _) = MlipSession::open(isolated, 1 << 34, Some(session)).unwrap();
        let result = isolated
            .compute(Compute {
                gradient: true,
                ..Compute::default()
            })
            .unwrap();
        assert!(result.stress_gpa.is_none());
        assert_eq!(result.backend_label(), at_open.backend_label());
        assert_ne!(result.energy, at_open.energy);
    }

    #[test]
    fn hessian_batch_size_targets_cache_sized_even_chunks_on_cpu() {
        let cpu = reshiki_mlip::Backend::Faer;
        // Water, aspirin, dodecane and a large molecule (radius-graph edge counts).
        assert_eq!(hessian_batch_size(cpu, 6), 16);
        assert_eq!(hessian_batch_size(cpu, 366), 4);
        assert_eq!(hessian_batch_size(cpu, 804), 2);
        assert_eq!(hessian_batch_size(cpu, 20_000), 2);
        for edges in [0, 1, 50, 200, 366, 1_000, 5_000] {
            let b = hessian_batch_size(cpu, edges);
            assert!(
                (2..=16).contains(&b) && b.is_multiple_of(2),
                "edges={edges} -> batch={b}"
            );
        }
        assert_eq!(hessian_batch_size(reshiki_mlip::Backend::WgpuFp32, 60), 16);
        assert_eq!(
            hessian_batch_size(reshiki_mlip::Backend::WgpuFp32, 2_000),
            16
        );
        #[cfg(target_os = "macos")]
        {
            let metal = reshiki_mlip::Backend::MetalFp32;
            assert_eq!(hessian_batch_size(metal, 72), 64);
            assert_eq!(hessian_batch_size(metal, 132), 44);
            assert_eq!(hessian_batch_size(metal, 366), 16);
            assert_eq!(hessian_batch_size(metal, 2_000), 16);
        }
    }
}
