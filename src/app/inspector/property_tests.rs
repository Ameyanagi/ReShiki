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
                app.tab.inspector_ui.whole_properties = Some((key, Ok(analysis.clone()), None));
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

fn pentavalent_carbon(doc: &mut Document, center_x: f32, ligand: &str) -> Vec<u64> {
    use reshiki::document::Point;
    let central = doc.add_atom("C", Point::new(center_x, 0.));
    let mut ids = vec![central];
    for i in 0..5 {
        let angle = std::f32::consts::TAU * i as f32 / 5.;
        let id = doc.add_atom(
            ligand,
            Point::new(center_x + angle.cos() * 42., angle.sin() * 42.),
        );
        doc.add_bond(central, id, 1, "plain");
        ids.push(id);
    }
    ids
}

fn drawn_facts(atomic_numbers: &[u8]) -> Vec<reshiki::chemistry::AtomFacts> {
    atomic_numbers
        .iter()
        .map(|&atomic_number| reshiki::chemistry::AtomFacts {
            atomic_number,
            isotope: 0,
            charge: 0,
            hydrogens: 0,
            radical_electrons: 0,
        })
        .collect()
}

#[tokio::test]
async fn drawn_only_properties_surface_formula_masses_and_precision_without_fake_analysis() {
    use reshiki::engine::{LocalEngine, PropertyAnalysis};

    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.engine = LocalEngine::in_process();
    pentavalent_carbon(&mut app.tab.doc, 0., "F");
    let before = app.tab.doc.clone();

    let expected = reshiki::chemistry::properties(&drawn_facts(&[6, 9, 9, 9, 9, 9])).unwrap();
    let (immediate, drawn_only) =
        reshiki::engine::property_composition(&app.tab.doc.clone().into()).unwrap();
    assert!(drawn_only);
    assert_eq!(immediate.formula, "CF5");
    assert_eq!(immediate.display_formula, "CF₅");
    assert!((immediate.mass - expected.mass).abs() < 1e-12);
    assert!((immediate.exact_mass - expected.exact_mass).abs() < 1e-12);

    // Drawn-only composition never invents implicit hydrogens on bonded carbons.
    let mut all_carbon = Document::default();
    pentavalent_carbon(&mut all_carbon, 0., "C");
    let carbon_expected = reshiki::chemistry::properties(&drawn_facts(&[6; 6])).unwrap();
    let (carbon_immediate, _) = reshiki::engine::property_composition(&all_carbon.into()).unwrap();
    assert_eq!(carbon_immediate.formula, "C6");
    assert_eq!(carbon_immediate.display_formula, "C₆");
    assert!((carbon_immediate.mass - carbon_expected.mass).abs() < 1e-12);

    let key = app.property_request_key();
    let result = app
        .engine
        .analyze_properties(app.property_fragment(&key.atoms))
        .await
        .unwrap();
    let PropertyAnalysis::Drawn(drawn) = result else {
        panic!("Pentavalent CF5 must fall back to drawn-only properties");
    };
    assert_eq!(drawn.formula, "CF5");
    assert_eq!(drawn.display_formula, "CF₅");
    assert!((drawn.mass - expected.mass).abs() < 1e-12);
    assert!((drawn.exact_mass - expected.exact_mass).abs() < 1e-12);
    assert!(
        drawn.reason.to_ascii_lowercase().contains("valence"),
        "{}",
        drawn.reason
    );

    let _ = app.inspector_action(Action::RefreshProperties);
    let _ = app.inspector_action(Action::DrawnPropertiesCalculated(
        key.clone(),
        Box::new(drawn.clone()),
    ));
    assert!(app.property_analysis().is_none());
    assert!(app.drawn_properties(&key).is_some());
    for field in [
        IdentityField::Smiles,
        IdentityField::Inchi,
        IdentityField::InchiKey,
        IdentityField::Analysis,
    ] {
        assert_eq!(app.copy_identity(field).units(), 0, "{field:?}");
    }
    for two_decimal_weight in [false, true] {
        let weight = molecular_weight(drawn.mass, two_decimal_weight);
        let _ = app.view_action(super::super::view_settings::Action::TwoDecimalWeight(
            two_decimal_weight,
        ));
        let _ = app.show_molecular_properties();
        assert!(!app.error, "{}", app.status);
        assert_eq!(
            app.status,
            format!("Molecular properties · CF₅ · {weight} g/mol · Drawn atoms only")
        );
        assert_eq!(
            app.property_summary(),
            format!("Whole drawing · CF₅ · {weight}\u{a0}g/\u{2060}mol · Drawn atoms only")
        );
    }
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[tokio::test]
async fn drawn_only_panel_renders_notice_hides_descriptors_and_fits_narrow_inspector() {
    use iced::advanced::{
        renderer::Headless,
        widget::{Id, Operation, operation},
    };
    use iced::futures::StreamExt;
    use reshiki::document::Point;
    use reshiki::engine::LocalEngine;

    #[derive(Default)]
    struct PanelBounds(Vec<(String, iced::Rectangle)>);
    impl Operation for PanelBounds {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn text(&mut self, _: Option<&Id>, bounds: iced::Rectangle, value: &str) {
            self.0.push((value.to_owned(), bounds));
        }
    }

    async fn settle_drawn_or_complete(app: &mut App) {
        let task = app.update(Message::InspectorAction(Action::RefreshProperties));
        let mut outputs = iced_runtime::task::into_stream(task).unwrap();
        while let Some(action) = outputs.next().await {
            if let iced_runtime::Action::Output(message) = action {
                let _ = app.update(message);
            }
        }
    }

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.engine = LocalEngine::in_process();
    let invalid = pentavalent_carbon(&mut app.tab.doc, 0., "F");
    let c1 = app.tab.doc.add_atom("C", Point::new(220., 0.));
    let c2 = app.tab.doc.add_atom("C", Point::new(262., 0.));
    app.tab.doc.add_bond(c1, c2, 1, "plain");
    let valid = vec![c1, c2];

    let size = iced::Size::new(240., 800.);
    let render = |app: &App, renderer: &mut iced::Renderer| {
        let mut ui = iced_runtime::UserInterface::build(
            container(app.molecular_section(app.opened_section())).height(Length::Shrink),
            size,
            iced_runtime::user_interface::Cache::new(),
            renderer,
        );
        let mut items = PanelBounds::default();
        ui.operate(renderer, &mut operation::black_box(&mut items));
        let mut collect = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
        ui.operate(renderer, &mut operation::black_box(&mut collect));
        let controls = collect.snapshot().clone();
        assert!(
            controls.duplicate_ids.is_empty(),
            "{:?}",
            controls.duplicate_ids
        );
        (items.0, controls)
    };

    // Select pentavalent CF5 so the selection scope renders drawn-only properties.
    app.tab.selected = invalid;
    settle_drawn_or_complete(&mut app).await;
    let key = app.property_request_key();
    let drawn = app.drawn_properties(&key).unwrap().clone();
    let weight_3 = molecular_weight(drawn.mass, false);
    let exact = format!("{:.5}", drawn.exact_mass);

    // Collapsed header shows the drawn formula, weight and Drawn atoms only notice.
    let _ = app.inspector_action(Action::Section(Section::Molecule, false));
    let (collapsed, controls) = render(&app, &mut renderer);
    let collapsed_text = collapsed
        .iter()
        .map(|(value, _)| value.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        collapsed_text.contains(&format!(
            "Selection · CF₅ · {weight_3}\u{a0}g/\u{2060}mol · Drawn atoms only"
        )),
        "{collapsed_text}"
    );
    assert!(
        !controls
            .nodes
            .iter()
            .any(|node| node.id == "inspector-section-Descriptors")
    );
    for (value, bounds) in &collapsed {
        assert!(
            bounds.x >= -0.1 && bounds.x + bounds.width <= size.width + 0.5 && bounds.height > 0.,
            "Collapsed item overflows narrow inspector: {value:?} {bounds:?}"
        );
    }

    // Expanded body renders formula, masses, Drawn atoms only + reason, and unavailable descriptors.
    let _ = app.inspector_action(Action::Section(Section::Molecule, true));
    let (expanded, controls) = render(&app, &mut renderer);
    let text = expanded
        .iter()
        .map(|(value, _)| value.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !controls
            .nodes
            .iter()
            .any(|node| node.id == "inspector-section-Descriptors"),
        "Descriptors section must stay hidden for drawn-only properties"
    );
    assert!(expanded.iter().any(|(value, _)| value == "CF₅"), "{text}");
    assert!(
        expanded
            .iter()
            .any(|(value, _)| value.contains("Drawn atoms only") && value.contains(&drawn.reason)),
        "{text}"
    );
    assert!(
        expanded.iter().any(|(value, _)| {
            value.contains("Descriptors unavailable")
                && value.contains("cLogP")
                && value.contains("TPSA")
                && value.contains("SMILES")
                && value.contains("InChI")
        }),
        "{text}"
    );
    assert!(
        !expanded.iter().any(|(value, _)| value == "0.00"),
        "Failed validation must never show zeroed descriptors: {text}"
    );
    for (label, expected_value) in [
        ("Weight (g/mol)", weight_3.as_str()),
        ("Exact mass (Da)", exact.as_str()),
    ] {
        let (_, label_bounds) = expanded
            .iter()
            .find(|(value, _)| value == label)
            .unwrap_or_else(|| panic!("Missing {label}: {text}"));
        let (_, value_bounds) = expanded
            .iter()
            .find(|(value, _)| value == expected_value)
            .unwrap_or_else(|| panic!("Missing {expected_value}: {text}"));
        assert!(
            label_bounds.x + label_bounds.width <= value_bounds.x + 0.5,
            "{label} overlaps value: {label_bounds:?} vs {value_bounds:?}"
        );
        assert!(
            (label_bounds.y - value_bounds.y).abs() < 12.,
            "{label} misaligned with value: {label_bounds:?} vs {value_bounds:?}"
        );
    }
    for (value, bounds) in &expanded {
        assert!(
            bounds.x >= -0.1 && bounds.x + bounds.width <= size.width + 0.5 && bounds.height > 0.,
            "Expanded item overflows narrow inspector: {value:?} {bounds:?}"
        );
    }
    for node in &controls.nodes {
        if let Some(bounds) = node.visible_bounds {
            assert!(
                bounds.x >= -0.1 && bounds.x + bounds.width <= size.width + 0.5,
                "Control overflows narrow inspector: {} {bounds:?}",
                node.id
            );
        }
    }

    // Two-decimal weight preference applies to the drawn-only panel too.
    let _ = app.view_action(super::super::view_settings::Action::TwoDecimalWeight(true));
    let (precise, _) = render(&app, &mut renderer);
    let weight_2 = molecular_weight(drawn.mass, true);
    assert!(precise.iter().any(|(value, _)| value == &weight_2));
    assert!(precise.iter().any(|(value, _)| value == &exact));

    // Selecting the ordinary valid ethane transitions cleanly back to full analysis + Descriptors.
    app.tab.selected = valid;
    settle_drawn_or_complete(&mut app).await;
    let (ordinary, controls) = render(&app, &mut renderer);
    let ordinary_text = ordinary
        .iter()
        .map(|(value, _)| value.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        controls
            .nodes
            .iter()
            .any(|node| node.id == "inspector-section-Descriptors"),
        "Ordinary valid selection must restore Descriptors: {ordinary_text}"
    );
    assert!(ordinary_text.contains("C₂H₆"), "{ordinary_text}");
    assert!(ordinary_text.contains("CC"), "{ordinary_text}");
    assert!(
        !ordinary_text.contains("Drawn atoms only"),
        "{ordinary_text}"
    );
    assert!(
        !ordinary_text.contains("Descriptors unavailable"),
        "{ordinary_text}"
    );
}

#[tokio::test]
async fn drawn_selection_does_not_count_the_hydrogen_added_at_a_cut_bond() {
    use reshiki::document::Point;
    use reshiki::engine::{LocalEngine, PropertyAnalysis};

    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.engine = LocalEngine::in_process();
    let ids = pentavalent_carbon(&mut app.tab.doc, 0., "F");
    let middle = ids[1];
    let atom = app.tab.doc.atom_mut(middle).unwrap();
    atom.element = "C".into();
    atom.no_implicit = true;
    atom.explicit_h = 2;
    let tail = app.tab.doc.add_atom("C", Point::new(84., 0.));
    app.tab.doc.add_bond(middle, tail, 1, "plain");
    app.tab.selected = ids;
    let key = app.property_request_key();
    let fragment = app.property_fragment(&key.atoms);
    // The strict calculation still needs its cap.
    assert_eq!(fragment.document.atom(middle).unwrap().explicit_h, 3);
    let (immediate, drawn) = reshiki::engine::property_composition(&fragment).unwrap();
    assert!(drawn);
    assert_eq!(immediate.formula, "C2H2F4");
    let PropertyAnalysis::Drawn(result) = app.engine.analyze_properties(fragment).await.unwrap()
    else {
        panic!("expected the valence fallback");
    };
    assert_eq!(result.formula, immediate.formula);
    assert_eq!(result.mass, immediate.mass);
    let _ = app.show_molecular_properties();
    assert!(app.status.contains("Drawn atoms only"), "{}", app.status);
    assert_eq!(app.tab.doc.atom(middle).unwrap().explicit_h, 2);
}
