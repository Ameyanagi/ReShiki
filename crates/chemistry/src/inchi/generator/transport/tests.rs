use super::*;
use crate::{smiles, stereo::Point3};

fn molecule() -> Molecule {
    Molecule {
        state: smiles::prepare("C1CCC1").unwrap().state,
        positions: Some(vec![Point3::default(); 4]),
    }
}

#[test]
fn embedded_generation_and_import_retain_protocol_validation() {
    use super::super::{generate_in_process, read_in_process};

    for (text, expected) in [
        ("C", "InChI=1S/CH4/h1H4"),
        ("CCO", "InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3"),
        ("F/C=C/F", "InChI=1S/C2H2F2/c3-1-2-4/h1-2H/b2-1+"),
    ] {
        let input = Molecule::prepare(&smiles::prepare(text).unwrap().state, None).unwrap();
        let generated = generate_in_process(&input).unwrap();
        assert!(generated.status.is_success(), "{text}");
        assert_eq!(generated.inchi, expected, "{text}");
        let imported = read_in_process(expected).unwrap();
        let molecule = Molecule::prepare(imported.state.as_ref().unwrap(), None).unwrap();
        assert_eq!(generate_in_process(&molecule).unwrap().inchi, expected);
    }

    let mut invalid = molecule();
    invalid.positions.as_mut().unwrap().pop();
    assert!(matches!(
        generate_in_process(&invalid),
        Err(Error::Input(_))
    ));
    assert!(matches!(
        read_in_process(&"x".repeat(super::super::MAX_INCHI_BYTES + 1)),
        Err(Error::Limit("InChI text"))
    ));
}

fn owned_encode(input: &Molecule, heap_bytes: usize) -> Result<Vec<u8>, Error> {
    input
        .validate()
        .map_err(|_| Error::Input("Invalid molecular graph, annotations or coordinates"))?;
    wire::encode(
        &wire::Request {
            heap_bytes,
            operation: wire::Operation::Generate(Box::new(input.clone())),
        },
        MAX_REQUEST_BYTES,
    )
    .map_err(|_| Error::Limit("request"))
}

#[test]
fn borrowed_generation_matches_owned_frames_and_byte_boundaries() {
    let budget = super::super::DEFAULT_HEAP_BYTES;
    for text in ["", "c1ccccc1", "N[C@@H](C)C(=O)O", "F/C=C/F", "C.C"] {
        for coordinates in [false, true] {
            let state = smiles::prepare(text).unwrap().state;
            let count = state.graph.atoms.len();
            let input = Molecule {
                state,
                positions: coordinates.then(|| {
                    (0..count)
                        .map(|i| Point3 {
                            x: i as f64 * 0.5,
                            y: -0.,
                            z: 1e-24,
                        })
                        .collect()
                }),
            };
            let actual = encode(&input, budget).unwrap();
            assert_eq!(
                actual,
                owned_encode(&input, budget).unwrap(),
                "{text}, coordinates={coordinates}"
            );
            let request: wire::Request = wire::decode(&actual, MAX_REQUEST_BYTES).unwrap();
            request.validate().unwrap();
            assert_eq!(wire::encode(&request, MAX_REQUEST_BYTES).unwrap(), actual);
        }
    }
    // Structural transport accepts untyped legacy CIP strings. Use one to
    // exercise the exact byte boundary without constructing a huge graph.
    let mut input = molecule();
    input.state.properties.atoms[0].cip_code = Some(String::new());
    let overhead = encode(&input, budget).unwrap().len();
    for extra in [0, 1] {
        input.state.properties.atoms[0].cip_code =
            Some("R".repeat(MAX_REQUEST_BYTES - overhead + extra));
        let actual = encode(&input, budget);
        let expected = owned_encode(&input, budget);
        if extra == 0 {
            let actual = actual.unwrap();
            assert_eq!(actual.len(), MAX_REQUEST_BYTES);
            assert_eq!(actual, expected.unwrap());
        } else {
            assert!(matches!(actual, Err(Error::Limit("request"))));
            assert!(matches!(expected, Err(Error::Limit("request"))));
        }
    }
}

