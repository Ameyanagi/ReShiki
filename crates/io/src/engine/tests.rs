//! Custom backends receive unmodified requests without entering native dispatch.
use super::*;
use std::sync::Arc;
use tokio::sync::Mutex;

#[tokio::test]
async fn prepared_import_reuses_the_native_layout_and_analysis() -> anyhow::Result<()> {
    let engine = LocalEngine::in_process();
    for text in [
        "CCO",
        "CC[C@](C)(Br)Cl",
        "Clc1ccc2[nH]ccc2c1",
        "Oc1ccc2ccccc2[c:900004]1-[c:900004]1c(O)ccc2ccccc12",
    ] {
        let mut prepared = crate::chemistry::smiles::read(text)?.prepared;
        prepared.state = crate::molecule_names::apply_axis_markers(&prepared.state)
            .map_err(|error| anyhow::anyhow!("{error:?}"))?;
        let options = crate::chemistry::document::DrawingOptions {
            two_wedge_stereocentres: true,
            ..Default::default()
        };
        let mut original = Request::import("naming_smiles", text);
        original.drawing_options = Some(options);
        let mut direct = Request::import_prepared(prepared);
        direct.drawing_options = Some(options);
        // Prepared import must never read the text exchange field.
        direct.text = Some("This is not SMILES".into());
        let expected = engine.request(original).await.map_err(anyhow::Error::msg)?;
        let actual = engine.request(direct).await.map_err(anyhow::Error::msg)?;
        assert_eq!(
            serde_json::to_value(actual)?,
            serde_json::to_value(expected)?,
            "{text}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn analysis_preserves_display_formula_and_element_mass_percent() {
    let engine = LocalEngine::in_process();
    for (smiles, formula, display) in [
        ("CCO", "C2H6O", "C₂H₆O"),
        ("C[13CH2]O", "C2H6O", "C¹³CH₆O"),
        ("[2H]C([2H])([2H])CO", "C2H6O", "C₂H₃D₃O"),
        ("[2H]C([2H])([2H])O[2H]", "CH4O", "CD₄O"),
        ("[18OH2]", "H2O", "H₂¹⁸O"),
        ("[13CH4]", "CH4", "¹³CH₄"),
        ("[13CH3][2H]", "CH4", "¹³CH₃²H"),
        ("[NH4+]", "H4N+", "H₄N⁺"),
        ("[O-]S(=O)(=O)[O-]", "O4S-2", "O₄S²⁻"),
    ] {
        let response = engine
            .request(Request::import_smiles(smiles))
            .await
            .unwrap();
        let analysis = serde_json::to_value(response.analysis.unwrap()).unwrap();
        assert_eq!(analysis["formula"], formula);
        assert_eq!(analysis["display_formula"], display);
        let fractions = analysis["mass_percent"].as_array().unwrap();
        let total: f64 = fractions
            .iter()
            .map(|entry| entry[1].as_f64().unwrap())
            .sum();
        assert!((total - 100.).abs() < 1e-12);

        let mut legacy = analysis;
        legacy.as_object_mut().unwrap().remove("display_formula");
        legacy.as_object_mut().unwrap().remove("mass_percent");
        let legacy: Analysis = serde_json::from_value(legacy).unwrap();
        let legacy = serde_json::to_value(legacy).unwrap();
        assert_eq!(legacy["display_formula"], "");
        assert_eq!(legacy["mass_percent"], serde_json::json!([]));
    }
}

#[tokio::test]
async fn pertechnetate_uses_iupac_technetium_average() {
    let response = LocalEngine::in_process()
        .request(Request::import_smiles("[O-][Tc](=O)(=O)=O"))
        .await
        .unwrap();
    let analysis = response.analysis.unwrap();
    assert_eq!(analysis.formula, "O4Tc-");
    assert_eq!(analysis.display_formula, "O₄Tc⁻");
    assert!((analysis.mass - 160.996).abs() < 1e-12);
    let technetium = analysis
        .mass_percent
        .iter()
        .find(|(symbol, _)| symbol == "Tc")
        .unwrap()
        .1;
    assert!((technetium - 97. / analysis.mass * 100.).abs() < 1e-12);
}

#[tokio::test]
async fn embedded_engine_preserves_identifiers_across_formats_and_cleanup() {
    let engine = LocalEngine::in_process();
    let expected = "InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3";
    let imported = engine.request(Request::import_smiles("CCO")).await.unwrap();
    let analysis = imported.analysis.as_ref().unwrap();
    assert_eq!(analysis.inchi, expected);
    assert_eq!(analysis.formula, "C2H6O");

    // When the real helper is configured, compare the complete existing
    // response boundary rather than only the identifier string.
    if std::env::var_os("RESHIKI_INCHI_HELPER").is_some() {
        let isolated = LocalEngine::default()
            .request(Request::import_smiles("CCO"))
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(&imported).unwrap(),
            serde_json::to_value(isolated).unwrap()
        );
    }

    let document = imported.document.unwrap();
    for format in ["rsk", "mol", "smiles", "inchi", "cdxml", "cdx"] {
        let bytes = crate::formats::write_with_engine(document.clone(), format, &engine)
            .await
            .unwrap();
        let reopened = crate::formats::read_with_engine(bytes, format, &engine)
            .await
            .unwrap();
        let analyzed = engine
            .request(Request::molecule("analyze", reopened))
            .await
            .unwrap();
        assert_eq!(analyzed.analysis.unwrap().inchi, expected, "{format}");
    }

    let cleaned = engine
        .request(Request::molecule("clean", document))
        .await
        .unwrap();
    assert_eq!(cleaned.analysis.unwrap().inchi, expected);
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn existing_explicit_helper_configuration_remains_isolated() {
    let document = LocalEngine::in_process()
        .request(Request::import_smiles("C"))
        .await
        .unwrap()
        .document
        .unwrap();
    let molecule = crate::chemistry::document::prepare(&document).unwrap();
    // An empty executable path always fails to launch. Config::new must retain
    // that helper failure, including when the embedded engine is linked in.
    let result = native_response::analyze_prepared(
        Arc::new(molecule),
        false,
        Some(native_response::Config::new(std::path::PathBuf::new())),
    )
    .await;
    assert!(matches!(
        result,
        Err(native_response::Error::Helper(
            crate::chemistry::inchi::generator::Error::Io(_)
        ))
    ));
}

#[tokio::test]
async fn owned_and_shared_native_imports_preserve_snapshots_and_errors() {
    for text in ["<CDXML><page id=\"1\"/></CDXML>", "<invalid"] {
        let request = Request::import("cdxml", text);
        let expected = serde_json::to_value(&request).unwrap();
        let source = Arc::new(request.clone());
        let owned = native_import::execute(request, None).await;
        let shared = native_import::execute(source.clone(), None).await;
        match (owned, shared) {
            (
                Ok(native_import::Outcome::Complete(owned)),
                Ok(native_import::Outcome::Complete(shared)),
            ) => {
                assert_eq!(
                    serde_json::to_value(owned).unwrap(),
                    serde_json::to_value(shared).unwrap()
                );
            }
            (Err(owned), Err(shared)) => assert_eq!(owned.to_string(), shared.to_string()),
            other => panic!("Owned/shared import outcomes differ: {other:?}"),
        }
        assert_eq!(serde_json::to_value(source.as_ref()).unwrap(), expected);
        assert_eq!(Arc::strong_count(&source), 1);
    }
}

#[test]
#[ignore = "isolated requested-Rust-allocation and transfer timing measurement"]
fn measure_owned_request_transfers() {
    use crate::allocation_metrics;
    use std::{hint::black_box, time::Instant};
    fn request() -> Request {
        let mut request = Request::import("cdxml", &"x".repeat(2 * 1024 * 1024));
        let mut document = Document::default();
        for i in 0..10_000 {
            document.add_atom("C", crate::document::Point::new(i as f32, 0.));
        }
        request.selected_ids = Some(document.atoms.iter().map(|a| a.id).collect());
        request.document = Some(document);
        request
    }
    for mode in [
        "legacy_import",
        "unique_import",
        "shared_import",
        "legacy_export",
        "moved_export",
    ] {
        let mut request = request();
        if mode.ends_with("import") {
            let request = Arc::new(request);
            let caller = (mode == "shared_import").then(|| request.clone());
            let baseline = allocation_metrics::reset();
            let start = Instant::now();
            let prepared = if mode == "legacy_import" {
                (*request).clone()
            } else {
                Arc::unwrap_or_clone(request)
            };
            let elapsed = start.elapsed();
            let snapshot = allocation_metrics::snapshot();
            black_box((&prepared, &caller));
            println!(
                "mode={mode} elapsed={elapsed:?} allocations={} allocated={} peak_extra={} retained_extra={}",
                snapshot.allocation_count,
                snapshot.allocated_bytes,
                snapshot.peak_bytes.saturating_sub(baseline),
                snapshot.live_bytes.saturating_sub(baseline)
            );
        } else {
            let baseline = allocation_metrics::reset();
            let start = Instant::now();
            let (document, selected) = if mode == "legacy_export" {
                (request.document.clone(), request.selected_ids.clone())
            } else {
                (request.document.take(), request.selected_ids.take())
            };
            let elapsed = start.elapsed();
            let snapshot = allocation_metrics::snapshot();
            black_box((&document, &selected, &request));
            println!(
                "mode={mode} elapsed={elapsed:?} allocations={} allocated={} peak_extra={} retained_extra={}",
                snapshot.allocation_count,
                snapshot.allocated_bytes,
                snapshot.peak_bytes.saturating_sub(baseline),
                snapshot.live_bytes.saturating_sub(baseline)
            );
        }
    }
}

#[tokio::test]
async fn editing_a_ring_keeps_the_original_calculation_on_another_molecule() {
    let (mut doc, _) = crate::payload::calculated_water();
    let ring = crate::editing::ring(&mut doc, crate::document::Point::new(200., 0.), 6, true, 0.);
    doc.science.orbital_revision = 42;
    let stored = &mut doc.science.results[0];
    let gradient = 0.123456789_f64;
    Arc::make_mut(&mut stored.result).gradient_hartree_per_bohr = vec![gradient; 9];
    let original = stored.clone();
    let engine = LocalEngine::in_process();
    for op in ["analyze", "clean", "aromatic"] {
        let mut request = Request::molecule(op, doc.clone());
        request.selected_ids = Some(ring.clone());
        let edited = engine.request(request).await.unwrap().document.unwrap();
        if op == "aromatic" {
            assert_ne!(edited.bonds[0].order, doc.bonds[0].order);
        }
        let saved = &edited.science.results[0];
        assert_eq!(
            saved.result.gradient_hartree_per_bohr[0].to_bits(),
            gradient.to_bits()
        );
        assert!(Arc::ptr_eq(&saved.result, &original.result));
        assert_eq!(saved.row, original.row);
        assert_eq!(edited.science.orbital_revision, 42);
    }
}

#[tokio::test]
async fn a_drawing_edit_still_checks_the_calculation_budget() {
    let (mut doc, _) = crate::payload::calculated_water();
    let frame = doc.science.frames[0].clone();
    doc.science
        .frames
        .resize(crate::science::MAX_SCIENCE_RECORDS, frame);
    let error = LocalEngine::in_process()
        .request(Request::molecule("clean", doc))
        .await
        .unwrap_err();
    assert_eq!(error, crate::science::ScienceError::TooLarge.to_string());
}

#[derive(Clone, Default)]
struct DeferredBackend(Arc<Mutex<Option<serde_json::Value>>>);

impl ChemistryEngine for DeferredBackend {
    async fn execute(&self, request: Request) -> Result<Response, String> {
        *self.0.lock().await = Some(serde_json::to_value(request).map_err(|e| e.to_string())?);
        Ok(Response {
            document: None,
            analysis: None,
            output: None,
            engine_version: "deferred test backend".into(),
            warnings: vec![],
        })
    }
}

#[tokio::test]
async fn custom_backends_preserve_the_original_request() -> anyhow::Result<()> {
    let backend = DeferredBackend::default();
    let local = LocalEngine::with_backend(backend.clone());
    for (format, text) in [
        ("smiles", " \t C[C@H](O)F\r\n"),
        ("inchi", " \t InChI=1S/CH4/h1H4\r\n"),
        ("rsmi", " \t C>>O\r\n"),
    ] {
        let mut request = Request::import(format, text);
        request.selected_ids = Some(vec![9_007_199_254_740_993, 4]);
        request.text_layout = Some(std::collections::HashMap::from([(
            7,
            TextMetrics {
                width: 0.1,
                height: -0.2,
                baseline: 0.3,
            },
        )]));
        request.document = Some(Document::default());
        let expected = serde_json::to_value(&request)?;
        let result = local
            .execute(request.clone())
            .await
            .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(result.engine_version == "deferred test backend");
        anyhow::ensure!(backend.0.lock().await.as_ref() == Some(&expected));
        anyhow::ensure!(serde_json::to_value(request)? == expected);
    }
    let drawing = Request::molecule("clean", crate::payload::calculated_water().0);
    let expected = serde_json::to_value(&drawing)?;
    local.execute(drawing).await.map_err(anyhow::Error::msg)?;
    anyhow::ensure!(backend.0.lock().await.as_ref() == Some(&expected));
    Ok(())
}

#[tokio::test]
async fn labels_match_full_analysis_for_aromatic_charged_radical_and_stereo_input() {
    let engine = LocalEngine::default();
    for smiles in [
        "CCO",
        "N",
        "[NH4+]",
        "C[O-]",
        "[OH]",
        "[13CH3]O",
        "c1cc[nH]c1",
        "c1ncccc1",
        "OP(=O)(O)O",
        "CS(=O)(=O)O",
        "[2H]O",
        "C[N+](=O)[O-]",
        "C[C@H](O)F",
        "F/C=C/F",
        "F/C=C\\F",
        "C[C@H](O)F.C[C@@H](O)F",
    ] {
        let source = engine
            .request(Request::import_smiles(smiles))
            .await
            .unwrap()
            .document
            .unwrap();
        let checked = engine
            .request(Request::molecule("analyze", source.clone()))
            .await
            .unwrap()
            .document
            .unwrap();
        let result = crate::atom_labels::refresh::Refresh::calculate(
            &source,
            &crate::atom_labels::refresh::Refresh::default(),
        )
        .unwrap();
        assert!(result.notice.is_none(), "{smiles}: {:?}", result.notice);
        let mut actual = source.clone();
        let mut expected = source.clone();
        result.apply(&mut actual);
        crate::atom_labels::refresh_computed(&mut expected, &checked);
        assert_eq!(actual, expected, "{smiles}");
    }
}

#[tokio::test]
async fn imported_kekule_fused_doubles_prefer_the_benzene_ring() {
    use crate::{bonds::DoublePosition, document::Point};

    let engine = LocalEngine::in_process();
    for (name, smiles, ring_sizes) in [
        ("indole", "C1=CC2=C(C=C1)NC=C2", [5, 6]),
        ("indene", "C1=CC2=C(C=C1)CC=C2", [5, 6]),
        ("naphthalene", "C1=CC2=C(C=C1)C=CC=C2", [6, 6]),
    ] {
        let mut doc = engine
            .request(Request::import_smiles(smiles))
            .await
            .unwrap()
            .document
            .unwrap();
        // Import canonically reassigns aromatic bonds. Restore this valid
        // Kekulé spelling, retaining the imported topology and coordinates.
        let source = crate::chemistry::smiles::parse(smiles).unwrap();
        assert_eq!(source.graph.atoms.len(), doc.atoms.len());
        assert_eq!(source.graph.bonds.len(), doc.bonds.len());
        for bond in source.graph.bonds {
            let (a, b) = (doc.atoms[bond.a].id, doc.atoms[bond.b].id);
            doc.bonds
                .iter_mut()
                .find(|drawn| drawn.connects(a, b))
                .unwrap()
                .order = bond.order;
        }
        let molecule = crate::chemistry::document::prepare(&doc).unwrap();
        let rings: Vec<Vec<_>> = molecule
            .state
            .rings
            .atoms
            .iter()
            .map(|ring| ring.iter().map(|&i| molecule.ids[i]).collect())
            .collect();
        let mut sizes: Vec<_> = rings.iter().map(Vec::len).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, ring_sizes, "{name}");
        let fusion: Vec<_> = doc
            .bonds
            .iter()
            .filter(|bond| {
                rings
                    .iter()
                    .filter(|ring| ring.contains(&bond.a) && ring.contains(&bond.b))
                    .count()
                    == 2
            })
            .collect();
        assert_eq!(fusion.len(), 1, "{name}");
        let fusion = fusion[0];
        assert_eq!(
            fusion.order, 2,
            "{name}: exercise a real Kekulé fusion double"
        );
        assert_eq!(fusion.double_position, DoublePosition::Auto, "{name}");
        let mut other_doubles: Vec<_> = rings
            .iter()
            .map(|ring| {
                doc.bonds
                    .iter()
                    .filter(|bond| {
                        !(bond.a == fusion.a && bond.b == fusion.b)
                            && matches!(bond.order, 2 | 4)
                            && ring.contains(&bond.a)
                            && ring.contains(&bond.b)
                    })
                    .count()
            })
            .collect();
        other_doubles.sort_unstable();
        assert_eq!(
            other_doubles,
            if name == "naphthalene" {
                [2, 2]
            } else {
                [1, 2]
            },
            "{name}: candidate rings must exercise unsaturation ranking"
        );

        let ring_side = |ring: &[u64]| {
            let center = Point::new(
                ring.iter()
                    .map(|&id| doc.atom(id).unwrap().position.x)
                    .sum::<f32>()
                    / ring.len() as f32,
                ring.iter()
                    .map(|&id| doc.atom(id).unwrap().position.y)
                    .sum::<f32>()
                    / ring.len() as f32,
            );
            let a = doc.atom(fusion.a).unwrap().position;
            let b = doc.atom(fusion.b).unwrap().position;
            let cross = (b.x - a.x) * (center.y - a.y) - (b.y - a.y) * (center.x - a.x);
            assert!(cross.abs() > 1., "{name}: ring must have visible area");
            if cross < 0. {
                DoublePosition::Left
            } else {
                DoublePosition::Right
            }
        };
        let side = crate::scene::effective_double_position(&doc, fusion);
        if name == "naphthalene" {
            // Equal six-membered candidates keep the established first-ring
            // choice rather than changing side with the new unsaturation rank.
            assert_eq!(side, ring_side(&rings[0]), "{name}");
        } else {
            let benzene = rings.iter().find(|ring| ring.len() == 6).unwrap();
            assert_eq!(side, ring_side(benzene), "{name}");
        }
        let mut reversed = fusion.clone();
        reversed.reverse();
        assert_eq!(
            crate::scene::effective_double_position(&doc, &reversed),
            side.reversed(),
            "{name}: reversing endpoints preserves the physical ring side"
        );
    }
}

/// Mirrors the app's clipboard table (src/clipboard/tests.rs).
#[test]
fn typed_text_formats_follow_cheap_markers() {
    for (text, format) in [
        ("  InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3", "inchi"),
        ("$RXN\n\n  ReShiki\n\n  1  1\n$MOL\nM  END", "rxn"),
        (
            "ethanol\n\n\n  3  2  0  0  0  0  0  0  0  0999 V2000\nM  END",
            "mol",
        ),
        ("\n\n\n  0  0  0     0  0            999 V3000\n", "mol"),
        ("<?xml version=\"1.0\"?><CDXML><page/></CDXML>", "cdxml"),
        ("CCO>>CC=O", "rsmi"),
        ("CCO>O=O>CC=O", "rsmi"),
        ("C->C", "smiles"),
        ("c1ccccc1", "smiles"),
    ] {
        assert_eq!(text_format(text), format, "{text}");
    }
}

#[tokio::test]
async fn cleanup_keeps_the_hidden_drawing_of_a_molecule_shown_in_3d() {
    use crate::cleanup::{Options, Scope};
    use crate::document::Point;
    use crate::models3d::{Display, ForceField, Model3d, Placed, set_display};
    let mut doc = Document::default();
    // A crooked ethanol shown only in 3D, and a crooked drawn methanol.
    let c1 = doc.add_atom("C", Point::new(0., 0.));
    let c2 = doc.add_atom("C", Point::new(10., -40.));
    let o = doc.add_atom("O", Point::new(15., 5.));
    doc.add_bond(c1, c2, 1, "plain");
    doc.add_bond(c2, o, 1, "plain");
    let c3 = doc.add_atom("C", Point::new(200., 0.));
    let o2 = doc.add_atom("O", Point::new(209., 4.));
    doc.add_bond(c3, o2, 1, "plain");
    let atoms = [
        (c1, [-1.2, -0.2, 0.1]),
        (c2, [0.1, 0.5, -0.1]),
        (o, [1.2, -0.3, 0.2]),
    ]
    .map(|(id, xyz)| Placed { id, xyz })
    .to_vec();
    let model = Model3d::new(&doc, atoms, vec![], ForceField::Mmff94s);
    doc.models.push(model);
    crate::models3d::require_version(&mut doc);
    assert!(set_display(&mut doc, 0, Display::ThreeD));
    let engine = LocalEngine::in_process();
    let clean = |scope, selected: Vec<u64>| {
        let mut request = Request::molecule("clean", doc.clone());
        request.selected_ids = Some(selected);
        request.cleanup = Some(Options {
            scope,
            ..Options::default()
        });
        engine.request(request)
    };
    let refused = clean(Scope::SelectedMolecules, vec![c1, c2, o]).await;
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("Switch to 2D to clean up the drawing")
    );
    let cleaned = clean(Scope::Drawing, vec![]).await.unwrap();
    let after = cleaned.document.unwrap();
    for id in [c1, c2, o] {
        assert_eq!(
            after.atom(id).unwrap().position,
            doc.atom(id).unwrap().position
        );
    }
    assert_ne!(
        after.atom(o2).unwrap().position,
        doc.atom(o2).unwrap().position
    );
    assert!(
        cleaned
            .warnings
            .iter()
            .any(|w| w.contains("shown in 3D kept unchanged"))
    );
}

