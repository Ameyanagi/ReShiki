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

/// Cl⁻ + CH₃Br → CH₃Cl + Br⁻, mapped Cl 1, C 2, Br 3, hydrogens implicit.
fn sn2() -> Document {
    substitution("Br", [0, -1])
}

/// Cl⁻ + CH₃X → CH₃Cl + X, mapped Cl 1, C 2, X 3, with X's charge before
/// and after.
fn substitution(leaving: &str, charges: [i32; 2]) -> Document {
    use reshiki_model::document::{Arrow, Point};
    use reshiki_model::reactions::{Participant, Reaction};
    let mut doc = Document::default();
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(120., 0.),
        Point::new(200., 0.),
        Default::default(),
        Default::default(),
    ));
    let atom = |doc: &mut Document, element: &str, map: u32, charge: i32, x: f32| {
        let id = doc.add_atom(element, Point::new(x, 0.));
        let atom = doc.atom_mut(id).unwrap();
        atom.map_num = map;
        atom.charge = charge;
        id
    };
    let cl = atom(&mut doc, "Cl", 1, -1, 0.);
    let c = atom(&mut doc, "C", 2, 0, 40.);
    let br = atom(&mut doc, leaving, 3, charges[0], 68.);
    doc.add_bond(c, br, 1, "plain");
    let c2 = atom(&mut doc, "C", 2, 0, 240.);
    let cl2 = atom(&mut doc, "Cl", 1, 0, 268.);
    doc.add_bond(c2, cl2, 1, "plain");
    let br2 = atom(&mut doc, leaving, 3, charges[1], 320.);
    let participant = |atoms: Vec<u64>| Participant {
        atoms,
        coefficient: 1,
    };
    let mut reaction = Reaction::new(arrow);
    reaction.reactants = vec![participant(vec![cl]), participant(vec![c, br])];
    reaction.products = vec![participant(vec![c2, cl2]), participant(vec![br2])];
    doc.reactions.push(reaction);
    doc
}

/// Each SN2 species as `endpoints::load` returns it, in its own frame:
/// a halide ion at the origin, or a methyl halide along +z with its
/// hydrogens pointing away from the halogen, CH₃Cl's turned 40° from CH₃Br's.
fn sn2_species(doc: &Document, ids: &[u64]) -> Species {
    let atom = |id: u64| doc.atom(id).unwrap();
    let number = |id: u64| if atom(id).element == "Cl" { 17 } else { 35 };
    let (numbers, positions, sites, atoms, bonds) = match ids {
        &[ion] => (
            vec![number(ion)],
            vec![[0.; 3]],
            vec![Site::Mapped(atom(ion).map_num)],
            vec![Some(ion)],
            vec![],
        ),
        _ => {
            let c = *ids.iter().find(|&&id| atom(id).element == "C").unwrap();
            let x = *ids.iter().find(|&&id| id != c).unwrap();
            let (bond, turn) = if number(x) == 17 {
                (1.80, 40f64.to_radians())
            } else {
                (1.97, 0.)
            };
            let h = |k: f64| {
                let a = turn + k * std::f64::consts::TAU / 3.;
                [1.03 * a.cos(), 1.03 * a.sin(), -0.36]
            };
            (
                vec![6, number(x), 1, 1, 1],
                vec![[0.; 3], [0., 0., bond], h(0.), h(1.), h(2.)],
                [Site::Mapped(2), Site::Mapped(atom(x).map_num)]
                    .into_iter()
                    .chain([Site::Hydrogen(2); 3])
                    .collect(),
                vec![Some(c), Some(x), None, None, None],
                vec![(0, 1, 1), (0, 2, 1), (0, 3, 1), (0, 4, 1)],
            )
        }
    };
    synthetic(doc, ids, numbers, positions, sites, atoms, bonds)
}

