//! The results palette after runs answered by hand, as in the card's tests.
use super::super::results::Evaluation;
use super::super::tests::{
    MOVED, START, duplicate_molecule, event, f32s, halocarbon, model, optfreq, optimized, send,
    water,
};
use super::super::{
    Action as XtbAction, CalcTask, Outcome, RunEvent as Event, RunReport as Report,
};
use super::*;
use crate::app::prompt::{Answer, Prompt};
use reshiki::document::Point;
use reshiki::geometry::Point3;

const MIDDLE: [[f64; 3]; 3] = [[0., 0., 0.005], [0.958, 0., 0.], [-0.24, 0.928, 0.]];

fn palette(app: &mut App, action: Action) {
    send(app, XtbAction::Palette(action));
}

/// A finished optimization through `frames`, the first being the start.
fn path(frames: &[&[[f64; 3]]]) -> Event {
    let energies: Vec<f64> = (0..frames.len())
        .map(|i| -5.06 - 0.005 * i as f64)
        .collect();
    let last = frames.last().expect("frames");
    Event::Done(Ok(std::sync::Arc::new(Report {
        engine: super::super::example_engine(),
        computed: {
            // An optimization's last compute carries the gradient.
            let mut computed =
                super::super::example_computed(*energies.last().expect("energies"), 0.05);
            computed.gradient = Some(vec![[0.; 3]; last.len()]);
            computed
        },
        energy: *energies.last().expect("energies"),
        converged: true,
        positions: last.to_vec(),
        steps: frames.len() - 1,
        optimizers: vec![reshiki_optimize::Method::Internal],
        evaluations: energies
            .iter()
            .map(|&energy| Evaluation {
                energy,
                scf_iterations: 6,
                seconds: 0.003,
            })
            .collect(),
        energies,
        path: frames
            .iter()
            .flat_map(|f| f.as_flattened())
            .copied()
            .collect(),
    })))
}

fn edit(app: &mut App, o: u64) {
    let before = app.tab.doc.clone();
    let carbon = app.tab.doc.add_atom("C", Point::new(40., 0.));
    app.tab.doc.add_bond(o, carbon, 1, "plain");
    app.changed(before);
}

#[test]
fn ir_export_completion_has_a_short_summary_and_path_details() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    let path = std::path::PathBuf::from(format!("/tmp/{}/spectrum.svg", "journal-".repeat(12)));
    let receipt = crate::app::figure_export::Prepared::new(
        vec![],
        "svg",
        None,
        vec![],
        crate::app::figure_export::Kind::Ir,
    )
    .completed(Ok(Some(path.clone())));
    let _ = app.update(receipt);
    let (summary, details) = app.status.split_once('\n').unwrap();
    assert_eq!(summary, "Exported spectrum.svg");
    assert!(summary.chars().count() <= 60);
    assert_eq!(details, path.to_string_lossy());
    assert!(!app.error);

    let error = format!("Could not create a temporary file at {}", path.display());
    palette(&mut app, Action::IrExported(Err(error.clone())));
    let (summary, details) = app.status.split_once('\n').unwrap();
    assert_eq!(summary, "Could not export the IR spectrum");
    assert_eq!(details, error);
    assert!(app.error);

    palette(&mut app, Action::Close);
    assert!(app.status.is_empty() && !app.error);
}

#[test]
fn a_finished_run_opens_the_palette_and_the_card_defers_to_it() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    assert!(app.xtb_palette_visible());
    let shown = app.xtb_shown().expect("the new result");
    assert!(!shown.stale);
    assert!(
        shown
            .method()
            .starts_with("GFN2-xTB · axtb 0.2.0 · gas phase · charge 0 · multiplicity 1 · "),
        "{}",
        shown.method()
    );
    let rows = shown.rows(None);
    let labels: Vec<_> = rows.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(
        &labels[..3],
        ["Total energy", "HOMO–LUMO gap", "Optimization"]
    );
    assert!(matches!(app.tab.xtb.outcome, Some(Outcome::Done { .. })));
    assert!(app.xtb_inspector_palette().is_some());

    palette(&mut app, Action::CopyMethods);
    assert_eq!(
        app.status,
        "Copied the methods text (BibTeX keys from ReShiki's xtb.bib)"
    );
    palette(&mut app, Action::CopyTable);
    assert!(app.status.starts_with("Copied 6 rows"), "{}", app.status);

    palette(&mut app, Action::Close);
    assert!(!app.xtb_palette_visible());
    assert!(app.xtb_bottom_palette().is_none());
    assert!(app.status.is_empty());
    palette(&mut app, Action::Show);
    assert!(app.xtb_palette_visible());

    // Move the results out of their default inspector card.
    palette(&mut app, Action::Dock);
    assert!(app.xtb_bottom_palette().is_some());
    assert!(app.xtb_inspector_palette().is_none());
    assert_eq!(app.inspector_tab, crate::app::InspectorTab::Predict);
}

fn charged_halocarbon() -> (App, u64) {
    use reshiki::qcdata::{AtomicCharges, ChargeScheme};

    let (mut app, carbon, start) = halocarbon();
    let Event::Done(Ok(mut report)) = optimized(&start, &start) else {
        unreachable!()
    };
    Arc::get_mut(&mut report).unwrap().computed.charges = Some(AtomicCharges {
        scheme: ChargeScheme::Cm5,
        values: vec![-0.561, 0.2805, -0.0001, 0.0, 0.2806],
    });
    event(&mut app, Event::Done(Ok(report)));
    (app, carbon)
}

#[test]
fn placing_charges_labels_drawn_atoms_in_one_undo_step() {
    use reshiki::scene::{Primitive, primitives};

    let (mut app, _) = charged_halocarbon();
    let shown = app.xtb_shown().expect("the new result");
    let ids: Vec<_> = shown.atoms.iter().flatten().copied().collect();
    assert_eq!(ids.len(), 4);
    assert_eq!(shown.atoms.last(), Some(&None));
    let before = app.tab.doc.clone();
    palette(&mut app, Action::PlaceCharges);
    assert_eq!(
        app.status,
        format!(
            "Placed 4 CM5 charges as atom labels · {} undoes",
            undo_key()
        )
    );
    let style = shift_label_style(&app.tab.doc);
    let drawing = primitives(&app.tab.doc);
    for (id, expected) in ids.into_iter().zip(["−0.56", "+0.28", "+0.00", "+0.00"]) {
        let label = app
            .tab
            .doc
            .atom(id)
            .unwrap()
            .display
            .number
            .as_ref()
            .unwrap();
        assert_eq!(label.text, expected);
        assert_eq!(label.offset, None);
        assert_eq!(label.style, style);
        assert!(
            drawing
                .iter()
                .any(|item| matches!(item, Primitive::Text { text, .. } if text == expected))
        );
    }
    let placed = app.tab.doc.atoms.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.status, "Undo Place charges");
    assert!(app.status.chars().count() <= 60);
    assert_eq!(app.tab.doc.atoms, before.atoms);
    assert!(app.xtb_shown().is_some_and(|shown| !shown.stale));
    let _ = app.update(Message::Redo);
    assert_eq!(app.status, "Redo Place charges");
    assert!(app.status.chars().count() <= 60);
    assert_eq!(app.tab.doc.atoms, placed);
    let _ = app.update(Message::Undo);
    edit(&mut app, before.atoms[0].id);
    palette(&mut app, Action::PlaceCharges);
    assert!(
        app.tab
            .doc
            .atoms
            .iter()
            .all(|atom| atom.display.number.is_none())
    );
}