#[tokio::test]
async fn reaction_cx_imports_explicit_and_selected_relative_groups() -> anyhow::Result<()> {
    use crate::chemistry::reaction;
    let engine = LocalEngine::in_process();
    for text in [
        "C[C@H](O)C(=O)O>>C[C@H](O)C(=O)O |r|",
        "C[C@H](O)C(=O)O>>C[C@H](O)C(=O)O |r:0|",
        "C[C@H](O)C(=O)O>>C[C@H](O)C(=O)O |r:1|",
        "C[C@H](O)C(=O)O>>C[C@H](O)C(=O)O |r:0,1|",
        "CCO>C[C@H](O)F.O>CC |r:1|",
        "(CCO.C[C@H](O)F)>O>CC |r:1|",
        "C[C@H](O)F>>C[C@H](O)Cl |&7:1,5|",
        "C[C@H](O)F>C[C@H](O)Br>C[C@H](O)Cl |o2:1,5,9|",
        "C[C@H](O)F>>C[C@H](O)Cl |a:1,&3:5|",
        "C[C@H](O)F>>C[C@H](O)Cl |a:1,5|",
    ] {
        let source = reaction::read_smiles(text)?;
        let expected_members: usize = source
            .reactants
            .iter()
            .chain(&source.agents)
            .chain(&source.products)
            .flat_map(|part| &part.prepared.state.metadata.groups)
            .filter(|group| matches!(group.kind, 1 | 2))
            .map(|group| group.atoms.len())
            .sum();
        let actual = engine
            .request(Request::import(text_format(text), text))
            .await
            .map_err(anyhow::Error::msg)?;
        assert!(
            actual
                .warnings
                .iter()
                .all(|notice| !notice.contains("stated enantiomer")),
            "{text}: {:?}",
            actual.warnings
        );
        let document = actual.document.unwrap();
        assert_eq!(
            document
                .atoms
                .iter()
                .filter(|atom| atom.stereo_group.is_some())
                .count(),
            expected_members,
            "{text}"
        );
        let mut request = Request::molecule("export", document);
        request.format = Some("rsmi".into());
        let output = engine
            .request(request)
            .await
            .map_err(anyhow::Error::msg)?
            .output
            .unwrap();
        let restored = reaction::read_smiles(&output)?;
        let actual_members: usize = restored
            .reactants
            .iter()
            .chain(&restored.agents)
            .chain(&restored.products)
            .flat_map(|part| &part.prepared.state.metadata.groups)
            .filter(|group| matches!(group.kind, 1 | 2))
            .map(|group| group.atoms.len())
            .sum();
        assert_eq!(actual_members, expected_members, "{text}: {output}");
        if text.contains("&7:") || text.contains("o2:") {
            let labels = restored
                .reactants
                .iter()
                .chain(&restored.agents)
                .chain(&restored.products)
                .flat_map(|part| &part.prepared.state.metadata.groups)
                .filter(|group| matches!(group.kind, 1 | 2))
                .map(|group| (group.kind, group.read_id))
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(labels.len(), 1, "{text}: {output}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn reaction_cx_export_remaps_sorted_and_repeated_participants() -> anyhow::Result<()> {
    use crate::chemistry::reaction;
    let text = "F[C@H](Cl)Br.C[C@H](O)F>O>C[C@H](O)Cl |&7:1,10|";
    let mut document = LocalEngine::in_process()
        .request(Request::import("rsmi", text))
        .await
        .map_err(anyhow::Error::msg)?
        .document
        .unwrap();
    document.reactions[0].reactants[0].coefficient = 2;
    let output = reaction::write_smiles(&document, None)?;
    let bare = output.split_once(" |").unwrap().0;
    let reactants: Vec<_> = bare.split('>').next().unwrap().split('.').collect();
    let mut sorted = reactants.clone();
    sorted.sort_unstable();
    assert_eq!(reactants, sorted, "{output}");
    let restored = reaction::read_smiles(&output)?;
    assert_eq!(restored.reactants.len(), 3, "{output}");
    assert_eq!(restored.agents.len(), 1, "{output}");
    assert_eq!(restored.products.len(), 1, "{output}");
    let mut grouped = 0;
    let mut absolute = 0;
    for part in restored
        .reactants
        .iter()
        .chain(&restored.agents)
        .chain(&restored.products)
    {
        for group in &part.prepared.state.metadata.groups {
            match group.kind {
                0 => absolute += group.atoms.len(),
                2 => {
                    assert_eq!(group.read_id, 7, "{output}");
                    grouped += group.atoms.len();
                }
                _ => panic!("Unexpected stereo group: {output}"),
            }
        }
    }
    assert_eq!(grouped, 3, "{output}");
    assert_eq!(absolute, 1, "{output}");
    assert_eq!(reaction::write_smiles(&document, None)?, output);
    Ok(())
}

#[test]
fn reaction_relative_cx_allocates_group_numbers_globally() -> anyhow::Result<()> {
    use crate::chemistry::reaction;
    let bare = "C[C@H](O)F>C[C@H](O)Br>C[C@H](O)Cl";
    for (fields, expected) in [
        ("&1:1,r", vec![vec![(2, 1)], vec![(2, 2)], vec![(2, 2)]]),
        ("&1:9,r", vec![vec![(2, 2)], vec![(2, 2)], vec![(2, 1)]]),
        ("&:1,&1:9,r", vec![vec![(2, 2)], vec![(2, 3)], vec![(2, 1)]]),
        (
            "&0:1,5,&1:9,r",
            vec![vec![(2, 2)], vec![(2, 2)], vec![(2, 1)]],
        ),
        ("o1:1,r", vec![vec![(1, 1)], vec![(2, 1)], vec![(2, 1)]]),
        ("o:1,o1:9,r", vec![vec![(1, 2)], vec![(2, 1)], vec![(1, 1)]]),
        ("r", vec![vec![(2, 1)], vec![(2, 1)], vec![(2, 1)]]),
        ("", vec![vec![], vec![], vec![]]),
    ] {
        let text = if fields.is_empty() {
            bare.into()
        } else {
            format!("{bare} |{fields}|")
        };
        let imported = reaction::read_smiles(&text)?;
        let actual = imported
            .reactants
            .iter()
            .chain(&imported.agents)
            .chain(&imported.products)
            .map(|part| {
                part.prepared
                    .state
                    .metadata
                    .groups
                    .iter()
                    .map(|group| (group.kind, group.read_id))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "{text}");
    }
    Ok(())
}

#[tokio::test]
async fn reaction_relative_cx_keeps_explicit_and_relative_groups_separate() -> anyhow::Result<()> {
    use crate::chemistry::reaction;
    for text in [
        "C[C@H](O)F>>C[C@H](O)Cl |&1:1,r|",
        "C[C@H](O)F>>C[C@H](O)Cl |&1:5,r|",
        "C[C@H](O)F>C[C@H](O)Br>C[C@H](O)Cl |&1:9,r|",
        "C[C@H](O)F>C[C@H](O)Br>C[C@H](O)Cl |&:1,&1:9,r|",
    ] {
        let expected = reaction::read_smiles(text)?;
        let document = LocalEngine::in_process()
            .request(Request::import("rsmi", text))
            .await
            .map_err(anyhow::Error::msg)?
            .document
            .unwrap();
        let output = reaction::write_smiles(&document, None)?;
        let actual = reaction::read_smiles(&output)?;
        let labels = |reaction: &reaction::SmilesReaction| {
            reaction
                .reactants
                .iter()
                .chain(&reaction.agents)
                .chain(&reaction.products)
                .map(|part| {
                    part.prepared
                        .state
                        .metadata
                        .groups
                        .iter()
                        .filter(|group| group.kind != 0)
                        .map(|group| (group.kind, group.read_id))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(&actual), labels(&expected), "{text}: {output}");
        let ids: Vec<_> = document.atoms.iter().map(|atom| atom.id).collect();
        let group_count = crate::stereo_groups::used(&document, &ids).len();
        assert_eq!(
            group_count,
            if text.contains("&:") { 3 } else { 2 },
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn reaction_relative_cx_shares_one_group_when_sanitization_drops_an_explicit_group()
-> anyhow::Result<()> {
    use crate::chemistry::reaction;
    // The tetrahedral tag on the alkene carbon is cleared with its &1 group,
    // so the reactant's relative group is its first group.
    let text = "C[C@](F)=CC[C@H](O)Cl>>C[C@H](O)Cl |&1:1,r|";
    // The any-order bond is read only by the partial (fallback) reader.
    let partial = "C~[C@](F)=CC[C@H](O)Cl>>C[C@H](O)Cl |&1:1,r|";
    for imported in [
        reaction::read_smiles(text)?,
        reaction::read_smiles_partial(text)?,
        reaction::read_smiles_partial(partial)?,
    ] {
        let groups: Vec<_> = imported
            .reactants
            .iter()
            .chain(&imported.products)
            .map(|part| {
                part.prepared
                    .state
                    .metadata
                    .groups
                    .iter()
                    .map(|group| (group.kind, group.read_id))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(groups, [[(2, 1)], [(2, 1)]]);
    }
    Ok(())
}

#[tokio::test]
async fn reaction_relative_cx_keeps_unselected_stereo_absolute() -> anyhow::Result<()> {
    use crate::chemistry::reaction;
    let engine = LocalEngine::in_process();
    for (bare, marker, relative) in [
        ("CCO>>C[C@H](O)C(=O)O", "r:0", vec![true, false]),
        (
            "C[C@H](O)C(=O)O>>C[C@H](O)C(=O)O",
            "r:5",
            vec![false, false],
        ),
        (
            "CCO>C[C@H](O)F.O>CC",
            "r:2",
            vec![false, false, true, false],
        ),
        ("(CCO.C[C@H](O)F)>O>CC", "r:0", vec![true, false, false]),
    ] {
        let text = format!("{bare} |{marker}|");
        let imported = reaction::read_smiles(&text)?;
        assert_eq!(
            imported
                .reactants
                .iter()
                .chain(&imported.agents)
                .chain(&imported.products)
                .map(|part| part.relative)
                .collect::<Vec<_>>(),
            relative,
            "{text}"
        );
        assert_eq!(
            serde_json::to_value(imported)?,
            serde_json::to_value(reaction::read_smiles(bare)?)?,
            "{text}"
        );
        let expected = engine
            .request(Request::import(text_format(bare), bare))
            .await
            .map_err(anyhow::Error::msg)?;
        let actual = engine
            .request(Request::import(text_format(&text), &text))
            .await
            .map_err(anyhow::Error::msg)?;
        assert!(
            actual.warnings.iter().all(|w| !w.contains("(CXSMILES r)")),
            "{text}: {:?}",
            actual.warnings
        );
        assert_eq!(
            serde_json::to_value(actual)?,
            serde_json::to_value(expected)?,
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn reaction_relative_cx_counts_connected_fragments_in_participant_order() -> anyhow::Result<()> {
    for (text, relative) in [
        (
            "C.O>N.F>Cl.Br |r:1,2,4|",
            vec![false, true, true, false, true, false],
        ),
        ("C.O>N.F>Cl.Br |r|", vec![true; 6]),
        ("(CC.O)>N>F.Cl |r:1,3|", vec![true, false, true, false]),
        ("(C1.C1.O)>N>F |r:2|", vec![false, true, false]),
        ("CCO>C1.C1.O>CC |r:2|", vec![false, false, true, false]),
    ] {
        let imported = crate::chemistry::reaction::read_smiles(text)?;
        assert_eq!(
            imported
                .reactants
                .iter()
                .chain(&imported.agents)
                .chain(&imported.products)
                .map(|part| part.relative)
                .collect::<Vec<_>>(),
            relative,
            "{text}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn reaction_import_centres_each_separator_between_visible_ion_labels() {
    for input in [
        "[CH3:1][CH:2]=[O:3]>[BH4-].[Na+]>[CH3:1][CH2:2][OH:3]",
        "[BH4-].[Na+]>>[AlH4-].[Li+]",
        "[BH4-:123456].[Na+:1]>>[BH4-:123456].[Na+:1]",
    ] {
        let doc = LocalEngine::default()
            .request(Request::import("rsmi", input))
            .await
            .unwrap()
            .document
            .unwrap();
        let reaction = &doc.reactions[0];
        let mut signs = reaction.annotations.iter();
        for row in [&reaction.reactants, &reaction.agents, &reaction.products] {
            for pair in row.windows(2) {
                let extent = |part: &crate::reactions::Participant| {
                    crate::scene::participant_label_ink_boxes(&doc, &part.atoms)
                        .into_iter()
                        .flat_map(|(lo, hi)| [lo.x, hi.x])
                        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), x| {
                            (lo.min(x), hi.max(x))
                        })
                };
                let left = extent(&pair[0]).1;
                let right = extent(&pair[1]).0;
                let id = signs.next().unwrap();
                let sign = doc.annotations.iter().find(|a| a.id == *id).unwrap();
                let layout = crate::typography::layout(&sign.text, &sign.format);
                let centre = sign.position.x + layout.width * 0.5;
                assert!(
                    (centre - (left + right) * 0.5).abs() < doc.drawing_style.world(1.),
                    "{input}: left={left} sign={centre} right={right}"
                );
                assert!(sign.position.x > left && sign.position.x + layout.width < right);
            }
        }
        let arrow = &doc.arrows[0];
        let products_left = reaction
            .products
            .iter()
            .flat_map(|p| &p.atoms)
            .filter_map(|id| doc.atom(*id))
            .filter_map(|a| crate::scene::atom_label_ink_bounds(a, &doc))
            .map(|(lo, _)| lo.x)
            .fold(f32::INFINITY, f32::min);
        assert!(arrow.end.x < products_left);
        if reaction.agents.len() > 1 {
            let bounds = reaction
                .agents
                .iter()
                .flat_map(|p| &p.atoms)
                .filter_map(|id| doc.atom(*id))
                .filter_map(|a| crate::scene::atom_label_ink_bounds(a, &doc))
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), (a, b)| {
                    (lo.min(a.x), hi.max(b.x))
                });
            assert!(bounds.0 > arrow.start.x && bounds.1 < arrow.end.x);
        }
    }
}

#[tokio::test]
async fn clicked_circled_charge_keeps_its_clear_offset_through_cdxml() {
    use crate::{
        document::Point,
        graphics::{GraphicKind, GraphicStyle},
        scientific::{Drawing, Phase, SymbolKind},
    };
    let mut doc = LocalEngine::default()
        .request(Request::import("smiles", "C[N+](=O)[O-]"))
        .await
        .unwrap()
        .document
        .unwrap();
    let n = doc.atoms.iter().find(|a| a.element == "N").unwrap().id;
    let center = doc.atom(n).unwrap().position;
    let oxygen = doc
        .bonds
        .iter()
        .find(|b| b.order == 2 && (b.a == n || b.b == n))
        .map(|b| if b.a == n { b.b } else { b.a })
        .unwrap();
    let vector = doc.atom(oxygen).unwrap().position;
    let angle = -90.
        - (vector.y - center.y)
            .atan2(vector.x - center.x)
            .to_degrees();
    let ids = doc.all_ids();
    crate::editing::transform_about(&mut doc, &ids, center, 1., angle);
    doc.atom_mut(n).unwrap().charge = 0;
    Drawing {
        kind: GraphicKind::Symbol(SymbolKind::CirclePlus),
        style: GraphicStyle::default(),
        phase: Phase::Solid,
        flipped: false,
        attach: true,
        snap_orbitals: true,
    }
    .place(&mut doc, center, center, false, 10.)
    .unwrap();
    let offset = doc.atom(n).unwrap().marks[0].offset;
    assert!(offset.distance(Point::default()) > 0.);
    let cdxml = crate::exchange::drawing::write(&doc, Default::default()).unwrap();
    let reopened = LocalEngine::default()
        .request(Request::import("cdxml", &cdxml))
        .await
        .unwrap()
        .document
        .unwrap();
    let restored = reopened.atoms.iter().find(|a| a.element == "N").unwrap();
    assert_eq!(restored.charge, 1);
    assert_eq!(restored.marks.len(), 1);
    assert!(restored.marks[0].offset.distance(offset) < 0.01);
}
