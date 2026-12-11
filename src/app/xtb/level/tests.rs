//! The drawing's calculation level: file round trip, defaults and labels.
use super::*;
use crate::app::xtb::Action as XtbAction;
use reshiki::document::{CALC_LEVEL, Document};
use reshiki::qcdata;

const WATER: Level = Level {
    method: XtbMethod::GXtb,
    solvent: Some("water"),
};

#[test]
fn the_button_names_the_level_without_the_gas_phase() {
    assert_eq!(
        WATER.button("Calculate reaction energy"),
        "Calculate reaction energy · g-xTB · water"
    );
    assert_eq!(
        Level::gas(XtbMethod::Gfn2Xtb).button("Calculate reaction energy"),
        "Calculate reaction energy · GFN2-xTB"
    );
    // GFN-FF has no solvent model, so its runs are in the gas phase.
    let force_field = Level {
        method: XtbMethod::GfnFf,
        ..WATER
    };
    assert_eq!(force_field.button("Calculate"), "Calculate · GFN-FF");
    assert_eq!(force_field.solvent(), None);
}

#[test]
fn methods_that_cannot_do_a_task_are_refused_with_a_reason() {
    assert_eq!(Use::Scan.refusal(XtbMethod::GfnFf), Some("no orbitals"));
    assert_eq!(
        Use::Barrier.refusal(XtbMethod::GfnFf),
        Some("no transition-state search")
    );
    assert_eq!(
        Use::Scheme.refusal(XtbMethod::GfnFf),
        Some("schemes run GFN2-xTB, g-xTB or ML potential")
    );
    assert_eq!(Use::Barrier.refusal(XtbMethod::Mlip), None);
    assert_eq!(Use::Scheme.refusal(XtbMethod::Mlip), None);
    assert_eq!(
        Use::Scan.refusal(XtbMethod::Mlip),
        Some("this scan runs GFN2-xTB only")
    );
    for method in METHODS {
        assert_eq!(Use::Energy.refusal(method), None, "{method:?}");
    }
    for task in [Use::Energy, Use::Barrier, Use::Scan, Use::Scheme] {
        assert_eq!(task.refusal(XtbMethod::Gfn2Xtb), None, "{task:?}");
    }
    // Capabilities agree: GFN-FF has neither orbitals nor a TS search.
    let capabilities = XtbMethod::GfnFf.capabilities();
    assert!(!capabilities.orbitals && !capabilities.transition_state);
}

#[test]
fn the_level_is_saved_in_the_file_and_reopens() {
    let mut doc = Document::default();
    doc.add_atom("C", Default::default());
    assert!(doc.file_version() < CALC_LEVEL);
    let bytes = doc.file_json().unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("calc_level"));
    let level = Level {
        method: XtbMethod::GXtb,
        solvent: Some("DMSO"),
    };
    doc.calc_level = Some(level.to_doc());
    // Only a drawing with a level needs the new format.
    assert_eq!(doc.file_version(), CALC_LEVEL);
    let reopened = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    assert_eq!(reopened.version, CALC_LEVEL);
    assert_eq!(
        reopened.calc_level.as_ref().map(Level::from_doc),
        Some(level)
    );
}

#[test]
fn a_file_with_an_unlisted_solvent_is_refused() {
    let doc = Document {
        calc_level: Some(reshiki::science::Level {
            method: XtbMethod::Gfn2Xtb,
            solvent: Some("seawater".into()),
        }),
        ..Default::default()
    };
    let error = Document::from_native_file(&doc.file_json().unwrap()).unwrap_err();
    assert!(error.contains("seawater"), "{error}");
}

#[test]
fn a_drawing_without_a_level_starts_from_the_cards_settings() {
    let (mut app, _) = App::new();
    assert_eq!(app.tab.doc.calc_level, None);
    assert_eq!(app.xtb_level(), Level::gas(XtbMethod::Gfn2Xtb));
    app.xtb.settings.method = XtbMethod::GXtb;
    app.xtb.settings.solvent = Some("water");
    assert_eq!(app.xtb_level(), WATER);
}

