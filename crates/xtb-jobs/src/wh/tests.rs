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
        let input = prepare(&doc, doc.reactions[0].arrow, &[], &cancel, |ids, maps| {
            endpoints::load(Path::new("unused"), &doc, ids, None, maps, &cancel, None)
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
        let photo = diagram.scan_verdict(Configuration::Photoexcited);
        let displacement = scan.path().product_projection_angstrom;
        eprintln!(
            "example {}: {:.2?}, {verdict:?}, photo {photo:?}, product displacement (Å) {displacement:?}",
            i + 1,
            started.elapsed()
        );
        let metadata = scan
            .result
            .run
            .as_ref()
            .unwrap()
            .transition_state
            .as_ref()
            .unwrap();
        assert_eq!(
            metadata.diagnostics,
            scan.path()
                .product_projection_diagnostic()
                .into_iter()
                .collect::<Vec<_>>()
        );
        assert_eq!(
            metadata.endpoint_energies_hartree.unwrap()[1],
            *scan.path().trajectory.energies_hartree.last().unwrap()
        );
        assert!(
            if i == 0 {
                matches!(verdict, Verdict::Forbidden { .. })
                    && matches!(photo, Verdict::Allowed { .. })
            } else {
                matches!(verdict, Verdict::Allowed { .. })
                    && matches!(photo, Verdict::Forbidden { .. })
            },
            "{verdict:?}, {photo:?}"
        );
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
            assert_eq!(path.product_projection_angstrom, displacement);
            assert_eq!(
                path.orbitals
                    .get()
                    .unwrap()
                    .scan_verdict(Configuration::Photoexcited)
                    .text(Configuration::Photoexcited),
                photo.text(Configuration::Photoexcited)
            );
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
        let photo = diagram.scan_verdict(Configuration::Photoexcited);
        assert!(
            match index {
                0 => matches!(photo, Verdict::Allowed { .. }),
                _ => matches!(photo, Verdict::Forbidden { .. }),
            },
            "{photo:?}"
        );
        assert_eq!(diagram.frames.len(), 30);
        science::attach(&mut doc, &result.launch, result.frames, result.result).unwrap();
    }
}

#[test]
fn refuse_one_or_three_reactant_molecules_before_loading_geometry() {
    for count in [1, 3] {
        let mut doc = Document::from_json(EXAMPLES[0]).unwrap();
        if count == 1 {
            let mut bond = doc.bonds[0].clone();
            bond.a = 1;
            bond.b = 2;
            doc.bonds.push(bond);
        } else {
            doc.bonds
                .retain(|b| !([b.a, b.b].contains(&1) && [b.a, b.b].contains(&3)));
        }
        let error = prepare(
            &doc,
            doc.reactions[0].arrow,
            &[],
            &Cancel::default(),
            |_, _| panic!("loaded geometry"),
        )
        .err()
        .unwrap();
        assert_eq!(error, "Orbitals along the path needs two reactants for now");
    }
}

#[test]
fn projected_product_records_largest_displacement_in_angstroms() {
    let doc = Document::from_json(EXAMPLES[0]).unwrap();
    let cancel = Cancel::default();
    let mut original = Vec::new();
    let input = prepare(&doc, doc.reactions[0].arrow, &[], &cancel, |ids, maps| {
        let mut species =
            endpoints::load(Path::new("unused"), &doc, ids, None, maps, &cancel, None)?;
        if original.is_empty() {
            let h = species.frame.numbers.iter().position(|&z| z == 1).unwrap();
            species.frame.positions_angstrom[h][0] += 0.1;
            original = species.frame.positions_angstrom.clone();
        }
        Ok(species)
    })
    .unwrap();
    let displacement = original
        .iter()
        .zip(&input.product.positions_angstrom)
        .map(|(a, b)| glam::DVec3::from(*a).distance((*b).into()))
        .fold(0., f64::max);
    assert!(displacement > 0.01);
    let path = input.path(vec![0.; MAX_SAMPLES]).unwrap();
    for saved in [path.light(), path] {
        let saved: IrcPath = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(saved.product_projection_angstrom, Some(displacement));
        assert_eq!(saved.product_label(), "P (symmetrized)");
        assert_eq!(
            saved.product_projection_diagnostic(),
            Some((
                "Product made symmetric for the scan".into(),
                "atoms moved up to 0.04 Å".into()
            ))
        );
    }
}

#[test]
fn reviewed_charges_reach_the_species_they_name() {
    let doc = Document::from_json(EXAMPLES[1]).unwrap();
    let rxn = &doc.reactions[0];
    let product = rxn.products[0].atoms.clone();
    // Doubly charged keeps the closed shell the scan needs.
    let charges = [(product.clone(), 2), (rxn.reactants[1].atoms.clone(), 2)];
    assert_eq!(charge_of(&charges, &product), Some(2));
    assert_eq!(charge_of(&charges, &product[1..]), None);
    let cancel = Cancel::default();
    let input = prepare(&doc, rxn.arrow, &charges, &cancel, |ids, maps| {
        endpoints::load(
            Path::new("unused"),
            &doc,
            ids,
            charge_of(&charges, ids),
            maps,
            &cancel,
            None,
        )
    })
    .unwrap();
    assert_eq!(input.product.charge, 2);
    assert_eq!(input.launch.frame.charge, 2);
}

/// Prepare a drawing with reviewed charges, as `calculate_charged` loads it.
fn prepare_charged(doc: &Document, charges: &[(Vec<u64>, i32)]) -> Result<Input, String> {
    let cancel = Cancel::default();
    prepare(
        doc,
        doc.reactions[0].arrow,
        charges,
        &cancel,
        |ids, maps| {
            endpoints::load(
                Path::new("unused"),
                doc,
                ids,
                charge_of(charges, ids),
                maps,
                &cancel,
                None,
            )
        },
    )
}

#[test]
fn reviewed_charges_are_checked_after_they_apply() {
    let doc = Document::from_json(EXAMPLES[1]).unwrap();
    let rxn = &doc.reactions[0];
    let product = rxn.products[0].atoms.clone();
    let ethylene = rxn.reactants[1].atoms.clone();
    let butadiene = rxn.reactants[0].atoms.clone();
    // Balanced reviewed overrides apply to the neutral drawing.
    let input = prepare_charged(&doc, &[(ethylene.clone(), 2), (product.clone(), 2)]).unwrap();
    assert_eq!(input.product.charge, 2);
    // A product-only override does not make a charged path from neutral fragments.
    assert_eq!(
        prepare_charged(&doc, &[(product.clone(), 2)])
            .err()
            .as_deref(),
        Some("Total charge differs between reactants and products")
    );
    // Odd electron counts are refused on the reviewed values too.
    assert_eq!(
        prepare_charged(&doc, &[(butadiene, 1), (product, 1)])
            .err()
            .as_deref(),
        Some("Orbitals along the path needs closed-shell molecules")
    );
}

#[test]
fn a_scan_in_solvent_runs_gfn2_xtb_in_alpb() {
    let settings = super::settings_in(Some("DMSO"));
    assert_eq!(settings.method, XtbMethod::Gfn2Xtb);
    let solvent = settings.solvent.expect("ALPB solvent");
    assert_eq!(solvent.model, reshiki_qcdata::SolventModel::Alpb);
    // xtb's own spelling, and no correction for native GFN2-xTB solvation.
    assert_eq!(solvent.name, "dmso");
    assert_eq!(solvent.correction, None);
    assert_eq!(super::settings().solvent, None);
}
