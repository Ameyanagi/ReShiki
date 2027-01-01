//! Revision-keyed whole/selection receipts and explicit Molecular header preferences.
use super::*;
use crate::app::{atom_text, document_tab::TabId};

async fn analyze(app: &App, key: &PropertyKey) -> Analysis {
    app.engine
        .execute(Request::molecule("analyze", app.property_document(key)))
        .await
        .unwrap()
        .analysis
        .unwrap()
}

async fn settle(app: &mut App, whole: bool) {
    let key = if whole {
        app.whole_property_key()
    } else {
        app.property_request_key()
    };
    let _ = app.inspector_action(if whole {
        Action::RefreshPropertiesFor(app.whole_property_key())
    } else {
        Action::RefreshProperties
    });
    assert_eq!(app.tab.inspector_ui.pending.as_ref(), Some(&key));
    let result = analyze(app, &key).await;
    let _ = app.inspector_action(Action::PropertiesCalculated(key, Box::new(Ok(result))));
}

#[test]
fn atom_and_bond_counts_use_singular_only_for_one() {
    for (atoms, bonds, expected) in [
        (0, 0, "0 atoms · 0 bonds"),
        (1, 0, "1 atom · 0 bonds"),
        (2, 1, "2 atoms · 1 bond"),
        (1, 2, "1 atom · 2 bonds"),
    ] {
        assert_eq!(
            super::super::workspace::atom_bond_counts(atoms, bonds),
            expected
        );
    }
}

#[test]
fn drawing_tools_keep_nonempty_molecular_default_and_explicit_choices() {
    let (mut app, _) = App::new();
    for tool in [
        Tool::Select,
        Tool::Atom,
        Tool::RingPreset(reshiki::rings::Preset::Benzene),
    ] {
        app.tool = tool;
        app.element = "H".into();
        assert_eq!(app.opened_section(), None, "An empty drawing stays folded");
        let id = app.tab.doc.add_atom("O", Default::default());
        assert_eq!(app.opened_section(), Some(Section::Molecule));
        for expanded in [false, true] {
            let _ = app.inspector_action(Action::Section(Section::Molecule, expanded));
            assert_eq!(
                app.tab.inspector_ui.expanded(Section::Molecule),
                Some(expanded)
            );
        }
        app.tab.doc.atoms.retain(|a| a.id != id);
    }
}

fn choose(app: &mut App, expanded: bool) {
    let _ = app.update(Message::InspectorAction(Action::Section(
        Section::Molecule,
        expanded,
    )));
}
fn select(app: &mut App, id: TabId) {
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(id)));
}

#[test]
fn only_new_or_reset_tabs_inherit_the_last_explicit_molecular_choice() {
    for expanded in [false, true] {
        let (mut app, _) = App::new();
        assert_eq!(app.tabs.molecular_expanded, None);
        assert_eq!(app.tab.inspector_ui.expanded(Section::Molecule), None);
        app.tab.doc.add_atom("O", Default::default());
        choose(&mut app, expanded);
        let old = app.tab.id;
        let _ = app.update(Message::New);
        let fresh = app.tab.id;
        assert_eq!(
            app.tab.inspector_ui.expanded(Section::Molecule),
            Some(expanded)
        );
        choose(&mut app, !expanded);
        select(&mut app, old);
        assert_eq!(
            app.tab.inspector_ui.expanded(Section::Molecule),
            Some(expanded),
            "Existing tabs keep their own choice"
        );
        select(&mut app, fresh);
        assert_eq!(
            app.tab.inspector_ui.expanded(Section::Molecule),
            Some(!expanded)
        );
        app.reset_tab();
        assert_eq!(
            app.tab.inspector_ui.expanded(Section::Molecule),
            Some(!expanded)
        );
        assert_eq!(app.tab.inspector_ui.expanded(Section::Atoms), None);
    }
}

#[test]
fn discarding_the_last_dirty_tab_seeds_the_replacement_molecular_choice() {
    for expanded in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        choose(&mut app, expanded);
        let before = app.tab.doc.clone();
        app.tab.doc.add_atom("O", Default::default());
        app.changed(before);
        let old = app.tab.id;
        let _ = app.update(Message::Tabs(crate::app::tabs::Action::Close(None)));
        assert!(matches!(app.pending, Some(crate::app::Pending::CloseTab(id)) if id == old));
        let _ = app.update(Message::Discard);
        assert_ne!(app.tab.id, old);
        assert!(app.tab.doc.atoms.is_empty());
        assert_eq!(
            app.tab.inspector_ui.expanded(Section::Molecule),
            Some(expanded)
        );
    }
}

