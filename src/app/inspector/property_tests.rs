use super::*;

fn analysis(smiles: &str) -> Analysis {
    let state = reshiki::chemistry::smiles::parse(smiles).unwrap();
    let properties = reshiki::chemistry::properties(&state.graph.atom_facts().unwrap()).unwrap();
    let mut analysis = crate::app::tests::completed_analysis();
    analysis.formula = properties.formula;
    analysis.display_formula = properties.display_formula;
    analysis.mass_percent = properties.mass_percent;
    analysis.mass = properties.mass;
    analysis.exact_mass = properties.exact_mass;
    analysis
}

#[test]
fn elemental_analysis_formats_combustion_elements_and_isotope_mass() {
    let (mut app, _) = App::new();
    let elemental_analysis = |a: &Analysis| app.elemental_analysis(a);
    assert_eq!(
        elemental_analysis(&analysis("CCO")).as_deref(),
        Some("Anal. Calcd for C₂H₆O: C, 52.14; H, 13.13.")
    );
    let deuterated = analysis("[2H]OC([2H])([2H])[2H]");
    let hydrogen = deuterated
        .mass_percent
        .iter()
        .find(|(symbol, _)| symbol == "H")
        .unwrap()
        .1;
    assert!((hydrogen - 4. * 2.014101778 / deuterated.mass * 100.).abs() < 1e-12);
    assert_eq!(
        elemental_analysis(&deuterated).as_deref(),
        Some("Anal. Calcd for CD₄O: C, 33.30; H, 22.34.")
    );
    assert_eq!(elemental_analysis(&analysis("O=O")), None);
    let mut reordered = analysis("C");
    reordered.mass_percent = vec![
        ("S".into(), 4.),
        ("O".into(), 50.),
        ("N".into(), 3.),
        ("H".into(), 2.),
        ("C".into(), 41.),
    ];
    assert_eq!(
        elemental_analysis(&reordered).as_deref(),
        Some("Anal. Calcd for CH₄: C, 41.00; H, 2.00; N, 3.00; S, 4.00.")
    );
    let mut radical_cation = analysis("c1ccccc1");
    radical_cation.display_formula = "[C₆H₆]•⁺".into();
    assert!(
        app.elemental_analysis(&radical_cation)
            .unwrap()
            .contains("[C₆H₆]•⁺:")
    );
    app.tab.doc.drawing_style.charge_before_radical = true;
    assert!(
        app.elemental_analysis(&radical_cation)
            .unwrap()
            .contains("[C₆H₆]⁺•:")
    );
}

#[test]
fn property_rows_define_methods_and_preserve_exact_mass_precision() {
    let analysis = analysis("CCO");
    let rows = property_rows(&analysis, false, analysis.unpaired_electrons);
    let expected = [
        ("Weight (g/mol)", Some("RDKit"), "46.069"),
        ("Exact mass (Da)", Some("Monoisotopic mass"), "46.04186"),
        ("cLogP", Some("Wildman–Crippen"), "0.00"),
        (
            "TPSA (Å²)",
            Some("N and O contributions (Ertl method)"),
            "0.00",
        ),
        (
            "H-bond donors",
            Some("donor count from RDKit's Lipinski-style rules"),
            "0",
        ),
        (
            "H-bond acceptors",
            Some("acceptor count from RDKit's Lipinski-style rules"),
            "0",
        ),
        ("Rings", None, "0"),
        ("Unpaired electrons", Some("radical marks"), "0"),
    ];
    for ((label, hint, value), (expected_label, definition, expected_value)) in
        rows.iter().zip(expected)
    {
        assert_eq!(*label, expected_label);
        assert_eq!(value, expected_value);
        match definition {
            Some(definition) => assert!(hint.as_ref().unwrap().contains(definition)),
            None => assert!(hint.is_none()),
        }
    }
    let weight_hint = rows[0].1.as_ref().unwrap();
    assert!(weight_hint.contains(reshiki::chemistry::RDKIT_VERSION));
    assert!(weight_hint.contains("IUPAC 2023 longest-lived mass numbers"));
    assert!(weight_hint.contains("Labelled atoms use their nuclide mass"));
    let precise = property_rows(&analysis, true, analysis.unpaired_electrons);
    assert_eq!(precise[0].2, "46.07");
    assert_eq!(precise[1], rows[1]);
}

