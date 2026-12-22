use super::*;

#[test]
fn flattening_a_crystal_keeps_its_cell_without_assigning_distance_bond_chemistry() {
    for source in [
        include_str!("../../../tests/fixtures/crystal/nacl.cif"),
        include_str!("../../../tests/fixtures/crystal/co2.cif"),
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = reshiki::crystal::read("cif", source).unwrap().0;
        let ids: Vec<_> = app.tab.doc.atoms.iter().map(|a| a.id).collect();
        app.tab.doc.translate(&ids, 300., 100.);
        app.tab.doc.models[0].display = Display::ThreeD;
        app.tab.doc.models[0].repeat = [2, 1, 1];
        app.tab.doc.models[0].charges = true;
        app.tab.doc.models[0].rotation =
            models3d::turn(app.tab.doc.models[0].rotation, 50., 25., false);
        app.tab.selected = ids.clone();
        let before = app.tab.doc.clone();
        let centre = reshiki::editing::center(&before, &ids);
        let origin = models3d::frame_origin(&before, &before.models[0]);
        let _ = app.models3d_action(Action::Flatten);
        assert!(!app.error, "{}", app.status);
        assert!(app.status.starts_with("Shown as 2D from the 3D view"));
        assert_eq!(app.tab.doc.models.len(), 1);
        let model = &app.tab.doc.models[0];
        assert_eq!(model.display, Display::TwoD);
        assert_eq!(model.layout, Layout::View);
        assert_eq!(model.cell, before.models[0].cell);
        assert_eq!(model.sites, before.models[0].sites);
        assert_eq!(model.atoms, before.models[0].atoms);
        assert_eq!(model.repeat, before.models[0].repeat);
        assert_eq!(model.charges, before.models[0].charges);
        assert_eq!(app.tab.doc.bonds, before.bonds);
        assert_ne!(app.tab.doc.atoms, before.atoms);
        assert!(reshiki::editing::center(&app.tab.doc, &ids).distance(centre) < 1e-3);
        assert!(
            models3d::frame_origin(&app.tab.doc, model)
                .unwrap()
                .distance(origin.unwrap())
                < 1e-3
        );
        assert!(reshiki::models3d::crystal::touches(&app.tab.doc, &ids));
        app.step_history(false);
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
    }
}

fn crystal_app(format: &str, source: &str, display: Display) -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read(format, source).unwrap().0;
    app.tab.selected = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    models3d::set_display(&mut app.tab.doc, 0, display);
    app.tab.saved = app.tab.doc.clone();
    app
}