#[tokio::test]
async fn end_bond_shortcut_keeps_styrene_whole_summary_and_capped_selection() {
    for explicit in [None, Some(false), Some(true)] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let response = app
            .engine
            .execute(Request::import_smiles("CCc1ccccc1"))
            .await
            .unwrap();
        app.tab.doc = response.document.unwrap();
        app.tab.analysis = response.analysis;
        if let Some(expanded) = explicit {
            choose(&mut app, expanded);
        }
        let first = app.tab.doc.atoms[0].id;
        let second = app.tab.doc.atoms[1].id;
        assert!(app.property_summary().contains("Whole drawing · C₈H₁₀"));
        let _ = app.context_key_at("2", reshiki::keyboard_drawing::Target::Bond(first, second));
        assert_eq!(app.tab.selected, [first, second]);
        assert!(app.property_analysis().is_none());
        assert!(
            !app.property_summary().contains("C₈H₁₀"),
            "Previous revision must disappear immediately"
        );
        assert_eq!(app.next_property_request(), Some(app.whole_property_key()));
        settle(&mut app, true).await;
        assert!(
            app.property_summary()
                .contains("Whole drawing · C₈H₈ · 104.152\u{a0}g/\u{2060}mol")
        );
        assert_eq!(
            app.next_property_request(),
            Some(app.property_request_key())
        );
        settle(&mut app, false).await;
        assert!(
            app.property_summary()
                .contains("Selection · C₂H₄ · 28.054\u{a0}g/\u{2060}mol")
        );
        assert_eq!(app.whole_property_analysis().unwrap().formula, "C8H8");
        assert_eq!(app.tab.inspector_ui.expanded(Section::Molecule), explicit);
        assert!(app.next_property_request().is_none());
        let before = app.tab.doc.clone();
        app.tab.doc.atom_mut(first).unwrap().element = "O".into();
        app.changed(before);
        assert!(!app.property_summary().contains("C₈H₈"));
        assert!(!app.property_summary().contains("C₂H₄"));
    }
}

#[tokio::test]
async fn whole_receipt_survives_selection_change_but_not_revision_or_file_epoch() {
    for stale in ["selection", "revision", "epoch"] {
        let (mut app, _) = App::new();
        app.tab.doc.add_atom("O", Default::default());
        let n = app
            .tab
            .doc
            .add_atom("N", reshiki::document::Point::new(80., 0.));
        let key = app.whole_property_key();
        let result = analyze(&app, &key).await;
        let _ = app.inspector_action(Action::RefreshPropertiesFor(app.whole_property_key()));
        match stale {
            "revision" => app.tab.revision += 1,
            "epoch" => app.tab.file_epoch += 1,
            _ => app.tab.selected = vec![n],
        }
        let _ = app.inspector_action(Action::PropertiesCalculated(key, Box::new(Ok(result))));
        assert!(app.tab.inspector_ui.pending.is_none());
        assert_eq!(
            app.whole_property_analysis().is_some(),
            stale == "selection"
        );
        assert!(
            app.property_analysis().is_none(),
            "A whole receipt cannot replace a fragment"
        );
    }
}

#[test]
fn whole_error_or_missing_analysis_settles_until_key_changes() {
    for error in [
        "Cannot analyze this drawing",
        "No molecular properties were returned.",
    ] {
        let (mut app, _) = App::new();
        let o = app.tab.doc.add_atom("O", Default::default());
        let _ = app.inspector_action(Action::RefreshPropertiesFor(app.whole_property_key()));
        let key = app.whole_property_key();
        let _ = app.inspector_action(Action::PropertiesCalculated(
            key,
            Box::new(Err(error.into())),
        ));
        assert!(app.next_property_request().is_none());
        app.tab.selected = vec![o];
        assert!(
            app.next_property_request().is_none(),
            "Selecting every atom reuses the same failure"
        );
        assert!(app.whole_property_analysis().is_none());
        app.tab.revision += 1;
        assert!(app.next_property_request().is_some());
    }
}

