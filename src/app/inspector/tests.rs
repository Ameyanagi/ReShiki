use super::*;
use reshiki::editing::Transform;

#[tokio::test]
async fn arrow_hints_require_an_explicit_check_and_expire_with_the_drawing() {
    use reshiki::document::{Arrow, Point};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let left = app.tab.doc.add_atom("O", Point::new(-40., 0.));
    app.tab.doc.add_atom("C", Point::new(140., 0.));
    let mut arrow = Arrow::new(
        app.tab.doc.next_id(),
        Point::default(),
        Point::new(100., 0.),
        Default::default(),
        Default::default(),
    );
    arrow.kind = "resonance".into();
    app.tab.doc.arrows.push(arrow);
    let before = app.tab.doc.clone();
    let key = app.property_request_key();
    let _ = app.inspector_action(Action::RefreshPropertiesFor(key));
    assert!(app.checked_arrow_hints().is_empty());
    app.tab.inspector_ui.pending = None;
    let _ = app.inspector_action(Action::RefreshProperties);
    assert_eq!(app.checked_arrow_hints().len(), 1);
    assert_eq!(app.tab.doc, before, "Hints must never edit the drawing");
    app.tab.selected = vec![left];
    assert_eq!(app.checked_arrow_hints().len(), 1);
    app.tab.revision += 1;
    app.tab.inspector_ui.advance_revision(
        app.tab.file_epoch,
        app.tab.revision - 1,
        app.tab.revision,
    );
    assert!(app.checked_arrow_hints().is_empty());
    app.tab.inspector_ui.pending = None;
    let _ = app.inspector_action(Action::RefreshProperties);
    assert_eq!(app.checked_arrow_hints().len(), 1);
    app.tab.file_epoch += 1;
    assert!(app.checked_arrow_hints().is_empty());
}

#[tokio::test]
#[ignore = "Opt-in actual-widget crystal and disconnected ordinary Properties regression"]
async fn lazy_crystal_properties_keep_scope_and_ordinary_analysis() {
    use iced::advanced::{renderer::Headless, widget::operation};
    #[derive(Default)]
    struct PanelText(Vec<String>);
    impl iced::advanced::widget::Operation for PanelText {
        fn traverse(
            &mut self,
            operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation),
        ) {
            operate(self);
        }
        fn text(
            &mut self,
            _: Option<&iced::advanced::widget::Id>,
            _: iced::Rectangle,
            value: &str,
        ) {
            self.0.push(value.into());
        }
    }
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let panel_text = |app: &App, renderer: &mut iced::Renderer| {
        let mut ui = iced_runtime::UserInterface::build(
            app.molecular_section(app.opened_section()),
            iced::Size::new(300., 800.),
            iced_runtime::user_interface::Cache::new(),
            renderer,
        );
        let mut text = PanelText::default();
        ui.operate(renderer, &mut operation::black_box(&mut text));
        text.0.join("\n")
    };
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read(
        "cif",
        include_str!("../../../tests/fixtures/crystal/nacl.cif"),
    )
    .unwrap()
    .0;
    let potassium = app
        .tab
        .doc
        .atoms
        .iter()
        .find(|a| a.element == "Na")
        .unwrap()
        .id;
    app.tab.doc = reshiki::atom_text::apply(
        &app.tab.doc,
        potassium,
        "K+",
        reshiki::atom_text::Mode::Auto,
    )
    .unwrap();
    for selected in [vec![], vec![potassium]] {
        app.tab.selected = selected;
        assert!(app.special_molecular_scope());
        assert!(app.next_property_request().is_none());
        for expanded in [false, true] {
            app.tab.inspector_ui.seed_molecular(Some(expanded));
            let text = panel_text(&app, &mut renderer);
            assert!(text.contains("Molecular properties"), "{text}");
            assert_eq!(
                text.contains("Whole drawing · Cl₄KNa₃ · 249.880\u{a0}g/\u{2060}mol"),
                app.tab.selected.is_empty(),
                "{text}"
            );
            assert_eq!(
                text.contains("Selection · K⁺ · 39.098\u{a0}g/\u{2060}mol"),
                !app.tab.selected.is_empty(),
                "{text}"
            );
            assert_eq!(text.matches("\u{a0}g/\u{2060}mol").count(), 1, "{text}");
            assert_eq!(
                text.contains(reshiki::models3d::crystal::ANALYSIS_NOTICE),
                expanded,
                "{text}"
            );
            assert!(!text.contains("Calculating"));
        }
    }
    let ordinary = app
        .tab
        .doc
        .add_atom("N", reshiki::document::Point::new(200., 0.));
    for cell_present in [true, false] {
        if !cell_present {
            app.tab.doc.models[0].cell = None;
        }
        app.tab.selected = vec![ordinary];
        let key = app.property_request_key();
        let _ = app.inspector_action(Action::RefreshProperties);
        assert_eq!(app.tab.inspector_ui.pending.as_ref(), Some(&key));
        let response = app
            .engine
            .execute(Request::molecule("analyze", app.property_document(&key)))
            .await
            .unwrap();
        let analysis = response.analysis.unwrap();
        let formula = app.shown_formula(&analysis.display_formula);
        let weight = format!(
            "{} g/mol",
            molecular_weight(analysis.mass, app.appearance.two_decimal_weight)
        );
        let smiles = analysis.smiles.clone();
        let _ = app.inspector_action(Action::PropertiesCalculated(key, Box::new(Ok(analysis))));
        assert!(!app.special_molecular_scope());
        let text = panel_text(&app, &mut renderer);
        assert!(text.lines().any(|line| line == "Identity"), "{text}");
        assert!(text.contains("Mol. Wt."), "{text}");
        assert!(text.lines().any(|line| line == weight), "{text}");
        assert!(text.lines().any(|line| line == formula), "{text}");
        assert!(text.contains("SMILES"), "{text}");
        assert!(text.lines().any(|line| line == smiles), "{text}");
        assert!(!text.contains("Crystal structure"));
        assert!(!text.contains("Calculating"));
    }
}

#[test]
fn background_properties_use_their_tabs_snapshot_and_selection() {
    use crate::app::tabs::tests::Front;
    for stale in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let atom = app.tab.doc.add_atom("N", crate::app::Point::default());
        app.tab.selected = vec![atom];
        let id = app.tab.id;
        let _ = app.update(Message::InspectorAction(Action::RefreshProperties));
        let key = app.tab.inspector_ui.pending.clone().unwrap();
        if stale {
            let before = app.tab.doc.clone();
            app.tab.doc.add_atom("O", crate::app::Point::new(42., 0.));
            app.changed(before);
        }
        let before = app.tab.doc.clone();
        let front = Front::new(&mut app);
        let _ = app.update(Message::Tab(
            id,
            Box::new(Message::InspectorAction(Action::PropertiesCalculated(
                key.clone(),
                Box::new(Err("Property notice".into())),
            ))),
        ));
        front.assert_unchanged(&app);
        let tab = &app.tabs.background[0];
        assert_eq!(tab.doc, before);
        assert!(tab.inspector_ui.pending.is_none());
        if stale {
            assert!(tab.inspector_ui.properties.is_none());
        } else {
            assert_eq!(tab.inspector_ui.properties.as_ref().unwrap().0, key);
            assert_eq!(
                tab.inspector_ui
                    .properties
                    .as_ref()
                    .unwrap()
                    .1
                    .as_ref()
                    .unwrap_err(),
                "Property notice"
            );
            assert!(!tab.history.can_undo());
        }
    }
}

#[test]
fn collapsed_sections_do_not_build_hidden_content() {
    let (mut app, _) = App::new();
    let builds = std::cell::Cell::new(0);
    for (default, override_value, expected) in [
        (false, None, 0),
        (true, Some(false), 0),
        (false, Some(true), 1),
        (true, None, 1),
    ] {
        app.tab.inspector_ui.expanded.clear();
        if let Some(expanded) = override_value {
            app.tab
                .inspector_ui
                .expanded
                .insert(Section::Molecule, expanded);
        }
        builds.set(0);
        let _ = app.inspector_section_lazy(Section::Molecule, "Properties", "", default, || {
            builds.set(builds.get() + 1);
            text("Expanded content")
        });
        assert_eq!(builds.get(), expected);
    }
}

