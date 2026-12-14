use super::*;

const MORSE_D: f64 = 0.4;
const MORSE_A: f64 = 1.4;
const MORSE_R0: f64 = 2.6;
const CUTOFF: f64 = 6.0;

/// Shifted-force Morse pair energy and `dφ/dr`, smooth at the cutoff.
fn pair(r: f64) -> (f64, f64) {
    let morse = |r: f64| {
        let e = (-MORSE_A * (r - MORSE_R0)).exp();
        (
            MORSE_D * ((1.0 - e) * (1.0 - e) - 1.0),
            2.0 * MORSE_D * MORSE_A * e * (1.0 - e),
        )
    };
    let (ec, dc) = morse(CUTOFF);
    let (e, d) = morse(r);
    (e - ec - (r - CUTOFF) * dc, d - dc)
}

/// Periodic Morse crystal with the same virial stress convention as the MLIP:
/// `σ_αβ = (1/V) Σ_edges v_α ∂E/∂v_β`, in GPa.
fn morse_crystal(positions: &[[f64; 3]], cell: Mat3) -> Point {
    let cross = |u: [f64; 3], v: [f64; 3]| {
        [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ]
    };
    let vol = volume(cell);
    let images = |u, v| (CUTOFF * norm(&cross(u, v)) / vol).ceil() as i32 + 2;
    let range = [
        images(cell[1], cell[2]),
        images(cell[2], cell[0]),
        images(cell[0], cell[1]),
    ];
    let n = positions.len();
    let mut energy = 0.0;
    let mut forces = vec![[0.0; 3]; n];
    let mut virial = [[0.0; 3]; 3];
    for i in 0..n {
        for j in 0..n {
            for p in -range[0]..=range[0] {
                for q in -range[1]..=range[1] {
                    for s in -range[2]..=range[2] {
                        if i == j && p == 0 && q == 0 && s == 0 {
                            continue;
                        }
                        let shift = row_mul(&[p as f64, q as f64, s as f64], &cell);
                        let v: [f64; 3] =
                            std::array::from_fn(|k| positions[j][k] - positions[i][k] + shift[k]);
                        let r = norm(&v);
                        if r >= CUTOFF {
                            continue;
                        }
                        let (e, de) = pair(r);
                        energy += 0.5 * e;
                        let g = v.map(|x| 0.5 * de * x / r);
                        for k in 0..3 {
                            forces[j][k] -= g[k];
                            forces[i][k] += g[k];
                            for l in 0..3 {
                                virial[k][l] += v[k] * g[l];
                            }
                        }
                    }
                }
            }
        }
    }
    Point {
        energy_ev: energy,
        forces_ev_per_ang: forces,
        stress_gpa: Some(virial.map(|row| row.map(|w| w / vol * GPA_PER_EV_PER_ANG3))),
    }
}

fn cartesian(frac: &[[f64; 3]], cell: Mat3) -> Vec<[f64; 3]> {
    frac.iter().map(|f| row_mul(f, &cell)).collect()
}

fn fcc(a: f64) -> (Vec<[f64; 3]>, Mat3) {
    let cell = [[a, 0.0, 0.0], [0.0, a, 0.0], [0.0, 0.0, a]];
    let frac = [
        [0.0, 0.0, 0.0],
        [0.5, 0.5, 0.0],
        [0.5, 0.0, 0.5],
        [0.0, 0.5, 0.5],
    ];
    (cartesian(&frac, cell), cell)
}

#[test]
fn test_crystal_stress_matches_strain_derivative() {
    let (mut positions, cell) = fcc(3.4);
    positions[1][0] += 0.07;
    positions[2][1] -= 0.04;
    let stress = morse_crystal(&positions, cell).stress_gpa.unwrap();
    let eps = 1e-5;
    for (a, b) in [(0, 0), (2, 2), (0, 1), (1, 2)] {
        let energy = |sign: f64| {
            let mut d = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            d[a][b] += 0.5 * sign * eps;
            d[b][a] += 0.5 * sign * eps;
            let strained: Vec<_> = positions.iter().map(|r| row_mul(r, &d)).collect();
            morse_crystal(&strained, mat_mul(&cell, &d)).energy_ev
        };
        let fd = (energy(1.0) - energy(-1.0)) / (2.0 * eps * volume(cell)) * GPA_PER_EV_PER_ANG3;
        assert!(
            (stress[a][b] - fd).abs() < 1e-4 * fd.abs().max(1.0),
            "σ[{a}][{b}] {} vs FD {fd}",
            stress[a][b]
        );
    }
}

