use super::*;
use crate::naming::NameStatus;
use serde_json::json;

/// Check only the syntax of a single relative CX group in a generation reply.
/// Reverse verification checks its parsed membership before accepting identity.
fn relative_stereo_smiles(smiles: &str) -> Option<&str> {
    let (graph, group) = smiles.split_once(" |o")?;
    let (number, atoms) = group.strip_suffix('|')?.split_once(':')?;
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    (digits(number) && atoms.split(',').all(digits)).then_some(graph)
}

#[test]
fn generated_record_keeps_reconstruction_smiles_order_for_locants() {
    let name = "ethanol";
    let reply = worker::respond(&super::super::local::parse_request(name).unwrap()).unwrap();
    let reconstructed = super::super::local::parse_result(name, &reply).unwrap();
    let expected = "CCO".to_owned();
    let identity = Identity {
        smiles: expected.clone(),
        naming_smiles: None,
        unknown_stereo_smiles: None,
        write_unknown_stereo: false,
        warnings: vec![],
    };
    let candidate = openclatura::Name {
        text: name.into(),
        status: NameStatus::Preferred,
        alternatives: vec![],
        omitted_stereo: vec![],
        omitted_units: 0,
        verification: None,
    };
    let generated = generated_record(&identity, expected, candidate, &reconstructed).unwrap();
    assert!(generated.locants.is_some());
    assert_eq!(generated.locants, reconstructed.locants);
    assert_eq!(generated.smiles, "CCO");
}

#[test]
fn rule_protocol_checks_profile_input_and_bounded_name() {
    let reply = json!({"operation":"generate","protocol":worker::PROTOCOL,"profile":openclatura::PROFILE,"input":"CCO","result":{"Ok":{"text":"ethanol","status":{"status":"preferred"},"alternatives":[],"omitted_stereo":[],"omitted_units":0}}});
    let bytes = serde_json::to_vec(&reply).unwrap();
    let generated = parse_response(&bytes, "CCO").unwrap();
    let mut oversized = bytes.clone();
    oversized.resize(worker::WIRE_LIMIT + 1, b' ');
    for invalid in [&bytes[..bytes.len() - 1], &bytes.repeat(2), &oversized] {
        assert!(matches!(
            parse_response(invalid, "CCO"),
            Err(Error::Worker(_))
        ));
    }
    assert_eq!(generated.text, "ethanol");
    assert_eq!(generated.status, NameStatus::Preferred);
    assert!(generated.alternatives.is_empty());
    for (key, value) in [
        ("protocol", json!(worker::PROTOCOL - 1)),
        ("profile", json!("other")),
        ("input", json!("CCC")),
        (
            "result",
            json!({"Ok":{"text":"","status":{"status":"preferred"}}}),
        ),
        (
            "result",
            json!({"Ok":{"text":"x".repeat(2049),"status":{"status":"preferred"}}}),
        ),
        ("result", json!({"Ok":{"text":"ethanol"}})),
        (
            "result",
            json!({"Ok":{"text":"ethanol","status":{"status":"unknown"}}}),
        ),
        (
            "result",
            json!({"Ok":{"text":"ethanol","status":{"status":"not_preferred"}}}),
        ),
        (
            "result",
            json!({"Ok":{"text":"ethanol","status":{"status":"preferred"},"unexpected":true}}),
        ),
        (
            "result",
            json!({"Ok":{"text":"ethanol","status":{"status":"preferred"},
                "alternatives":[{"name":"","status":{"status":"preferred"}}],"omitted_stereo":[],"omitted_units":0}}),
        ),
        ("result", json!({"Ok":"ethanol"})),
        (
            "result",
            json!({"Ok":{"text":"ethanol","status":{"status":"preferred"},
                "alternatives":[{"name":"x".repeat(2049),"status":{"status":"preferred"}}],"omitted_stereo":[],"omitted_units":0}}),
        ),
    ] {
        let mut bad = reply.clone();
        bad[key] = value;
        assert!(matches!(
            parse_response(&serde_json::to_vec(&bad).unwrap(), "CCO"),
            Err(Error::Worker(_))
        ));
    }
    let mut rejected = reply;
    rejected["result"] = json!({"Err":"openclatura: isotopic naming not ported"});
    assert_eq!(
        parse_response(&serde_json::to_vec(&rejected).unwrap(), "CCO").unwrap_err(),
        Error::Rejected("openclatura: isotopic naming not ported".into())
    );
}