#[test]
fn placing_charges_preserves_other_labels() {
    for (text, custom_style, offset) in [
        ("#3 · 7.21 ppm", false, None),
        ("#3", false, None),
        ("7.21", false, None),
        // A negative NMR shift as write_labels writes it.
        ("-0.25", false, None),
        ("+1", false, None),
        ("−2", false, None),
        ("custom label", false, None),
        ("0.00", false, None),
        ("+0.28", true, None),
        ("−0.56", false, Some(Point::new(17., -23.))),
        ("+0.00", false, Some(Point::default())),
    ] {
        let (mut app, carbon) = charged_halocarbon();
        let own = Number {
            text: text.into(),
            style: reshiki::typography::TextStyle {
                bold: custom_style,
                ..shift_label_style(&app.tab.doc)
            },
            offset,
        };
        app.tab.doc.atom_mut(carbon).unwrap().display.number = Some(own.clone());
        palette(&mut app, Action::PlaceCharges);
        assert_eq!(
            app.status,
            format!(
                "Placed 3 CM5 charges as atom labels · {} undoes · 1 atom kept its own label",
                undo_key()
            )
        );
        assert_eq!(app.tab.doc.atom(carbon).unwrap().display.number, Some(own));
        let placed = app.tab.doc.atoms.clone();
        let _ = app.update(Message::Undo);
        assert_eq!(app.status, "Undo Place charges");
        let _ = app.update(Message::Redo);
        assert_eq!(app.status, "Redo Place charges");
        assert_eq!(app.tab.doc.atoms, placed);
    }
}

#[test]
fn placing_charges_refreshes_previous_charges() {
    let (mut app, _) = charged_halocarbon();
    let shown = app.xtb_shown().expect("the new result");
    let ids: Vec<_> = shown.atoms.iter().flatten().copied().collect();
    let style = shift_label_style(&app.tab.doc);
    for (id, text) in ids
        .iter()
        .copied()
        .zip(["+0.00", "−0.56", "+0.28", "−0.03"])
    {
        app.tab.doc.atom_mut(id).unwrap().display.number = Some(Number {
            text: text.into(),
            style: style.clone(),
            offset: None,
        });
    }
    let before = app.tab.doc.clone();
    palette(&mut app, Action::PlaceCharges);
    assert_eq!(
        app.status,
        format!(
            "Placed 4 CM5 charges as atom labels · {} undoes",
            undo_key()
        )
    );
    for (id, text) in ids.into_iter().zip(["−0.56", "+0.28", "+0.00", "+0.00"]) {
        assert_eq!(
            app.tab.doc.atom(id).unwrap().display.number,
            Some(Number {
                text: text.into(),
                style: style.clone(),
                offset: None,
            })
        );
    }
    let placed = app.tab.doc.atoms.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.status, "Undo Place charges");
    assert_eq!(app.tab.doc.atoms, before.atoms);
    let _ = app.update(Message::Redo);
    assert_eq!(app.status, "Redo Place charges");
    assert_eq!(app.tab.doc.atoms, placed);
}

#[test]
fn placing_charges_keeps_its_history_name_when_reconciliation_moves_a_caption() {
    let (mut app, _) = charged_halocarbon();
    let atoms: Vec<_> = app
        .xtb_shown()
        .unwrap()
        .atoms
        .iter()
        .flatten()
        .copied()
        .collect();
    let identity = reshiki::naming::selected_identity(&app.tab.doc, &atoms)
        .unwrap()
        .smiles;
    let before = app.tab.doc.clone();
    let caption = reshiki::molecule_names::show(
        &mut app.tab.doc,
        &atoms,
        "Bromochlorofluoromethane".into(),
        identity,
        Default::default(),
        false,
    )
    .unwrap();
    app.changed(before);
    let before = app.tab.doc.clone();

    palette(&mut app, Action::PlaceCharges);
    let placed = app.tab.doc.clone();
    let position = |doc: &Document| {
        doc.annotations
            .iter()
            .find(|a| a.id == caption)
            .unwrap()
            .position
    };
    assert_ne!(position(&placed), position(&before));
    assert_eq!(placed.molecule_names, before.molecule_names);
    let _ = app.update(Message::Undo);
    assert_eq!(app.status, "Undo Place charges");
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.status, "Redo Place charges");
    assert_eq!(app.tab.doc, placed);
}

#[test]
fn manually_restoring_a_calculated_charge_keeps_generic_history_feedback() {
    let (mut app, carbon) = charged_halocarbon();
    palette(&mut app, Action::PlaceCharges);
    let calculated = app.tab.doc.atom(carbon).unwrap().display.number.clone();
    let before = app.tab.doc.clone();
    app.tab
        .doc
        .atom_mut(carbon)
        .unwrap()
        .display
        .number
        .as_mut()
        .unwrap()
        .text = "+0.21".into();
    app.changed(before);

    let before = app.tab.doc.clone();
    app.tab.doc.atom_mut(carbon).unwrap().display.number = calculated.clone();
    app.changed(before.clone());
    let restored = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.status, "History restored");
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.status, "History restored");
    assert_eq!(app.tab.doc, restored);
    assert_eq!(app.tab.doc.atom(carbon).unwrap().display.number, calculated);
}

#[test]
fn placing_unchanged_charges_does_not_rename_the_previous_edit() {
    let (mut app, carbon) = charged_halocarbon();
    palette(&mut app, Action::PlaceCharges);
    let before = app.tab.doc.clone();
    app.tab.doc.atom_mut(carbon).unwrap().display.highlight =
        Some(reshiki::palette::Color::Custom([255, 0, 0]));
    app.changed(before.clone());
    palette(&mut app, Action::PlaceCharges);
    let _ = app.update(Message::Undo);
    assert_eq!(app.status, "History restored");
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.status, "History restored");
}

#[test]
fn unrelated_atom_labels_with_xtb_results_keep_generic_history_feedback() {
    for text in ["custom label", "+0.21"] {
        let (mut app, carbon) = charged_halocarbon();
        let before = app.tab.doc.clone();
        app.tab.doc.atom_mut(carbon).unwrap().display.number = Some(Number {
            text: text.into(),
            style: shift_label_style(&before),
            offset: None,
        });
        app.changed(before);
        let _ = app.update(Message::Undo);
        assert_eq!(app.status, "History restored");
        let _ = app.update(Message::Redo);
        assert_eq!(app.status, "History restored");
    }
}

#[test]
fn hidden_abbreviation_members_wait_for_expansion_to_get_charges() {
    let (mut app, c) = charged_halocarbon();
    let hidden = app
        .tab
        .doc
        .atoms
        .iter()
        .find(|a| a.element == "F")
        .unwrap()
        .id;
    let before = app.tab.doc.clone();
    app.tab.doc.contract(&[c, hidden], "CF", "FC").unwrap();
    app.changed(before);
    app.tab.xtb.palette.labels = true;
    let preview = app.xtb_label().unwrap();
    assert_eq!(preview.atom_labels.len(), 3);
    assert!(preview.atom_labels.iter().all(|(id, _)| *id != hidden));
    palette(&mut app, Action::PlaceCharges);
    assert_eq!(
        app.status,
        format!(
            "Placed 3 CM5 charges as atom labels · {} undoes",
            undo_key()
        )
    );
    assert!(app.tab.doc.atom(hidden).unwrap().display.number.is_none());

    let before = app.tab.doc.clone();
    assert_eq!(app.tab.doc.expand_abbreviations(&[c]), 1);
    app.changed(before);
    assert_eq!(app.xtb_label().unwrap().atom_labels.len(), 4);
    palette(&mut app, Action::PlaceCharges);
    assert_eq!(
        app.status,
        format!(
            "Placed 4 CM5 charges as atom labels · {} undoes",
            undo_key()
        )
    );
    assert!(app.tab.doc.atom(hidden).unwrap().display.number.is_some());
}