#[test]
fn compact_arrange_skips_grouping_and_full_controls_follow_selection_and_history() {
    let (mut app, _) = App::new();
    app.tab.doc = Document::default();
    app.tab.busy = false;
    let a = app.tab.doc.add_atom("C", Default::default());
    let b = app
        .tab
        .doc
        .add_atom("O", reshiki::document::Point::new(40., 0.));
    let c = app
        .tab
        .doc
        .add_atom("N", reshiki::document::Point::new(100., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.selected = vec![a, b];
    drop(app.arrange_group(0., true));
    assert!(app.tab.inspector_ui.alignment.borrow().is_none());
    drop(app.arrange_group(0., false));
    assert_eq!(app.alignment_count(), 1);
    app.tab.selected = vec![a, c];
    assert_eq!(app.alignment_count(), 2);
    let _ = app.update(Message::Group);
    assert_eq!(app.alignment_count(), 1);
    let _ = app.update(Message::Undo);
    app.tab.selected = vec![a, c];
    assert_eq!(app.alignment_count(), 2);
}

#[test]
fn selection_summary_and_alignment_keep_group_and_point_semantics() {
    let (mut app, _) = App::new();
    app.tab.doc = Document::default();
    let c = app.tab.doc.add_atom("C", Default::default());
    let o = app
        .tab
        .doc
        .add_atom("O", reshiki::document::Point::new(42., 0.));
    let point = app
        .tab
        .doc
        .add_atom("*", reshiki::document::Point::new(21., 24.));
    app.tab.doc.add_bond(c, o, 1, "plain");
    assert_eq!(app.selection_summary(), "No selection");
    assert_eq!(app.alignment_count(), 0);
    app.tab.selected = vec![o];
    assert_eq!(app.selection_summary(), "1 atom");
    assert_eq!(app.alignment_count(), 1);
    assert!(!app.can_group());
    app.tab.selected = vec![c, o, point];
    assert_eq!(app.selection_summary(), "2 atoms · 1 point · 1 bond");
    assert_eq!(app.alignment_count(), 2);
    assert!(app.can_group());
    let _ = app.update(Message::Group);
    assert_eq!(app.selection_summary(), "1 group · 1 bond");
    assert_eq!(app.alignment_count(), 1);
    assert!(!app.can_group());
    let _ = app.update(Message::Ungroup);
    assert_eq!(app.selection_summary(), "2 atoms · 1 point · 1 bond");
    assert_eq!(app.alignment_count(), 2);
}

#[test]
fn ring_controls_reject_large_selections_without_dropping_nonchemical_members() {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    app.tab.selected = app.tab.doc.all_ids();
    assert!(app.has_selected_ring());
    for _ in 0..20 {
        let id = app.tab.doc.add_atom("*", Default::default());
        app.tab.selected.push(id);
    }
    assert!(
        app.has_selected_ring(),
        "Dummy points do not change the ring atoms"
    );
    for _ in 0..3 {
        let id = app.tab.doc.add_atom("C", Default::default());
        app.tab.selected.push(id);
    }
    assert!(
        !app.has_selected_ring(),
        "Nine chemical atoms cannot be one supported ring"
    );
}

#[test]
#[ignore = "release-mode inspector benchmark"]
fn manual_inspector_workloads() {
    use std::{hint::black_box, time::Instant};
    fn measure(name: &str, mut work: impl FnMut()) {
        for _ in 0..3 {
            work();
        }
        let mut samples = Vec::new();
        for _ in 0..30 {
            let start = Instant::now();
            work();
            samples.push(start.elapsed().as_secs_f64() * 1000.);
        }
        samples.sort_by(f64::total_cmp);
        println!("{name},{:.4},{:.4}", samples[15], samples[28]);
    }
    println!("workload,median_ms,p95_ms");
    let gallery: Document = serde_json::from_str(include_str!(
        "../../../assets/examples/shortcut-examples.rsk"
    ))
    .unwrap();
    for copies in [1, 4] {
        let (mut app, _) = App::new();
        app.tab.doc = Document::default();
        for copy in 0..copies {
            reshiki::editing::append(
                &mut app.tab.doc,
                &gallery,
                reshiki::document::Point::new(copy as f32 * 1800., 0.),
            );
        }
        let endpoint = app
            .tab
            .doc
            .add_atom("O", reshiki::document::Point::new(-100., -100.));
        app.inspector_open = true;
        app.inspector_tab = InspectorTab::Properties;
        for selection in ["none", "single", "all"] {
            app.tab.selected = match selection {
                "none" => vec![],
                "single" => vec![endpoint],
                _ => app.tab.doc.all_ids(),
            };
            for expanded in [false, true] {
                app.tab
                    .inspector_ui
                    .expanded
                    .insert(Section::Molecule, expanded);
                app.tab
                    .inspector_ui
                    .expanded
                    .insert(Section::Transform, expanded);
                app.tab
                    .inspector_ui
                    .expanded
                    .insert(Section::Groups, expanded);
                let name = format!(
                    "gallery_{copies}x_{selection}_{}",
                    if expanded { "expanded" } else { "collapsed" }
                );
                measure(&format!("{name}_panel"), || {
                    black_box(app.properties_panel());
                });
                measure(&format!("{name}_view"), || {
                    black_box(app.view());
                });
            }
        }
    }
}

async fn calculate(app: &mut App) {
    let key = app.property_request_key();
    let doc = app.property_document(&key);
    let _ = app.inspector_action(Action::RefreshProperties);
    let result = app
        .engine
        .execute(Request::molecule("analyze", doc))
        .await
        .unwrap()
        .analysis
        .unwrap();
    let _ = app.inspector_action(Action::PropertiesCalculated(key, Box::new(Ok(result))));
}

#[test]
fn spin_selection_shows_singlet_triplet_or_mixed() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let a = app.tab.doc.add_atom("C", Default::default());
    let b = app.tab.doc.add_atom("C", Default::default());
    for atom in &mut app.tab.doc.atoms {
        atom.radical_electrons = 2;
    }
    let selected =
        |doc: &Document| SpinState::selection(&[doc.atom(a).unwrap(), doc.atom(b).unwrap()]);
    assert_eq!(selected(&app.tab.doc), Some(SpinState::Triplet));
    app.tab.doc.atom_mut(a).unwrap().singlet = true;
    assert_eq!(selected(&app.tab.doc), None);
    app.tab.selected = vec![a, b];
    let _ = app.update(Message::AtomSinglet(true));
    assert_eq!(selected(&app.tab.doc), Some(SpinState::Singlet));
    let _ = app.update(Message::Undo);
    assert_eq!(
        selected(&app.tab.doc),
        None,
        "Undo restores mixed spin states"
    );
    let _ = app.update(Message::AtomSinglet(false));
    assert_eq!(selected(&app.tab.doc), Some(SpinState::Triplet));
}

#[tokio::test]
async fn singlet_unpaired_count_uses_only_singlets_in_the_analyzed_scope() {
    let (mut app, _) = App::new();
    app.engine = reshiki::engine::LocalEngine::in_process();
    app.tab.busy = false;
    app.tab.doc = app
        .engine
        .execute(Request::import_smiles("[CH2].[CH2].[CH2].[CH3]"))
        .await
        .unwrap()
        .document
        .unwrap();
    let ids: Vec<_> = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    for id in &ids[..2] {
        let atom = app.tab.doc.atom_mut(*id).unwrap();
        assert_eq!(atom.radical_electrons, 2);
        atom.singlet = true;
    }
    calculate(&mut app).await;
    let analysis = app.property_analysis().unwrap();
    assert_eq!(
        analysis.unpaired_electrons, 7,
        "Chemistry remains unchanged"
    );
    assert_eq!(unpaired_electrons(&app.tab.doc, analysis, None), 3);

    for (selection, raw, shown) in [
        (vec![ids[0]], 2, 0),
        (vec![ids[1], ids[2]], 4, 2),
        (vec![ids[2], ids[3]], 3, 3),
    ] {
        app.tab.selected = selection;
        calculate(&mut app).await;
        let key = app.property_request_key();
        let selected = key.atoms.iter().copied().collect();
        let analysis = app.property_analysis().unwrap();
        assert_eq!(analysis.unpaired_electrons, raw);
        assert_eq!(
            unpaired_electrons(&app.tab.doc, analysis, Some(&selected)),
            shown
        );
    }
    assert!(!app.tab.history.can_undo());
}

#[tokio::test]
async fn molecular_classes_expose_pyroglutamate_and_cache_by_property_scope() {
    let (mut app, _) = App::new();
    let result = app
        .engine
        .execute(Request::import_smiles("COC(=O)[C@@H]1CCC(=O)N1"))
        .await
        .unwrap();
    app.tab.doc = result.document.unwrap();
    app.tab.analysis = result.analysis;
    let before = app.tab.doc.clone();
    let terms = |app: &App| {
        app.property_classes()
            .into_iter()
            .map(|class| class.term)
            .collect::<Vec<_>>()
    };
    assert_eq!(terms(&app), ["lactam", "amide", "ester"]);
    assert_eq!(terms(&app), ["lactam", "amide", "ester"]);
    assert_eq!(app.tab.inspector_ui.classes.borrow().calculations, 1);

    app.tab.revision += 1;
    app.tab.inspector_ui.advance_revision(
        app.tab.file_epoch,
        app.tab.revision - 1,
        app.tab.revision,
    );
    assert_eq!(terms(&app), ["lactam", "amide", "ester"]);
    assert_eq!(app.tab.inspector_ui.classes.borrow().calculations, 1);

    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    assert!(
        terms(&app).is_empty(),
        "Await the selected fragment's properties"
    );
    calculate(&mut app).await;
    assert!(
        terms(&app).is_empty(),
        "A lone carbon has no compound class"
    );
    assert_eq!(app.tab.inspector_ui.classes.borrow().calculations, 2);
    app.tab.selected.clear();
    assert_eq!(terms(&app), ["lactam", "amide", "ester"]);
    assert_eq!(app.tab.doc, before);

    let result = app
        .engine
        .execute(Request::import_smiles("CCO"))
        .await
        .unwrap();
    app.tab.doc = result.document.unwrap();
    app.tab.analysis = result.analysis;
    app.tab.revision += 1;
    assert_eq!(terms(&app), ["alcohol"]);
    assert_eq!(app.tab.inspector_ui.classes.borrow().calculations, 4);
    app.tab.file_epoch += 1;
    assert_eq!(terms(&app), ["alcohol"]);
    assert_eq!(app.tab.inspector_ui.classes.borrow().calculations, 5);
    assert!(!app.tab.history.can_undo());
}

#[tokio::test]
async fn whole_drawing_properties_are_lazy_cached_and_never_modify_labels() {
    let (mut app, _) = App::new();
    app.tab.doc.add_atom("O", Default::default());
    app.tab.selected.clear();
    let before = app.tab.doc.clone();
    let subscriptions =
        |app: &App| iced::advanced::subscription::into_recipes(app.properties_subscription()).len();
    app.inspector_open = false;
    assert_eq!(subscriptions(&app), 0);
    app.inspector_open = true;
    assert_eq!(subscriptions(&app), 1);
    calculate(&mut app).await;
    assert_eq!(app.property_analysis().unwrap().formula, "H2O");
    assert_eq!(app.tab.doc, before);
    assert_eq!(subscriptions(&app), 0);
    app.tab.revision += 1;
    assert!(app.property_analysis().is_none());
}

#[test]
fn cached_property_errors_stop_polling_until_the_request_key_changes() {
    let (mut app, _) = App::new();
    let first = app.tab.doc.add_atom("C", Default::default());
    let second = app
        .tab
        .doc
        .add_atom("O", reshiki::document::Point::new(42., 0.));
    app.inspector_open = true;
    app.inspector_tab = InspectorTab::Properties;
    let subscriptions =
        |app: &App| iced::advanced::subscription::into_recipes(app.properties_subscription()).len();
    let key = app.property_request_key();
    assert_eq!(key.atoms, [first, second]);
    app.tab.inspector_ui.properties = Some((key, Err("Cannot analyze this drawing".into()), None));
    for selected in [vec![], vec![second, first], vec![first, second]] {
        app.tab.selected = selected;
        assert_eq!(app.property_request_key().atoms, [first, second]);
        assert!(app.property_analysis().is_none());
        assert_eq!(subscriptions(&app), 0, "A cached error must not retry");
    }
    app.tab.selected = vec![first];
    assert_eq!(subscriptions(&app), 1, "A new fragment must calculate");
    app.tab.selected = vec![first, second];
    app.tab.revision += 1;
    assert_eq!(subscriptions(&app), 1, "A revised drawing must calculate");
    app.tab.inspector_ui.properties =
        Some((app.property_request_key(), Err("New error".into()), None));
    assert_eq!(subscriptions(&app), 0);
    app.tab.file_epoch += 1;
    assert_eq!(subscriptions(&app), 1, "A new file must calculate");
    app.tab.selected = vec![u64::MAX];
    assert_eq!(
        subscriptions(&app),
        1,
        "Artwork has no fragment, but the revised whole drawing still calculates"
    );
}

#[test]
fn cached_drawn_properties_stop_polling_until_the_request_key_changes() {
    let (mut app, _) = App::new();
    let first = app.tab.doc.add_atom("C", Default::default());
    let second = app
        .tab
        .doc
        .add_atom("F", reshiki::document::Point::new(42., 0.));
    app.inspector_open = true;
    app.inspector_tab = InspectorTab::Properties;
    let subscriptions =
        |app: &App| iced::advanced::subscription::into_recipes(app.properties_subscription()).len();
    let key = app.property_request_key();
    let drawn = DrawnProperties {
        formula: "CF".into(),
        display_formula: "CF".into(),
        mass: 31.009,
        exact_mass: 30.9984,
        reason: "Explicit valence exceeded".into(),
    };
    let _ = app.inspector_action(Action::RefreshProperties);
    let _ = app.inspector_action(Action::DrawnPropertiesCalculated(key, Box::new(drawn)));
    for selected in [vec![], vec![second, first], vec![first, second]] {
        app.tab.selected = selected;
        assert!(app.property_analysis().is_none());
        assert!(app.drawn_properties(&app.property_request_key()).is_some());
        assert_eq!(
            subscriptions(&app),
            0,
            "A cached drawn receipt must not retry"
        );
    }
    app.tab.selected = vec![first];
    assert_eq!(subscriptions(&app), 1, "A new fragment must calculate");
    app.tab.selected = vec![first, second];
    app.tab.revision += 1;
    assert_eq!(subscriptions(&app), 1, "A revised drawing must calculate");
    app.tab.file_epoch += 1;
    assert_eq!(subscriptions(&app), 1, "A new file must calculate");
}

#[test]
fn background_drawn_properties_use_their_tabs_snapshot_and_selection() {
    use crate::app::tabs::tests::Front;
    for stale in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let atom = app.tab.doc.add_atom("C", crate::app::Point::default());
        app.tab.selected = vec![atom];
        let id = app.tab.id;
        let _ = app.update(Message::InspectorAction(Action::RefreshProperties));
        let key = app.tab.inspector_ui.pending.clone().unwrap();
        if stale {
            let before = app.tab.doc.clone();
            app.tab.doc.add_atom("F", crate::app::Point::new(42., 0.));
            app.changed(before);
        }
        let before = app.tab.doc.clone();
        let front = Front::new(&mut app);
        let drawn = DrawnProperties {
            formula: "CF5".into(),
            display_formula: "CF₅".into(),
            mass: 107.003,
            exact_mass: 106.99202,
            reason: "Explicit valence exceeded".into(),
        };
        let _ = app.update(Message::Tab(
            id,
            Box::new(Message::InspectorAction(Action::DrawnPropertiesCalculated(
                key.clone(),
                Box::new(drawn),
            ))),
        ));
        front.assert_unchanged(&app);
        let tab = &app.tabs.background[0];
        assert_eq!(tab.doc, before);
        assert!(tab.inspector_ui.pending.is_none());
        if stale {
            assert!(tab.inspector_ui.properties.is_none());
        } else {
            let saved = tab.inspector_ui.properties.as_ref().unwrap();
            assert_eq!(saved.0, key);
            assert_eq!(saved.1.as_ref().unwrap_err(), "Explicit valence exceeded");
            assert_eq!(saved.2.as_ref().unwrap().formula, "CF5");
            assert!(!tab.history.can_undo());
        }
    }
}