#[tokio::test]
async fn phane_names_are_verified_alternatives() -> Result<(), String> {
    use crate::naming::{AlternativeName, NameReason};
    for (smiles, title, alternative) in [
        (
            "C1Cc2ccc(cc2)CCc2ccc1cc2",
            "tricyclo[8.2.2.2^{4,7}]hexadeca-1(12),4,6,10,13,15-hexaene",
            "1,4(1,4)-dibenzenacyclohexaphane",
        ),
        (
            "C1Cc2cccc(c2)CCc2cccc1c2",
            "tricyclo[9.3.1.1^{4,8}]hexadeca-1(15),4(16),5,7,11,13-hexaene",
            "1,4(1,3)-dibenzenacyclohexaphane",
        ),
    ] {
        let record = generate_name(
            &Identity {
                smiles: smiles.into(),
                naming_smiles: None,
                unknown_stereo_smiles: None,
                write_unknown_stereo: false,
                warnings: vec![],
            },
            Cancel::default(),
        )
        .await
        .map_err(|e| e.to_string())?;
        assert_eq!(record.title, title);
        assert_eq!(
            record.name_status,
            Some(NameStatus::NotPreferred(NameReason::Phane))
        );
        assert_eq!(
            record.alternatives,
            [AlternativeName {
                name: alternative.into(),
                status: NameStatus::Unverified(NameReason::Phane),
            }]
        );
    }
    Ok(())
}

#[test]
fn neutral_parent_verification_cannot_be_substituted_for_another_identity() {
    let mut reply = json!({"operation":"generate","protocol":worker::PROTOCOL,"profile":openclatura::PROFILE,
        "input":"[CH2+][CH2]","result":{"Ok":{"text":"ethene radical cation",
        "status":{"status":"not_preferred","reason":"radical_ion"},
        "alternatives":[],"omitted_stereo":[],"omitted_units":0,
        "verification":{"name":"ethene","smiles":"C=C"}}}});
    assert!(parse_response(&serde_json::to_vec(&reply).unwrap(), "[CH2+][CH2]").is_ok());
    for (field, wrong) in [("smiles", "CC"), ("name", "ethane")] {
        let mut bad = reply.clone();
        bad["result"]["Ok"]["verification"][field] = json!(wrong);
        assert!(matches!(
            parse_response(&serde_json::to_vec(&bad).unwrap(), "[CH2+][CH2]"),
            Err(Error::Worker(_))
        ));
    }
    reply["input"] = json!("CC");
    assert!(matches!(
        parse_response(&serde_json::to_vec(&reply).unwrap(), "CC"),
        Err(Error::Worker(_))
    ));
}

#[test]
fn worker_names_with_the_port_or_declines() {
    let generate = |smiles| {
        let reply = worker::respond(&generate_request(smiles).unwrap()).unwrap();
        parse_response(&reply, smiles)
    };
    let preferred = generate("CCO").unwrap();
    assert_eq!(preferred.text, "ethanol");
    assert_eq!(preferred.status, NameStatus::Preferred);
    let general = generate("CC(=NN)C").unwrap();
    assert_eq!(general.text, "propan-2-one hydrazone");
    assert_eq!(
        general.status,
        NameStatus::NotPreferred(super::super::NameReason::FunctionalClass)
    );
    let isotope = generate("[13CH3]CO").unwrap();
    assert!(isotope.text.contains("13C"));
}

#[test]
fn worker_declines_specified_cumulene_ez() {
    for smiles in ["C/C=C=C=C/C", r"C/C=C=C=C\C"] {
        let reply = worker::respond(&generate_request(smiles).unwrap()).unwrap();
        let error = parse_response(&reply, smiles).unwrap_err();
        assert!(
            error.to_string().contains("Naming does not support cumulene E/Z configuration yet; no less specific name was substituted"),
            "{smiles}: {error}"
        );
    }
}