#[tokio::test]
#[ignore = "Opt-in renderer bounds for both result docks"]
async fn docking_keeps_labeled_commands_together_above_the_tabs() {
    use iced::advanced::{renderer::Headless, widget::operation};
    use iced::{Rectangle, Size};

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    for inspector in [true, false, true] {
        assert_eq!(app.xtb.dock.inspector, inspector);
        let (view, width) = if inspector {
            (app.xtb_inspector_palette().unwrap(), 240.)
        } else {
            (app.xtb_bottom_palette().unwrap(), 1040.)
        };
        let size = Size::new(width, 900.);
        let mut ui =
            iced_runtime::UserInterface::build(view, size, Default::default(), &mut renderer);
        let mut collect = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        let node = |id| {
            collect
                .snapshot()
                .nodes
                .iter()
                .find(|node| node.id == id)
                .unwrap()
        };
        let dock = node("xtb-results-dock");
        let close = node("xtb-results-close");
        let tab = node("xtb-results-summary");
        assert!(
            dock.name
                .contains(if inspector { "bottom" } else { "right" })
        );
        assert_eq!(close.name, "Close the calculation results");
        for button in [dock, close] {
            let visible = button.visible_bounds.unwrap();
            assert!((visible.width - button.bounds.width).abs() < 0.01);
            assert!((visible.height - button.bounds.height).abs() < 0.01);
        }
        assert_eq!(dock.bounds.y, close.bounds.y);
        assert!(dock.bounds.x + dock.bounds.width <= close.bounds.x);
        assert!(close.bounds.y + close.bounds.height <= tab.bounds.y);
        assert!((width - close.bounds.x - close.bounds.width) <= 17.);
        if !inspector {
            let collapse = node("xtb-results-collapse");
            assert!(dock.bounds.x + dock.bounds.width <= collapse.bounds.x);
            assert!(collapse.bounds.x + collapse.bounds.width <= close.bounds.x);
        }
        drop(ui);
        palette(&mut app, Action::Dock);
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer bounds for the collapsed results dock"]
async fn collapsed_bottom_dock_fits_tabs_and_icon_controls_in_one_line() {
    use iced::advanced::{
        renderer::Headless,
        widget::{Id, Operation, operation},
    };
    use iced::{Rectangle, Size};

    #[derive(Default)]
    struct DockBounds(Option<Rectangle>);

    impl Operation for DockBounds {
        fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
            visit(self);
        }

        fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
            if id == Some(&Id::from("xtb-results-bottom")) {
                self.0 = Some(bounds);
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
    let (mut app, _) = water(CalcTask::OptFreq);
    event(&mut app, Event::Done(Ok(Arc::new(optfreq(&START, &MOVED)))));
    app.xtb.dock.inspector = false;
    app.tab.xtb.palette.collapsed = true;

    for size in [Size::new(1024., 700.), Size::new(1280., 820.)] {
        let mut ui = iced_runtime::UserInterface::build(
            app.xtb_bottom_palette().unwrap(),
            size,
            Default::default(),
            &mut renderer,
        );
        let mut bounds = DockBounds::default();
        ui.operate(&renderer, &mut operation::black_box(&mut bounds));
        let dock = bounds.0.expect("The collapsed bottom dock is laid out");
        assert!(
            dock.height <= 32.01,
            "Collapsed dock height: {}",
            dock.height
        );

        let mut controls = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut controls));
        let node = |id| {
            controls
                .snapshot()
                .nodes
                .iter()
                .find(|node| node.id == id)
                .unwrap_or_else(|| panic!("Missing {id}"))
        };
        let tab_y = node("xtb-results-summary").bounds.center_y();
        assert!((node("xtb-results-vibrations").bounds.center_y() - tab_y).abs() < 0.01);
        for id in [
            "xtb-results-dock",
            "xtb-results-collapse",
            "xtb-results-close",
        ] {
            let command = node(id);
            assert!(command.enabled && command.visible_bounds == Some(command.bounds));
            assert!((command.bounds.center_y() - tab_y).abs() < 0.01);
            assert!(
                command.bounds.width <= 34.01,
                "{id} should be an icon button"
            );
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in layout check. Use --features iced/tiny-skia without a GPU"]
async fn bottom_dock_keeps_its_tabs_and_footer_at_the_same_height() {
    use iced::advanced::{
        renderer::Headless,
        widget::{Id, Operation, operation},
    };
    use iced::{Rectangle, Size};

    #[derive(Default)]
    struct TextBounds(Vec<(String, Rectangle)>);

    impl Operation for TextBounds {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
            self.0.push((text.into(), bounds));
        }
    }

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let (mut optimization, _) = water(CalcTask::OptFreq);
    let mut report = optfreq(&START, &MOVED);
    report.computed.orbitals = Some(
        serde_json::from_value(serde_json::json!({
            "core_electrons": [2, 0, 0],
            "alpha": { "energies_hartree": [-0.7, -0.5, -0.4, -0.3, 0.2],
                       "occupations": [2., 2., 2., 2., 0.] },
            "beta": "restricted"
        }))
        .unwrap(),
    );
    event(
        &mut optimization,
        Event::Done(Ok(std::sync::Arc::new(report))),
    );
    let (conformers, _) = App::xtb_searched_water();
    for (mut app, expected) in [
        (
            optimization,
            &[
                View::Summary,
                View::Vibrations,
                View::Steps,
                View::Orbitals,
                View::Log,
            ][..],
        ),
        (
            conformers,
            &[View::Summary, View::Conformers, View::Log][..],
        ),
    ] {
        assert_eq!(
            View::available(&app.xtb_shown().unwrap().stored.result),
            expected
        );
        app.xtb.dock.inspector = false;
        let mut roomy_actions = None;
        // Exercise wrapping with roughly 480 px for the dock after the tool rail.
        let narrow = Size::new(600., 680.);
        for size in [Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE, narrow] {
            let _ = app.update(Message::WindowSize(size));
            if app.tab.xtb.palette.collapsed {
                palette(&mut app, Action::Collapse);
            }
            let mut before: Option<(f32, Rectangle, Rectangle)> = None;
            for &view in expected {
                palette(&mut app, Action::View(view));
                let mut ui = iced_runtime::UserInterface::build(
                    app.view(),
                    size,
                    Default::default(),
                    &mut renderer,
                );
                let mut collect = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
                ui.operate(&renderer, &mut operation::black_box(&mut collect));
                let node = |id| {
                    collect
                        .snapshot()
                        .nodes
                        .iter()
                        .find(|node| node.id == id)
                        .unwrap()
                };
                let storage = node("xtb-keep-full");
                let detail = storage
                    .value
                    .as_deref()
                    .expect("storage details on the control");
                assert!(detail.contains("Saved in file:") && detail.contains("Keep full adds +"));
                let explanation = match view {
                    View::Vibrations if crate::branding::LITE => {
                        Some("Normal modes show only if the file has them")
                    }
                    View::Vibrations => Some("Normal modes are recomputed"),
                    View::Steps => Some("the file keeps the first and last steps"),
                    View::Orbitals if crate::branding::LITE => {
                        Some("Only orbitals saved in the file can be shown")
                    }
                    View::Orbitals => Some("Orbitals are recomputed"),
                    View::Conformers => Some("Up to 32 ranked conformers stay in the file"),
                    _ => None,
                };
                if let Some(explanation) = explanation {
                    assert!(detail.contains(explanation), "{size:?}, {view:?}: {detail}");
                }
                let details = node("xtb-storage-details");
                for control in [storage, details] {
                    let bounds = control.bounds;
                    let visible = control.visible_bounds.expect("storage control is visible");
                    assert!(
                        (visible.width - bounds.width).abs() < 0.01
                            && (visible.height - bounds.height).abs() < 0.01,
                        "{size:?}, {view:?}, {} is clipped: {visible:?} of {bounds:?}",
                        control.id,
                    );
                }
                let keep = storage.bounds;
                let found = (node("xtb-results-summary").bounds.y, keep, details.bounds);
                if let Some((tab, old_keep, old_details)) = before {
                    let same_bounds = |a: Rectangle, b: Rectangle| {
                        [a.x - b.x, a.y - b.y, a.width - b.width, a.height - b.height]
                            .into_iter()
                            .all(|delta| delta.abs() < 0.01)
                    };
                    assert!(
                        (found.0 - tab).abs() < 0.01
                            && same_bounds(keep, old_keep)
                            && same_bounds(details.bounds, old_details),
                        "{size:?}, {view:?}: {found:?} moved from {:?}",
                        (tab, old_keep, old_details)
                    );
                }
                before = Some(found);
                let mut texts = TextBounds::default();
                ui.operate(&renderer, &mut texts);
                for note in [
                    if crate::branding::LITE {
                        "Normal modes show only if"
                    } else {
                        "Normal modes are recomputed"
                    },
                    if crate::branding::LITE {
                        "Only orbitals saved in the file"
                    } else {
                        "Orbitals are recomputed"
                    },
                    "Saved in file:",
                    "The file keeps the first",
                ] {
                    assert!(texts.0.iter().all(|(text, _)| !text.starts_with(note)));
                }
                if view == View::Summary {
                    let actions = [
                        "xtb-copy-methods",
                        "xtb-copy-table",
                        "xtb-export-table",
                        "xtb-labels",
                        "xtb-place-charges",
                        "xtb-esp-surface",
                    ]
                    .map(|id| {
                        let action = node(id);
                        let bounds = action.bounds;
                        let visible = action.visible_bounds.unwrap();
                        assert!(
                            (visible.width - bounds.width).abs() < 0.01
                                && (visible.height - bounds.height).abs() < 0.01,
                            "{size:?}, {id} is clipped: {visible:?} of {bounds:?}"
                        );
                        assert!(
                            bounds.width > 0. && bounds.y + bounds.height <= keep.y + 0.01,
                            "{size:?}, {id} has {bounds:?}, keep has {keep:?}",
                        );
                        bounds.size()
                    });
                    if let Some(roomy) = roomy_actions {
                        assert_eq!(actions, roomy, "action text shrank at {size:?}");
                    } else {
                        roomy_actions = Some(actions);
                    }
                    let copy = node("xtb-copy-methods").bounds;
                    let place = node("xtb-place-charges").bounds;
                    if size == narrow {
                        assert!(place.y >= copy.y + copy.height, "charges should wrap");
                    } else {
                        assert!((place.center_y() - copy.center_y()).abs() < 0.01);
                    }
                }
            }
        }
    }
}

#[test]
fn palette_status_clears_on_tab_switch_and_preserves_other_feedback() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    palette(&mut app, Action::CopyLog);
    assert_eq!(app.status, "Copied the xTB log");
    app.add_tab();
    app.select_tab(0);
    assert!(app.status.is_empty());

    palette(&mut app, Action::CopyTable);
    app.status = "Saved the drawing".into();
    palette(&mut app, Action::Close);
    palette(
        &mut app,
        Action::Exported(Ok(Some(crate::app::figure_export::Saved {
            path: "/folder/table.tsv".into(),
            details: vec![],
            recent: None,
        }))),
    );
    assert_eq!(app.status, "Saved the drawing");
}

#[test]
fn returning_to_a_document_keeps_its_expanded_palette_in_a_short_window() {
    let (mut app, _) = water(CalcTask::Optimize);
    app.xtb.dock.inspector = false;
    let _ = app.update(Message::WindowSize(iced::Size::new(1040., 712.)));
    event(&mut app, optimized(&START, &MOVED));
    assert!(app.tab.xtb.palette.collapsed);
    palette(&mut app, Action::Collapse);
    let doc = app.tab.doc.clone();
    app.add_tab();
    app.tab.doc = doc;
    palette(&mut app, Action::Show);
    assert!(app.tab.xtb.palette.open && app.tab.xtb.palette.collapsed);

    app.select_tab(0);
    assert!(app.tab.xtb.palette.open && !app.tab.xtb.palette.collapsed);
    app.select_tab(1);
    assert!(app.tab.xtb.palette.collapsed);
}

#[test]
fn a_reopened_light_optfreq_result_shows_the_vibrations_tab() {
    let (mut app, _) = water(CalcTask::OptFreq);
    event(&mut app, Event::Done(Ok(Arc::new(optfreq(&START, &MOVED)))));
    let bytes = app.tab.doc.file_json().expect("save");
    let (mut reopened, _) = App::new();
    reopened.tab.doc = Document::from_native_file(&bytes).expect("reopen");
    let result = reopened.tab.doc.science.results[0].result.clone();
    assert!(result.vibrations.as_ref().unwrap().modes.is_empty());
    assert!(View::available(&result).contains(&View::Vibrations));
    reopened.tab.xtb.palette.show(&result);
    let shown = reopened.xtb_shown().expect("a saved result");
    assert!(shown.info.is_none());
    let rows = shown.rows(None);
    for (label, value) in [
        ("Frequencies", "lowest 1590 cm⁻¹"),
        ("ZPVE", "0.019453 Eh (12.21 kcal/mol)"),
        ("G (298.15 K)", "−5.068407 Eh"),
        ("Point group", "C₂v"),
    ] {
        assert!(
            rows.iter().any(|(l, v)| l == label && v == value),
            "{rows:?}"
        );
    }
    palette(&mut reopened, Action::View(View::Vibrations));
    assert!(reopened.xtb_inspector_palette().is_some());
}

#[test]
fn a_failure_blocks_actions_on_the_previous_result() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    palette(&mut app, Action::Labels(true));
    assert!(app.xtb_label().is_some());

    app.xtb.settings.iterations = "1".into();
    send(&mut app, XtbAction::Run);
    event(
        &mut app,
        Event::Done(Err(state::Failure::Scf("1 iteration".into()))),
    );
    let failure_status = app.status.clone();
    assert_eq!(
        failure_status,
        "xTB calculation failed: The electronic structure (SCF) did not converge within 1 iteration, the Max SCF iterations you set."
    );
    let failed = app.xtb_failed().expect("the selected molecule's failure");
    assert!(app.xtb_can_retry(failed));
    assert_eq!(failed.scf_iteration_limit(), Some(1));
    assert!(!app.tab.xtb.palette.previous);
    for action in [Action::CopyTable, Action::CopyLog, Action::Export] {
        palette(&mut app, action);
        assert_eq!(app.status, failure_status);
    }
    assert!(app.xtb_label().is_none());

    palette(&mut app, Action::Previous);
    assert!(app.tab.xtb.palette.previous);
    palette(&mut app, Action::CopyTable);
    assert_eq!(
        app.status, failure_status,
        "the expanded summary is read-only"
    );
    palette(&mut app, Action::Show);
    assert!(!app.tab.xtb.palette.previous);

    palette(&mut app, Action::Previous);
    send(&mut app, XtbAction::ResetRetry);
    let run = app
        .tab
        .xtb
        .run
        .as_ref()
        .expect("Reset and retry starts a run");
    assert_eq!(run.config.max_iterations, None);
    assert_eq!(run.config.task, CalcTask::Optimize);
    assert!(app.xtb.settings.iterations.is_empty());
    event(
        &mut app,
        Event::Done(Err(state::Failure::Scf("250 iterations".into()))),
    );
    assert!(
        !app.tab.xtb.palette.previous,
        "a new failure closes the disclosure"
    );
}

#[test]
fn selecting_a_molecule_without_results_hides_the_other_molecules_result() {
    let (mut app, water) = water(CalcTask::Optimize);
    event(&mut app, path(&[&START, &MIDDLE, &MOVED]));
    let before = app.tab.doc.clone();
    let other = app.tab.doc.add_atom("O", Point::new(200., 0.));
    app.changed(before);
    palette(&mut app, Action::View(View::Steps));
    palette(&mut app, Action::Step(1));
    assert!(app.xtb_step_preview().is_some());

    app.tab.selected = vec![other];
    assert!(app.xtb_outcome().is_none());
    assert!(app.xtb_shown().is_none());
    assert!(
        app.xtb_inspector_palette().is_some(),
        "the open palette stays visible"
    );
    assert!(app.xtb_step().is_none());
    assert!(app.xtb_step_preview().is_none());
    app.tab.selected = vec![water];
    assert!(matches!(app.xtb_outcome(), Some(Outcome::Done { .. })));
    assert!(app.xtb_shown().is_some());
    assert_eq!(app.xtb_step(), Some(1));
}

#[test]
fn the_palette_follows_the_selected_molecule() {
    let (mut app, water) = water(CalcTask::Energy);
    event(&mut app, path(&[&START]));
    let first = app.xtb_shown().expect("water").stored.result.clone();
    // A second water, calculated: the palette follows it.
    let before = app.tab.doc.clone();
    let other = app.tab.doc.add_atom("O", Point::new(200., 0.));
    app.changed(before);
    app.tab.selected = vec![other];
    app.xtb.settings.task = CalcTask::Optimize;
    send(&mut app, XtbAction::Run);
    let positions = START.map(|[x, y, z]| Point3 { x, y, z }).to_vec();
    let _ = app.finish_model(positions, vec![0, 0]);
    assert!(app.xtb_running(), "{}", app.status);
    event(&mut app, path(&[&START, &MIDDLE, &MOVED]));
    palette(&mut app, Action::View(View::Steps));
    palette(&mut app, Action::Step(1));
    assert_eq!(app.xtb_step(), Some(1));
    assert!(
        !app.xtb_can_show(),
        "the selected molecule's result is shown"
    );
    let other_size = app.xtb_sizes(&app.xtb_shown().unwrap());
    app.tab.selected = vec![water];
    let shown = app.xtb_shown().expect("water again");
    assert!(std::sync::Arc::ptr_eq(&shown.stored.result, &first));
    assert!(!app.xtb_can_show());
    assert!(app.xtb_step_preview().is_none());
    assert!(app.xtb_outcome().is_none());

    let water_size = app.xtb_sizes(&shown);
    assert_eq!(
        app.tab.xtb.palette.sizes.borrow().as_ref().unwrap().bytes,
        [Some(water_size), Some(other_size)],
        "switching results keeps the previous size available"
    );
    app.tab.selected = vec![other];
    send(&mut app, XtbAction::Run);
    event(
        &mut app,
        Event::Done(Err(state::Failure::Scf("250 iterations".into()))),
    );
    assert!(app.xtb_failed().is_some());
    app.tab.selected = vec![water];
    assert!(app.xtb_outcome().is_none());
    palette(&mut app, Action::CopyTable);
    assert!(app.status.starts_with("Copied "));
}

#[test]
fn an_edit_greys_the_results_undo_restores_them_and_recalculate_reruns() {
    let (mut app, o) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    palette(&mut app, Action::Labels(true));
    assert!(
        app.xtb_label()
            .is_some_and(|label| label.text == "E −5.070176 Eh")
    );

    edit(&mut app, o);
    assert!(app.xtb_shown().is_some_and(|shown| shown.stale));
    assert!(app.xtb_label().is_none(), "stale results draw no labels");

    let _ = app.update(Message::Undo);
    assert!(app.xtb_shown().is_some_and(|shown| !shown.stale));
    assert!(app.xtb_label().is_some());

    let _ = app.update(Message::Redo);
    assert!(app.xtb_shown().is_some_and(|shown| shown.stale));
    assert!(!app.outdated_models().is_empty());
    palette(&mut app, Action::KeepFull(true));
    palette(&mut app, Action::Close);
    app.xtb.settings.task = CalcTask::Energy;
    palette(&mut app, Action::RecalculateMolecule);
    assert!(app.xtb_running());
    assert!(app.xtb_palette_visible());
    let run = app.tab.xtb.run.as_ref().expect("Recalculate starts a run");
    assert_eq!(
        run.config.task,
        CalcTask::Optimize,
        "the result's task, not the card's"
    );
    assert_eq!(
        (run.config.charge, run.config.unpaired, run.config.solvent),
        (0, 0, None)
    );
    assert_eq!(run.atoms.len(), 2, "the molecule as it is now");
    assert!(run.keep_full, "the new result keeps \"Keep full\" too");
    assert!(
        app.tab.model_job.is_some(),
        "the changed molecule gets a new model first"
    );
}

#[test]
fn palette_reuses_molecular_freshness_across_motion_but_rechecks_edits_and_history() {
    use crate::canvas::Edit;
    let (mut app, o) = water(CalcTask::Optimize);
    app.xtb.dock.inspector = false;
    event(&mut app, optimized(&START, &MOVED));
    app.tab.file_epoch += 1;
    super::FRESHNESS_CHECKS.set(0);
    for _ in 0..3 {
        let _ = app.update(Message::Canvas(Edit::PointerHover(None)));
        assert!(app.xtb_bottom_palette().is_some());
        assert!(!app.xtb_shown().unwrap().stale);
    }
    assert_eq!(super::FRESHNESS_CHECKS.get(), 1);
    edit(&mut app, o);
    app.tab.selected = vec![o];
    assert!(app.xtb_shown().unwrap().stale);
    let count = super::FRESHNESS_CHECKS.get();
    for _ in 0..3 {
        drop(app.with_model_notice(iced::widget::Space::new().into()));
        assert!(app.xtb_shown().unwrap().stale);
    }
    assert_eq!(super::FRESHNESS_CHECKS.get(), count);
    let _ = app.update(Message::Undo);
    assert!(!app.xtb_shown().unwrap().stale);
    let _ = app.update(Message::Redo);
    assert!(app.xtb_shown().unwrap().stale);
    let count = super::FRESHNESS_CHECKS.get();
    app.tab.file_epoch += 1;
    assert!(app.xtb_shown().unwrap().stale);
    assert_eq!(super::FRESHNESS_CHECKS.get(), count + 1);
}

#[test]
fn the_floating_notice_yields_to_the_visible_stale_result_banner() {
    let (mut app, o) = water(CalcTask::Optimize);
    app.xtb.dock.inspector = false;
    event(&mut app, optimized(&START, &MOVED));
    edit(&mut app, o);
    app.tab.selected = vec![o];
    assert!(app.xtb_shown().is_some_and(|shown| shown.stale));
    let with_banner = if super::super::available() { 1 } else { 2 };
    let canvas_children = |app: &App| {
        app.with_model_notice(iced::widget::Space::new().into())
            .as_widget()
            .children()
            .len()
    };

    assert!(app.xtb_palette_can_repeat_stale(&[o]));
    assert_eq!(canvas_children(&app), with_banner);
    palette(&mut app, Action::Collapse);
    assert!(!app.xtb_palette_can_repeat_stale(&[o]));
    assert_eq!(canvas_children(&app), 2);
    palette(&mut app, Action::Collapse);
    palette(&mut app, Action::Dock);
    assert!(app.xtb_palette_can_repeat_stale(&[o]));
    assert_eq!(canvas_children(&app), with_banner);
    app.inspector_tab = crate::app::InspectorTab::Properties;
    assert!(!app.xtb_palette_can_repeat_stale(&[o]));
    assert_eq!(canvas_children(&app), 2);
    palette(&mut app, Action::Close);
    assert_eq!(canvas_children(&app), 2);
}

#[test]
fn a_result_from_a_late_run_arrives_stale() {
    let (mut app, o) = water(CalcTask::Optimize);
    edit(&mut app, o);
    event(&mut app, optimized(&START, &MOVED));
    assert!(app.xtb_shown().is_some_and(|shown| shown.stale));
    palette(&mut app, Action::Step(0));
    assert!(app.xtb_step().is_none(), "stale steps do not preview");
}

#[test]
fn a_step_previews_on_the_model_and_use_this_geometry_is_one_undo_step() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, path(&[&START, &MIDDLE, &MOVED]));
    assert_eq!(model(&app.tab.doc), f32s(&MOVED));
    let shown = app.xtb_shown().expect("result");
    assert_eq!(
        results::warning(&shown.stored.result, shown.info),
        Some(state::NEAR_DEGENERATE)
    );

    palette(&mut app, Action::View(View::Steps));
    palette(&mut app, Action::Step(1));
    assert_eq!(model(app.display_document()), f32s(&MIDDLE));
    assert_eq!(
        model(&app.tab.doc),
        f32s(&MOVED),
        "a preview is not an edit"
    );
    let _ = app.update(Message::Escape);
    assert_eq!(model(app.display_document()), f32s(&MOVED));

    palette(&mut app, Action::Step(1));
    palette(&mut app, Action::UseStep);
    assert_eq!(model(&app.tab.doc), f32s(&MIDDLE));
    assert_eq!(app.xtb_step(), None);
    assert!(
        app.status.starts_with("Applied xTB geometry of step 1"),
        "{}",
        app.status
    );
    assert!(
        app.xtb_shown().is_some_and(|shown| !shown.stale),
        "moving the model keeps the result current"
    );
    let _ = app.update(Message::Undo);
    assert_eq!(model(&app.tab.doc), f32s(&MOVED));

    // After another step, the last one can be used again.
    palette(&mut app, Action::Step(1));
    palette(&mut app, Action::UseStep);
    palette(&mut app, Action::Step(2));
    palette(&mut app, Action::UseStep);
    assert_eq!(model(&app.tab.doc), f32s(&MOVED));

    // A run owns the model preview: no step previews meanwhile.
    send(&mut app, XtbAction::Run);
    palette(&mut app, Action::Step(1));
    assert_eq!(app.xtb_step(), None);
}

