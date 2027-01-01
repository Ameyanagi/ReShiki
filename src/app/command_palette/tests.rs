use super::*;
use crate::branding::LITE;
use crate::canvas::Tool;
use reshiki::bonds::BondPreset;
use reshiki::document::Document;

fn app() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.bond_drawing.length = 42.;
    app
}

/// Press `:` through the real key router.
fn open(app: &mut App) {
    let message = crate::app::shortcuts::key_message(
        &Key::Character(";".into()),
        &Key::Character(":".into()),
        Modifiers::SHIFT,
    )
    .expect(": is routed");
    let _ = app.update(message);
}

fn search(app: &mut App, query: &str) {
    open(app);
    assert!(app.commands.open, ": opens the palette");
    let _ = app.update(Message::Commands(Action::Query(query.into())));
}

fn run(app: &mut App, query: &str) {
    search(app, query);
    let _ = app.update(Message::Commands(Action::Submit));
}

/// The items index of the listed row with this name.
fn row(app: &App, name: &str) -> usize {
    let state = &app.commands;
    *state
        .results
        .iter()
        .find(|i| state.items[**i].name == name)
        .unwrap_or_else(|| panic!("{name} is listed"))
}

fn top(app: &App) -> &Command {
    app.commands.current().expect("a result")
}

#[test]
fn search_shortcuts_open_the_palette_and_preserve_longer_chords() {
    use crate::app::{file_shortcuts, shortcuts};
    for (key, modifiers) in [
        ("k", Modifiers::COMMAND),
        ("K", Modifiers::COMMAND),
        ("p", Modifiers::COMMAND | Modifiers::SHIFT),
        ("P", Modifiers::COMMAND | Modifiers::SHIFT),
    ] {
        let key = Key::Character(key.into());
        for message in [
            shortcuts::key_message(&key, &key, modifiers),
            file_shortcuts::file_message(&key, modifiers),
        ] {
            assert!(matches!(message, Some(Message::Commands(Action::Open))));
            let mut app = app();
            let before = app.tab.doc.clone();
            let _ = app.update(message.unwrap());
            assert!(app.commands.open);
            assert_eq!(app.tab.doc, before);
            assert!(!app.tab.history.can_undo());
        }
    }
    for (key, modifiers) in [
        ("k", Modifiers::empty()),
        ("k", Modifiers::COMMAND | Modifiers::SHIFT),
        ("k", Modifiers::COMMAND | Modifiers::ALT),
        ("p", Modifiers::COMMAND),
        ("p", Modifiers::COMMAND | Modifiers::SHIFT | Modifiers::ALT),
    ] {
        let key = Key::Character(key.into());
        assert!(!is_shortcut(&key, modifiers));
        assert!(!matches!(
            file_shortcuts::file_message(&key, modifiers),
            Some(Message::Commands(_))
        ));
    }
    let key = Key::Character("k".into());
    assert!(matches!(
        shortcuts::key_message(&key, &key, Modifiers::COMMAND | Modifiers::SHIFT),
        Some(Message::Cleanup(crate::app::cleanup::Action::Begin))
    ));
    assert!(matches!(
        shortcuts::key_message(&key, &key, Modifiers::COMMAND | Modifiers::ALT),
        Some(Message::AromaticDisplay)
    ));
}

#[test]
fn import_and_export_stay_available_through_search() {
    use crate::app::InspectorTab;
    let mut app = app();
    for (name, tab) in [
        ("Import structure or name", InspectorTab::Import),
        ("Export panel", InspectorTab::Export),
    ] {
        search(&mut app, name);
        let index = row(&app, name);
        let _ = app.update(Message::Commands(Action::Run(index)));
        assert!(!app.commands.open);
        assert!(app.inspector_open);
        assert_eq!(app.inspector_tab, tab);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn stereo_commands_are_searchable_and_style_notes_toggle_through_the_palette() {
    let mut app = app();
    for name in ["Check drawing", "Redraw stereo bonds"] {
        search(&mut app, name);
        let command = &app.commands.items[row(&app, name)];
        assert_eq!(command.need, catalog::Need::Molecule);
        assert_eq!(
            app.command_unavailable(command),
            Some("Draw a molecule first")
        );
    }
    assert!(!app.appearance.iupac_style_notes);
    run(&mut app, "Toggle IUPAC style notes");
    assert!(app.appearance.iupac_style_notes);
    run(&mut app, "Toggle IUPAC style notes");
    assert!(!app.appearance.iupac_style_notes);
    let atom = app.tab.doc.add_atom("C", Point::default());
    app.tab.selected = vec![atom];
    for name in ["Check drawing", "Redraw stereo bonds"] {
        search(&mut app, name);
        assert_eq!(top(&app).name, name);
        assert!(app.command_unavailable(top(&app)).is_none());
    }
    run(&mut app, "Redraw stereo bonds");
    assert_eq!(app.status, "No stereocenters to redraw");
}

#[test]
fn fischer_and_inversion_commands_are_searchable_and_targeted() {
    let mut app = app();
    for name in [
        "Convert to wedge drawing",
        "Convert to Fischer projection",
        "Invert configuration here",
    ] {
        search(&mut app, name);
        let command = &app.commands.items[row(&app, name)];
        assert_eq!(command.category, Category::Edit);
    }
    let document = reshiki::fischer::document(reshiki::fischer::Compound::LAlanine, 42.).unwrap();
    let center = document
        .atoms
        .iter()
        .find(|atom| atom.stereo.is_some())
        .unwrap()
        .id;
    app.tab.doc = document;
    app.tab.selected = vec![center];
    let before = app.tab.doc.clone();
    run(&mut app, "Invert configuration here");
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.history.undo_frames().count(), 1);
    app.step_history(false);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn dl_descriptors_toggle_for_the_whole_drawing_and_undo_through_the_palette() {
    let mut app = app();
    app.tab.doc = reshiki::fischer::document(reshiki::fischer::Compound::DGlucose, 42.).unwrap();
    app.tab.labels.scope = super::super::atom_labels::Scope::Selection;
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    let before = app.tab.doc.clone();
    assert!(!before.atom_labels.dl_descriptors);

    run(&mut app, "Show D/L for amino acids and sugars");
    assert!(!app.error, "{}", app.status);
    assert!(app.tab.doc.atom_labels.dl_descriptors);
    assert_eq!(
        app.tab.labels.scope,
        super::super::atom_labels::Scope::Selection
    );
    assert_eq!(app.tab.history.undo_frames().count(), 1);
    for atom in &app.tab.doc.atoms {
        assert_eq!(atom.display, before.atom(atom.id).unwrap().display);
    }
    app.step_history(false);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn ionic_and_centred_charge_commands_follow_selection_eligibility() {
    let mut app = app();
    let o = app.tab.doc.add_atom("O", Point::default());
    let na = app.tab.doc.add_atom("Na", Point::new(42., 0.));
    app.tab.doc.add_bond(o, na, 1, "plain");
    search(&mut app, "Make ionic");
    assert!(app.command_unavailable(top(&app)).is_some());
    app.tab.selected = vec![o, na];
    assert!(app.command_unavailable(top(&app)).is_none());
    let _ = app.update(Message::Commands(Action::Submit));
    assert_eq!(app.tab.doc.atom(na).unwrap().charge, 1);
    assert!(app.tab.doc.bonds.is_empty());

    app.tab.doc = Document::default();
    app.tab.selected = reshiki::editing::ring(&mut app.tab.doc, Point::default(), 7, true, 5.);
    search(&mut app, "Center charge in ring");
    let center = &app.commands.items[row(&app, "Center charge in ring")];
    assert!(app.command_unavailable(center).is_some());
    app.tab.doc.atoms[0].charge = 1;
    let _ = app.update(Message::Commands(Action::Query(
        "Center charge in ring".into(),
    )));
    assert_eq!(top(&app).name, "Center charge in ring");
    assert!(app.command_unavailable(top(&app)).is_none());
    let _ = app.update(Message::Commands(Action::Submit));
    assert!(
        app.tab
            .doc
            .atoms
            .iter()
            .all(|a| a.display.center_charge_in_ring)
    );
}

#[test]
fn partial_charge_symbols_are_searchable_by_delta() {
    let mut app = app();
    search(&mut app, "delta");
    row(&app, "Partial positive");
    row(&app, "Partial negative");
}

#[test]
fn mass_spec_searches_open_the_molecular_property_and_scissors_stays_a_tool() {
    let mut app = app();
    let (a, _) = ethane(&mut app);
    for selected in [false, true] {
        if selected {
            app.set_selection(vec![a]);
        }
        for (query, expected) in [
            ("mass spec", "Isotope envelope"),
            ("mass spectrum", "Isotope envelope"),
            ("mass spectrometry", "Isotope envelope"),
            ("adduct", "Isotope envelope"),
            ("isotope pattern", "Isotope envelope"),
            ("isotope envelope", "Isotope envelope"),
            ("scissors", "MS Scissors"),
            ("ms scissors", "MS Scissors"),
        ] {
            search(&mut app, query);
            assert_eq!(top(&app).name, expected, "{query}, selected={selected}");
            let _ = app.update(Message::Commands(Action::Close));
        }
    }
}

#[test]
fn isotope_envelope_opens_without_scissors_and_keeps_the_drawing() {
    use crate::app::InspectorTab;
    let mut app = app();
    let (atom, _) = ethane(&mut app);
    let original = app.tab.doc.clone();
    app.inspector_open = false;
    search(&mut app, "isotope envelope");
    assert_eq!(top(&app).name, "Isotope envelope");
    assert_eq!(app.command_unavailable(top(&app)), None);
    let _ = app.update(Message::Commands(Action::Submit));
    assert_eq!(app.inspector_tab, InspectorTab::IsotopeEnvelope);
    assert!(app.inspector_open);
    assert_eq!(app.tool, Tool::Select);
    assert!(app.tab.selected.is_empty());
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![atom])));
    assert_eq!(app.inspector_tab, InspectorTab::IsotopeEnvelope);
    let _ = app.update(Message::Escape);
    assert_eq!(app.inspector_tab, InspectorTab::Properties);
    assert_eq!(app.tab.selected, vec![atom]);
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn ms_scissors_needs_no_selection_and_preserves_an_existing_one() {
    for selected in [false, true] {
        let mut app = app();
        let (a, _) = ethane(&mut app);
        if selected {
            app.set_selection(vec![a]);
        }
        let before = app.tab.doc.clone();
        let selection = app.tab.selected.clone();
        search(&mut app, "ms scissors");
        assert_eq!(top(&app).name, "MS Scissors");
        assert_eq!(app.command_unavailable(top(&app)), None);
        let _ = app.update(Message::Commands(Action::Submit));
        assert_eq!(app.tool, Tool::MsScissors);
        assert!(!app.commands.open);
        assert_eq!(app.tab.selected, selection);
        let _ = app.update(Message::Escape);
        assert_eq!(app.tool, Tool::Select);
        assert_eq!(app.tab.selected, selection);
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn molecular_weight_precision_command_toggles_the_current_preference() {
    let mut app = app();
    let document = app.tab.doc.clone();
    assert!(!app.appearance.two_decimal_weight);
    for expected in [true, false] {
        search(&mut app, "MW precision");
        let index = row(&app, "Toggle 2-decimal molecular weight");
        let command = app.commands.items[index].clone();
        assert_eq!(command.category, Category::View);
        assert!(app.command_unavailable(&command).is_none());
        let _ = app.run_command(command);
        assert_eq!(app.appearance.two_decimal_weight, expected);
        assert_eq!(app.tab.doc, document);
        assert!(!app.dirty());
    }
}

#[test]
fn ion_brackets_and_depiction_normalization_are_searchable_structure_commands() {
    let mut app = app();
    for (query, name, need) in [
        ("Bracket ion", "Bracket ion", catalog::Need::Selection),
        (
            "Normalize depiction",
            "Normalize depiction",
            catalog::Need::Nothing,
        ),
    ] {
        search(&mut app, query);
        let index = row(&app, name);
        assert_eq!(top(&app).name, name);
        assert_eq!(app.commands.items[index].need, need);
    }
}

#[test]
fn stereodescriptors_are_searchable_and_toggle_the_whole_drawing() {
    use crate::app::atom_labels::Scope;

    let mut app = app();
    let _ = app.update(Message::New);
    app.tab.doc.add_atom("C", Point::default());
    app.tab.labels.scope = Scope::Selection;
    app.tab.history = Default::default();
    for query in ["pseudoasymmetric", "CIP", "r/s", "seqCis", "Ra/Sa"] {
        search(&mut app, query);
        assert_eq!(top(&app).name, "Show stereodescriptors", "{query}");
    }
    let _ = app.update(Message::Commands(Action::Submit));
    assert!(app.tab.doc.atom_labels.stereo);
    assert_eq!(app.tab.labels.scope, Scope::Selection);
    assert_eq!(app.tab.doc.atoms[0].display.stereo.show, None);
    let _ = app.update(Message::Undo);
    assert!(!app.tab.doc.atom_labels.stereo);
    assert!(!app.tab.history.can_undo());

    run(&mut app, "CIP");
    search(&mut app, "pseudoasymmetric");
    assert_eq!(top(&app).name, "Hide stereodescriptors");
    let _ = app.update(Message::Commands(Action::Submit));
    assert!(!app.tab.doc.atom_labels.stereo);
}

#[test]
fn applying_the_current_highlight_style_resets_pasted_styles_and_is_undoable() {
    use reshiki::{
        highlights::{self, HighlightStyle},
        palette::Color,
    };
    let mut app = app();
    let _ = app.update(Message::New);
    let mut source = Document {
        highlight_style: HighlightStyle::Glow,
        ..Default::default()
    };
    let a = source.add_atom("C", Point::default());
    let b = source.add_atom("C", Point::new(42., 0.));
    source.add_bond(a, b, 1, "plain");
    highlights::apply(&mut source, &[a, b], Some(Color::Custom([10, 20, 30])));
    let ids = reshiki::editing::append(&mut app.tab.doc, &source, Point::default());
    app.tab.history = Default::default();
    assert_eq!(app.tab.doc.highlight_style, HighlightStyle::Flat);
    assert_eq!(
        app.tab.doc.bonds[0].highlight_style,
        Some(HighlightStyle::Glow)
    );

    run(&mut app, "Highlight style: Flat");
    assert_eq!(app.tab.doc.highlight_style, HighlightStyle::Flat);
    assert!(app.tab.doc.bonds[0].highlight_style.is_none());
    assert!(
        app.tab
            .doc
            .atom(ids[0])
            .unwrap()
            .display
            .highlight_style
            .is_none()
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.highlight_style, HighlightStyle::Flat);
    assert_eq!(
        app.tab.doc.bonds[0].highlight_style,
        Some(HighlightStyle::Glow)
    );
    assert_eq!(
        app.tab.doc.atom(ids[0]).unwrap().display.highlight_style,
        Some(HighlightStyle::Glow)
    );
    let _ = app.update(Message::Redo);
    assert!(app.tab.doc.bonds[0].highlight_style.is_none());
    assert!(
        app.tab
            .doc
            .atom(ids[0])
            .unwrap()
            .display
            .highlight_style
            .is_none()
    );
}

#[test]
fn steroid_alpha_beta_is_searchable_and_undoable() {
    let mut app = app();
    let _ = app.update(Message::New);
    app.tab.doc.add_atom("C", Point::default());
    app.tab.history = Default::default();
    for query in ["steroid", "alpha beta", "gonane"] {
        search(&mut app, query);
        row(&app, "Show steroid α/β");
    }
    search(&mut app, "Show steroid α/β");
    assert_eq!(top(&app).name, "Show steroid α/β");
    let _ = app.update(Message::Commands(Action::Submit));
    assert!(app.tab.doc.atom_labels.steroid_alpha_beta);
    let _ = app.update(Message::Undo);
    assert!(!app.tab.doc.atom_labels.steroid_alpha_beta);
    let _ = app.update(Message::Redo);
    assert!(app.tab.doc.atom_labels.steroid_alpha_beta);
}

#[test]
fn path_cleanup_catalog_has_selection_commands_and_explicit_upright_axis() {
    for (query, name, upright) in [
        ("Smooth", "Smooth", None),
        ("Symmetrize", "Symmetrize", Some(false)),
        ("Symmetrize upright", "Symmetrize upright", Some(true)),
    ] {
        let mut app = app();
        search(&mut app, query);
        let index = row(&app, name);
        assert_eq!(top(&app).name, name);
        let command = &app.commands.items[index];
        assert_eq!(command.need, catalog::Need::Selection);
        let catalog::Run::Send(messages) = &command.run else {
            panic!("cleanup dispatch");
        };
        let [Message::Graphics(super::super::graphics::Action::Cleanup(cleanup))] =
            messages.as_slice()
        else {
            panic!("cleanup message");
        };
        match (cleanup, upright) {
            (super::super::graphics::Cleanup::Smooth, None) => {}
            (super::super::graphics::Cleanup::Symmetrise { upright: actual }, Some(expected)) => {
                assert_eq!(*actual, expected);
            }
            _ => panic!("cleanup axis"),
        }
    }
}

#[test]
fn exact_template_keywords_rank_as_names_without_changing_other_first_results() {
    let mut app = app();
    // Before #630, Phe ranked Phenol first; the other first results are kept.
    for (query, expected) in [
        ("Phe", "L-Phenylalanine"),
        ("pHE", "L-Phenylalanine"),
        ("phenol", "Phenol"),
        ("Trp", "L-Tryptophan"),
        ("Gly", "Glycine"),
        ("benzene", "Benzene"),
        ("18", "18-Crown-6"),
        ("F", "CF3"),
        ("f", "Fluorine (F)"),
    ] {
        search(&mut app, query);
        assert_eq!(top(&app).name, expected, "{query}");
    }
}

/// The pre-#587 query, kept independent of the indexed membership path.
fn original_command_target(app: &App) -> Target {
    let doc = &app.tab.doc;
    let selected = &app.tab.selected;
    let target = Target {
        atoms: selected
            .iter()
            .copied()
            .filter(|id| doc.atom(*id).is_some())
            .collect(),
        bonds: doc
            .bonds
            .iter()
            .filter(|bond| selected.contains(&bond.a) && selected.contains(&bond.b))
            .map(|bond| (bond.a, bond.b))
            .collect(),
        pointed: false,
    };
    if !selected.is_empty() {
        return target;
    }
    let pointed = if app.keyboard_target() {
        match app.tab.keyboard_drawing.target() {
            Hotspot::Atom(id) => (Some(id), None),
            Hotspot::Bond(a, b) => (None, Some((a, b))),
            Hotspot::Blank(_) => (None, None),
        }
    } else {
        app.hovered_target()
    };
    match pointed {
        (Some(id), _) => Target {
            atoms: vec![id],
            pointed: true,
            ..Target::default()
        },
        (_, Some((a, b))) => Target {
            atoms: vec![a, b],
            bonds: vec![(a, b)],
            pointed: true,
        },
        _ => Target::default(),
    }
}

fn assert_original_target(app: &App) {
    let actual = app.command_target();
    let expected = original_command_target(app);
    assert_eq!(actual.atoms, expected.atoms, "atom order and duplicates");
    assert_eq!(actual.bonds, expected.bonds, "bond order and endpoints");
    assert_eq!(actual.pointed, expected.pointed, "selection precedence");
    assert_eq!(actual.atom(), expected.atom());
    assert_eq!(actual.bond(), expected.bond());
}

#[test]
fn indexed_command_targets_match_the_original_selection_and_pointing_query() {
    use reshiki::{
        document::Annotation,
        graphics::{Graphic, GraphicKind},
    };
    let mut app = app();
    let (a, b) = ethane(&mut app);
    let caption = app.tab.doc.next_id();
    app.tab.doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: caption,
        position: Point::new(100., 100.),
        text: "Caption".into(),
        format: Default::default(),
    });
    let graphic = app.tab.doc.next_id();
    app.tab.doc.graphics.push(Graphic::dragged(
        graphic,
        GraphicKind::Rectangle,
        Point::new(150., 100.),
        Point::new(200., 150.),
        Default::default(),
        Default::default(),
        false,
    ));
    let ordinary = app.tab.doc.clone();
    let mut malformed = ordinary.clone();
    malformed.atoms.push(malformed.atoms[0].clone());
    let mut reversed = malformed.bonds[0].clone();
    std::mem::swap(&mut reversed.a, &mut reversed.b);
    malformed.bonds.push(reversed);
    malformed.bonds.push(malformed.bonds[0].clone());
    let mut missing = malformed.bonds[0].clone();
    missing.a = u64::MAX;
    malformed.bonds.push(missing);
    let collapsed = reshiki::atom_text::apply(&ordinary, b, "OMe", Mode::Group).unwrap();
    let (model, _, _) = crate::canvas::tilt::shown(reshiki::models3d::Display::ThreeD);

    for doc in [ordinary.clone(), malformed, collapsed, model] {
        app.tab.doc = doc;
        app.tab.hover = Some((Point::default(), app.tab.file_epoch));
        app.tab
            .keyboard_drawing
            .enter(&app.tab.doc, &[], Point::default(), app.tab.file_epoch);
        app.tab
            .keyboard_drawing
            .set_target(Hotspot::Atom(a), &app.tab.doc);
        for selected in [
            app.tab.doc.all_ids(),
            vec![a],
            vec![b, a],
            vec![b, a, b],
            vec![caption],
            vec![graphic],
            vec![caption, graphic],
            vec![u64::MAX],
            vec![caption, u64::MAX, b, a, b],
        ] {
            app.tab.selected = selected;
            assert_original_target(&app);
        }
    }

    // No selection: retain hover precedence and the tool/keyboard-mode gate,
    // including a keyboard-owned blank over an otherwise hoverable bond.
    app.tab.doc = ordinary;
    app.tab.selected.clear();
    for tool in [Tool::Select, Tool::Lasso, Tool::Bond(1)] {
        app.tool = tool;
        for keyboard in [false, true] {
            app.tab
                .keyboard_drawing
                .enter(&app.tab.doc, &[], Point::default(), app.tab.file_epoch);
            if !keyboard {
                app.tab.keyboard_drawing.leave();
            }
            for hotspot in [
                Hotspot::Atom(a),
                Hotspot::Bond(b, a),
                Hotspot::Blank(Point::new(400., 400.)),
            ] {
                app.tab.keyboard_drawing.set_target(hotspot, &app.tab.doc);
                for hover in [None, Some(Point::default()), Some(Point::new(21., 0.))] {
                    app.tab.hover = hover.map(|point| (point, app.tab.file_epoch));
                    assert_original_target(&app);
                }
                app.tab.hover = Some((Point::default(), app.tab.file_epoch.saturating_add(1)));
                assert_original_target(&app);
            }
        }
    }
}

fn view_target_queries(app: &App) -> usize {
    TARGET_QUERIES.with(|count| count.set(0));
    drop(app.view());
    TARGET_QUERIES.with(std::cell::Cell::get)
}

#[test]
fn actual_palette_views_share_one_fresh_target_across_rows_and_detail() {
    let mut app = app();
    let (a, b) = ethane(&mut app);
    app.tab.selected = vec![b, a];
    let document = app.tab.doc.clone();
    let selected = app.tab.selected.clone();
    let camera = (app.tab.camera.center, app.tab.camera.zoom);
    let revision = app.tab.revision;
    assert_eq!(view_target_queries(&app), 0, "closed palette");

    open(&mut app);
    assert!(app.commands.results.len() > 20, "many actual catalog rows");
    assert_eq!(view_target_queries(&app), 1, "all rows and current detail");
    for query in ["bond", "copy", "scale 150"] {
        let _ = app.update(Message::Commands(Action::Query(query.into())));
        assert_eq!(view_target_queries(&app), 1, "{query}");
        let _ = app.update(Message::Commands(Action::Move(1)));
        assert_eq!(view_target_queries(&app), 1, "moving in {query}");
    }
    let _ = app.update(Message::Commands(Action::Filter(Some(Category::Bond))));
    assert_eq!(view_target_queries(&app), 1, "filtered rows");
    let _ = app.update(Message::Commands(Action::Close));
    assert_eq!(view_target_queries(&app), 0, "closed again");
    assert_eq!(app.tab.doc, document);
    assert_eq!(app.tab.selected, selected);
    assert_eq!((app.tab.camera.center, app.tab.camera.zoom), camera);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.tab.history.can_undo());
    assert!(!app.tab.history.can_redo());
}