#[tokio::test]
async fn tagged_whole_job_finishes_in_its_background_tab_and_is_ready_on_return() {
    use iced::futures::StreamExt;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc.add_atom("O", Default::default());
    let id = app.tab.id;
    let task = app.update(Message::InspectorAction(Action::RefreshPropertiesFor(
        app.whole_property_key(),
    )));
    let mut outputs = iced_runtime::task::into_stream(task).unwrap();
    app.add_tab();
    let front = app.tab.id;
    let front_doc = app.tab.doc.clone();
    while let Some(action) = outputs.next().await {
        if let iced_runtime::Action::Output(message) = action {
            assert!(matches!(&message, Message::Tab(owner, _) if *owner == id));
            let _ = app.update(message);
        }
    }
    assert_eq!(app.tab.id, front);
    assert_eq!(app.tab.doc, front_doc);
    assert!(app.tabs.background[0].inspector_ui.pending.is_none());
    select(&mut app, id);
    assert!(
        app.property_summary()
            .contains("Whole drawing · H₂O · 18.015\u{a0}g/\u{2060}mol")
    );
    assert!(app.next_property_request().is_none());
}

#[tokio::test]
async fn atom_editor_admits_automatic_property_refresh_and_completion() {
    use iced::futures::StreamExt;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let o = app.tab.doc.add_atom("O", Default::default());
    app.tab.selected = vec![o];
    let _ = app.update(Message::AtomText(atom_text::Action::Begin(Some(o))));
    assert!(app.tab.atom_text.is_some());
    let _ = app.update(Message::InspectorAction(Action::RefreshProperties));
    assert!(app.tab.inspector_ui.pending.is_none());
    let key = app.property_request_key();
    let task = app.update(Message::InspectorAction(Action::RefreshPropertiesFor(
        key.clone(),
    )));
    assert_eq!(app.tab.inspector_ui.pending.as_ref(), Some(&key));
    let mut outputs = iced_runtime::task::into_stream(task).expect("The property worker starts");
    while let Some(action) = outputs.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
    assert!(app.tab.atom_text.is_some());
    assert!(app.tab.inspector_ui.pending.is_none());
    assert_eq!(
        app.property_summary(),
        "Whole drawing · H₂O · 18.015\u{a0}g/\u{2060}mol\nSelection · H₂O · 18.015\u{a0}g/\u{2060}mol"
    );
}

#[tokio::test]
async fn atom_editor_settles_a_property_request_started_before_editing() {
    use iced::futures::StreamExt;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let o = app.tab.doc.add_atom("O", Default::default());
    app.tab.selected = vec![o];
    let key = app.property_request_key();
    let task = app.update(Message::InspectorAction(Action::RefreshPropertiesFor(
        key.clone(),
    )));
    assert_eq!(app.tab.inspector_ui.pending.as_ref(), Some(&key));
    let _ = app.update(Message::AtomText(atom_text::Action::Begin(Some(o))));
    assert!(app.tab.atom_text.is_some());
    let mut outputs = iced_runtime::task::into_stream(task).expect("The property worker starts");
    while let Some(action) = outputs.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
    assert!(app.tab.atom_text.is_some());
    assert!(app.tab.inspector_ui.pending.is_none());
    assert!(app.property_analysis().is_some());
}