#[test]
fn selecting_a_duplicate_hides_the_original_step_preview() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    let copied = duplicate_molecule(&mut app);

    palette(&mut app, Action::View(View::Steps));
    palette(&mut app, Action::Step(0));
    assert_eq!(app.xtb_step(), Some(0));
    assert_eq!(model(app.display_document()), f32s(&START));

    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(copied)));
    assert_eq!(app.xtb_shown_entry().map(|(index, _)| index), Some(1));
    assert!(app.xtb_step().is_none());
    assert_eq!(model(app.display_document()), f32s(&MOVED));
}

#[test]
fn each_result_keeps_its_own_run_details_through_undo() {
    let (mut app, _) = water(CalcTask::Energy);
    let energy = || {
        let mut done = path(&[&START]);
        if let Event::Done(Ok(report)) = &mut done {
            let report = std::sync::Arc::get_mut(report).expect("unshared");
            report.positions = START.to_vec();
            report.path.clear();
            report.steps = 0;
        }
        done
    };
    let threads = |app: &App| match &app.xtb_shown()?.stored.result.settings {
        reshiki::qcdata::Settings::Xtb(settings) => settings.threads,
        _ => None,
    };
    event(&mut app, energy());
    let first = app.xtb_shown().expect("first").stored.result.clone();
    let first_threads = threads(&app);
    let second_threads = if first_threads == Some(2) { 3 } else { 2 };
    app.xtb.settings.threads = second_threads;
    send(&mut app, XtbAction::Run);
    event(&mut app, energy());
    assert_eq!(threads(&app), Some(second_threads));
    assert_eq!(
        app.tab.doc.science.results.len(),
        2,
        "same geometry and energy, two results"
    );
    let _ = app.update(Message::Undo);
    let shown = app.xtb_shown().expect("the first result again");
    assert!(std::sync::Arc::ptr_eq(&shown.stored.result, &first));
    assert_eq!(threads(&app), first_threads);
}