#[test]
fn inner_curve_is_one_undo_step_and_keeps_chemical_orders() {
    let (mut app, _) = App::new();
    let ids = reshiki::editing::ring(
        &mut app.tab.doc,
        reshiki::document::Point::default(),
        5,
        false,
        0.,
    );
    app.tab.selected = ids[..3].to_vec();
    let original = app.tab.doc.clone();
    let _ = app.inspector_action(Action::RingArc);
    assert_eq!(app.tab.doc.bonds.iter().filter(|b| b.ring_arc).count(), 2);
    assert!(app.tab.history.undo(&mut app.tab.doc));
    assert_eq!(app.tab.doc, original);
    assert!(app.tab.history.redo(&mut app.tab.doc));
    assert_eq!(reshiki::ring_arcs::render(&app.tab.doc).primitives.len(), 1);
}

#[tokio::test]
async fn selected_properties_use_only_the_fragment_without_changing_the_drawing() {
    let (mut app, _) = App::new();
    let result = app
        .engine
        .execute(Request::import_smiles("CCO.CN"))
        .await
        .unwrap();
    app.tab.doc = result.document.unwrap();
    app.tab.analysis = result.analysis;
    let whole = app.tab.analysis.as_ref().unwrap().formula.clone();
    let before = app.tab.doc.clone();
    app.tab.selected = app.tab.doc.atoms[..3].iter().map(|a| a.id).collect();
    calculate(&mut app).await;
    assert_eq!(app.property_analysis().unwrap().formula, "C2H6O");
    assert_eq!(app.property_analysis().unwrap().smiles, "CCO");
    app.tab.selected.pop();
    assert!(
        app.property_analysis().is_none(),
        "Old results must disappear immediately"
    );
    calculate(&mut app).await;
    assert_eq!(app.property_analysis().unwrap().formula, "C2H6");
    app.tab.selected.clear();
    assert_eq!(app.property_analysis().unwrap().formula, whole);
    app.tab.selected = vec![u64::MAX];
    assert!(
        app.property_analysis().is_none(),
        "Artwork selection must not show whole-drawing values"
    );
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    assert_eq!(app.tab.revision, 0);
}

