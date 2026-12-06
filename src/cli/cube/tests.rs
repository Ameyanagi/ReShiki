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

fn text(dir: &Path, cube: &Cube) -> String {
    std::fs::read_to_string(dir.join(&cube.file)).unwrap()
}

/// The folder holds only these files: the staging folder is gone.
fn listing(dir: &Path) -> Vec<String> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    files
}

#[test]
fn a_cube_reads_back_as_the_app_samples_the_orbital() {
    let (orbitals, frame) = molden("molden5.7_water_mp2.molden");
    let atoms = (
        frame.numbers.as_slice(),
        frame.positions_angstrom.as_slice(),
    );
    let dir = tempfile::tempdir().unwrap();
    let cubes = write(
        dir.path(),
        atoms,
        &orbitals,
        &names(&["homo"]),
        Some(0.3),
        "test",
        &mut std::io::sink(),
    )
    .unwrap();
    assert_eq!(listing(dir.path()), ["homo.cube"]);
    let [cube] = cubes.as_slice() else {
        panic!("one closed-shell cube")
    };
    assert_eq!(
        (cube.file.as_str(), cube.orbital.as_str()),
        ("homo.cube", "HOMO")
    );
    assert_eq!((cube.spin, cube.number), (None, 5));

    // The app's cube import.
    let read = crate::qcread::cube::read(&cube.file, text(dir.path(), cube).as_bytes()).unwrap();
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
    let dir = tempfile::tempdir().unwrap();
    let cubes = write(
        dir.path(),
        atoms,
        &orbitals,
        &names(&["HOMO"]),
        Some(0.6),
        "test",
        &mut std::io::sink(),
    )
    .unwrap();
    let files: Vec<_> = cubes.iter().map(|cube| cube.file.as_str()).collect();
    assert_eq!(files, ["alpha-homo.cube", "beta-homo.cube"]);
    // 35 alpha and 34 beta electrons: each spin's own HOMO.
    assert_eq!(
        cubes.iter().map(|cube| cube.number).collect::<Vec<_>>(),
        [35, 34]
    );
    assert_eq!(cubes[1].spin, Some("beta"));
    assert!(text(dir.path(), &cubes[1]).starts_with("ReShiki test beta orbital HOMO (MO 34)\n"));
    assert_ne!(text(dir.path(), &cubes[0]), text(dir.path(), &cubes[1]));
}

#[test]
fn names_numbers_and_duplicates() {
    let (orbitals, frame) = molden("molden5.7_water_mp2.molden");
    let atoms = (
        frame.numbers.as_slice(),
        frame.positions_angstrom.as_slice(),
    );
    let dir = tempfile::tempdir().unwrap();
    let written = write(
        dir.path(),
        atoms,
        &orbitals,
        &names(&["HOMO", "5", "LUMO+1", "homo−1", "1"]),
        Some(0.5),
        "test",
        &mut std::io::sink(),
    )
    .unwrap();
    let files: Vec<_> = written.iter().map(|cube| cube.file.as_str()).collect();
    assert_eq!(
        files,
        ["homo.cube", "lumo+1.cube", "homo-1.cube", "homo-4.cube"]
    );
    let other = tempfile::tempdir().unwrap();
    assert_eq!(
        write(
            &other.path().join("new"),
            atoms,
            &orbitals,
            &names(&["LUMO+9"]),
            None,
            "test",
            &mut std::io::sink()
        )
        .err(),
        Some("--orbitals: LUMO+9 is not one of the 7 orbitals".into())
    );
    // Nothing is left behind: not the staging folder, nor the folder the run made.
    assert!(listing(other.path()).is_empty());
}

/// Names known before the run are checked before it; an MO number's file, named
/// only after it, is refused as it links in, and the files linked before it go.
#[test]
fn existing_files_are_refused_before_the_run_or_before_any_file_moves() {
    let (orbitals, frame) = molden("molden5.7_water_mp2.molden");
    let atoms = (
        frame.numbers.as_slice(),
        frame.positions_angstrom.as_slice(),
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("alpha-lumo.cube"), "").unwrap();
    std::fs::write(dir.path().join("homo-1.cube"), "").unwrap();
    let positions = &frame.positions_angstrom;
    let list = names(&["HOMO", "LUMO"]);
    // Only the names this shell writes are checked.
    assert!(preflight(dir.path(), &list, None, positions, false).is_ok());
    assert_eq!(
        preflight(dir.path(), &list, None, positions, true),
        Err(format!(
            "{} already exists",
            dir.path().join("alpha-lumo.cube").display()
        ))
    );
    // MO 4 is the HOMO−1: known only after the run.
    assert!(preflight(dir.path(), &names(&["HOMO", "4"]), None, positions, false).is_ok());
    assert_eq!(
        write(
            dir.path(),
            atoms,
            &orbitals,
            &names(&["HOMO", "4"]),
            Some(0.5),
            "test",
            &mut std::io::sink()
        )
        .err(),
        Some(format!(
            "{} already exists",
            dir.path().join("homo-1.cube").display()
        ))
    );
    assert_eq!(listing(dir.path()), ["alpha-lumo.cube", "homo-1.cube"]);
    // The file in the way keeps its contents.
    assert_eq!(
        std::fs::read_to_string(dir.path().join("homo-1.cube")).unwrap(),
        ""
    );
}