#[tokio::test]
async fn view_edits_preserve_cached_and_in_flight_properties_until_chemistry_changes() {
    use crate::canvas::Edit;
    use iced::futures::StreamExt;
    use reshiki::{
        document::Point,
        models3d::{Model3d, Placed},
    };
    for pending in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let o = app.tab.doc.add_atom("O", Point::default());
        app.tab.doc.add_atom("N", Point::new(100., 0.));
        let model = Model3d::new(
            &app.tab.doc,
            vec![Placed {
                id: o,
                xyz: [0.; 3],
            }],
            vec![],
            Default::default(),
        );
        app.tab.doc.models.push(model);
        reshiki::models3d::require_version(&mut app.tab.doc);
        app.tab.selected = vec![o];
        settle(&mut app, true).await;
        settle(&mut app, false).await;
        let summary = app.property_summary();
        assert!(summary.contains("Selection · H₂O · 18.015\u{a0}g/\u{2060}mol"));
        let task = pending.then(|| app.update(Message::InspectorAction(Action::RefreshProperties)));
        let before = app.tab.doc.clone();
        let revision = app.tab.revision;
        for rotation in [[0., 1., 0., 0.], [0., 0., 1., 0.]] {
            let _ = app.update(Message::Canvas(Edit::ModelView {
                atoms: vec![o],
                rotation,
            }));
        }
        assert_eq!(app.tab.revision, revision + 2);
        assert!(!reshiki::transaction::chemistry_changed(
            &before,
            &app.tab.doc
        ));
        assert!(app.property_result(&app.whole_property_key()).is_some());
        if let Some(task) = task {
            let mut outputs = iced_runtime::task::into_stream(task).unwrap();
            while let Some(action) = outputs.next().await {
                if let iced_runtime::Action::Output(message) = action {
                    let _ = app.update(message);
                }
            }
        }
        assert!(app.tab.inspector_ui.pending.is_none());
        assert_eq!(app.property_summary(), summary);
        assert!(app.next_property_request().is_none());
        let _ = app.update(Message::Undo);
        assert_eq!(app.property_summary(), summary);
        assert!(app.next_property_request().is_none());

        // An in-flight receipt must stay stale across a chemistry edit followed
        // by a view edit, just like results already in the cache.
        let task = app.update(Message::InspectorAction(Action::RefreshProperties));
        app.tool = Tool::Atom;
        app.element = "C".into();
        let before = app.tab.doc.clone();
        let _ = app.update(Message::Canvas(Edit::Click(Point::default())));
        assert!(reshiki::transaction::chemistry_changed(
            &before,
            &app.tab.doc
        ));
        let revision = app.tab.revision;
        let _ = app.update(Message::Canvas(Edit::ModelView {
            atoms: vec![o],
            rotation: [1., 0., 0., 0.],
        }));
        assert_eq!(app.tab.revision, revision + 1);
        let mut outputs = iced_runtime::task::into_stream(task).unwrap();
        while let Some(action) = outputs.next().await {
            if let iced_runtime::Action::Output(message) = action {
                let _ = app.update(message);
            }
        }
        assert!(app.tab.inspector_ui.pending.is_none());
        assert!(app.whole_property_analysis().is_none());
        assert!(app.property_analysis().is_none());
        assert!(!app.property_summary().contains("H₂O · 18.015"));
    }
}

#[tokio::test]
async fn drawing_focus_only_analyzes_the_visible_molecular_scope() {
    use iced::advanced::subscription::into_recipes;
    use reshiki::document::Point;
    let (mut app, _) = App::new();
    let c = app.tab.doc.add_atom("C", Point::default());
    let o = app.tab.doc.add_atom("O", Point::new(42., 0.));
    app.tab.doc.add_bond(c, o, 1, "plain");
    app.tab.doc.add_atom("N", Point::new(160., 0.));
    let whole = app.whole_property_key();
    let timers = |app: &App| into_recipes(app.properties_subscription()).len();
    assert_eq!(timers(&app), 1);
    app.appearance.drawing_focus = true;
    assert_eq!(timers(&app), 0, "Drawing settings have no identity card");
    app.set_selection(vec![c]);
    assert_eq!(timers(&app), 0, "An atom editor has no identity card");
    app.set_selection(vec![c, o]);
    assert_eq!(timers(&app), 1);
    let molecule = app.property_request_key();
    assert_eq!(app.next_property_request(), Some(molecule.clone()));
    let _ = app.inspector_action(Action::RefreshPropertiesFor(whole.clone()));
    assert!(app.tab.inspector_ui.pending.is_none(), "Old timer fired");
    let _ = app.inspector_action(Action::RefreshPropertiesFor(molecule.clone()));
    assert_eq!(app.tab.inspector_ui.pending.as_ref(), Some(&molecule));
    app.inspector_open = false;
    let result = analyze(&app, &molecule).await;
    let _ = app.inspector_action(Action::PropertiesCalculated(molecule, Box::new(Ok(result))));
    app.inspector_open = true;
    assert_eq!(app.property_analysis().unwrap().formula, "CH4O");
    assert_eq!(timers(&app), 0, "No hidden whole-drawing work");
    app.appearance.drawing_focus = false;
    assert_eq!(app.next_property_request(), Some(whole));
    assert_eq!(app.property_analysis().unwrap().formula, "CH4O");
}

