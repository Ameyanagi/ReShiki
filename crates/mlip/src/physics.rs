//! Analytical physics terms: ZBL pair repulsion, direct Coulomb electrostatics,
//! and net-force / net-torque projection for direct-force Orb models.
//!
//! Sums are accumulated in f64 for energy stability on large systems.

use crate::weights::ModelConfig;

#[inline]
fn zbl_envelope(r: f32, r_max: f32, p: i32) -> (f32, f32) {
    if r >= r_max {
        return (0.0, 0.0);
    }
    let pf = p as f32;
    let ratio = r / r_max;
    let rp_m1 = ratio.powf(pf - 1.0);
    let rp = rp_m1 * ratio;
    let rp1 = rp * ratio;
    let rp2 = rp1 * ratio;

    let env = 1.0 - ((pf + 1.0) * (pf + 2.0) * 0.5) * rp + pf * (pf + 2.0) * rp1
        - (pf * (pf + 1.0) * 0.5) * rp2;

    let inv_rmax = 1.0 / r_max;
    let d_env = (-(pf + 1.0) * (pf + 2.0) * pf * 0.5 * rp_m1 + pf * (pf + 2.0) * (pf + 1.0) * rp
        - pf * (pf + 1.0) * (pf + 2.0) * 0.5 * rp1)
        * inv_rmax;
    (env, d_env)
}

/// Compute ZBL pair repulsion energy (in f64) and forces (in f64).
///
/// Faithfully matches `orb_models.forcefield.models.pair_repulsion.ZBLBasis`
/// (including `Z_u = atomic_number + 1`).
#[allow(clippy::too_many_arguments)]
pub fn zbl_energy_and_forces(
    config: &ModelConfig,
    covalent_radii: &[f32],
    atomic_numbers: &[u8],
    senders: &[usize],
    receivers: &[usize],
    edge_vectors: &[[f32; 3]],
    edge_lengths: &[f32],
    compute_forces: bool,
) -> (f64, Vec<[f64; 3]>) {
    let (energy, forces, _) = zbl_energy_and_forces_offset(
        config,
        covalent_radii,
        atomic_numbers,
        senders,
        receivers,
        edge_vectors,
        edge_lengths,
        0,
        compute_forces,
    );
    (energy, forces)
}

/// [`zbl_energy_and_forces`] for one molecule of a disjoint supergraph whose node indices
/// start at `node_offset`, also returning the pair virial `W_αβ = Σ_e ∂E/∂v_β · v_α`
/// (`dE/dε_αβ` for a homogeneous strain, eV; zero when `compute_forces` is false).
#[allow(clippy::too_many_arguments)]
pub fn zbl_energy_and_forces_offset(
    config: &ModelConfig,
    covalent_radii: &[f32],
    atomic_numbers: &[u8],
    senders: &[usize],
    receivers: &[usize],
    edge_vectors: &[[f32; 3]],
    edge_lengths: &[f32],
    node_offset: usize,
    compute_forces: bool,
) -> (f64, Vec<[f64; 3]>, [[f64; 3]; 3]) {
    let n_atoms = atomic_numbers.len();
    let is_mean = config.zbl_node_aggregation == "mean";
    let scale = if is_mean { 1.0 / (n_atoms as f64) } else { 1.0 };

    let mut energy_sum = 0.0_f64;
    let mut forces = if compute_forces {
        vec![[0.0_f64; 3]; n_atoms]
    } else {
        Vec::new()
    };
    let mut virial = [[0.0_f64; 3]; 3];

    for e in 0..senders.len() {
        let s = senders[e] - node_offset;
        let r = receivers[e] - node_offset;
        let z_u = (atomic_numbers[s] as usize) + 1;
        let z_v = (atomic_numbers[r] as usize) + 1;
        let z_uf = z_u as f32;
        let z_vf = z_v as f32;

        let r_max = covalent_radii[z_u] + covalent_radii[z_v];
        let dist = edge_lengths[e];
        if dist >= r_max {
            continue;
        }

        let a = config.zbl_a_prefactor * 0.529
            / (z_uf.powf(config.zbl_a_exp) + z_vf.powf(config.zbl_a_exp));
        let r_over_a = dist / a;

        let mut phi = 0.0_f32;
        let mut dphi_dr_over_a = 0.0_f32;
        for i in 0..4 {
            let ex = (-config.zbl_d[i] * r_over_a).exp();
            phi += config.zbl_c[i] * ex;
            dphi_dr_over_a -= config.zbl_d[i] * config.zbl_c[i] * ex;
        }

        let coul = 14.3996_f32 * z_uf * z_vf / dist;
        let v_raw = coul * phi;
        let (env, d_env) = zbl_envelope(dist, r_max, config.zbl_p);
        let v_edge = 0.5 * v_raw * env;
        energy_sum += v_edge as f64;

        if compute_forces {
            let dphi_dr = dphi_dr_over_a / a;
            let dv_dr_raw = -coul / dist * phi + coul * dphi_dr;
            let dv_dr = 0.5 * (dv_dr_raw * env + v_raw * d_env);
            let f_mag = -(dv_dr as f64) * scale;
            let inv_d = 1.0 / (dist as f64);
            let v = edge_vectors[e];
            let fx = f_mag * (v[0] as f64) * inv_d;
            let fy = f_mag * (v[1] as f64) * inv_d;
            let fz = f_mag * (v[2] as f64) * inv_d;

            forces[s][0] -= fx;
            forces[s][1] -= fy;
            forces[s][2] -= fz;
            forces[r][0] += fx;
            forces[r][1] += fy;
            forces[r][2] += fz;

            // ∂E/∂v = -f along the edge, so W_αβ = -v_α f_β.
            let fv = [fx, fy, fz];
            for (row, &v_a) in virial.iter_mut().zip(&v) {
                for (w, &f_b) in row.iter_mut().zip(&fv) {
                    *w -= (v_a as f64) * f_b;
                }
            }
        }
    }

    (energy_sum * scale, forces, virial)
}