#[test]
fn owned_wire_constructors_and_diagnostic_names_are_preserved() {
    let request = wire::Request {
        heap_bytes: super::super::DEFAULT_HEAP_BYTES,
        operation: wire::Operation::Read {
            inchi: "InChI=1S/CH4/h1H4".into(),
            options: output::Options::default(),
        },
    };
    request.validate().unwrap();
    assert!(format!("{request:?}").starts_with("Request {"));
    let bytes = wire::encode(&"invalid", MAX_REQUEST_BYTES).unwrap();
    assert!(
        wire::decode::<wire::Request>(&bytes, MAX_REQUEST_BYTES)
            .unwrap_err()
            .contains("struct Request")
    );
    let bytes = wire::encode(
        &serde_json::json!({
            "heap_bytes": super::super::DEFAULT_HEAP_BYTES,
            "operation": {"Read": "invalid"}
        }),
        MAX_REQUEST_BYTES,
    )
    .unwrap();
    assert!(
        wire::decode::<wire::Request>(&bytes, MAX_REQUEST_BYTES)
            .unwrap_err()
            .contains("struct variant Operation::Read")
    );
}

#[test]
#[ignore = "isolated requested-Rust-allocation and transport timing measurement"]
fn measure_borrowed_generation_transport() {
    use crate::allocation_metrics;
    use std::{hint::black_box, time::Instant};
    let state = smiles::prepare(&["C"; 1024].join(".")).unwrap().state;
    let input = Molecule {
        state,
        positions: Some(vec![Point3::default(); 1024]),
    };
    let budget = super::super::DEFAULT_HEAP_BYTES;
    for borrowed in [false, true] {
        let baseline = allocation_metrics::reset();
        let start = Instant::now();
        for _ in 0..20 {
            black_box(if borrowed {
                encode(&input, budget)
            } else {
                owned_encode(&input, budget)
            })
            .unwrap();
        }
        let elapsed = start.elapsed();
        let snapshot = allocation_metrics::snapshot();
        println!(
            "borrowed={borrowed} count=20 atoms=1024 elapsed={elapsed:?} allocations={} allocated={} peak_extra={} retained_extra={}",
            snapshot.allocation_count,
            snapshot.allocated_bytes,
            snapshot.peak_bytes.saturating_sub(baseline),
            snapshot.live_bytes.saturating_sub(baseline)
        );
    }
}

fn imported(molecule: &Molecule) -> Vec<u8> {
    wire::encode(
        &wire::Response {
            version: kernel::VERSION.into(),
            result: Ok(wire::Reply::Imported(Box::new(kernel::Imported {
                status: 0,
                message: String::new(),
                log: String::new(),
                state: Some(molecule.state.clone()),
                unspecified_bonds: vec![false; molecule.state.graph.bonds.len()],
                diagnostics: vec![],
            }))),
        },
        super::super::MAX_RESPONSE_BYTES,
    )
    .unwrap()
}

fn assert_invalid_state(molecule: Molecule, name: &str) {
    let budget = super::super::DEFAULT_HEAP_BYTES;
    assert!(molecule.validate().is_err(), "{name}: molecule validation");
    assert!(
        matches!(encode(&molecule, budget), Err(Error::Input(_))),
        "{name}: request encoding"
    );
    assert!(
        matches!(
            decode_import(&imported(&molecule), "InChI=1S/CH4/h1H4"),
            Err(Error::Protocol(_))
        ),
        "{name}: response decoding"
    );
    assert!(
        Molecule::prepare(&molecule.state, molecule.positions.as_deref()).is_err(),
        "{name}: application preparation"
    );
    assert!(kernel::generate(&molecule).is_err(), "{name}: kernel entry");
    assert!(
        wire::Request {
            heap_bytes: budget,
            operation: wire::Operation::Generate(Box::new(molecule)),
        }
        .validate()
        .is_err(),
        "{name}: helper request validation"
    );
}