#[tokio::test]
async fn drawing_focus_preserves_explicit_analysis_and_linked_labels() {
    use reshiki::{
        document::Point,
        linked_properties::{self, Property},
    };
    let (mut app, _) = App::new();
    app.appearance.drawing_focus = true;
    let c = app.tab.doc.add_atom("C", Point::default());
    let o = app.tab.doc.add_atom("O", Point::new(42., 0.));
    app.tab.doc.add_bond(c, o, 1, "plain");
    app.toggle_property(&[c, o], Property::Formula);
    assert!(linked_properties::shown(
        &app.tab.doc,
        &[c, o],
        Property::Formula
    ));
    assert!(app.next_property_request().is_none());
    let _ = app.show_molecular_properties();
    assert_eq!(app.next_property_request(), Some(app.whole_property_key()));
    app.set_selection(vec![c]);
    assert!(app.next_property_request().is_none());
    let _ = app.show_molecular_properties();
    let fragment = app.property_request_key();
    assert_eq!(app.next_property_request(), Some(fragment.clone()));
    let _ = app.inspector_action(Action::DismissMolecule);
    let _ = app.inspector_action(Action::RefreshPropertiesFor(fragment));
    assert!(app.tab.inspector_ui.pending.is_none());
    settle(&mut app, false).await;
    assert_eq!(app.property_analysis().unwrap().formula, "CH4");
    assert!(app.whole_property_analysis().is_none());
}

#[tokio::test]
async fn automatic_queued_request_rechecks_cache_selection_and_revision_before_starting() {
    let (mut app, _) = App::new();
    let o = app.tab.doc.add_atom("O", Default::default());
    app.tab
        .doc
        .add_atom("N", reshiki::document::Point::new(80., 0.));
    let whole = app.whole_property_key();
    settle(&mut app, true).await;
    assert_eq!(
        app.inspector_action(Action::RefreshPropertiesFor(whole))
            .units(),
        0,
        "A queued timer cannot repeat settled work"
    );
    app.tab.selected = vec![o];
    let selected = app.property_request_key();
    app.tab.selected.clear();
    assert_eq!(
        app.inspector_action(Action::RefreshPropertiesFor(selected))
            .units(),
        0,
        "A queued timer cannot start an obsolete fragment"
    );
    let old = app.whole_property_key();
    app.tab.revision += 1;
    assert_eq!(
        app.inspector_action(Action::RefreshPropertiesFor(old))
            .units(),
        0,
        "A queued timer cannot start an obsolete revision"
    );
    assert!(app.tab.inspector_ui.pending.is_none());
}

#[derive(Default)]
struct PanelText(Vec<String>);
impl iced::advanced::widget::Operation for PanelText {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        operate(self);
    }
    fn text(&mut self, _: Option<&iced::advanced::widget::Id>, _: iced::Rectangle, value: &str) {
        self.0.push(value.into());
    }
}

#[tokio::test]
#[ignore = "Opt-in real renderer Molecular Properties text regression"]
async fn rendered_panel_keeps_only_the_displayed_scope_and_counts() {
    use iced::advanced::{renderer::Headless, widget::operation};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let response = app
        .engine
        .execute(Request::import_smiles("CCc1ccccc1"))
        .await
        .unwrap();
    app.tab.doc = response.document.unwrap();
    app.tab.analysis = response.analysis;
    let first = app.tab.doc.atoms[0].id;
    let second = app.tab.doc.atoms[1].id;
    let _ = app.context_key_at("2", reshiki::keyboard_drawing::Target::Bond(first, second));
    settle(&mut app, true).await;
    settle(&mut app, false).await;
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
    for expanded in [None, Some(true), Some(false)] {
        app.tab.inspector_ui.expanded.clear();
        if let Some(expanded) = expanded {
            choose(&mut app, expanded);
        }
        let text = panel_text(&app, &mut renderer);
        let identity_open = expanded.unwrap_or(app.opened_section() == Some(Section::Molecule));
        assert!(!text.contains("Whole drawing · C₈H₈ · 104.152\u{a0}g/\u{2060}mol"));
        assert_eq!(
            text.contains("Selection · C₂H₄ · 28.054\u{a0}g/\u{2060}mol"),
            !identity_open,
            "{text}"
        );
        if identity_open {
            assert!(text.contains("C₂H₄"), "{text}");
            assert!(text.contains("28.054 g/mol"), "{text}");
        }
    }
    // A selection's counts are the panel's summary; the section does not
    // repeat them.
    app.tab.selected = vec![first];
    choose(&mut app, true);
    settle(&mut app, false).await;
    let text = panel_text(&app, &mut renderer);
    assert!(!text.contains("1 atom"), "{text}");
    app.tab.selected.clear();
    choose(&mut app, true);
    settle(&mut app, false).await;
    let text = panel_text(&app, &mut renderer);
    assert!(text.contains("8 atoms · 8 bonds"), "{text}");
}