#[tokio::test]
async fn stale_property_results_cannot_replace_a_new_selection_or_document() {
    let (mut app, _) = App::new();
    let result = app
        .engine
        .execute(Request::import_smiles("CCO"))
        .await
        .unwrap();
    app.tab.doc = result.document.unwrap();
    let analysis = result.analysis.unwrap();
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    let old = app.property_key().unwrap();
    let _ = app.inspector_action(Action::RefreshProperties);
    app.tab.selected = vec![app.tab.doc.atoms[2].id];
    let _ = app.inspector_action(Action::PropertiesCalculated(
        old,
        Box::new(Ok(analysis.clone())),
    ));
    assert!(app.tab.inspector_ui.pending.is_none());
    assert!(app.property_analysis().is_none());
    let old = app.property_key().unwrap();
    let _ = app.inspector_action(Action::RefreshProperties);
    app.tab.file_epoch += 1;
    let _ = app.inspector_action(Action::PropertiesCalculated(old, Box::new(Ok(analysis))));
    assert!(app.property_analysis().is_none());
    assert!(app.tab.inspector_ui.pending.is_none());
}

#[test]
fn aromatic_shortcut_keeps_tool_size_and_selected_ring_topology() {
    let (mut app, _) = App::new();
    for size in 3..=8 {
        let _ = app.update(Message::RingSize(size));
        let _ = app.update(Message::AromaticRing(false));
        let _ = app.update(Message::ToggleAromaticRing);
        assert_eq!(app.ring_size, size);
        assert!(app.aromatic_ring);
        let _ = app.update(Message::ToggleAromaticRing);
        assert_eq!(app.ring_size, size);
        assert!(!app.aromatic_ring);
    }
    app.tab.selected = reshiki::editing::ring(
        &mut app.tab.doc,
        reshiki::document::Point::default(),
        5,
        false,
        5.,
    );
    app.tool = Tool::Select;
    let before = app.tab.doc.clone();
    let _ = app.update(Message::ToggleAromaticRing);
    assert_eq!(app.tab.doc.atoms.len(), 5);
    assert!(app.tab.doc.bonds.iter().all(|b| b.order == 4));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[tokio::test]
async fn aromatic_ion_circle_action_supports_cyclopentadienide_and_tropylium() {
    use super::super::{Job, Request};
    for (size, charge) in [(5, -1), (7, 1)] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.selected = reshiki::editing::ring(
            &mut app.tab.doc,
            reshiki::document::Point::default(),
            size,
            false,
            5.,
        );
        app.tab.doc.atoms[0].charge = charge;
        for (i, bond) in app.tab.doc.bonds.iter_mut().enumerate() {
            bond.order = if i % 2 == 1 { 2 } else { 1 };
        }
        let revision = app.tab.revision;
        let _ = app.update(Message::AromaticDisplay);
        assert!(app.tab.busy);
        let mut request = Request::molecule("aromatic", app.tab.doc.clone());
        request.selected_ids = Some(app.tab.selected.clone());
        let response = app.engine.request(request).await.unwrap();
        let _ = app.update(Message::EngineDone {
            revision,
            kind: Job::AromaticDisplay,
            result: Box::new(Ok(response)),
        });
        assert!(!app.error, "{}", app.status);
        assert_eq!(reshiki::aromatic::circles(&app.tab.doc).len(), 1);
        assert_eq!(
            app.tab.doc.atoms.iter().map(|a| a.label_h).sum::<u32>(),
            u32::from(size)
        );
        let circle = app.tab.doc.clone();
        let _ = app.update(Message::CenterRingCharge);
        assert!(
            app.tab
                .doc
                .atoms
                .iter()
                .all(|a| a.display.center_charge_in_ring)
        );
        assert_eq!(app.tab.doc.atoms[0].charge, charge);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, circle);
    }
}

#[test]
fn tilted_ring_and_centroid_are_atomic_undoable_edits() {
    let (mut app, _) = App::new();
    app.tab.selected = reshiki::editing::ring(
        &mut app.tab.doc,
        reshiki::document::Point::new(100., 100.),
        5,
        false,
        5.,
    );
    let planar = app.tab.doc.clone();
    let ring = app.tab.selected.clone();
    let _ = app.update(Message::Transform(Transform::TiltX(60.)));
    let tilted = app.tab.doc.clone();
    assert!(tilted.atoms.iter().any(|a| a.depth.abs() > 1.));
    assert_eq!(tilted.bonds, planar.bonds);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, planar);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, tilted);
    app.tab.selected = ring;
    let _ = app.update(Message::InspectorAction(Action::Centroid));
    assert_eq!(app.tab.doc.atoms.len(), 6);
    let centroid = app.tab.selected[0];
    assert_eq!(app.tab.doc.atom(centroid).unwrap().centroid.len(), 5);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, tilted);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc.atom(centroid).unwrap().element, "*");
    app.tab.doc.validate().unwrap();
}

#[test]
fn semantic_attachment_creation_is_undoable() -> Result<(), String> {
    for kind in [
        reshiki::attachments::Kind::MultiCenter,
        reshiki::attachments::Kind::Variable,
    ] {
        let (mut app, _) = App::new();
        app.tab.selected = reshiki::editing::ring(
            &mut app.tab.doc,
            reshiki::document::Point::new(100., 100.),
            6,
            true,
            5.,
        );
        let before = app.tab.doc.clone();
        let _ = app.update(Message::InspectorAction(Action::Attachment(kind)));
        let id = *app.tab.selected.first().ok_or("No point selected")?;
        let point = app.tab.doc.atom(id).ok_or("Missing point")?;
        assert_eq!(point.attachment, Some(kind));
        assert_eq!(point.centroid.len(), 6);
        let after = app.tab.doc.clone();
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, after);
        app.tab.doc.validate()?;
    }
    Ok(())
}

#[test]
fn a_selection_opens_at_most_one_section() {
    let (mut app, _) = App::new();
    assert_eq!(app.opened_section(), None);
    let ring = reshiki::editing::ring(
        &mut app.tab.doc,
        reshiki::document::Point::default(),
        6,
        false,
        0.,
    );
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(reshiki::document::Arrow::new(
        arrow,
        reshiki::document::Point::new(80., 0.),
        reshiki::document::Point::new(160., 0.),
        Default::default(),
        Default::default(),
    ));
    assert_eq!(app.opened_section(), Some(Section::Molecule));
    app.tab.selected = ring.iter().copied().chain([arrow]).collect();
    assert!(app.alignment_count() >= 2);
    assert_eq!(app.opened_section(), Some(Section::Molecule));
    app.tab.selected = vec![ring[0]];
    assert_eq!(app.opened_section(), Some(Section::Atoms));
    app.tab.selected = vec![ring[0], ring[2]];
    assert_eq!(app.opened_section(), None);
    app.tab.selected = vec![arrow];
    assert_eq!(app.opened_section(), None);
}