#[test]
fn pressurized_bulk_relaxes_to_zero_pressure() {
    // Equilibrium a ≈ 3.28 Å for this potential; 3.2 Å is under ~15 GPa.
    let (mut positions, cell) = fcc(3.2);
    positions[1][0] += 0.06;
    positions[3][2] -= 0.04;
    let opts = CellOptOptions {
        is_slab: false,
        fmax_ev_per_ang: 0.01,
        smax_gpa: 0.02,
        max_steps: 600,
    };
    let mut seen = 0;
    let (converged, frames) = cell_opt(
        positions,
        cell,
        &[],
        &opts,
        &Cancel::default(),
        &mut |_| seen += 1,
        |r, c| Ok(morse_crystal(r, c)),
    )
    .unwrap();
    let first = &frames[0];
    let last = frames.last().unwrap();
    assert!(first.pressure_gpa > 1.0, "start {} GPa", first.pressure_gpa);
    assert!(converged, "not converged after {} steps", last.step);
    assert_eq!(seen, frames.len());
    assert!(last.pressure_gpa.abs() < opts.smax_gpa);
    assert!(last.stress_max_gpa <= opts.smax_gpa);
    assert!(last.fmax_ev_per_ang <= opts.fmax_ev_per_ang);
    assert!(volume(last.cell_ang) > 1.05 * volume(cell));
    assert!(last.energy_ev < first.energy_ev);
    // Each accepted step stays within the strain cap.
    for pair in frames.windows(2) {
        let (a0, a1) = (pair[0].cell_ang[0][0], pair[1].cell_ang[0][0]);
        assert!((a1 / a0 - 1.0).abs() <= MAX_STRAIN_STEP + 1e-12);
    }
}

#[test]
fn slab_relaxes_in_plane_and_keeps_vacuum_axis_and_frozen_heights() {
    // fcc(001) slab, 4 layers × 2 atoms, compressed in plane, 20 Å c axis.
    let a = 3.15;
    let cell = [[a, 0.0, 0.0], [0.0, a, 0.0], [0.0, 0.0, 20.0]];
    let mut positions = Vec::new();
    for layer in 0..4 {
        let z = 2.0 + layer as f64 * 0.5 * 3.5;
        let sites: [[f64; 2]; 2] = if layer % 2 == 0 {
            [[0.0, 0.0], [0.5, 0.5]]
        } else {
            [[0.5, 0.0], [0.0, 0.5]]
        };
        for [u, v] in sites {
            positions.push([u * a, v * a, z]);
        }
    }
    positions[6][0] += 0.05;
    let fixed = [0, 1, 2, 3];
    let opts = CellOptOptions {
        is_slab: true,
        fmax_ev_per_ang: 0.01,
        smax_gpa: 0.02,
        max_steps: 800,
    };
    let (converged, frames) = cell_opt(
        positions.clone(),
        cell,
        &fixed,
        &opts,
        &Cancel::default(),
        &mut |_| {},
        |r, c| Ok(morse_crystal(r, c)),
    )
    .unwrap();
    let last = frames.last().unwrap();
    assert!(converged, "not converged after {} steps", last.step);
    assert_eq!(last.cell_ang[2], cell[2], "c vector must be preserved");
    assert_eq!(last.cell_ang[0][2], 0.0);
    assert_eq!(last.cell_ang[1][2], 0.0);
    assert!(
        last.cell_ang[0][0] > a + 0.05,
        "in-plane a = {}",
        last.cell_ang[0][0]
    );
    for &i in &fixed {
        assert_eq!(last.positions_ang[i][2], positions[i][2]);
        // Frozen atoms keep their fractional in-plane coordinates.
        let frac = |r: &[f64; 3], cell: &Mat3| [r[0] / cell[0][0], r[1] / cell[1][1]];
        let (frac0, frac1) = (
            frac(&positions[i], &cell),
            frac(&last.positions_ang[i], &last.cell_ang),
        );
        assert!((frac0[0] - frac1[0]).abs() < 1e-9 && (frac0[1] - frac1[1]).abs() < 1e-9);
    }
}