#[test]
fn keep_model_ends_the_preview() {
    let (mut app, _, start) = halocarbon();
    let mirrored: Vec<[f64; 3]> = start.iter().map(|&[x, y, z]| [-x, y, z]).collect();
    event(&mut app, path(&[&start, &mirrored, &start]));
    palette(&mut app, Action::Step(1));
    palette(&mut app, Action::UseStep);
    assert!(!app.tab.xtb.palette.confirm.is_empty());
    palette(&mut app, Action::KeepModel);
    assert_eq!(app.xtb_step(), None);
    assert_eq!(model(app.display_document()), f32s(&start));
}

#[test]
fn a_step_with_another_configuration_asks_first() {
    let (mut app, _, start) = halocarbon();
    let mirrored: Vec<[f64; 3]> = start.iter().map(|&[x, y, z]| [-x, y, z]).collect();
    event(&mut app, path(&[&start, &mirrored, &start]));
    palette(&mut app, Action::Step(1));
    palette(&mut app, Action::UseStep);
    assert!(
        app.tab.xtb.palette.confirm[0].starts_with("Step 1 changes the configuration at C"),
        "{:?}",
        app.tab.xtb.palette.confirm
    );
    assert_eq!(model(&app.tab.doc), f32s(&start));
    palette(&mut app, Action::UseStepAnyway);
    assert_eq!(model(&app.tab.doc), f32s(&mirrored));
}