#[tokio::test]
async fn selected_receipt_cannot_fill_whole_or_another_revision_selection_or_file() {
    for stale in ["selection", "revision", "epoch"] {
        let (mut app, _) = App::new();
        let o = app.tab.doc.add_atom("O", Default::default());
        let n = app
            .tab
            .doc
            .add_atom("N", reshiki::document::Point::new(80., 0.));
        app.tab.selected = vec![o];
        let key = app.property_request_key();
        let result = analyze(&app, &key).await;
        let _ = app.inspector_action(Action::RefreshProperties);
        match stale {
            "revision" => app.tab.revision += 1,
            "epoch" => app.tab.file_epoch += 1,
            _ => app.tab.selected = vec![n],
        }
        let _ = app.inspector_action(Action::PropertiesCalculated(key, Box::new(Ok(result))));
        assert!(app.tab.inspector_ui.pending.is_none());
        assert!(app.whole_property_analysis().is_none());
        assert!(app.property_analysis().is_none());
    }
}

#[tokio::test]
async fn selection_transitions_between_drawn_only_and_valid_molecules_keep_clean_scope() {
    use iced::futures::StreamExt;
    use reshiki::{document::Point, engine::LocalEngine};

    async fn run_refresh(app: &mut App, whole: bool) {
        let action = if whole {
            Action::RefreshPropertiesFor(app.whole_property_key())
        } else {
            Action::RefreshProperties
        };
        let task = app.update(Message::InspectorAction(action));
        let mut outputs = iced_runtime::task::into_stream(task).unwrap();
        while let Some(action) = outputs.next().await {
            if let iced_runtime::Action::Output(message) = action {
                let _ = app.update(message);
            }
        }
    }

    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.engine = LocalEngine::in_process();
    let central = app.tab.doc.add_atom("C", Point::default());
    let mut invalid = vec![central];
    for i in 0..5 {
        let angle = std::f32::consts::TAU * i as f32 / 5.;
        let id = app
            .tab
            .doc
            .add_atom("F", Point::new(angle.cos() * 42., angle.sin() * 42.));
        app.tab.doc.add_bond(central, id, 1, "plain");
        invalid.push(id);
    }
    let extra_f = *invalid.last().unwrap();
    let c1 = app.tab.doc.add_atom("C", Point::new(220., 0.));
    let c2 = app.tab.doc.add_atom("C", Point::new(262., 0.));
    app.tab.doc.add_bond(c1, c2, 1, "plain");
    let valid = vec![c1, c2];

    // Whole drawing fails valence validation and settles as drawn-only (3 C + 5 F, no invented H).
    let whole_key = app.whole_property_key();
    run_refresh(&mut app, true).await;
    assert!(app.whole_property_analysis().is_none());
    let whole_drawn = app.drawn_properties(&whole_key).unwrap();
    assert_eq!(whole_drawn.formula, "C3F5");
    assert_eq!(whole_drawn.display_formula, "C₃F₅");
    assert!(app.property_summary().contains("Whole drawing · C₃F₅ · "));
    assert!(app.property_summary().contains("Drawn atoms only"));
    assert!(app.next_property_request().is_none());

    // Selecting the valid ethane clears stale selection state and computes complete analysis.
    app.tab.selected = valid;
    let valid_key = app.property_request_key();
    assert!(app.property_analysis().is_none());
    assert!(app.drawn_properties(&valid_key).is_none());
    assert_eq!(app.next_property_request(), Some(valid_key.clone()));
    run_refresh(&mut app, false).await;
    assert_eq!(app.property_analysis().unwrap().formula, "C2H6");
    assert!(app.drawn_properties(&valid_key).is_none());
    let summary = app.property_summary();
    let mut lines = summary.lines();
    let whole_line = lines.next().unwrap();
    let selection_line = lines.next().unwrap();
    assert!(
        whole_line.contains("Whole drawing · C₃F₅ · ") && whole_line.contains("Drawn atoms only")
    );
    assert!(
        selection_line.contains("Selection · C₂H₆ · 30.070\u{a0}g/\u{2060}mol")
            && !selection_line.contains("Drawn atoms only"),
        "{summary}"
    );

    // Selecting the pentavalent CF5 transitions cleanly to drawn-only selection scope.
    app.tab.selected = invalid;
    let invalid_key = app.property_request_key();
    assert!(app.property_analysis().is_none());
    assert!(app.drawn_properties(&invalid_key).is_none());
    run_refresh(&mut app, false).await;
    assert!(app.property_analysis().is_none());
    assert_eq!(app.drawn_properties(&invalid_key).unwrap().formula, "CF5");
    let selection_line = app
        .property_summary()
        .rsplit('\n')
        .next()
        .unwrap()
        .to_owned();
    assert!(
        selection_line.contains("Selection · CF₅ · ")
            && selection_line.contains("Drawn atoms only"),
        "{selection_line}"
    );

    // Clearing selection restores the cached whole-drawing drawn receipt without re-requesting.
    app.tab.selected.clear();
    assert!(app.drawn_properties(&whole_key).is_some());
    assert!(app.next_property_request().is_none());

    // Removing the fifth fluorine fixes valence; old drawn receipt clears and full analysis returns.
    let before = app.tab.doc.clone();
    app.tab.doc.atoms.retain(|atom| atom.id != extra_f);
    app.tab
        .doc
        .bonds
        .retain(|bond| bond.a != extra_f && bond.b != extra_f);
    app.changed(before);
    let fixed_key = app.whole_property_key();
    assert!(app.drawn_properties(&fixed_key).is_none());
    assert!(!app.property_summary().contains("Drawn atoms only"));
    run_refresh(&mut app, true).await;
    assert_eq!(app.whole_property_analysis().unwrap().formula, "C3H6F4");
    assert!(app.drawn_properties(&fixed_key).is_none());
    assert!(!app.property_summary().contains("Drawn atoms only"));
}