#[test]
fn palette_execution_rechecks_the_current_selection_after_the_view_was_built() {
    for replaced in [false, true] {
        let mut app = app();
        let (a, b) = ethane(&mut app);
        app.tab.selected = vec![a];
        search(&mut app, "increase charge");
        let index = row(&app, "Increase charge");
        assert_eq!(view_target_queries(&app), 1);
        let target = if replaced {
            app.tab.file_epoch = app.tab.file_epoch.saturating_add(1);
            app.tab.doc.add_atom("O", Point::new(200., 0.))
        } else {
            b
        };
        app.tab.selected = vec![target];
        let before = app.tab.doc.clone();
        let _ = app.update(Message::Commands(Action::Run(index)));
        assert_eq!(app.tab.doc.atom(a).unwrap().charge, 0);
        assert_eq!(app.tab.doc.atom(target).unwrap().charge, 1);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before, "one current-target edit");
    }

    let mut app = app();
    let (a, _) = ethane(&mut app);
    app.tab.selected = vec![a];
    search(&mut app, "increase charge");
    let index = row(&app, "Increase charge");
    assert_eq!(view_target_queries(&app), 1);
    app.tab.selected = vec![u64::MAX];
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Commands(Action::Run(index)));
    assert!(app.error, "a stale available row is refused");
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn blocked_3d_scale_offers_an_explicit_2d_recovery_and_two_undo_steps() {
    let mut app = app();
    let (doc, molecule, _) = crate::canvas::tilt::shown(reshiki::models3d::Display::ThreeD);
    app.tab.doc = doc;
    app.tab.selected = molecule.to_vec();
    let original = app.tab.doc.clone();
    search(&mut app, "scale 150");
    let ranked = app.commands.ranked();
    assert_eq!(ranked[0].name, "Scale selection to 150%");
    assert_eq!(ranked[1].name, "Show as 2D drawing");
    assert!(app.command_unavailable(ranked[0]).is_some());
    assert!(app.command_unavailable(ranked[1]).is_none());
    let _ = app.update(Message::Commands(Action::Move(1)));
    let _ = app.update(Message::Commands(Action::Submit));
    assert!(!app.commands.open);
    assert_eq!(
        app.tab.doc.models[0].display,
        reshiki::models3d::Display::TwoD
    );
    let two_d = app.tab.doc.clone();
    let (lo, hi) = reshiki::scene::selection_bounds(&two_d, &molecule).unwrap();
    run(&mut app, "scale 150");
    assert!(!app.error, "{}", app.status);
    let scaled = app.tab.doc.clone();
    let (scaled_lo, scaled_hi) = reshiki::scene::selection_bounds(&scaled, &molecule).unwrap();
    // Atom positions, rather than fixed-size label ink, follow the scale.
    let distance = |doc: &Document| {
        doc.atom(molecule[0])
            .unwrap()
            .position
            .distance(doc.atom(molecule[1]).unwrap().position)
    };
    assert!((distance(&scaled) / distance(&two_d) - 1.5).abs() < 1e-4);
    assert!(scaled_hi.x - scaled_lo.x > hi.x - lo.x);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, two_d);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());

    // An ordinary selection or an unrelated unavailable numeric command does
    // not acquire a model-switch suggestion.
    app.tab.doc.models.clear();
    search(&mut app, "scale 150");
    assert!(
        !app.commands
            .ranked()
            .iter()
            .any(|row| row.name == "Show as 2D drawing")
    );
    app.tab.selected.clear();
    search(&mut app, "scale 150");
    assert!(
        !app.commands
            .ranked()
            .iter()
            .any(|row| row.name == "Show as 2D drawing")
    );
}

#[test]
fn blocked_3d_flips_offer_2d_recovery_and_mixed_selections_stay_available() {
    use reshiki::models3d::Display;

    for (query, expected) in [
        ("flip horizontal", "Flip horizontal"),
        ("flip vertical", "Flip vertical"),
    ] {
        let mut app = app();
        let (doc, molecule, drawn) = crate::canvas::tilt::shown(Display::ThreeD);
        app.tab.doc = doc;
        app.tab.selected = molecule.to_vec();
        let before = app.tab.doc.clone();
        search(&mut app, query);
        let ranked = app.commands.ranked();
        assert_eq!(ranked[0].name, expected);
        assert_eq!(
            app.command_unavailable(ranked[0]),
            Some("Switch to 2D to flip the drawing")
        );
        assert_eq!(ranked[1].name, "Show as 2D drawing");
        assert!(app.command_unavailable(ranked[1]).is_none());
        let _ = app.update(Message::Commands(Action::Submit));
        assert!(app.commands.open && app.error);
        assert_eq!(app.status, "Switch to 2D to flip the drawing");
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.selected, molecule);
        assert!(!app.tab.history.can_undo());

        let _ = app.update(Message::Commands(Action::Move(1)));
        let _ = app.update(Message::Commands(Action::Submit));
        assert!(!app.commands.open);
        assert_eq!(app.tab.doc.models[0].display, Display::TwoD);
        let two_d = app.tab.doc.clone();
        run(&mut app, query);
        assert!(!app.commands.open);
        assert_ne!(app.tab.doc, two_d);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, two_d);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());

        app.tab.selected = [molecule, drawn].concat();
        search(&mut app, query);
        assert_eq!(top(&app).name, expected);
        assert!(app.command_unavailable(top(&app)).is_none());
        assert!(
            !app.commands
                .ranked()
                .iter()
                .any(|row| row.name == "Show as 2D drawing")
        );
    }
}

fn ethane(app: &mut App) -> (u64, u64) {
    let a = app.tab.doc.add_atom("C", Point::new(0., 0.));
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    (a, b)
}

#[test]
fn target_hint_names_the_pointed_atom_bond_selection_and_empty_canvas() {
    let mut app = app();
    let (a, b) = ethane(&mut app);
    app.tab.keyboard_drawing.leave();
    app.tab.hover = Some((Point::default(), app.tab.file_epoch));
    assert_eq!(
        app.command_target_hint(&app.command_target()),
        format!("Acts on C #{a} (pointed)")
    );
    app.tab.hover = Some((Point::new(21., 0.), app.tab.file_epoch));
    assert_eq!(
        app.command_target_hint(&app.command_target()),
        format!("Acts on bond {a}–{b} (pointed)")
    );
    app.tab.selected = vec![a, b];
    assert_eq!(
        app.command_target_hint(&app.command_target()),
        "Acts on 2 selected objects"
    );
    app.tab.selected = vec![a];
    assert_eq!(
        app.command_target_hint(&app.command_target()),
        "Acts on 1 selected object"
    );
    app.tab.selected.clear();
    app.tab.hover = None;
    assert_eq!(
        app.command_target_hint(&app.command_target()),
        "Choose a command to run"
    );
}

#[test]
fn palette_templates_finish_after_one_placement_even_with_keep_placing() {
    let mut app = app();
    app.templates.repeat = true;
    run(&mut app, "thiazole");
    assert_eq!(app.tab.doc.atoms.len(), 5, "{}", app.status);
    assert_eq!(app.tab.selected.len(), 5);
    assert_eq!(app.tool, Tool::Select);
    assert!(!app.templates.active);
    assert!(app.templates.repeat);
    assert!(!app.error, "{}", app.status);
    let placed = app.tab.doc.clone();
    let _ = app.update(Message::Canvas(Edit::Click(Point::new(300., 300.))));
    assert_eq!(app.tab.doc, placed, "a deselecting click adds no copy");
}

#[test]
fn refused_palette_template_clears_placement_and_keeps_its_error() {
    let mut app = app();
    app.templates.repeat = false;
    app.templates.connection = reshiki::templates::Connection::Connect;
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    let ring = app.tab.doc.atoms[0].id;
    let a = app.tab.doc.add_atom("C", Point::new(84., 0.));
    let b = app.tab.doc.add_atom("C", Point::new(126., 0.));
    app.tab.doc.add_bond(ring, a, 1, "plain");
    app.tab.doc.add_bond(a, b, 1, "plain");
    let bond = &app.tab.doc.bonds[0];
    let a = app.tab.doc.atom(bond.a).unwrap().position;
    let b = app.tab.doc.atom(bond.b).unwrap().position;
    app.tab.keyboard_drawing.leave();
    app.tab.hover = Some((
        Point::new((a.x + b.x) / 2., (a.y + b.y) / 2.),
        app.tab.file_epoch,
    ));
    let before = app.tab.doc.clone();
    run(&mut app, "pyridine");
    assert_eq!(app.tab.doc, before);
    assert!(app.error);
    assert_eq!(
        app.status,
        "Connect with a bond: choose a template atom and point to a drawing atom."
    );
    assert_eq!(app.tool, Tool::Select);
    assert!(!app.templates.active);
    assert!(!app.templates.repeat);
    let _ = app.update(Message::Canvas(Edit::Click(Point::new(300., 300.))));
    assert_eq!(
        app.tab.doc, before,
        "a refused template leaves nothing armed"
    );
}

#[test]
fn keyboard_moves_scroll_only_when_the_highlight_leaves_the_viewport() {
    let mut app = app();
    search(&mut app, "ring");
    // Four whole rows, including their gaps; use the measured viewport height
    // rather than a count inferred from the dialog's maximum height.
    app.commands.viewport_height = 3. * (ROW_HEIGHT + ROW_SPACING) + ROW_HEIGHT;
    for _ in 0..3 {
        let _ = app.update(Message::Commands(Action::Move(1)));
        assert_eq!(app.commands.scroll_offset, 0.);
    }
    let _ = app.update(Message::Commands(Action::Move(1)));
    assert_eq!(app.commands.scroll_offset, ROW_HEIGHT + ROW_SPACING);
    let bottom = 4. * (ROW_HEIGHT + ROW_SPACING) + ROW_HEIGHT;
    assert_eq!(
        app.commands.scroll_offset + app.commands.viewport_height,
        bottom
    );
    let _ = app.update(Message::Commands(Action::Move(isize::MAX)));
    let last = app.commands.results.len() - 1;
    assert_eq!(
        app.commands.scroll_offset + app.commands.viewport_height,
        last as f32 * (ROW_HEIGHT + ROW_SPACING) + ROW_HEIGHT
    );
    let _ = app.update(Message::Commands(Action::Move(-PAGE)));
    assert_eq!(
        app.commands.scroll_offset,
        app.commands.selected as f32 * (ROW_HEIGHT + ROW_SPACING)
    );
    let _ = app.update(Message::Commands(Action::Move(isize::MIN)));
    assert_eq!(app.commands.scroll_offset, 0.);
    let state = &mut app.commands;
    (state.selected, state.viewport_height) = (0, 31.);
    assert_eq!(row_scroll_offset(state), 0.);
    state.selected = 1;
    assert_eq!(row_scroll_offset(state), 27.);
    let _ = app.update(Message::Commands(Action::Move(PAGE)));
    let _ = app.update(Message::Commands(Action::Query("bond".into())));
    assert_eq!(
        app.commands.scroll_offset, 0.,
        "a new query returns to the top"
    );
    let _ = app.update(Message::Commands(Action::Move(PAGE)));
    let _ = app.update(Message::Commands(Action::Filter(Some(Category::Bond))));
    assert_eq!(
        app.commands.scroll_offset, 0.,
        "a filter returns to the top"
    );
}