#[test]
fn whole_molecules_open_properties_and_partial_selections_keep_their_section() {
    let (mut app, _) = App::new();
    let first = reshiki::editing::ring(
        &mut app.tab.doc,
        reshiki::document::Point::default(),
        6,
        false,
        42.,
    );
    let second = reshiki::editing::ring(
        &mut app.tab.doc,
        reshiki::document::Point::new(200., 0.),
        6,
        false,
        42.,
    );
    app.tab.selected = first.clone();
    assert_eq!(app.opened_section(), Some(Section::Molecule));
    app.tab.selected = first.iter().chain(&second).copied().collect();
    assert_eq!(app.opened_section(), Some(Section::Molecule));
    app.tab.selected = vec![first[0], first[1]];
    assert_eq!(app.opened_section(), Some(Section::Bonds));
    app.tab.selected = vec![first[0], first[2]];
    assert_eq!(app.opened_section(), None);
    app.tab.selected = vec![first[0]];
    assert_eq!(app.opened_section(), Some(Section::Atoms));
    app.tab.selected = first.iter().copied().chain([second[0]]).collect();
    assert_eq!(app.opened_section(), Some(Section::Bonds));
}

#[tokio::test]
#[ignore = "Opt-in Properties disclosure layout check"]
async fn properties_keeps_partial_bond_selections_expanded() {
    use crate::app::drawing_polish_qa::Ui;
    use reshiki::document::{Arrow, Point};

    let (mut app, _) = App::new();
    let ring = reshiki::editing::ring(&mut app.tab.doc, Point::default(), 6, false, 42.);
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        arrow,
        Point::new(100., 0.),
        Point::new(160., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut ui = Ui::new(iced::Size::new(1280., 820.), false).await;
    for (selection, folded) in [
        (ring[..3].to_vec(), false),
        (ring.clone(), true),
        (ring[..3].iter().copied().chain([arrow]).collect(), true),
    ] {
        app.set_selection(selection);
        let snapshot = ui.semantics(&app);
        let disclosure = |id| {
            snapshot
                .nodes
                .iter()
                .find(|node| node.id == id)
                .map(|node| node.expanded.unwrap())
        };
        assert_eq!(
            disclosure("inspector-section-AtomsAndBonds"),
            folded.then_some(false),
            "{:?}",
            app.tab.selected,
        );
        assert_eq!(
            disclosure("inspector-section-Bonds"),
            (!folded).then_some(true),
            "{:?}",
            app.tab.selected,
        );
    }
}

#[test]
fn a_view_finds_the_opened_section_once() {
    let (mut app, _) = App::new();
    let ring = reshiki::editing::ring(
        &mut app.tab.doc,
        reshiki::document::Point::default(),
        6,
        false,
        42.,
    );
    for selected in [vec![], ring.clone(), vec![ring[0], ring[1]]] {
        app.tab.selected = selected;
        OPENED_SECTIONS.set(0);
        drop(app.view());
        assert_eq!(OPENED_SECTIONS.get(), 1, "{:?}", app.tab.selected);
    }
}

#[test]
fn attachment_composition_is_counted_once_per_drawing_and_selection() {
    use reshiki::document::Point;
    let (mut app, _) = App::new();
    let ring = reshiki::editing::ring(&mut app.tab.doc, Point::default(), 6, false, 42.);
    let other = reshiki::editing::ring(&mut app.tab.doc, Point::new(300., 0.), 5, false, 42.);
    let point = reshiki::attachments::add(
        &mut app.tab.doc,
        &ring,
        reshiki::attachments::Kind::MultiCenter,
    )
    .unwrap();
    let counted = |app: &App| {
        drop(app.view());
        let cache = app.tab.inspector_ui.composition.borrow();
        (cache.calculations, cache.shown.clone().map(|shown| shown.2))
    };
    assert_eq!(
        counted(&app),
        (0, None),
        "idle Properties does not analyze the drawing"
    );
    let _ = app.show_molecular_properties();
    assert_eq!(counted(&app), (1, Some(11)));
    assert_eq!(
        counted(&app),
        (1, Some(11)),
        "an unchanged view counts again"
    );
    app.set_selection(ring.iter().copied().chain([point]).collect());
    assert!(!app.requested_molecular_properties());
    assert_eq!(counted(&app), (2, Some(6)));
    assert_eq!(counted(&app), (2, Some(6)));
    // A selected object that is no atom is part of the scope too.
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(reshiki::document::Arrow::new(
        arrow,
        Point::new(0., 200.),
        Point::new(80., 200.),
        Default::default(),
        Default::default(),
    ));
    app.set_selection(app.tab.selected.iter().copied().chain([arrow]).collect());
    assert_eq!(counted(&app), (3, Some(6)));
    app.set_selection(vec![]);
    assert_eq!(
        counted(&app),
        (3, Some(6)),
        "clearing selection keeps analysis opt-in"
    );
    let before = app.tab.doc.clone();
    app.tab.doc.atoms.retain(|atom| atom.id != other[0]);
    app.tab
        .doc
        .bonds
        .retain(|bond| bond.a != other[0] && bond.b != other[0]);
    app.changed(before);
    assert_eq!(
        counted(&app),
        (3, Some(6)),
        "an idle edit does not analyze the drawing"
    );
    let _ = app.show_molecular_properties();
    assert_eq!(counted(&app), (4, Some(10)), "an edit is counted");
    assert_eq!(counted(&app), (4, Some(10)));
}

#[test]
fn attachment_composition_of_the_drawing_leaves_out_illustrations() {
    use reshiki::{attachments::Kind, document::Point, purpose::Purpose};
    let (mut app, _) = App::new();
    let doc = &mut app.tab.doc;
    let ring = reshiki::editing::ring(doc, Point::default(), 6, false, 42.);
    let point = reshiki::attachments::add(doc, &ring, Kind::MultiCenter).unwrap();
    let picture = reshiki::editing::ring(doc, Point::new(300., 0.), 5, false, 42.);
    let picture_point = reshiki::attachments::add(doc, &picture, Kind::MultiCenter).unwrap();
    let formula = |app: &App, selected: &[u64]| {
        let atoms = app.property_request_key().atoms;
        let (properties, _) = app.molecular_composition(&atoms, selected).unwrap();
        properties.display_formula
    };
    assert_eq!(formula(&app, &[]), "C₁₁H₂₂");

    let mut illustrated = picture.clone();
    illustrated.push(picture_point);
    reshiki::purpose::set(&mut app.tab.doc, &illustrated, Purpose::Illustration);
    app.tab.revision += 1;
    let before = app.tab.doc.clone();
    assert_eq!(formula(&app, &[]), "C₆H₁₂");
    // The status and the panel agree.
    let _ = app.show_molecular_properties();
    assert!(app.status.contains("C₆H₁₂"), "{}", app.status);
    assert!(app.requested_molecular_properties(), "the card is shown");
    drop(app.view());
    let shown = app.tab.inspector_ui.composition.borrow().shown.clone();
    let (panel, _, atoms) = shown.unwrap();
    assert_eq!((panel.as_str(), atoms), ("C₆H₁₂", 6));
    assert_eq!(app.tab.doc, before);
    assert!(app.tab.doc.atom(point).is_some());

    // Nor does a picture with bonds from crystal distances block the card.
    let distances = |app: &mut App, derived| {
        for bond in &mut app.tab.doc.bonds {
            bond.distance_derived = derived && picture.contains(&bond.a);
        }
        app.tab.revision += 1;
    };
    distances(&mut app, true);
    let _ = app.show_molecular_properties();
    assert!(app.status.contains("C₆H₁₂"), "{}", app.status);
    app.tab.inspector_ui.composition.take();
    drop(app.view());
    let shown = app.tab.inspector_ui.composition.borrow().shown.clone();
    assert_eq!(shown.expect("the card's formula").0, "C₆H₁₂");
    distances(&mut app, false);

    // Choosing the picture itself still counts it, as without attachments.
    app.set_selection(illustrated.clone());
    assert_eq!(formula(&app, &illustrated), "C₅H₁₀");
    assert!(app.special_molecular_scope());

    // With only the picture's attachment left, the drawing is an ordinary one.
    app.set_selection(vec![]);
    app.tab.doc.atoms.retain(|atom| atom.id != point);
    app.tab.revision += 1;
    app.tab.busy = false;
    app.tab.analysis = None;
    let _ = app.show_molecular_properties();
    assert!(app.status.contains("C₆H₁₂"), "{}", app.status);
    assert!(!app.special_molecular_scope());
    assert_eq!(
        app.next_property_request(),
        Some(app.whole_property_key()),
        "the panel calculates the full properties"
    );
    app.set_selection(illustrated);
    assert!(app.special_molecular_scope());

    // Without any chemistry the summary does not count the picture instead.
    app.set_selection(vec![]);
    reshiki::purpose::set(&mut app.tab.doc, &ring, Purpose::Illustration);
    distances(&mut app, true);
    assert_eq!(app.property_summary(), "Whole drawing");
}

#[test]
fn selection_outside_an_attachment_uses_ordinary_properties() {
    use reshiki::{attachments::Kind, document::Point, purpose::Purpose};

    let (mut app, _) = App::new();
    let doc = &mut app.tab.doc;
    let atom = doc.add_atom("N", Point::default());
    let ring = reshiki::editing::ring(doc, Point::new(300., 0.), 5, false, 42.);
    let point = reshiki::attachments::add(doc, &ring, Kind::MultiCenter).unwrap();

    for purpose in [Purpose::Illustration, Purpose::Chemistry] {
        reshiki::purpose::set(&mut app.tab.doc, &ring, purpose);
        app.tab.revision += 1;
        app.tab.busy = false;
        app.tab.analysis = None;
        app.inspector_open = true;
        app.inspector_tab = InspectorTab::Properties;
        app.appearance.drawing_focus = false;

        // Selecting an unrelated atom stays outside attachment scope and
        // skips whole-drawing background work when a chemical attachment exists.
        app.set_selection(vec![atom]);
        assert!(!app.attachments_in_scope(&app.tab.selected));
        assert!(!app.special_molecular_scope());
        assert_eq!(
            app.next_property_request(),
            Some(if purpose.is_chemical() {
                app.property_request_key()
            } else {
                app.whole_property_key()
            })
        );

        // Selecting the centroid or all of its target members stays in attachment scope.
        for selection in [vec![point], ring.clone()] {
            app.set_selection(selection);
            assert!(app.attachments_in_scope(&app.tab.selected));
            assert!(app.special_molecular_scope());
            assert!(app.next_property_request().is_none());
        }

        // Whole drawing only enters attachment scope when the attachment is chemical.
        app.set_selection(vec![]);
        assert_eq!(app.attachments_in_scope(&[]), purpose.is_chemical());
        assert_eq!(app.special_molecular_scope(), purpose.is_chemical());
    }
}

#[test]
fn selected_2d_crystal_opens_structure() {
    use reshiki::models3d::Display;
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::crystal::read(
        "cif",
        include_str!("../../../tests/fixtures/crystal/nacl.cif"),
    )
    .unwrap()
    .0;
    assert_eq!(app.opened_section(), Some(Section::Molecule));
    app.tab.doc.models[0].display = Display::TwoD;
    for selected in [
        vec![app.tab.doc.atoms[0].id],
        app.tab.doc.atoms.iter().map(|atom| atom.id).collect(),
    ] {
        app.tab.selected = selected;
        assert_eq!(app.opened_section(), Some(Section::Structure));
    }
    for display in [Display::ThreeD, Display::Both] {
        app.tab.doc.models[0].display = display;
        assert_ne!(app.opened_section(), Some(Section::Structure));
    }
    app.tab.doc.models[0].display = Display::TwoD;
    let ordinary = app.tab.doc.add_atom("N", Default::default());
    app.tab.selected = vec![ordinary];
    assert_eq!(app.opened_section(), Some(Section::Atoms));
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    app.tab.doc.models[0].cell = None;
    assert_eq!(app.opened_section(), Some(Section::Atoms));
}

#[tokio::test]
#[ignore = "Opt-in real renderer crystal Structure section order regression"]
async fn selected_2d_crystal_puts_structure_before_molecular_properties() -> Result<(), String> {
    use iced::advanced::{renderer::Headless, widget::operation};
    use reshiki::models3d::Display;
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .ok_or("No renderer")?;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read(
        "cif",
        include_str!("../../../tests/fixtures/crystal/nacl.cif"),
    )
    .unwrap()
    .0;
    let crystal = app.tab.doc.atoms[0].id;
    let ordinary = app.tab.doc.add_atom("N", Default::default());
    let size = iced::Size::new(300., 2400.);
    for (selected, display, first) in [
        (crystal, Display::TwoD, "inspector-section-Structure"),
        (ordinary, Display::TwoD, "inspector-section-Molecule"),
        (crystal, Display::ThreeD, "inspector-section-Molecule"),
        (crystal, Display::Both, "inspector-section-Molecule"),
    ] {
        app.tab.selected = vec![selected];
        app.tab.doc.models[0].display = display;
        let mut ui = iced_runtime::UserInterface::build(
            app.ordinary_properties_panel(),
            size,
            iced_runtime::user_interface::Cache::new(),
            &mut renderer,
        );
        let mut collect = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        let nodes = &collect.snapshot().nodes;
        assert_eq!(
            nodes
                .iter()
                .find(|node| node.id.starts_with("inspector-section-"))
                .unwrap()
                .id,
            first,
        );
        assert_eq!(
            nodes
                .iter()
                .filter(|node| node.id == "inspector-section-Structure")
                .count(),
            1
        );
        if selected == crystal && display == Display::TwoD {
            assert!(nodes.iter().any(|node| node.id == "structure-repeat-a-2"));
            assert!(nodes.iter().any(|node| node.id == "structure-look-a"));
            assert!(!nodes.iter().any(|node| node.id == "model-controls-open"));
            assert_eq!(
                nodes
                    .iter()
                    .find(|node| node.id == "inspector-section-Molecule")
                    .unwrap()
                    .expanded,
                Some(false)
            );
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "Opt-in real renderer panel section order regression"]
async fn wrapped_panel_shows_its_title_fill_and_shadow_before_molecular_properties()
-> Result<(), String> {
    use iced::advanced::{renderer::Headless, widget::operation};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .ok_or("No renderer")?;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let a = app.tab.doc.add_atom("C", Default::default());
    let b = app
        .tab
        .doc
        .add_atom("O", reshiki::document::Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.selected = vec![a, b];
    let _ = app.update(Message::Figure(crate::app::figure_panels::Action::Wrap));
    assert!(!app.error, "{}", app.status);
    let size = iced::Size::new(300., 2400.);
    let mut ui = iced_runtime::UserInterface::build(
        app.ordinary_properties_panel(),
        size,
        iced_runtime::user_interface::Cache::new(),
        &mut renderer,
    );
    let mut collect = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
    ui.operate(&renderer, &mut operation::black_box(&mut collect));
    let nodes = &collect.snapshot().nodes;
    let at = |id: &str| nodes.iter().position(|node| node.id == id);
    let title = at("panel-title-0").ok_or("no panel title")?;
    let molecule = at("inspector-section-Molecule").ok_or("no molecular section")?;
    assert!(title < molecule, "the panel title comes first");
    Ok(())
}

#[test]
fn focused_model_controls_override_only_the_explicit_model_section_preference() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let (doc, ids, _) = crate::canvas::tilt::shown(reshiki::models3d::Display::ThreeD);
    app.tab.doc = doc;
    app.tab.selected = ids.to_vec();
    app.tab
        .inspector_ui
        .update(Action::Section(Section::Bonds, true));
    app.tab
        .inspector_ui
        .update(Action::Section(Section::Model3d, false));
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    assert!(app.selected_visible_model());
    let _ = app.update(Message::InspectorAction(Action::ModelControls(true)));
    assert!(app.tab.inspector_ui.model_controls);
    assert_eq!(app.tab.inspector_ui.expanded(Section::Model3d), Some(true));
    assert_eq!(app.tab.inspector_ui.expanded(Section::Bonds), Some(true));
    let _ = app.properties_panel();
    let _ = app.update(Message::InspectorAction(Action::ModelControls(false)));
    assert!(!app.tab.inspector_ui.model_controls);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.tab.history.can_undo());
    app.tab.doc.models[0].display = reshiki::models3d::Display::TwoD;
    let _ = app.update(Message::InspectorAction(Action::ModelControls(true)));
    assert!(!app.tab.inspector_ui.model_controls);
    assert!(!app.selected_visible_model());
}

#[test]
fn inspector_preferences_preserve_drawing_selection_and_history() {
    let (mut app, _) = App::new();
    let a = app.tab.doc.add_atom("C", Default::default());
    let b = app
        .tab
        .doc
        .add_atom("N", reshiki::document::Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.selected = vec![a, b];
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    for action in [
        Action::Section(Section::Atoms, true),
        Action::Section(Section::Transform, true),
        Action::Figure(FigureFormat::Png),
        Action::Chemical(ChemicalFormat::Cdxml),
    ] {
        let _ = app.update(Message::InspectorAction(action));
    }
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.selected, [a, b]);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.tab.history.can_undo());
    assert_eq!(app.tab.inspector_ui.figure, FigureFormat::Png);
    assert_eq!(app.tab.inspector_ui.chemical, ChemicalFormat::Cdxml);
    let _ = app.properties_panel();
    let _ = app.export_panel();
}

#[test]
fn figure_menu_lists_vector_formats_before_raster_and_closes_after_a_choice() {
    let kinds: Vec<_> = FigureFormat::ALL.iter().map(|f| f.kind()).collect();
    assert_eq!(kinds.first(), Some(&"Vector"));
    assert_eq!(
        kinds.iter().position(|k| *k == "Raster"),
        Some(kinds.len() - 1)
    );
    let (mut app, _) = App::new();
    let _ = app.update(Message::InspectorAction(Action::FigureMenu(true)));
    assert!(app.tab.inspector_ui.figure_menu);
    let _ = app.export_panel();
    for format in [FigureFormat::Svg, FigureFormat::SvgOffice] {
        let _ = app.update(Message::InspectorAction(Action::FigureMenu(true)));
        let _ = app.update(Message::InspectorAction(Action::Figure(format)));
        assert!(!app.tab.inspector_ui.figure_menu);
        assert_eq!(app.tab.inspector_ui.figure, format);
    }
    // Leaving the tab by shortcut must not leave it open behind the tab.
    let _ = app.update(Message::InspectorAction(Action::FigureMenu(true)));
    let _ = app.update(Message::Inspector(InspectorTab::Import));
    assert!(!app.tab.inspector_ui.figure_menu);
}

#[tokio::test]
#[ignore = "Opt-in real renderer accessibility label regression"]
async fn figure_export_buttons_publish_readable_labels() -> Result<(), String> {
    use iced::advanced::{renderer::Headless, widget::operation};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .ok_or("No renderer")?;
    let (mut app, _) = App::new();
    for (format, label) in [
        (FigureFormat::Svg, "Export SVG figure"),
        (FigureFormat::SvgOffice, "Export SVG for Office figure"),
    ] {
        let _ = app.update(Message::InspectorAction(Action::Figure(format)));
        let size = iced::Size::new(520., 720.);
        let mut ui = iced_runtime::UserInterface::build(
            app.export_panel(),
            size,
            iced_runtime::user_interface::Cache::new(),
            &mut renderer,
        );
        let mut collect = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        let export = collect
            .snapshot()
            .nodes
            .iter()
            .find(|node| node.id == "export-figure")
            .unwrap();
        assert_eq!(export.name, label);
    }
    Ok(())
}

#[test]
fn abbreviation_member_selection_analyzes_the_whole_abbreviation_without_labels() {
    use reshiki::document::Point;
    let (mut app, _) = App::new();
    app.tab.doc = Document::default();
    let member = app.tab.doc.add_atom("C", Point::default());
    let anchor = app.tab.doc.add_atom("O", Point::new(42., 0.));
    let outside = app.tab.doc.add_atom("C", Point::new(84., 0.));
    app.tab.doc.add_bond(member, anchor, 1, "plain");
    app.tab.doc.add_bond(anchor, outside, 1, "plain");
    app.tab
        .doc
        .contract(&[anchor, member], "OMe", "MeO")
        .unwrap();
    for atom in &mut app.tab.doc.atoms {
        atom.cip_label = Some("R".into());
    }
    for bond in &mut app.tab.doc.bonds {
        bond.cip_label = Some("E".into());
    }
    let before = app.tab.doc.clone();
    app.tab.selected = vec![member];
    let key = app.property_request_key();
    assert_eq!(key.atoms, [member, anchor], "Expanded, in document order");
    let part = app.property_document(&key);
    assert_eq!(
        part.atoms.iter().map(|a| a.id).collect::<Vec<_>>(),
        [member, anchor]
    );
    assert!(part.atoms.iter().all(|a| a.cip_label.is_none()));
    assert!(part.bonds.iter().all(|b| b.cip_label.is_none()));
    assert_eq!(part.bonds.len(), 1);
    assert_eq!(app.tab.doc, before);
}

/// #766: the Stereo groups section assigns only the selected stereocentres,
/// reserves new numbers across the drawing, and records one Undo step per change.
#[test]
fn stereo_groups_assign_selected_centres_with_undo() {
    use reshiki::stereo_groups::{Kind, StereoGroup};
    let (mut app, _) = App::new();
    let doc = &mut app.tab.doc;
    let centre = doc.add_atom("C", reshiki::document::Point::new(0., 0.));
    let plain = doc.add_atom("C", reshiki::document::Point::new(42., 0.));
    let other = doc.add_atom("C", reshiki::document::Point::new(300., 0.));
    doc.add_bond(centre, plain, 1, "plain");
    let and = |number| StereoGroup {
        kind: Kind::And,
        number,
    };
    doc.atom_mut(other).unwrap().stereo_group = Some(and(1));
    let groups =
        |app: &App| [centre, plain, other].map(|id| app.tab.doc.atom(id).unwrap().stereo_group);
    // These bare carbons are no real stereocentres, so each edit's label
    // refresh clears their descriptors; give them back before the next one.
    let centres = |app: &mut App| {
        for id in [centre, other] {
            app.tab.doc.atom_mut(id).unwrap().cip_label = Some("R".into());
        }
    };
    centres(&mut app);
    app.tab.selected = vec![centre, plain];
    let new = GroupChoice::New(reshiki::stereo_groups::next(&app.tab.doc, Kind::And));
    assert_eq!(new, GroupChoice::New(and(2)));
    let _ = app.update(Message::InspectorAction(Action::StereoGroup(new)));
    assert_eq!(groups(&app), [Some(and(2)), None, Some(and(1))]);
    centres(&mut app);
    let _ = app.update(Message::InspectorAction(Action::StereoGroup(
        GroupChoice::Absolute,
    )));
    assert_eq!(groups(&app), [None, None, Some(and(1))]);
    let _ = app.update(Message::Undo);
    assert_eq!(groups(&app), [Some(and(2)), None, Some(and(1))]);
    centres(&mut app);
    app.tab.selected = vec![other];
    let _ = app.update(Message::InspectorAction(Action::StereoGroup(
        GroupChoice::Absolute,
    )));
    let _ = app.update(Message::InspectorAction(Action::RenumberStereoGroups));
    assert_eq!(groups(&app), [Some(and(1)), None, None]);
    let _ = app.update(Message::Undo);
    assert_eq!(groups(&app), [Some(and(2)), None, None]);
    app.tab.doc.validate().unwrap();
}

#[test]
fn stereo_group_renumber_preserves_shared_groups_across_molecules() {
    use reshiki::stereo_groups::{Kind, StereoGroup};
    let (mut app, _) = App::new();
    let groups = [
        StereoGroup {
            kind: Kind::And,
            number: 4,
        },
        StereoGroup {
            kind: Kind::And,
            number: 4,
        },
        StereoGroup {
            kind: Kind::And,
            number: 8,
        },
        StereoGroup {
            kind: Kind::Or,
            number: 4,
        },
    ];
    let ids = groups.map(|group| {
        let id = app.tab.doc.add_atom("C", Default::default());
        app.tab.doc.atom_mut(id).unwrap().stereo_group = Some(group);
        id
    });
    app.tab.selected = vec![ids[0]];
    let before = app.tab.doc.clone();
    let _ = app.update(Message::InspectorAction(Action::RenumberStereoGroups));
    assert_eq!(
        ids.map(|id| app.tab.doc.atom(id).unwrap().stereo_group),
        [
            Some(StereoGroup {
                kind: Kind::And,
                number: 1
            }),
            Some(StereoGroup {
                kind: Kind::And,
                number: 1
            }),
            Some(StereoGroup {
                kind: Kind::And,
                number: 2
            }),
            Some(StereoGroup {
                kind: Kind::Or,
                number: 1
            }),
        ],
    );
    let after = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);
    app.tab.doc.validate().unwrap();
}

