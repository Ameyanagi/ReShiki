use super::*;
use crate::models3d::surface::volume::Kind;
use crate::qcdata::{Frame, Orbitals};

/// The orbitals and geometry of a Molden fixture.
fn molden(name: &str) -> (Orbitals, Frame) {
    let path = format!(
        "{}/tests/fixtures/qc/cclib/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let file = crate::qcread::read(name, &std::fs::read(path).unwrap()).unwrap();
    let job = &file.jobs[0];
    let frame = job.result_step().unwrap().frame.clone();
    (job.result.clone().unwrap().orbitals.unwrap(), frame)
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).into()).collect()
}

#[test]
fn a_cube_reads_back_as_the_app_samples_the_orbital() {
    let (orbitals, frame) = molden("molden5.7_water_mp2.molden");
    let atoms = (
        frame.numbers.as_slice(),
        frame.positions_angstrom.as_slice(),
    );
    let cubes = cubes(atoms, &orbitals, &names(&["homo"]), Some(0.3), "test").unwrap();
    let [cube] = cubes.as_slice() else {
        panic!("one closed-shell cube")
    };
    assert_eq!(
        (cube.file.as_str(), cube.orbital.as_str()),
        ("homo.cube", "HOMO")
    );
    assert_eq!((cube.spin, cube.number), (None, 5));

    // The app's cube import.
    let read = crate::qcread::cube::read(&cube.file, cube.text.as_bytes()).unwrap();
    assert_eq!(read.warning, None);
    assert_eq!(read.geometry.numbers, frame.numbers);
    for (read, written) in read
        .geometry
        .positions_angstrom
        .iter()
        .zip(&frame.positions_angstrom)
    {
        for (a, b) in read.iter().zip(written) {
            assert!((a - b).abs() < 1e-6, "{a} {b}");
        }
    }
    let field = read.fields[0].data();
    assert_eq!(field.kind, Kind::Orbital);
    assert_eq!(field.lattice.size, cube.points);
    assert!((field.lattice.axes[0][0] - 0.3 * ANGSTROM_PER_BOHR).abs() < 1e-6);

    // Every grid value is ψ where the app evaluates it: to the file's six significant
    // digits, plus ψ's change over the grid's single-precision, six-decimal coordinates.
    let (basis, row) = orbitals.row(crate::qcdata::Spin::Alpha, 4).unwrap();
    let psi = orbital::OrbitalField::new(basis, row, &frame.positions_angstrom).unwrap();
    let [nx, ny, nz] = field.lattice.size;
    let mut largest = 0f32;
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let at = std::array::from_fn::<f64, 3, _>(|axis| {
                    field.lattice.origin[axis]
                        + [i, j, k]
                            .iter()
                            .zip(&field.lattice.axes)
                            .map(|(&n, a)| n as f64 * a[axis])
                            .sum::<f64>()
                });
                let expected = psi.value(at);
                let value = field.values[i + nx * (j + ny * k)];
                assert!(
                    (value - expected).abs() <= 1e-5 * expected.abs() + 1e-6,
                    "{value} {expected} at {i} {j} {k}"
                );
                largest = largest.max(expected.abs());
            }
        }
    }
    // The box holds the lobes: ψ peaks well above the app's isovalue inside it.
    assert!(largest > 0.05, "{largest}");
}

#[test]
fn an_open_shell_writes_alpha_and_beta_cubes() {
    let (orbitals, frame) = molden("molden5.7_dvb_un_sp.molden");
    let atoms = (
        frame.numbers.as_slice(),
        frame.positions_angstrom.as_slice(),
    );
    let cubes = cubes(atoms, &orbitals, &names(&["HOMO"]), Some(0.6), "test").unwrap();
    let files: Vec<_> = cubes.iter().map(|cube| cube.file.as_str()).collect();
    assert_eq!(files, ["alpha-homo.cube", "beta-homo.cube"]);
    // 35 alpha and 34 beta electrons: each spin's own HOMO.
    assert_eq!(
        cubes.iter().map(|cube| cube.number).collect::<Vec<_>>(),
        [35, 34]
    );
    assert_eq!(cubes[1].spin, Some("beta"));
    assert!(
        cubes[1]
            .text
            .starts_with("ReShiki test beta orbital HOMO (MO 34)\n")
    );
    assert_ne!(cubes[0].text, cubes[1].text);
}

#[test]
fn names_numbers_and_duplicates() {
    let (orbitals, frame) = molden("molden5.7_water_mp2.molden");
    let atoms = (
        frame.numbers.as_slice(),
        frame.positions_angstrom.as_slice(),
    );
    let written = cubes(
        atoms,
        &orbitals,
        &names(&["HOMO", "5", "LUMO+1", "homo-1", "1"]),
        Some(0.5),
        "test",
    )
    .unwrap();
    let files: Vec<_> = written.iter().map(|cube| cube.file.as_str()).collect();
    assert_eq!(
        files,
        ["homo.cube", "lumo+1.cube", "homo-1.cube", "homo-4.cube"]
    );
    assert_eq!(
        cubes(atoms, &orbitals, &names(&["LUMO+9"]), None, "test").err(),
        Some("--orbitals: LUMO+9 is not one of the 7 orbitals".into())
    );
}
