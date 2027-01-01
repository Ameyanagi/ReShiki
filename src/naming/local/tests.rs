#[cfg(unix)]
use super::client::CancelOnDrop as StopOnDrop;
use super::client::transient_measurement_error;
use super::*;
use serde_json::json;
#[cfg(unix)]
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn reply(smiles: &str) -> serde_json::Value {
    use nazuchem_ir::{
        Atom, Bond, BondOrder, Molecule, Ref, Stereo, StereoGroup, StereoGroupKind, Winding,
    };
    let state = crate::chemistry::smiles::read(smiles)
        .unwrap()
        .prepared
        .state;
    let mut molecule = Molecule {
        atoms: state
            .graph
            .atoms
            .iter()
            .zip(&state.valences)
            .map(|(atom, valence)| Atom {
                element: atom.atomic_number,
                isotope: (atom.isotope != 0).then_some(atom.isotope),
                charge: atom.charge,
                hydrogens: (u32::from(atom.explicit_hydrogens) + valence.implicit_hydrogens) as u8,
                hydrogens_stated: atom.no_implicit,
                radical_electrons: atom.radical_electrons,
                ..Default::default()
            })
            .collect(),
        bonds: state
            .graph
            .bonds
            .iter()
            .map(|bond| Bond {
                atoms: [bond.a as u32, bond.b as u32],
                order: match bond.order {
                    1 => BondOrder::Single,
                    2 => BondOrder::Double,
                    3 => BondOrder::Triple,
                    _ => panic!("unsupported fixture bond"),
                },
            })
            .collect(),
        ..Default::default()
    };
    for (center, metadata) in state.metadata.atoms.iter().enumerate() {
        if !matches!(metadata.chiral_tag, 1 | 2) {
            continue;
        }
        let mut neighbors = state
            .graph
            .bonds
            .iter()
            .filter_map(|bond| {
                if bond.a == center {
                    Some(Ref::Atom(bond.b as u32))
                } else if bond.b == center {
                    Some(Ref::Atom(bond.a as u32))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        if neighbors.len() == 3 {
            neighbors.push(Ref::ImplicitHydrogen);
        }
        molecule.stereo.push(Stereo::Tetrahedral {
            center: center as u32,
            neighbors: neighbors.try_into().unwrap(),
            winding: if metadata.chiral_tag == 1 {
                Winding::Clockwise
            } else {
                Winding::Anticlockwise
            },
        });
    }
    for group in &state.metadata.groups {
        let kind = match group.kind {
            1 => StereoGroupKind::Or(group.read_id),
            2 => StereoGroupKind::And(group.read_id),
            _ => continue,
        };
        let stereo = molecule
            .stereo
            .iter()
            .enumerate()
            .filter_map(|(index, stereo)| match stereo {
                Stereo::Tetrahedral { center, .. } if group.atoms.contains(&(*center as usize)) => {
                    Some(index as u32)
                }
                _ => None,
            })
            .collect();
        molecule.stereo_groups.push(StereoGroup { kind, stereo });
    }
    json!({"operation":"parse","protocol":worker::PROTOCOL,"backend":worker::BACKEND,"port_version":worker::PORT_VERSION,"upstream_version":worker::UPSTREAM_VERSION,"upstream_commit":worker::UPSTREAM_COMMIT,"resource_fingerprint":worker::RESOURCE_FINGERPRINT,"options":worker::OPTIONS,"name":"example","status":"SUCCESS","message":"","warnings":[],"molecule":molecule})
}

#[test]
fn worker_parse_round_trip_keeps_parent_locants_in_smiles_order() {
    let name = "ethanol";
    let bytes = worker::respond(&parse_request(name).unwrap()).unwrap();
    let record = parse_result(name, &bytes).unwrap();
    let locants = record.locants.unwrap();
    assert_eq!(locants.smiles, record.smiles);
    let graph = crate::chemistry::smiles::parse(&locants.smiles)
        .unwrap()
        .graph;
    assert_eq!(locants.atoms.len(), graph.atoms.len());
    for (atom, locant) in graph.atoms.iter().zip(&locants.atoms) {
        assert_eq!(locant.is_some(), atom.atomic_number == 6);
    }
    let mut bad = reply("CCO");
    bad["molecule"]["parent"] = json!([999]);
    assert!(matches!(parse(bad), Err(Error::Worker(_))));
}
fn parse(value: serde_json::Value) -> Result<Record, Error> {
    parse_reply(&serde_json::to_vec(&value).unwrap(), "example")
}

#[test]
fn strict_adapter_rejects_semantic_loss_and_inconsistent_provenance() {
    assert_eq!(parse(reply("C(C)O")).unwrap().canonical_smiles, "CCO");
    for smiles in ["[CH3]", "*C", "C[C@H](O)[C@H](F)Cl |&1:1,o2:3|"] {
        assert!(
            matches!(parse(reply(smiles)), Err(Error::Rejected(_))),
            "Simplified unsupported {smiles}"
        );
    }
    assert_eq!(parse(reply("[Cl-].[Na+]")).unwrap().smiles, "[Na+].[Cl-]");
    assert_eq!(
        parse(reply("CC(=O)[O-].O.[Na+].[K+].[Cl-]"))
            .unwrap()
            .smiles,
        "[Na+].[K+].CC(=O)[O-].O.[Cl-]"
    );
    assert!(matches!(
        parse(reply(&"C".repeat(513))),
        Err(Error::Rejected(_))
    ));
    for (key, value) in [
        ("protocol", json!(worker::PROTOCOL - 1)),
        ("backend", json!("external-engine")),
        ("port_version", json!("3.0.0")),
        ("upstream_version", json!("3.0.0")),
        ("upstream_commit", json!("different-source")),
        ("resource_fingerprint", json!("different-resources")),
        ("options", json!("plain-smiles")),
        ("name", json!("older-input")),
        ("status", json!("UNKNOWN")),
        ("molecule", json!(null)),
        (
            "warnings",
            json!([{"kind":"APPEARS_AMBIGUOUS","message":"Missing locant"}]),
        ),
        (
            "warnings",
            json!([{"kind":"STEREOCHEMISTRY_IGNORED","message":"Optical rotation cannot assign R/S"}]),
        ),
    ] {
        let mut result = reply("CCO");
        result[key] = value;
        let error = parse(result).unwrap_err();
        if matches!(key, "molecule" | "warnings") {
            assert!(matches!(error, Error::Rejected(_)), "{key}: {error}");
        } else {
            assert!(matches!(error, Error::Worker(_)), "{key}: {error}");
        }
    }
    let complete = serde_json::to_vec(&reply("CCO")).unwrap();
    let mut oversized = complete.clone();
    oversized.resize(OUTPUT_LIMIT + 1, b' ');
    for invalid in [
        &complete[..complete.len() - 1],
        &complete.repeat(2),
        &oversized,
    ] {
        assert!(matches!(
            parse_reply(invalid, "example"),
            Err(Error::Worker(_))
        ));
    }
    assert!(matches!(
        parse_reply(b"invalid", "example"),
        Err(Error::Worker(_))
    ));
}

#[test]
fn generation_verification_accepts_salts_and_radicals_without_relaxing_import() {
    // Import accepts salts on its own terms; radicals stay generation-only.
    for (name, smiles, imports) in [
        ("sodium acetate", "CC(=O)[O-].[Na+]", true),
        ("methyl", "[CH3]", false),
    ] {
        let request = verification_request(name).unwrap();
        let output = worker::respond(&request).unwrap();
        let record = verification_result(name, &output).unwrap();
        super::super::verify_identity(smiles, &record.smiles).unwrap();
        assert!(
            parse_result(name, &output).is_err(),
            "Verification reply passed as strict import"
        );
        let strict = worker::respond(&parse_request(name).unwrap()).unwrap();
        assert_eq!(parse_result(name, &strict).is_ok(), imports, "{name}");
    }
}

#[test]
fn generation_verification_accepts_only_one_relative_cx_group() {
    for smiles in ["C[C@H](O)C(=O)O |o1:1|", "C[C@H](O)C(=O)[O-].[Na+] |o12:1|"] {
        let mut value = reply(smiles);
        value["options"] = json!(worker::GENERATION_OPTIONS);
        let record = verification_result("example", &serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(record.smiles, smiles);
        assert_eq!(record.locants.unwrap().smiles, smiles);
        let imported = parse(reply(smiles)).unwrap();
        assert_eq!(imported.smiles, smiles);
        assert!(imported.canonical_smiles.contains("|o1:"));
        assert!(imported.synonyms.is_empty());
    }
    for group in [
        json!([{"kind":"and","id":1,"stereo":[0]}]),
        json!([{"kind":"or","id":1,"stereo":[0]}, {"kind":"or","id":2,"stereo":[1]}]),
    ] {
        let mut value = reply("C[C@H](O)[C@H](Cl)C");
        value["molecule"]["stereo_groups"] = group;
        value["options"] = json!(worker::GENERATION_OPTIONS);
        assert!(matches!(
            verification_result("example", &serde_json::to_vec(&value).unwrap()),
            Err(Error::Rejected(_))
        ));
    }
    let mut labelled = reply("C[C@H](O)C(=O)O |o1:1|");
    labelled["molecule"]["atoms"][0]["label"] = json!("label");
    labelled["options"] = json!(worker::GENERATION_OPTIONS);
    assert!(matches!(
        verification_result("example", &serde_json::to_vec(&labelled).unwrap()),
        Err(Error::Rejected(_))
    ));
    for (key, value) in [
        ("nazuchem_ir", json!(2)),
        ("unknown", json!(true)),
        ("stereo", json!([{"kind":"allene"}])),
    ] {
        let mut malformed = reply("CCO");
        malformed["molecule"][key] = value;
        assert!(matches!(parse(malformed), Err(Error::Worker(_))));
    }
}

#[test]
fn named_group_identity_preserves_kind_members_and_relative_winding() {
    let identity = |smiles: &str| parse(reply(smiles)).unwrap().canonical_smiles;
    let pair = identity("C[C@H](O)[C@@H](F)Cl |&1:1,3|");
    let mirror = identity("C[C@@H](O)[C@H](F)Cl |&7:1,3|");
    assert_eq!(pair, mirror);
    super::super::verify_identity(&pair, "C[C@@H](O)[C@H](F)Cl |&7:1,3|").unwrap();
    for different in [
        "C[C@H](O)[C@@H](F)Cl",
        "C[C@H](O)[C@@H](F)Cl |o1:1,3|",
        "C[C@H](O)[C@H](F)Cl |&1:1,3|",
        "C[C@H](O)[C@@H](F)Cl |&1:1|",
    ] {
        assert!(
            super::super::verify_identity(&pair, different).is_err(),
            "{different}"
        );
    }
}

#[tokio::test]
async fn actual_parser_keeps_relative_and_racemic_groups_in_editable_drawings() {
    use crate::engine::{LocalEngine, Request};
    for (name, kind, members) in [
        ("bicyclo[2.2.1]heptan-2-exo-ol", "o", 3),
        ("rel-bicyclo[2.2.1]heptan-2-exo-ol", "o", 3),
        ("rac-bicyclo[2.2.1]heptan-2-exo-ol", "&", 3),
        ("rac-(2R)-2-hydroxypropanoic acid", "&", 1),
        ("(rac)-lactic acid", "&", 1),
        ("rel-(1R,2R)-cyclohexane-1,2-diol", "o", 2),
        ("rel-(2R,3R)-3-chlorobutan-2-ol", "o", 2),
    ] {
        let record = resolve_name(name, Cancel::default())
            .await
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let group = format!("|{kind}1:");
        assert!(record.smiles.contains(&group), "{name}: {}", record.smiles);
        assert!(record.canonical_smiles.contains(&group));
        assert!(record.synonyms.is_empty());
        let response = LocalEngine::in_process()
            .request(Request::import_prepared(record.prepared.unwrap()))
            .await
            .unwrap();
        let doc = response.document.unwrap();
        assert_eq!(
            doc.atoms
                .iter()
                .filter(|a| a.stereo_group.is_some())
                .count(),
            members,
            "{name}"
        );
        let actual = super::super::structure_smiles(&doc).unwrap();
        super::super::verify_identity(&record.canonical_smiles, &actual)
            .unwrap_or_else(|error| panic!("{name}: {error} ({actual})"));
    }
}

#[tokio::test]
async fn actual_parser_imports_achiral_cages_without_stereo_groups() {
    for name in [
        "8-methyl-8-azabicyclo[3.2.1]octan-3-endo-ol",
        "8-methyl-8-azabicyclo[3.2.1]octan-3-exo-ol",
        "8-azabicyclo[3.2.1]octan-3-endo-ol",
    ] {
        let record = resolve_name(name, Cancel::default())
            .await
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(!record.smiles.contains('|'), "{name}: {}", record.smiles);
        assert!(record.warnings.is_empty(), "{name}");
    }
}

/// Independently written graphs encode substituent positions, ring topology
/// and known CIP priorities. They are not copied from OPSIN's generated SMILES.
#[tokio::test]
async fn pinned_local_engine_matches_independent_connected_graphs_and_stereo() -> Result<(), String>
{
    for (name, expected) in [
        ("ethanol", "CCO"),
        (
            "ethyl 3-(4-hydroxyphenyl)-2-methylpropanoate",
            "CCOC(=O)C(C)Cc1ccc(O)cc1",
        ),
        ("bicyclo[2.2.1]heptane", "C1CC2CCC1C2"),
        ("spiro[4.5]decane", "C1CCC2(C1)CCCCC2"),
        ("1,3-thiazole", "c1cscn1"),
        ("acetic acid", "CC(=O)O"),
        ("phenol", "Oc1ccccc1"),
        ("(R)-lactic acid", "C[C@@H](O)C(=O)O"),
        ("(S)-lactic acid", "C[C@H](O)C(=O)O"),
        ("(E)-but-2-ene", "C/C=C/C"),
        ("(Z)-but-2-ene", "C/C=C\\C"),
        ("lactic acid", "CC(O)C(=O)O"),
        ("(S)-6-methylhepta-4,5-dien-2-ol", "C[C@@H](CC=C=C(C)C)O"),
        ("ethan-1-ol-1-13C", "C[13CH2]O"),
        ("ethanoate", "CC(=O)[O-]"),
    ] {
        let record = resolve_name(name, Cancel::default())
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        super::super::verify_identity(expected, &record.smiles)
            .map_err(|e| format!("{name}: {e}"))?;
        assert_eq!(record.provenance, Provenance::OpsinRust);
        assert!(record.warnings.is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn actual_parser_accepts_whole_salts_cation_first() -> Result<(), String> {
    for (name, expected) in [
        ("sodium chloride", "[Na+].[Cl-]"),
        ("potassium bromide", "[K+].[Br-]"),
        ("sodium acetate", "[Na+].CC(=O)[O-]"),
        ("triethylamine hydrochloride", "CCN(CC)CC.Cl"),
    ] {
        let record = resolve_name(name, Cancel::default())
            .await
            .map_err(|error| error.to_string())?;
        super::super::verify_identity(expected, &record.smiles)
            .map_err(|error| format!("{name}: {error}"))?;
        let first =
            crate::chemistry::smiles::parse(record.smiles.split('.').next().unwrap()).unwrap();
        if name.starts_with("sodium") || name.starts_with("potassium") {
            assert!(
                first
                    .graph
                    .atoms
                    .iter()
                    .map(|a| i32::from(a.charge))
                    .sum::<i32>()
                    > 0,
                "{name}: {}",
                record.smiles
            );
        }
        assert!(record.warnings.is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn actual_parser_rejects_ambiguous_stereo_polymers_and_unknown_names() {
    for name in [
        "bromobutane",
        "(+)-butan-2-ol",
        "(-)-lactic acid",
        "(+)-ethyl lactate",
        "(+)-limonene",
        "(2R)-(+)-butane-2,3-diol",
        "(S)-(+)-hex-4-en-2-ol",
        // The ring's cis/trans pair is left unspecified.
        "(R)-(+)-1-(4-methylcyclohexyl)ethan-1-ol",
        // Native legacy perception cannot certify cumulene stereo completeness,
        // including that the first example's axis is achiral. Keep both strict.
        "(S)-(+)-6-methylhepta-4,5-dien-2-ol",
        "(S)-(+)-hepta-4,5-dien-2-ol",
        "poly(ethylene)",
        "acetic",
        "phenyl",
        "(R)-ethanol",
        "reshiki-no-such-chemical-name-50",
        "aspirin",
    ] {
        let error = resolve_name(name, Cancel::default()).await.expect_err(name);
        assert!(!error.to_string().is_empty(), "No explanation for {name}");
        assert!(matches!(error, Error::Rejected(_)), "{name}: {error}");
    }
    for name in ["", "\nethanol", &"x".repeat(2049)] {
        assert!(matches!(
            resolve_name(name, Cancel::default()).await,
            Err(Error::Rejected(_))
        ));
    }
}

#[tokio::test]
async fn rotation_signs_require_explicit_complete_stereo() -> Result<(), String> {
    for (name, expected, warning) in [
        (
            "(R)-(+)-lactic acid",
            "C[C@@H](O)C(=O)O",
            "Rotation sign (+) ignored; structure from (R)",
        ),
        (
            "(S)-(+)-butan-2-ol",
            "C[C@@H](CC)O",
            "Rotation sign (+) ignored; structure from (S)",
        ),
        (
            "(S)-(−)-butan-2-ol",
            "C[C@@H](CC)O",
            // OPSIN normalizes the minus sign in the ignored term.
            "Rotation sign (-) ignored; structure from (S)",
        ),
        (
            "(S)-(+)-ibuprofen",
            "C[C@@H](c1ccc(CC(C)C)cc1)C(=O)O",
            "Rotation sign (+) ignored; structure from (S)",
        ),
        (
            "(2S,4E)-(+)-hex-4-en-2-ol",
            "C[C@@H](C/C=C/C)O",
            "Rotation sign (+) ignored; structure from (2S,4E)",
        ),
        (
            "(2R,3S)-(-)-butane-2,3-diol",
            "C[C@H](O)[C@H](O)C",
            "Rotation sign (-) ignored; structure from (2R,3S)",
        ),
    ] {
        let record = resolve_name(name, Cancel::default())
            .await
            .map_err(|error| format!("{name}: {error}"))?;
        super::super::verify_identity(expected, &record.smiles)
            .map_err(|error| format!("{name}: {error}"))?;
        assert_eq!(record.title, name);
        assert_eq!(record.warnings, [warning]);
    }
    Ok(())
}

#[test]
fn cip_descriptor_sets_are_not_letters_in_words() {
    for (name, expected) in [
        ("(S)-(+)-butan-2-ol", vec!["(S)"]),
        ("(2S,3R)-(+)-example", vec!["(2S,3R)"]),
        ("(1r,2s,3M,4P)-example", vec!["(1r,2s,3M,4P)"]),
        ("(1aR,2'S)-example", vec!["(1aR,2'S)"]),
        ("(2R,4E)-example", vec!["(2R,4E)"]),
        ("(+)-wordsR", vec![]),
        ("(wordS)-example", vec![]),
        ("(E)-example", vec![]),
        ("(N-methyl)-example", vec![]),
    ] {
        assert_eq!(cip_descriptors(name), expected, "{name}");
    }
}

#[test]
fn other_warnings_still_reject_rotation_and_cip_names() {
    let name = "(S)-(+)-butan-2-ol";
    for warning in [
        json!({"kind":"APPEARS_AMBIGUOUS", "message":"Missing locant"}),
        json!({"kind":"STEREOCHEMISTRY_IGNORED", "message":"Unsupported stereo"}),
    ] {
        let mut value = reply("C[C@@H](CC)O");
        value["name"] = json!(name);
        value["status"] = json!("WARNING");
        value["warnings"] = json!([
            {"kind":"STEREOCHEMISTRY_IGNORED", "message":"Optical rotation cannot be algorithmically used to assign stereochemistry. This term was ignored: (+)-"},
            warning,
        ]);
        assert!(matches!(
            parse_reply(&serde_json::to_vec(&value).unwrap(), name),
            Err(Error::Rejected(_))
        ));
    }
}

#[test]
fn parser_cannot_accept_a_rule_generation_response() {
    let response = serde_json::json!({"operation":"generate", "protocol":worker::PROTOCOL,
        "profile":super::super::openclatura::PROFILE,"input":"CCO","result":{"Ok":{"text":"ethanol","status":{"status":"preferred"},"alternatives":[],"omitted_stereo":[],"omitted_units":0}}});
    assert!(
        parse_reply(&serde_json::to_vec(&response).unwrap(), "example")
            .unwrap_err()
            .to_string()
            .contains("different operation")
    );
}

#[test]
fn expanded_notation_is_bounded_before_sending_the_worker_request() {
    for name in [
        format!("{}Trp", "Trp-".repeat(180)),
        format!("{}Glc", "Gal(b1-4)".repeat(100)),
    ] {
        assert!(name.len() < worker::MAX_NAME_BYTES);
        let error = parse_request(&name).unwrap_err();
        assert!(matches!(error, Error::Rejected(_)));
        assert!(error.to_string().contains("expanded name"));
    }
}

#[tokio::test]
async fn missing_native_worker_fails_without_a_foreign_runtime_or_service() {
    let _parser_slot = SLOTS.acquire().await.unwrap();
    let path = std::env::temp_dir().join("reshiki-test-no-native-executable-50");
    let error = run_with_executable("ethanol", &Cancel::default(), &path).unwrap_err();
    assert!(matches!(error, Error::Worker(_)));
    assert!(
        error
            .to_string()
            .contains("Could not start bounded local naming worker")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn cancellation_kills_and_reaps_child_and_removes_private_payload() {
    // Fault fixtures obey the same one-parser budget as actual native parser requests.
    let _parser_slot = SLOTS.acquire().await.unwrap();
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let helper = directory.path().join("helper");
    let pid = directory.path().join("pid");
    let cwd = directory.path().join("cwd");
    let ready = directory.path().join("ready");
    std::fs::write(
        &helper,
        format!(
            "#!/bin/sh\nprintf '%s' \"$$\" > '{}'\npwd > '{}'\nprintf ready > '{}'\nexec /bin/sleep 30\n",
            pid.display(),
            cwd.display(),
            ready.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let cancel = Cancel::default();
    let _stop = StopOnDrop(cancel.clone());
    let worker_cancel = cancel.clone();
    let mut worker = tokio::task::spawn_blocking(move || {
        run_with_executable("ethanol", &worker_cancel, &helper)
    });
    let startup_started = Instant::now();
    let deadline = startup_started + Duration::from_secs(10);
    while !ready.is_file() {
        assert!(
            Instant::now() < deadline,
            "Fixture did not reach its startup marker"
        );
        tokio::select! {
            result = &mut worker => panic!("Fixture exited before readiness: {result:?}"),
            () = tokio::time::sleep(POLL) => {},
        }
    }
    let startup_elapsed = startup_started.elapsed();
    let child_pid = std::fs::read_to_string(&pid).unwrap();
    let work = std::fs::read_to_string(&cwd).unwrap();
    let cancellation_started = Instant::now();
    cancel.stop();
    let error = tokio::time::timeout(Duration::from_secs(3), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(matches!(error, Error::Cancelled(_)));
    assert!(error.to_string().contains("canceled"));
    let cancellation_elapsed = cancellation_started.elapsed();
    eprintln!(
        "cancellation phases: startup={startup_elapsed:?}; cancellation_before_cleanup_check={cancellation_elapsed:?}"
    );
    assert!(
        !Command::new("/bin/kill")
            .args(["-0", &child_pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    assert!(!Path::new(work.trim()).exists());
}

#[cfg(unix)]
#[tokio::test]
async fn exited_main_child_cannot_leave_a_descendant_holding_response_pipes() {
    let _parser_slot = SLOTS.acquire().await.unwrap();
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let helper = directory.path().join("helper");
    let mut response = reply("CCO");
    response["name"] = json!("ethanol");
    let output = serde_json::to_string(&response).unwrap();
    std::fs::write(
        &helper,
        format!("#!/bin/sh\ncat >/dev/null\n/bin/sleep 30 &\nprintf '%s' '{output}'\nexit 0\n"),
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let started = Instant::now();
    let result = run_with_executable("ethanol", &Cancel::default(), &helper).unwrap();
    assert_eq!(result.canonical_smiles, "CCO");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "An exited main child left its descendants/pipes alive"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_complete_response_cannot_hide_a_failed_worker_exit() {
    let _parser_slot = SLOTS.acquire().await.unwrap();
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let helper = directory.path().join("helper");
    let mut response = reply("CCO");
    response["name"] = json!("ethanol");
    let output = serde_json::to_string(&response).unwrap();
    std::fs::write(
        &helper,
        format!("#!/bin/sh\ncat >/dev/null\nprintf '%s' '{output}'\necho failed >&2\nexit 17\n"),
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let error = run_with_executable("ethanol", &Cancel::default(), &helper).unwrap_err();
    assert!(
        matches!(error, Error::Worker(ref message) if message.contains("exited with") && message.contains("failed"))
    );
}

#[cfg(unix)]
#[tokio::test]
async fn oversized_actual_child_output_is_bounded_and_worker_is_stopped() {
    let _parser_slot = SLOTS.acquire().await.unwrap();
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let helper = directory.path().join("helper");
    std::fs::write(
        &helper,
        "#!/bin/sh\ncat >/dev/null\nhead -c 65537 /dev/zero\nexec /bin/sleep 30\n",
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let started = Instant::now();
    let error = run_with_executable("ethanol", &Cancel::default(), &helper).unwrap_err();
    assert!(matches!(error, Error::Worker(_)));
    assert!(error.to_string().contains("output exceeded"));
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_queued_and_running_futures_recovers_the_worker_permit() {
    // Fault fixtures obey the same one-parser budget as actual native parser requests.
    let _parser_slot = SLOTS.acquire().await.unwrap();
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let helper = directory.path().join("helper");
    let pid = directory.path().join("pid");
    std::fs::write(
        &helper,
        format!(
            "#!/bin/sh\nprintf '%s' \"$$\" > '{}'\nexec /bin/sleep 30\n",
            pid.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let slots: &'static tokio::sync::Semaphore =
        Box::leak(Box::new(tokio::sync::Semaphore::new(1)));
    let held = slots.acquire().await.unwrap();
    let queued_helper = helper.clone();
    let queued = tokio::spawn(resolve_with(
        "ethanol",
        Cancel::default(),
        slots,
        move |name, cancel| run_with_executable(name, cancel, &queued_helper),
    ));
    tokio::time::sleep(POLL).await;
    queued.abort();
    assert!(queued.await.unwrap_err().is_cancelled());
    assert!(
        !pid.exists(),
        "A cancelled queued operation must not launch a child"
    );
    drop(held);
    let running = tokio::spawn(resolve_with(
        "ethanol",
        Cancel::default(),
        slots,
        move |name, cancel| run_with_executable(name, cancel, &helper),
    ));
    let deadline = Instant::now() + Duration::from_secs(3);
    while !pid.exists() {
        assert!(
            Instant::now() < deadline,
            "Fixture did not reach its startup marker"
        );
        tokio::time::sleep(POLL).await;
    }
    let child_pid = std::fs::read_to_string(&pid).unwrap();
    running.abort();
    assert!(running.await.unwrap_err().is_cancelled());
    let permit = tokio::time::timeout(Duration::from_secs(3), slots.acquire())
        .await
        .unwrap()
        .unwrap();
    assert!(
        !Command::new("/bin/kill")
            .args(["-0", &child_pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    drop(permit);
}

#[cfg(unix)]
#[tokio::test]
async fn an_escaped_pipe_holder_cannot_extend_the_completion_deadline() {
    let _parser_slot = SLOTS.acquire().await.unwrap();
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let helper = directory.path().join("helper");
    let detached_pid = directory.path().join("detached");
    let ready = directory.path().join("ready");
    let release = directory.path().join("release");
    // This deliberately violates the trusted-direct-executable contract. It
    // verifies bounded IO, without claiming process-group containment of setsid.
    #[cfg(target_os = "macos")]
    let detach = "/usr/bin/perl -MPOSIX -e 'POSIX::setsid() >= 0 or die; open(my $f, \">\", $ARGV[0]) or die; print $f \"$$\"; close($f); sleep 30;'";
    #[cfg(not(target_os = "macos"))]
    let detach =
        "/usr/bin/setsid /bin/sh -c 'printf %s \"$$\" > \"$1\"; exec /bin/sleep 30' ignored";
    // Perl/util-linux are adversarial TEST fixtures only, never app dependencies.
    std::fs::write(&helper, format!("#!/bin/sh\ncat >/dev/null\n{detach} '{}' &\nwhile [ ! -s '{}' ]; do /bin/sleep 0.01; done\nprintf '{{}}'\nprintf ready > '{}'\nwhile [ ! -f '{}' ]; do /bin/sleep 0.01; done\nexit 0\n", detached_pid.display(), detached_pid.display(), ready.display(), release.display())).unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    // Cleanup belongs to the adversarial fixture: a changed process group is
    // expressly outside the production Unix kill-group contract.
    struct Detached(std::path::PathBuf);
    impl Drop for Detached {
        fn drop(&mut self) {
            if let Ok(pid) = std::fs::read_to_string(&self.0)
                && pid.trim().parse::<u32>().is_ok_and(|pid| pid > 1)
            {
                let _ = Command::new("/bin/kill")
                    .args(["-KILL", pid.trim()])
                    .status();
            }
        }
    }
    let detached = Detached(detached_pid);
    let cancel = Cancel::default();
    let _stop = StopOnDrop(cancel.clone());
    let startup_started = Instant::now();
    let task = tokio::task::spawn_blocking(move || {
        let result = run_with_executable("ethanol", &cancel, &helper);
        (result, Instant::now())
    });
    let fixture_ready = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if ready.is_file() {
                return true;
            }
            if task.is_finished() {
                return false;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    assert_eq!(
        fixture_ready,
        Ok(true),
        "The pipe-holder fixture never became ready"
    );
    let startup_elapsed = startup_started.elapsed();
    // The production post-exit pipe guard starts after the leader exits. Gate
    // that exit so interpreter/spawn/observer startup is measured separately.
    let started = Instant::now();
    std::fs::write(&release, b"exit").unwrap();
    let (result, completed) = task.await.unwrap();
    let completion_elapsed = completed.duration_since(started);
    let cleanup_started = Instant::now();
    drop(detached);
    let cleanup_elapsed = cleanup_started.elapsed();
    eprintln!(
        "escaped-pipe phases: startup={startup_elapsed:?}; completion_before_cleanup={completion_elapsed:?}; cleanup={cleanup_elapsed:?}"
    );
    let error = result.unwrap_err();
    assert!(matches!(error, Error::Worker(_)));
    assert!(error.to_string().contains("response pipes"), "{error}");
    assert!(
        completion_elapsed < Duration::from_secs(3),
        "{completion_elapsed:?}"
    );
}
#[test]
fn measured_resource_breaches_cannot_enter_the_exit_race_grace_path() {
    // The production check classifies the error before inspecting exit status.
    // A measured RSS breach is Error::other, never one of the two missing-PID
    // errors that may race an exit and wait for it.
    assert!(!transient_measurement_error(&std::io::Error::other(
        "Local naming worker exceeded its resident-memory limit"
    )));
    for code in [1, 5, 12, 13, 22] {
        assert!(!transient_measurement_error(
            &std::io::Error::from_raw_os_error(code)
        ));
    }
    for code in [2, 3] {
        assert!(transient_measurement_error(
            &std::io::Error::from_raw_os_error(code)
        ));
    }
}

#[test]
fn retained_lactic_name_is_exact_and_requires_its_specific_absolute_graph() {
    for name in ["(+)-lactic acid", "(+)-LACTIC ACID"] {
        assert_eq!(parser_name(name).unwrap(), PLUS_LACTIC_PARSER_NAME);
        for smiles in [
            "C[C@H](O)C(=O)O",
            "C[C@@H](O)C(=O)O",
            "CC(O)C(=O)O",
            "C[C@H](O)C(=O)[O-]",
            "[13CH3][C@H](O)C(=O)O",
            "CC(O)CC(=O)O",
        ] {
            let mut value = reply(smiles);
            value["name"] = json!(PLUS_LACTIC_PARSER_NAME);
            let record = parse_reply(
                &serde_json::to_vec(&value).unwrap(),
                PLUS_LACTIC_PARSER_NAME,
            )
            .unwrap();
            let certified = certify_name(name, record);
            if smiles == PLUS_LACTIC_GRAPH {
                let record = certified.unwrap();
                assert_eq!(record.title, name);
                assert!(
                    record
                        .synonyms
                        .iter()
                        .any(|alias| alias.name == "(+)-lactic acid")
                );
                assert_eq!(
                    record.provenance,
                    Provenance::OpsinRustRetainedName {
                        source: "ChEBI:422"
                    }
                );
            } else {
                assert!(
                    matches!(certified, Err(Error::Rejected(_))),
                    "retained name lost semantics for {smiles}"
                );
            }
        }
    }
    for name in [
        "(+)-butan-2-ol",
        "(-)-lactic acid",
        "(+)-ethyl lactate",
        "(R)-(+)-lactic acid",
        "(+)-lactic acid sodium salt",
        "(+)-lactic acid extra",
        "(+)-lacticacid",
        "(+)-2-hydroxypropanoic acid",
        "lactic acid",
    ] {
        assert_eq!(parser_name(name).unwrap(), name);
    }
}

#[tokio::test]
async fn retained_plus_lactic_name_uses_local_parser_and_exact_s_reverse() -> Result<(), String> {
    for name in ["(+)-lactic acid", "  (+)-LACTIC ACID  "] {
        let record = resolve_name(name, Cancel::default())
            .await
            .map_err(|error| error.to_string())?;
        super::super::verify_identity(PLUS_LACTIC_GRAPH, &record.smiles)?;
        assert!(super::super::verify_identity("C[C@@H](O)C(=O)O", &record.smiles).is_err());
        assert!(super::super::verify_identity("CC(O)C(=O)O", &record.smiles).is_err());
        assert_eq!(record.title, name.trim());
        assert!(
            record
                .provenance
                .label()
                .contains("ChEBI:422 retained name")
        );
        assert!(record.warnings.is_empty());
        let generated = super::super::generate_name(
            &super::super::Identity {
                smiles: record.smiles,
                naming_smiles: None,
                unknown_stereo_smiles: None,
                write_unknown_stereo: false,
                warnings: vec![],
            },
            Cancel::default(),
        )
        .await
        .map_err(|error| error.to_string())?;
        assert_eq!(
            generated.systematic_name.as_deref(),
            Some(PLUS_LACTIC_PARSER_NAME)
        );
        assert_eq!(generated.provenance, Provenance::Openclatura);
    }
    Ok(())
}

#[test]
fn aromatic_anion_alkenes_keep_geometry_through_ir_verification() {
    for (configuration, smiles) in [
        ("E", "[Na+].Oc1ccc(/C=C/c2cc[n-]c2)cc1"),
        ("Z", "[Na+].Oc1ccc(/C=C\\c2cc[n-]c2)cc1"),
    ] {
        let name =
            format!("sodium 3-[(1{configuration})-2-(4-hydroxyphenyl)ethenyl]-1H-pyrrol-1-ide");
        let bytes = worker::respond(&verification_request(&name).unwrap()).unwrap();
        let record = verification_result(&name, &bytes).unwrap();
        super::super::verify_identity(smiles, &record.smiles).unwrap();
    }
}