#[test]
fn optimization_summary_reuses_only_the_same_pair_of_frames() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, path(&[&START, &MIDDLE, &MOVED]));
    let shown = app.xtb_shown().unwrap();
    assert!(shown.metrics().grid.get().is_none());
    let expected = results::summary_grid_rows(&shown.stored.result, shown.input, shown.frame);
    assert_eq!(shown.grid(), expected);
    let mut next = app.xtb_shown().unwrap();
    assert_eq!(next.metrics().grid.get(), Some(&expected));
    let mut stretched = Arc::clone(next.input);
    Arc::make_mut(&mut stretched).positions_angstrom[1][0] += 0.3;
    next.input = &stretched;
    assert!(next.metrics().grid.get().is_none());
    assert_eq!(
        next.grid(),
        results::summary_grid_rows(&next.stored.result, next.input, next.frame)
    );
    assert_ne!(next.grid(), expected);
}

#[test]
fn keep_full_results_grows_the_saved_size_and_undoes() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, path(&[&START, &MIDDLE, &MOVED]));
    let (light, full) = {
        let shown = app.xtb_shown().expect("result");
        app.xtb_sizes(&shown)
    };
    assert!(full > 0, "steps and the gradient are full data");
    let saved = app.tab.doc.science.saved();
    let path = saved.results[0].result.trajectory.as_ref().expect("path");
    assert!(
        path.positions_angstrom.is_empty(),
        "light results keep no steps"
    );

    palette(&mut app, Action::KeepFull(true));
    let shown = app.xtb_shown().expect("result");
    assert!(shown.stored.keep_full);
    let (kept, kept_extra) = app.xtb_sizes(&shown);
    assert!(kept > light, "{kept} > {light}");
    let mut full_data = app.tab.doc.science.saved().results.remove(0);
    full_data.keep_full = false;
    assert_eq!(
        full,
        serde_json::to_vec_pretty(&full_data).unwrap().len() - light
    );
    assert_eq!(kept_extra, full);
    let _ = app.update(Message::Undo);
    assert!(app.xtb_shown().is_some_and(|shown| !shown.stored.keep_full));
}

#[test]
fn keep_full_adds_no_data_to_an_import_already_saved_in_full() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, path(&[&START, &MIDDLE, &MOVED]));
    let result = &mut app.tab.doc.science.results[0].result;
    Arc::make_mut(result).settings = reshiki::qcdata::Settings::Imported { keywords: vec![] };
    assert!(
        result.heavy_bytes() > 0,
        "the import has data a light result omits"
    );
    let result = Arc::clone(result);
    app.xtb_show_result(&result);

    let shown = app.xtb_shown().expect("imported result");
    assert!(!shown.stored.keep_full);
    let saved = app.tab.doc.science.saved();
    assert!(Arc::ptr_eq(&saved.results[0].result, &result));
    assert_eq!(app.xtb_sizes(&shown).1, 0);

    palette(&mut app, Action::KeepFull(true));
    let shown = app.xtb_shown().expect("kept imported result");
    assert!(shown.stored.keep_full);
    assert_eq!(app.xtb_sizes(&shown).1, 0);
}

/// A 482-atom chain whose kept optimization path (1000 steps) makes the
/// document's results larger than 5 MB.
pub(in crate::app) fn large_results() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let carbons = 160;
    let ids: Vec<u64> = (0..carbons)
        .map(|i| {
            app.tab
                .doc
                .add_atom("C", Point::new(i as f32 * 25., (i % 2) as f32 * 14.))
        })
        .collect();
    for pair in ids.windows(2) {
        app.tab.doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    app.tab.selected = vec![ids[0]];
    app.xtb.settings.task = CalcTask::Optimize;
    send(&mut app, XtbAction::Run);
    let order = app.model_atoms();
    let mut start: Vec<[f64; 3]> = order
        .iter()
        .map(|id| {
            let i = ids.iter().position(|c| c == id).expect("carbon") as f64;
            [i * 1.27, (i % 2.) * 0.87, 0.]
        })
        .collect();
    let mut parents = vec![];
    for (index, carbon) in start.clone().iter().enumerate() {
        let ends = order[index] == ids[0] || order[index] == ids[carbons - 1];
        for k in 0..if ends { 3 } else { 2 } {
            let side = if k % 2 == 0 { 1. } else { -1. };
            start.push([carbon[0] + 0.3 * k as f64, carbon[1] - 0.6, side * 0.9]);
            parents.push(index);
        }
    }
    let points = start.iter().map(|&[x, y, z]| Point3 { x, y, z }).collect();
    let _ = app.finish_model(points, parents);
    // Small, varied moves, so that the compact encoding cannot shrink them.
    let mut seed = 1u64;
    let frames: Vec<Vec<[f64; 3]>> = (0..1000)
        .map(|_| {
            start
                .iter()
                .map(|p| {
                    p.map(|x| {
                        seed = seed
                            .wrapping_mul(6364136223846793005)
                            .wrapping_add(1442695040888963407);
                        x + ((seed >> 40) as f64 / (1u64 << 24) as f64 - 0.5) * 0.02
                    })
                })
                .collect()
        })
        .collect();
    let mut frames: Vec<&[[f64; 3]]> = frames.iter().map(Vec::as_slice).collect();
    frames[0] = &start;
    event(&mut app, path(&frames));
    palette(&mut app, Action::KeepFull(true));
    app
}