#[test]
fn rotated_slab_preserves_tilted_vacuum_vector_and_relaxes_in_plane() {
    // Rotate the axis-aligned fcc(001) slab by 45° around Y so a=(a/√2,0,a/√2), c=(-c/√2,0,c/√2).
    let a = 3.15;
    let c_len = 20.0;
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let rot = |v: [f64; 3]| [s * v[0] - s * v[2], v[1], s * v[0] + s * v[2]];
    let cell = [
        rot([a, 0.0, 0.0]),
        rot([0.0, a, 0.0]),
        rot([0.0, 0.0, c_len]),
    ];
    let normal = rot([0.0, 0.0, 1.0]);
    let mut positions = Vec::new();
    for layer in 0..4 {
        let z = 2.0 + layer as f64 * 0.5 * 3.5;
        let sites: [[f64; 2]; 2] = if layer % 2 == 0 {
            [[0.0, 0.0], [0.5, 0.5]]
        } else {
            [[0.5, 0.0], [0.0, 0.5]]
        };
        for [u, v] in sites {
            positions.push(rot([u * a, v * a, z]));
        }
    }
    let fixed = [0, 1, 2, 3];
    let opts = CellOptOptions {
        is_slab: true,
        fmax_ev_per_ang: 0.01,
        smax_gpa: 0.02,
        max_steps: 800,
    };
    let (converged, frames) = cell_opt(
        positions.clone(),
        cell,
        &fixed,
        &opts,
        &Cancel::default(),
        &mut |_| {},
        |r, c| Ok(morse_crystal(r, c)),
    )
    .unwrap();
    let last = frames.last().unwrap();
    assert!(
        converged,
        "rotated slab did not converge after {} steps",
        last.step
    );
    assert_eq!(
        last.cell_ang[2], cell[2],
        "tilted c vector must be preserved verbatim"
    );
    // In-plane vectors must stay orthogonal to the original slab normal and expand.
    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    assert!(dot(last.cell_ang[0], normal).abs() < 1e-12);
    assert!(dot(last.cell_ang[1], normal).abs() < 1e-12);
    assert!(norm(&last.cell_ang[0]) > a + 0.05);
    assert!(norm(&last.cell_ang[1]) > a + 0.05);
    for &i in &fixed {
        let h0 = dot(positions[i], normal);
        let h1 = dot(last.positions_ang[i], normal);
        assert!(
            (h1 - h0).abs() < 1e-10,
            "frozen slab-normal height drifted: {h0} -> {h1}"
        );
    }
}

#[test]
fn oblique_slab_stress_matches_fixed_c_strain_derivative() {
    let cell = [[3.4, 0.0, 0.0], [0.5, 3.2, 0.0], [2.0, -1.0, 20.0]];
    let frac = [[0.1, 0.2, 0.1], [0.45, 0.55, 0.18]];
    let point = morse_crystal(&cartesian(&frac, cell), cell);
    let stress = slab_stress(&slab_frame(cell).unwrap(), &point.stress_gpa.unwrap());
    let eps = 1e-5;
    for (i, j) in [(0, 0), (1, 1), (0, 1)] {
        let energy = |step: f64| {
            let mut trial = cell;
            for k in 0..2 {
                trial[k][j] += 0.5 * step * cell[k][i];
                trial[k][i] += 0.5 * step * cell[k][j];
            }
            morse_crystal(&cartesian(&frac, trial), trial).energy_ev
        };
        let fd = (energy(eps) - energy(-eps)) / (2.0 * eps * volume(cell)) * GPA_PER_EV_PER_ANG3;
        assert!(
            (stress[i][j] - fd).abs() < 1e-6,
            "σ[{i}][{j}] {} vs FD {fd}",
            stress[i][j]
        );
    }
}

#[test]
fn oblique_slab_keeps_frozen_fractional_coordinates() {
    // The slab spans the yz plane and c has components along both in-plane axes.
    let cell = [[0.0, 3.4, 0.0], [0.0, 0.5, 3.2], [20.0, 2.0, -1.0]];
    let frac = [[0.1, 0.2, 0.1], [0.45, 0.55, 0.18]];
    let (_, frames) = cell_opt(
        cartesian(&frac, cell),
        cell,
        &[0, 1],
        &CellOptOptions {
            is_slab: true,
            max_steps: 3,
            ..Default::default()
        },
        &Cancel::default(),
        &mut |_| {},
        |r, c| Ok(morse_crystal(r, c)),
    )
    .unwrap();
    assert_ne!(frames.last().unwrap().cell_ang, cell);
    for frame in &frames {
        assert_eq!(frame.cell_ang[2], cell[2]);
        for (r, f) in frame.positions_ang.iter().zip(&frac) {
            let expected = row_mul(f, &frame.cell_ang);
            assert!(r.iter().zip(expected).all(|(x, y)| (x - y).abs() < 1e-10));
        }
    }
}

