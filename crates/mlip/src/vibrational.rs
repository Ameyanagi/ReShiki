//! Harmonic vibrational analysis (Eckart projection + mass-weighted Hessian
//! diagonalization) and RRHO thermochemistry for MLIP Hessians.

use faer::Mat;
use reshiki_qcdata::vibrational::{ThermoInput, rotational_symmetry_number, thermochemistry};
use reshiki_qcdata::{ANGSTROM_PER_BOHR, Thermo};

// CODATA 2022 constants for Hartree/bohr²/amu -> cm⁻¹, mdyne/Å, and IR intensities (km/mol).
const HARTREE_J: f64 = 4.359_744_722_206e-18;
const BOHR_M: f64 = ANGSTROM_PER_BOHR * 1e-10;
const AMU_KG: f64 = 1.660_539_068_92e-27;
const SPEED_OF_LIGHT_CM_S: f64 = 2.997_924_58e10;
const SPEED_OF_LIGHT_M_S: f64 = 2.997_924_58e8;
const AVOGADRO: f64 = 6.022_140_76e23;
const ELEMENTARY_CHARGE_C: f64 = 1.602_176_634e-19;
const VACUUM_PERMITTIVITY: f64 = 8.854_187_818_8e-12;
const TWO_PI: f64 = std::f64::consts::TAU;
/// Double-harmonic IR intensity conversion: `N_A * pi * e^2 / (3 * c^2 * 4 * pi * eps_0 * amu) * 1e-3`
/// (`≈ 974.88011 km/mol` per `(e / sqrt(amu))^2`).
const IR_INTENSITY_KM_MOL_PER_E2_AMU: f64 = (AVOGADRO * ELEMENTARY_CHARGE_C * ELEMENTARY_CHARGE_C
    / (12.0 * VACUUM_PERMITTIVITY * SPEED_OF_LIGHT_M_S * SPEED_OF_LIGHT_M_S * AMU_KG))
    * 1e-3;

/// Result of a harmonic vibrational + thermochemical analysis.
#[derive(Debug, Clone)]
pub struct HarmonicAnalysis {
    pub frequencies_cm1: Vec<f64>,
    pub ir_intensities_km_mol: Option<Vec<f64>>,
    pub reduced_masses_amu: Vec<f64>,
    pub force_constants_mdyn_per_angstrom: Vec<f64>,
    pub normal_modes: Vec<f64>,
    pub masses_amu: Vec<f64>,
    pub linear: bool,
    pub thermo: Thermo,
}

#[derive(Debug, Clone, Copy)]
pub struct ThermoParams {
    pub temperature_k: f64,
    pub pressure_pa: f64,
    pub rotor_cutoff_cm1: f64,
    pub imaginary_cutoff_cm1: f64,
    pub frequency_scale: f64,
    pub symmetry_number: Option<u32>,
}

impl Default for ThermoParams {
    fn default() -> Self {
        Self {
            temperature_k: 298.15,
            pressure_pa: 101_325.0,
            rotor_cutoff_cm1: 50.0,
            imaginary_cutoff_cm1: 20.0,
            frequency_scale: 1.0,
            symmetry_number: None,
        }
    }
}

