use super::*;

const PE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/examples/polymers/pe.extxyz"
));
const IPP: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/examples/polymers/ipp.extxyz"
));
const PET: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/examples/polymers/pet.extxyz"
));

fn read(input: &str) -> (Vec<u8>, Vec<[f64; 3]>, Mat3) {
    let mut lines = input.lines();
    let n = lines.next().unwrap().parse::<usize>().unwrap();
    let mut matrix = lines
        .next()
        .unwrap()
        .split('"')
        .nth(1)
        .unwrap()
        .split_whitespace();
    let cell =
        std::array::from_fn(|_| std::array::from_fn(|_| matrix.next().unwrap().parse().unwrap()));
    let (z, p) = lines
        .take(n)
        .map(|row| {
            let mut fields = row.split_whitespace();
            let z = match fields.next().unwrap() {
                "H" => 1,
                "C" => 6,
                "O" => 8,
                _ => panic!(),
            };
            (
                z,
                std::array::from_fn(|_| fields.next().unwrap().parse().unwrap()),
            )
        })
        .unzip();
    (z, p, cell)
}

#[test]
fn fixture_forces_and_stress_match_differentiated_energy() {
    for input in [PE, IPP, PET] {
        let (z, mut p, cell) = read(input);
        // Break exact crystal symmetry so every derivative is exercised.
        for (i, x) in p.iter_mut().flatten().enumerate() {
            *x += 0.012 * (i as f64 * 0.73).sin();
        }
        let mut ff = Polymer::new(&z, &p, cell).unwrap();
        let point = ff.evaluate(&p).unwrap();
        let forces = &point.forces_ev_per_ang;
        let stress = point.stress_gpa.unwrap();
        let total: DVec3 = forces.iter().map(|&f| DVec3::from_array(f)).sum();
        assert!(total.length() < 1e-10);
        let eps = 1e-5;
        for i in [0, 1, 2, 3, 4, 7, z.len() - 1] {
            for k in 0..3 {
                let mut energy = |h| {
                    let mut q = p.clone();
                    q[i][k] += h;
                    ff.evaluate(&q).unwrap().energy_ev
                };
                let force = (energy(-eps) - energy(eps)) / (2. * eps);
                assert!(
                    (force - forces[i][k]).abs() < 1e-6,
                    "atom {i}, axis {k}: {force} vs {}",
                    forces[i][k]
                );
            }
        }
        for (a, row) in stress.iter().enumerate() {
            for (b, &component) in row.iter().enumerate() {
                let energy = |h: f64| {
                    let deform = |mut x: [f64; 3]| {
                        x[b] += h * x[a];
                        x
                    };
                    let q: Vec<_> = p.iter().copied().map(deform).collect();
                    let mut strained = Polymer::new(&z, &q, cell.map(deform)).unwrap();
                    strained.evaluate(&q).unwrap().energy_ev
                };
                let expected = (energy(eps) - energy(-eps)) / (2. * eps) * GPA_PER_EV_PER_ANG3
                    / ff.cell.matrix.determinant().abs();
                assert!(
                    (expected - component).abs() < 2e-5,
                    "strain {a},{b}: {expected} vs {component}"
                );
            }
        }
    }
}

#[test]
fn forces_survive_wrapping_and_neighbor_list_rebuilds() {
    let (z, mut p, cell) = read(PET);
    let mut ff = Polymer::new(&z, &p, cell).unwrap();
    let initial = ff.evaluate(&p).unwrap();
    let reference = ff.reference.clone();
    for (i, x) in p.iter_mut().enumerate() {
        x[0] += 0.15;
        if i % 3 == 0 {
            for (xi, s) in x.iter_mut().zip(cell[1]) {
                *xi += s;
            }
        }
    }
    let wrapped = ff.evaluate(&p).unwrap();
    assert_eq!(reference, ff.reference);
    assert!((initial.energy_ev - wrapped.energy_ev).abs() < 1e-10);
    for x in &mut p {
        x[0] += 0.5;
    }
    let rebuilt = ff.evaluate(&p).unwrap();
    assert_ne!(reference, ff.reference);
    for (a, b) in initial
        .forces_ev_per_ang
        .iter()
        .flatten()
        .zip(rebuilt.forces_ev_per_ang.iter().flatten())
    {
        assert!((a - b).abs() < 1e-10);
    }
}

#[test]
fn explicit_supercell_preserves_image_specific_exclusions_and_self_images() {
    let (z, p, cell) = read(IPP);
    let mut small = Polymer::new(&z, &p, cell).unwrap();
    let a = small.evaluate(&p).unwrap();
    let mut twice = p.clone();
    twice.extend(p.iter().map(|x| std::array::from_fn(|i| x[i] + cell[2][i])));
    let mut big = cell;
    big[2] = big[2].map(|v| v * 2.);
    let mut large = Polymer::new(&z.repeat(2), &twice, big).unwrap();
    let b = large.evaluate(&twice).unwrap();
    assert!((a.energy_ev * 2. - b.energy_ev).abs() < 1e-9);
    for (x, y) in a
        .forces_ev_per_ang
        .repeat(2)
        .iter()
        .flatten()
        .zip(b.forces_ev_per_ang.iter().flatten())
    {
        assert!((x - y).abs() < 1e-10);
    }
}

#[test]
fn refuses_incomplete_or_unsupported_chemistry() {
    let (mut z, p, cell) = read(PE);
    assert!(Polymer::new(&z[1..], &p[1..], cell).is_err());
    assert!(Polymer::new(&z, &p, [[0.; 3]; 3]).is_err());
    // Removing half the hydrogens produces a three-coordinate carbon
    // chain. It must not accidentally receive the aromatic parameters.
    let (chain_z, chain_p): (Vec<_>, Vec<_>) = z
        .iter()
        .copied()
        .zip(p.iter().copied())
        .enumerate()
        .filter(|(i, _)| i % 3 != 2)
        .map(|(_, atom)| atom)
        .unzip();
    assert!(Polymer::new(&chain_z, &chain_p, cell).is_err());
    z[1] = 9;
    assert!(Polymer::new(&z, &p, cell).is_err());
}

#[test]
fn polymer_nve_conserves_total_energy_with_moving_atoms() {
    use super::super::{Cancel, MdOptions, MdTemperature, NonZeroUsize, nvt_md};

    let (z, p, cell) = read(PET);
    let mut ff = Polymer::new(&z, &p, cell).unwrap();
    let masses: Vec<_> = z
        .iter()
        .map(|v| match v {
            1 => 1.008,
            6 => 12.011,
            8 => 15.999,
            _ => unreachable!(),
        })
        .collect();
    let frames = nvt_md(
        &masses,
        p,
        Some(cell),
        &[],
        &MdOptions {
            temperature: MdTemperature::constant(300.),
            timestep_fs: 0.25,
            friction_per_fs: 0.,
            steps: 64,
            seed: 42,
        },
        NonZeroUsize::MIN,
        false,
        &Cancel::default(),
        &mut |_| {},
        |xyz| ff.evaluate(xyz),
    )
    .unwrap();
    let initial = frames[0].potential_ev + frames[0].kinetic_ev;
    for frame in frames {
        let error = (frame.potential_ev + frame.kinetic_ev - initial).abs() / z.len() as f64;
        assert!(
            error < 1e-4,
            "step {} drifted by {error} eV/atom",
            frame.step
        );
    }
}