fn order(app: &App, a: u64, b: u64) -> u8 {
    app.tab
        .doc
        .bonds
        .iter()
        .find(|e| (e.a, e.b) == (a, b))
        .unwrap()
        .order
}

#[test]
fn colon_opens_the_palette_and_benzene_inserts_one_undo_step() {
    let mut app = app();
    let before = app.tab.doc.clone();
    search(&mut app, "benzene");
    assert_eq!(top(&app).name, "Benzene");
    let _ = app.update(Message::Commands(Action::Submit));
    assert!(!app.commands.open, "running closes the palette");
    assert_eq!(app.tab.doc.atoms.len(), 6);
    assert_eq!(app.tab.doc.bonds.iter().filter(|b| b.order == 2).count(), 3);
    assert_eq!(app.tab.selected.len(), 6, "the new ring is selected");
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before, "one undo removes the whole ring");
    assert!(!app.tab.history.can_undo());
}

#[test]
fn duplicate_titles_prefer_the_direct_insert() {
    let mut app = app();
    app.templates.library.templates = vec![reshiki::templates::Template {
        id: "test:benzene".into(),
        group: "Rings".into(),
        name: "Benzene".into(),
        smiles: "c1ccccc1".into(),
        keywords: vec![],
        low_rank_keywords: Vec::new(),
        note: String::new(),
        locants: Default::default(),
        document: reshiki::rings::Preset::Benzene.document(42., false),
        anchor: Default::default(),
    }];
    search(&mut app, "benzene");
    assert!(
        app.commands
            .catalog()
            .iter()
            .filter(|command| command.name == "Benzene")
            .count()
            > 1,
        "the catalog lists Benzene as a direct insert, template and example"
    );
    let ranked = app.commands.ranked();
    let benzene: Vec<_> = ranked.iter().filter(|c| c.name == "Benzene").collect();
    assert!(
        matches!(benzene.as_slice(), [direct, saved]
            if matches!(direct.run, Run::Ring(_))
                && matches!(&saved.run, Run::Template(_, id) if id == "test:benzene")),
        "the built-in template and example repeat the direct insert; the saved template stays"
    );
    assert_eq!(top(&app).name, "Benzene");
    assert!(matches!(
        top(&app).run,
        Run::Ring(Ring::Preset(reshiki::rings::Preset::Benzene))
    ));
    assert!(
        ranked
            .iter()
            .any(|command| command.name == "Benzene (aromatic circle)"),
        "distinct visible titles stay listed"
    );
}