/// Standard IUPAC atomic weights (u) for Z = 1..=118.
pub fn standard_atomic_mass(z: u8) -> f64 {
    const MASSES: [f64; 118] = [
        1.00794,
        4.002602,
        6.941,
        9.012182,
        10.811,
        12.0107,
        14.0067,
        15.9994,
        18.9984032,
        20.1797,
        22.98976928,
        24.3050,
        26.9815386,
        28.0855,
        30.973762,
        32.065,
        35.453,
        39.948,
        39.0983,
        40.078,
        44.955912,
        47.867,
        50.9415,
        51.9961,
        54.938045,
        55.845,
        58.933195,
        58.6934,
        63.546,
        65.38,
        69.723,
        72.64,
        74.92160,
        78.96,
        79.904,
        83.798,
        85.4678,
        87.62,
        88.90585,
        91.224,
        92.90638,
        95.96,
        98.0,
        101.07,
        102.90550,
        106.42,
        107.8682,
        112.411,
        114.818,
        118.710,
        121.760,
        127.60,
        126.90447,
        131.293,
        132.9054519,
        137.327,
        138.90547,
        140.116,
        140.90765,
        144.242,
        145.0,
        150.36,
        151.964,
        157.25,
        158.92535,
        162.500,
        164.93032,
        167.259,
        168.93421,
        173.054,
        174.9668,
        178.49,
        180.94788,
        183.84,
        186.207,
        190.23,
        192.217,
        195.084,
        196.966569,
        200.59,
        204.3833,
        207.2,
        208.98040,
        209.0,
        210.0,
        222.0,
        223.0,
        226.0,
        227.0,
        232.03806,
        231.03588,
        238.02891,
        237.0,
        244.0,
        243.0,
        247.0,
        247.0,
        251.0,
        252.0,
        257.0,
        258.0,
        259.0,
        262.0,
        267.0,
        268.0,
        269.0,
        270.0,
        269.0,
        278.0,
        281.0,
        281.0,
        285.0,
        286.0,
        289.0,
        288.0,
        293.0,
        294.0,
        294.0,
    ];
    MASSES
        .get(usize::from(z).wrapping_sub(1))
        .copied()
        .unwrap_or(12.0)
}

/// Diagonalize the Eckart-projected mass-weighted Cartesian Hessian (in Hartree/bohr²)
/// and compute harmonic frequencies, normal modes, reduced masses, and RRHO thermochemistry.
///
/// Uses principal moments of inertia (`I_min <= 1e-6 * I_max` or `< 1e-3 amu·Å²`) to detect
/// linear molecules even under FP32 ~1e-4 Å geometry noise, matching `axtb`'s convention.
pub fn analyze_hessian(
    numbers: &[u8],
    positions_angstrom: &[[f64; 3]],
    hessian_eh_per_bohr2: &[f64],
    explicit_masses_amu: Option<&[f64]>,
    params: ThermoParams,
) -> Result<HarmonicAnalysis, String> {
    analyze_hessian_with_dipole(
        numbers,
        positions_angstrom,
        hessian_eh_per_bohr2,
        None,
        explicit_masses_amu,
        params,
    )
}