#[test]
fn export_notice_uses_cached_findings_and_review_does_not_check_again() {
    use reshiki::chemistry::stereo_lint::{Kind, Note};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let a = app.tab.doc.add_atom("C", Default::default());
    assert_eq!(app.export_findings_summary(), None);
    app.tab.stereo_notes.push(Note {
        kind: Kind::Undefined,
        atoms: vec![a],
        bonds: vec![],
        message: "1 undefined stereocenter (C1)".into(),
    });
    assert_eq!(
        app.export_findings_summary().as_deref(),
        Some("1 undefined stereocenter")
    );
    let drawing = app.tab.doc.clone();
    let notes = app.tab.stereo_notes.clone();
    let _ = app.update(Message::Inspector(InspectorTab::Export));
    let _ = app.export_panel();
    assert_eq!(app.tab.stereo_notes, notes);
    let _ = app.update(Message::Stereo(super::super::stereo::Action::Results(true)));
    assert!(app.check_results);
    assert!(!app.tab.busy);
    assert_eq!(app.tab.doc, drawing);
    assert!(!app.tab.history.can_undo());
    let before = app.tab.doc.clone();
    app.tab
        .doc
        .add_atom("O", reshiki::document::Point::new(100., 0.));
    app.changed(before);
    assert_eq!(app.export_findings_summary(), None);
}