#[test]
fn cell_opt_needs_a_stress_and_honours_cancellation() {
    let (positions, cell) = fcc(3.3);
    let no_stress = cell_opt(
        positions.clone(),
        cell,
        &[],
        &CellOptOptions::default(),
        &Cancel::default(),
        &mut |_| {},
        |r, c| {
            Ok(Point {
                stress_gpa: None,
                ..morse_crystal(r, c)
            })
        },
    );
    assert!(no_stress.is_err());

    let cancel = Cancel::default();
    let result = cell_opt(
        positions,
        cell,
        &[],
        &CellOptOptions::default(),
        &cancel,
        &mut |frame| {
            if frame.step == 2 {
                cancel.cancel();
            }
        },
        |r, c| Ok(morse_crystal(r, c)),
    );
    assert_eq!(result.unwrap_err().to_string(), "Calculation canceled");
}

/// Independent harmonic tethers `E = Σ k/2 |r - r0|²`.
fn tethers(positions: &[[f64; 3]], k: f64) -> Point {
    let mut energy = 0.0;
    let forces = positions
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let r0 = [i as f64 * 3.0, 0.0, 0.0];
            let d: [f64; 3] = std::array::from_fn(|c| r[c] - r0[c]);
            energy += 0.5 * k * (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
            d.map(|x| -k * x)
        })
        .collect();
    Point {
        energy_ev: energy,
        forces_ev_per_ang: forces,
        stress_gpa: None,
    }
}

fn line(n: usize) -> Vec<[f64; 3]> {
    (0..n).map(|i| [i as f64 * 3.0, 0.0, 0.0]).collect()
}

#[test]
fn dynamics_keeps_every_atom_of_a_full_scientific_frame() {
    let count = reshiki_qcdata::MAX_FRAME_ATOMS;
    let frames = nvt_md(
        &vec![12.; count],
        line(count),
        None,
        &[],
        &MdOptions {
            temperature_k: 300.,
            timestep_fs: 0.5,
            friction_per_fs: 0.01,
            steps: 2,
            seed: 7,
        },
        &Cancel::default(),
        &mut |_| {},
        |r| Ok(tethers(r, 5.0)),
    )
    .unwrap();
    assert_eq!(frames.len(), 3);
    for frame in frames {
        assert_eq!(frame.positions_ang.len(), count);
        assert_eq!(frame.forces_ev_per_ang.len(), count);
        assert!(frame.temperature_k.is_finite());
    }
}

#[test]
fn velocity_verlet_limit_conserves_energy() {
    let opts = MdOptions {
        temperature_k: 300.0,
        timestep_fs: 0.5,
        friction_per_fs: 0.0,
        steps: 2000,
        seed: 7,
    };
    let frames = nvt_md(
        &[12.0; 8],
        line(8),
        None,
        &[],
        &opts,
        &Cancel::default(),
        &mut |_| {},
        |r| Ok(tethers(r, 5.0)),
    )
    .unwrap();
    assert_eq!(frames.len(), opts.steps + 1);
    assert_eq!(frames[10].time_fs, 5.0);
    let total = |f: &MdFrame| f.potential_ev + f.kinetic_ev;
    let e0 = total(&frames[0]);
    let drift = frames
        .iter()
        .map(|f| (total(f) - e0).abs())
        .fold(0.0, f64::max);
    assert!(drift < 2e-3, "NVE energy drift {drift} eV");
    // Maxwell–Boltzmann start without centre-of-mass drift: 3N − 3 degrees of freedom.
    assert!((frames[0].temperature_k - 300.0).abs() < 200.0);
    assert!(frames.iter().all(|f| f.pressure_gpa.is_none()));
}