#[test]
fn serialized_annotation_dimensions_are_checked_at_every_boundary() {
    let original = serde_json::to_value(molecule()).unwrap();
    for field in [
        "/state/metadata/atoms",
        "/state/metadata/bonds",
        "/state/directions",
        "/state/valences",
        "/state/conjugated",
        "/state/hybridizations",
        "/state/properties/atoms",
        "/state/properties/bond_codes",
    ] {
        for grow in [false, true] {
            let mut value = original.clone();
            let array = value.pointer_mut(field).unwrap().as_array_mut().unwrap();
            if grow {
                array.push(array.first().unwrap().clone());
            } else {
                array.pop();
            }
            assert_invalid_state(
                serde_json::from_value(value).unwrap(),
                &format!("{field}, grow={grow}"),
            );
        }
    }
}

#[test]
fn serialized_ring_and_stereo_indices_are_checked() {
    for ring in [vec![0, 1], vec![0, 1, 1], vec![0, 1, 4], vec![0, 1, 3]] {
        let mut molecule = molecule();
        molecule.state.rings.atoms = vec![ring];
        assert_invalid_state(molecule, "invalid cached cycle");
    }
    let mut uninitialized = molecule();
    uninitialized.state.rings.kind = crate::stereo::perception::RingKind::None;
    assert_invalid_state(uninitialized, "uninitialized ring cache with cycles");
    for member in [0, 5, -5, i32::MIN] {
        let mut molecule = molecule();
        molecule
            .state
            .properties
            .atoms
            .first_mut()
            .unwrap()
            .ring_members = Some(vec![member]);
        assert_invalid_state(molecule, "invalid stereo ring member");
    }
    let mut molecule = molecule();
    molecule
        .state
        .metadata
        .bonds
        .first_mut()
        .unwrap()
        .stereo_atoms = vec![4];
    assert_invalid_state(molecule, "invalid stereo atom");
}

#[test]
fn generation_boundaries_reject_invalid_coordinates() {
    for positions in [
        vec![],
        vec![
            Point3 {
                x: f64::INFINITY,
                y: 0.0,
                z: 0.0
            };
            4
        ],
    ] {
        let mut molecule = molecule();
        molecule.positions = Some(positions);
        assert!(molecule.validate().is_err());
        assert!(encode(&molecule, super::super::DEFAULT_HEAP_BYTES).is_err());
        assert!(
            wire::Request {
                heap_bytes: super::super::DEFAULT_HEAP_BYTES,
                operation: wire::Operation::Generate(Box::new(molecule)),
            }
            .validate()
            .is_err()
        );
    }
}

#[test]
fn structural_boundaries_do_not_run_chemical_preparation() {
    // An odd aromatic carbon cycle cannot be kekulized. It is still a
    // structurally valid unsanitized state and can cross the Read boundary.
    let mut state = smiles::prepare("C1CCCC1").unwrap().state;
    for atom in &mut state.graph.atoms {
        atom.aromatic = true;
    }
    for bond in &mut state.graph.bonds {
        bond.aromatic = true;
        bond.order = 4;
    }
    state.valences = state.graph.provisional_valences().unwrap();
    let molecule = Molecule {
        state,
        positions: None,
    };
    assert!(matches!(
        Molecule::prepare(&molecule.state, None),
        Err(crate::inchi::input::Error::Kekule(_))
    ));
    let budget = super::super::DEFAULT_HEAP_BYTES;
    let request = encode(&molecule, budget).unwrap();
    wire::decode::<wire::Request>(&request, MAX_REQUEST_BYTES)
        .unwrap()
        .validate()
        .unwrap();
    let actual = decode_import(&imported(&molecule), "InChI=1S/CH4/h1H4").unwrap();
    assert_eq!(
        serde_json::to_value(actual.state.unwrap()).unwrap(),
        serde_json::to_value(molecule.state).unwrap()
    );
}