#[tokio::test]
#[ignore = "Opt-in destination Export layout and action wiring"]
async fn export_destinations_are_visible_without_opening_sections_and_keep_their_routes() {
    use iced::advanced::{renderer::Headless, widget::operation};
    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::default(), iced::Pixels(16.), None)
            .await
            .unwrap();
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc.add_atom("O", Default::default());
    let size = iced::Size::new(296., 700.);
    let mut ui = iced_runtime::UserInterface::build(
        app.export_panel(),
        size,
        iced_runtime::user_interface::Cache::new(),
        &mut renderer,
    );
    let mut collect = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
    ui.operate(&renderer, &mut operation::black_box(&mut collect));
    let nodes = &collect.snapshot().nodes;
    for id in [
        "export-copy-office",
        "export-publication-copy",
        "export-figure-format",
        "export-figure",
        "export-chemical-format",
        "export-copy-chemical",
        "export-chemical",
        "export-pages",
    ] {
        let node = nodes
            .iter()
            .find(|node| node.id == id)
            .unwrap_or_else(|| panic!("Missing {id}"));
        assert!(
            node.bounds.width > 0. && node.bounds.height > 0.,
            "{id}: {:?}",
            node.bounds
        );
        assert!(
            node.bounds.x >= 0. && node.bounds.x + node.bounds.width <= size.width + 0.1,
            "{id}: {:?}",
            node.bounds
        );
        assert!(
            node.bounds.y + node.bounds.height < 330.,
            "Destination below the options: {id}"
        );
    }
    assert!(
        !nodes
            .iter()
            .any(|node| node.id == "export-copy-image" || node.name.contains("Save as"))
    );
    let activate = |ui: &mut iced_runtime::UserInterface<'_, _, _, _>, id: &str| {
        let mut action = reshiki::accessibility::Activate::<Message>::new(id);
        ui.operate(&renderer, &mut operation::black_box(&mut action));
        action.message().cloned()
    };
    if reshiki::clipboard::available() {
        assert!(matches!(
            activate(&mut ui, "export-copy-office"),
            Some(Message::CopyForOffice)
        ));
        assert!(matches!(
            activate(&mut ui, "export-publication-copy"),
            Some(Message::InspectorAction(Action::PublicationCopy))
        ));
    }
    assert!(matches!(
        activate(&mut ui, "export-figure"),
        Some(Message::ExportFigure("pdf", true))
    ));
    assert!(matches!(
        activate(&mut ui, "export-copy-chemical"),
        Some(Message::CopyAs(reshiki::clipboard::CopyFormat::Mol))
    ));
    assert!(matches!(
        activate(&mut ui, "export-chemical"),
        Some(Message::Export("mol"))
    ));
    assert!(matches!(
        activate(&mut ui, "export-pages"),
        Some(Message::Pages(super::super::pages::Action::Show))
    ));
    drop(ui);
    for (format, expected) in [
        (ChemicalFormat::Mol, reshiki::clipboard::CopyFormat::Mol),
        (
            ChemicalFormat::Smiles,
            reshiki::clipboard::CopyFormat::Smiles,
        ),
        (
            ChemicalFormat::Smarts,
            reshiki::clipboard::CopyFormat::Smarts,
        ),
        (ChemicalFormat::Inchi, reshiki::clipboard::CopyFormat::Inchi),
        (ChemicalFormat::Cdxml, reshiki::clipboard::CopyFormat::Cdxml),
    ] {
        app.tab.inspector_ui.update(Action::Chemical(format));
        let mut ui = iced_runtime::UserInterface::build(
            app.export_panel(),
            size,
            iced_runtime::user_interface::Cache::new(),
            &mut renderer,
        );
        let mut copy = reshiki::accessibility::Activate::<Message>::new("export-copy-chemical");
        ui.operate(&renderer, &mut operation::black_box(&mut copy));
        assert!(matches!(copy.message(), Some(Message::CopyAs(actual)) if *actual == expected));
        let mut file = reshiki::accessibility::Activate::<Message>::new("export-chemical");
        ui.operate(&renderer, &mut operation::black_box(&mut file));
        assert!(
            matches!(file.message(), Some(Message::Export(actual)) if *actual == format.code())
        );
    }
}