#[test]
fn molecular_weight_precision_applies_to_status_and_summary_with_display_formula() {
    let (mut app, _) = App::new();
    let carbon = app.tab.doc.add_atom("C", Default::default());
    app.tab.doc.atom_mut(carbon).unwrap().isotope = 13;
    app.tab.analysis = Some(analysis("[13CH4]"));
    for (two_decimal_weight, weight) in [(false, "17.035"), (true, "17.04")] {
        let _ = app.view_action(super::super::view_settings::Action::TwoDecimalWeight(
            two_decimal_weight,
        ));
        let _ = app.show_molecular_properties();
        assert_eq!(
            app.status,
            format!("Molecular properties · ¹³CH₄ · {weight} g/mol")
        );
        assert_eq!(
            app.property_summary(),
            format!("Whole drawing · ¹³CH₄ · {weight}\u{a0}g/\u{2060}mol")
        );
    }
}

#[tokio::test]
async fn copy_smiles_preserves_cached_text_and_surfaces_axial_notice() {
    use iced::futures::StreamExt;
    use reshiki::engine::{LocalEngine, Request, native_response::SMILES_AXIAL_NOTICE};

    const SOURCE: &str = "c1(-c2c(Br)cccc2Cl)c([C@H](O)C)cccc1[C@@H](O)C";
    const EXPECTED: &str = "C[C@H](O)c1cccc([C@@H](C)O)c1-c1c(Cl)cccc1Br";
    let engine = LocalEngine::in_process();
    for annotation in [" |wU:0.9|", " |wD:0.9|", ""] {
        let response = engine
            .request(Request::import_smiles(&format!("{SOURCE}{annotation}")))
            .await
            .unwrap();
        let document = response.document.unwrap();
        let analysis = response.analysis.unwrap();
        let expected_notice = (!annotation.is_empty()).then_some(SMILES_AXIAL_NOTICE);
        assert_eq!(analysis.smiles, EXPECTED);
        assert_eq!(analysis.smiles_notice.as_deref(), expected_notice);
        for inspector_cache in [false, true] {
            let (mut app, _) = App::new();
            app.tab.busy = false;
            app.tab.doc = document.clone();
            if inspector_cache {
                let key = app.property_request_key();
                app.tab.inspector_ui.whole_properties = Some((key, Ok(analysis.clone())));
            } else {
                app.tab.analysis = Some(analysis.clone());
            }
            app.status = "Previous status".into();
            let before = app.tab.doc.clone();
            let mut effects = iced_runtime::task::into_stream(app.copy_identity_with(
                IdentityField::Smiles,
                |contents| async move {
                    assert_eq!(contents, EXPECTED);
                    Ok(())
                },
            ))
            .unwrap();
            let Some(iced_runtime::Action::Output(message)) = effects.next().await else {
                panic!("Missing acknowledgement");
            };
            let _ = app.update(message);
            assert!(effects.next().await.is_none());
            assert_eq!(app.status, "SMILES copied");
            assert_eq!(
                app.property_analysis().unwrap().smiles_notice.as_deref(),
                expected_notice
            );
            assert_eq!(app.tab.doc, before);
            assert!(!app.tab.history.can_undo());
            assert!(!app.error);
        }
    }
}