#[test]
fn a_chosen_level_stays_with_this_drawing_only() {
    let (mut app, _) = App::new();
    let _ = app.update(Message::Xtb(XtbAction::Level(WATER)));
    assert_eq!(app.tab.doc.calc_level, Some(WATER.to_doc()));
    // Choosing a level is no Undo step, and Undo leaves it alone.
    assert!(!app.tab.history.can_undo());
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("C", Default::default());
    app.changed(before);
    let gas = Level::gas(XtbMethod::Gfn2Xtb);
    let _ = app.update(Message::Xtb(XtbAction::Level(gas)));
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.atoms.is_empty());
    assert_eq!(app.xtb_level(), gas);
    // The Settings default for new drawings is untouched: a new drawing
    // starts from it, not from this drawing's choice.
    let _ = app.update(Message::Xtb(XtbAction::Level(WATER)));
    assert_eq!(app.xtb.settings.method, XtbMethod::Gfn2Xtb);
    assert_eq!(app.xtb.settings.solvent, None);
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.calc_level, None);
    assert_eq!(app.xtb_level(), Level::gas(XtbMethod::Gfn2Xtb));
}

#[test]
fn the_card_and_its_level_line_show_the_drawings_level() {
    let (mut app, _) = App::new();
    app.tab.doc.calc_level = Some(WATER.to_doc());
    let card = app.xtb_card_settings();
    assert_eq!((card.method, card.solvent), (WATER.method, WATER.solvent));
    // The card's own Method and Solvent change the drawing's level.
    let _ = app.update(Message::Xtb(XtbAction::Solvent(None)));
    assert_eq!(app.xtb_level(), Level::gas(XtbMethod::GXtb));
    let _ = app.update(Message::Xtb(XtbAction::Method(XtbMethod::GfnFf)));
    assert_eq!(
        app.tab.doc.calc_level,
        Some(Level::gas(XtbMethod::GfnFf).to_doc())
    );
}

#[test]
fn stored_results_match_only_their_own_level() {
    let settings = |method, solvent: Option<&str>| reshiki::qcdata::XtbSettings {
        method,
        conventions: Default::default(),
        solvent: solvent
            .map(|name| reshiki_xtb_jobs::method::solvent(qcdata::SolventModel::Alpb, name)),
        electronic_temperature_k: None,
        accuracy: None,
        max_iterations: None,
        scf_retries: vec![],
        gfnff: None,
        mlip: None,
        threads: None,
        convergence: None,
        fixed_atoms: vec![],
    };
    // xtb stores solvent names in lower case.
    let dmso = Level {
        method: XtbMethod::Gfn2Xtb,
        solvent: Some("DMSO"),
    };
    assert!(dmso.matches(&settings(XtbMethod::Gfn2Xtb, Some("DMSO"))));
    assert_eq!(Level::of(&settings(XtbMethod::Gfn2Xtb, Some("dmso"))), dmso);
    assert!(!dmso.matches(&settings(XtbMethod::Gfn2Xtb, None)));
    assert!(!dmso.matches(&settings(XtbMethod::GXtb, Some("DMSO"))));
    assert!(Level::gas(XtbMethod::Gfn2Xtb).matches(&settings(XtbMethod::Gfn2Xtb, None)));
}

/// At a 260 pt inspector the line stacks, so "GFN2-xTB" keeps a full-width
/// menu; wide, Method and Solvent share a row with Method the wider.
#[tokio::test]
async fn the_molecule_line_stacks_in_a_narrow_inspector() {
    use iced::advanced::{renderer::Headless, widget::operation};
    use iced::{Rectangle, Size};
    use iced_runtime::{UserInterface, user_interface::Cache};
    use reshiki::accessibility::Collect;

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let level = Level::gas(XtbMethod::Gfn2Xtb);
    let mut bounds = |width: f32| {
        let size = Size::new(width, 200.);
        let mut ui = UserInterface::build(
            molecule_line(level, None, None, true),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut collect = Collect::new(Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        let snapshot = collect.snapshot();
        let control = |id: &str| snapshot.nodes.iter().find(|n| n.id == id).expect(id).bounds;
        (control("xtb-level-method"), control("xtb-level-solvent"))
    };
    // The 260 pt inspector's content column, inside its padding and gutter.
    let (method, solvent) = bounds(228.);
    assert!(
        solvent.y >= method.y + method.height,
        "{method:?} {solvent:?}"
    );
    assert!(method.width >= 150., "GFN2-xTB needs room: {method:?}");
    assert_eq!(method.x, solvent.x);
    let (method, solvent) = bounds(360.);
    assert_eq!(method.y, solvent.y);
    assert!(
        method.width > solvent.width && solvent.width >= 90.,
        "{method:?} {solvent:?}"
    );
}