/// Non-periodic bare 1/r direct Coulomb energy (f64) and derivatives wrt charges & positions.
///
/// `E = (k / 2) * sum_{i != j} q_i * q_j / r_ij`
pub fn direct_coulomb_fwd_bwd(
    k_coulomb: f32,
    charges: &[f32],
    positions_ang: &[[f64; 3]],
    compute_grad: bool,
) -> (f64, Vec<f32>, Vec<[f64; 3]>) {
    let n = charges.len();
    let k = k_coulomb as f64;
    let mut energy_sum = 0.0_f64;
    let mut d_q = if compute_grad {
        vec![0.0_f64; n]
    } else {
        Vec::new()
    };
    let mut d_pos = if compute_grad {
        vec![[0.0_f64; 3]; n]
    } else {
        Vec::new()
    };

    for i in 0..n {
        let qi = charges[i] as f64;
        let pi = positions_ang[i];
        for j in (i + 1)..n {
            let qj = charges[j] as f64;
            let pj = positions_ang[j];
            let dx = pi[0] - pj[0];
            let dy = pi[1] - pj[1];
            let dz = pi[2] - pj[2];
            let r2 = dx * dx + dy * dy + dz * dz;
            let r = r2.sqrt();
            let inv_r = 1.0 / r;
            let qiqj = qi * qj;
            energy_sum += qiqj * inv_r;

            if compute_grad {
                d_q[i] += k * qj * inv_r;
                d_q[j] += k * qi * inv_r;
                let coeff = -k * qiqj * inv_r / r2;
                let gx = coeff * dx;
                let gy = coeff * dy;
                let gz = coeff * dz;
                d_pos[i][0] += gx;
                d_pos[i][1] += gy;
                d_pos[i][2] += gz;
                d_pos[j][0] -= gx;
                d_pos[j][1] -= gy;
                d_pos[j][2] -= gz;
            }
        }
    }

    let d_q_f32 = d_q.into_iter().map(|v| v as f32).collect();
    (k * energy_sum, d_q_f32, d_pos)
}

