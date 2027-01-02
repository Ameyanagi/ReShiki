//! Independent checks of the Cartesian and strain derivatives of PET energy.
use reshiki_pet::{Device, Frame, Model};

fn check_derivatives(device: Device) {
    let mut model = Model::load(std::env::var_os("RESHIKI_PET_MODEL").unwrap(), device).unwrap();
    // Left-handed triclinic cell with unwrapped oxygen. The 4.4 Å self
    // images and two O–metal images (4.367, 4.436 Å) exercise the taper.
    let cell = [[4.4, 0., 0.], [0.9, 5., 0.], [0.4, 0.6, -6.]];
    let positions = [[0.1, 0.2, 0.3], [2.05, 1.31, 0.7], [1.6, 10.5, 20.61]];
    let frame = Frame {
        numbers: &[79, 46, 8],
        positions: &positions,
        cell,
    };
    let p = model.evaluate(frame).unwrap();
    // Centered steps large enough to resolve FP32 energy differences, small
    // enough to keep every image in its original cutoff region.
    const DX: f64 = 0.002;
    const STRAIN: f64 = 0.001;
    const VOLUME: f64 = 4.4 * 5. * 6.;
    const GPA: f64 = 160.217_662_08;

    let mut probes = Vec::new();
    for i in 0..positions.len() {
        for k in 0..3 {
            for dx in [-DX, DX] {
                let mut moved = positions;
                moved[i][k] += dx;
                probes.push((moved, cell));
            }
        }
    }
    for a in 0..3 {
        for b in a..3 {
            for strain in [-STRAIN, STRAIN] {
                // Symmetric strain of both ions and lattice. Split each
                // shear equally between its two off-diagonal entries.
                let deform = |r: [f64; 3]| {
                    let mut result = r;
                    result[a] += 0.5 * strain * r[b];
                    result[b] += 0.5 * strain * r[a];
                    result
                };
                probes.push((positions.map(deform), cell.map(deform)));
            }
        }
    }
    let frames: Vec<_> = probes
        .iter()
        .map(|(pos, cell)| Frame {
            positions: pos,
            cell: *cell,
            ..frame
        })
        .collect();
    let energies = model.energies(&frames).unwrap();
    assert_eq!(energies.len(), frames.len());
    let mut differences = energies
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[minus, plus]| plus - minus);
    assert_eq!(p.forces_ev_per_ang.len(), positions.len());
    for (i, force) in p.forces_ev_per_ang.iter().enumerate() {
        for (k, &value) in force.iter().enumerate() {
            let fd = -differences.next().unwrap() / (2. * DX);
            assert!(
                (value - fd).abs() < 0.005,
                "force[{i},{k}] {value} vs {fd} eV/Å"
            );
        }
    }
    for a in 0..3 {
        for b in a..3 {
            let fd = differences.next().unwrap() * GPA / (2. * STRAIN * VOLUME);
            let value = p.stress_gpa[a][b];
            assert_eq!(value, p.stress_gpa[b][a]);
            assert!(
                (value - fd).abs() < 0.01,
                "stress[{a},{b}] {value} vs {fd} GPa"
            );
        }
    }
}

#[test]
#[ignore = "needs RESHIKI_PET_MODEL pointing to PET-OAM-L v0.1.1"]
fn cpu_derivatives() {
    check_derivatives(Device::Cpu);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "needs RESHIKI_PET_MODEL pointing to PET-OAM-L v0.1.1"]
fn metal_derivatives() {
    check_derivatives(Device::Metal);
}