#[test]
fn langevin_thermostat_samples_the_target_temperature() {
    let n = 64;
    let target = 500.0;
    let opts = MdOptions {
        temperature_k: target,
        timestep_fs: 1.0,
        friction_per_fs: 0.05,
        steps: 6000,
        seed: 42,
    };
    let frames = nvt_md(
        &[12.0; 64],
        line(n),
        None,
        &[],
        &opts,
        &Cancel::default(),
        &mut |_| {},
        |r| Ok(tethers(r, 5.0)),
    )
    .unwrap();
    let tail = &frames[1000..];
    let mean_t = tail.iter().map(|f| f.temperature_k).sum::<f64>() / tail.len() as f64;
    assert!(
        (mean_t / target - 1.0).abs() < 0.05,
        "mean temperature {mean_t} K"
    );
    // Equipartition of the harmonic potential energy: <U> = 3N kT / 2.
    let mean_u = tail.iter().map(|f| f.potential_ev).sum::<f64>() / tail.len() as f64;
    let expected = 1.5 * n as f64 * BOLTZMANN_EV_PER_K * target;
    assert!(
        (mean_u / expected - 1.0).abs() < 0.05,
        "mean potential {mean_u} eV vs {expected} eV"
    );
}

#[test]
fn periodic_md_keeps_frozen_atoms_still_and_reports_pressure() {
    let (positions, cell) = fcc(3.55);
    let fixed = [0];
    let opts = MdOptions {
        temperature_k: 300.0,
        timestep_fs: 1.0,
        friction_per_fs: 0.01,
        steps: 50,
        seed: 1,
    };
    let frames = nvt_md(
        &[63.5; 4],
        positions.clone(),
        Some(cell),
        &fixed,
        &opts,
        &Cancel::default(),
        &mut |_| {},
        |r| Ok(morse_crystal(r, cell)),
    )
    .unwrap();
    for frame in &frames {
        assert_eq!(frame.positions_ang[0], positions[0]);
        assert!(frame.pressure_gpa.is_some_and(f64::is_finite));
    }
    let last = frames.last().unwrap();
    assert!((1..4).all(|i| last.positions_ang[i] != positions[i]));
    assert!(last.temperature_k > 0.0);
}

#[test]
fn md_is_deterministic_per_seed_and_free_of_drift() {
    let run = |seed| {
        nvt_md(
            &[1.008, 12.0, 16.0],
            line(3),
            None,
            &[],
            &MdOptions {
                temperature_k: 300.0,
                timestep_fs: 1.0,
                friction_per_fs: 0.0,
                steps: 100,
                seed,
            },
            &Cancel::default(),
            &mut |_| {},
            // A force-free gas keeps its centre of mass still.
            |r| {
                Ok(Point {
                    energy_ev: 0.0,
                    forces_ev_per_ang: vec![[0.0; 3]; r.len()],
                    stress_gpa: None,
                })
            },
        )
        .unwrap()
    };
    let (a, b, c) = (run(3), run(3), run(4));
    let last = |frames: &[MdFrame]| frames.last().unwrap().positions_ang.clone();
    assert_eq!(last(&a), last(&b));
    assert_ne!(last(&a), last(&c));
    let masses = [1.008, 12.0, 16.0];
    let com = |p: &[[f64; 3]]| -> [f64; 3] {
        std::array::from_fn(|k| p.iter().zip(&masses).map(|(r, m)| r[k] * m).sum::<f64>())
    };
    let (start, end) = (com(&a[0].positions_ang), com(&last(&a)));
    for k in 0..3 {
        assert!((start[k] - end[k]).abs() < 1e-9);
    }
}

#[test]
fn md_cancels_between_steps_and_rejects_bad_options() {
    let cancel = Cancel::default();
    let mut seen = 0;
    let result = nvt_md(
        &[12.0; 2],
        line(2),
        None,
        &[],
        &MdOptions {
            temperature_k: 300.0,
            timestep_fs: 1.0,
            friction_per_fs: 0.01,
            steps: 100,
            seed: 0,
        },
        &cancel,
        &mut |frame| {
            seen += 1;
            if frame.step == 3 {
                cancel.cancel();
            }
        },
        |r| Ok(tethers(r, 1.0)),
    );
    assert_eq!(result.unwrap_err().to_string(), "Calculation canceled");
    assert_eq!(seen, 4);

    let bad = nvt_md(
        &[12.0],
        line(1),
        None,
        &[],
        &MdOptions {
            temperature_k: 300.0,
            timestep_fs: 0.0,
            friction_per_fs: 0.01,
            steps: 1,
            seed: 0,
        },
        &Cancel::default(),
        &mut |_| {},
        |r| Ok(tethers(r, 1.0)),
    );
    assert!(bad.is_err());
}