#[test]
fn benzene_attaches_to_the_selected_atom_as_the_a_hotkey_does() {
    let mut app = app();
    let (a, _) = ethane(&mut app);
    app.tab.selected = vec![a];
    let (expected, _) = reshiki::hotkeys::ring_edit(&app.tab.doc, Some(a), None, "a", 42.)
        .unwrap()
        .unwrap();
    let before = app.tab.doc.clone();
    search(&mut app, "benzene");
    assert_eq!(top(&app).name, "Benzene");
    let _ = app.update(Message::Commands(Action::Submit));
    assert_eq!(
        app.tab.doc.atoms.len(),
        expected.atoms.len(),
        "{}",
        app.status
    );
    let place = |doc: &reshiki::document::Document| {
        doc.atoms
            .iter()
            .map(|atom| (atom.id, atom.position))
            .collect::<Vec<_>>()
    };
    assert_eq!(place(&app.tab.doc), place(&expected));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn double_bond_edits_the_selected_then_the_pointed_bond_or_chooses_the_tool() {
    let mut app = app();
    let (a, b) = ethane(&mut app);
    app.tab.selected = vec![a, b];
    search(&mut app, "double bond");
    assert_eq!(top(&app).name, "Double bond");
    let _ = app.update(Message::Commands(Action::Submit));
    assert_eq!(order(&app, a, b), 2);
    let _ = app.update(Message::Undo);
    assert_eq!(order(&app, a, b), 1, "one undo restores the single bond");
    assert!(!app.tab.history.can_undo());

    // Nothing selected: the bond under the pointer.
    app.tab.selected.clear();
    app.tab.hover = Some((Point::new(21., 0.), app.tab.file_epoch));
    run(&mut app, "triple bond");
    assert_eq!(order(&app, a, b), 3);
    assert_eq!(app.tab.selected, vec![a, b]);

    // No bond at all: choose that bond tool, changing nothing.
    let mut app = self::app();
    run(&mut app, "wedge bond");
    assert_eq!(app.tool, Tool::Wedge);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn a_bond_command_on_a_pointed_cp_line_keeps_its_atoms_from_delete() {
    // The triple bond has no meaning on the line and only explains it.
    for name in ["Coordination (dashed) bond", "Triple bond"] {
        for pointed in [true, false] {
            let mut app = app();
            app.tab.doc = Document::default();
            let doc = &mut app.tab.doc;
            let (fe, ring) = crate::canvas::add_cp_ring(doc, Point::default());
            app.tab.keyboard_drawing.leave();
            if pointed {
                app.tab.hover = Some((Point::new(0., 85.), app.tab.file_epoch));
            } else {
                app.tab.selected = vec![ring[0], fe];
            }
            search(&mut app, name);
            let index = row(&app, name);
            let _ = app.update(Message::Commands(Action::Run(index)));
            assert_eq!(app.selected_bond().is_some(), pointed, "{name}");
            app.tab.hover = None;
            let _ = app.update(Message::Delete);
            // Two atoms selected as atoms are still deleted as atoms.
            let left = (app.tab.doc.atoms.len(), app.tab.doc.bonds.len());
            assert_eq!(left, if pointed { (6, 5) } else { (4, 3) }, "{name}");
        }
    }
}

#[test]
fn element_and_group_label_the_target_atom_or_insert_at_the_center() {
    let mut app = app();
    let (a, _) = ethane(&mut app);
    app.tab.selected = vec![a];
    run(&mut app, "bromine");
    assert_eq!(app.tab.doc.atom(a).unwrap().element, "Br");

    let mut app = self::app();
    run(&mut app, "ome");
    assert_eq!(top_name_after(&app), None);
    assert_eq!(app.tab.doc.abbreviations.len(), 1, "OMe is a group");
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.atoms.is_empty());

    // An element with nothing targeted chooses the atom tool.
    let mut app = self::app();
    run(&mut app, "palladium");
    assert_eq!((app.tool, app.element.as_str()), (Tool::Atom, "Pd"));
}

#[test]
fn gold_finds_the_au_element_command() {
    let mut app = app();
    search(&mut app, "gold");
    assert_eq!(top(&app).name, "Gold (Au)");
    assert!(matches!(top(&app).run, Run::Element("Au")));
}

#[test]
fn groups_are_found_by_their_catalog_category() {
    let mut app = app();
    search(&mut app, "protecting group");
    let ranked: Vec<_> = app
        .commands
        .ranked()
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    for label in ["Boc", "Cbz", "Fmoc"] {
        assert!(ranked.contains(&label), "{label} in {ranked:?}");
    }
}

fn top_name_after(app: &App) -> Option<&str> {
    app.commands.open.then(|| top(app).name.as_str())
}

#[test]
fn atom_edits_use_the_contextual_keys() {
    let mut app = app();
    let (a, _) = ethane(&mut app);
    app.tab.selected = vec![a];
    run(&mut app, "increase charge");
    assert_eq!(app.tab.doc.atom(a).unwrap().charge, 1);
    run(&mut app, "charge -1");
    assert_eq!(app.tab.doc.atom(a).unwrap().charge, -1);
}

#[test]
fn hydroxy_finds_oxygen_only_for_a_single_terminal_atom() {
    let mut app = app();
    // Toluene (Cc1ccccc1): a methyl carbon attached to a benzene ring.
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    let ring = app.tab.doc.atoms[0].id;
    let methyl = app.tab.doc.add_atom("C", Point::new(84., 0.));
    app.tab.doc.add_bond(ring, methyl, 1, "plain");

    app.tab.selected = vec![methyl];
    for query in ["hydroxy", "hydroxyl"] {
        search(&mut app, query);
        assert_eq!(top(&app).name, "Oxygen (O)", "{query}");
    }
    app.tab.selected = vec![ring];
    search(&mut app, "hydroxy");
    assert!(
        !app.commands
            .ranked()
            .iter()
            .any(|command| command.name == "Oxygen (O)")
    );
}

#[test]
fn tool_and_menu_entries_send_their_messages() {
    let mut app = app();
    run(&mut app, "lasso");
    assert_eq!(app.tool, Tool::Lasso);
    run(&mut app, "straight chain");
    assert!(matches!(app.tool, Tool::Chain(_)));
    let zoom = app.tab.camera.zoom;
    run(&mut app, "zoom in");
    assert!(app.tab.camera.zoom > zoom);
    run(&mut app, "zoom 50");
    assert!((app.tab.camera.zoom - 0.5).abs() < 1e-4);
    // Menu rows show their shortcut.
    search(&mut app, "select all");
    assert_eq!(
        top(&app).keys,
        crate::app::shortcuts::label(&Message::SelectAll).unwrap()
    );
}

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn nmr_runs_the_predict_button_message() {
    let mut app = app();
    ethane(&mut app);
    search(&mut app, "nmr");
    assert!(
        matches!(&top(&app).run, Run::Send(messages)
            if matches!(messages.as_slice(), [Message::Nmr(crate::app::nmr::Action::Open)])),
        "the Properties panel's Predict NMR… button sends Nmr(Open)"
    );
    let _ = app.update(Message::Commands(Action::Submit));
    assert!(app.tab.nmr.open);
}

#[test]
fn unavailable_commands_stay_listed_and_do_nothing() {
    let mut app = app();
    search(&mut app, "copy nmr report");
    assert_eq!(top(&app).name, "Copy NMR report");
    assert!(app.command_unavailable(top(&app)).is_some());
    let _ = app.update(Message::Commands(Action::Submit));
    assert!(app.error);
}

#[tokio::test]
async fn chemical_copy_rows_prepare_the_selection_or_whole_drawing() {
    use iced::futures::StreamExt;
    use reshiki::clipboard::CopyFormat;

    for (query, format, modifiers, key) in [
        ("Copy SMILES", CopyFormat::Smiles, Modifiers::ALT, "C"),
        ("Copy CDXML", CopyFormat::Cdxml, Modifiers::empty(), "D"),
        ("Copy MOL", CopyFormat::Mol, Modifiers::ALT, "O"),
    ] {
        for selected in [false, true] {
            let mut app = app();
            let (a, b) = ethane(&mut app);
            app.tab.doc.add_atom("O", Point::new(240., 0.));
            if selected {
                app.tab.selected = vec![a, b];
            }
            let before = app.tab.doc.clone();
            let selection = app.tab.selected.clone();
            search(&mut app, query);
            assert_eq!(top(&app).name, query);
            assert_eq!(
                top(&app).keys,
                crate::app::shortcuts::keys(Modifiers::COMMAND | modifiers, key)
            );
            assert!(app.command_unavailable(top(&app)).is_none());
            let task = app.update(Message::Commands(Action::Submit));
            assert!(!app.commands.open && !app.error, "{query}: {}", app.status);
            assert!(app.copy_as_busy && app.tab.clipboard_busy);
            assert_eq!(
                app.status,
                format!("Preparing {} for the clipboard…", format.label())
            );
            let mut stream = iced_runtime::task::into_stream(task).unwrap();
            let Some(iced_runtime::Action::Output(Message::Tab(tab, message))) =
                stream.next().await
            else {
                panic!("{query} keeps preparation with its drawing");
            };
            assert_eq!(tab, app.tab.id);
            let Message::CopyAsPrepared(copy_key, result) = *message else {
                panic!("{query} prepares chemical text");
            };
            let copy = result.unwrap();
            assert_eq!(copy_key.format, format);
            assert_eq!(copy_key.selected, selection);
            let text = copy.text().unwrap();
            let atoms = match format {
                CopyFormat::Smiles => reshiki::chemistry::smiles::parse(text)
                    .unwrap()
                    .graph
                    .atoms
                    .len(),
                CopyFormat::Mol => reshiki::chemistry::molfile::read(text)
                    .unwrap()
                    .molecule
                    .state
                    .graph
                    .atoms
                    .len(),
                CopyFormat::Cdxml => reshiki::chemistry::cdxml::read(text)
                    .unwrap()
                    .fragments
                    .iter()
                    .map(|fragment| fragment.graph.atoms.len())
                    .sum(),
                _ => unreachable!(),
            };
            assert_eq!(atoms, if selected { 2 } else { 3 }, "{query}");
            assert_eq!(app.tab.doc, before);
            assert_eq!(app.tab.selected, selection);
            assert!(!app.tab.history.can_undo());
        }
    }
}

#[test]
fn caption_and_graphic_selections_never_fall_back_to_pointer_or_hotspot() {
    use reshiki::{
        document::Annotation,
        graphics::{Graphic, GraphicKind},
    };
    for keyboard in [false, true] {
        let mut app = app();
        let (a, b) = ethane(&mut app);
        let caption = app.tab.doc.next_id();
        app.tab.doc.annotations.push(Annotation {
            background: None,
            angle: 0.,
            id: caption,
            position: Point::new(150., 100.),
            text: "Caption".into(),
            format: Default::default(),
        });
        let graphic = app.tab.doc.next_id();
        app.tab.doc.graphics.push(Graphic::dragged(
            graphic,
            GraphicKind::Rectangle,
            Point::new(200., 100.),
            Point::new(250., 150.),
            Default::default(),
            Default::default(),
            false,
        ));
        if !keyboard {
            app.tab.keyboard_drawing.leave();
        }
        let before = app.tab.doc.clone();
        for selected in [vec![caption], vec![graphic], vec![caption, graphic]] {
            for (query, name, hotspot) in [
                ("increase charge", "Increase charge", Hotspot::Atom(a)),
                ("radical", "Radical", Hotspot::Atom(a)),
                (
                    "reverse bond direction",
                    "Reverse bond direction",
                    Hotspot::Bond(a, b),
                ),
            ] {
                app.tab.selected = selected.clone();
                app.tab.hover = Some((hotspot.point(&app.tab.doc).unwrap(), app.tab.file_epoch));
                app.tab.keyboard_drawing.set_target(hotspot, &app.tab.doc);
                search(&mut app, query);
                assert_eq!(app.keyboard_target(), keyboard);
                let index = row(&app, name);
                let command = app.commands.items[index].clone();
                let reason = app.command_unavailable(&command).expect(query);
                let _ = app.update(Message::Commands(Action::Run(index)));
                assert!(app.error);
                assert_eq!(app.status, reason);
                assert_eq!(app.tab.doc, before);
                assert_eq!(app.tab.selected, selected);
                assert!(!app.tab.history.can_undo());
            }
        }
    }
}

#[test]
fn vim_aliases_rank_first() {
    let mut app = app();
    for (alias, name) in [
        ("w", "Save"),
        (":w", "Save"),
        ("w out.cdxml", "Save as out.cdxml.rsk…"),
        ("q", "Close tab"),
        ("q!", "Close tab without saving"),
        ("wq", "Save and close tab"),
        ("x", "Save and close tab"),
        ("qa", "Close window"),
        ("e", "Open…"),
        ("tabnew", "New drawing"),
        ("tabn", "Next tab"),
        ("u", "Undo"),
        ("redo", "Redo"),
        ("noh", "Clear highlights"),
    ] {
        search(&mut app, alias);
        assert_eq!(top(&app).name, name, "{alias}");
    }
    search(&mut app, "w");
    assert!(matches!(&top(&app).run, Run::Send(m) if matches!(m.as_slice(), [Message::Save])));
    assert!(top(&app).hint().starts_with(":w"));
}

#[test]
fn quit_on_a_dirty_tab_asks_to_save_and_bang_discards() {
    let mut app = app();
    ethane(&mut app);
    assert!(app.dirty());
    run(&mut app, "q");
    assert!(
        matches!(app.pending, Some(Pending::CloseTab(_))),
        "asks first"
    );
    let _ = app.update(Message::Cancel);
    assert!(app.dirty());

    run(&mut app, "q!");
    assert!(app.pending.is_none());
    assert!(!app.dirty(), "the edited drawing was closed without saving");

    let mut app = self::app();
    ethane(&mut app);
    run(&mut app, "wq");
    assert!(
        matches!(app.pending, Some(Pending::CloseTab(_))),
        "the tab closes once the save succeeds"
    );
    // While that save is in progress, :q! keeps Close's own save barrier.
    let _ = app.update(Message::Cancel);
    run(&mut app, "q!");
    assert!(app.dirty(), "a save in progress is never discarded");
}

#[test]
fn start_here_leads_an_empty_palette_until_a_command_runs() {
    let mut app = app();
    open(&mut app);
    // ReShiki Lite predicts nothing for a plain drawing.
    let mut start = START_HERE.to_vec();
    start.retain(|name| !LITE || *name != "Predict NMR");
    let state = &app.commands;
    assert_eq!(state.start_here(), start.len(), "every name is a command");
    let mut lead: Vec<_> = (state.ranked().into_iter())
        .take(start.len())
        .map(|command| command.name.as_str())
        .collect();
    // Commands that need a molecule follow the ones an empty drawing can run.
    assert_eq!(lead[..3], ["Import structure or name", "Benzene", "Open…"]);
    lead.sort_unstable();
    start.sort_unstable();
    assert_eq!(lead, start);

    // A heading sits above each group; revealing a group's first row shows
    // its heading too.
    let state = &mut app.commands;
    let row = ROW_HEIGHT + ROW_SPACING;
    let heading = HEADING_HEIGHT + ROW_SPACING;
    (state.selected, state.scroll_offset, state.viewport_height) = (0, 100., 4. * row);
    assert_eq!(row_scroll_offset(state), 0.);
    state.selected = start.len();
    state.scroll_offset = 0.;
    assert_eq!(
        row_scroll_offset(state),
        start.len() as f32 * row + 2. * heading + ROW_HEIGHT - 4. * row,
        "the row's bottom, below both headings"
    );
    state.scroll_offset = 1000.;
    assert_eq!(row_scroll_offset(state), start.len() as f32 * row + heading);
    // A category chip shows plain rows.
    let _ = app.update(Message::Commands(Action::Filter(Some(Category::File))));
    assert_eq!(app.commands.start_here(), 0);

    run(&mut app, "zoom in");
    open(&mut app);
    assert_eq!(app.commands.start_here(), 0);
    assert_eq!(top(&app).name, "Zoom in");
}

#[test]
fn recent_commands_lead_an_empty_query() {
    let mut app = app();
    run(&mut app, "lasso");
    run(&mut app, "zoom in");
    open(&mut app);
    let ranked = app.commands.ranked();
    assert_eq!(ranked[0].name, "Zoom in");
    assert_eq!(ranked[1].name, "Lasso tool");
}

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn available_recents_lead_blocked_recents_on_an_empty_query() {
    let mut app = app();
    let (doc, molecule, _) = crate::canvas::tilt::shown(reshiki::models3d::Display::TwoD);
    app.tab.doc = doc;
    app.tab.selected = molecule.to_vec();
    run(&mut app, "lasso");
    run(&mut app, "zoom in");
    run(&mut app, "Molecular formula and properties");
    app.tab.busy = false;
    run(&mut app, "Show as 2D and 3D");
    app.tab.selected.clear();
    open(&mut app);

    let ranked = app.commands.ranked();
    assert_eq!(
        ranked
            .iter()
            .take(4)
            .map(|command| command.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Molecular formula and properties",
            "Zoom in",
            "Lasso tool",
            "Show as 2D and 3D",
        ]
    );
    assert!(app.command_unavailable(ranked[0]).is_none());
    assert!(app.command_unavailable(ranked[3]).is_some());
}

#[test]
fn context_favors_commands_for_the_target() {
    let mut app = app();
    let (a, b) = ethane(&mut app);
    app.tab.selected = vec![a, b];
    search(&mut app, "wedge");
    assert_eq!(top(&app).category, Category::Bond);
}

#[test]
fn outline_favors_the_selected_panel() {
    use reshiki::graphics::{BracketSides, Graphic, GraphicKind, Panel};

    let mut app = app();
    let id = app.tab.doc.next_id();
    let mut panel = Graphic::dragged(
        id,
        GraphicKind::Rectangle,
        Point::default(),
        Point::new(120., 80.),
        Default::default(),
        BracketSides::Both,
        false,
    );
    panel.panel = Some(Panel::default());
    app.tab.doc.graphics.push(panel);
    app.tab.selected = vec![id];

    search(&mut app, "outline");
    assert_eq!(top(&app).name, "Panel: Outline");
    assert!(app.command_unavailable(top(&app)).is_none());
}

#[test]
fn hollow_block_favors_the_selected_arrow() {
    use reshiki::{
        arrows::{ArrowStyle, Body, Preset},
        document::Arrow,
    };

    let mut app = app();
    let id = app.tab.doc.next_id();
    let mut style = ArrowStyle::default();
    style.set_body(Body::Block);
    app.tab.doc.arrows.push(Arrow::new(
        id,
        Point::default(),
        Point::new(120., 0.),
        Preset::Forward,
        style,
    ));
    app.tab.selected = vec![id];

    search(&mut app, "hollow block");
    assert_eq!(top(&app).name, "Arrow body: Hollow block");
    assert!(app.command_unavailable(top(&app)).is_none());
}

#[test]
fn unknown_words_offer_a_name_and_valid_smiles() {
    let mut app = app();
    search(&mut app, "ibuprofen");
    let names: Vec<_> = app
        .commands
        .ranked()
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert!(
        names
            .iter()
            .any(|n| n == "Insert structure named “ibuprofen”"),
        "{names:?}"
    );
    search(&mut app, "c1ccccc1O");
    assert!(
        app.commands
            .ranked()
            .iter()
            .any(|c| matches!(&c.run, Run::Smiles(s) if s == "c1ccccc1O"))
    );
}

#[test]
fn colon_is_typed_into_an_open_label_editor() {
    let mut app = app();
    let (a, _) = ethane(&mut app);
    let _ = app.update(Message::AtomText(crate::app::atom_text::Action::Begin(
        Some(a),
    )));
    open(&mut app);
    assert!(!app.commands.open, "the label draft keeps `:`");
}

#[test]
fn escape_closes() {
    let mut app = app();
    open(&mut app);
    assert!(matches!(
        modal_key(&Key::Named(Named::Escape), Modifiers::empty()),
        Some(Message::Commands(Action::Close))
    ));
    let _ = app.update(Message::Escape);
    assert!(!app.commands.open);
}

/// Every entry runs through a real path: its messages exist, its hotkeys are
/// assigned, and running it on a small drawing does not panic.
#[test]
fn every_catalog_entry_runs() {
    let mut fixture = app();
    open(&mut fixture);
    let catalog = fixture.commands.catalog().to_vec();
    let mut counts = std::collections::BTreeMap::new();
    for command in &catalog {
        *counts.entry(command.category.label()).or_insert(0) += 1;
        match &command.run {
            // A row that cannot act here, such as Detach with no single joint, sends nothing.
            Run::Send(messages) => assert!(
                !messages.is_empty() || matches!(command.need, Need::Blocked(_)),
                "{}",
                command.name
            ),
            Run::AtomKey(key) if *key != "Enter" => {
                let doc = reshiki::rings::Preset::Benzene.document(42., false);
                let id = doc.atoms[0].id;
                assert!(
                    reshiki::hotkeys::atom_edit(&doc, id, key, 42.).is_some(),
                    "{}: {key} is not an atom hotkey",
                    command.name
                );
            }
            Run::Ring(ring) => {
                let (atom, bond) = ring.keys();
                let doc = reshiki::rings::Preset::Benzene.document(42., false);
                let (a, b) = (doc.bonds[0].a, doc.bonds[0].b);
                if let Some(key) = atom {
                    assert!(reshiki::hotkeys::ring_edit(&doc, Some(a), None, key, 42.).is_some());
                }
                if let Some(key) = bond {
                    assert!(
                        reshiki::hotkeys::ring_edit(&doc, None, Some((a, b)), key, 42.).is_some()
                    );
                }
            }
            _ => {}
        }
    }
    eprintln!(
        "Command palette catalog: {} entries, {counts:?}",
        catalog.len()
    );
    assert!(catalog.len() > 300, "{}", catalog.len());
    for category in Category::ALL {
        assert!(counts.contains_key(category.label()), "{category:?}");
    }
    for preset in BondPreset::ALL {
        assert!(
            catalog
                .iter()
                .any(|c| matches!(c.run, Run::Bond(p) if p == preset))
        );
    }
    for command in catalog {
        let mut app = app();
        let doc = reshiki::rings::Preset::Benzene.document(42., false);
        let (a, b) = (doc.bonds[0].a, doc.bonds[0].b);
        app.tab.doc = doc;
        app.tab.selected = match command.category {
            Category::Bond => vec![a, b],
            Category::Atom | Category::Insert => vec![a],
            _ => app.tab.doc.atoms.iter().map(|atom| atom.id).collect(),
        };
        let name = command.name.clone();
        let _ = app.run_command(command);
        app.tab
            .doc
            .validate()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

#[test]
fn colon_typed_with_shift_and_a_digit_still_opens_the_palette() {
    let message = crate::app::shortcuts::key_message(
        &Key::Character("6".into()),
        &Key::Character(":".into()),
        Modifiers::SHIFT,
    );
    assert!(matches!(message, Some(Message::Commands(Action::Open))));
}

#[test]
fn review_fixes_for_targets_parameters_and_stale_rows() {
    // Invert selection works with nothing selected, as its shortcut does.
    let mut app = app();
    ethane(&mut app);
    search(&mut app, "invert selection");
    assert!(app.command_unavailable(top(&app)).is_none());

    // Chain lengths follow the chain field's own limits.
    assert!(matches!(
        catalog::parameterised(&app, "chain 513").unwrap().need,
        Need::Blocked(_)
    ));
    let chain = catalog::parameterised(&app, "chain 5.0").unwrap();
    assert!(matches!(&chain.run, Run::Send(m)
        if matches!(m.as_slice(), [Message::ChainAtoms(n), _] if n == "5")));

    // A template row that no longer matches the library does nothing.
    let before = app.tab.doc.clone();
    let stale = Command::new(
        "Gone",
        Category::Insert,
        "",
        "",
        Run::Template(usize::MAX, "missing-template".into()),
    );
    let _ = app.run_command(stale);
    assert!(app.error);
    assert_eq!(app.tab.doc, before);

    // Analysis on a pointed atom selects its whole molecule.
    let mut app = self::app();
    let (a, b) = ethane(&mut app);
    let far = app.tab.doc.add_atom("O", Point::new(400., 0.));
    app.tab.hover = Some((Point::new(0., 0.), app.tab.file_epoch));
    run(&mut app, "name molecule");
    let mut selected = app.tab.selected.clone();
    selected.sort_unstable();
    assert_eq!(selected, vec![a, b]);
    assert!(!app.tab.selected.contains(&far));
}

/// Windows draws with Tiny Skia, whose shadow pass ignores the damage clip
/// (see `appearance::surface_shadow`); the palette must leave pixels outside
/// a hover or caret redraw untouched.
#[cfg(windows)]
#[test]
fn palette_partial_redraws_preserve_unchanged_pixels() {
    use iced::advanced::{graphics::Viewport, layout, mouse, widget::Tree};
    use iced::{Color, Length, widget::Space};
    use resvg::tiny_skia::{Mask, Pixmap};

    for mode in [
        crate::appearance::Mode::Light,
        crate::appearance::Mode::Dark,
    ] {
        let mut app = app();
        app.appearance.mode = mode;
        search(&mut app, "benzene");
        let size = crate::MIN_DESKTOP_SIZE;
        let bounds = iced::Rectangle::with_size(size);
        let mut renderer = iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(
            iced::Font::default(),
            iced::Pixels(16.),
        ));
        let mut view =
            app.with_commands(Space::new().width(Length::Fill).height(Length::Fill).into());
        let mut tree = Tree::new(view.as_widget());
        let node =
            view.as_widget_mut()
                .layout(&mut tree, &renderer, &layout::Limits::new(size, size));
        view.as_widget_mut().update(
            &mut tree,
            &iced::Event::Window(iced::window::Event::RedrawRequested(
                std::time::Instant::now(),
            )),
            iced::advanced::Layout::new(&node),
            mouse::Cursor::Unavailable,
            &renderer,
            &mut iced::advanced::clipboard::Null,
            &mut iced::advanced::Shell::new(&mut Vec::new()),
            &bounds,
        );
        view.as_widget().draw(
            &tree,
            &mut renderer,
            &app.theme(),
            &iced::advanced::renderer::Style::default(),
            iced::advanced::Layout::new(&node),
            mouse::Cursor::Unavailable,
            &bounds,
        );
        // A hover redraw on a result row near the dialog's edge.
        let damage = iced::Rectangle {
            x: 300.,
            y: 200.,
            width: 40.,
            height: 40.,
        };
        let iced::Renderer::Secondary(mut renderer) = renderer else {
            panic!("partial-redraw regression requires the software renderer");
        };
        for scale in [1., 1.25, 2.] {
            let width = (size.width * scale) as u32;
            let height = (size.height * scale) as u32;
            let viewport = Viewport::with_physical_size(iced::Size::new(width, height), scale);
            let mut pixels = Pixmap::new(width, height).unwrap();
            let mut mask = Mask::new(width, height).unwrap();
            renderer.draw(
                &mut pixels.as_mut(),
                &mut mask,
                &viewport,
                &[bounds],
                Color::WHITE,
            );
            let original = pixels.clone();
            for _ in 0..16 {
                renderer.draw(
                    &mut pixels.as_mut(),
                    &mut mask,
                    &viewport,
                    &[damage],
                    Color::WHITE,
                );
            }
            let physical_damage = damage * scale;
            let changed = pixels
                .pixels()
                .iter()
                .zip(original.pixels())
                .enumerate()
                .filter(|(index, (actual, expected))| {
                    let point = iced::Point::new(
                        (*index % width as usize) as f32,
                        (*index / width as usize) as f32,
                    );
                    !physical_damage.contains(point) && actual != expected
                })
                .count();
            assert_eq!(
                changed, 0,
                "{mode:?}, scale {scale}: partial redraws changed pixels outside damage"
            );
        }
    }
}

#[test]
fn tab_cycles_the_category_filter_and_a_new_query_resets_it() {
    assert!(matches!(
        modal_key(&Key::Named(Named::Tab), Modifiers::empty()),
        Some(Message::Commands(Action::Cycle(1)))
    ));
    assert!(matches!(
        modal_key(&Key::Named(Named::Tab), Modifiers::SHIFT),
        Some(Message::Commands(Action::Cycle(-1)))
    ));
    let mut app = app();
    search(&mut app, "bond");
    let all = app.commands.results.len();
    let cycle = |app: &mut App, step| {
        let _ = app.update(Message::Commands(Action::Cycle(step)));
        if app.help_open {
            Some(Category::Keys)
        } else {
            app.commands.filter
        }
    };
    for category in [
        Category::Insert,
        Category::Edit,
        Category::View,
        Category::File,
    ] {
        assert_eq!(cycle(&mut app, 1), Some(category));
        assert!(
            app.commands
                .results
                .iter()
                .all(|index| app.commands.in_category(*index, category))
        );
        assert_eq!(app.commands.selected, 0);
    }
    assert_eq!(cycle(&mut app, 1), Some(Category::Keys));
    assert!(app.help_open && !app.commands.open);
    assert_eq!(app.help.query, "bond");
    assert_eq!(cycle(&mut app, 1), None, "Tab wraps back to All");
    assert!(app.commands.open && !app.help_open);
    assert_eq!(app.commands.results.len(), all);
    assert_eq!(cycle(&mut app, -1), Some(Category::Keys), "Shift+Tab wraps");
    // A chip filters directly; a query without that category shows all again.
    let _ = app.update(Message::Commands(Action::Filter(Some(Category::Bond))));
    assert_eq!(top(&app).category, Category::Bond);
    let _ = app.update(Message::Commands(Action::Query("double bond".into())));
    assert_eq!(
        app.commands.filter,
        Some(Category::Bond),
        "still has bond hits"
    );
    let _ = app.update(Message::Commands(Action::Query("zoom in".into())));
    assert_eq!(app.commands.filter, None);
    assert_eq!(top(&app).name, "Zoom in");
    // Opening again starts unfiltered.
    let _ = app.update(Message::Commands(Action::Filter(Some(Category::View))));
    assert_eq!(app.commands.filter, Some(Category::View));
    open(&mut app);
    assert_eq!(app.commands.filter, None);
}

#[test]
fn unavailable_commands_rank_after_available_ones_in_each_match_tier() {
    let mut app = app();
    open(&mut app);
    let command = |name, synonyms, need| Command {
        need,
        ..Command::new(name, Category::Edit, "", synonyms, Run::Send(vec![]))
    };
    let items = vec![
        command("Blocked fuzzy", "CC", Need::Selection),
        command("Blocked CCX", "", Need::Selection),
        command("Available fuzzy", "CC", Need::Nothing),
        command("Available CCX", "", Need::Nothing),
    ];
    app.commands.catalog = items.len();
    app.commands.items = items;
    let _ = app.update(Message::Commands(Action::Query("CC".into())));
    let ranked = app.commands.ranked();
    assert_eq!(
        ranked
            .iter()
            .map(|command| command.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Available CCX",
            "Insert SMILES CC",
            "Insert structure named “CC”",
            "Blocked CCX",
            "Available fuzzy",
            "Blocked fuzzy",
        ]
    );
    // An exact alias still ranks first, to say why it cannot run.
    search(&mut app, "noh");
    assert_eq!(top(&app).name, "Clear highlights");
    // So does a recent command on an empty query.
    let (a, b) = ethane(&mut app);
    app.tab.selected = vec![a, b];
    run(&mut app, "copy");
    assert!(!app.commands.open, "copy ran");
    app.tab.selected.clear();
    open(&mut app);
    assert_eq!(top(&app).name, "Copy");
    // Clicking a row that cannot run selects it, to show why.
    search(&mut app, "copy");
    let copy = row(&app, "Copy");
    let _ = app.update(Message::Commands(Action::Run(copy)));
    assert_eq!(top(&app).name, "Copy");
}

#[test]
fn force_field_command_title_and_legacy_search_follow_xtb_availability() {
    let mut app = app();
    let (a, b) = ethane(&mut app);
    app.tab.selected = vec![a, b];
    let expected = if crate::app::xtb::available() {
        "Force-field 3D model (MMFF94s)…"
    } else {
        "3D optimize…"
    };
    search(&mut app, "3d optimize");
    if LITE {
        assert!(app.commands.hidden_query && app.commands.current().is_none());
        let entries = crate::app::help::registry::entries();
        assert!(entries.iter().all(|entry| entry.name != expected));
        return;
    }
    assert_eq!(top(&app).name, expected);
    assert!(matches!(
        &top(&app).run,
        Run::Send(messages)
            if matches!(messages.as_slice(), [Message::Optimization(crate::app::optimization::Action::Begin)])
    ));
    let entries = crate::app::help::registry::entries();
    let shortcut = entries
        .iter()
        .find(|entry| entry.name == expected)
        .expect("Help uses the same force-field title");
    if crate::app::xtb::available() {
        assert!(shortcut.synonyms.contains(&"3d optimize"));
    } else {
        assert!(
            !app.commands
                .catalog()
                .iter()
                .any(|c| c.name.contains("xTB"))
        );
    }
}

#[test]
fn xtb_commands_rank_first_for_calculation_intents() {
    if !crate::app::xtb::available() {
        return;
    }
    let mut app = app();
    let (a, b) = ethane(&mut app);
    app.tab.selected = vec![a, b];
    for query in [
        "optimize",
        "geometry",
        "minimize",
        "energy",
        "frequencies",
        "ir",
        "homo",
        "lumo",
        "orbital",
        "conformer",
        "quantum",
        "dft",
        "mlip",
        "ml potential",
    ] {
        search(&mut app, query);
        assert!(
            matches!(
                &top(&app).run,
                Run::Send(messages)
                    if messages
                        .iter()
                        .any(|m| matches!(m, Message::Xtb(_)))
            ),
            "{query}: {} is first",
            top(&app).name
        );
    }
    search(&mut app, "optimize");
    let ranked = app.commands.ranked();
    let position = |name| ranked.iter().position(|c| c.name == name).unwrap();
    assert!(position("Optimize with GFN2-xTB") < position("Force-field 3D model (MMFF94s)…"));
}

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn mo_diagram_command_from_command_k_dispatches_the_orbitals_action() {
    use crate::app::xtb::{self, orbitals};
    let mut app = app();
    let key = Key::Character("k".into());
    let _ = app.update(crate::app::shortcuts::key_message(&key, &key, Modifiers::COMMAND).unwrap());
    let _ = app.update(Message::Commands(Action::Query("mo diagram".into())));
    let index = row(&app, "Place MO diagram");
    assert!(matches!(&app.commands.items[index].run, Run::Send(messages)
        if matches!(messages.as_slice(), [Message::Xtb(xtb::Action::Orbitals(orbitals::Action::PlaceDiagram { for_selection: true }))])));
    let _ = app.update(Message::Commands(Action::Run(index)));
    assert_eq!(app.status, "Run a calculation with orbitals first");
}

#[test]
fn xtb_direct_commands_route_calculations_and_require_a_molecule() {
    use crate::app::xtb::{self, CalcTask, Entry};
    if !xtb::available() {
        return;
    }
    let mut app = app();
    let catalog = catalog::build(&app);
    let calculate = catalog.iter().position(|c| c.name == "Calculate…").unwrap();
    for (index, (name, entry)) in [
        ("Optimize with GFN2-xTB", Entry::OptimizeGfn2),
        ("Opt + freq", Entry::Task(CalcTask::OptFreq)),
        (
            "Frequencies at the current geometry",
            Entry::Task(CalcTask::Frequencies),
        ),
        ("Single-point energy, HOMO and LUMO", Entry::Orbitals),
        (
            "Find low-energy conformers",
            Entry::Task(CalcTask::Conformers),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let command = &catalog[calculate + index + 1];
        assert_eq!(command.name, name);
        assert_eq!(command.need, Need::Molecule);
        assert!(app.command_unavailable(command).is_some(), "{name}");
        assert!(matches!(
            &command.run,
            Run::Send(messages)
                if matches!(messages.as_slice(), [Message::Xtb(xtb::Action::Entry(actual))] if *actual == entry)
        ));
    }
    let _ = app.run_command(catalog[calculate + 1].clone());
    assert_eq!(app.status, "Draw or add a molecule to calculate it");
    assert!(!app.error);
}

#[test]
fn alternate_outcome_titles_preserve_explicit_titles_keys_and_empty_selection() {
    if !crate::app::xtb::available() {
        return;
    }
    let mut app = app();
    let (a, b) = ethane(&mut app);
    app.tab.selected = vec![a, b];
    search(&mut app, "orbital");
    assert_eq!(top(&app).name, "Single-point energy, HOMO and LUMO");
    for (query, expected) in [
        ("s orbital", "s orbital"),
        ("p orbital", "p orbital"),
        ("Iridium (Ir)", "Iridium (Ir)"),
        ("IR", "Opt + freq"),
        (
            "Single-point energy, HOMO and LUMO",
            "Single-point energy, HOMO and LUMO",
        ),
        ("v", "Flip horizontal"),
    ] {
        search(&mut app, query);
        assert_eq!(top(&app).name, expected, "{query}");
    }
    app.tab.selected = vec![a];
    search(&mut app, "Ir");
    assert_eq!(top(&app).name, "Iridium (Ir)");
    app.tab.selected.clear();
    search(&mut app, "v");
    assert_eq!(top(&app).name, "Select tool");
    search(&mut app, "orbital");
    assert_ne!(top(&app).name, "Single-point energy, HOMO and LUMO");
    search(&mut app, "ir");
    assert_eq!(top(&app).name, "Iridium (Ir)");
}

#[test]
fn name_matches_outrank_synonym_and_description_matches() {
    let mut app = app();
    open(&mut app);
    let command =
        |name: &str, synonyms| Command::new(name, Category::Edit, "", synonyms, Run::Send(vec![]));
    // A whole synonym scores above a name prefix, but the name ranks first.
    let items = vec![command("Alpha", "wedge"), command("Big wedges", "")];
    assert!(search::score(&items[0], "wedge") > search::score(&items[1], "wedge"));
    let state = &mut app.commands;
    state.catalog = items.len();
    state.items = items;
    let _ = app.update(Message::Commands(Action::Query("wedge".into())));
    let ranked: Vec<_> = app
        .commands
        .ranked()
        .iter()
        .filter(|c| !matches!(c.run, Run::Name(_) | Run::Smiles(_)))
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(ranked[..2], ["Big wedges", "Alpha"]);
    // A shortcut key typed exactly ranks with the name matches.
    search(&mut app, "v");
    assert_eq!(top(&app).name, "Select tool");
}

#[test]
fn palette_search_accepts_british_spelling() {
    let mut app = app();
    search(&mut app, "color");
    let names: Vec<_> = app
        .commands
        .ranked()
        .iter()
        .map(|command| command.name.clone())
        .collect();
    assert!(names.iter().any(|name| name == "Color by origin"));

    search(&mut app, "colour");
    assert!(app.commands.ranked().iter().map(|c| &c.name).eq(&names));
    assert_eq!(
        search::normalize_spelling("Colour+CENTRE, grey favourite organise"),
        "color+center, gray favorite organize"
    );
}

#[test]
fn colour_name_matches_lead_even_without_a_reaction() {
    let mut app = app();
    assert!(app.tab.selected.is_empty());
    assert!(app.tab.doc.reactions.is_empty());
    search(&mut app, "colour");

    let origin = &app.commands.items[row(&app, "Color by origin")];
    assert!(app.command_unavailable(origin).is_some());
    let ranked = app.commands.ranked();
    let names: Vec<_> = ranked
        .iter()
        .filter(|command| !matches!(command.run, Run::Name(_)))
        .map(|command| command.name.as_str())
        .collect();
    assert!(names.iter().any(|name| !name.contains("Color")));
    assert!(
        names.iter().map(|name| !name.contains("Color")).is_sorted(),
        "{names:?}"
    );
}

#[test]
fn an_exact_saved_template_name_beats_its_normalized_spelling() {
    use reshiki::{rings::Preset, templates::Template};

    let mut app = app();
    app.templates.library.templates =
        [("Gray", Preset::Benzene), ("Grey", Preset::Cyclopentadiene)]
            .into_iter()
            .map(|(name, preset)| Template {
                id: format!("test:{name}"),
                group: "Rings".into(),
                name: name.into(),
                smiles: String::new(),
                keywords: vec![],
                low_rank_keywords: vec![],
                note: String::new(),
                locants: Default::default(),
                document: preset.document(42., false),
                anchor: Default::default(),
            })
            .collect();

    search(&mut app, "Grey");
    assert_eq!(top(&app).name, "Grey");
    let _ = app.update(Message::Commands(Action::Submit));
    assert_eq!(app.tab.doc.atoms.len(), 5, "{}", app.status);
}

#[test]
fn origin_ranks_reaction_coloring_first() {
    let mut app = app();
    search(&mut app, "origin");

    assert_eq!(top(&app).name, "Color by origin");
    assert!(app.command_unavailable(top(&app)).is_some());
}

#[test]
fn reaction_commands_use_the_reaction_chosen_in_roles_with_only_a_product_selected() {
    use crate::app::reactions::Action as ReactionAction;
    use reshiki::{
        document::Arrow,
        reactions::{self, Role},
    };

    let mut app = app();
    let reactant = app.tab.doc.add_atom("C", Point::default());
    let product = app.tab.doc.add_atom("C", Point::new(250., 0.));
    let other_reactant = app.tab.doc.add_atom("O", Point::new(0., 150.));
    let [arrow, other] = [0., 150.].map(|y| {
        let id = app.tab.doc.next_id();
        app.tab.doc.arrows.push(Arrow::new(
            id,
            Point::new(80., y),
            Point::new(180., y),
            Default::default(),
            Default::default(),
        ));
        id
    });
    reactions::assign(&mut app.tab.doc, arrow, &[reactant], Role::Reactant).unwrap();
    reactions::assign(&mut app.tab.doc, arrow, &[product], Role::Product).unwrap();
    reactions::assign(&mut app.tab.doc, other, &[other_reactant], Role::Reactant).unwrap();

    let _ = app.update(Message::Reaction(ReactionAction::Open));
    let _ = app.update(Message::Reaction(ReactionAction::Choose(arrow)));
    let _ = app.update(Message::Canvas(Edit::Select(vec![product])));
    assert_eq!(app.tab.selected, [product]);
    assert_eq!(app.reaction_arrow(), Some(arrow));
    for name in ["Preview reaction", "Color by origin"] {
        search(&mut app, name);
        assert_eq!(
            app.command_unavailable(&app.commands.items[row(&app, name)]),
            None,
            "{name}"
        );
    }
}

#[test]
fn xtb_reaction_commands_are_found_by_energy_and_barrier_keywords() {
    // Builds without the engine list no xTB commands at all.
    if !crate::app::xtb::available() {
        return;
    }
    let mut app = app();
    for (query, name) in [
        ("barrier", "Find transition state…"),
        ("activation", "Find transition state…"),
        ("reaction energy", "Reaction energy…"),
        ("thermochemistry", "Reaction energy…"),
        ("delta", "Reaction energy…"),
    ] {
        search(&mut app, query);
        let command = &app.commands.items[row(&app, name)];
        assert_eq!(command.need, Need::XtbReaction, "{query}");
    }
}

#[test]
fn xtb_reaction_commands_are_discoverable_and_use_shared_target_and_build_availability() {
    use crate::app::xtb::{self, ts};
    use reshiki::{document::Arrow, reactions::Reaction};
    use ts::review::Mode;

    let mut app = app();
    app.tab.doc = Default::default();
    let commands: Vec<_> = catalog::build(&app)
        .into_iter()
        .filter(|command| command.need == Need::XtbReaction)
        .collect();
    if !xtb::available() {
        assert!(commands.is_empty(), "Builds without the engine hide them");
        return;
    }
    assert_eq!(
        commands
            .iter()
            .map(|command| command.name.as_str())
            .collect::<Vec<_>>(),
        ["Find transition state…", "Reaction energy…"]
    );
    for (command, transition_state) in commands.iter().zip([true, false]) {
        assert_eq!(command.category, Category::Analyze);
        let Run::Send(messages) = &command.run else {
            panic!("{} must send the shared review message", command.name);
        };
        assert!(matches!(
            messages.as_slice(),
            [Message::Xtb(xtb::Action::Ts(ts::Action::Review(mode, None)))]
                if matches!(mode, Mode::TransitionState) == transition_state
        ));
    }
    let unavailable = |app: &App| {
        commands
            .iter()
            .map(|command| app.command_unavailable(command))
            .collect::<Vec<_>>()
    };
    let no_target = "Select one reaction arrow or use a drawing with one reaction";
    assert_eq!(
        unavailable(&app),
        vec![Some(xtb::unavailable().unwrap_or(no_target)); 2]
    );

    let arrows = [0., 100.].map(|y| {
        let id = app.tab.doc.next_id();
        app.tab.doc.arrows.push(Arrow::new(
            id,
            Point::new(0., y),
            Point::new(100., y),
            Default::default(),
            Default::default(),
        ));
        id
    });
    app.tab.selected = vec![arrows[1]];
    assert_eq!(unavailable(&app), vec![xtb::unavailable(); 2]);
    app.tab.busy = true;
    assert_eq!(
        unavailable(&app),
        vec![Some(xtb::unavailable().unwrap_or("Wait for the current task to finish")); 2]
    );
    app.tab.busy = false;
    app.tab.selected.clear();
    app.tab.doc.reactions = vec![Reaction::new(arrows[0])];
    assert_eq!(unavailable(&app), vec![xtb::unavailable(); 2]);
    app.tab.doc.reactions.push(Reaction::new(arrows[1]));
    let _ = app.reaction_action(super::super::reactions::Action::Choose(arrows[0]));
    app.tab.selected.clear();
    assert_eq!(
        unavailable(&app),
        vec![Some(xtb::unavailable().unwrap_or(no_target)); 2]
    );
    app.tab.selected = vec![arrows[1]];
    assert_eq!(unavailable(&app), vec![xtb::unavailable(); 2]);
    app.tab.doc.arrows[1].purpose = reshiki::purpose::Purpose::Reference;
    assert_eq!(
        unavailable(&app),
        vec![Some(xtb::unavailable().unwrap_or(no_target)); 2]
    );
}

#[test]
fn page_home_and_end_move_the_selection() {
    for (key, step) in [
        (Named::PageDown, PAGE),
        (Named::PageUp, -PAGE),
        (Named::Home, isize::MIN),
        (Named::End, isize::MAX),
    ] {
        assert!(matches!(
            modal_key(&Key::Named(key), Modifiers::empty()),
            Some(Message::Commands(Action::Move(s))) if s == step
        ));
    }
    let mut app = app();
    search(&mut app, "ring");
    let last = app.commands.results.len() - 1;
    assert!(last > 2 * PAGE as usize);
    let mut step = |step| {
        let _ = app.update(Message::Commands(Action::Move(step)));
        app.commands.selected
    };
    assert_eq!(step(PAGE), PAGE as usize);
    assert_eq!(step(PAGE), 2 * PAGE as usize);
    assert_eq!(step(-PAGE), PAGE as usize);
    assert_eq!(step(isize::MAX), last);
    assert_eq!(step(PAGE), last, "stops at the end");
    assert_eq!(step(isize::MIN), 0);
    assert_eq!(step(-PAGE), 0, "stops at the start");
}

#[test]
fn matched_letters_are_emphasised() {
    let marks = |name, query| -> String {
        matched(name, query)
            .into_iter()
            .map(|m| if m { '^' } else { ' ' })
            .collect()
    };
    assert_eq!(marks("Double bond", "bond"), "       ^^^^");
    assert_eq!(marks("Double bond", "do bo"), "^^     ^^  ");
    assert_eq!(marks("Thiophene", "phen"), "    ^^^^ ");
    assert_eq!(marks("Solid wedge bond", "wdg"), "      ^ ^^      ");
    assert_eq!(marks("Ångström Ölefin", "öle"), "         ^^^   ");
    assert_eq!(marks("Benzene", "x"), "       ");
    assert_eq!(marks("Invert selection", "inverse"), " ".repeat(16));
    let spans = name_spans("Double bond", "bond");
    let text: Vec<_> = spans.iter().map(|s| s.text.as_ref()).collect();
    assert_eq!(text, ["Double ", "bond"]);
    assert!(spans[0].font.is_none() && spans[1].font.is_some());
    // A match inside a word is split off with a word joiner.
    let spans = name_spans("Bring bond forward", "ring");
    let text: Vec<_> = spans.iter().map(|s| s.text.as_ref()).collect();
    assert_eq!(text, ["B\u{2060}", "ring", " bond forward"]);
}

/// The document after `query` runs on a selected benzene, and after `message`
/// does the same directly; each palette run is one Undo step.
fn ran_as(query: &str, message: Message) -> (Document, Document) {
    let selected = |app: &mut App| {
        app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
        app.tab.selected = app.tab.doc.all_ids();
        app.sync_numeric_transforms();
    };
    let mut app = app();
    selected(&mut app);
    let before = app.tab.doc.clone();
    run(&mut app, query);
    assert!(!app.commands.open, "{query} ran");
    let after = app.tab.doc.clone();
    assert_ne!(after, before, "{query} changed the drawing");
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before, "{query} is one undo step");
    let mut direct = self::app();
    selected(&mut direct);
    let _ = direct.update(message);
    (after, direct.tab.doc)
}

#[test]
fn command_word_prefixes_take_a_value() {
    use reshiki::editing::Transform;
    // ReShiki Lite tilts only drawings with a model.
    let offered = |query: &str| !LITE || !query.starts_with("ti");
    for (query, message) in [
        ("rot 30", Message::Transform(Transform::Rotate(30.))),
        ("rotate ccw 30", Message::Transform(Transform::Rotate(-30.))),
        ("rotate cw 30", Message::Transform(Transform::Rotate(30.))),
        ("tilt up 20", Message::Transform(Transform::TiltX(-20.))),
        ("tilt down 20", Message::Transform(Transform::TiltX(20.))),
        ("tilt left 20", Message::Transform(Transform::TiltY(20.))),
        ("ti ri 20", Message::Transform(Transform::TiltY(-20.))),
        ("tilt x -15", Message::Transform(Transform::TiltX(-15.))),
        ("tilt y 15", Message::Transform(Transform::TiltY(15.))),
    ]
    .into_iter()
    .filter(|(query, _)| offered(query))
    {
        let (palette, direct) = ran_as(query, message);
        assert_eq!(palette, direct, "{query}");
    }
    // Scale goes through the Scale field: relative and uniform.
    use crate::app::numeric_transforms::{Action as Numeric, Field};
    let (palette, direct) = ran_as(
        "scale 150",
        Message::NumericTransform(Numeric::Input(Field::Scale, "150".into())),
    );
    let width = |doc: &Document| {
        let (lo, hi) = reshiki::scene::selection_bounds(doc, &doc.all_ids()).unwrap();
        hi.x - lo.x
    };
    assert!((width(&palette) / width(&direct) - 1.5).abs() < 1e-3);

    // With nothing selected, the row still ranks first, greyed, instead of a
    // chemical name.
    let mut app = app();
    for query in ["rot 30", "tilt up 20", "scale 150"]
        .into_iter()
        .filter(|query| offered(query))
    {
        search(&mut app, query);
        assert!(app.command_unavailable(top(&app)).is_some(), "{query}");
        assert!(
            !app.commands
                .ranked()
                .iter()
                .any(|c| matches!(c.run, Run::Name(_))),
            "{query}"
        );
    }
    // Scale greys out, with the field's reason, for a molecule shown only in 3D.
    let (doc, molecule, _) = crate::canvas::tilt::shown(reshiki::models3d::Display::ThreeD);
    app.tab.doc = doc;
    app.tab.selected = molecule.to_vec();
    search(&mut app, "scale 150");
    assert_eq!(
        app.command_unavailable(top(&app)),
        Some(crate::app::numeric_transforms::RESIZE_SHOWN_IN_3D)
    );
    let mut app = self::app();
    let named = |app: &App, query| catalog::parameterised(app, query).map(|c| c.name);
    assert_eq!(named(&app, "tilt up 20").unwrap(), "Tilt selection up 20°");
    assert_eq!(named(&app, "zo 150").unwrap(), "Zoom to 150%");
    assert_eq!(named(&app, "ri 7").unwrap(), "Insert 7-membered ring");
    assert_eq!(named(&app, "el pd").unwrap(), "Element Pd");
    assert_eq!(named(&app, "font 12").unwrap(), "Font size 12 pt");
    for query in ["bond length 14", "bond len 14"] {
        assert_eq!(named(&app, query).unwrap(), "New bond length 14 pt");
        assert_eq!(
            catalog::parameterised(&app, query).unwrap().detail,
            "For bonds you draw next; use scale to resize the drawing"
        );
    }
    assert_eq!(named(&app, "chain 5").unwrap(), "Chain tool with 5 atoms");
    // One letter is too short to pick a command word.
    assert!(named(&app, "r 30").is_none());
    run(&mut app, "zo 150");
    assert!((app.tab.camera.zoom - 1.5).abs() < 1e-4);
    // "ch" is charge, whose value fits, and its row ranks first.
    let (a, _) = ethane(&mut app);
    app.tab.selected = vec![a];
    search(&mut app, "ch -1");
    assert_eq!(top(&app).name, "Set charge to -1");
    let _ = app.update(Message::Commands(Action::Submit));
    assert_eq!(app.tab.doc.atom(a).unwrap().charge, -1);
}

#[test]
fn out_of_range_font_sizes_stay_first_and_leave_the_document_and_input_untouched() {
    let mut app = app();
    let id = app.tab.doc.next_id();
    app.tab.doc.annotations.push(reshiki::document::Annotation {
        background: None,
        angle: 0.,
        id,
        position: Point::default(),
        text: "Caption".into(),
        format: Default::default(),
    });
    app.tab.selected = vec![id];
    let before = app.tab.doc.clone();
    let input = app.tab.font_size_input.clone();
    for size in [-1, 0, 3, 145] {
        search(&mut app, &format!("font size {size}"));
        assert_eq!(top(&app).name, format!("Font size {size} pt"));
        assert_eq!(
            app.command_unavailable(top(&app)),
            Some("Enter a font size from 4 to 144 pt")
        );
        assert!(
            !app.commands
                .ranked()
                .iter()
                .any(|row| matches!(row.run, Run::Name(_)))
        );
        let _ = app.update(Message::Commands(Action::Submit));
        assert!(app.commands.open && app.error);
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.font_size_input, input);
        assert!(!app.tab.history.can_undo());
    }
    for size in [4, 12, 144] {
        search(&mut app, &format!("font size {size}"));
        assert!(app.command_unavailable(top(&app)).is_none());
    }
    run(&mut app, "font size 12");
    assert!(!app.commands.open);
    assert_eq!(app.tab.doc.annotations[0].format.style.size_pt, 12.);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn blocked_value_rows_keep_an_active_caption_draft_uncommitted() {
    use crate::app::inline_text;
    use iced::widget::text_editor::{Action as Input, Edit};

    let mut app = app();
    let _ = app.update(Message::InlineText(inline_text::Action::Begin(
        None,
        Point::default(),
    )));
    let _ = app.update(Message::CaptionAction(Input::Edit(Edit::Paste(
        std::sync::Arc::new("Caption".into()),
    ))));
    let before = app.tab.doc.clone();
    let input = app.tab.font_size_input.clone();
    for query in ["font size 3", "ring 2", "chain 600"] {
        search(&mut app, query);
        let index = app.commands.results[0];
        for action in [Action::Submit, Action::Run(index)] {
            let _ = app.update(Message::Commands(action));
            assert!(app.commands.open && app.error);
            assert_eq!(app.tab.doc, before);
            assert_eq!(app.tab.font_size_input, input);
            assert!(app.tab.inline_text.is_some());
            assert_eq!(app.tab.caption, "Caption");
            assert!(!app.tab.history.can_undo());
        }
    }
}

#[test]
fn out_of_range_ring_and_chain_sizes_stay_first_and_do_nothing() {
    let mut app = app();
    let before = app.tab.doc.clone();
    let tool = app.tool;
    let input = app.tab.chain_atoms_input.clone();
    let chain_reason = format!("Chains have 1 to {} atoms", reshiki::chains::MAX_ATOMS);
    for (query, name, reason) in [
        (
            "ring 2",
            "Insert 2-membered ring",
            "Rings have 3 to 8 atoms",
        ),
        (
            "ring 9",
            "Insert 9-membered ring",
            "Rings have 3 to 8 atoms",
        ),
        (
            "ring 3.5",
            "Insert 3.5-membered ring",
            "Rings have 3 to 8 atoms",
        ),
        ("chain 0", "Chain tool with 0 atoms", chain_reason.as_str()),
        (
            "chain 600",
            "Chain tool with 600 atoms",
            chain_reason.as_str(),
        ),
    ] {
        search(&mut app, query);
        assert_eq!(top(&app).name, name);
        assert_eq!(app.command_unavailable(top(&app)), Some(reason));
        assert!(
            !app.commands
                .ranked()
                .iter()
                .any(|row| matches!(row.run, Run::Name(_)))
        );
        let _ = app.update(Message::Commands(Action::Submit));
        assert!(app.commands.open && app.error);
        assert_eq!(app.status, reason);
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tool, tool);
        assert_eq!(app.tab.chain_atoms_input, input);
        assert!(!app.tab.history.can_undo());
    }
    run(&mut app, "ring 7");
    assert!(!app.commands.open);
    assert_eq!(app.tab.doc.atoms.len(), before.atoms.len() + 7);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    run(&mut app, "chain 5");
    assert!(!app.commands.open);
    assert_eq!(app.tool, Tool::Chain(reshiki::chains::ChainMode::Straight));
    assert_eq!(app.tab.chain_drawing.atoms, Some(5));
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn full_turn_commands_preserve_the_document_and_redo() {
    let mut app = app();
    let (a, b) = ethane(&mut app);
    app.tab.selected = vec![a, b];
    let before = app.tab.doc.clone();
    run(&mut app, "rot 30");
    let rotated = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(app.tab.history.can_redo());

    for query in ["rot 360", "rot -360", "rot 720", "rot -720", "rot 0"] {
        let revision = app.tab.revision;
        run(&mut app, query);
        assert_eq!(app.tab.doc, before, "{query}");
        assert_eq!(app.tab.revision, revision, "{query}");
        assert!(!app.tab.history.can_undo(), "{query}");
        assert!(app.tab.history.can_redo(), "{query}");
        assert_eq!(app.status, "No transform needed", "{query}");
    }
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, rotated);
}

#[test]
fn ring_presets_have_tools_and_loose_words_find_them() {
    let mut app = app();
    for query in [
        "ben to",
        "benzene tool",
        "bnz tool",
        "benzne tool",
        "to ben",
    ] {
        search(&mut app, query);
        assert_eq!(top(&app).name, "Benzene tool", "{query}");
    }
    // Letters may span words; the Bt group still ranks first for its name.
    search(&mut app, "bt");
    assert_eq!(top(&app).name, "Bt");
    row(&app, "Benzene tool");
    run(&mut app, "ben to");
    assert_eq!(app.tool, Tool::RingPreset(reshiki::rings::Preset::Benzene));
    for (query, preset) in [
        (
            "cyclopentadiene tool",
            reshiki::rings::Preset::Cyclopentadiene,
        ),
        ("chair up tool", reshiki::rings::Preset::ChairUp),
        ("chair down tool", reshiki::rings::Preset::ChairDown),
        ("haworth five tool", reshiki::rings::Preset::HaworthFive),
        ("haworth six tool", reshiki::rings::Preset::HaworthSix),
    ] {
        run(&mut app, query);
        assert_eq!(app.tool, Tool::RingPreset(preset), "{query}");
    }
    // Short words and abbreviations find their rows.
    search(&mut app, "rotate ccw");
    assert!(top(&app).name.ends_with("counterclockwise"));
    // Exact queries keep their first result.
    for (query, name) in [
        ("ring", "Ring tool"),
        ("v", "Select tool"),
        ("benzene", "Benzene"),
        ("lasso", "Lasso tool"),
    ] {
        search(&mut app, query);
        assert_eq!(top(&app).name, name, "{query}");
    }
}

#[cfg(feature = "desktop-lite")]
#[test]
fn desktop_lite_hides_unavailable_studio_and_calculation_commands() {
    let mut app = app();
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    app.set_selection(app.tab.doc.all_ids());
    let entries = crate::app::help::registry::entries();
    for name in [
        "New blank Studio",
        "Edit selection in 3D Studio",
        "Run current setup",
    ] {
        assert!(entries.iter().all(|entry| entry.name != name));
    }
    for query in ["studio", "New blank Studio", "Edit selection in 3D Studio"] {
        search(&mut app, query);
        assert!(app.commands.hidden_query && app.commands.current().is_none());
    }
}

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn studio_search_offers_linked_and_blank_tabs() {
    use crate::app::studio3d::Action as Studio;

    let mut app = app();
    search(&mut app, "studio");
    assert_eq!(top(&app).name, "New blank Studio");
    let _ = app.update(Message::Commands(Action::Close));
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    app.set_selection(app.tab.doc.all_ids());
    let source = app.tab.doc.clone();
    search(&mut app, "studio");
    assert_eq!(app.commands.query, "studio");
    assert!(matches!(&top(&app).run, Run::Send(messages)
        if matches!(messages.as_slice(), [Message::Studio3d(Studio::OpenLinkedFromSelection)])));
    assert_eq!(app.commands.ranked()[1].name, "New blank Studio");
    let _ = app.update(Message::Commands(Action::Submit));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(
        studio.has_destination(),
        "the Studio is linked to the drawing"
    );
    assert_eq!(app.tabs.background[0].doc, source);
    let saved = studio.to_recovery_json().unwrap();
    let value: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert!(value["structure"]["atoms"].as_array().unwrap().len() >= 6);
}

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn studio_search_explains_read_only_frames_before_running_edits() {
    use crate::app::studio3d::{Action as Studio, Preset, prepare_import};
    let mut app = app();
    let xyz = "2\nFirst\nH 0 0 0\nH 0.74 0 0\n2\nSecond\nH 0 0 0\nH 0.76 0 0\n";
    let _ = app.studio3d_action(Studio::OpenNewTab);
    let _ = app.studio3d_action(Studio::ImportedFile(
        app.tab.id,
        prepare_import("pair.xyz".into(), xyz).map(Some),
    ));
    let _ = app.studio3d_action(Studio::ScrubTrajectory(1));
    let _ = app.update(Message::SelectAll);
    let _ = app.update(Message::Copy(false));
    let blocked = |app: &App, name| app.command_unavailable(&app.commands.items[row(app, name)]);
    open(&mut app);
    for name in ["Delete", "Paste atoms"] {
        assert!(
            blocked(&app, name).is_some_and(|reason| reason.contains("working structure")),
            "{name}"
        );
    }
    for name in ["Measure", "Copy atoms", "Copy XYZ"] {
        assert_eq!(blocked(&app, name), None);
    }
    let _ = app.update(Message::Commands(Action::Close));
    let _ = app.studio3d_action(Studio::ReturnToWorkingStructure);
    let _ = app.update(Message::SelectAll);
    open(&mut app);
    for name in ["Delete", "Paste atoms"] {
        assert_eq!(blocked(&app, name), None);
    }
    let _ = app.update(Message::Commands(Action::Close));
    let _ = app.studio3d_action(Studio::LoadPreset(Preset::Silicon));
    open(&mut app);
    assert!(blocked(&app, "Paste atoms").unwrap().contains("slab"));
}

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn studio_search_excludes_drawing_catalog_and_dynamic_insertions() {
    let mut app = app();
    run(&mut app, "New blank Studio");
    assert!(app.active_is_studio3d());
    let before = app.tab.doc.clone();
    open(&mut app);
    for name in ["Benzene", "Clean up", "Export panel", "Use 2D drawing mode"] {
        assert!(!app.commands.catalog().iter().any(|c| c.name == name));
    }
    for name in [
        "Import structure…",
        "Measure",
        "Analyze",
        "Copy XYZ",
        "Copy atoms",
        "Paste atoms",
        "Save structure",
    ] {
        row(&app, name);
    }
    for query in [
        "benzene",
        "CCO",
        "rot 30",
        "e other",
        "element Pd",
        "charge -1",
        "ring 7",
    ] {
        let _ = app.update(Message::Commands(Action::Query(query.into())));
        assert_eq!(app.commands.items.len(), app.commands.catalog, "{query}");
    }
    assert_eq!(app.tab.doc, before);
}

#[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
#[test]
fn studio_file_aliases_capture_the_active_structure_and_setup() {
    use crate::app::studio3d::{Action as Studio, InputField};

    for alias in ["w", "sav", "saveas"] {
        let mut app = app();
        app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
        app.set_selection(app.tab.doc.all_ids());
        run(&mut app, "studio");
        let _ = app.update(Message::Studio3d(Studio::InputField(
            InputField::Method,
            "HF-test".into(),
        )));
        assert!(app.dirty());
        search(&mut app, alias);
        assert!(matches!(&top(&app).run, Run::Send(messages)
            if matches!((alias, messages.as_slice()), ("w", [Message::Save]) | ("sav" | "saveas", [Message::SaveAs]))));
        for name in ["Studio Audit", "Studio Audit.rsk3d"] {
            let query = format!(":{alias} {name}");
            let _ = app.update(Message::Commands(Action::Query(query)));
            assert!(matches!(&top(&app).run, Run::SaveAs(name) if name == "Studio Audit.rsk3d"));
        }
        let task = app.update(Message::Commands(Action::Submit));
        assert!(!app.commands.open);
        assert!(task.units() > 0);
        assert_eq!(app.file_io.saving_tab, Some(app.tab.id));
        // Simulate the picker's reply for the initial geometry. Only the Studio
        // save path captures the changed input setup before opening the picker.
        let _ = app.update(Message::Studio3d(Studio::SavedStudioDoc(
            app.tab.id,
            1,
            Ok(Some((
                "Studio Audit.rsk3d".into(),
                crate::app::files::watch::Fingerprint::exact(b"saved"),
            ))),
        )));
        assert!(!app.dirty(), "{alias} saved the Studio setup");
    }
}

#[test]
fn named_file_aliases_keep_the_complete_suggested_native_name() {
    let mut app = app();
    for alias in ["w", "sav", "saveas"] {
        for (typed, expected) in [
            ("Foo", "Foo.rsk"),
            ("save", "save.rsk"),
            ("file", "file.rsk"),
            ("My Drawing", "My Drawing.rsk"),
            ("Foo.RSK", "Foo.RSK"),
            ("Legacy.reshiki", "Legacy.reshiki"),
            ("Legacy.MORUNO", "Legacy.MORUNO"),
            ("Foo.cdxml", "Foo.cdxml.rsk"),
        ] {
            search(&mut app, &format!(":{alias} {typed}"));
            assert!(
                matches!(&top(&app).run, Run::SaveAs(name) if name == expected),
                "{alias} {typed}: {:?}",
                top(&app).run
            );
            assert!(top(&app).detail.contains(expected));
        }
    }
    for alias in ["e", "edit"] {
        for (typed, expected) in [
            ("My Drawing.RSK", "My Drawing.RSK"),
            ("drawing", "drawing.rsk"),
        ] {
            search(&mut app, &format!(":{alias} {typed}"));
            assert!(matches!(&top(&app).run, Run::OpenNamed(name) if name == expected));
        }
    }
    search(&mut app, "w foo");
    assert!(matches!(&top(&app).run, Run::SaveAs(name) if name == "foo.rsk"));
    let task = app.update(Message::Commands(Action::Submit));
    assert!(!app.commands.open);
    assert!(app.file_io.saving, "the named command requests a save");
    assert!(
        task.units() > 0,
        "the Save As dialog is requested, not polled"
    );
}

#[test]
fn unnamed_file_aliases_keep_the_existing_save_and_open_actions() {
    let mut app = app();
    app.tab.path = Some("My Drawing.rsk".into());
    for alias in ["w", "sav", "saveas", "e", "edit"] {
        search(&mut app, alias);
        let Run::Send(messages) = &top(&app).run else {
            panic!("An unnamed file alias uses the existing action: {alias}");
        };
        let matches = match alias {
            "w" => matches!(messages.as_slice(), [Message::Save]),
            "sav" | "saveas" => matches!(messages.as_slice(), [Message::SaveAs]),
            _ => matches!(messages.as_slice(), [Message::Open]),
        };
        assert!(matches, "{alias}");
    }
    assert_eq!(
        app.drawing_save_target(true),
        (None, "My Drawing.rsk".into())
    );
    assert_eq!(
        app.drawing_save_target(false),
        (Some("My Drawing.rsk".into()), "My Drawing.rsk".into())
    );
    run(&mut app, "w");
    assert!(app.file_io.saving, "bare :w still requests Save");
}

#[test]
fn named_edit_without_a_saved_drawing_reports_its_missing_neighbor() {
    let mut app = app();
    ethane(&mut app);
    let before = app.tab.doc.clone();
    run(&mut app, ":edit Neighbor");
    assert!(!app.commands.open);
    assert_eq!(
        app.status,
        "Neighbor.rsk not found next to the current drawing"
    );
    assert!(app.error);
    assert_eq!(app.tab.doc, before);
    assert!(app.tab.path.is_none());
    assert!(app.tabs.background.is_empty());
    assert_eq!(app.open_drawing_named("Neighbor".into()).units(), 0);
}

#[tokio::test]
async fn named_edit_opens_the_native_file_next_to_the_current_drawing() {
    let directory = tempfile::tempdir().unwrap();
    let current = directory.path().join("Current.rsk");
    for (alias, typed, filename) in [
        ("e", "Neighbor", "Neighbor.rsk"),
        ("edit", "My Drawing.RSK", "My Drawing.RSK"),
        ("e", "Legacy.moruno", "Legacy.moruno"),
    ] {
        let mut app = app();
        ethane(&mut app);
        app.tab.path = Some(current.clone());
        let before = app.tab.doc.clone();
        let neighbor = directory.path().join(filename);
        let mut document = Document::default();
        document.add_atom("O", Point::default());
        std::fs::write(&neighbor, document.file_json().unwrap()).unwrap();
        search(&mut app, &format!(":{alias} {typed}"));
        let task = app.update(Message::Commands(Action::Submit));
        assert!(!app.commands.open);
        let _ = app.update(file_completion(task).await);
        assert_eq!(app.tab.path, Some(neighbor));
        assert_eq!(app.tab.doc.atoms.len(), 1);
        assert_eq!(app.tab.doc.atoms[0].element, "O");
        assert!(!app.error);
        assert_eq!(app.tabs.background.len(), 1);
        assert_eq!(app.tabs.background[0].doc, before);
    }
}

async fn file_completion(task: Task<Message>) -> Message {
    use iced::futures::StreamExt;

    let mut stream = iced_runtime::task::into_stream(task).expect("Read the named drawing");
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(Message::Tab(id, message)) = action
            && matches!(message.as_ref(), Message::FilePrepared(_))
        {
            return Message::Tab(id, message);
        }
    }
    panic!("A named edit completes through the existing file-open path");
}