fn synthetic(
    doc: &Document,
    ids: &[u64],
    numbers: Vec<u8>,
    positions: Vec<[f64; 3]>,
    sites: Vec<Site>,
    atoms: Vec<Option<u64>>,
    bonds: Vec<(usize, usize, u8)>,
) -> Species {
    let frame = reshiki_qcdata::Frame {
        numbers,
        positions_angstrom: positions,
        isotopes: vec![],
        masses_amu: vec![],
        charge: ids.iter().map(|&id| doc.atom(id).unwrap().charge).sum(),
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    Species {
        launch: science::Launch {
            frame: Arc::new(frame.clone()),
            atoms,
            baseline: science::baseline(doc, ids),
        },
        frame,
        sites,
        bonds,
    }
}

#[test]
fn an_sn2_scan_runs_from_the_reactant_complex_to_the_product_complex() {
    let doc = sn2();
    let input = prepare(
        &doc,
        doc.reactions[0].arrow,
        &[],
        &Cancel::default(),
        |ids, _| Ok(sn2_species(&doc, ids)),
    )
    .unwrap();
    let number = |z: u8| input.product.numbers.iter().position(|&n| n == z).unwrap();
    let (cl, c, br) = (number(17), number(6), number(35));
    assert_eq!(input.forming, [[cl, c]]);
    assert_eq!(input.breaking, [[c, br]]);
    assert_eq!(input.product.charge, -1);
    // The scan is stored on both products' drawing atoms.
    let products: Vec<u64> = doc.reactions[0]
        .products
        .iter()
        .flat_map(|p| p.atoms.clone())
        .collect();
    assert!(
        products
            .iter()
            .all(|id| input.launch.atoms.contains(&Some(*id)))
    );
    assert_eq!(input.launch.frame.numbers, input.product.numbers);
    let samples = input.samples();
    assert_eq!(samples.len(), MAX_SAMPLES);
    assert_eq!(
        samples.last().unwrap().2.positions_angstrom,
        input.product.positions_angstrom
    );
    // One mirror plane along Cl–C–Br through a hydrogen holds on every frame,
    // so the orbitals keep their symmetry labels.
    let xyz = &input.product.positions_angstrom;
    let v = |i: usize| glam::DVec3::from(xyz[i]);
    let h = input.product.numbers.iter().position(|&z| z == 1).unwrap();
    let normal = (v(br) - v(cl)).cross(v(h) - v(c)).normalize();
    for (k, _, frame) in &samples {
        let mirror = Mirror::fit(
            normal.to_array(),
            &frame.numbers,
            &frame.isotopes,
            &frame.positions_angstrom,
            1e-6,
        );
        assert!(mirror.is_some(), "frame {k}");
    }
    for (k, (cl_c, c_br, side)) in [(0, (3.6, 1.97, 1.)), (MAX_SAMPLES - 1, (1.80, 3.6, -1.))] {
        let xyz = &samples[k].2.positions_angstrom;
        let v = |i: usize| glam::DVec3::from(xyz[i]);
        assert!((v(cl).distance(v(c)) - cl_c).abs() < 1e-6, "frame {k}");
        assert!((v(c).distance(v(br)) - c_br).abs() < 1e-6, "frame {k}");
        // Backside: Cl, C and Br on one line.
        let (to_cl, to_br) = ((v(cl) - v(c)).normalize(), (v(br) - v(c)).normalize());
        assert!(to_cl.dot(to_br) < -0.9999, "frame {k}");
        // Walden inversion: the hydrogens face chlorine first, bromine last.
        for (i, &z) in input.product.numbers.iter().enumerate() {
            if z == 1 {
                assert!(side * (v(i) - v(c)).dot(to_cl) > 0.3, "frame {k}");
            }
        }
    }
}

/// CH₃NH₃⁺ along +z, its hydrogens staggered, or NH₃ with its hydrogens
/// toward +z turned 25°; the chlorine species as in [`sn2_species`].
fn ammonium_species(doc: &Document, ids: &[u64]) -> Species {
    let atom = |id: u64| doc.atom(id).unwrap();
    let Some(&n) = ids.iter().find(|&&id| atom(id).element == "N") else {
        return sn2_species(doc, ids);
    };
    let h = |turn: f64, r: f64, z: f64, base: f64| {
        move |k: f64| {
            let a = (turn + 120. * k).to_radians();
            [r * a.cos(), r * a.sin(), base + z]
        }
    };
    let (numbers, positions, sites, atoms, bonds) = match ids.iter().find(|&&id| id != n) {
        Some(&c) => {
            let (hc, hn) = (h(0., 1.03, -0.36, 0.), h(60., 0.97, 0.36, 1.50));
            (
                vec![6, 7, 1, 1, 1, 1, 1, 1],
                [[0.; 3], [0., 0., 1.50]]
                    .into_iter()
                    .chain([0., 1., 2.].map(hc))
                    .chain([0., 1., 2.].map(hn))
                    .collect(),
                [Site::Mapped(2), Site::Mapped(3)]
                    .into_iter()
                    .chain([Site::Hydrogen(2); 3])
                    .chain([Site::Hydrogen(3); 3])
                    .collect(),
                [Some(c), Some(n)].into_iter().chain([None; 6]).collect(),
                vec![
                    (0, 1, 1),
                    (0, 2, 1),
                    (0, 3, 1),
                    (0, 4, 1),
                    (1, 5, 1),
                    (1, 6, 1),
                    (1, 7, 1),
                ],
            )
        }
        None => (
            vec![7, 1, 1, 1],
            [[0.; 3]]
                .into_iter()
                .chain([0., 1., 2.].map(h(25., 0.94, 0.38, 0.)))
                .collect(),
            [Site::Mapped(3)]
                .into_iter()
                .chain([Site::Hydrogen(3); 3])
                .collect(),
            [Some(n)].into_iter().chain([None; 3]).collect(),
            vec![(0, 1, 1), (0, 2, 1), (0, 3, 1)],
        ),
    };
    synthetic(doc, ids, numbers, positions, sites, atoms, bonds)
}

#[test]
fn a_polyatomic_leaving_group_keeps_its_lone_pair_toward_carbon() {
    // Cl⁻ + CH₃NH₃⁺ → CH₃Cl + NH₃.
    let doc = substitution("N", [1, 0]);
    let input = prepare(
        &doc,
        doc.reactions[0].arrow,
        &[],
        &Cancel::default(),
        |ids, _| Ok(ammonium_species(&doc, ids)),
    )
    .unwrap();
    let numbers = &input.product.numbers;
    let number = |z: u8| numbers.iter().position(|&n| n == z).unwrap();
    let (cl, c, n) = (number(17), number(6), number(7));
    assert_eq!(input.forming, [[cl, c]]);
    assert_eq!(input.breaking, [[c, n]]);
    let samples = input.samples();
    let at = |k: usize, i: usize| glam::DVec3::from(samples[k].2.positions_angstrom[i]);
    assert!((at(0, cl).distance(at(0, c)) - 3.6).abs() < 1e-6);
    let last = MAX_SAMPLES - 1;
    assert!((at(last, c).distance(at(last, n)) - 3.6).abs() < 1e-6);
    // NH₃ is the product's last four atoms; its hydrogens point away from carbon.
    let to_c = (at(last, c) - at(last, n)).normalize();
    for h in n + 1..numbers.len() {
        let away = (at(last, h) - at(last, n)).normalize().dot(to_c);
        assert!(away < -0.2, "H {h}: {away}");
    }
}

#[test]
#[ignore = "requires RESHIKI_WH_WORKER pointing to a ReShiki executable built with the xtb feature"]
fn live_sn2() {
    let executable = std::env::var_os("RESHIKI_WH_WORKER").unwrap();
    let mut doc = sn2();
    let scan = calculate(
        Path::new(&executable),
        &doc,
        doc.reactions[0].arrow,
        &Cancel::default(),
        |_, _| {},
    )
    .unwrap();
    let path = scan.path();
    path.validate().unwrap();
    let distances = &path.forming_distances_angstrom;
    assert!((distances[0] - 3.6).abs() < 1e-6, "{distances:?}");
    assert!(
        (1.7..1.9).contains(distances.last().unwrap()),
        "{distances:?}"
    );
    // The energy rises to an interior maximum and falls again.
    let energies = &path.trajectory.energies_hartree;
    let top = (0..energies.len())
        .max_by(|&a, &b| energies[a].total_cmp(&energies[b]))
        .unwrap();
    assert!((1..energies.len() - 1).contains(&top), "{energies:?}");
    let diagram = path.orbitals.get().unwrap();
    assert_eq!(diagram.frames.len(), MAX_SAMPLES);
    assert!(path.orbitals.warning().is_none());
    let verdict = diagram.scan_verdict(Configuration::Thermal);
    eprintln!("SN2 scan: top at {top}, {verdict:?}");
    // The Cl–C–Br mirror planes hold, so the diagram has symmetry labels.
    assert!(!matches!(verdict, Verdict::Unknown { .. }), "{verdict:?}");
    science::attach(&mut doc, &scan.launch, scan.frames, scan.result).unwrap();
    assert_eq!(
        doc.file_version(),
        reshiki_model::document::FORMING_DISTANCE_SCAN
    );
    let reopened = Document::from_json(&doc.file_json().unwrap()).unwrap();
    assert_eq!(reopened.science.results.len(), 1);
}