/// Cell + ions and NVT MD through a real worker on Orb-v3 OMat. Run with a worker
/// built with `--features engine,mlip`:
/// `RESHIKI_XTB_EXECUTABLE=<worker> RESHIKI_MLIP_TEST_WEIGHTS=<orb-v3-conservative-20-omat.safetensors>
/// cargo test -p reshiki-xtb-jobs worker_cell_opt_and_md -- --ignored`.
#[test]
#[ignore = "needs a worker built with engine+mlip and Orb-v3 OMat weights"]
fn worker_cell_opt_and_md_on_orb_v3_omat() {
    use reshiki_xtb_worker::protocol::{Conventions, Method, MlipDevice, MlipOpen};
    let executable = std::path::PathBuf::from(
        std::env::var_os("RESHIKI_XTB_EXECUTABLE").expect("RESHIKI_XTB_EXECUTABLE"),
    );
    let weights = std::env::var("RESHIKI_MLIP_TEST_WEIGHTS").expect("RESHIKI_MLIP_TEST_WEIGHTS");
    // CsPbI3 compressed from a ≈ 6.4 Å.
    let a = 6.1;
    let cell = [[a, 0.0, 0.0], [0.0, a, 0.0], [0.0, 0.0, a]];
    let frac = [
        [0.01, 0.0, 0.0],
        [0.5, 0.5, 0.5],
        [0.5, 0.5, 0.0],
        [0.5, 0.0, 0.5],
        [0.0, 0.5, 0.5],
    ];
    let job = Job {
        optimize: true,
        frequencies: false,
        masses: None,
        isotope_labels: vec![],
        numbers: vec![55, 82, 53, 53, 53],
        positions: cartesian(&frac, cell),
        charge: 0,
        uhf: 0,
        method: Method::Mlip,
        conventions: Conventions::Axtb,
        scf: Default::default(),
        solvent: None,
        threads: 2,
        fixed: vec![],
        tight: false,
        topology: None,
        mlip: Some(MlipOpen {
            weights_path: weights,
            model_id: "orb-v3-conservative-20-omat".into(),
            model_name: "Orb-v3 OMat".into(),
            weights_sha256: None,
            device: MlipDevice::Auto,
            low_memory: false,
            electronic_properties: None,
            cell_ang: Some(cell),
        }),
        max_steps: None,
        properties: None,
        thermo: Default::default(),
    };
    let cancel = Cancel::default();
    let opts = CellOptOptions {
        is_slab: false,
        fmax_ev_per_ang: 0.03,
        smax_gpa: 0.05,
        max_steps: 300,
    };
    // Alternate ordinary and Studio jobs through the shared MLIP host.
    let mut single = job.clone();
    single.optimize = false;
    let initial = crate::run::run(&executable, single.clone(), &cancel, |_| {}).unwrap();
    let mut fixed_cell = job.clone();
    fixed_cell.max_steps = Some(2);
    let (report, gradients) =
        crate::run::run_with_step_gradients(&executable, fixed_cell, &cancel, |_| {}).unwrap();
    assert!(gradients.len() > 1);
    assert_eq!(gradients.len(), report.energies.len());
    assert!((initial.energy - report.energies[0]).abs() < 1e-6);
    assert!(gradients.iter().all(|step| {
        step.gradient.len() == job.numbers.len() && step.max_projected_gradient.is_finite()
    }));
    assert_eq!(
        &gradients.last().unwrap().gradient,
        report.computed.gradient.as_ref().unwrap()
    );
    let reopened = crate::run::run(&executable, single, &cancel, |_| {}).unwrap();
    assert!((initial.energy - reopened.energy).abs() < 1e-6);

    let report = run_cell_opt(&executable, job.clone(), opts, &cancel, |_| {}).unwrap();
    let (first, last) = (&report.frames[0], report.frames.last().unwrap());
    assert!(first.pressure_gpa > 0.5, "start {} GPa", first.pressure_gpa);
    assert!(report.converged, "not converged after {} steps", last.step);
    assert!(last.pressure_gpa.abs() < opts.smax_gpa);
    assert!(last.cell_ang[0][0] > a);

    let md = run_nvt_md(
        &executable,
        job,
        MdOptions {
            temperature_k: 300.0,
            timestep_fs: 2.0,
            friction_per_fs: 0.02,
            steps: 20,
            seed: 11,
        },
        &cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(md.frames.len(), 21);
    assert!(
        md.frames
            .iter()
            .all(|f| f.pressure_gpa.is_some_and(f64::is_finite))
    );
}