fn generated(status: Status, inchi: &str) -> Vec<u8> {
    wire::encode(
        &wire::Response {
            version: kernel::VERSION.into(),
            result: Ok(wire::Reply::Generated(kernel::Generated {
                status: i32::from(status.code()),
                inchi: inchi.into(),
                message: String::new(),
                log: String::new(),
                auxiliary: String::new(),
                diagnostics: vec![],
            })),
        },
        super::super::MAX_RESPONSE_BYTES,
    )
    .unwrap()
}

#[test]
fn failure_statuses_cannot_publish_an_identifier() {
    for status in [
        Status::Break,
        Status::Skipped,
        Status::Empty,
        Status::Error,
        Status::Fatal,
        Status::Unknown,
        Status::Busy,
    ] {
        assert!(
            matches!(
                decode(&generated(status, "InChI=1S/CH4/h1H4"), &molecule()),
                Err(Error::Protocol(_))
            ),
            "{status:?} with an identifier must be a protocol error"
        );
        let empty = decode(&generated(status, ""), &molecule()).unwrap();
        assert_eq!(empty.status, status);
        assert!(empty.inchi.is_empty());
    }
}

#[test]
fn successful_and_warning_statuses_preserve_identifiers() {
    for status in [Status::Success, Status::Warning] {
        for inchi in ["", "InChI=1S/CH4/h1H4"] {
            let result = decode(&generated(status, inchi), &molecule()).unwrap();
            assert_eq!(result.status, status);
            assert_eq!(result.inchi, inchi);
        }
    }
}

#[test]
fn nonstandard_generation_requires_the_requested_group_and_every_centre() {
    let input = Molecule::prepare(
        &smiles::read("C[C@H](O)[C@H](F)Cl |o1:1,3|")
            .unwrap()
            .prepared
            .state,
        None,
    )
    .unwrap();
    let base = "InChI=1/C3H6ClFO/c1-2(6)3(4)5/h2-3,6H,1H3";
    let ok = generated(Status::Success, &format!("{base}/t2-,3-/s2"));
    assert!(decode(&ok, &input).is_ok());
    assert!(matches!(decode(&ok, &molecule()), Err(Error::Protocol(_))));
    for layers in [
        "t2-,3-/s3",
        "t2-/s2",
        "t2-,2-/s2",
        "t2-,3?/s2",
        "t2-,3-/m0/s2",
        "t2-,3-/s2/f",
    ] {
        let frame = generated(Status::Success, &format!("{base}/{layers}"));
        assert!(
            matches!(decode(&frame, &input), Err(Error::Protocol(_))),
            "{layers}"
        );
    }
    let standard = generated(
        Status::Success,
        "InChI=1S/C3H6ClFO/c1-2(6)3(4)5/h2-3,6H,1H3/t2-,3-/m0/s1",
    );
    assert!(matches!(decode(&standard, &input), Err(Error::Protocol(_))));
}

#[test]
fn normalization_must_preserve_both_the_carbon_and_phosphorus_centres() {
    let state = smiles::read("C[C@H](F)[P@](C)(=O)O |o1:1,3|")
        .unwrap()
        .prepared
        .state;
    let input = Molecule::prepare(&state, None).unwrap();
    // -SRel produces /t3-/s2 after normalization removes P stereochemistry.
    let output = super::super::generate_in_process(&input).unwrap();
    assert!(output.inchi.is_empty());
    assert!(output.auxiliary.is_empty());
    assert!(output.diagnostics.iter().any(|d| d == groups::LOST));
}

