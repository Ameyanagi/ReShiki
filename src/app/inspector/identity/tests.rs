use super::*;
use iced::futures::StreamExt;

async fn ethanol() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.inspector_open = true;
    app.inspector_tab = InspectorTab::Properties;
    app.engine = reshiki::engine::LocalEngine::in_process();
    app.tab.doc = Document::from_json(include_bytes!(
        "../../../../tests/fixtures/chemical-naming-rust/ethanol-rust-native.rsk"
    ))
    .unwrap();
    app.tab.analysis = app
        .engine
        .execute(Request::molecule("analyze", app.tab.doc.clone()))
        .await
        .unwrap()
        .analysis;
    app
}

fn generated(app: &mut App) {
    let mut record = super::super::super::naming::test_support::record("CCO");
    record.synonyms = reshiki::naming::aliases_for_smiles("CCO").unwrap();
    super::super::super::naming::test_support::generated(app, record);
}

#[tokio::test]
async fn identity_copy_uses_displayed_analysis_and_full_identifiers_without_editing() {
    let mut app = ethanol().await;
    let drawing = app.tab.doc.clone();
    let selection = app.tab.selected.clone();
    let expected = [
        (IdentityField::Formula, "C₂H₆O".to_owned()),
        (IdentityField::Weight, "46.069 g/mol".to_owned()),
        (
            IdentityField::Smiles,
            app.tab.analysis.as_ref().unwrap().smiles.clone(),
        ),
        (
            IdentityField::Inchi,
            app.tab.analysis.as_ref().unwrap().inchi.clone(),
        ),
        (
            IdentityField::InchiKey,
            app.tab.analysis.as_ref().unwrap().inchikey.clone(),
        ),
        (
            IdentityField::Analysis,
            "Anal. Calcd for C2H6O: C, 52.14; H, 13.13.".to_owned(),
        ),
    ];
    for (field, expected) in expected {
        assert!(!expected.is_empty());
        let expected_write = expected.clone();
        let mut effects = iced_runtime::task::into_stream(app.copy_identity_with(
            field,
            move |contents| async move {
                assert_eq!(contents, expected_write);
                Ok(())
            },
        ))
        .unwrap();
        assert_eq!(app.status, format!("Copying {}…", field.label()));
        let Some(iced_runtime::Action::Output(message)) = effects.next().await else {
            panic!("Missing copy acknowledgement");
        };
        let _ = app.update(message);
        assert!(effects.next().await.is_none());
        assert_eq!(app.status, format!("{} copied", field.label()));
        assert_eq!(app.tab.doc, drawing);
        assert_eq!(app.tab.selected, selection);
        assert!(!app.tab.history.can_undo());
    }
    app.appearance.two_decimal_weight = true;
    assert_eq!(
        app.identity_text(IdentityField::Weight).as_deref(),
        Some("46.07 g/mol")
    );
    app.copy_as_busy = true;
    assert_eq!(app.copy_identity(IdentityField::InchiKey).units(), 0);
    assert_eq!(app.status, "A clipboard operation is already in progress");
}

#[tokio::test]
async fn naming_is_on_demand_and_record_is_limited_to_its_current_complete_scope() {
    let mut app = ethanol().await;
    let before = app.tab.doc.clone();
    for _ in 0..5 {
        let _ = app.molecular_section(Some(Section::Molecule));
        assert!(app.identity_target().is_some());
    }
    assert_eq!(app.tab.inspector_ui.identity_scope.borrow().calculations, 1);
    assert!(app.identity_naming_idle());
    assert!(app.identity_names().is_none());
    assert!(app.identity_caption_action().is_none());
    assert!(app.inspector_action(Action::NameIdentity).units() > 0);
    assert!(!app.identity_naming_idle());
    generated(&mut app);
    let names = app.identity_names().unwrap();
    assert_eq!(names.primary, "ethanol");
    assert_eq!(names.systematic.as_deref(), Some("ethan-1-ol"));
    assert!(app.identity_caption_action().is_some());
    assert_eq!(
        app.tab.doc, before,
        "Naming alone does not place text or create Undo"
    );
    assert!(!app.tab.history.can_undo());
    app.tab.revision += 1;
    assert!(
        app.identity_names().is_some(),
        "An unchanged chemical identity survives layout/caption revisions"
    );
    let before = app.tab.doc.clone();
    app.tab
        .doc
        .atom_mut(app.tab.doc.atoms[0].id)
        .unwrap()
        .element = "N".into();
    app.changed(before);
    assert!(app.identity_names().is_none());
    assert!(app.identity_caption_action().is_none());
    assert_eq!(app.copy_identity(IdentityField::Name).units(), 0);
}