#[tokio::test]
async fn native_worker_then_local_opsin_verifies_supported_names() -> Result<(), String> {
    // The removed rules namer's cases, which the harness checks in-process.
    let cases = include_str!("../../../tests/fixtures/s2n/rules_cases.tsv");
    for (smiles, expected_name) in cases.lines().skip(1).filter_map(|line| {
        let mut fields = line.split('\t');
        let smiles = fields.next()?;
        let name = fields.nth(1).filter(|name| !name.is_empty())?;
        Some((smiles, name))
    }) {
        let expected = super::super::canonical_smiles(smiles)?;
        let record = generate_name(
            &Identity {
                smiles: smiles.into(),
                naming_smiles: None,
                unknown_stereo_smiles: None,
                write_unknown_stereo: false,
                warnings: vec![],
            },
            Cancel::default(),
        )
        .await
        .map_err(|e| format!("{smiles} -> {expected_name}: {e}"))?;
        assert_eq!(record.canonical_smiles, expected);
        assert_eq!(record.provenance, Provenance::Openclatura);
        assert_eq!(record.systematic_name.as_deref(), Some(expected_name));
        assert!(record.name_status.is_some());
        // Source-labelled aliases supplement the generated name only after
        // exact graph reconstruction, including the two absolute enantiomers.
        let expected_aliases: Option<&[&str]> = match smiles {
            "CCO" => Some(&["ethanol", "ethyl alcohol"]),
            "C[C@H](O)C(=O)O" => Some(&["L-lactic acid", "(+)-lactic acid"]),
            "C[C@@H](O)C(=O)O" => Some(&["D-lactic acid"]),
            "CC(O)C(=O)O" => Some(&["lactic acid"]),
            "C" => Some(&[]),
            _ => None,
        };
        if let Some(expected) = expected_aliases {
            assert_eq!(
                record
                    .synonyms
                    .iter()
                    .map(|alias| alias.name.as_str())
                    .collect::<Vec<_>>(),
                expected,
                "Wrong retained identity for {smiles}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn independent_decoder_canary_catches_connectivity_stereo_isotope_charge_and_tautomer_loss()
-> Result<(), String> {
    for (expected, wrong_name) in [
        ("CCO", "methanol"),
        ("C[C@@H](O)C(=O)O", "(2S)-2-hydroxypropanoic acid"),
        ("C/C=C/C", "(2Z)-but-2-ene"),
        ("[13CH3]CO", "ethanol"),
        ("CC(=O)[O-]", "ethanoic acid"),
        ("C=CO", "ethanal"),
    ] {
        let parsed = super::super::resolve_name(wrong_name, Cancel::default())
            .await
            .map_err(|error| error.to_string())?;
        assert!(
            super::super::verify_identity(expected, &parsed.smiles).is_err(),
            "Lost semantics for {expected}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn native_species_generation_verifies_the_complete_identity_and_status() {
    use crate::naming::NameReason;
    for (smiles, name, status) in [
        (
            "[Na+]",
            "sodium(1+)",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "[Ca+2]",
            "calcium(2+)",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "[Fe+2]",
            "iron(2+)",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        ("CC(=O)[O-].[Na+]", "sodium acetate", NameStatus::Preferred),
        (
            "C[NH3+].[Cl-]",
            "methanaminium chloride",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "[Ca+2].[Cl-].[Cl-]",
            "calcium dichloride",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "[Na+].[Na+].O=S(=O)([O-])[O-]",
            "disodium sulfate",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "[CH3]",
            "methyl",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "C[CH]C",
            "propan-2-yl",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "[CH2]",
            "methylidene",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "[CH2][CH2]",
            "ethane-1,2-diyl",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "[OH]",
            "hydroxyl",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "C[O]",
            "methoxyl",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "C[NH]",
            "methanaminyl",
            NameStatus::Unverified(NameReason::UnauditedPath),
        ),
        (
            "[CH+]1[CH]C=CC=C1",
            "benzene radical cation",
            NameStatus::NotPreferred(NameReason::RadicalIon),
        ),
        (
            "[CH-]1[CH]C=CC2=CC=CC=C12",
            "naphthalene radical anion",
            NameStatus::NotPreferred(NameReason::RadicalIon),
        ),
        (
            "[CH2+][CH2]",
            "ethene radical cation",
            NameStatus::NotPreferred(NameReason::RadicalIon),
        ),
        (
            "C[B-](C)C",
            "trimethylborane radical anion",
            NameStatus::NotPreferred(NameReason::RadicalIon),
        ),
    ] {
        let expected = crate::naming::canonical_smiles(smiles).unwrap();
        let request = generate_request(&expected).unwrap();
        let reply = worker::respond(&request).unwrap();
        let candidate = parse_response(&reply, &expected).unwrap();
        let record = reconstruct(
            &Identity {
                smiles: smiles.into(),
                naming_smiles: None,
                unknown_stereo_smiles: None,
                write_unknown_stereo: false,
                warnings: vec![],
            },
            expected,
            candidate,
            &Cancel::default(),
        )
        .await
        .unwrap_or_else(|e| panic!("{smiles}: {e}"));
        assert_eq!(record.title, name, "{smiles}");
        assert_eq!(record.name_status, Some(status), "{smiles}");
        assert_eq!(
            record.canonical_smiles,
            crate::naming::canonical_smiles(smiles).unwrap()
        );
    }
    // OPSIN treats the transition-metal salt as a bonded coordination compound,
    // so its readable binary name cannot identify these disconnected ions.
    assert!(
        generate_name(
            &Identity {
                smiles: "[Fe+2].[Cl-].[Cl-]".into(),
                naming_smiles: None,
                unknown_stereo_smiles: None,
                write_unknown_stereo: false,
                warnings: vec![],
            },
            Cancel::default()
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn native_isotope_styles_preserve_graph_and_preference_status() {
    use crate::naming::NameReason;
    for (smiles, style, expected) in [
        ("[13CH4]", IsotopeStyle::Iupac, "(13C)methane"),
        ("[13CH3]CCl", IsotopeStyle::Iupac, "1-chloro(2-13C)ethane"),
        (
            "ClC([2H])([2H])Cl",
            IsotopeStyle::Iupac,
            "dichloro(2H2)methane",
        ),
        (
            "[13CH3][C@@H](F)Cl",
            IsotopeStyle::Iupac,
            "(1S)-1-chloro-1-fluoro(2-13C)ethane",
        ),
        ("[2H]C([2H])([2H])O", IsotopeStyle::Iupac, "(2H3)methanol"),
        ("CO[2H]", IsotopeStyle::Iupac, "(O-2H1)methanol"),
        (
            "[2H]C([2H])([2H])O[2H]",
            IsotopeStyle::Boughton,
            "methanol-d4",
        ),
        (
            "[2H]C([2H])(C)O",
            IsotopeStyle::Boughton,
            "ethan-1-ol-1,1-d2",
        ),
    ] {
        let record = generate_name_with_options(
            &Identity {
                smiles: smiles.into(),
                naming_smiles: None,
                unknown_stereo_smiles: None,
                write_unknown_stereo: false,
                warnings: vec![],
            },
            style,
            Cancel::default(),
        )
        .await
        .unwrap_or_else(|e| panic!("{smiles}: {e}"));
        assert_eq!(record.title, expected);
        assert_eq!(
            record.name_status,
            Some(match style {
                IsotopeStyle::Iupac => NameStatus::Unverified(NameReason::IsotopePlacement),
                IsotopeStyle::Boughton => NameStatus::NotPreferred(NameReason::BoughtonIsotope),
            })
        );
        crate::naming::verify_identity(smiles, &record.canonical_smiles).unwrap();
    }
}

#[tokio::test]
async fn alternatives_require_independent_reconstruction() {
    use crate::naming::{AlternativeName, NameReason};
    let identity = Identity {
        smiles: "CCO".into(),
        naming_smiles: None,
        unknown_stereo_smiles: None,
        write_unknown_stereo: false,
        warnings: vec![],
    };
    let candidate = openclatura::Name {
        text: "ethanol".into(),
        status: NameStatus::Preferred,
        alternatives: [
            "ethyl alcohol",
            "methanol",
            "(2R)-propan-2-ol",
            "not a chemical name",
        ]
        .into_iter()
        .map(|name| AlternativeName {
            name: name.into(),
            status: NameStatus::NotPreferred(NameReason::FunctionalClass),
        })
        .collect(),
        omitted_stereo: vec![],
        omitted_units: 0,
        verification: None,
    };
    let record = reconstruct(
        &identity,
        super::super::canonical_smiles("CCO").unwrap(),
        candidate,
        &Cancel::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.alternatives.len(), 1);
    assert_eq!(record.alternatives[0].name, "ethyl alcohol");
    let request = super::super::local::parse_request(&record.alternatives[0].name).unwrap();
    let reply = worker::respond(&request).unwrap();
    let parsed = super::super::local::parse_result(&record.alternatives[0].name, &reply).unwrap();
    assert_eq!(parsed.canonical_smiles, record.canonical_smiles);
}

#[tokio::test]
async fn chiral_endo_exo_alternatives_require_relative_reconstruction() {
    use crate::naming::{AlternativeName, NameReason};
    let smiles = "O[C@H]1C[C@@H]2CC[C@H]1C2";
    let primary = "(1S,2S,4R)-bicyclo[2.2.1]heptan-2-ol";
    let mirror = "(1R,2R,4S)-bicyclo[2.2.1]heptan-2-ol";
    let endo_exo = "bicyclo[2.2.1]heptan-2-exo-ol";
    let diastereomer = "(1S,2R,4R)-bicyclo[2.2.1]heptan-2-ol";
    let relative = NameStatus::NotPreferred(NameReason::EndoExoStereo);
    let request = super::super::local::verification_request(endo_exo).unwrap();
    let reply = worker::respond(&request).unwrap();
    let parsed = super::super::local::verification_result(endo_exo, &reply).unwrap();
    let absolute = relative_stereo_smiles(&parsed.smiles).unwrap();
    for expected in [smiles, "O[C@@H]1C[C@H]2CC[C@@H]1C2"] {
        verify_alternative_identity(expected, &parsed.smiles, relative).unwrap();
    }
    assert!(
        verify_alternative_identity(absolute, absolute, relative)
            .unwrap_err()
            .contains("relative stereo group")
    );
    assert!(
        verify_alternative_identity("O[C@@H]1C[C@@H]2CC[C@H]1C2", &parsed.smiles, relative,)
            .is_err()
    );
    let identity = Identity {
        smiles: smiles.into(),
        naming_smiles: None,
        unknown_stereo_smiles: None,
        write_unknown_stereo: false,
        warnings: vec![],
    };
    let candidate = openclatura::Name {
        text: primary.into(),
        status: NameStatus::Preferred,
        alternatives: [
            (endo_exo, relative),
            (primary, relative),
            (mirror, relative),
            (
                mirror,
                NameStatus::NotPreferred(NameReason::RelativeRingStereo),
            ),
            (mirror, NameStatus::Unverified(NameReason::EndoExoStereo)),
            (mirror, NameStatus::Preferred),
            (diastereomer, relative),
            ("bicyclo[2.2.1]heptan-2-ol", relative),
            ("ethanol", relative),
        ]
        .into_iter()
        .map(|(name, status)| AlternativeName {
            name: name.into(),
            status,
        })
        .collect(),
        omitted_stereo: vec![],
        omitted_units: 0,
        verification: None,
    };
    let record = reconstruct(
        &identity,
        super::super::canonical_smiles(smiles).unwrap(),
        candidate,
        &Cancel::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.title, primary);
    assert_eq!(record.name_status, Some(NameStatus::Preferred));
    assert_eq!(
        record.alternatives,
        [AlternativeName {
            name: endo_exo.into(),
            status: relative,
        }]
    );
}

#[test]
fn endo_exo_relative_group_must_cover_every_tetrahedral_centre() {
    let expected = "O[C@H]1C[C@@H]2CC[C@H]1C2";
    let status = NameStatus::NotPreferred(super::super::NameReason::EndoExoStereo);
    for group in ["o1:1,3,6", "o2:6,1,3"] {
        verify_alternative_identity(expected, &format!("{expected} |{group}|"), status).unwrap();
    }
    for group in ["o1:1", "o1:1,3", "o1:1,o2:3,6", "&1:1,3,6", "a:1,3,6"] {
        assert!(
            verify_alternative_identity(expected, &format!("{expected} |{group}|"), status)
                .is_err(),
            "Accepted incomplete or unsupported stereo group {group}"
        );
    }
}

#[test]
fn primary_and_other_alternatives_require_exact_identity() {
    use crate::naming::NameReason;
    let expected = "O[C@H]1C[C@@H]2CC[C@H]1C2";
    let mirror = "O[C@@H]1C[C@H]2CC[C@@H]1C2";
    for status in [
        NameStatus::Preferred,
        NameStatus::NotPreferred(NameReason::RelativeRingStereo),
        NameStatus::Unverified(NameReason::EndoExoStereo),
    ] {
        verify_alternative_identity(expected, expected, status).unwrap();
        assert!(verify_alternative_identity(expected, mirror, status).is_err());
        assert!(
            verify_alternative_identity(expected, &format!("{mirror} |o1:1,3,6|"), status).is_err()
        );
    }
}

#[test]
fn achiral_endo_exo_alternatives_verify_without_a_relative_group() {
    use crate::naming::NameReason;
    let expected = "CN1[C@@H]2CC[C@H]1C[C@@H](O)C2";
    let name = "8-methyl-8-azabicyclo[3.2.1]octan-3-endo-ol";
    let request = super::super::local::verification_request(name).unwrap();
    let reply = worker::respond(&request).unwrap();
    let parsed = super::super::local::verification_result(name, &reply).unwrap();
    let relative = NameStatus::NotPreferred(NameReason::EndoExoStereo);
    assert!(!parsed.smiles.contains('|'));
    verify_alternative_identity(expected, &parsed.smiles, relative).unwrap();
    assert!(
        verify_alternative_identity(expected, &format!("{} |o1:2,5,7|", parsed.smiles), relative)
            .unwrap_err()
            .contains("relative stereo group")
    );
}

#[tokio::test]
async fn unknown_configuration_preference_selects_the_verified_primary() {
    use crate::naming::NameReason;
    let input = "C[CH:900001](O)[C@H](Cl)C";
    for explicit in [false, true] {
        let reply = worker::respond(&generate_request(input).unwrap()).unwrap();
        let candidate = parse_response(&reply, input).unwrap();
        let expected = super::super::canonical_smiles(input).unwrap();
        let identity = Identity {
            smiles: expected.clone(),
            naming_smiles: Some(input.into()),
            unknown_stereo_smiles: None,
            write_unknown_stereo: explicit,
            warnings: vec![],
        };
        let record = reconstruct(&identity, expected, candidate, &Cancel::default())
            .await
            .unwrap();
        if explicit {
            assert_eq!(record.title, "(2Ξ,3R)-3-chlorobutan-2-ol");
            assert_eq!(record.name_status, Some(NameStatus::Preferred));
            assert!(record.omitted_stereo.is_empty());
            assert_eq!(record.omitted_stereo_note(), None);
            assert_eq!(record.alternatives[0].name, "(3R)-3-chlorobutan-2-ol");
        } else {
            assert_eq!(record.title, "(3R)-3-chlorobutan-2-ol");
            assert_eq!(
                record.name_status,
                Some(NameStatus::NotPreferred(NameReason::UnknownConfiguration))
            );
            assert_eq!(record.omitted_stereo, ["2"]);
            assert_eq!(
                record.omitted_stereo_note().as_deref(),
                Some("Configuration at position 2 not specified in name")
            );
            assert_eq!(record.alternatives[0].name, "(2Ξ,3R)-3-chlorobutan-2-ol");
            let mut unlocated = record.clone();
            unlocated.omitted_stereo.clear();
            unlocated.omitted_units = 2;
            assert_eq!(
                unlocated.omitted_stereo_note().as_deref(),
                Some("Configuration of 2 units drawn as unknown not specified in name")
            );
        }
    }
}

#[tokio::test]
async fn undefined_configuration_preference_uses_verified_document_names() {
    use super::super::tests::{
        undefined_alkene_document, undefined_and_known_stereo_document,
        wavy_and_undefined_stereo_document,
    };
    for (document, omitted, explicit, old_unknown_alternative) in [
        (
            undefined_and_known_stereo_document(),
            "(3R)-3-chlorobutan-2-ol",
            "(2Ξ,3R)-3-chlorobutan-2-ol",
            None,
        ),
        (
            undefined_alkene_document(),
            "but-2-ene",
            "(2Ξ)-but-2-ene",
            None,
        ),
        (
            wavy_and_undefined_stereo_document(),
            "3-chlorobutan-2-ol",
            "(2Ξ,3Ξ)-3-chlorobutan-2-ol",
            Some("(2Ξ)-3-chlorobutan-2-ol"),
        ),
    ] {
        let mut identity = super::super::document_identity(&document).unwrap();
        for enabled in [false, true] {
            identity.write_unknown_stereo = enabled;
            let record = generate_name(&identity, Cancel::default()).await.unwrap();
            assert_eq!(record.title, if enabled { explicit } else { omitted });
            assert_eq!(record.canonical_smiles, identity.smiles);
            let verification = super::super::resolve_name(&record.title, Cancel::default())
                .await
                .unwrap();
            super::super::verify_identity(&identity.smiles, &verification.smiles).unwrap();
            if enabled {
                assert_eq!(record.name_status, Some(NameStatus::Preferred));
                assert!(record.omitted_stereo.is_empty());
                assert_eq!(record.omitted_units, 0);
                assert_eq!(record.alternatives[0].name, omitted);
                assert!(record.warnings[0].ends_with("; the name marks it as unknown"));
            } else {
                assert_eq!(record.warnings[0], identity.warnings[0]);
                if old_unknown_alternative.is_some() {
                    assert_eq!(
                        record.name_status,
                        Some(NameStatus::NotPreferred(
                            super::super::NameReason::UnknownConfiguration
                        ))
                    );
                    assert_eq!(record.omitted_stereo, ["2"]);
                    assert_eq!(record.omitted_units, 1);
                } else {
                    assert_eq!(record.name_status, Some(NameStatus::Preferred));
                    assert!(record.omitted_stereo.is_empty());
                    assert_eq!(record.omitted_units, 0);
                }
                assert_eq!(
                    record.alternatives.first().map(|name| name.name.as_str()),
                    old_unknown_alternative
                );
            }
        }
    }
}

#[tokio::test]
async fn unverified_unknown_alternative_cannot_replace_the_primary_or_its_notice() {
    let document = super::super::tests::undefined_and_known_stereo_document();
    let mut identity = super::super::document_identity(&document).unwrap();
    identity.write_unknown_stereo = true;
    let input = identity.generation_smiles(&identity.smiles);
    let mut candidate = openclatura::name_smiles(input, &Default::default()).unwrap();
    candidate.alternatives[0].name = "(2Ξ,3S)-3-chlorobutan-2-ol".into();
    let record = reconstruct(
        &identity,
        identity.smiles.clone(),
        candidate,
        &Cancel::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.title, "(3R)-3-chlorobutan-2-ol");
    assert!(record.alternatives.is_empty());
    assert_eq!(record.omitted_stereo, ["2"]);
    assert_eq!(record.omitted_units, 1);
    assert_eq!(record.warnings[0], identity.warnings[0]);
}

#[tokio::test]
async fn undefined_xi_falls_back_to_the_plain_name_for_salts_and_isotopes() {
    for (smiles, marked, name) in [
        (
            "CC(O)C(=O)[O-].[Na+]",
            "C[CH:900001](O)C(=O)[O-].[Na+]",
            "sodium 2-hydroxypropanoate",
        ),
        (
            "[13CH3]C(O)CC",
            "[13CH3][CH:900001](O)CC",
            "(1-13C)butan-2-ol",
        ),
    ] {
        let identity = Identity {
            smiles: smiles.into(),
            naming_smiles: None,
            unknown_stereo_smiles: Some(marked.into()),
            write_unknown_stereo: true,
            warnings: vec![],
        };
        let record = generate_name(&identity, Cancel::default()).await.unwrap();
        assert_eq!(record.title, name);
    }
}

#[tokio::test]
async fn grouped_names_roundtrip_through_strict_import_without_enantiomer_aliases() {
    let engine = crate::engine::LocalEngine::in_process();
    for (name, prefix) in [
        ("(rac)-lactic acid", "rac-"),
        ("rel-(1R,2R)-cyclohexane-1,2-diol", "rel-"),
        ("rel-(2R,3R)-3-chlorobutan-2-ol", "rel-"),
    ] {
        let source = super::super::resolve_name(name, Cancel::default())
            .await
            .unwrap();
        let drawing = engine
            .request(crate::engine::Request::import_prepared(
                source.prepared.unwrap(),
            ))
            .await
            .unwrap()
            .document
            .unwrap();
        let identity = super::super::document_identity(&drawing).unwrap();
        let record = generate_name(&identity, Cancel::default())
            .await
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(record.title.starts_with(prefix), "{}", record.title);
        assert_eq!(
            record.systematic_name.as_deref(),
            Some(record.title.as_str())
        );
        assert_eq!(
            record.name_status,
            Some(NameStatus::Unverified(
                super::super::NameReason::UnauditedPath
            ))
        );
        assert!(record.alternatives.is_empty());
        assert!(record.synonyms.is_empty());
        let parsed = super::super::resolve_name(&record.title, Cancel::default())
            .await
            .unwrap();
        super::super::verify_identity(&source.smiles, &parsed.smiles).unwrap();
        assert_eq!(record.canonical_smiles, parsed.canonical_smiles);
    }
}

#[test]
fn grouped_names_reject_mixed_partial_independent_disconnected_and_meso_groups() {
    for smiles in [
        "C[C@H](O)[C@H](F)Cl |a:1,&1:3|",
        "C[C@H](O)[C@H](F)Cl |o1:1|",
        "C[C@H](O)[C@H](F)Cl |o1:1,o2:3|",
        "C[C@H](O)F.C[C@H](O)Cl |&1:1,5|",
        "C[C@H](O)[C@H](O)C |&1:1,3|",
    ] {
        let state = crate::chemistry::smiles::read(smiles)
            .unwrap()
            .prepared
            .state;
        assert!(drawing_smiles(&state).is_err(), "{smiles}");
    }
}

#[tokio::test]
async fn grouped_names_refuse_wrong_diastereomer_and_retained_fallback() {
    let source = super::super::resolve_name("rel-(2R,3R)-3-chlorobutan-2-ol", Cancel::default())
        .await
        .unwrap();
    let identity = Identity {
        smiles: source.canonical_smiles,
        naming_smiles: None,
        unknown_stereo_smiles: None,
        write_unknown_stereo: false,
        warnings: vec![],
    };
    let candidate = openclatura::Name {
        text: "(2R,3S)-3-chlorobutan-2-ol".into(),
        status: NameStatus::Preferred,
        alternatives: vec![],
        omitted_stereo: vec![],
        omitted_units: 0,
        verification: None,
    };
    let result = reconstruct(
        &identity,
        identity.smiles.clone(),
        candidate,
        &Cancel::default(),
    )
    .await;
    assert!(matches!(result, Err(Error::Rejected(_))), "{result:?}");
    let rejected = Error::Rejected("unsupported parent".into());
    let error = finish_generation(
        &identity,
        &identity.smiles,
        Err(rejected.clone()),
        &Cancel::default(),
    )
    .await
    .unwrap_err();
    assert_eq!(error, rejected);
}