#[test]
fn stale_drawn_receipt_cannot_fill_wrong_selection_revision_or_epoch() {
    let drawn = DrawnProperties {
        formula: "CF5".into(),
        display_formula: "CF₅".into(),
        mass: 107.003,
        exact_mass: 106.99202,
        reason: "Explicit valence for atom # 0 C greater than permitted".into(),
    };
    for whole in [true, false] {
        for stale in ["selection", "revision", "epoch"] {
            let (mut app, _) = App::new();
            let o = app.tab.doc.add_atom("O", Default::default());
            let n = app
                .tab
                .doc
                .add_atom("N", reshiki::document::Point::new(80., 0.));
            if !whole {
                app.tab.selected = vec![o];
            }
            let key = if whole {
                app.whole_property_key()
            } else {
                app.property_request_key()
            };
            let _ = app.inspector_action(if whole {
                Action::RefreshPropertiesFor(key.clone())
            } else {
                Action::RefreshProperties
            });
            match stale {
                "revision" => app.tab.revision += 1,
                "epoch" => app.tab.file_epoch += 1,
                _ => app.tab.selected = vec![n],
            }
            let _ = app.inspector_action(Action::DrawnPropertiesCalculated(
                key,
                Box::new(drawn.clone()),
            ));
            assert!(app.tab.inspector_ui.pending.is_none());
            assert_eq!(
                app.drawn_properties(&app.whole_property_key()).is_some(),
                whole && stale == "selection"
            );
            assert!(
                app.drawn_properties(&app.property_request_key()).is_none(),
                "Stale drawn receipt must not fill the active selection ({whole}, {stale})"
            );
        }
    }

    // Non-chemistry view revisions carry a cached drawn receipt forward just like full analysis.
    let (mut app, _) = App::new();
    app.tab.doc.add_atom("C", Default::default());
    let key = app.whole_property_key();
    let _ = app.inspector_action(Action::RefreshPropertiesFor(key.clone()));
    let _ = app.inspector_action(Action::DrawnPropertiesCalculated(key, Box::new(drawn)));
    app.tab.revision += 1;
    app.tab.inspector_ui.advance_revision(
        app.tab.file_epoch,
        app.tab.revision - 1,
        app.tab.revision,
    );
    assert!(app.drawn_properties(&app.whole_property_key()).is_some());
    assert!(app.next_property_request().is_none());
}