#[test]
fn missing_named_edit_reports_the_requested_name_without_opening_a_dialog() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = app();
    ethane(&mut app);
    let current = directory.path().join("Current.rsk");
    app.tab.path = Some(current.clone());
    let before = app.tab.doc.clone();
    search(&mut app, ":e Missing");
    assert_eq!(app.update(Message::Commands(Action::Submit)).units(), 0);
    assert_eq!(
        app.status,
        "Missing.rsk not found next to the current drawing"
    );
    assert!(app.error);
    assert_eq!(app.tab.path, Some(current));
    assert_eq!(app.tab.doc, before);
    assert!(app.tabs.background.is_empty());
}

#[test]
fn molecular_properties_palette_reports_the_current_scope_and_reopens_its_section() {
    use crate::app::{InspectorTab, inspector};

    for (scope, expected) in [
        ("all", "C₂H₈O · 48.085 g/mol"),
        ("molecule", "C₂H₆ · 30.070 g/mol"),
        ("fragment", "CH₄ · 16.043 g/mol"),
        ("drawing", "C₂H₈O · 48.085 g/mol"),
    ] {
        let mut app = app();
        let (a, b) = ethane(&mut app);
        let oxygen = app.tab.doc.add_atom("O", Point::new(200., 0.));
        app.tab.selected = match scope {
            "all" => vec![a, b, oxygen],
            "molecule" => vec![a, b],
            "fragment" => vec![a],
            _ => vec![],
        };
        // With no selection, hovering a molecule still analyzes the whole drawing.
        app.tab.hover = Some((Point::default(), app.tab.file_epoch));
        app.inspector_tab = InspectorTab::Export;
        app.inspector_open = false;
        let _ = app.inspector_action(inspector::Action::Section(
            inspector::Section::Molecule,
            false,
        ));
        let document = app.tab.doc.clone();
        let selected = app.tab.selected.clone();
        search(&mut app, "Molecular formula and properties");
        let index = row(&app, "Molecular formula and properties");
        let task = app.update(Message::Commands(Action::Run(index)));

        assert_eq!(
            app.status,
            format!("Molecular properties · {expected}"),
            "{scope}"
        );
        assert!(
            !app.error && !app.tab.busy,
            "{scope}: properties are immediate"
        );
        assert!(app.inspector_open && app.inspector_tab == InspectorTab::Properties);
        assert_eq!(
            app.tab.inspector_ui.expanded(inspector::Section::Molecule),
            Some(true)
        );
        assert!(task.units() > 0, "{scope}: reveal the molecular section");
        assert!(!app.commands.open);
        assert_eq!(
            app.tab.doc, document,
            "{scope}: analysis preserves the drawing"
        );
        assert_eq!(
            app.tab.selected, selected,
            "{scope}: analysis preserves its scope"
        );
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn header_analyze_retains_its_structure_check_status() {
    use crate::app::{InspectorTab, Job};
    use reshiki::engine::Response;

    let mut app = app();
    let (a, _) = ethane(&mut app);
    app.tab.selected = vec![a];
    app.inspector_tab = InspectorTab::Reactions;
    let _ = app.update(Message::Analyze);
    assert!(app.tab.busy);
    assert_eq!(app.status, "Checking drawing…");
    let _ = app.update(Message::EngineDone {
        revision: app.tab.revision,
        kind: Job::Analyze,
        result: Box::new(Ok(Response {
            document: None,
            analysis: Some(crate::app::tests::completed_analysis()),
            output: None,
            engine_version: "test".into(),
            warnings: vec![],
        })),
    });
    assert_eq!(app.status, "No chemistry errors found");
    assert_eq!(app.inspector_tab, InspectorTab::Reactions);
    assert!(!app.error && !app.tab.busy);
}

#[test]
fn automatic_mapping_palette_opens_the_review_and_reveals_a_ready_proposal() {
    use crate::app::{InspectorTab, inspector, reaction_mapping};
    use reshiki::{
        document::Arrow,
        reaction_mapping::{Budget, propose},
        reactions::{self, Role},
    };
    use std::sync::Arc;

    let mut app = app();
    let reactant = app.tab.doc.add_atom("C", Point::default());
    let product = app.tab.doc.add_atom("C", Point::new(250., 0.));
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        arrow,
        Point::new(80., 0.),
        Point::new(180., 0.),
        Default::default(),
        Default::default(),
    ));
    reactions::assign(&mut app.tab.doc, arrow, &[reactant], Role::Reactant).unwrap();
    reactions::assign(&mut app.tab.doc, arrow, &[product], Role::Product).unwrap();
    let _ = app.inspector_action(inspector::Action::Section(
        inspector::Section::AtomMaps,
        false,
    ));
    app.inspector_open = false;
    app.inspector_tab = InspectorTab::Properties;
    let document = app.tab.doc.clone();
    search(&mut app, "Map atoms automatically");
    let index = row(&app, "Map atoms automatically");
    let _ = app.update(Message::Commands(Action::Run(index)));
    assert!(app.inspector_open && app.inspector_tab == InspectorTab::Reactions);
    assert_eq!(
        app.tab.inspector_ui.expanded(inspector::Section::AtomMaps),
        Some(true)
    );
    assert!(app.tab.mapping.is_pending());
    assert!(app.tab.mapping.proposal().is_none());
    assert_eq!(app.status, "Finding atom correspondence…");

    // Complete the pending first job through the same Ready message its worker sends.
    let proposal = Arc::new(propose(&app.tab.doc, arrow, Budget::default()).unwrap());
    let task = app.update(Message::Mapping(reaction_mapping::Action::Ready(
        app.tab.file_epoch,
        1,
        Ok(proposal),
    )));
    assert!(!app.tab.mapping.is_pending());
    assert_eq!(
        app.tab.mapping.proposal().unwrap().pairs,
        [(reactant, product)]
    );
    assert_eq!(app.status, "Atom-map proposal ready to review");
    assert!(
        task.units() > 0,
        "Scroll to the proposal's Apply and Discard controls"
    );
    assert!(!app.error);
    assert!(app.inspector_open && app.inspector_tab == InspectorTab::Reactions);
    assert_eq!(
        app.tab.inspector_ui.expanded(inspector::Section::AtomMaps),
        Some(true)
    );
    assert_eq!(app.tab.doc, document);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn molecular_properties_palette_uses_attachment_composition() {
    let mut app = app();
    let fe = app.tab.doc.add_atom("Fe", Point::new(100., 100.));
    app.tab.doc.atom_mut(fe).unwrap().charge = 2;
    for position in [Point::new(20., 30.), Point::new(180., 170.)] {
        let endpoint = app.tab.doc.add_atom("C", position);
        app.tab.doc.add_bond(fe, endpoint, 1, "plain");
        app.tab.doc =
            reshiki::atom_text::apply(&app.tab.doc, endpoint, "Cp", reshiki::atom_text::Mode::Auto)
                .unwrap();
    }
    run(&mut app, "Molecular formula and properties");
    assert!(
        app.status.starts_with("Molecular properties · C₁₀H₁₀Fe · "),
        "{}",
        app.status
    );
    assert!(!app.error);
}

#[test]
fn chemical_name_format_command_requires_selected_text_boxes_and_undoes_once() {
    let mut app = app();
    let atom = app.tab.doc.add_atom("C", Point::default());
    app.tab.doc.annotations.push(reshiki::document::Annotation {
        background: None,
        angle: 0.,
        id: 2,
        position: Point::new(0., 50.),
        text: "N,N'-diethylmethanamine".into(),
        format: Default::default(),
    });
    app.tab.selected = vec![atom];
    search(&mut app, "Format as chemical name");
    assert_eq!(top(&app).name, "Format as chemical name");
    assert!(app.command_unavailable(top(&app)).is_some());
    app.tab.selected = vec![2];
    assert!(app.command_unavailable(top(&app)).is_none());
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Commands(Action::Submit));
    assert_eq!(app.tab.doc.annotations[0].text, "N,N′-diethylmethanamine");
    assert_eq!(app.tab.doc.annotations[0].format.spans.len(), 2);
    assert!(!app.commands.open && !app.error, "{}", app.status);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

/// Export and the toolbar label Save As with `files::SAVE_AS`; the palette
/// and Help use the same name.
#[test]
fn save_as_has_one_name_on_every_surface() {
    let names: Vec<_> = catalog::build(&app())
        .into_iter()
        .filter(|command| matches!(&command.run, catalog::Run::Send(m) if matches!(m[..], [Message::SaveAs])))
        .map(|command| command.name)
        .collect();
    assert_eq!(names, [super::super::files::SAVE_AS]);
    let help = super::super::help::registry::entries();
    let save = help
        .iter()
        .find(|entry| entry.description.contains("under a new name"))
        .unwrap();
    assert!(
        save.name
            .ends_with(&super::super::files::SAVE_AS.to_lowercase().replace('…', ""))
    );
}

#[test]
fn unified_palette_entry_points_keep_keys_and_commands_distinct() {
    let mut app = app();
    let atom = app.tab.doc.add_atom("C", Point::new(12., 34.));
    app.tab.selected = vec![atom];
    let drawing = app.tab.doc.clone();
    let _ = app.empty_context_key("?");
    assert!(app.help_open && !app.commands.open);
    assert!(!app.keyboard_drawing_active());
    let key = Key::Character("k".into());
    let message = super::super::help::modal_key(&key, Modifiers::COMMAND).unwrap();
    let _ = app.update(message);
    assert!(app.commands.open && !app.help_open);
    assert_eq!(app.commands.filter, None);
    let message = modal_key(&Key::Named(Named::F1), Modifiers::empty()).unwrap();
    let _ = app.update(message);
    assert!(app.help_open && !app.commands.open);
    assert_eq!(app.tab.doc, drawing);
    assert_eq!(app.tab.selected, [atom]);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn f6_stays_within_the_open_palette_and_leaves_modified_window_shortcuts_alone() {
    let key = Key::Named(Named::F6);
    for handler in [modal_key, super::super::help::modal_key] {
        assert!(matches!(
            handler(&key, Modifiers::empty()),
            Some(Message::Commands(Action::FocusActions(false)))
        ));
        assert!(matches!(
            handler(&key, Modifiers::SHIFT),
            Some(Message::Commands(Action::FocusActions(true)))
        ));
        for modifiers in [Modifiers::COMMAND, Modifiers::ALT, Modifiers::CTRL] {
            assert!(handler(&key, modifiers).is_none());
        }
    }
    assert!(crate::app::shortcuts::key_message(&key, &key, Modifiers::empty()).is_none());
    let mut app = app();
    assert_eq!(app.commands_action(Action::FocusActions(false)).units(), 0);
}

#[test]
fn repeated_search_shortcuts_keep_the_active_query_and_filter() {
    let mut app = app();
    search(&mut app, "bond");
    let _ = app.update(Message::Commands(Action::Filter(Some(Category::Edit))));
    for (key, modifiers) in [
        ("k", Modifiers::COMMAND),
        ("P", Modifiers::COMMAND | Modifiers::SHIFT),
    ] {
        let message = modal_key(&Key::Character(key.into()), modifiers).unwrap();
        assert!(matches!(message, Message::Commands(Action::FocusSearch)));
        let _ = app.update(message);
        assert!(app.commands.open && !app.help_open);
        assert_eq!(app.commands.query, "bond");
        assert_eq!(app.commands.filter, Some(Category::Edit));
    }
}

#[test]
fn fixed_palette_filters_cover_all_command_categories_and_keep_empty_results() {
    let mut app = app();
    open(&mut app);
    let groups = app.commands.categories();
    assert_eq!(
        groups.iter().map(|(_, count)| count).sum::<usize>(),
        app.commands.hits.len()
    );
    for index in &app.commands.hits {
        assert_eq!(
            groups
                .iter()
                .filter(|(category, _)| app.commands.in_category(*index, *category))
                .count(),
            1
        );
    }
    let _ = app.update(Message::Commands(Action::Query(
        "no_such_palette_entry_987654321".into(),
    )));
    let query = app.commands.query.clone();
    let all = app.commands.results.clone();
    let _ = app.update(Message::Commands(Action::Filter(Some(Category::File))));
    assert_eq!(app.commands.filter, Some(Category::File));
    assert!(app.commands.results.is_empty());
    let _ = app.update(Message::Commands(Action::Filter(Some(Category::Keys))));
    assert!(app.help_open && !app.commands.open);
    assert_eq!(app.help.query, query);
    assert!(app.help.results(app.help_contextual()).is_empty());
    let _ = app.update(Message::Commands(Action::Filter(None)));
    assert!(app.commands.open && !app.help_open);
    assert_eq!(app.commands.query, query);
    assert_eq!(app.commands.results, all);
}

#[test]
fn palette_footer_routes_replace_both_filters() {
    for keys in [false, true] {
        for examples in [false, true] {
            let mut app = app();
            let _ = app.update(if keys {
                Message::ToggleHelp
            } else {
                Message::Commands(Action::Open)
            });
            assert!(app.help_open || app.commands.open);
            let _ = app.update(if examples {
                Message::OpenShortcutExamples
            } else {
                Message::Updates(super::super::updates::Action::Show(true))
            });
            assert!(!app.help_open && !app.commands.open);
            assert_eq!(app.updates.open, !examples);
        }
    }
}

#[test]
fn drawing_commands_have_unique_palette_names() {
    let list = catalog::build(&app());
    for name in [
        "Figure layouts",
        "Make catalytic cycle",
        "Tidy catalytic cycle",
        "Remove from cycle",
        "Cycle: Clockwise",
        "Cycle: Counterclockwise",
        "Cycle step: Reversible",
        "Cycle step: Hide arrow",
        "Define as equipment piece…",
        "Connect…",
        "Equipment: Add clips to all joints",
        "Equipment: Detach",
        "Equipment: Update",
        "Equipment: Update all in drawing",
        "Add callout",
        "Wrap in panel",
        "Row with even gutters",
        "Column with even gutters",
        "Grid with even gutters",
        "Bring to front",
        "Send to back",
        "Shadow",
        "Graphic: Shaded",
        "Make arc",
        "Panel: Outline",
        "Panel: Title bar",
        "Panel: In border",
        "Panel: Rounded corners",
        "Panel: Square corners",
        "Panel: Split columns",
        "Panel: Split rows",
        "Panel: Fit to contents",
        "Panel: Clear contents",
        "Layout: Row",
        "Layout: Column",
        "Layout: Grid",
        "Layout: Start",
        "Layout: Center",
        "Layout: End",
        "Gradient: None",
        "Gradient: Linear",
        "Gradient: Radial",
        "Highlight style: Flat",
        "Highlight style: Soft glow",
        "Highlight style: Disc",
        "Fill effect: Flat",
        "Fill effect: Gradient",
        "Fill effect: Opacity",
        "Fill effect: Soft glow",
        "Fill effect: Disc",
        "Arrow body: Line",
        "Arrow body: Block",
        "Arrow body: Hollow block",
        "Arrow body: Chevron",
        "Arrow body: Gradient",
        "Arrow pattern: Solid",
        "Arrow pattern: Dashed",
        "Arrow pattern: Dotted",
        "Arrow pattern: Wavy",
        "Bold arrow",
        "Dashed arrow",
        "Hollow arrow",
        "Unequal equilibrium arrow",
        "Angled arrow",
        "Half arrow",
        "Block arrow",
        "Hollow block arrow",
        "Chevron arrow",
        "Gradient arrow",
        "Arc arrow",
        "Purpose: Chemistry",
        "Purpose: Reference",
        "Purpose: Illustration",
        "Preview reaction",
        "Color by origin",
        "Color by origin: Clear colors",
        "Color by origin: Mark new bonds",
        "Color by origin: Mark broken and changed bonds",
        "Color by origin: Fill new rings",
        "Color by origin: Legend",
    ] {
        assert_eq!(
            list.iter().filter(|command| command.name == name).count(),
            1,
            "{name} is in the palette exactly once"
        );
        let command = list
            .iter()
            .find(|command| command.name == name)
            .unwrap_or_else(|| panic!("Missing palette command: {name}"));
        let label = name.split_once(": ").map_or(name, |(_, label)| label);
        assert!(label.chars().count() <= 30, "{name}");
        assert!(
            command.detail.chars().count() <= 80,
            "{name}: {}",
            command.detail
        );
    }
}

#[test]
fn drawing_commands_send_the_same_actions_as_their_controls() {
    use crate::app::{cycles, equipment, equipment_authoring, figure_panels, palettes};
    use reshiki::highlights::HighlightStyle;

    let list = catalog::build(&app());
    let commands = [
        (
            "Make catalytic cycle",
            Message::Cycle(cycles::Action::Make),
            Need::MakeCycle,
        ),
        (
            "Tidy catalytic cycle",
            Message::Cycle(cycles::Action::Tidy),
            Need::Cycle,
        ),
        (
            "Define as equipment piece…",
            Message::EquipmentAuthoring(equipment_authoring::Action::Begin),
            Need::DefineEquipment,
        ),
        (
            "Connect…",
            Message::Equipment(equipment::Action::Connect),
            Need::Equipment,
        ),
        ("Add callout", Message::AddCallout, Need::Callout),
        (
            "Wrap in panel",
            Message::Figure(figure_panels::Action::Wrap),
            Need::Selection,
        ),
        (
            "Highlight style: Soft glow",
            Message::HighlightStyle(HighlightStyle::Glow),
            Need::Nothing,
        ),
    ]
    .into_iter()
    .map(|(name, message, need)| (name.to_owned(), message, need))
    .chain(palettes::arrow_options().into_iter().map(|option| {
        (
            option.command_name(),
            Message::Palette(option.action()),
            Need::Nothing,
        )
    }));
    for (name, message, need) in commands {
        let command = list.iter().find(|command| command.name == name).unwrap();
        assert_eq!(command.need, need, "{name}");
        let Run::Send(messages) = &command.run else {
            panic!("{name} must send its control’s message");
        };
        assert_eq!(
            format!("{messages:?}"),
            format!("{:?}", [message]),
            "{name}"
        );
    }
}

#[test]
fn defining_equipment_requires_an_idle_supported_vector_selection() {
    use reshiki::graphics::{Graphic, GraphicKind};

    let mut app = app();
    let command = catalog::build(&app)
        .into_iter()
        .find(|command| command.need == Need::DefineEquipment)
        .expect("the piece editor is discoverable without a selection");
    assert_eq!(command.category, Category::Edit);
    assert!(app.command_unavailable(&command).is_some());

    let mut shapes = Vec::new();
    for x in [0., 60.] {
        let id = app.tab.doc.next_id();
        app.tab.doc.graphics.push(Graphic::dragged(
            id,
            GraphicKind::Rectangle,
            Point::new(x, 0.),
            Point::new(x + 40., 50.),
            Default::default(),
            Default::default(),
            false,
        ));
        shapes.push(id);
    }
    app.tab.doc.group_selection(&shapes).unwrap();
    app.tab.selected = vec![shapes[0]];
    assert!(app.command_unavailable(&command).is_none());

    app.tab.doc.graphics[0].style.width_pt = 2.;
    assert_eq!(
        app.command_unavailable(&command),
        Some("Use 0.4 pt details or 0.6 pt outlines for equipment.")
    );
    app.tab.doc.graphics[0].style.width_pt = 0.6;

    app.tab.busy = true;
    assert_eq!(
        app.command_unavailable(&command),
        Some("Wait for the current task to finish")
    );
    app.tab.busy = false;
    let atom = app.tab.doc.add_atom("C", Point::new(150., 0.));
    app.tab.selected.push(atom);
    assert!(app.command_unavailable(&command).is_some());
    app.tab.selected = vec![shapes[0]];
    app.tab.doc.graphics[1].layer += 1;
    assert!(app.command_unavailable(&command).is_some());
}

#[test]
fn figure_layouts_opens_the_templates_collection() {
    use crate::app::{InspectorTab, template_library::Filter};
    let mut app = app();
    app.inspector_open = false;
    app.templates.query = "benzene".into();
    app.templates.filter = Filter::Favorites;

    run(&mut app, "Figure layouts");

    assert!(app.inspector_open);
    assert_eq!(app.inspector_tab, InspectorTab::Templates);
    assert_eq!(app.templates.collection, reshiki::templates::FIGURE_LAYOUTS);
    assert_eq!(app.templates.filter, Filter::All);
    assert!(app.templates.query.is_empty());
}

#[test]
fn tlc_plate_tool_is_discoverable_without_mutating_the_document() {
    let mut app = app();
    let before = app.tab.doc.clone();
    run(&mut app, "TLC plate tool");
    assert_eq!(
        app.tool,
        Tool::Graphic(reshiki::graphics::GraphicKind::TlcPlate)
    );
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.history.frames(), 0);
}

#[test]
fn drawing_mode_only_offers_model_commands_for_the_linked_selection() {
    let mut app = app();
    let (doc, modeled, plain) = crate::canvas::tilt::shown(reshiki::models3d::Display::Both);
    app.tab.doc = doc;
    app.appearance.drawing_focus = true;
    for (ids, visible) in [(plain.to_vec(), false), (modeled.to_vec(), true)] {
        app.set_selection(ids);
        open(&mut app);
        let listed = |name: &str| app.commands.catalog().iter().any(|c| c.name == name);
        assert!(!listed("New blank Studio"));
        assert_eq!(listed("Edit selection in 3D Studio"), visible && !LITE);
        for name in ["Show as 3D model", "Show as 2D and 3D"] {
            assert_eq!(listed(name), visible, "{name}");
        }
        let _ = app.update(Message::Commands(Action::Close));
    }
}

#[test]
fn drawing_mode_filters_fixed_and_typed_tilt_commands_only_in_plain_drawings() {
    let mut app = app();
    let (doc, modeled, plain) = crate::canvas::tilt::shown(reshiki::models3d::Display::Both);
    app.tab.doc = doc;
    app.appearance.drawing_focus = true;
    for (ids, visible) in [(modeled, true), (plain, true), (plain, false)] {
        if !visible {
            app.tab.doc.models.clear();
        }
        app.set_selection(ids.to_vec());
        search(&mut app, "Tilt up");
        for name in [
            "Tilt tool",
            "Tilt up",
            "Tilt down",
            "Tilt left",
            "Tilt right",
        ] {
            assert_eq!(
                app.commands.catalog().iter().any(|c| c.name == name),
                visible,
                "{name}"
            );
        }
        for query in ["tilt y 15", "ti up 20"] {
            let _ = app.update(Message::Commands(Action::Query(query.into())));
            assert_eq!(
                app.commands
                    .results
                    .iter()
                    .any(|&i| app.commands.items[i].name.starts_with("Tilt selection ")),
                visible,
                "{query}"
            );
        }
        let _ = app.update(Message::Commands(Action::Close));
    }
    let before = app.tab.doc.clone();
    let key = Key::Named(iced::keyboard::key::Named::ArrowUp);
    let shortcut =
        crate::app::shortcuts::key_message(&key, &key, Modifiers::ALT | Modifiers::SHIFT).unwrap();
    let _ = app.update(shortcut.clone());
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    let reason = if LITE {
        "with a 3D model"
    } else {
        "before tilting"
    };
    assert!(app.status.contains(reason), "{}", app.status);
    assert!(catalog::parameterised(&app, "rotate 15").is_some());
    if LITE {
        return;
    }
    app.appearance.drawing_focus = false;
    let _ = app.update(shortcut);
    assert_ne!(app.tab.doc, before);
    assert!(catalog::parameterised(&app, "tilt y 15").is_some());
}

#[test]
fn drawing_mode_enter_on_a_hidden_command_never_runs_a_fuzzy_match() {
    let mut app = app();
    if !LITE {
        run(&mut app, "Use 2D drawing mode");
    }
    run(&mut app, "Benzene");
    assert_eq!(app.tab.doc.atoms.len(), 6);
    let before = app.tab.doc.clone();
    let notes = app.appearance.iupac_style_notes;
    let frames = app.tab.history.frames();
    open(&mut app);
    for query in [
        "Tilt tool",
        "tilt tool",
        "  :tilt   TOOL ",
        "Tilt up",
        "Tilt down",
        ":TILT LEFT",
        "Tilt right",
        "tilt y 15",
        "ti up 20",
        "Show as 3D model",
        "Show as 2D and 3D",
        "Show as 2D from the 3D view",
        "Predict NMR",
        "Predict panel",
        if super::super::xtb::available() {
            "Force-field 3D model (MMFF94s)"
        } else {
            "3D optimize..."
        },
    ]
    .into_iter()
    .chain(
        ["Show all tools", "Use 2D drawing mode"]
            .into_iter()
            .filter(|_| LITE),
    ) {
        let _ = app.update(Message::Commands(Action::Query(query.into())));
        let _ = app.update(Message::Commands(Action::Submit));
        assert_eq!(app.tab.doc, before, "{query}");
        assert_eq!(app.tab.history.frames(), frames, "{query}");
        assert_eq!(app.appearance.iupac_style_notes, notes, "{query}");
        assert!(
            app.commands.open && app.commands.current().is_none(),
            "{query}"
        );
    }
    // A filter cannot bring back an unrelated insert. Editing the query
    // immediately restores ordinary fuzzy matching in the same palette.
    let _ = app.update(Message::Commands(Action::Query("Tilt tool".into())));
    let _ = app.update(Message::Commands(Action::Filter(Some(Category::Insert))));
    let _ = app.update(Message::Commands(Action::Submit));
    assert!(app.commands.open && app.commands.current().is_none());
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Commands(Action::Filter(None)));
    let _ = app.update(Message::Commands(Action::Query("zo in".into())));
    assert_eq!(top(&app).name, "Zoom in");
    let zoom = app.tab.camera.zoom;
    let _ = app.update(Message::Commands(Action::Submit));
    assert!(app.tab.camera.zoom > zoom);
    assert!(!app.commands.open);
}