#[test]
fn the_export_tab_offers_cdx_and_follows_the_chemdraw_format_setting() {
    use super::super::settings_page::Action as Settings;
    let (mut app, _) = App::new();
    assert_eq!(
        ChemicalFormat::ordered(ChemDrawFormat::Cdxml).map(ChemicalFormat::code),
        ["mol", "smiles", "smarts", "inchi", "cdxml", "cdx"]
    );
    assert_eq!(
        ChemicalFormat::ordered(ChemDrawFormat::Cdx).map(ChemicalFormat::code),
        ["mol", "smiles", "smarts", "inchi", "cdx", "cdxml"]
    );
    // A structure format stays when the setting changes.
    let _ = app.update(Message::Settings(Settings::ChemDrawFormat(
        ChemDrawFormat::Cdx,
    )));
    assert_eq!(app.appearance.chemdraw_format, ChemDrawFormat::Cdx);
    assert_eq!(app.tab.inspector_ui.chemical, ChemicalFormat::Mol);
    // A ChemDraw choice follows it; one export can still pick the other.
    let _ = app.update(Message::InspectorAction(Action::Chemical(
        ChemicalFormat::Cdxml,
    )));
    assert_eq!(app.tab.inspector_ui.chemical, ChemicalFormat::Cdxml);
    let _ = app.update(Message::Settings(Settings::ChemDrawFormat(
        ChemDrawFormat::Cdx,
    )));
    assert_eq!(app.tab.inspector_ui.chemical, ChemicalFormat::Cdx);
    assert_eq!(
        ChemicalFormat::Cdx.copy_format(),
        reshiki::clipboard::CopyFormat::Cdx
    );
    // Restore defaults takes the Export choice back to CDXML too.
    let _ = app.update(Message::Settings(Settings::Restore(
        super::super::settings_page::Section::CopyExport,
    )));
    assert_eq!(app.appearance.chemdraw_format, ChemDrawFormat::Cdxml);
    assert_eq!(app.tab.inspector_ui.chemical, ChemicalFormat::Cdxml);
    // Picking the other format serves one export, then the setting's returns.
    let _ = app.update(Message::InspectorAction(Action::Chemical(
        ChemicalFormat::Cdx,
    )));
    // A canceled export or another format's file, such as MOL from the
    // palette, keeps it; the written CDX file ends it.
    let saved = |name: &str| super::super::figure_export::Saved {
        path: name.into(),
        details: Vec::new(),
        recent: None,
    };
    let _ = app.update(Message::Export("cdx"));
    app.structure_exported(Ok(None));
    app.structure_exported(Ok(Some(saved("structure.mol"))));
    assert_eq!(app.tab.inspector_ui.chemical, ChemicalFormat::Cdx);
    app.structure_exported(Ok(Some(saved("structure.cdx"))));
    assert_eq!(app.tab.inspector_ui.chemical, ChemicalFormat::Cdxml);
    let _ = app.export_panel();
}