#[test]
fn import_handles_isotopic_stereo_and_rejects_ambiguous_groups() {
    use super::super::{generate_in_process, read_in_process};
    for expected in [
        "InChI=1/C4H10O/c1-3-4(2)5/h4-5H,3H2,1-2H3/t4-/s2/i3D/t3-,4+",
        "InChI=1/C5H9FO/c1-5(7)3-2-4-6/h2,4-5,7H,3H2,1H3/b4-2+/t5-/s2",
    ] {
        let state = read_in_process(expected).unwrap().state.unwrap();
        let input = Molecule::prepare(&state, None).unwrap();
        assert_eq!(generate_in_process(&input).unwrap().inchi, expected);
    }
    for text in [
        "InChI=1/C3H7NO2/c1-2(4)3(5)6/h2H,4H2,1H3,(H,5,6)/t2-/s02",
        "InChI=1/C3H7NO2/c1-2(4)3(5)6/h2H,4H2,1H3,(H,5,6)/t2-/s03",
        "InChI=1/C3H7NO2/c1-2(4)3(5)6/h2H,4H2,1H3,(H,5,6)/t2-/s+2",
        "InChI=1/C3H7NO2/c1-2(4)3(5)6/h2H,4H2,1H3,(H,5,6)/t2-/s+3",
        "InChI=1/C2H5ClO.C2H5FO/c2*1-2(3)4/h2*2,4H,1H3/t2*2-/s03",
        "InChI=1/C3H6ClFO/c1-2(6)3(4)5/h2-3,6H,1H3/t2-,3?/s2",
        "InChI=1/C3H6ClFO/c1-2(6)3(4)5/h2-3,6H,1H3/t2-,3-/s2/f",
        "InChI=1/C5H8/c1-3-5-4-2/h3-4H,1-2H3/t5-/s2",
        "InChI=1/C2H5ClO.C2H5FO/c2*1-2(3)4/h2*2,4H,1H3/t2*2-/s2",
        "InChI=1/C2H5ClO.C2H5FO/c2*1-2(3)4/h2*2,4H,1H3/t2*2-/s2\tlabel",
        "InChI=1/C2H5ClO.C2H5FO/c2*1-2(3)4/h2*2,4H,1H3/t2*2-/s3\\AA",
    ] {
        assert!(
            matches!(read_in_process(text), Err(Error::Rejected(_))),
            "{text}"
        );
    }
}

#[test]
fn kernel_and_client_restore_group_before_record_suffixes() {
    let id = "InChI=1/C3H7NO2/c1-2(4)3(5)6/h2H,4H2,1H3,(H,5,6)/t2-/s3";
    for suffix in [
        "",
        "\nAuxInfo=1/0/N:1,2",
        "\r\nAuxInfo=1/0/N:1,2",
        "\tlabel",
        "\\AA",
        "\0/s2",
    ] {
        let text = format!("{id}{suffix}");
        let direct = kernel::read(&text, output::Options::default()).unwrap();
        let client = super::super::read_in_process(&text).unwrap();
        for imported in [direct, client] {
            let state = imported.state.unwrap();
            let group = groups::for_state(&state).unwrap().unwrap();
            assert_eq!((group.kind, group.atoms.len()), (2, 1), "{text}");
            let input = Molecule::prepare(&state, None).unwrap();
            assert_eq!(kernel::generate(&input).unwrap().inchi, id);
        }
    }
}

#[test]
fn stale_helper_cannot_turn_racemic_into_absolute_or_relative() {
    let id = "InChI=1/C3H7NO2/c1-2(4)3(5)6/h2H,4H2,1H3,(H,5,6)/t2-/s3\\AA";
    for smiles in ["C[C@H](N)C(=O)O", "C[C@H](N)C(=O)O |o1:1|"] {
        let state = smiles::read(smiles).unwrap().prepared.state;
        let input = Molecule::prepare(&state, None).unwrap();
        assert!(matches!(
            decode_import(&imported(&input), id),
            Err(Error::Protocol(_))
        ));
    }
}

#[test]
fn one_group_cannot_absorb_an_absolute_centre_or_an_axis() {
    let mixed = smiles::read("C[C@H](O)[C@H](F)Cl |o1:1|")
        .unwrap()
        .prepared
        .state;
    assert!(groups::for_state(&mixed).is_err());
    let axial = smiles::read("c1(-c2c(Br)cccc2Cl)c([C@H](O)C)cccc1[C@@H](O)C |wU:0.9,o1:10,17|")
        .unwrap()
        .prepared
        .state;
    assert!(
        axial
            .metadata
            .bonds
            .iter()
            .any(|b| matches!(b.stereo, 6 | 7))
    );
    assert!(groups::for_state(&axial).is_err());
}