/// Remove net force and net torque for non-PBC direct-force predictions.
pub fn remove_net_force_and_torque(positions_ang: &[[f64; 3]], forces: &mut [[f64; 3]]) {
    let n = positions_ang.len();
    if n == 0 {
        return;
    }
    let nf = n as f64;

    let mut mean_f = [0.0_f64; 3];
    for f in forces.iter() {
        mean_f[0] += f[0];
        mean_f[1] += f[1];
        mean_f[2] += f[2];
    }
    mean_f[0] /= nf;
    mean_f[1] /= nf;
    mean_f[2] /= nf;
    for f in forces.iter_mut() {
        f[0] -= mean_f[0];
        f[1] -= mean_f[1];
        f[2] -= mean_f[2];
    }

    if n < 2 {
        return;
    }

    let mut com = [0.0_f64; 3];
    for p in positions_ang {
        com[0] += p[0];
        com[1] += p[1];
        com[2] += p[2];
    }
    com[0] /= nf;
    com[1] /= nf;
    com[2] /= nf;

    let mut tau = [0.0_f64; 3];
    let mut s_sum = 0.0_f64;
    let mut outer = [[0.0_f64; 3]; 3];
    let mut rel = Vec::with_capacity(n);

    for i in 0..n {
        let r = [
            positions_ang[i][0] - com[0],
            positions_ang[i][1] - com[1],
            positions_ang[i][2] - com[2],
        ];
        rel.push(r);
        let f = forces[i];
        tau[0] += r[1] * f[2] - r[2] * f[1];
        tau[1] += r[2] * f[0] - r[0] * f[2];
        tau[2] += r[0] * f[1] - r[1] * f[0];

        s_sum += r[0] * r[0] + r[1] * r[1] + r[2] * r[2];
        for a in 0..3 {
            for b in 0..3 {
                outer[a][b] += r[a] * r[b];
            }
        }
    }

    let m = [
        [outer[0][0] - s_sum, outer[0][1], outer[0][2]],
        [outer[1][0], outer[1][1] - s_sum, outer[1][2]],
        [outer[2][0], outer[2][1], outer[2][2] - s_sum],
    ];
    let b = [-tau[0], -tau[1], -tau[2]];
    let mu = solve_3x3_or_pinv(m, b);

    for i in 0..n {
        let r = rel[i];
        forces[i][0] += r[1] * mu[2] - r[2] * mu[1];
        forces[i][1] += r[2] * mu[0] - r[0] * mu[2];
        forces[i][2] += r[0] * mu[1] - r[1] * mu[0];
    }
}

fn solve_3x3_or_pinv(m: [[f64; 3]; 3], b: [f64; 3]) -> [f64; 3] {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det.abs() > 1e-12 {
        let inv_det = 1.0 / det;
        let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
        let c01 = -(m[1][0] * m[2][2] - m[1][2] * m[2][0]);
        let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
        let c10 = -(m[0][1] * m[2][2] - m[0][2] * m[2][1]);
        let c11 = m[0][0] * m[2][2] - m[0][2] * m[2][0];
        let c12 = -(m[0][0] * m[2][1] - m[0][1] * m[2][0]);
        let c20 = m[0][1] * m[1][2] - m[0][2] * m[1][1];
        let c21 = -(m[0][0] * m[1][2] - m[0][2] * m[1][0]);
        let c22 = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        return [
            inv_det * (c00 * b[0] + c10 * b[1] + c20 * b[2]),
            inv_det * (c01 * b[0] + c11 * b[1] + c21 * b[2]),
            inv_det * (c02 * b[0] + c12 * b[1] + c22 * b[2]),
        ];
    }

    let mut mat = faer::Mat::<f64>::zeros(3, 3);
    for i in 0..3 {
        for j in 0..3 {
            mat[(i, j)] = m[i][j];
        }
    }
    let evd = mat.self_adjoint_eigen(faer::Side::Lower).unwrap();
    let vals = evd.S().column_vector();
    let vecs = evd.U();
    let mut mu = [0.0_f64; 3];
    for k in 0..3 {
        let lam = vals[k];
        if lam.abs() > 1e-10 {
            let dot = vecs[(0, k)] * b[0] + vecs[(1, k)] * b[1] + vecs[(2, k)] * b[2];
            let coeff = dot / lam;
            for i in 0..3 {
                mu[i] += coeff * vecs[(i, k)];
            }
        }
    }
    mu
}