#[test]
fn drawing_mode_keeps_drawing_commands_and_offers_a_way_back() {
    let mut app = app();
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    app.set_selection(app.tab.doc.all_ids());
    let before = app.tab.doc.clone();
    if !LITE {
        run(&mut app, "Use 2D drawing mode");
    }
    assert!(app.drawing_focus());
    assert!(
        app.context_commands()
            .iter()
            .all(|c| !c.label.contains("3D"))
    );
    open(&mut app);
    let listed = |name: &str| app.commands.catalog().iter().any(|c| c.name == name);
    assert_eq!(listed("Show all tools"), !LITE);
    for name in [
        "Molecular formula and properties",
        "Clean up",
        "Export panel",
    ] {
        assert!(listed(name), "{name}");
    }
    for name in [
        "Show as 3D model",
        "Tilt tool",
        "Predict NMR",
        "3D optimize…",
    ] {
        assert!(!listed(name), "{name}");
    }
    let _ = app.update(Message::Commands(Action::Close));
    let key = Key::Character("d".into());
    let shortcut =
        shortcuts::key_message(&key, &key, Modifiers::COMMAND | Modifiers::SHIFT).unwrap();
    let _ = app.update(shortcut);
    assert!(app.tab.optimization.is_none());
    let reason = if LITE { "ReShiki Lite" } else { "2D" };
    assert!(app.status.contains(reason), "{}", app.status);
    if !LITE {
        run(&mut app, "Show all tools");
        assert!(!app.drawing_focus());
        assert!(
            app.context_commands()
                .iter()
                .any(|c| c.label.contains("3D"))
        );
    }
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn ms_scissors_disables_drawing_history_and_removal_commands_until_done() {
    let mut app = app();
    let (atom, _) = ethane(&mut app);
    app.set_selection(vec![atom]);
    for tool in [Tool::MsScissors, Tool::Select] {
        let _ = app.update(Message::Tool(tool));
        for name in ["Undo", "Redo", "Delete", "Cut"] {
            search(&mut app, name);
            let command = &app.commands.items[row(&app, name)];
            let reason = app.command_unavailable(command);
            if tool == Tool::MsScissors {
                assert!(reason.is_some_and(|s| s.contains("MS Scissors")), "{name}");
            } else {
                assert_eq!(reason, None, "{name}");
            }
            let _ = app.update(Message::Commands(Action::Close));
        }
    }
}

#[test]
fn import_into_this_tab_is_discoverable_and_distinct_from_open() {
    let mut app = app();
    let list = catalog::build(&app);
    let matches: Vec<_> = list
        .iter()
        .filter(|command| command.name == "Import into this tab…")
        .collect();
    assert_eq!(matches.len(), 1);
    let import = matches[0];
    assert_eq!(import.category, Category::File);
    assert_eq!(import.need, Need::Nothing);
    assert!(import.name.chars().count() <= 30);
    assert!(import.detail.chars().count() <= 80);
    assert!(matches!(
        &import.run,
        Run::Send(messages)
            if matches!(
                messages.as_slice(),
                [Message::Imports(super::super::import::Action::Choose)]
            )
    ));

    let open_cmd = list
        .iter()
        .find(|command| command.name == "Open…")
        .expect("Open… stays in the palette");
    assert_eq!(open_cmd.category, Category::File);
    assert!(matches!(
        &open_cmd.run,
        Run::Send(messages) if matches!(messages.as_slice(), [Message::Open])
    ));

    for query in [
        "import into this tab",
        "import file",
        "import rsk",
        "import cdx",
        "import picture",
    ] {
        search(&mut app, query);
        assert_eq!(top(&app).name, "Import into this tab…", "{query}");
        let _ = app.update(Message::Commands(Action::Close));
    }
}

#[test]
fn print_command_remains_available_in_browser_and_keeps_assistant_excluded() {
    use crate::app::{InspectorTab, assistant, printing};
    use reshiki::printing::Scope;

    assert!(!catalog::browser_unavailable(&Message::Printing(
        printing::Action::Start(Scope::Document)
    )));
    assert!(!catalog::browser_unavailable(&Message::Printing(
        printing::Action::Start(Scope::Selection)
    )));
    assert!(catalog::browser_unavailable(&Message::Assistant(
        assistant::Action::Open
    )));
    assert!(catalog::browser_unavailable(&Message::Inspector(
        InspectorTab::Assistant
    )));

    let mut app = app();
    let list = catalog::build(&app);
    let print = list
        .iter()
        .find(|command| command.name == "Print…")
        .expect("Print… is listed in the palette");
    assert_eq!(print.category, Category::File);
    assert_eq!(print.need, Need::Nothing);
    assert_eq!(
        print.keys,
        shortcuts::label(&Message::Printing(printing::Action::Start(Scope::Document))).unwrap()
    );
    assert!(matches!(
        &print.run,
        Run::Send(messages)
            if matches!(
                messages.as_slice(),
                [Message::Printing(printing::Action::Start(Scope::Document))]
            )
    ));

    search(&mut app, "print");
    assert_eq!(top(&app).name, "Print…");
}

#[test]
fn saved_and_built_in_drawing_styles_apply_from_the_palette() {
    use reshiki::document_styles::Preset;
    let mut app = app();
    let mut lab = Preset::Nature.style();
    lab.name = "Lab 7".into();
    lab.font_size_pt = 13.;
    app.save_style(lab.clone()).unwrap();
    for (query, style) in [
        ("Drawing style: Lab 7", lab),
        ("Drawing style: RSC", Preset::Rsc.style()),
    ] {
        search(&mut app, query);
        assert_eq!(top(&app).name, query);
        let _ = app.update(Message::Commands(Action::Submit));
        assert_eq!(app.tab.doc.drawing_style, style);
    }
    app.delete_style("Lab 7").unwrap();
    assert!(
        catalog::build(&app)
            .iter()
            .all(|command| command.name != "Drawing style: Lab 7")
    );
}