#[test]
fn enter_saves_all_large_results_without_an_edit() {
    let mut app = large_results();
    let bytes = app.tab.doc.science.file_bytes();
    assert!(bytes > reshiki::science::LIGHTER_BYTES, "{bytes}");
    let _ = app.update(Message::Save);
    let Some(Prompt::LargeResults {
        bytes: asked,
        lighter: Some((1, after)),
        ..
    }) = app.prompt.clone()
    else {
        panic!("Save asks about large results: {:?}", app.prompt.is_some());
    };
    assert_eq!(asked, bytes);
    assert!(after * 20 < bytes, "{after} of {bytes}");
    assert!(!app.file_io.saving, "nothing is written before the answer");

    // Asked about another document (a new file epoch here): nothing happens.
    let prompt = app.prompt.clone().expect("prompt");
    app.tab.file_epoch += 1;
    assert!(app.xtb_size_answer(prompt, Answer::Save).is_none());
    assert!(app.xtb_shown().is_some_and(|shown| shown.stored.keep_full));
    app.tab.file_epoch -= 1;

    let revision = app.tab.revision;
    let enter = crate::app::prompt::modal_key(
        &iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter),
        iced::keyboard::Modifiers::empty(),
    )
    .unwrap();
    let _ = app.update(enter);
    assert!(app.file_io.saving);
    assert!(app.xtb_shown().is_some_and(|shown| shown.stored.keep_full));
    assert_eq!(app.tab.doc.science.file_bytes(), bytes);
    assert_eq!(app.tab.revision, revision);

    // Asked once per document.
    app.file_io.saving = false;
    let _ = app.update(Message::Save);
    assert!(app.prompt.is_none());
}

#[tokio::test]
async fn lighter_copy_reopens_without_steps_and_leaves_the_source_and_history_intact() {
    use iced::futures::StreamExt;
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.rsk");
    let destination = directory.path().join("light.rsk");
    let mut app = large_results();
    app.tab.path = Some(source.clone());
    let doc = app.tab.doc.clone();
    std::fs::write(&source, doc.file_json().unwrap()).unwrap();
    app.tab.mark_saved(doc.clone());
    let revision = app.tab.revision;
    let history = app.tab.history.frames();
    for path in [&destination, &source] {
        assert!(app.xtb_size_question(Message::SaveAsPath(path.clone())));
        app.pending = Some(crate::app::Pending::CloseTab(app.tab.id));
        let prompt = app.prompt.take().unwrap();
        let action = app.xtb_size_answer(prompt, Answer::DontSave).unwrap();
        assert!(app.pending.is_none(), "a copy cannot finish a close");
        let mut stream = iced_runtime::task::into_stream(app.update(action)).unwrap();
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(message) = action {
                let _ = app.update(message);
            }
        }
        assert_eq!(app.error, path == &source, "{}", app.status);
        assert_eq!(app.tab.path.as_ref(), Some(&source));
        assert_eq!(app.tab.doc, doc);
        assert!(!app.dirty());
        assert_eq!(
            (app.tab.revision, app.tab.history.frames()),
            (revision, history)
        );
    }
    let full = Document::from_json(&std::fs::read(source).unwrap()).unwrap();
    let light = Document::from_json(&std::fs::read(destination).unwrap()).unwrap();
    let original = &full.science.results[0];
    let copy = &light.science.results[0];
    assert!(original.keep_full && !copy.keep_full);
    let original_path = original.result.trajectory.as_ref().unwrap();
    let copy_path = copy.result.trajectory.as_ref().unwrap();
    assert_eq!(copy_path.energies_hartree, original_path.energies_hartree);
    assert!(!original_path.positions_angstrom.is_empty());
    assert!(copy_path.positions_angstrom.is_empty());
    assert!(!original.result.gradient_hartree_per_bohr.is_empty());
    assert!(copy.result.gradient_hartree_per_bohr.is_empty());
}

#[tokio::test]
async fn keep_full_edits_prompt_on_close_recover_and_follow_undo_in_both_directions() {
    use crate::app::{Pending, tabs};
    use iced::futures::StreamExt;
    for keep in [false, true] {
        let (mut app, _) = water(CalcTask::Optimize);
        event(&mut app, path(&[&START, &MIDDLE, &MOVED]));
        palette(&mut app, Action::KeepFull(!keep));
        app.tab.mark_saved(app.tab.doc.clone());
        let directory = tempfile::tempdir().unwrap();
        let recovery = reshiki::recovery::Recovery::in_directory(directory.path()).unwrap();
        app.tab.recovery = Some(recovery.clone());
        app.tab.doc.science.results[0].row += 1;
        assert!(!app.dirty(), "session row identities are transient");
        palette(&mut app, Action::KeepFull(keep));
        assert!(app.dirty() && app.needs_draft(&app.tab));
        assert!(app.title().contains('•'));
        let reopened = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
        assert_eq!(reopened.science.results[0].keep_full, keep);
        app.request_autosave();
        let mut stream = iced_runtime::task::into_stream(app.start_autosave()).unwrap();
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(message) = action {
                let _ = app.update(message);
            }
        }
        let draft: reshiki::recovery::Snapshot =
            serde_json::from_slice(&std::fs::read(recovery.session).unwrap()).unwrap();
        assert_eq!(draft.document.science.results[0].keep_full, keep);
        let _ = app.update(Message::Undo);
        assert!(!app.dirty());
        let _ = app.update(Message::Redo);
        assert!(app.dirty());
        let _ = app.update(Message::Tabs(tabs::Action::Close(None)));
        assert!(matches!(app.pending, Some(Pending::CloseTab(id)) if id == app.tab.id));
    }
}

#[test]
fn repeat_result_uses_saved_task_charge_and_fixed_atoms_after_edit_setup() {
    let (mut app, oxygen) = water(CalcTask::Energy);
    app.xtb_test_finish_energy(&START);
    send(&mut app, XtbAction::Setup(true));
    send(&mut app, XtbAction::Task(CalcTask::Optimize));
    send(&mut app, XtbAction::Charge("2".into()));
    send(&mut app, XtbAction::HoldFixed(true));
    send(&mut app, XtbAction::Setup(false));
    palette(&mut app, Action::Recalculate);
    let config = &app.tab.xtb.run.as_ref().unwrap().config;
    assert_eq!((config.task, config.charge), (CalcTask::Energy, 0));
    assert!(config.fixed.is_empty());
    send(&mut app, XtbAction::Cancel);
    send(&mut app, XtbAction::Run);
    let config = &app.tab.xtb.run.as_ref().unwrap().config;
    assert_eq!((config.task, config.charge), (CalcTask::Optimize, 2));
    assert_eq!(config.fixed, [oxygen]);
}

#[cfg(feature = "xtb")]
#[tokio::test]
#[ignore = "Opt-in inspector controls with a real renderer"]
async fn results_buttons_distinguish_recorded_and_current_setup_and_expose_summary() {
    use crate::app::drawing_polish_qa::Ui;
    use reshiki::accessibility::Role;

    let size = iced::Size::new(1280., 852.);
    let mut ui = Ui::new(size, false).await;
    for repeat in [true, false] {
        let (mut app, oxygen) = water(CalcTask::Energy);
        let _ = app.update(Message::WindowSize(size));
        app.inspector_open = true;
        app.inspector_tab = crate::app::InspectorTab::Predict;
        app.xtb.page = super::super::Page::Xtb;
        app.xtb_test_finish_energy(&START);
        let snapshot = ui.semantics(&app);
        assert!(
            snapshot
                .nodes
                .iter()
                .any(|node| node.role == Role::StaticText
                    && node.name.contains("Total energy")
                    && node.name.contains("Eh"))
        );
        ui.activate(&mut app, "xtb-edit-setup");
        send(&mut app, XtbAction::Task(CalcTask::Optimize));
        send(&mut app, XtbAction::Charge("invalid".into()));
        let blocked = app.xtb_setup().blocked.unwrap();
        assert!(
            ui.semantics(&app)
                .nodes
                .iter()
                .any(|node| node.role == Role::Status && node.name == blocked)
        );
        send(&mut app, XtbAction::Charge("2".into()));
        send(&mut app, XtbAction::HoldFixed(true));
        ui.activate(&mut app, "xtb-show-results");
        ui.activate(
            &mut app,
            if repeat {
                "xtb-repeat-result"
            } else {
                "xtb-rerun"
            },
        );
        let config = &app.tab.xtb.run.as_ref().unwrap().config;
        if repeat {
            assert_eq!((config.task, config.charge), (CalcTask::Energy, 0));
            assert!(config.fixed.is_empty());
        } else {
            assert_eq!((config.task, config.charge), (CalcTask::Optimize, 2));
            assert_eq!(config.fixed, [oxygen]);
        }
    }
}