#[tokio::test]
async fn selected_fragment_keeps_its_analysis_but_cannot_name_or_caption_the_whole_molecule() {
    let mut app = ethanol().await;
    generated(&mut app);
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    let key = app.property_request_key();
    let result = app
        .engine
        .execute(Request::molecule("analyze", app.property_document(&key)))
        .await
        .unwrap()
        .analysis
        .unwrap();
    let formula = app.shown_formula(&result.display_formula);
    let inchi = result.inchi.clone();
    app.tab.inspector_ui.properties = Some((key, Ok(result), None));
    assert_ne!(formula, "C₂H₆O");
    assert_eq!(app.identity_text(IdentityField::Formula), Some(formula));
    assert_eq!(app.identity_text(IdentityField::Inchi), Some(inchi));
    assert!(app.identity_target().is_none());
    assert!(app.identity_names().is_none());
    assert_eq!(app.name_identity().units(), 0);
    assert_eq!(app.add_identity_name().units(), 0);
    assert!(app.identity_naming_idle());
    assert!(app.tab.doc.annotations.is_empty());
    assert!(!app.tab.history.can_undo());
}

#[tokio::test]
async fn common_name_caption_uses_the_existing_link_and_one_undo() {
    let mut app = ethanol().await;
    generated(&mut app);
    let before = app.tab.doc.clone();
    let _ = app.inspector_action(Action::AddIdentityName);
    assert!(
        app.tab
            .doc
            .annotations
            .iter()
            .any(|a| a.text.contains("ethanol"))
    );
    assert_eq!(app.tab.doc.property_captions.len(), 1);
    assert_eq!(
        app.identity_text(IdentityField::Name).as_deref(),
        Some("ethanol")
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[tokio::test]
async fn restoring_a_saved_name_caption_uses_the_displayed_common_name() {
    for common_alias in [true, false] {
        let mut app = ethanol().await;
        let atoms = app.identity_target().unwrap();
        let canonical = reshiki::naming::selected_identity(&app.tab.doc, &atoms)
            .unwrap()
            .smiles;
        app.show_identity_name(&atoms, "ethan-1-ol", "ethan-1-ol", &canonical);
        app.toggle_property(&atoms, Property::Formula);
        app.toggle_property(&atoms, Property::Name);
        // Restore a valid saved caption that retains its automatic name while
        // other property lines are shown. Ordinary pin toggles may forget it.
        let link = &mut app.tab.doc.property_captions[0];
        link.name = "ethan-1-ol".into();
        link.smiles = canonical;
        app.tab.doc = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
        if common_alias {
            generated(&mut app);
        } else {
            // A newly generated systematic name can differ from a saved one too.
            let mut record = super::super::super::naming::test_support::record("CCO");
            record.title = "ethanol".into();
            record.systematic_name = Some("ethanol".into());
            super::super::super::naming::test_support::generated(&mut app, record);
        }
        let displayed = app.identity_text(IdentityField::Name).unwrap();
        assert_eq!(displayed, "ethanol");
        let before = app.tab.doc.clone();
        let selected = app.tab.selected.clone();
        let frames = app.tab.history.frames();
        let _ = app.inspector_action(Action::AddIdentityName);
        let caption = reshiki::linked_properties::caption(&app.tab.doc, &atoms).unwrap();
        assert_eq!(caption.name_line(), displayed);
        assert_eq!(caption.name, "ethan-1-ol");
        assert!(caption.properties.contains(&Property::Formula));
        assert!(caption.properties.contains(&Property::Name));
        let annotation = app
            .tab
            .doc
            .annotations
            .iter()
            .find(|annotation| Some(annotation.id) == caption.annotation)
            .unwrap();
        assert_eq!(annotation.text.lines().next(), Some(displayed.as_str()));
        assert_eq!(app.tab.doc.property_captions.len(), 1);
        assert_eq!(app.tab.history.frames(), frames + 1);
        assert_eq!(app.tab.selected, selected);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
    }
}

fn butan_2_ol() -> (Document, u64, u64) {
    use reshiki::document::Point;
    let mut doc = Document::default();
    let methyl = doc.add_atom("C", Point::new(0., 0.));
    let center = doc.add_atom("C", Point::new(42., 0.));
    let oxygen = doc.add_atom("O", Point::new(42., 42.));
    let methylene = doc.add_atom("C", Point::new(84., 0.));
    let terminal = doc.add_atom("C", Point::new(126., 0.));
    doc.add_bond(methyl, center, 1, "plain");
    doc.add_bond(center, oxygen, 1, "plain");
    doc.add_bond(center, methylene, 1, "plain");
    doc.add_bond(methylene, terminal, 1, "plain");
    (doc, center, oxygen)
}

#[test]
fn generated_identity_reuses_layout_but_rejects_changed_wavy_stereo_input() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let (doc, center, oxygen) = butan_2_ol();
    app.tab.doc = doc;
    let atoms = app.identity_target().unwrap();
    let original = reshiki::naming::selected_identity(&app.tab.doc, &atoms).unwrap();
    assert!(original.naming_smiles.is_none());
    let mut record = super::super::super::naming::test_support::record("CC(O)CC");
    record.systematic_name = Some("butan-2-ol".into());
    super::super::super::naming::test_support::generated(&mut app, record);
    assert!(app.identity_record(&atoms).is_some());
    let before = app.tab.doc.clone();
    app.tab.doc.translate(&atoms, 30., 20.);
    app.changed(before);
    assert!(app.identity_names().is_some());
    assert!(app.identity_caption_action().is_some());
    let before = app.tab.doc.clone();
    app.tab
        .doc
        .bonds
        .iter_mut()
        .find(|bond| bond.a == center && bond.b == oxygen)
        .unwrap()
        .display = "wavy".into();
    app.changed(before);
    let wavy = reshiki::naming::selected_identity(&app.tab.doc, &atoms).unwrap();
    assert_eq!(original.smiles, wavy.smiles);
    assert_ne!(original.naming_smiles, wavy.naming_smiles);
    assert!(app.identity_names().is_none());
    assert!(app.identity_caption_action().is_none());
    assert_eq!(app.copy_identity(IdentityField::Name).units(), 0);
    let _ = app.update(Message::Undo);
    assert!(app.identity_names().is_some());
    assert!(app.identity_caption_action().is_some());
}

#[tokio::test]
async fn atom_number_edits_reuse_names_and_refresh_only_number_dependent_warnings() {
    use super::super::super::atom_labels::Action as Labels;
    for (preference, marked, recognized) in [
        (false, false, true),
        (true, false, true),
        (true, true, true),
        (true, false, false),
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.appearance.write_unknown_stereo = preference;
        let (doc, center, _) = butan_2_ol();
        app.tab.doc = doc;
        let atoms = app.identity_target().unwrap();
        let mut requested = reshiki::naming::selected_identity(&app.tab.doc, &atoms).unwrap();
        requested.write_unknown_stereo = preference;
        assert_eq!(
            requested.warnings,
            ["C2 has no configuration; the name leaves it unspecified"]
        );
        let provenance = vec![
            "Generated and exactly reconstructed by the naming engine".to_owned(),
            "External reference C2 must keep its original text".to_owned(),
        ];
        let mut record = super::super::super::naming::test_support::record("CC(O)CC");
        let name = if marked {
            "(2Ξ)-butan-2-ol"
        } else {
            "butan-2-ol"
        };
        record.title = name.into();
        record.systematic_name = Some(name.into());
        record.warnings = if !recognized {
            provenance.clone()
        } else if marked {
            vec!["C2 has no configuration; the name marks it as unknown".into()]
        } else {
            requested.warnings.clone()
        };
        if recognized {
            record.warnings.extend(provenance.clone());
        }
        let original_record_warnings = record.warnings.clone();
        super::super::super::naming::test_support::generated(&mut app, record);
        let _ = app.update(Message::Labels(Labels::Seed("41".into())));
        let _ = app.update(Message::Labels(Labels::Number));
        assert_eq!(
            app.tab
                .doc
                .atom(center)
                .unwrap()
                .display
                .number
                .as_ref()
                .unwrap()
                .text,
            "42"
        );
        let mut current = reshiki::naming::selected_identity(&app.tab.doc, &atoms).unwrap();
        current.write_unknown_stereo = preference;
        assert_eq!(requested.smiles, current.smiles);
        assert_eq!(requested.naming_smiles, current.naming_smiles);
        assert_eq!(
            requested.unknown_stereo_smiles,
            current.unknown_stereo_smiles
        );
        assert_eq!(requested.write_unknown_stereo, current.write_unknown_stereo);
        assert_ne!(requested.warnings, current.warnings);
        assert_eq!(
            app.identity_text(IdentityField::Name).as_deref(),
            Some(name)
        );
        assert!(app.identity_caption_action().is_some());
        assert!(app.identity_naming_idle());
        let shown = app.identity_warnings(&atoms);
        let mut expected = if !recognized {
            Vec::new()
        } else if marked {
            vec!["42 has no configuration; the name marks it as unknown".into()]
        } else {
            vec!["42 has no configuration; the name leaves it unspecified".into()]
        };
        expected.extend(provenance);
        assert_eq!(shown, expected);
        assert_eq!(
            app.identity_record(&atoms).unwrap().warnings,
            original_record_warnings
        );
        let mut effects = iced_runtime::task::into_stream(app.copy_identity_with(
            IdentityField::Name,
            move |text| async move {
                assert_eq!(text, name);
                Ok(())
            },
        ))
        .unwrap();
        let Some(iced_runtime::Action::Output(message)) = effects.next().await else {
            panic!("Missing copy acknowledgement");
        };
        let _ = app.update(message);
        assert_eq!(app.status, "Name copied");
        let _ = app.add_identity_name();
        assert_eq!(
            reshiki::linked_properties::caption(&app.tab.doc, &atoms)
                .unwrap()
                .name_line(),
            name
        );
    }
}

#[tokio::test]
async fn custom_name_and_property_pins_keep_the_existing_caption_model() {
    let mut app = ethanol().await;
    let atoms = app.identity_target().unwrap();
    app.rename_molecule(&atoms, "Sample α");
    assert_eq!(
        app.identity_text(IdentityField::Name).as_deref(),
        Some("Sample α")
    );
    assert!(reshiki::linked_properties::shown(
        &app.tab.doc,
        &atoms,
        Property::Name
    ));
    assert!(
        app.identity_caption_action().is_none(),
        "Renaming already shows the linked name"
    );
    app.toggle_property(&atoms, Property::Name);
    assert!(matches!(
        app.identity_caption_action(),
        Some(Message::ToggleProperty(_, Property::Name))
    ));
    let _ = app.add_identity_name();
    assert!(reshiki::linked_properties::shown(
        &app.tab.doc,
        &atoms,
        Property::Name
    ));
    assert!(
        app.identity_caption_action().is_none(),
        "Add never hides a shown name"
    );
    for property in [
        Property::Formula,
        Property::Weight,
        Property::ExactMass,
        Property::LogP,
        Property::Tpsa,
        Property::Analysis,
    ] {
        app.toggle_property(&atoms, property);
        assert!(reshiki::linked_properties::shown(
            &app.tab.doc,
            &atoms,
            property
        ));
    }
    let reopened = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    let caption = reshiki::linked_properties::caption(&reopened, &atoms).unwrap();
    assert_eq!(caption.custom_name, "Sample α");
    assert_eq!(caption.properties.len(), Property::ALL.len());
}

#[tokio::test]
async fn attachment_scope_does_not_offer_cached_ordinary_identifiers_or_names() {
    let mut app = ethanol().await;
    generated(&mut app);
    app.tab
        .doc
        .atom_mut(app.tab.doc.atoms[0].id)
        .unwrap()
        .attachment = Some(reshiki::attachments::Kind::Variable);
    app.tab.revision += 1;
    assert!(app.special_molecular_scope());
    assert!(app.identity_target().is_none());
    assert!(app.identity_text(IdentityField::Inchi).is_none());
    assert!(app.identity_text(IdentityField::Name).is_none());
    assert_eq!(app.name_identity().units(), 0);
    assert_eq!(app.add_identity_name().units(), 0);
    let _ = app.molecular_section(Some(Section::Molecule));
}

#[test]
fn identifier_elision_keeps_full_unicode_graphemes() {
    assert_eq!(one_line("short", 1000., 12.), "short");
    let result = one_line(
        "A🇯🇵BCDEFGH",
        super::super::super::workspace::text_width("A🇯🇵…", 12.),
        12.,
    );
    assert!(result == "A🇯🇵…" || result == "A…");
    assert!(!result.ends_with("🇯…"));
}

#[tokio::test]
#[ignore = "Opt-in headless renderer accessibility check"]
async fn identity_controls_are_accessible_and_descriptors_stay_collapsed() -> Result<(), String> {
    use iced::advanced::{renderer::Headless, widget::operation};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .ok_or("No renderer")?;
    let mut app = ethanol().await;
    let size = iced::Size::new(280., 720.);
    let snapshot = |app: &App, renderer: &mut iced::Renderer| {
        let mut ui = iced_runtime::UserInterface::build(
            container(app.molecular_section(Some(Section::Molecule))).height(Length::Shrink),
            size,
            iced_runtime::user_interface::Cache::new(),
            renderer,
        );
        let mut collect = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
        ui.operate(renderer, &mut operation::black_box(&mut collect));
        collect.snapshot().clone()
    };
    let initial = snapshot(&app, &mut renderer);
    assert!(initial.duplicate_ids.is_empty());
    for field in [
        IdentityField::Formula,
        IdentityField::Weight,
        IdentityField::Smiles,
        IdentityField::Inchi,
        IdentityField::InchiKey,
    ] {
        let node = initial
            .nodes
            .iter()
            .find(|node| node.id == field.id())
            .unwrap();
        assert!(node.enabled);
        assert_eq!(node.value, app.identity_text(field));
    }
    assert!(
        initial
            .nodes
            .iter()
            .any(|node| node.id == "identity-name-it" && node.enabled)
    );
    assert!(
        !initial
            .nodes
            .iter()
            .any(|node| node.id == "identity-add-name")
    );
    assert!(
        initial
            .nodes
            .iter()
            .any(|node| node.id == "inspector-section-Descriptors" && node.expanded == Some(false))
    );
    assert!(!initial.nodes.iter().any(|node| node.id == "molecule-name"));
    generated(&mut app);
    let named = snapshot(&app, &mut renderer);
    assert!(
        named
            .nodes
            .iter()
            .any(|node| node.id == "identity-add-name" && node.enabled)
    );
    for field in [
        IdentityField::Name,
        IdentityField::SystematicName,
        IdentityField::Formula,
        IdentityField::Weight,
        IdentityField::Smiles,
        IdentityField::Inchi,
        IdentityField::InchiKey,
    ] {
        let node = named
            .nodes
            .iter()
            .find(|node| node.id == field.id())
            .unwrap();
        assert!(node.bounds.height >= 30., "{field:?}: {:?}", node.bounds);
        assert!(
            node.visible_bounds
                .is_some_and(|bounds| bounds.height >= 30.)
        );
        assert_eq!(node.value, app.identity_text(field));
        println!("Identity viewport {field:?}: {:?}", node.bounds);
    }
    let _ = app.inspector_action(Action::Section(Section::Descriptors, true));
    let _ = app.inspector_action(Action::Section(Section::NameOptions, true));
    let expanded = snapshot(&app, &mut renderer);
    assert!(expanded.duplicate_ids.is_empty());
    assert!(expanded.nodes.iter().any(|node| node.id == "molecule-name"));
    for property in Property::ALL {
        assert!(
            expanded
                .nodes
                .iter()
                .any(|node| node.id == format!("property-pin-{property:?}"))
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "Opt-in actual row layout and rendered-text check"]
async fn identity_rows_have_visible_text_without_sibling_pins() -> Result<(), String> {
    use iced::advanced::{renderer, renderer::Headless, widget::operation};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .ok_or("No renderer")?;
    let mut app = ethanol().await;
    generated(&mut app);
    let size = iced::Size::new(260., 64.);
    let theme = iced::Theme::Light;
    for field in [
        IdentityField::Name,
        IdentityField::SystematicName,
        IdentityField::Formula,
        IdentityField::Weight,
        IdentityField::Smiles,
        IdentityField::Inchi,
        IdentityField::InchiKey,
    ] {
        let name = matches!(field, IdentityField::Name | IdentityField::SystematicName);
        let mut ui = iced_runtime::UserInterface::build(
            iced::widget::column![app.identity_copy_value(
                field,
                !name,
                if field == IdentityField::Name {
                    17.
                } else {
                    12.
                },
            )]
            .height(Length::Shrink),
            size,
            iced_runtime::user_interface::Cache::new(),
            &mut renderer,
        );
        let mut collect = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        let snapshot = collect.snapshot();
        let node = snapshot
            .nodes
            .iter()
            .find(|node| node.id == field.id())
            .unwrap();
        assert!(node.bounds.height >= 30., "{field:?}: {:?}", node.bounds);
        assert_eq!(node.value, app.identity_text(field));
        if field == IdentityField::Inchi {
            assert!(
                node.value
                    .as_deref()
                    .unwrap()
                    .starts_with("InChI=1S/C2H6O/")
            );
        }
        ui.draw(
            &mut renderer,
            &theme,
            &renderer::Style {
                text_color: theme.palette().text,
            },
            iced::mouse::Cursor::Unavailable,
        );
        let pixels = Headless::screenshot(
            &mut renderer,
            iced::Size::new(size.width as u32, size.height as u32),
            1.,
            theme.palette().background,
        );
        // Exclude the field label and the reserved hover glyph. Only the
        // rendered identifier/name can put ink in this part of the row.
        let start = if name { 0 } else { 81 };
        let ink = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(index, rgba)| {
                let x = index % size.width as usize;
                x >= start && x < 234 && rgba[..3].iter().all(|channel| *channel < 180)
            })
            .count();
        assert!(ink > 5, "{field:?}: no visible value text");
        println!(
            "Identity standalone {field:?}: {:?}; {ink} text pixels",
            node.bounds
        );
    }
    Ok(())
}

#[tokio::test]
async fn identity_copy_waits_for_acknowledgement_and_reports_denial_without_success() {
    use iced::futures::FutureExt;
    let mut app = ethanol().await;
    let expected = app.identity_text(IdentityField::InchiKey).unwrap();
    let observed = std::sync::Arc::new(std::sync::Mutex::new(None));
    let captured = observed.clone();
    let (send, receive) = tokio::sync::oneshot::channel();
    let task = app.copy_identity_with(IdentityField::InchiKey, move |text| async move {
        *captured.lock().unwrap() = Some(text);
        receive.await.unwrap()
    });
    let mut effects = iced_runtime::task::into_stream(task).unwrap();
    assert!(effects.next().now_or_never().is_none());
    assert!(app.copy_as_busy);
    assert_eq!(app.status, "Copying InChIKey…");
    send.send(Err("Clipboard access denied".into())).unwrap();
    let Some(iced_runtime::Action::Output(message)) = effects.next().await else {
        panic!("Missing failure acknowledgement");
    };
    assert_eq!(observed.lock().unwrap().as_deref(), Some(expected.as_str()));
    let _ = app.update(message);
    assert!(!app.copy_as_busy);
    assert!(app.error);
    assert_eq!(
        app.status,
        "Could not copy InChIKey: Clipboard access denied"
    );
}

#[tokio::test]
async fn identity_copy_completion_is_scoped_and_releases_busy_state_after_tab_close() {
    for closed in [false, true] {
        let mut app = ethanol().await;
        let id = app.tab.id;
        let mut effects = iced_runtime::task::into_stream(
            app.copy_identity_with(IdentityField::Formula, |_| async { Ok(()) }),
        )
        .unwrap();
        let Some(iced_runtime::Action::Output(message)) = effects.next().await else {
            panic!("Missing receipt");
        };
        if closed {
            let _ = app.close_active_tab();
        } else {
            app.add_tab();
        }
        let doc = app.tab.doc.clone();
        let status = app.status.clone();
        let _ = app.update(Message::Tab(id, Box::new(message)));
        assert!(!app.copy_as_busy);
        assert_eq!(app.status, status);
        assert_eq!(app.tab.doc, doc);
    }
}

#[tokio::test]
async fn custom_name_warning_tracks_a_real_chemical_change() {
    let mut app = ethanol().await;
    let atoms = app.identity_target().unwrap();
    app.rename_molecule(&atoms, "Original sample");
    assert!(!app.identity_name_stale());
    let before = app.tab.doc.clone();
    app.tab.doc.atom_mut(atoms[0]).unwrap().element = "N".into();
    app.changed(before);
    app.tab.analysis = app
        .engine
        .execute(Request::molecule("analyze", app.tab.doc.clone()))
        .await
        .unwrap()
        .analysis;
    assert!(app.identity_name_stale());
    assert_eq!(
        app.identity_text(IdentityField::Name).as_deref(),
        Some("Original sample")
    );
    assert_eq!(app.tab.inspector_ui.expanded(Section::NameOptions), None);
    assert_eq!(app.tab.inspector_ui.expanded(Section::Descriptors), None);
    let _ = app.identity_content(app.property_analysis().unwrap());
}

#[tokio::test]
#[ignore = "Requires this source's built RESHIKI_NAMING_HELPER"]
async fn deselected_identity_names_and_captions_through_the_real_local_worker() {
    let mut app = ethanol().await;
    assert!(app.tab.selected.is_empty());
    let before = app.tab.doc.clone();
    let mut effects =
        iced_runtime::task::into_stream(app.inspector_action(Action::NameIdentity)).unwrap();
    while let Some(effect) = effects.next().await {
        if let iced_runtime::Action::Output(message) = effect {
            let _ = app.update(message);
        }
    }
    assert!(app.identity_naming_idle());
    assert!(app.identity_names().is_some(), "{}", app.status);
    assert!(app.tab.selected.is_empty());
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    let _ = app.inspector_action(Action::AddIdentityName);
    assert_eq!(app.tab.doc.property_captions.len(), 1);
    assert!(app.identity_names().is_some());
    assert!(app.tab.selected.is_empty());
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[tokio::test]
async fn adding_then_customizing_a_name_keeps_one_caption_and_one_undo_step() {
    let mut app = ethanol().await;
    generated(&mut app);
    let _ = app.add_identity_name();
    let atoms = app.identity_target().unwrap();
    let before = app.tab.doc.clone();
    assert_eq!(before.annotations.len(), 1);
    app.rename_molecule(&atoms, "Custom sample");
    assert_eq!(app.tab.doc.annotations.len(), 1);
    assert_eq!(
        app.identity_text(IdentityField::Name).as_deref(),
        Some("Custom sample")
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert_eq!(
        app.identity_text(IdentityField::Name).as_deref(),
        Some("ethanol")
    );
}

#[tokio::test]
async fn legacy_name_stays_visible_and_custom_edit_replaces_it_without_a_second_caption() {
    let mut app = ethanol().await;
    let atoms = app.identity_target().unwrap();
    let canonical = reshiki::naming::selected_identity(&app.tab.doc, &atoms)
        .unwrap()
        .smiles;
    app.place_molecule_caption(&atoms, "ethanol".into(), canonical);
    let before = app.tab.doc.clone();
    assert_eq!(
        app.identity_text(IdentityField::Name).as_deref(),
        Some("ethanol")
    );
    assert!(app.identity_caption_action().is_none());
    app.rename_molecule(&atoms, "Legacy sample");
    assert_eq!(app.tab.doc.annotations.len(), 1);
    assert!(app.tab.doc.molecule_names.is_empty());
    assert_eq!(app.tab.doc.property_captions.len(), 1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[tokio::test]
async fn balanced_salt_keeps_the_existing_standalone_name_caption_path() {
    let mut app = ethanol().await;
    app.tab.doc = Document::default();
    let sodium = app.tab.doc.add_atom("Na", Default::default());
    let chloride = app
        .tab
        .doc
        .add_atom("Cl", reshiki::document::Point::new(80., 0.));
    app.tab.doc.atom_mut(sodium).unwrap().charge = 1;
    app.tab.doc.atom_mut(chloride).unwrap().charge = -1;
    app.tab.revision += 1;
    let mut record = super::super::super::naming::test_support::record("[Na+].[Cl-]");
    record.systematic_name = Some("sodium chloride".into());
    super::super::super::naming::test_support::generated(&mut app, record);
    assert!(app.property_target(&[]).is_none());
    assert!(app.identity_target().is_some());
    let _ = app.add_identity_name();
    assert_eq!(app.tab.doc.molecule_names.len(), 1);
    assert_eq!(
        app.identity_text(IdentityField::Name).as_deref(),
        Some("sodium chloride")
    );
}

#[tokio::test]
async fn copied_identifiers_wrap_in_a_narrow_inspector() {
    use iced::advanced::{
        renderer::Headless,
        widget::{Id, Operation, operation},
    };
    #[derive(Default)]
    struct Value(Option<(String, iced::Rectangle)>);
    impl Operation for Value {
        fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
            visit(self);
        }

        fn text(&mut self, _: Option<&Id>, bounds: iced::Rectangle, text: &str) {
            if text.starts_with("InChI=1S/") {
                self.0 = Some((text.to_owned(), bounds));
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
    let mut app = ethanol().await;
    // This identifier needs more than three lines at the inspector's minimum width.
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/projected-double-bonds/properties-comparison.json"
    ))
    .unwrap();
    let inchi = fixture["c60-front"]["before"]["value"]["analysis"]["inchi"]
        .as_str()
        .unwrap();
    app.tab.analysis.as_mut().unwrap().inchi = inchi.to_owned();
    let size = iced::Size::new(1024., 700.);
    let _ = app.update(Message::WindowSize(size));
    let _ = app.show_molecular_properties();
    app.resize_inspector(260.);
    assert_eq!(app.inspector_width(), 260.);
    let mut ui =
        iced_runtime::UserInterface::build(app.view(), size, Default::default(), &mut renderer);
    let mut controls = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
    ui.operate(&renderer, &mut operation::black_box(&mut controls));
    let row = controls
        .snapshot()
        .nodes
        .iter()
        .find(|node| node.id == "identity-copy-inchi")
        .and_then(|node| node.visible_bounds)
        .expect("The copyable InChI is visible in the Properties inspector");
    assert!(row.x >= size.width - app.inspector_width() && row.x + row.width <= size.width);
    let mut value = Value::default();
    ui.operate(&renderer, &mut operation::black_box(&mut value));
    let (text, bounds) = value.0.expect("The inspector lays out the InChI text");
    assert_eq!(text, inchi);
    assert!(bounds.height > 14., "The InChI must wrap: {bounds:?}");
    assert!(bounds.height <= 42., "At most three lines: {bounds:?}");
    assert!(
        bounds.x >= row.x
            && bounds.y >= row.y
            && bounds.x + bounds.width <= row.x + row.width
            && bounds.y + bounds.height <= row.y + row.height,
        "The InChI {bounds:?} must fit inside its visible row {row:?}"
    );
}
