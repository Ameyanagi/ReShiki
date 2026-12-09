use std::sync::atomic::AtomicBool;

use reshiki_io::qcread;
use reshiki_qcdata::esp::Potential;

#[test]
fn potentials_agree_with_orca() {
    for (name, molden, reference) in [
        (
            "acrolein",
            include_bytes!("fixtures/orca-esp/acrolein-b3lyp-def2svp.molden").as_slice(),
            include_str!("fixtures/orca-esp/acrolein-b3lyp-def2svp-esp.txt"),
        ),
        (
            "benzene",
            include_bytes!("fixtures/orca-esp/benzene-b3lyp-def2svp.molden").as_slice(),
            include_str!("fixtures/orca-esp/benzene-b3lyp-def2svp-esp.txt"),
        ),
    ] {
        let file = qcread::read_molden(&format!("{name}.molden"), molden).unwrap();
        let job = &file.jobs[0];
        let frame = &job.result_step().unwrap().frame;
        let orbitals = job.result.as_ref().unwrap().orbitals.as_ref().unwrap();
        let canceled = AtomicBool::new(false);
        let potential = Potential::new(frame, orbitals, &canceled).unwrap();
        let (points, reference): (Vec<_>, Vec<_>) = reference
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let [x, y, z, value] = line
                    .split_whitespace()
                    .map(|word| word.parse::<f64>().unwrap())
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap();
                ([x, y, z], value)
            })
            .unzip();
        assert_eq!(points.len(), 160);
        let values = potential.values(&points, 3, &canceled, &|_| {}).unwrap();
        let mut passed = true;
        for (class, indices) in [("surface", 0..120), ("far", 120..150), ("near", 150..160)] {
            let mut absolute = 0_f64;
            let mut relative = 0_f64;
            for i in indices {
                let error = (values[i] - reference[i]).abs();
                absolute = absolute.max(error);
                relative = relative.max(error / reference[i].abs());
                if !error.is_finite() || error > 1e-8 {
                    eprintln!(
                        "{name} {class} {i} {:?}: expected {}, got {}",
                        points[i], reference[i], values[i]
                    );
                    passed = false;
                }
            }
            eprintln!("{name} {class}: max absolute {absolute:.6e}, max relative {relative:.6e}");
        }
        assert!(passed, "{name} differs from ORCA");
    }
}

#[test]
#[ignore = "reports performance without asserting it"]
fn time_xtb_esp() {
    let file = qcread::read_molden(
        "butadiene.molden",
        include_bytes!("fixtures/orbital-scene/butadiene-gfn2.molden"),
    )
    .unwrap();
    let job = &file.jobs[0];
    let frame = &job.result_step().unwrap().frame;
    let orbitals = job.result.as_ref().unwrap().orbitals.as_ref().unwrap();
    let aos: usize = orbitals
        .basis
        .as_ref()
        .unwrap()
        .shells
        .iter()
        .map(reshiki_qcdata::Shell::n_functions)
        .sum();
    let points: Vec<_> = (0..20_000)
        .map(|i| {
            let z = 2. * (f64::from(i) + 0.5) / 20_000. - 1.;
            let (sin, cos) = (f64::from(i) * 2.399_963_229_728_653).sin_cos();
            let r = (1. - z * z).sqrt();
            [8. * r * cos, 8. * r * sin, 8. * z]
        })
        .collect();
    let canceled = AtomicBool::new(false);
    let start = std::time::Instant::now();
    let potential = Potential::new(frame, orbitals, &canceled).unwrap();
    let prep_ms = 1e3 * start.elapsed().as_secs_f64();
    let start = std::time::Instant::now();
    let values = potential.values(&points, 3, &canceled, &|_| {}).unwrap();
    std::hint::black_box(values);
    eprintln!(
        "{aos} xTB AOs, {} points, 3 workers: {:.1} ms prep, {:.1} ms evaluation",
        points.len(),
        prep_ms,
        1e3 * start.elapsed().as_secs_f64()
    );
}

/// GFN2-xTB valence densities, closed and open shell, against PySCF's `int1e_rinv`
/// (scripts/esp_pyscf_reference.py, which first checks Tr(P·S)).
#[test]
fn xtb_potentials_agree_with_pyscf() {
    #[derive(serde::Deserialize)]
    struct Fixture {
        frame: reshiki_qcdata::Frame,
        orbitals: reshiki_qcdata::Orbitals,
    }
    for (name, fixture, reference) in [
        (
            "water",
            include_str!("fixtures/pyscf-esp/water-gfn2.json"),
            include_str!("fixtures/pyscf-esp/water-gfn2-esp.txt"),
        ),
        (
            "methyl",
            include_str!("fixtures/pyscf-esp/methyl-gfn2.json"),
            include_str!("fixtures/pyscf-esp/methyl-gfn2-esp.txt"),
        ),
    ] {
        let Fixture { frame, orbitals } = serde_json::from_str(fixture).unwrap();
        let canceled = AtomicBool::new(false);
        let potential = Potential::new(&frame, &orbitals, &canceled).unwrap();
        let (points, reference): (Vec<_>, Vec<f64>) = reference
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| {
                let [x, y, z, value] = line
                    .split_whitespace()
                    .map(|word| word.parse::<f64>().unwrap())
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap();
                ([x, y, z], value)
            })
            .unzip();
        assert_eq!(points.len(), 16);
        let values = potential.values(&points, 2, &canceled, &|_| {}).unwrap();
        assert_eq!(values.len(), reference.len());
        for (value, reference) in values.iter().zip(&reference) {
            let error = (value - reference).abs();
            assert!(error < 1e-4, "{name}: {value} vs PySCF {reference}");
        }
    }
}