/// Without hard links (FAT, exFAT, some network shares) the cubes are moved in after
/// a check, still never over a file, and a failure removes the ones moved before it.
#[test]
fn without_hard_links_cubes_move_in_after_a_check() {
    let unsupported =
        |_: &Path, _: &Path| -> std::io::Result<()> { Err(std::io::ErrorKind::Unsupported.into()) };
    let (staging, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for file in ["a.cube", "b.cube", "c.cube"] {
        std::fs::write(staging.path().join(file), file).unwrap();
    }
    assert_eq!(
        publish(staging.path(), dir.path(), &["a.cube"], unsupported),
        Ok(true)
    );
    std::fs::write(dir.path().join("c.cube"), "").unwrap();
    assert_eq!(
        publish(
            staging.path(),
            dir.path(),
            &["b.cube", "c.cube"],
            unsupported
        ),
        Err(format!(
            "{} already exists",
            dir.path().join("c.cube").display()
        ))
    );
    assert_eq!(listing(dir.path()), ["a.cube", "c.cube"]);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.cube")).unwrap(),
        "a.cube"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("c.cube")).unwrap(),
        ""
    );
}

/// The estimate is close to what the default writes for a small molecule.
#[test]
fn the_estimate_is_near_the_written_size() {
    let (orbitals, frame) = molden("molden5.7_water_mp2.molden");
    let atoms = (
        frame.numbers.as_slice(),
        frame.positions_angstrom.as_slice(),
    );
    let list = names(&["HOMO", "LUMO"]);
    let dir = tempfile::tempdir().unwrap();
    let estimate = preflight(dir.path(), &list, None, atoms.1, false).unwrap();
    // Huge coordinates cap at the most a cube holds instead of overflowing.
    assert_eq!(
        preflight(dir.path(), &list, None, &[[0.; 3], [1e300; 3]], false),
        Ok(2 * MAX_VALUES * 73 / 6)
    );
    assert_eq!(
        preflight(dir.path(), &list, None, atoms.1, true).unwrap(),
        2 * estimate
    );
    write(
        dir.path(),
        atoms,
        &orbitals,
        &list,
        None,
        "test",
        &mut std::io::sink(),
    )
    .unwrap();
    let written: u64 = ["homo.cube", "lumo.cube"]
        .iter()
        .map(|file| std::fs::metadata(dir.path().join(file)).unwrap().len())
        .sum();
    let ratio = estimate as f64 / written as f64;
    assert!((0.3..3.).contains(&ratio), "{estimate} {written}");
}

/// Without --spacing, a large box coarsens until the app's reader opens it at full
/// resolution: no axis over 1024 points and the padded grid in the mesh budget.
#[test]
fn the_default_spacing_fits_the_app_reader() {
    let (orbitals, frame) = molden("molden5.7_water_mp2.molden");
    // The same orbitals on atoms spread over about 40 Å by 40 Å. The box follows ψ, so
    // the orbital must reach the hydrogens: the O–H bonding HOMO−1.
    let spread: Vec<_> = frame
        .positions_angstrom
        .iter()
        .map(|p| p.map(|x| x * 40.))
        .collect();
    let atoms = (frame.numbers.as_slice(), spread.as_slice());
    let dir = tempfile::tempdir().unwrap();
    let [cube] = <[Cube; 1]>::try_from(
        write(
            dir.path(),
            atoms,
            &orbitals,
            &names(&["HOMO-1"]),
            None,
            "test",
            &mut std::io::sink(),
        )
        .unwrap(),
    )
    .ok()
    .unwrap();
    assert!(
        cube.spacing_bohr > SPACING,
        "{} {:?}",
        cube.spacing_bohr,
        cube.points
    );
    assert!(cube.points.iter().all(|&n| n <= MAX_AXIS));
    assert!(cube.points.iter().map(|n| n + 2).product::<usize>() <= MAX_FIXED_SAMPLES);
    let read = crate::qcread::cube::read(&cube.file, text(dir.path(), &cube).as_bytes()).unwrap();
    assert_eq!(read.fields[0].data().lattice.size, cube.points);
}