#[test]
fn named_save_as_asks_too_and_keeps_the_name() {
    let mut app = large_results();
    let _ = app.save_drawing_named("chain.rsk".into());
    let Some(Prompt::LargeResults { then, .. }) = app.prompt.clone() else {
        panic!("named Save As asks about large results");
    };
    assert!(matches!(
        *then,
        Message::Xtb(XtbAction::Palette(Action::SaveNamed(name))) if name == "chain.rsk"
    ));
}

/// Writes the large-results document for the Save warning screenshots:
/// `RESHIKI_XTB_LARGE_FIXTURE=/path/large.rsk cargo test … -- --ignored`.
#[test]
#[ignore = "writes an evidence fixture"]
fn manual_write_large_results_fixture() {
    let path = std::env::var("RESHIKI_XTB_LARGE_FIXTURE").expect("fixture path");
    let app = large_results();
    std::fs::write(path, app.tab.doc.file_json().expect("file")).expect("written");
}

#[test]
fn wave_zero_save_skips_the_question_when_results_would_not_get_smaller() {
    let mut app = large_results();
    let stored = &mut app.tab.doc.science.results[0];
    let xtb = stored.result.clone();
    Arc::make_mut(&mut stored.result).settings =
        reshiki::qcdata::Settings::Imported { keywords: vec![] };
    assert!(app.tab.doc.science.file_bytes() > reshiki::science::LIGHTER_BYTES);
    let _ = app.update(Message::Save);
    assert!(app.prompt.is_none());
    assert!(app.file_io.saving);
    assert!(!app.tab.xtb.palette.size_checked);

    // A later full xTB result in this tab should still get the question.
    app.tab.doc.science.results[0].result = xtb;
    assert!(app.xtb_size_question(Message::Save));
    assert!(app.tab.xtb.palette.size_checked);
}

#[tokio::test]
#[ignore = "Opt-in compact workspace with a real renderer"]
async fn bottom_dock_uses_the_canvas_column_and_keeps_the_tools_visible() {
    use crate::app::drawing_polish_qa::Ui;

    let size = iced::Size::new(1024., 700.);
    let mut ui = Ui::new(size, false).await;
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    let _ = app.update(Message::WindowSize(size));
    let before = ui.semantics(&app);
    palette(&mut app, Action::Dock);
    if app.tab.xtb.palette.collapsed {
        palette(&mut app, Action::Collapse);
    }
    let after = ui.semantics(&app);
    for id in [
        "element-F",
        "element-Cl",
        "element-Br",
        "element-*",
        "element-R",
        "help-open",
    ] {
        let before = before.nodes.iter().find(|node| node.id == id).unwrap();
        let after = after.nodes.iter().find(|node| node.id == id).unwrap();
        assert_eq!(after.visible_bounds, Some(after.bounds), "{id}");
        assert_eq!(before.bounds, after.bounds, "{id}");
    }
    let dock = after
        .nodes
        .iter()
        .find(|node| node.id == "xtb-results-summary")
        .unwrap();
    let help = after
        .nodes
        .iter()
        .find(|node| node.id == "help-open")
        .unwrap();
    assert!(dock.bounds.x >= help.bounds.x + help.bounds.width);
}

#[tokio::test]
#[ignore = "Opt-in compact workspace with a real renderer"]
async fn compact_inspector_leaves_bottom_dock_buttons_clickable() {
    use iced::advanced::{clipboard, renderer::Headless, widget::operation};
    use iced::mouse::{Button, Cursor, Event as MouseEvent};
    use iced::{Event, Rectangle, Size};

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let size = Size::new(1024., 700.);
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    let _ = app.update(Message::WindowSize(size));
    palette(&mut app, Action::Dock);
    let _ = app.update(Message::Inspector(crate::app::InspectorTab::Properties));
    assert!(app.inspector_open);
    let mut ui =
        iced_runtime::UserInterface::build(app.view(), size, Default::default(), &mut renderer);
    let mut controls = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
    ui.operate(&renderer, &mut operation::black_box(&mut controls));
    for (id, expected) in [
        ("xtb-results-dock", Action::Dock),
        ("xtb-results-collapse", Action::Collapse),
        ("xtb-results-close", Action::Close),
    ] {
        let control = controls.snapshot().nodes.iter().find(|node| node.id == id);
        let position = control
            .unwrap_or_else(|| panic!("Missing {id}"))
            .bounds
            .center();
        let mut messages = Vec::new();
        ui.update(
            &[
                Event::Mouse(MouseEvent::CursorMoved { position }),
                Event::Mouse(MouseEvent::ButtonPressed(Button::Left)),
                Event::Mouse(MouseEvent::ButtonReleased(Button::Left)),
            ],
            Cursor::Available(position),
            &mut renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        assert!(
            messages.iter().any(|message| matches!(
                message,
                Message::Xtb(XtbAction::Palette(action))
                    if std::mem::discriminant(action) == std::mem::discriminant(&expected)
            )),
            "{id} at {position:?}: {messages:?}",
        );
    }
}

/// Results replace Setup rather than stacking on it: Edit setup and Back to
/// results switch between them, Run is pinned below Setup only, and each
/// switch opens at the top of the inspector.
#[test]
fn setup_and_results_take_turns_and_each_opens_at_its_top() {
    let (mut app, _) = water(CalcTask::Optimize);
    app.inspector_open = true;
    app.inspector_tab = crate::app::InspectorTab::Predict;
    app.xtb.page = super::super::Page::Xtb;
    // A molecule run's progress and Cancel stay in Setup.
    assert!(!app.xtb_results_mode());
    let can_run = super::super::available();
    assert_eq!(
        app.predict_inspector_parts().1.is_some(),
        can_run,
        "Cancel replaces Run when the calculation engine is available"
    );
    let serial = app.tab.xtb.run.as_ref().expect("a run").serial;
    let finished = app.xtb_action(XtbAction::Event(serial, optimized(&START, &MOVED)));
    assert!(app.xtb_results_mode());
    assert!(finished.units() > 0, "the new results open at their top");
    assert!(
        app.predict_inspector_parts().1.is_none(),
        "no Run footer over Results"
    );

    assert_eq!(app.xtb_action(XtbAction::Setup(true)).units(), 1);
    assert!(!app.xtb_results_mode());
    assert!(
        app.xtb_palette_visible(),
        "Edit setup keeps the results open"
    );
    assert_eq!(app.predict_inspector_parts().1.is_some(), can_run);
    // Advanced opens in place inside Setup, with no jump to the end.
    assert_eq!(app.xtb_action(XtbAction::Advanced).units(), 0);
    assert!(app.xtb.settings.advanced);

    assert_eq!(app.xtb_action(XtbAction::Setup(false)).units(), 1);
    assert!(app.xtb_results_mode());
    assert!(app.predict_inspector_parts().1.is_none());

    // A new run leaves Edit setup; its results replace Setup again.
    send(&mut app, XtbAction::Setup(true));
    send(&mut app, XtbAction::Run);
    assert!(app.tab.xtb.editing_setup.is_none());
    assert!(!app.xtb_results_mode());
    event(&mut app, optimized(&MOVED, &MOVED));
    assert!(app.xtb_results_mode());

    // Back to results reopens a closed dock.
    palette(&mut app, Action::Close);
    assert!(!app.xtb_results_mode());
    send(&mut app, XtbAction::Setup(false));
    assert!(app.xtb_results_mode());
}
