use super::*;
use crate::models3d::surface::volume::Kind;
use crate::qcdata::{Frame, Orbitals, esp::Potential};
use std::sync::atomic::AtomicBool;

/// The largest error a filled `esp.cube` node may have, in hartree/e.
const FILL_TOLERANCE: f64 = 1e-4;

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

/// [`write`] without `--esp`.
fn orbital_cubes(
    dir: &Path,
    frame: &Frame,
    orbitals: &Orbitals,
    names: &[String],
    spacing: Option<f64>,
    method: &str,
    err: &mut dyn Write,
) -> Result<Vec<Cube>, String> {
    write(
        &request(dir, names, spacing, false),
        frame,
        orbitals,
        1,
        method,
        err,
    )
    .map(|(cubes, _)| cubes)
}

fn request(dir: &Path, names: &[String], spacing: Option<f64>, esp: bool) -> CubeRequest {
    CubeRequest {
        dir: dir.to_path_buf(),
        orbitals: names.to_vec(),
        spacing,
        esp,
    }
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
    let dir = tempfile::tempdir().unwrap();
    let cubes = orbital_cubes(
        dir.path(),
        &frame,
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
    let dir = tempfile::tempdir().unwrap();
    let cubes = orbital_cubes(
        dir.path(),
        &frame,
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
    let dir = tempfile::tempdir().unwrap();
    let written = orbital_cubes(
        dir.path(),
        &frame,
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
        orbital_cubes(
            &other.path().join("new"),
            &frame,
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
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("alpha-lumo.cube"), "").unwrap();
    std::fs::write(dir.path().join("homo-1.cube"), "").unwrap();
    let positions = &frame.positions_angstrom;
    let list = names(&["HOMO", "LUMO"]);
    // Only the names this shell writes are checked.
    assert!(preflight(dir.path(), &list, None, false, positions, false).is_ok());
    assert_eq!(
        preflight(dir.path(), &list, None, false, positions, true),
        Err(format!(
            "{} already exists",
            dir.path().join("alpha-lumo.cube").display()
        ))
    );
    // MO 4 is the HOMO−1: known only after the run.
    assert!(
        preflight(
            dir.path(),
            &names(&["HOMO", "4"]),
            None,
            false,
            positions,
            false
        )
        .is_ok()
    );
    assert_eq!(
        orbital_cubes(
            dir.path(),
            &frame,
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
    let list = names(&["HOMO", "LUMO"]);
    let dir = tempfile::tempdir().unwrap();
    let estimate = preflight(
        dir.path(),
        &list,
        None,
        false,
        &frame.positions_angstrom,
        false,
    )
    .unwrap();
    // Huge coordinates cap at the most a cube holds instead of overflowing.
    assert_eq!(
        preflight(
            dir.path(),
            &list,
            None,
            false,
            &[[0.; 3], [1e300; 3]],
            false
        ),
        Ok(2 * MAX_VALUES * 73 / 6)
    );
    assert_eq!(
        preflight(
            dir.path(),
            &list,
            None,
            false,
            &frame.positions_angstrom,
            true
        )
        .unwrap(),
        2 * estimate
    );
    orbital_cubes(
        dir.path(),
        &frame,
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
    let frame = Frame {
        positions_angstrom: spread,
        ..frame
    };
    let dir = tempfile::tempdir().unwrap();
    let [cube] = <[Cube; 1]>::try_from(
        orbital_cubes(
            dir.path(),
            &frame,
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

/// A GFN2-xTB fixture from [`xtb_esp_fixtures`]: the frame and every occupied row.
fn xtb_fixture(name: &str) -> (Orbitals, Frame) {
    #[derive(serde::Deserialize)]
    struct Fixture {
        frame: Frame,
        orbitals: Orbitals,
    }
    let path = format!("{PYSCF_FIXTURES}/{name}.json");
    let fixture: Fixture = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    (fixture.orbitals, fixture.frame)
}

const PYSCF_FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/crates/io/tests/fixtures/pyscf-esp"
);

/// `--esp` output read back as the app reads cubes: one lattice, the geometry, the
/// field kinds from the comments, the sample order, and the electrons it holds.
fn check_esp_cubes(dir: &Path, frame: &Frame, orbitals: &Orbitals, grid: &EspGrid, electrons: f64) {
    let read = |file: &str| {
        crate::qcread::cube::read(file, &std::fs::read(dir.join(file)).unwrap()).unwrap()
    };
    let (density, esp) = (read(DENSITY_FILE), read(ESP_FILE));
    assert_eq!(density.geometry.numbers, frame.numbers);
    for (read, written) in density
        .geometry
        .positions_angstrom
        .iter()
        .zip(&frame.positions_angstrom)
    {
        assert!(read.iter().zip(written).all(|(a, b)| (a - b).abs() < 1e-5));
    }
    let (density, esp) = (density.fields[0].data(), esp.fields[0].data());
    assert_eq!((density.kind, esp.kind), (Kind::Density, Kind::Potential));
    assert_eq!(density.lattice, esp.lattice);
    assert_eq!(density.lattice.size, grid.points);
    let step = grid.spacing_bohr * ANGSTROM_PER_BOHR;
    assert!((density.lattice.axes[0][0] - step).abs() < 1e-5);
    let held =
        density.values.iter().map(|&v| f64::from(v)).sum::<f64>() * grid.spacing_bohr.powi(3);
    assert!(
        (held - electrons).abs() < 2e-3 * electrons,
        "{held} of {electrons} electrons"
    );
    // Corner nodes, always calculated, against the potential itself in sample
    // order (first axis fastest).
    let [nx, ny, nz] = grid.points;
    let nodes = [0, nx - 1, nx * ny * nz - 1];
    let points: Vec<_> = nodes
        .iter()
        .map(|&i| {
            esp.lattice
                .point([i % nx, i / nx % ny, i / (nx * ny)].map(|n| n as f64))
                .map(|v| v / ANGSTROM_PER_BOHR)
        })
        .collect();
    let canceled = AtomicBool::new(false);
    let expected = Potential::new(frame, orbitals, &canceled)
        .unwrap()
        .values(&points, 1, &canceled, &|_| {})
        .unwrap();
    for (&i, expected) in nodes.iter().zip(expected) {
        let written = f64::from(esp.values[i]);
        assert!(
            (written - expected).abs() <= 1e-5 * expected.abs() + 1e-9,
            "node {i}: {written} vs {expected}"
        );
    }
    assert!(grid.exact_nodes < nx * ny * nz);
}

/// Every node against the potential at the same point: exact within f32 near the
/// density floor and above, within [`FILL_TOLERANCE`] elsewhere.
fn check_band(name: &str, spacing: f64) {
    let (orbitals, frame) = xtb_fixture(name);
    let (lattice, density, written, exact_nodes) =
        esp_cubes(&frame, &orbitals, spacing, 4, &mut Vec::new()).unwrap();
    let [nx, ny, nz] = lattice.size;
    let node = |i: usize| [i % nx, i / nx % ny, i / (nx * ny)];
    let points: Vec<_> = (0..written.len())
        .map(|i| {
            lattice
                .point(node(i).map(|n| n as f64))
                .map(|v| v / ANGSTROM_PER_BOHR)
        })
        .collect();
    let canceled = AtomicBool::new(false);
    let expected = Potential::new(&frame, &orbitals, &canceled)
        .unwrap()
        .values(&points, 4, &canceled, &|_| {})
        .unwrap();
    let dense = |[x, y, z]: [usize; 3]| f64::from(density[x + nx * (y + ny * z)]) >= EXACT_DENSITY;
    let near = |i: usize| {
        let [x, y, z] = node(i);
        let span = |c: usize, n: usize| c.saturating_sub(3)..=(c + 3).min(n - 1);
        span(x, nx).any(|x| span(y, ny).any(|y| span(z, nz).any(|z| dense([x, y, z]))))
    };
    let (mut exact, mut worst) = (0, 0_f64);
    for (i, expected) in expected.into_iter().enumerate() {
        let error = (f64::from(written[i]) - expected).abs();
        if near(i) {
            exact += 1;
            assert!(
                error <= 1e-6 * expected.abs(),
                "{name} node {i}: {} vs {expected}",
                written[i]
            );
        } else {
            worst = worst.max(error);
        }
    }
    assert!(exact > 0 && exact <= exact_nodes);
    if spacing > MAX_FILL_SPACING {
        assert_eq!(exact_nodes, written.len());
    } else {
        assert!(exact_nodes < written.len());
    }
    assert!(worst <= FILL_TOLERANCE, "{name}: fill off by {worst}");
}

#[test]
fn esp_fill_uses_only_exact_samples_even_at_the_faces() {
    for n in 2..=16 {
        for c in 0..n {
            let weights = fill_weights(c, n);
            for &(offset, _) in weights {
                let index = c.checked_add_signed(offset).unwrap();
                assert!(index < n && coarse(index, n));
            }
            // An L-point interpolant reproduces every polynomial below degree L.
            for power in 0..weights.len() as i32 {
                let value: f64 = weights
                    .iter()
                    .map(|&(dx, w)| w * (c as f64 + dx as f64).powi(power))
                    .sum();
                assert_eq!(value, (c as f64).powi(power), "n={n} c={c} power={power}");
            }
        }
    }
}

#[test]
fn esp_is_exact_near_the_density_and_interpolated_outside() {
    check_band("water-gfn2", 0.3);
    check_band("methyl-gfn2", 0.25);
}

#[test]
fn coarse_esp_grids_evaluate_the_outer_nodes_directly() {
    // At 0.75 bohr, interpolating the low-density nodes missed by 0.019 Eₕ/e.
    check_band("water-gfn2", 0.75);
    check_band("methyl-gfn2", 1.0);
}

#[test]
fn esp_cubes_are_the_same_on_any_thread_count() {
    let (orbitals, frame) = xtb_fixture("water-gfn2");
    let cubes = [1, 3].map(|threads| {
        let dir = tempfile::tempdir().unwrap();
        let request = request(dir.path(), &[], Some(0.4), true);
        write(
            &request,
            &frame,
            &orbitals,
            threads,
            "GFN2-xTB",
            &mut Vec::new(),
        )
        .unwrap();
        std::fs::read(dir.path().join(ESP_FILE)).unwrap()
    });
    assert!(cubes[0] == cubes[1]);
}

#[test]
fn esp_writes_the_density_and_its_potential_on_one_lattice() {
    let (orbitals, frame) = xtb_fixture("water-gfn2");
    let dir = tempfile::tempdir().unwrap();
    let mut err = Vec::new();
    let (cubes, grid) = write(
        &request(dir.path(), &[], Some(0.3), true),
        &frame,
        &orbitals,
        2,
        "GFN2-xTB",
        &mut err,
    )
    .unwrap();
    assert!(cubes.is_empty());
    assert_eq!(listing(dir.path()), ["density.cube", "esp.cube"]);
    let grid = grid.unwrap();
    assert_eq!(grid.spacing_bohr, 0.3);
    // Eight valence electrons: xTB keeps O 1s in the core.
    check_esp_cubes(dir.path(), &frame, &orbitals, &grid, 8.);
    let head = |file| {
        std::fs::read_to_string(dir.path().join(file))
            .unwrap()
            .lines()
            .take(2)
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(
        head(DENSITY_FILE),
        "ReShiki GFN2-xTB electron density\nbohr^-3 spin-summed valence electrons"
    );
    assert_eq!(
        head(ESP_FILE),
        "ReShiki GFN2-xTB electrostatic potential\nhartree/e from the nuclei and spin-summed valence electrons; \
         ESP exact where rho >= 0.0005 bohr^-3, interpolated elsewhere"
    );
    let err = String::from_utf8(err).unwrap();
    assert!(
        err.ends_with("reshiki: electrostatic potential 100%\n"),
        "{err}"
    );
}

/// An open shell sums both spins into one density, next to its α and β orbitals.
#[test]
fn an_open_shell_esp_sums_both_spins() {
    let (orbitals, frame) = xtb_fixture("methyl-gfn2");
    let dir = tempfile::tempdir().unwrap();
    let (cubes, grid) = write(
        &request(dir.path(), &names(&["HOMO"]), Some(0.3), true),
        &frame,
        &orbitals,
        2,
        "GFN2-xTB",
        &mut std::io::sink(),
    )
    .unwrap();
    assert_eq!(cubes.len(), 2);
    assert_eq!(
        listing(dir.path()),
        [
            "alpha-homo.cube",
            "beta-homo.cube",
            "density.cube",
            "esp.cube"
        ]
    );
    check_esp_cubes(dir.path(), &frame, &orbitals, &grid.unwrap(), 7.);
}

#[test]
fn esp_cubes_never_replace_a_file() {
    let (orbitals, frame) = xtb_fixture("water-gfn2");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(ESP_FILE), "").unwrap();
    let exists = Err(format!(
        "{} already exists",
        dir.path().join(ESP_FILE).display()
    ));
    assert_eq!(
        preflight(
            dir.path(),
            &[],
            None,
            true,
            &frame.positions_angstrom,
            false
        )
        .map(|_| ()),
        exists
    );
    assert!(
        preflight(
            dir.path(),
            &[],
            None,
            false,
            &frame.positions_angstrom,
            false
        )
        .is_ok()
    );
    // Written anyway, the pair is refused as it links in, and the orbital before it goes.
    let written = write(
        &request(dir.path(), &names(&["HOMO"]), Some(0.5), true),
        &frame,
        &orbitals,
        1,
        "test",
        &mut std::io::sink(),
    );
    assert_eq!(written.map(|_| ()), exists);
    assert_eq!(listing(dir.path()), ["esp.cube"]);
    assert_eq!(
        std::fs::read_to_string(dir.path().join(ESP_FILE)).unwrap(),
        ""
    );
}

/// Writes the GFN2-xTB fixtures for the ESP tests and the PySCF references:
/// `RESHIKI_INCHI_HELPER=target/debug/reshiki cargo test --features xtb --bin reshiki
/// -- --ignored xtb_esp_fixtures`, then `uv run --no-build
/// scripts/esp_pyscf_reference.py`.
#[cfg(feature = "xtb")]
#[test]
#[ignore = "Needs the desktop helper in RESHIKI_INCHI_HELPER and rewrites fixtures"]
fn xtb_esp_fixtures() {
    std::fs::create_dir_all(PYSCF_FIXTURES).unwrap();
    for (name, xyz, uhf) in [
        (
            "water-gfn2",
            "3\n\nO 0 0 0.1173\nH 0 0.7572 -0.4692\nH 0 -0.7572 -0.4692\n",
            0,
        ),
        (
            "methyl-gfn2",
            "4\n\nC 0 0 0\nH 1.079 0 0\nH -0.5395 0.93444 0\nH -0.5395 -0.93444 0\n",
            1,
        ),
    ] {
        let (frame, orbitals) = xtb_orbitals(xyz, uhf, reshiki_xtb_worker::protocol::Method::Gfn2);
        let json = serde_json::json!({ "frame": frame, "orbitals": orbitals });
        std::fs::write(
            format!("{PYSCF_FIXTURES}/{name}.json"),
            serde_json::to_string_pretty(&json).unwrap() + "\n",
        )
        .unwrap();
    }
}

/// Runs the worker named by RESHIKI_INCHI_HELPER on `xyz` for all orbitals.
#[cfg(feature = "xtb")]
fn xtb_orbitals(
    xyz: &str,
    uhf: u32,
    method: reshiki_xtb_worker::protocol::Method,
) -> (Frame, Orbitals) {
    use reshiki_xtb_worker::{
        client::{Cancel, Limits, Session},
        protocol::{Compute, Open, OrbitalOutput, Units},
    };
    let worker = std::env::var_os("RESHIKI_INCHI_HELPER").unwrap();
    let geometry = super::super::calc::xyz(xyz.as_bytes()).unwrap();
    let (limits, cancel) = (Limits::default(), Cancel::default());
    let (mut session, _) = Session::start(Path::new(&worker), limits, &cancel).unwrap();
    session
        .open(
            &Open {
                numbers: geometry.numbers.clone(),
                positions: geometry.positions.clone(),
                units: Units::Angstrom,
                charge: 0,
                uhf: Some(uhf),
                method,
                conventions: Default::default(),
                solvent: None,
                scf: Default::default(),
                gfnff: None,
                mlip: None,
                threads: 1,
                heap_bytes: limits.heap_bytes,
            },
            &cancel,
        )
        .unwrap();
    let computed = session
        .compute(
            &Compute {
                orbitals: OrbitalOutput::All,
                ..Compute::default()
            },
            &cancel,
        )
        .unwrap();
    session.close(&cancel).unwrap();
    let frame = Frame {
        numbers: geometry.numbers,
        positions_angstrom: geometry.positions,
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: uhf + 1,
        drawing_atoms: vec![],
    };
    let orbitals = computed.orbitals.unwrap();
    orbitals.validate(&frame).unwrap();
    (frame, orbitals)
}

/// Measures the `--esp` band on the closed-shell g-xTB molecules in
/// RESHIKI_ESP_XYZ (comma-separated .xyz paths) at 0.25 bohr: exact nodes, the
/// fill's error against the full grid, and both timings. With RESHIKI_ESP_DUMP
/// set, writes each full grid there as little-endian f64.
#[cfg(feature = "xtb")]
#[test]
#[ignore = "measurement; needs the worker and RESHIKI_ESP_XYZ"]
#[allow(clippy::print_stderr)] // The measurement prints its report.
fn esp_band_report() {
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    for path in std::env::var("RESHIKI_ESP_XYZ").unwrap().split(',') {
        let xyz = std::fs::read_to_string(path).unwrap();
        let (frame, orbitals) = xtb_orbitals(&xyz, 0, reshiki_xtb_worker::protocol::Method::Gxtb);
        let start = std::time::Instant::now();
        let (lattice, density, banded, exact_nodes) =
            esp_cubes(&frame, &orbitals, SPACING, workers, &mut Vec::new()).unwrap();
        let banded_s = start.elapsed().as_secs_f64();
        let [nx, ny, _] = lattice.size;
        let points: Vec<_> = (0..banded.len())
            .map(|i| {
                lattice
                    .point([i % nx, i / nx % ny, i / (nx * ny)].map(|n| n as f64))
                    .map(|v| v / ANGSTROM_PER_BOHR)
            })
            .collect();
        let canceled = AtomicBool::new(false);
        let start = std::time::Instant::now();
        let full = Potential::new(&frame, &orbitals, &canceled)
            .unwrap()
            .values(&points, workers, &canceled, &|_| {})
            .unwrap();
        let full_s = start.elapsed().as_secs_f64();
        let near = near_dense(lattice.size, &density);
        let (mut filled, mut worst, mut squares, mut near_worst) = (0, 0_f64, 0., 0_f64);
        let on_coarse = |i: usize| {
            [i % nx, i / nx % ny, i / (nx * ny)]
                .iter()
                .zip(lattice.size)
                .all(|(&c, n)| coarse(c, n))
        };
        for (i, (&b, &f)) in banded.iter().zip(&full).enumerate() {
            let error = (f64::from(b) - f).abs();
            if near[i] {
                near_worst = near_worst.max(error / f.abs().max(1e-30));
            } else if !on_coarse(i) {
                filled += 1;
                worst = worst.max(error);
                squares += error * error;
            }
        }
        let name = Path::new(path).file_stem().unwrap().to_string_lossy();
        if let Some(dir) = std::env::var_os("RESHIKI_ESP_DUMP") {
            let bytes: Vec<u8> = full.iter().flat_map(|v| v.to_le_bytes()).collect();
            std::fs::write(Path::new(&dir).join(format!("{name}.f64")), bytes).unwrap();
        }
        let nodes = banded.len();
        eprintln!(
            "REPORT {name}: {nodes} nodes, {} near ({:.1}%), {exact_nodes} calculated ({:.1}%); \
             {filled} interpolated, max {worst:.2e} rms {:.2e} hartree/e; near max relative {near_worst:.1e} (f32); \
             banded {banded_s:.2} s, full {full_s:.2} s on {workers} threads",
            near.iter().filter(|&&n| n).count(),
            100. * near.iter().filter(|&&n| n).count() as f64 / nodes as f64,
            100. * exact_nodes as f64 / nodes as f64,
            (squares / filled as f64).sqrt(),
        );
    }
}