#[test]
fn polyhedra_settings_apply_in_one_undo_step_and_round_trip() {
    for display in [Display::ThreeD, Display::Both] {
        let mut app = crystal_app(
            "poscar",
            include_str!("../../../tests/fixtures/crystal/rutile.vasp"),
            display,
        );
        let original = app.tab.doc.clone();
        let model = &original.models[0];
        assert_eq!(model.polyhedra, models3d::Polyhedra::Off);
        assert_eq!(model.polyhedra_centers, None);
        let mut states = vec![original.clone()];
        let steps = [
            (
                Setting::Polyhedra(models3d::Polyhedra::WithAtoms),
                models3d::Polyhedra::WithAtoms,
                None,
            ),
            (
                Setting::Polyhedra(models3d::Polyhedra::Only),
                models3d::Polyhedra::Only,
                None,
            ),
            // First toggle from auto drops Ti, leaving an explicit muted list.
            (
                Setting::PolyhedraCenter("Ti"),
                models3d::Polyhedra::Only,
                Some(vec![]),
            ),
            (
                Setting::PolyhedraCenter("O"),
                models3d::Polyhedra::Only,
                Some(vec!["O".to_owned()]),
            ),
            (Setting::PolyhedraDefaults, models3d::Polyhedra::Only, None),
            (
                Setting::Polyhedra(models3d::Polyhedra::Off),
                models3d::Polyhedra::Off,
                None,
            ),
        ];
        for (setting, expected_mode, expected_centers) in steps {
            let revision = app.tab.revision;
            let _ = app.update(Message::Models3d(Action::Set(setting)));
            assert!(!app.error, "{display:?} {setting:?}: {}", app.status);
            assert_eq!(app.tab.history.undo_frames().count(), states.len());
            assert_eq!(app.tab.revision, revision + 1);
            assert_eq!(app.tab.doc.models[0].polyhedra, expected_mode);
            assert_eq!(app.tab.doc.models[0].polyhedra_centers, expected_centers);
            assert!(
                app.tab.doc.version >= models3d::required_version(&app.tab.doc.models).unwrap()
            );
            if expected_mode != models3d::Polyhedra::Off || expected_centers.is_some() {
                assert_eq!(
                    app.tab.doc.file_version(),
                    reshiki::document::CRYSTAL_POLYHEDRA
                );
            } else {
                assert!(app.tab.doc.file_version() < reshiki::document::CRYSTAL_POLYHEDRA);
            }
            let json = app.tab.doc.file_json().unwrap();
            assert_eq!(Document::from_json(&json).unwrap(), app.tab.doc.current());
            assert_eq!(app.tab.doc.atoms, original.atoms);
            assert_eq!(app.tab.doc.bonds, original.bonds);
            assert_eq!(app.tab.doc.models[0].cell, model.cell);
            assert_eq!(app.tab.doc.models[0].sites, model.sites);
            assert_eq!(app.tab.doc.models[0].atoms, model.atoms);
            states.push(app.tab.doc.clone());

            if matches!(setting, Setting::Polyhedra(_) | Setting::PolyhedraDefaults) {
                let _ = app.update(Message::Models3d(Action::Set(setting)));
                assert_eq!(app.tab.revision, revision + 1);
                assert_eq!(app.tab.history.undo_frames().count(), states.len() - 1);
            }
        }
        for expected in states.iter().rev().skip(1) {
            let _ = app.update(Message::Undo);
            assert_eq!(&app.tab.doc, expected);
        }
        assert!(!app.tab.history.can_undo());
        for expected in states.iter().skip(1) {
            let _ = app.update(Message::Redo);
            assert_eq!(&app.tab.doc, expected);
        }
    }
}

#[test]
fn polyhedra_first_toggle_starts_from_autos_actual_choices() {
    assert!(models3d::polyhedra::default_center("Ti"));
    assert!(models3d::polyhedra::default_center("Fe"));
    assert!(!models3d::polyhedra::default_center("O"));

    let mut app = crystal_app(
        "poscar",
        include_str!("../../../tests/fixtures/crystal/rutile.vasp"),
        Display::Both,
    );
    app.tab
        .doc
        .atoms
        .iter_mut()
        .find(|atom| atom.element == "Ti")
        .unwrap()
        .element = "Fe".into();
    let _ = app.update(Message::Models3d(Action::Set(Setting::Polyhedra(
        models3d::Polyhedra::WithAtoms,
    ))));
    assert_eq!(app.tab.doc.models[0].polyhedra_centers, None);

    // Turning off one default metal keeps the other default metal active.
    let frames = app.tab.history.undo_frames().count();
    let _ = app.update(Message::Models3d(Action::Set(Setting::PolyhedraCenter(
        "Ti",
    ))));
    assert_eq!(app.tab.history.undo_frames().count(), frames + 1);
    assert_eq!(
        app.tab.doc.models[0].polyhedra_centers,
        Some(vec!["Fe".to_owned()])
    );

    // Undo restores auto; adding a non-default element preserves both defaults.
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].polyhedra_centers, None);
    let _ = app.update(Message::Models3d(Action::Set(Setting::PolyhedraCenter(
        "O",
    ))));
    let centers = app.tab.doc.models[0].polyhedra_centers.as_ref().unwrap();
    assert_eq!(centers.len(), 3);
    assert!(centers.iter().any(|s| s == "Ti"));
    assert!(centers.iter().any(|s| s == "Fe"));
    assert!(centers.iter().any(|s| s == "O"));

    // Turning off every element leaves an explicit muted list until reset.
    for symbol in ["Fe", "Ti", "O"] {
        let _ = app.update(Message::Models3d(Action::Set(Setting::PolyhedraCenter(
            symbol,
        ))));
    }
    assert_eq!(app.tab.doc.models[0].polyhedra_centers, Some(vec![]));
    let _ = app.update(Message::Models3d(Action::Set(Setting::PolyhedraDefaults)));
    assert_eq!(app.tab.doc.models[0].polyhedra_centers, None);

    // A non-metal crystal starts with an empty auto set.
    let mut co2 = crystal_app(
        "cif",
        include_str!("../../../tests/fixtures/crystal/co2.cif"),
        Display::ThreeD,
    );
    assert!(!models3d::polyhedra::default_center("C"));
    assert!(!models3d::polyhedra::default_center("O"));
    let _ = co2.update(Message::Models3d(Action::Set(Setting::Polyhedra(
        models3d::Polyhedra::WithAtoms,
    ))));
    let _ = co2.update(Message::Models3d(Action::Set(Setting::PolyhedraCenter(
        "C",
    ))));
    assert_eq!(
        co2.tab.doc.models[0].polyhedra_centers,
        Some(vec!["C".to_owned()])
    );
    let _ = co2.update(Message::Models3d(Action::Set(Setting::PolyhedraCenter(
        "C",
    ))));
    assert_eq!(co2.tab.doc.models[0].polyhedra_centers, Some(vec![]));
}