#[tokio::test]
async fn copy_analysis_routes_the_displayed_text_to_the_clipboard() {
    use iced::futures::StreamExt;

    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.analysis = Some(analysis("CCO"));
    let mut effects = iced_runtime::task::into_stream(app.copy_identity_with(
        IdentityField::Analysis,
        |contents| async move {
            assert_eq!(contents, "Anal. Calcd for C2H6O: C, 52.14; H, 13.13.");
            Ok(())
        },
    ))
    .unwrap();
    let Some(iced_runtime::Action::Output(message)) = effects.next().await else {
        panic!("Missing acknowledgement");
    };
    let _ = app.update(message);
    assert!(effects.next().await.is_none());

    app.tab.analysis = Some(analysis("O=O"));
    assert_eq!(app.copy_analysis().units(), 0);
    app.tab.analysis = Some(analysis("CCO"));
    app.copy_as_busy = true;
    assert_eq!(app.copy_analysis().units(), 0);
    assert_eq!(app.status, "A clipboard operation is already in progress");
}

#[tokio::test]
async fn properties_leave_atom_maps_out_of_the_molecule_smiles() {
    use reshiki::engine::{LocalEngine, Request};
    let engine = LocalEngine::in_process();
    let response = engine
        .request(Request::import_smiles("[CH3:1][CH2:2][OH:3]"))
        .await
        .unwrap();
    let (mut app, _) = App::new();
    app.tab.doc = response.document.unwrap();
    // The engine's mapped analysis is not shown: Properties works out its own.
    assert!(super::super::engine_jobs::whole_analysis(&app.tab.doc, response.analysis).is_none());
    let document = app.property_document(&app.property_request_key());
    assert!(document.atoms.iter().all(|a| a.map_num == 0));
    let analysis = engine
        .request(Request::molecule("analyze", document))
        .await
        .unwrap()
        .analysis
        .unwrap();
    assert_eq!(analysis.smiles, "CCO");
}

#[tokio::test]
#[ignore = "Opt-in renderer selection inspector check"]
async fn whole_molecules_fold_atom_and_bond_cards_but_keep_grouping_outside() {
    use crate::app::drawing_polish_qa::Ui;
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    app.set_selection(app.tab.doc.atoms.iter().map(|atom| atom.id).collect());
    let mut ui = Ui::new(iced::Size::new(1280., 820.), false).await;
    let sections = |ui: &mut Ui, app: &App| ui.semantics(app).nodes;
    let collapsed = sections(&mut ui, &app);
    let has =
        |nodes: &[reshiki::accessibility::Node], id: &str| nodes.iter().any(|node| node.id == id);
    assert!(has(&collapsed, "inspector-section-AtomsAndBonds"));
    assert!(has(&collapsed, "inspector-section-Groups"));
    assert!(has(&collapsed, "inspector-section-Transform"));
    assert!(!has(&collapsed, "inspector-section-Atoms"));
    assert!(!has(&collapsed, "inspector-section-Bonds"));
    ui.activate(&mut app, "inspector-section-AtomsAndBonds");
    let expanded = sections(&mut ui, &app);
    assert!(has(&expanded, "inspector-section-Atoms"));
    assert!(has(&expanded, "inspector-section-Bonds"));

    let before = app.tab.doc.clone();
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(reshiki::document::Arrow::new(
        arrow,
        reshiki::document::Point::new(80., 0.),
        reshiki::document::Point::new(160., 0.),
        Default::default(),
        Default::default(),
    ));
    app.changed(before);
    let mut selected = app.tab.selected.clone();
    selected.push(arrow);
    app.set_selection(selected);
    let _ = app.update(Message::InspectorAction(Action::Section(
        Section::AtomsAndBonds,
        false,
    )));
    let mixed = sections(&mut ui, &app);
    let y = |id| {
        mixed
            .iter()
            .find(|node| node.id == id)
            .unwrap_or_else(|| panic!("Missing {id}"))
            .bounds
            .y
    };
    assert_eq!(
        mixed
            .iter()
            .find(|node| node.id == "inspector-section-Molecule")
            .unwrap()
            .expanded,
        Some(false),
    );
    assert!(y("inspector-section-Molecule") < y("inspector-section-AtomsAndBonds"));
    assert!(y("inspector-section-AtomsAndBonds") < y("arrow-line-width"));
}