/// Diagonalize the Eckart-projected mass-weighted Cartesian Hessian (in Hartree/bohr²)
/// and compute harmonic frequencies, optional double-harmonic IR intensities (from
/// `3N x 3` dipole derivatives `∂μ/∂R` in `e`), normal modes, reduced masses, and RRHO
/// thermochemistry.
pub fn analyze_hessian_with_dipole(
    numbers: &[u8],
    positions_angstrom: &[[f64; 3]],
    hessian_eh_per_bohr2: &[f64],
    dipole_derivatives_e: Option<&[[f64; 3]]>,
    explicit_masses_amu: Option<&[f64]>,
    params: ThermoParams,
) -> Result<HarmonicAnalysis, String> {
    let n = numbers.len();
    let dim = 3 * n;
    if positions_angstrom.len() != n {
        return Err(format!(
            "vibrational analysis: positions length ({}) != atom count ({n})",
            positions_angstrom.len()
        ));
    }
    if hessian_eh_per_bohr2.len() != dim * dim {
        return Err(format!(
            "vibrational analysis: Hessian length ({}) != {}",
            hessian_eh_per_bohr2.len(),
            dim * dim
        ));
    }
    if let Some(d_mu) = dipole_derivatives_e {
        if d_mu.len() != dim {
            return Err(format!(
                "vibrational analysis: dipole derivatives length ({}) != {dim}",
                d_mu.len()
            ));
        }
        if d_mu.iter().flatten().any(|v| !v.is_finite()) {
            return Err("vibrational analysis: non-finite dipole derivative entry".into());
        }
    }
    if positions_angstrom.iter().flatten().any(|v| !v.is_finite())
        || hessian_eh_per_bohr2.iter().any(|v| !v.is_finite())
    {
        return Err("vibrational analysis: non-finite positions or Hessian entry".into());
    }
    let masses: Vec<f64> = match explicit_masses_amu {
        Some(m) => {
            if m.len() != n || m.iter().any(|v| !v.is_finite() || *v <= 0.0) {
                return Err(format!(
                    "vibrational analysis: invalid explicit masses (len={}, expected {n})",
                    m.len()
                ));
            }
            m.to_vec()
        }
        None => numbers.iter().map(|&z| standard_atomic_mass(z)).collect(),
    };

    if n <= 1 {
        let thermo = thermochemistry(&ThermoInput {
            frequencies_cm1: &[],
            masses_amu: &masses,
            positions_angstrom,
            symmetry_number: params.symmetry_number.unwrap_or(1),
            linear: Some(false),
            temperature_k: params.temperature_k,
            pressure_pa: params.pressure_pa,
            frequency_scale: params.frequency_scale,
            rotor_cutoff_cm1: params.rotor_cutoff_cm1,
            imaginary_cutoff_cm1: params.imaginary_cutoff_cm1,
        });
        return Ok(HarmonicAnalysis {
            frequencies_cm1: vec![],
            ir_intensities_km_mol: dipole_derivatives_e.map(|_| vec![]),
            reduced_masses_amu: vec![],
            force_constants_mdyn_per_angstrom: vec![],
            normal_modes: vec![],
            masses_amu: masses,
            linear: false,
            thermo,
        });
    }

    // Center of mass in Å
    let total_mass: f64 = masses.iter().sum();
    let mut com = [0.0_f64; 3];
    for (i, &p) in positions_angstrom.iter().enumerate() {
        for c in 0..3 {
            com[c] += masses[i] * p[c];
        }
    }
    for c in &mut com {
        *c /= total_mass;
    }

    // Principal moments & axes of inertia tensor (amu·Å²) to robustly detect linear molecules
    // even when FP32 optimization leaves ~1e-4 Å bend noise.
    let mut inertia = Mat::<f64>::zeros(3, 3);
    for (i, &p) in positions_angstrom.iter().enumerate() {
        let m = masses[i];
        let x = p[0] - com[0];
        let y = p[1] - com[1];
        let z = p[2] - com[2];
        inertia[(0, 0)] += m * (y * y + z * z);
        inertia[(1, 1)] += m * (x * x + z * z);
        inertia[(2, 2)] += m * (x * x + y * y);
        inertia[(0, 1)] -= m * x * y;
        inertia[(0, 2)] -= m * x * z;
        inertia[(1, 2)] -= m * y * z;
    }
    inertia[(1, 0)] = inertia[(0, 1)];
    inertia[(2, 0)] = inertia[(0, 2)];
    inertia[(2, 1)] = inertia[(1, 2)];

    let inertia_eig = inertia
        .self_adjoint_eigen(faer::Side::Lower)
        .map_err(|e| format!("inertia tensor eigendecomposition failed: {e:?}"))?;
    let moments = inertia_eig.S().column_vector();
    let axes_mat = inertia_eig.U();
    let i_min = moments[0].max(0.0);
    let i_max = moments[2].max(0.0);
    let linear = n == 2 || i_max <= 1e-12 || i_min <= 1e-6 * i_max || i_min < 1e-3;

    // Build translational (3) and rotational (2 if linear, 3 if nonlinear) basis vectors
    // along the principal axes of inertia (dropping the smallest-moment axis when linear).
    let mut tr_basis: Vec<Vec<f64>> = Vec::with_capacity(6);
    for axis in 0..3 {
        let mut v = vec![0.0; dim];
        for i in 0..n {
            v[3 * i + axis] = masses[i].sqrt();
        }
        tr_basis.push(v);
    }
    let start_rot = if linear { 1 } else { 0 };
    for col in start_rot..3 {
        let axis = [axes_mat[(0, col)], axes_mat[(1, col)], axes_mat[(2, col)]];
        let mut v = vec![0.0; dim];
        for i in 0..n {
            let r = [
                positions_angstrom[i][0] - com[0],
                positions_angstrom[i][1] - com[1],
                positions_angstrom[i][2] - com[2],
            ];
            let cross = [
                axis[1] * r[2] - axis[2] * r[1],
                axis[2] * r[0] - axis[0] * r[2],
                axis[0] * r[1] - axis[1] * r[0],
            ];
            let sm = masses[i].sqrt();
            v[3 * i] = sm * cross[0];
            v[3 * i + 1] = sm * cross[1];
            v[3 * i + 2] = sm * cross[2];
        }
        tr_basis.push(v);
    }

    let mut ortho: Vec<Vec<f64>> = Vec::with_capacity(6);
    for mut v in tr_basis {
        for u in &ortho {
            let dot: f64 = v.iter().zip(u).map(|(a, b)| a * b).sum();
            for (vi, &ui) in v.iter_mut().zip(u) {
                *vi -= dot * ui;
            }
        }
        let norm: f64 = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if norm > 1e-12 {
            for vi in &mut v {
                *vi /= norm;
            }
            ortho.push(v);
        }
    }

    let n_tr = ortho.len();
    let linear = linear || n_tr == 5;
    let n_vib = dim.saturating_sub(n_tr);

    // Build orthonormal vibrational subspace basis D (dim x n_vib) by completing ortho
    // with standard basis vectors via Gram-Schmidt, or equivalently project F_mw = P H_mw P
    // where P = I - Q Q^T and solve inside the vibrational subspace Q_vib (dim x n_vib)!
    // Projecting directly into Q_vib guarantees exact removal of the 5/6 TR modes with zero
    // ambiguity even when a soft or imaginary mode is near 0 cm⁻¹!
    let mut vib_basis: Vec<Vec<f64>> = Vec::with_capacity(n_vib);
    for k in 0..dim {
        if vib_basis.len() == n_vib {
            break;
        }
        let mut v = vec![0.0; dim];
        v[k] = 1.0;
        for u in ortho.iter().chain(vib_basis.iter()) {
            let dot: f64 = v.iter().zip(u).map(|(a, b)| a * b).sum();
            for (vi, &ui) in v.iter_mut().zip(u) {
                *vi -= dot * ui;
            }
        }
        // Re-orthogonalize once for full f64 numerical orthogonality
        for u in ortho.iter().chain(vib_basis.iter()) {
            let dot: f64 = v.iter().zip(u).map(|(a, b)| a * b).sum();
            for (vi, &ui) in v.iter_mut().zip(u) {
                *vi -= dot * ui;
            }
        }
        let norm: f64 = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if norm > 1e-6 {
            for vi in &mut v {
                *vi /= norm;
            }
            vib_basis.push(v);
        }
    }

    let m_vib = vib_basis.len();
    let inv_sqrt_m: Vec<f64> = (0..dim).map(|i| 1.0 / masses[i / 3].sqrt()).collect();

    // Mass-weighted symmetrized Hessian H_mw
    let mut h_mw = Mat::<f64>::zeros(dim, dim);
    for i in 0..dim {
        for j in 0..dim {
            let hij = 0.5 * (hessian_eh_per_bohr2[i * dim + j] + hessian_eh_per_bohr2[j * dim + i]);
            h_mw[(i, j)] = hij * inv_sqrt_m[i] * inv_sqrt_m[j];
        }
    }

    // D matrix (dim x m_vib)
    let mut d_mat = Mat::<f64>::zeros(dim, m_vib);
    for (col, vec) in vib_basis.iter().enumerate() {
        for (row, &val) in vec.iter().enumerate() {
            d_mat[(row, col)] = val;
        }
    }

    // Reduced vibrational Hessian F_int = D^T H_mw D (m_vib x m_vib)
    let hd = &h_mw * &d_mat;
    let mut f_int = d_mat.transpose() * &hd;
    for i in 0..m_vib {
        for j in (i + 1)..m_vib {
            let avg = 0.5 * (f_int[(i, j)] + f_int[(j, i)]);
            f_int[(i, j)] = avg;
            f_int[(j, i)] = avg;
        }
    }

    let eig = f_int
        .self_adjoint_eigen(faer::Side::Lower)
        .map_err(|e| format!("vibrational Hessian eigendecomposition failed: {e:?}"))?;
    let evals = eig.S().column_vector();
    let evecs_int = eig.U();
    let evecs_mw = &d_mat * evecs_int; // (dim x m_vib), columns are mass-weighted modes

    // Eigenvalue unit: Hartree / (bohr² * amu) -> s⁻² -> cm⁻¹
    let eh_bohr2_amu_to_s2 = HARTREE_J / (BOHR_M * BOHR_M * AMU_KG);
    let freq_factor = eh_bohr2_amu_to_s2.sqrt() / (TWO_PI * SPEED_OF_LIGHT_CM_S);
    // Force constant: mdyne/Å = 100 N/m; 1 Hartree/bohr² = HARTREE_J / BOHR_M² N/m
    let eh_bohr2_to_mdyn_ang = (HARTREE_J / (BOHR_M * BOHR_M)) / 100.0;

    let mut frequencies_cm1 = Vec::with_capacity(m_vib);
    let mut ir_intensities_km_mol = dipole_derivatives_e.map(|_| Vec::with_capacity(m_vib));
    let mut reduced_masses_amu = Vec::with_capacity(m_vib);
    let mut force_constants_mdyn_per_angstrom = Vec::with_capacity(m_vib);
    let mut normal_modes = Vec::with_capacity(m_vib * dim);

    for k in 0..m_vib {
        let lam = evals[k];
        let freq = if lam < 0.0 {
            -(-lam).sqrt() * freq_factor
        } else {
            lam.sqrt() * freq_factor
        };
        frequencies_cm1.push(freq);

        // Unweighted Cartesian displacement vector q_i = L_mw_i / sqrt(m_i)
        let mut cart = vec![0.0_f64; dim];
        let mut norm2 = 0.0_f64;
        for i in 0..dim {
            let val = evecs_mw[(i, k)] * inv_sqrt_m[i];
            cart[i] = val;
            norm2 += val * val;
        }
        if let (Some(d_mu), Some(ir)) = (dipole_derivatives_e, ir_intensities_km_mol.as_mut()) {
            let mut t = [0.0_f64; 3];
            for (j, &c) in cart.iter().enumerate() {
                t[0] += d_mu[j][0] * c;
                t[1] += d_mu[j][1] * c;
                t[2] += d_mu[j][2] * c;
            }
            ir.push(IR_INTENSITY_KM_MOL_PER_E2_AMU * (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]));
        }
        let inv_norm = if norm2 > 0.0 {
            norm2.sqrt().recip()
        } else {
            1.0
        };
        let mu = if norm2 > 0.0 { 1.0 / norm2 } else { 1.0 };
        reduced_masses_amu.push(mu);
        force_constants_mdyn_per_angstrom.push(lam * mu * eh_bohr2_to_mdyn_ang);
        for c in cart {
            normal_modes.push((c * inv_norm).clamp(-1.0, 1.0));
        }
    }

    let symmetry_number = params.symmetry_number.unwrap_or_else(|| {
        let labels: Vec<u32> = numbers
            .iter()
            .enumerate()
            .map(|(i, &z)| {
                let iso = if explicit_masses_amu.is_some() {
                    masses[i].round().clamp(0.0, 999.0) as u32
                } else {
                    0
                };
                u32::from(z) * 1000 + iso
            })
            .collect();
        rotational_symmetry_number(&labels, positions_angstrom, &masses)
    });

    let thermo = thermochemistry(&ThermoInput {
        frequencies_cm1: &frequencies_cm1,
        masses_amu: &masses,
        positions_angstrom,
        symmetry_number,
        linear: Some(linear),
        temperature_k: params.temperature_k,
        pressure_pa: params.pressure_pa,
        frequency_scale: params.frequency_scale,
        rotor_cutoff_cm1: params.rotor_cutoff_cm1,
        imaginary_cutoff_cm1: params.imaginary_cutoff_cm1,
    });

    Ok(HarmonicAnalysis {
        frequencies_cm1,
        ir_intensities_km_mol,
        reduced_masses_amu,
        force_constants_mdyn_per_angstrom,
        normal_modes,
        masses_amu: masses,
        linear,
        thermo,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ir_intensity_constant_matches_codata_double_harmonic_factor() {
        // Standard CODATA value: 974.88011 km/mol per (e / sqrt(amu))^2.
        assert!(
            (IR_INTENSITY_KM_MOL_PER_E2_AMU - 974.88011).abs() < 1e-3,
            "got {IR_INTENSITY_KM_MOL_PER_E2_AMU}"
        );
    }

    #[test]
    fn diatomic_ir_intensity_matches_exact_analytic_formula() {
        // HCl-like diatomic along x: charges (+q, -q) with q = 0.25 e, static APT:
        // d(mu_x)/d(x_H) = +q, d(mu_x)/d(x_Cl) = -q.
        // Analytic IR intensity: K_IR * q^2 / mu_reduced.
        let numbers = [1u8, 17u8];
        let pos = [[0.0, 0.0, 0.0], [1.275, 0.0, 0.0]];
        let k_eh_bohr2 = 0.33_f64;
        let mut hess = vec![0.0_f64; 36];
        hess[0] = k_eh_bohr2;
        hess[3] = -k_eh_bohr2;
        hess[3 * 6] = -k_eh_bohr2;
        hess[3 * 6 + 3] = k_eh_bohr2;
        let q = 0.25_f64;
        let apt = [
            [q, 0.0, 0.0],
            [0.0, q, 0.0],
            [0.0, 0.0, q],
            [-q, 0.0, 0.0],
            [0.0, -q, 0.0],
            [0.0, 0.0, -q],
        ];
        let analysis = analyze_hessian_with_dipole(
            &numbers,
            &pos,
            &hess,
            Some(&apt),
            None,
            ThermoParams::default(),
        )
        .unwrap();
        assert_eq!(analysis.frequencies_cm1.len(), 1);
        let ir = analysis.ir_intensities_km_mol.unwrap();
        assert_eq!(ir.len(), 1);
        let m1 = standard_atomic_mass(1);
        let m2 = standard_atomic_mass(17);
        let mu = (m1 * m2) / (m1 + m2);
        let expected = IR_INTENSITY_KM_MOL_PER_E2_AMU * q * q / mu;
        assert!(
            (ir[0] - expected).abs() < 1e-6,
            "got {}, expected {expected}",
            ir[0]
        );
    }

    #[test]
    fn symmetric_co2_stretch_is_ir_inactive_and_asymmetric_stretch_is_active() {
        // Linear symmetric O-C-O along x with fixed charges (-0.5, +1.0, -0.5).
        let numbers = [8u8, 6u8, 8u8];
        let pos = [[-1.16, 0.0, 0.0], [0.0, 0.0, 0.0], [1.16, 0.0, 0.0]];
        let k_stretch = 1.0_f64;
        let k_bend = 0.08_f64;
        let mut hess = vec![0.0_f64; 81];
        // Bond 0-1 and bond 1-2 along x
        hess[0] = k_stretch;
        hess[3] = -k_stretch;
        hess[3 * 9] = -k_stretch;
        hess[3 * 9 + 3] = 2.0 * k_stretch;
        hess[3 * 9 + 6] = -k_stretch;
        hess[6 * 9 + 3] = -k_stretch;
        hess[6 * 9 + 6] = k_stretch;
        // Bending along y and z
        for c in [1usize, 2usize] {
            hess[c * 9 + c] = k_bend;
            hess[c * 9 + (3 + c)] = -2.0 * k_bend;
            hess[c * 9 + (6 + c)] = k_bend;
            hess[(3 + c) * 9 + c] = -2.0 * k_bend;
            hess[(3 + c) * 9 + (3 + c)] = 4.0 * k_bend;
            hess[(3 + c) * 9 + (6 + c)] = -2.0 * k_bend;
            hess[(6 + c) * 9 + c] = k_bend;
            hess[(6 + c) * 9 + (3 + c)] = -2.0 * k_bend;
            hess[(6 + c) * 9 + (6 + c)] = k_bend;
        }
        let charges = [-0.5_f64, 1.0_f64, -0.5_f64];
        let mut apt = vec![[0.0_f64; 3]; 9];
        for (a, &q) in charges.iter().enumerate() {
            for c in 0..3 {
                apt[3 * a + c][c] = q;
            }
        }
        let analysis = analyze_hessian_with_dipole(
            &numbers,
            &pos,
            &hess,
            Some(&apt),
            None,
            ThermoParams::default(),
        )
        .unwrap();
        assert_eq!(analysis.frequencies_cm1.len(), 4);
        let ir = analysis.ir_intensities_km_mol.unwrap();
        // Modes sorted by ascending frequency: 2 degenerate bends, 1 symmetric stretch, 1 asymmetric stretch.
        assert!(
            ir[0] > 10.0 && (ir[0] - ir[1]).abs() < 1e-6,
            "bends: {ir:?}"
        );
        assert!(
            ir[2] < 1e-10,
            "symmetric stretch must be IR-inactive: {ir:?}"
        );
        assert!(
            ir[3] > 100.0,
            "asymmetric stretch must be IR-active: {ir:?}"
        );
    }
}
