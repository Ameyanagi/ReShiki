use super::*;
use reshiki_qcdata::walsh::symmetry::{Configuration, Mirror, Verdict};
const EXAMPLES: [&[u8]; 2] = [
    include_bytes!("../../../../assets/examples/wh-ethylene-ethylene.rsk"),
    include_bytes!("../../../../assets/examples/wh-butadiene-ethylene.rsk"),
];

#[test]
fn bundled_maps_build_rigid_symmetric_paths_from_the_stored_conformers() {
    for example in EXAMPLES {
        let doc = Document::from_json(example).unwrap();
        let cancel = Cancel::default();
        let input = prepare(&doc, doc.reactions[0].arrow, &cancel, |ids, maps| {
            endpoints::load(Path::new("unused"), &doc, ids, maps, &cancel, false)
        })
        .unwrap();
        assert_eq!(input.forming.len(), 2);
        let [[a, b], [c, d]] = *input.forming.as_slice() else {
            unreachable!()
        };
        let xyz = &input.product.positions_angstrom;
        let v = |i: usize| glam::DVec3::from(xyz[i]);
        let normal = (v(a) + v(b) - v(c) - v(d)).normalize();
        let mut permutation = None;
        let samples = input.samples();
        assert_eq!(samples.len(), 30);
        assert_eq!(samples.last().unwrap().2.positions_angstrom, *xyz);
        for (i, _, frame) in samples {
            let m = Mirror::fit(
                normal.to_array(),
                &frame.numbers,
                &frame.isotopes,
                &frame.positions_angstrom,
                1e-9,
            )
            .unwrap();
            assert_eq!(
                permutation.get_or_insert(m.permutation.clone()),
                &m.permutation
            );
            let lengths = input.forming.iter().map(|&[p, q]| {
                glam::DVec3::from(frame.positions_angstrom[p])
                    .distance(frame.positions_angstrom[q].into())
            });
            for r in lengths {
                if i == 0 {
                    assert!((r - 3.6).abs() < 1e-7);
                } else if i == 29 {
                    assert!((1.4..1.7).contains(&r));
                }
            }
        }
    }
}

#[test]
fn canceled_scan_never_opens_a_worker_or_publishes_a_path() {
    let cancel = Cancel::default();
    cancel.cancel();
    assert!(
        calculate(
            Path::new("unused"),
            &Document::default(),
            0,
            &cancel,
            |_, _| panic!()
        )
        .unwrap_err()
        .contains("canceled")
    );
}

#[test]
#[ignore = "requires RESHIKI_WH_WORKER pointing to a ReShiki executable built with the xtb feature"]
fn live_examples() {
    let executable = std::env::var_os("RESHIKI_WH_WORKER").unwrap();
    for (i, example) in EXAMPLES.into_iter().enumerate() {
        let mut doc = Document::from_json(example).unwrap();
        let started = std::time::Instant::now();
        let scan = calculate(
            Path::new(&executable),
            &doc,
            doc.reactions[0].arrow,
            &Cancel::default(),
            |_, _| {},
        )
        .unwrap();
        let diagram = scan.path().orbitals.get().unwrap();
        let verdict = diagram.scan_verdict(Configuration::Thermal);
        eprintln!(
            "example {}: {:.2?}, {verdict:?}, photo {:?}",
            i + 1,
            started.elapsed(),
            diagram.scan_verdict(Configuration::Photoexcited)
        );
        assert!(if i == 0 {
            matches!(verdict, Verdict::Forbidden { .. })
                && matches!(
                    diagram.scan_verdict(Configuration::Photoexcited),
                    Verdict::Allowed { .. }
                )
        } else {
            matches!(verdict, Verdict::Allowed { .. })
        });
        scan.path().validate().unwrap();
        assert!(scan.path().orbitals.warning().is_none());
        science::attach(&mut doc, &scan.launch, scan.frames, scan.result).unwrap();
        assert_eq!(
            doc.file_version(),
            reshiki_model::document::FORMING_DISTANCE_SCAN
        );
        for keep_full in [true, false] {
            doc.science.results[0].keep_full = keep_full;
            let reopened = Document::from_json(&doc.file_json().unwrap()).unwrap();
            let run = reopened.science.results[0].result.run.as_ref().unwrap();
            let path = run.transition_state.as_ref().unwrap().irc.as_ref().unwrap();
            assert_eq!(path.orbitals.get().unwrap().has_coefficients(), keep_full);
            assert_eq!(
                path.orbitals
                    .get()
                    .unwrap()
                    .scan_verdict(Configuration::Thermal)
                    .text(Configuration::Thermal),
                verdict.text(Configuration::Thermal)
            );
        }
    }
}

#[test]
#[ignore = "requires a ReShiki executable with geometry and xTB workers"]
fn generate_endpoints_from_flat_drawings() {
    let exe = std::env::var_os("RESHIKI_WH_WORKER").unwrap();
    for (index, bytes) in EXAMPLES.into_iter().enumerate() {
        let mut doc = Document::from_json(bytes).unwrap();
        doc.models.clear();
        let result = calculate(
            Path::new(&exe),
            &doc,
            doc.reactions[0].arrow,
            &Cancel::default(),
            |_, _| {},
        )
        .unwrap();
        let diagram = result.path().orbitals.get().unwrap();
        let verdict = diagram.scan_verdict(Configuration::Thermal);
        assert!(
            match index {
                0 => matches!(verdict, Verdict::Forbidden { .. }),
                _ => matches!(verdict, Verdict::Allowed { .. }),
            },
            "{verdict:?}"
        );
        assert_eq!(diagram.frames.len(), 30);
        science::attach(&mut doc, &result.launch, result.frames, result.result).unwrap();
    }
}

#[test]
fn intramolecular_fit_uses_the_map_and_preserves_the_reactant_distances() {
    let doc = Document::from_json(EXAMPLES[1]).unwrap();
    let cancel = Cancel::default();
    let atoms = &doc.reactions[0].products[0].atoms;
    let read = || endpoints::load(Path::new("unused"), &doc, atoms, &[], &cancel, false).unwrap();
    let mut product = read();
    let mut reactant = read();
    let rotation = glam::DQuat::from_rotation_z(1.1) * glam::DQuat::from_rotation_y(-0.7);
    // Atom order changes between independently generated endpoints.
    reactant.sites.reverse();
    reactant.frame.positions_angstrom.reverse();
    for v in &mut reactant.frame.positions_angstrom {
        *v = (rotation * glam::DVec3::from(*v) + glam::DVec3::new(4., -2., 3.)).to_array();
    }
    let start = geometry::place(&mut product, &[reactant], &[[0, 3]]).unwrap();
    for (a, b) in start.iter().zip(&product.frame.positions_angstrom) {
        assert!(glam::DVec3::from(*a).distance((*b).into()) < 1e-7);
    }
}