#[test]
fn polyhedra_ignores_2d_only_non_crystal_unknown_elements_and_disabled_edits() {
    // 2D-only crystal hides 3D model controls and ignores polyhedra edits.
    let mut two_d = crystal_app(
        "poscar",
        include_str!("../../../tests/fixtures/crystal/rutile.vasp"),
        Display::TwoD,
    );
    assert!(two_d.model_section().is_none());
    let original = two_d.tab.doc.clone();
    let revision = two_d.tab.revision;
    for setting in [
        Setting::Polyhedra(models3d::Polyhedra::WithAtoms),
        Setting::PolyhedraCenter("Ti"),
        Setting::PolyhedraDefaults,
    ] {
        let _ = two_d.update(Message::Models3d(Action::Set(setting)));
    }
    assert_eq!(two_d.tab.doc, original);
    assert_eq!(two_d.tab.revision, revision);
    assert!(!two_d.tab.history.can_undo());

    // A non-crystal 3D model ignores polyhedra edits.
    let mut molecule = crystal_app(
        "poscar",
        include_str!("../../../tests/fixtures/crystal/rutile.vasp"),
        Display::ThreeD,
    );
    molecule.tab.doc.models[0].cell = None;
    let original = molecule.tab.doc.clone();
    let revision = molecule.tab.revision;
    for setting in [
        Setting::Polyhedra(models3d::Polyhedra::WithAtoms),
        Setting::PolyhedraCenter("Ti"),
        Setting::PolyhedraDefaults,
    ] {
        let _ = molecule.update(Message::Models3d(Action::Set(setting)));
    }
    assert_eq!(molecule.tab.doc, original);
    assert_eq!(molecule.tab.revision, revision);
    assert!(!molecule.tab.history.can_undo());

    // No-ops, unknown elements, busy state and stale state add no edits.
    let mut app = crystal_app(
        "poscar",
        include_str!("../../../tests/fixtures/crystal/rutile.vasp"),
        Display::ThreeD,
    );
    let original = app.tab.doc.clone();
    let revision = app.tab.revision;
    for setting in [
        Setting::Polyhedra(models3d::Polyhedra::Off),
        Setting::PolyhedraDefaults,
        Setting::PolyhedraCenter("Fe"),
    ] {
        let _ = app.update(Message::Models3d(Action::Set(setting)));
    }
    app.tab.busy = true;
    for setting in [
        Setting::Polyhedra(models3d::Polyhedra::WithAtoms),
        Setting::PolyhedraCenter("Ti"),
        Setting::PolyhedraDefaults,
    ] {
        let _ = app.update(Message::Models3d(Action::Set(setting)));
    }
    app.tab.busy = false;
    {
        let mut cache = app.tab.model_stale.borrow_mut();
        cache.key = Some((app.tab.id, app.tab.file_epoch, app.tab.revision));
        cache.values = vec![Some(true)];
    }
    for setting in [
        Setting::Polyhedra(models3d::Polyhedra::WithAtoms),
        Setting::PolyhedraCenter("Ti"),
        Setting::PolyhedraDefaults,
    ] {
        let _ = app.update(Message::Models3d(Action::Set(setting)));
        assert_eq!(app.status, "Update the model first");
    }
    assert_eq!(app.tab.doc, original);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.tab.history.can_undo());
}

#[tokio::test]
#[ignore = "Opt-in real renderer crystal polyhedra panel controls"]
async fn polyhedra_panel_controls_narrow_ids_and_actions() {
    use iced::advanced::renderer::Headless;
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless polyhedra panel renderer");

    fn collect(
        element: Element<'_, Message>,
        renderer: &mut iced::Renderer,
    ) -> reshiki::accessibility::Snapshot {
        use iced::advanced::widget::operation;
        let size = iced::Size::new(288., 2800.);
        let mut ui =
            iced_runtime::UserInterface::build(element, size, Default::default(), renderer);
        let mut collect = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
        ui.operate(renderer, &mut operation::black_box(&mut collect));
        collect.snapshot().clone()
    }
    fn activate(app: &App, renderer: &mut iced::Renderer, id: &str) -> Setting {
        use iced::advanced::widget::{Operation, operation};
        let mut ui = iced_runtime::UserInterface::build(
            app.model_section().expect("3D model section"),
            iced::Size::new(288., 1800.),
            Default::default(),
            renderer,
        );
        let mut activate = reshiki::accessibility::Activate::<Message>::new(id);
        ui.operate(renderer, &mut operation::black_box(&mut activate));
        match activate.finish() {
            operation::Outcome::Some(Message::Models3d(Action::Set(setting))) => setting,
            _ => panic!("{id} did not offer a model setting"),
        }
    }

    // 2D-only crystal offers no polyhedra controls in Structure and has no 3D model section.
    let two_d = crystal_app(
        "poscar",
        include_str!("../../../tests/fixtures/crystal/rutile.vasp"),
        Display::TwoD,
    );
    assert!(two_d.model_section().is_none());
    let two_d_snap = collect(
        two_d.structure_section().expect("Structure section"),
        &mut renderer,
    );
    assert!(two_d_snap.duplicate_ids.is_empty());
    assert!(
        !two_d_snap
            .nodes
            .iter()
            .any(|node| node.id.contains("polyhedra"))
    );

    // 3D and Both expose polyhedra controls only in 3D model without duplicate IDs.
    for display in [Display::ThreeD, Display::Both] {
        let mut app = crystal_app(
            "poscar",
            include_str!("../../../tests/fixtures/crystal/rutile.vasp"),
            display,
        );
        let combined = collect(
            iced::widget::column![
                app.structure_section().expect("Structure section"),
                app.model_section().expect("3D model section"),
            ]
            .into(),
            &mut renderer,
        );
        assert!(combined.duplicate_ids.is_empty());
        assert!(
            !combined
                .nodes
                .iter()
                .any(|node| node.id.starts_with("structure-polyhedra-"))
        );
        fn node<'a>(
            snap: &'a reshiki::accessibility::Snapshot,
            id: &str,
        ) -> Option<&'a reshiki::accessibility::Node> {
            snap.nodes.iter().find(|node| node.id == id)
        }
        assert_eq!(
            node(&combined, "model-polyhedra-off").unwrap().checked,
            Some(true)
        );
        assert!(node(&combined, "model-polyhedra-with-atoms").is_some());
        assert!(node(&combined, "model-polyhedra-only").is_some());
        assert!(node(&combined, "model-polyhedra-center-Ti").is_none());
        assert!(node(&combined, "model-polyhedra-centers-reset").is_none());

        let setting = activate(&app, &mut renderer, "model-polyhedra-with-atoms");
        assert_eq!(setting, Setting::Polyhedra(models3d::Polyhedra::WithAtoms));
        let _ = app.update(Message::Models3d(Action::Set(setting)));

        let snap = collect(app.model_section().unwrap(), &mut renderer);
        assert!(snap.duplicate_ids.is_empty());
        assert_eq!(
            node(&snap, "model-polyhedra-with-atoms").unwrap().checked,
            Some(true)
        );
        assert_eq!(
            node(&snap, "model-polyhedra-center-Ti").unwrap().checked,
            Some(true)
        );
        assert_eq!(
            node(&snap, "model-polyhedra-center-O").unwrap().checked,
            Some(false)
        );
        assert!(
            !node(&snap, "model-polyhedra-centers-reset")
                .unwrap()
                .enabled
        );

        let setting = activate(&app, &mut renderer, "model-polyhedra-center-Ti");
        assert_eq!(setting, Setting::PolyhedraCenter("Ti"));
        let _ = app.update(Message::Models3d(Action::Set(setting)));
        let snap = collect(app.model_section().unwrap(), &mut renderer);
        assert_eq!(
            node(&snap, "model-polyhedra-center-Ti").unwrap().checked,
            Some(false)
        );
        assert!(
            node(&snap, "model-polyhedra-centers-reset")
                .unwrap()
                .enabled
        );

        let setting = activate(&app, &mut renderer, "model-polyhedra-centers-reset");
        assert_eq!(setting, Setting::PolyhedraDefaults);
        let _ = app.update(Message::Models3d(Action::Set(setting)));
        let snap = collect(app.model_section().unwrap(), &mut renderer);
        assert_eq!(
            node(&snap, "model-polyhedra-center-Ti").unwrap().checked,
            Some(true)
        );
        assert!(
            !node(&snap, "model-polyhedra-centers-reset")
                .unwrap()
                .enabled
        );

        let setting = activate(&app, &mut renderer, "model-polyhedra-only");
        assert_eq!(setting, Setting::Polyhedra(models3d::Polyhedra::Only));
        let _ = app.update(Message::Models3d(Action::Set(setting)));
        let snap = collect(app.model_section().unwrap(), &mut renderer);
        assert_eq!(
            node(&snap, "model-polyhedra-only").unwrap().checked,
            Some(true)
        );

        // Busy and stale states disable every polyhedra control.
        app.tab.busy = true;
        let busy_snap = collect(app.model_section().unwrap(), &mut renderer);
        for item in busy_snap
            .nodes
            .iter()
            .filter(|node| node.id.starts_with("model-polyhedra-"))
        {
            assert!(!item.enabled, "{} stays disabled while busy", item.id);
        }
        app.tab.busy = false;
        {
            let mut cache = app.tab.model_stale.borrow_mut();
            cache.key = Some((app.tab.id, app.tab.file_epoch, app.tab.revision));
            cache.values = vec![Some(true)];
        }
        let stale_snap = collect(app.model_section().unwrap(), &mut renderer);
        for item in stale_snap
            .nodes
            .iter()
            .filter(|node| node.id.starts_with("model-polyhedra-"))
        {
            assert!(!item.enabled, "{} stays disabled while stale", item.id);
        }
    }

    // A non-crystal 3D model omits polyhedra controls altogether.
    let mut molecule = crystal_app(
        "poscar",
        include_str!("../../../tests/fixtures/crystal/rutile.vasp"),
        Display::ThreeD,
    );
    molecule.tab.doc.models[0].cell = None;
    let mol_snap = collect(molecule.model_section().unwrap(), &mut renderer);
    assert!(mol_snap.duplicate_ids.is_empty());
    assert!(
        !mol_snap
            .nodes
            .iter()
            .any(|node| node.id.contains("polyhedra"))
    );
}
