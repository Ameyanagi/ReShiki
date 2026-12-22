//! Scheme review through the same messages as the row, menu and palette.
use super::*;
use crate::app::xtb::ts::card::tests::claisen;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
use crate::app::xtb::ts::card::tests::{diels_alder, hydrogen_transfer};
use fixtures::ions;
use reshiki as fixture_crate;
use reshiki::document::{Arrow, Point};
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
use reshiki::reactions::review::HYDROGEN_CHOICE_NOTE;
use reshiki::reactions::{Participant, Reaction};

#[path = "../../../../../crates/model/src/reactions/review/tests/fixtures.rs"]
mod fixtures;

fn app(doc: Document, arrow: u64) -> App {
    let (mut app, _) = App::new();
    app.tab.doc = doc;
    app.tab.selected = vec![arrow];
    app.tab.busy = false;
    app
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn mechanism_plates_warn_only_for_the_arrow_that_uses_the_drawn_transition_state() {
    let fixtures: [(&str, &[u8]); 6] = [
        (
            "Claisen",
            include_bytes!(
                "../../../../../tests/fixtures/transition-state-endpoints/claisen-allyl-vinyl-ether.rsk"
            ),
        ),
        (
            "Cope",
            include_bytes!(
                "../../../../../tests/fixtures/transition-state-endpoints/cope-hexa-1-5-diene.rsk"
            ),
        ),
        (
            "Diels–Alder",
            include_bytes!(
                "../../../../../tests/fixtures/transition-state-endpoints/diels-alder-butadiene-ethylene.rsk"
            ),
        ),
        (
            "Octatriene",
            include_bytes!(
                "../../../../../tests/fixtures/transition-state-endpoints/electrocyclic-octatriene.rsk"
            ),
        ),
        (
            "Hydrogen shift",
            include_bytes!(
                "../../../../../tests/fixtures/transition-state-endpoints/h-shift-penta-1-3-diene.rsk"
            ),
        ),
        (
            "SN2",
            include_bytes!(
                "../../../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
            ),
        ),
    ];
    for (name, bytes) in fixtures {
        let doc = Document::from_json(bytes).unwrap();
        let first = doc.arrows[0].id;
        let second = doc.arrows[1].id;
        let mut app = app(doc, first);
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::ReviewMap(first))));
        assert!(app.ts_review_open(), "{name}: {}", app.status);
        let _ = app.update(Action::Cancel.into());

        if matches!(name, "Cope" | "Hydrogen shift") {
            assert!(!app.tab.doc.atom_labels.maps);
            let source = with_roles(&app.tab.doc, first).unwrap();
            let plan = ts_plan::plan_for_review(&source, first).unwrap();
            if name == "Cope" {
                assert_eq!(plan.form, [(1, 6)]);
                assert_eq!(plan.break_, [(3, 4)]);
            } else {
                assert_eq!(plan.form, [(1, 6)]);
                assert_eq!(plan.break_, [(5, 6)]);
            }
        }

        let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![second])));
        app.tab.xtb.ts_card.barrier = false;
        for action in [TsAction::ReviewMap(second), TsAction::Calculate(second)] {
            let calculate = matches!(action, TsAction::Calculate(_));
            let _ = app.update(Message::Xtb(XtbAction::Ts(action)));
            assert!(app.ts_review_visible(), "{name}: {}", app.status);
            assert!(!app.xtb_running(), "{name}");
            assert!(
                app.tab.xtb.ts_endpoint_warning.is_some() || sheet(&app).endpoint_warning,
                "{name}"
            );
            if calculate
                && matches!(name, "Claisen" | "SN2")
                && let Some(dir) = std::env::var_os("RESHIKI_ENDPOINT_WARNING_QA")
            {
                use crate::appearance::Mode;
                let dir = std::path::PathBuf::from(dir);
                std::fs::create_dir_all(&dir).unwrap();
                if sheet_finding(&app) {
                    finish_mapping(&mut app);
                }
                for (theme, mode) in [("light", Mode::Light), ("dark", Mode::Dark)] {
                    app.appearance.mode = mode;
                    let size = iced::Size::new(1280., 820.);
                    let _ = app.update(Message::WindowSize(size));
                    let mut ui = crate::app::drawing_polish_qa::Ui::new(size, false).await;
                    let shot = dir.join(format!("after-{}-{theme}.png", name.to_ascii_lowercase()));
                    assert!(ui.semantics(&app).nodes.iter().any(|node| {
                        node.id == "ts.review.accept" && node.name == "Continue" && node.enabled
                    }));
                    let _ = ui.capture(&app, Some(&shot));
                }
            }
            if calculate && let Some(warning) = &app.tab.xtb.ts_endpoint_warning {
                let reason = warning.reason.clone();
                let task = app.update(Action::Accept.into());
                assert!(first_focuses_the_drawing(task).await, "{name}");
                assert_eq!(app.status, reason, "{name}");
                assert!(app.error && !app.xtb_running(), "{name}");
            } else {
                let _ = app.update(Action::Cancel.into());
            }
        }
        let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![
            first, second,
        ])));
        let _ = app.update(scheme::open_message());
        assert!(
            app.scheme_sheet_visible() || app.ts_review_visible(),
            "{name}: {}",
            app.status
        );
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn continuing_a_drawn_transition_state_warning_starts_the_energy_job() {
    let doc = Document::from_json(include_bytes!(
        "../../../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    ))
    .unwrap();
    let second = doc.arrows[1].id;
    let mut app = app(doc, second);
    app.tab.xtb.ts_card.barrier = false;
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(second))));
    assert!(app.ts_review_visible(), "{}", app.status);
    assert!(sheet(&app).endpoint_warning);
    if sheet_finding(&app) {
        finish_mapping(&mut app);
    }
    assert!(!app.xtb_running());
    let _ = app.update(Action::Accept.into());
    assert!(app.tab.xtb.energy_state.in_progress(), "{}", app.status);
    assert!(app.xtb_running());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn sheet_finding(app: &App) -> bool {
    app.tab
        .xtb
        .ts_review
        .as_ref()
        .is_some_and(|dialog| matches!(dialog.mapping, Mapping::Finding))
}

#[test]
fn stable_partial_and_coordination_bonds_are_allowed_as_reaction_endpoints() {
    for (name, elements, bonds, charge) in [
        (
            "delocalized benzene",
            &["C", "C", "C", "C", "C", "C"][..],
            &[
                (0, 1, 7),
                (1, 2, 7),
                (2, 3, 7),
                (3, 4, 7),
                (4, 5, 7),
                (5, 0, 7),
            ][..],
            None,
        ),
        (
            "acetate",
            &["C", "C", "O", "O"],
            &[(0, 1, 1), (1, 2, 7), (1, 3, 7)],
            Some((3, -1)),
        ),
        (
            "allyl cation",
            &["C", "C", "C"],
            &[(0, 1, 7), (1, 2, 7)],
            Some((0, 1)),
        ),
        (
            "metal coordination",
            &["N", "Zn"],
            &[(0, 1, 5)],
            Some((1, 2)),
        ),
        (
            "hypervalent sulfur",
            &["S", "O", "O", "F", "F", "F"],
            &[(0, 1, 7), (0, 2, 1), (0, 3, 1), (0, 4, 1), (0, 5, 1)],
            None,
        ),
        (
            "hypervalent phosphorus",
            &["P", "O", "F", "F", "F"],
            &[(0, 1, 7), (0, 2, 1), (0, 3, 1), (0, 4, 1)],
            None,
        ),
    ] {
        let mut doc = Document::default();
        let atoms: Vec<_> = elements
            .iter()
            .enumerate()
            .map(|(i, element)| doc.add_atom(element, Point::new(i as f32 * 25., 0.)))
            .collect();
        for &(a, b, order) in bonds {
            doc.add_bond(atoms[a], atoms[b], order, "dashed");
        }
        if let Some((atom, charge)) = charge {
            doc.atom_mut(atoms[atom]).unwrap().charge = charge;
        }
        let mut reaction = Reaction::new(0);
        reaction.reactants.push(Participant {
            atoms,
            coefficient: 1,
        });
        assert!(
            !species::has_drawn_transition_state(&doc, &reaction),
            "{name} is a stable species"
        );
    }
}

#[test]
fn rotated_transition_state_bracket_matches_its_interior() {
    use reshiki::graphics::{BracketSides, Graphic, GraphicKind};

    let mut doc = Document::default();
    let nitrogen = doc.add_atom("N", Point::new(25., 5.));
    let zinc = doc.add_atom("Zn", Point::new(30., 10.));
    doc.add_bond(nitrogen, zinc, 5, "dashed");
    let mut bracket = Graphic::dragged(
        doc.next_id(),
        GraphicKind::Brackets,
        Point::default(),
        Point::new(40., 20.),
        Default::default(),
        BracketSides::Both,
        false,
    );
    bracket.axis_x = Point::new(40., 40.);
    bracket.axis_y = Point::new(-20., 20.);
    bracket.superscript = Some("‡".into());
    doc.graphics.push(bracket);

    let mut reaction = Reaction::new(0);
    reaction.reactants.push(Participant {
        atoms: vec![nitrogen, zinc],
        coefficient: 1,
    });
    assert!(!species::has_drawn_transition_state(&doc, &reaction));

    doc.atom_mut(nitrogen).unwrap().position = Point::new(5., 25.);
    doc.atom_mut(zinc).unwrap().position = Point::new(10., 30.);
    assert!(species::has_drawn_transition_state(&doc, &reaction));
}

fn hydrogenation(oxygen: bool, condition: Option<&str>, drawn_hydrogen: bool) -> (Document, u64) {
    let mut doc = Document::default();
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(0., 0.),
        Point::new(100., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut reaction = Reaction::new(arrow);
    for product in [false, true] {
        let x = if product { 150. } else { -150. };
        let carbon = doc.add_atom("C", Point::new(x, 0.));
        let other = doc.add_atom(if oxygen { "O" } else { "C" }, Point::new(x + 40., 0.));
        doc.atom_mut(carbon).unwrap().map_num = 1;
        doc.atom_mut(other).unwrap().map_num = 2;
        doc.add_bond(carbon, other, if product { 1 } else { 2 }, "plain");
        let mut atoms = vec![carbon, other];
        if oxygen {
            for (i, y) in [-40., 40.].into_iter().enumerate() {
                let methyl = doc.add_atom("C", Point::new(x - 30., y));
                doc.atom_mut(methyl).unwrap().map_num = 3 + i as u32;
                doc.add_bond(carbon, methyl, 1, "plain");
                atoms.push(methyl);
            }
        }
        reaction
            .participants_mut(if product {
                reactions::Role::Product
            } else {
                reactions::Role::Reactant
            })
            .push(Participant {
                atoms,
                coefficient: 1,
            });
    }
    if drawn_hydrogen {
        let a = doc.add_atom("H", Point::new(-100., 80.));
        let b = doc.add_atom("H", Point::new(-60., 80.));
        doc.add_bond(a, b, 1, "plain");
        reaction.reactants.push(Participant {
            atoms: vec![a, b],
            coefficient: 1,
        });
    }
    if let Some(condition) = condition {
        reaction
            .annotations
            .push(condition_text(&mut doc, condition));
    }
    doc.reactions.push(reaction);
    (doc, arrow)
}

fn condition_text(doc: &mut Document, text: &str) -> u64 {
    let id = doc.next_id();
    doc.annotations.push(reshiki::document::Annotation {
        background: None,
        id,
        position: Point::new(35., -20.),
        text: text.into(),
        format: Default::default(),
        angle: 0.,
    });
    id
}

#[test]
fn hydrogen_conditions_recognize_gas_annotations_and_preserve_catalysts() {
    for (text, expected, catalyst) in [
        ("H2", vec![None], None),
        ("H2 (1 atm), Pd/C", vec![None], Some("Pd/C")),
        ("H2/Pd-C", vec![None], Some("Pd-C")),
        ("Pd-C/H2", vec![None], Some("Pd-C")),
        ("H₂ (balloon)", vec![None], None),
        ("3H2", vec![Some(3)], None),
        ("3 H₂", vec![Some(3)], None),
        ("H2 1 atm", vec![None], None),
        ("1 atm H2", vec![None], None),
        ("10 bar H2", vec![None], None),
        ("H2 gas", vec![None], None),
        ("H2 balloon", vec![None], None),
        ("H2O", vec![], None),
        ("H2SO4", vec![], None),
        ("NaBH4", vec![], None),
        ("NaH2", vec![], None),
        ("D2", vec![], None),
        ("H23", vec![], None),
        ("H₂+", vec![], None),
        ("1 atm H2SO4", vec![], None),
        ("10 bar D2", vec![], None),
    ] {
        let (doc, _) = hydrogenation(false, Some(text), false);
        let reaction = &doc.reactions[0];
        assert_eq!(
            species::hydrogen_conditions(&doc, reaction).collect::<Vec<_>>(),
            expected,
            "{text}"
        );
        if let Some(catalyst) = catalyst {
            assert_eq!(
                species::ignored(&doc, reaction, Some(1)).unwrap(),
                format!("Balanced by adding H₂\nTreated as conditions, not calculated: {catalyst}"),
                "{text}"
            );
        }
    }
}

#[test]
fn saved_linked_hydrogen_below_the_reactant_still_balances_the_reaction() {
    let (mut doc, _) = hydrogenation(false, Some("H2"), false);
    let note = &mut doc.annotations[0];
    note.position = Point::new(-130. - note.size().0 / 2., 20.);
    let doc = Document::from_json(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let reaction = &doc.reactions[0];
    assert_eq!(reaction.annotations, [doc.annotations[0].id]);
    assert!(reactions::condition_text(&doc, reaction).next().is_none());

    let (inputs, _) = species::inputs(&doc, reaction).unwrap();
    assert_eq!(species::added_hydrogen(&inputs), Some(1));
    assert!(species::validate(&inputs).is_ok());
}

#[test]
fn hydrogenation_review_labels_calculation_only_hydrogens() {
    for (element, drawn) in [("N", true), ("O", false)] {
        let (mut doc, arrow) = hydrogenation(true, (!drawn).then_some("H₂"), drawn);
        for atom in &mut doc.atoms {
            if atom.map_num == 2 {
                atom.element = element.into();
            }
        }
        let (inputs, _) = species::inputs(&doc, &doc.reactions[0]).unwrap();
        let plan = species::review_plan(&doc, arrow, &inputs).unwrap();
        let expected = format!("forms C1–H, {element}2–H · breaks H–H");
        let changes = Changes::read(&doc, arrow, Some(&plan)).unwrap();
        assert_eq!(changes.bonds, expected);
        let moves = format!("H moves: H₂ → C1 + {element}2");
        assert_eq!(changes.hydrogens, moves);
        if drawn {
            let review_only = Changes::read(&doc, arrow, None).unwrap();
            assert_eq!(review_only.bonds, expected);
            assert_eq!(review_only.hydrogens, moves);
        }
    }
}

fn nitro_reduction(text: &str, water: bool) -> (Document, u64) {
    let (mut doc, arrow) = hydrogenation(false, None, false);
    doc.atoms.clear();
    doc.bonds.clear();
    let mut reaction = Reaction::new(arrow);
    for product in [false, true] {
        let x = if product { 200. } else { -200. };
        let mut ring = Vec::new();
        for i in 0..6 {
            let angle = std::f32::consts::TAU * i as f32 / 6.;
            let atom = doc.add_atom("C", Point::new(x + 40. * angle.cos(), 40. * angle.sin()));
            doc.atom_mut(atom).unwrap().map_num = i + 1;
            ring.push(atom);
        }
        for (i, (&a, &b)) in ring.iter().zip(ring.iter().cycle().skip(1)).enumerate() {
            doc.add_bond(a, b, if i % 2 == 0 { 2 } else { 1 }, "plain");
        }
        let n = doc.add_atom("N", Point::new(x + 80., 0.));
        doc.atom_mut(n).unwrap().map_num = 7;
        doc.add_bond(ring[0], n, 1, "plain");
        ring.push(n);
        if !product {
            doc.atom_mut(n).unwrap().charge = 1;
        }
        for (index, y) in [-30., 30.].into_iter().enumerate() {
            if !product || water {
                let o = doc.add_atom("O", Point::new(x + 115., y));
                doc.atom_mut(o).unwrap().map_num = 8 + index as u32;
                if product {
                    reaction.products.push(Participant {
                        atoms: vec![o],
                        coefficient: 1,
                    });
                } else {
                    doc.atom_mut(o).unwrap().charge = if index == 0 { 0 } else { -1 };
                    doc.add_bond(n, o, if index == 0 { 2 } else { 1 }, "plain");
                    ring.push(o);
                }
            }
        }
        let side = if product {
            &mut reaction.products
        } else {
            &mut reaction.reactants
        };
        side.insert(
            0,
            Participant {
                atoms: ring,
                coefficient: 1,
            },
        );
    }
    reaction.annotations.push(condition_text(&mut doc, text));
    doc.reactions = vec![reaction];
    (doc, arrow)
}

#[test]
fn hydrogen_balance_checks_count_elements_isotopes_and_charge() {
    for text in ["H2, Pd/C", "3 H₂, Pd/C", "3 H2"] {
        let (doc, _) = nitro_reduction(text, true);
        let (inputs, shape) = species::inputs(&doc, &doc.reactions[0]).unwrap();
        assert_eq!(shape, (2, 3));
        assert_eq!(species::added_hydrogen(&inputs), Some(3));
        assert!(species::validate(&inputs).is_ok());
        let note = species::ignored(&doc, &doc.reactions[0], Some(3)).unwrap();
        assert!(note.starts_with("Balanced by adding 3 H₂"));
        assert_eq!(note.contains("Pd/C"), text.contains("Pd/C"));
    }
    for text in ["2 H₂", "H2O", "NaH2", "H₂+", "0 H₂"] {
        let (doc, _) = nitro_reduction(text, true);
        let (inputs, _) = species::inputs(&doc, &doc.reactions[0]).unwrap();
        assert!(species::added_hydrogen(&inputs).is_none());
        assert!(species::validate(&inputs).unwrap_err().contains("6 more H"));
    }
    for isotope in [false, true] {
        let (mut doc, _) = hydrogenation(false, Some("H₂"), false);
        let atom = &mut doc.atoms[2];
        if isotope {
            atom.isotope = 13;
        } else {
            atom.charge = 1;
        }
        let (inputs, _) = species::inputs(&doc, &doc.reactions[0]).unwrap();
        assert!(species::added_hydrogen(&inputs).is_none());
        assert!(species::validate(&inputs).is_err());
    }
}

#[test]
fn catalyst_requirement_only_applies_to_a_simple_carbon_double_bond_reduction() {
    let (mut doc, arrow) = hydrogenation(false, None, true);
    for element in ["C", "N"] {
        let reactant = doc.reactions[0].reactants[0].atoms[1];
        let product = doc.reactions[0].products[0].atoms[1];
        for id in [reactant, product] {
            doc.atom_mut(id).unwrap().element = element.into();
        }
        let (inputs, _) = species::inputs(&doc, &doc.reactions[0]).unwrap();
        let plan = species::review_plan(&doc, arrow, &inputs);
        assert!(plan.is_ok(), "{plan:?}");
        assert_eq!(
            species::barrier_note(&doc, &inputs, &plan),
            (element == "C").then_some(species::CATALYST_NOTE)
        );
    }
}

#[test]
fn an_explicit_metal_in_both_endpoints_leaves_the_barrier_eligible() {
    let (mut doc, arrow) = hydrogenation(false, None, true);
    for role in [reactions::Role::Reactant, reactions::Role::Product] {
        let carbon = doc.reactions[0].participants(role)[0].atoms[0];
        let position = doc.atom(carbon).unwrap().position.offset(0., -35.);
        let metal = doc.add_atom("Pd", position);
        let atom = doc.atom_mut(metal).unwrap();
        atom.map_num = 3;
        atom.no_implicit = true;
        doc.add_bond(metal, carbon, 1, "plain");
        doc.reactions[0].participants_mut(role)[0].atoms.push(metal);
    }
    let (inputs, _) = species::inputs(&doc, &doc.reactions[0]).unwrap();
    let plan = species::review_plan(&doc, arrow, &inputs);
    assert!(plan.is_ok(), "{plan:?}");
    assert_eq!(species::barrier_note(&doc, &inputs, &plan), None);
}

#[test]
fn the_profile_source_depends_on_the_added_hydrogen() {
    let (mut doc, arrow) = hydrogenation(false, Some("H₂, Pd/C"), false);
    let source = |doc: &Document| {
        super::super::profile::source_key(doc, &reactions::preview(doc, arrow).unwrap())
    };
    let original = source(&doc);
    doc.annotations[0].text = "1 H₂".into();
    assert_eq!(source(&doc), original);
    doc.annotations[0].text = "Pd/C".into();
    assert_ne!(source(&doc), original);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn calculate_hydrogenation(app: &mut App, arrow: u64) {
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    if let Some(dialog) = &app.tab.xtb.ts_review
        && matches!(dialog.mapping, Mapping::Finding)
    {
        let source = with_roles(&app.tab.doc, arrow).unwrap();
        let proposal =
            reshiki::reaction_mapping::propose(&source, arrow, Default::default()).map(Arc::new);
        let _ = app.update(Action::Ready(dialog.id, proposal).into());
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn finish_fake_energy_term(app: &mut App) {
    use reshiki::geometry::Point3;

    if let Some(job) = &app.tab.model_job {
        let state = &job.prepared.molecule().state;
        let mut positions: Vec<_> = (0..state.graph.atoms.len())
            .map(|index| Point3 {
                x: 1.5 * index as f64,
                y: 0.,
                z: 0.,
            })
            .collect();
        let mut parents = vec![];
        for (i, (atom, valence)) in state.graph.atoms.iter().zip(&state.valences).enumerate() {
            for j in 0..(u32::from(atom.explicit_hydrogens) + valence.implicit_hydrogens) {
                positions.push(Point3 {
                    x: positions[i].x,
                    y: (j as f64 * 2.).cos(),
                    z: (j as f64 * 2.).sin(),
                });
                parents.push(i);
            }
        }
        let _ = app.finish_model(positions, parents);
    }
    let run = app.tab.xtb.run.as_ref().expect(&app.status);
    assert!(run.ts.is_none(), "the gas-phase barrier must not run");
    let positions = run
        .launch
        .as_ref()
        .expect(&app.status)
        .frame
        .positions_angstrom
        .clone();
    app.xtb_test_finish_optimization(&positions, &positions);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn calculate_hydrogenation_returns_energy_and_explains_the_barrier() {
    for (mut doc, arrow, terms, added_note, barrier_note) in [
        {
            let (doc, arrow) = hydrogenation(false, Some("H2"), false);
            (
                doc,
                arrow,
                3,
                Some("Balanced by adding H₂"),
                species::CATALYST_NOTE,
            )
        },
        {
            let (doc, arrow) = hydrogenation(false, None, true);
            (doc, arrow, 3, None, species::CATALYST_NOTE)
        },
        {
            let (doc, arrow) = hydrogenation(true, Some("H₂"), false);
            (
                doc,
                arrow,
                3,
                Some("Balanced by adding H₂"),
                species::CATALYST_NOTE,
            )
        },
        {
            let (doc, arrow) = nitro_reduction("H2, Pd/C", true);
            (
                doc,
                arrow,
                5,
                Some("Balanced by adding 3 H₂"),
                species::ELEMENTARY_STEPS_NOTE,
            )
        },
    ] {
        if doc
            .annotations
            .first()
            .is_some_and(|note| note.text == "H2")
        {
            // Also exercise inferred roles and a free text box over the arrow.
            doc.reactions.clear();
            doc.atoms.iter_mut().for_each(|atom| atom.map_num = 0);
        }
        let ids: Vec<_> = doc.atoms.iter().map(|atom| atom.id).collect();
        let drawn_terms = terms - usize::from(added_note.is_some());
        let mut app = app(doc, arrow);
        calculate_hydrogenation(&mut app, arrow);
        if terms == 3 {
            assert!(
                !app.ts_review_open(),
                "one molecule of H₂ needs no energy review"
            );
        }
        if let Some(dialog) = &app.tab.xtb.ts_review {
            assert_eq!(dialog.mode, Mode::Energy);
            assert!(dialog.validate().is_ok());
            let _ = app.update(Action::Accept.into());
        }
        for _ in 0..terms {
            finish_fake_energy_term(&mut app);
        }
        assert!(!app.xtb_running(), "{}", app.status);
        assert_eq!(app.tab.doc.science.results.len(), drawn_terms);
        assert!(app.tab.doc.atoms.iter().map(|atom| atom.id).eq(ids));
        let (total, note) = app.xtb_energy_result(arrow, None);
        let energy = total.expect(&app.status).energy;
        assert!((energy - 5.070176 * reshiki::qcdata::KCAL_PER_HARTREE).abs() < 1e-8);
        assert_eq!(note, Some(barrier_note));
        if let Some(added_note) = added_note {
            assert!(app.status.contains(added_note), "{}", app.status);
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn calculation_only_hydrogen_keeps_desktop_batch_status() {
    use crate::app::xtb::ts::tests::{assert_batch_status, batch_capture, configure_batch_capture};

    let (doc, arrow) = hydrogenation(true, Some("H₂"), false);
    let mut app = app(doc, arrow);
    configure_batch_capture(&mut app);
    calculate_hydrogenation(&mut app, arrow);
    for index in 0..3 {
        assert_batch_status(&app, &batch_capture("hydrogen", "job", index));
        finish_fake_energy_term(&mut app);
    }
    assert_batch_status(&app, &batch_capture("hydrogen", "final", 0));
    assert_eq!(app.tab.doc.science.results.len(), 2);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn carbonyl_hydrogenation_with_barrier_off_also_starts_without_a_sheet() {
    let (doc, arrow) = hydrogenation(true, Some("H₂"), false);
    let mut app = app(doc, arrow);
    app.tab.xtb.ts_card.barrier = false;
    calculate_hydrogenation(&mut app, arrow);
    assert!(!app.ts_review_open());
    assert!(app.tab.xtb.energy_state.in_progress());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn balanced_nitro_reduction_calculates_energy_without_a_sheet_on_both_runs() {
    let (doc, arrow) = nitro_reduction("H2, Pd/C", true);
    let mut app = app(doc, arrow);
    for run in 1..=2 {
        calculate_hydrogenation(&mut app, arrow);
        assert!(
            !app.ts_review_open(),
            "Calculate {run} opened the review sheet"
        );
        assert!(app.tab.xtb.energy_state.in_progress());
        for _ in 0..5 {
            if !app.xtb_running() {
                break;
            }
            finish_fake_energy_term(&mut app);
        }
        assert!(!app.xtb_running(), "{}", app.status);
        let (energy, note) = app.xtb_energy_result(arrow, None);
        assert!(
            (energy.unwrap().energy - 5.070176 * reshiki::qcdata::KCAL_PER_HARTREE).abs() < 1e-8
        );
        assert_eq!(note, Some(species::ELEMENTARY_STEPS_NOTE));
        assert!(app.status.contains("Balanced by adding 3 H₂"));
    }
}

/// A rerun in which only the added H₂ is calculated stores no result: the
/// profile update it brings is its own Undo step, not part of the edit
/// before it.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn an_added_hydrogen_alone_does_not_join_the_edit_before_it() {
    use crate::app::xtb::{run::Event, tests};
    let (doc, arrow) = nitro_reduction("H2, Pd/C", true);
    let mut app = app(doc, arrow);
    calculate_hydrogenation(&mut app, arrow);
    for _ in 0..5 {
        if !app.xtb_running() {
            break;
        }
        finish_fake_energy_term(&mut app);
    }
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::PlaceEnergyProfile(
        Some(arrow),
    ))));
    let placed = |app: &App| {
        let graphic = app.tab.doc.graphics.last().unwrap();
        graphic.energy_profile.clone().expect("a placed profile")
    };
    let before = placed(&app);
    let unedited = app.tab.doc.clone();
    app.tab.doc.add_atom("O", Point::new(0., 300.));
    app.changed(unedited);
    let edited = app.tab.doc.clone();
    calculate_hydrogenation(&mut app, arrow);
    let run = app.tab.xtb.run.as_ref().expect(&app.status);
    let positions = run
        .launch
        .as_ref()
        .unwrap()
        .frame
        .positions_angstrom
        .clone();
    assert_eq!(positions.len(), 2, "only H₂ runs");
    let mut report = tests::optimization(&positions, &positions);
    report.energy -= 0.01;
    report.computed.energy -= 0.01;
    tests::event(&mut app, Event::Done(Ok(Arc::new(report))));
    assert!(!app.xtb_running(), "{}", app.status);
    assert_ne!(placed(&app), before, "the profile follows the new H₂");
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, edited, "{}", app.status);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
/// A 2→2 step whose bond changes all stay inside one reactant, as an allyl
/// bromide 1,3-shift beside a spectator chloride, is refused on the review
/// sheet before any species runs: no encounter complex can join them.
#[test]
fn a_two_to_two_review_refuses_reactants_that_never_bond() {
    let mut doc = Document::default();
    let mut side = |offset: f32, bonds: &[(usize, usize, u8)]| {
        let atoms: Vec<_> = [
            ("C", 0., 0.),
            ("C", 30., 0.),
            ("C", 60., 0.),
            ("Br", 30., 30.),
        ]
        .into_iter()
        .zip([1, 2, 3, 5])
        .map(|((element, x, y), map)| {
            let id = doc.add_atom(element, Point::new(offset + x, y));
            doc.atom_mut(id).unwrap().map_num = map;
            id
        })
        .collect();
        for &(a, b, order) in bonds {
            doc.add_bond(atoms[a], atoms[b], order, "plain");
        }
        let chloride = doc.add_atom("Cl", Point::new(offset + 90., 0.));
        let atom = doc.atom_mut(chloride).unwrap();
        atom.map_num = 4;
        atom.charge = -1;
        [atoms, vec![chloride]].map(|atoms| Participant {
            atoms,
            coefficient: 1,
        })
    };
    let reactants = side(-200., &[(0, 1, 1), (1, 2, 2), (0, 3, 1)]);
    let products = side(100., &[(0, 1, 2), (1, 2, 1), (2, 3, 1)]);
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(-40., 0.),
        Point::new(40., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut reaction = Reaction::new(arrow);
    reaction.reactants = reactants.into();
    reaction.products = products.into();
    doc.reactions.push(reaction);
    let mut app = app(doc, arrow);
    calculate_hydrogenation(&mut app, arrow);
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert_eq!(
        dialog.validate().unwrap_err(),
        "A 2→2 search needs a bond forming between the two reactants"
    );
    let _ = app.update(Action::Accept.into());
    assert!(!app.xtb_running());
    assert!(!app.tab.xtb.energy_state.in_progress());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn calculate_nitro_reduction_reports_missing_water_oxygen() {
    let (doc, arrow) = nitro_reduction("H2, Pd/C", false);
    let mut app = app(doc, arrow);
    calculate_hydrogenation(&mut app, arrow);
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    let error = dialog.validate().unwrap_err();
    assert!(error.contains("2 fewer O"), "{error}");
    assert_eq!(species::added_hydrogen(&dialog.inputs), None);
    let _ = app.update(Action::Accept.into());
    assert!(!app.xtb_running());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
#[ignore = "Needs the desktop helper binary in RESHIKI_INCHI_HELPER for its GFN2-xTB worker"]
async fn calculate_ethylene_hydrogenation_with_real_gfn2() {
    use crate::app::xtb::{job, run, tests::event};
    use reshiki::geometry::Client;

    let exe = std::path::PathBuf::from(std::env::var_os("RESHIKI_INCHI_HELPER").unwrap());
    let client = Client::new(exe.clone(), Default::default()).unwrap();
    let (doc, arrow) = hydrogenation(false, Some("H2"), false);
    let mut app = app(doc, arrow);
    calculate_hydrogenation(&mut app, arrow);
    for _ in 0..3 {
        if let Some(job) = &app.tab.model_job {
            let generation = client
                .generate(&job.prepared, job.force_field)
                .await
                .unwrap();
            let _ = app.finish_model(
                generation.conformer.positions,
                generation.conformer.hydrogen_parents,
            );
        }
        let run = app.tab.xtb.run.as_ref().expect(&app.status);
        assert!(run.ts.is_none());
        let launch = run.launch.as_ref().expect(&app.status);
        let report = reshiki_xtb_jobs::run::run(
            &exe,
            job(&run.config, &launch.frame, vec![]),
            &Default::default(),
            |_| {},
        )
        .unwrap();
        event(&mut app, run::Event::Done(Ok(Arc::new(report))));
    }
    let (total, note) = app.xtb_energy_result(arrow, None);
    let energy = total.expect(&app.status).energy;
    eprintln!("Ethylene + H₂ → ethane, GFN2-xTB ΔE = {energy:.4} kcal/mol");
    assert!((energy + 51.7).abs() < 0.5, "{energy}");
    assert_eq!(note, Some(species::CATALYST_NOTE));
}

#[test]
fn an_ion_pair_model_gives_each_ion_its_own_charge() {
    use reshiki::models3d::{ForceField, Model3d, Placed};
    let mut doc = Document::default();
    let ion = |doc: &mut Document, element: &str, charge: i32, x: f32| {
        let id = doc.add_atom(element, Point::new(x, 0.));
        doc.atom_mut(id).unwrap().charge = charge;
        id
    };
    let sodium = ion(&mut doc, "Na", 1, 0.);
    let chloride = ion(&mut doc, "Cl", -1, 40.);
    let products = [ion(&mut doc, "Na", 1, 200.), ion(&mut doc, "Cl", -1, 240.)];
    // The reactants are an opened ion pair: one model holds both ions.
    let placed = [(sodium, 0.), (chloride, 2.4)]
        .map(|(id, x)| Placed {
            id,
            xyz: [x, 0., 0.],
        })
        .to_vec();
    doc.models
        .push(Model3d::new(&doc, placed, vec![], ForceField::Mmff94s));
    reshiki::models3d::require_version(&mut doc);
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(80., 0.),
        Point::new(160., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut reaction = Reaction::new(arrow);
    let participant = |atoms: &[u64]| Participant {
        atoms: atoms.to_vec(),
        coefficient: 1,
    };
    reaction.reactants = vec![participant(&[sodium, chloride])];
    reaction.products = vec![participant(&products)];
    doc.reactions.push(reaction);
    let (inputs, _) = species::inputs(&doc, &doc.reactions[0]).unwrap();
    let charges: Vec<&str> = inputs.iter().map(|input| input.charge.as_str()).collect();
    assert_eq!(charges, ["1", "-1", "1", "-1"]);
    assert!(species::validate(&inputs).is_ok());
}

#[test]
fn annotated_hydrogen_balances_review_inputs() {
    for condition in ["H2", "H₂", "1 H₂", "H₂, Pd/C"] {
        let (doc, _) = hydrogenation(false, Some(condition), false);
        let (inputs, _) = species::inputs(&doc, &doc.reactions[0]).unwrap();
        let checked = species::validate(&inputs).unwrap();
        assert_eq!(checked.len(), 3);
        assert_eq!(
            checked.iter().filter(|item| item.atoms.is_empty()).count(),
            1
        );
    }
}

#[test]
fn annotated_hydrogen_has_a_calculation_only_atom_map() {
    let (doc, arrow) = hydrogenation(false, Some("H₂"), false);
    let (inputs, _) = species::inputs(&doc, &doc.reactions[0]).unwrap();
    let plan = species::review_plan(&doc, arrow, &inputs).unwrap();
    let mapping = plan.dihydrogen.unwrap();
    assert!(!mapping.ambiguous);
    assert_eq!(mapping.assignments.len(), 2);
    for assignment in mapping.assignments {
        assert!(doc.atom(assignment.product_site).is_some());
        assert!(doc.atom(assignment.reactant_atom).is_none());
        assert!(doc.atom(assignment.product_atom).is_none());
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn open(app: &mut App, mode: Mode) {
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Review(mode, None))));
}

fn drawn_claisen() -> (Document, u64) {
    let (mut doc, arrow) = claisen();
    let reaction = doc.reactions.pop().unwrap();
    doc.arrows[0].start = Point::new(110., 0.);
    doc.arrows[0].end = Point::new(250., 0.);
    for (participants, start) in [(&reaction.reactants, -80.), (&reaction.products, 310.)] {
        for (index, id) in participants[0].atoms.iter().enumerate() {
            let atom = doc.atom_mut(*id).unwrap();
            atom.position = Point::new(start + 25. * index as f32, 0.);
            atom.map_num = 0;
        }
    }
    doc.add_atom("O", Point::new(180., -32.));
    (doc, arrow)
}

#[test]
fn palette_counts_assigned_and_inferred_arrows_together() {
    let (mut doc, inferred) = drawn_claisen();
    let mut reaction = reactions::preview(&doc, inferred).unwrap();
    assert!(reaction.ready());
    let assigned = doc.next_id();
    doc.arrows.push(Arrow::new(
        assigned,
        Point::new(110., 400.),
        Point::new(250., 400.),
        Default::default(),
        Default::default(),
    ));
    reaction.arrow = assigned;
    doc.reactions.push(reaction);

    let mut app = app(doc, assigned);
    assert_eq!(app.xtb_review_target(), Some(assigned));
    app.tab.selected.clear();
    assert_eq!(app.xtb_review_target(), None);
    app.tab.doc.reactions.clear();
    app.tab.doc.arrows[1].purpose = reshiki::purpose::Purpose::Illustration;
    assert_eq!(app.xtb_review_target(), Some(inferred));
    app.tab.selected = vec![assigned];
    assert_eq!(app.xtb_review_target(), None);
}

#[test]
fn barrier_support_uses_inferred_or_current_roles_without_requiring_an_atom_map() {
    let (doc, arrow) = drawn_claisen();
    let mut app = app(doc, arrow);
    assert!(app.xtb_reaction_supports_barrier(arrow));
    assert!(app.tab.doc.reactions.is_empty());
    app.tab.doc.reactions.push(Reaction::new(arrow));
    assert!(!app.xtb_reaction_supports_barrier(arrow));
}

#[test]
fn barrier_support_counts_molecular_species_and_rejects_coefficients() {
    let (mut doc, arrow) = ions(false);
    let left: Vec<_> = doc.reactions[0]
        .reactants
        .iter()
        .flat_map(|participant| participant.atoms.iter().copied())
        .collect();
    doc.add_bond(left[0], left[1], 1, "plain");
    doc.reactions[0].reactants = vec![Participant {
        atoms: left,
        coefficient: 1,
    }];
    let right = doc.reactions[0]
        .products
        .iter()
        .flat_map(|participant| participant.atoms.iter().copied())
        .collect();
    doc.reactions[0].products = vec![Participant {
        atoms: right,
        coefficient: 1,
    }];
    let mut app = app(doc, arrow);
    assert_eq!(
        species::shape(&app.tab.doc, &app.tab.doc.reactions[0]),
        Ok((1, 2))
    );
    assert!(app.xtb_reaction_supports_barrier(arrow));
    let reaction = &mut app.tab.doc.reactions[0];
    std::mem::swap(&mut reaction.reactants, &mut reaction.products);
    assert!(app.xtb_reaction_supports_barrier(arrow));
    app.tab.doc.reactions[0].reactants[0].coefficient = 2;
    assert!(!app.xtb_reaction_supports_barrier(arrow));
    app.tab.doc.reactions[0].reactants[0].coefficient = 1;
    let extra = app.tab.doc.add_atom("O", Point::new(-30., 0.));
    app.tab.doc.reactions[0].reactants[0].atoms.push(extra);
    assert!(!app.xtb_reaction_supports_barrier(arrow));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn unified_calculate_and_rerun_shortcut_follow_the_same_output_choices() {
    for shortcut in [false, true] {
        for (barrier, energy, free, transition_state) in [
            (true, true, false, true),
            (true, false, false, true),
            (false, true, false, false),
            (false, false, true, false),
            (true, false, true, true),
        ] {
            let (doc, arrow) = claisen();
            let mut app = app(doc, arrow);
            app.tab.xtb.ts_card.barrier = barrier;
            app.tab.xtb.ts_card.reaction_energy = energy;
            app.tab.xtb.ts_card.free_energy = free;
            assert!(app.xtb_can_calculate_reaction(arrow));
            let action = if shortcut {
                XtbAction::Entry(super::super::super::Entry::Rerun)
            } else {
                XtbAction::Ts(TsAction::Calculate(arrow))
            };
            let _ = app.update(Message::Xtb(action));
            if transition_state {
                assert!(app.ts_review_visible(), "a first barrier run shows its map");
                let _ = app.update(Action::Accept.into());
            }
            let run = app
                .tab
                .xtb
                .run
                .as_ref()
                .expect("the chosen calculation starts");
            assert_eq!(run.ts.is_some(), transition_state);
            if let Some(ts) = &run.ts {
                assert_eq!(ts.request.free_energy, free);
            } else {
                assert_eq!(
                    run.config.task,
                    if free {
                        CalcTask::OptFreq
                    } else {
                        CalcTask::Optimize
                    }
                );
            }
            assert!(!app.xtb_can_calculate_reaction(arrow));
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn unsupported_barrier_falls_back_to_energy_and_no_effective_output_blocks_calculate() {
    let (mut doc, arrow) = ions(false);
    for atom in &mut doc.atoms {
        atom.element = if atom.map_num == 1 { "O" } else { "C" }.into();
        atom.charge = 0;
    }
    // A third molecule on each side: 3→3 has no barrier search.
    for (product, x) in [(false, 44.), (true, 229.)] {
        let ne = doc.add_atom("Ne", Point::new(x, 0.));
        doc.atom_mut(ne).unwrap().map_num = 3;
        let reaction = &mut doc.reactions[0];
        let side = if product {
            &mut reaction.products
        } else {
            &mut reaction.reactants
        };
        side.push(Participant {
            atoms: vec![ne],
            coefficient: 1,
        });
    }
    for (energy, free) in [(false, false), (true, false), (false, true)] {
        let mut app = app(doc.clone(), arrow);
        app.tab.xtb.ts_card.reaction_energy = energy;
        app.tab.xtb.ts_card.free_energy = free;
        assert!(!app.xtb_reaction_supports_barrier(arrow));
        assert_eq!(app.xtb_can_calculate_reaction(arrow), energy || free);
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
        assert_eq!(app.xtb_running(), energy || free);
        if let Some(run) = &app.tab.xtb.run {
            assert!(run.ts.is_none());
            assert_eq!(
                run.config.task,
                if free {
                    CalcTask::OptFreq
                } else {
                    CalcTask::Optimize
                }
            );
        }
    }
    let (doc, arrow) = claisen();
    let mut app = app(doc, arrow);
    app.tab.xtb.ts_card.reaction_energy = false;
    app.tab.xtb.ts_card.barrier = false;
    assert!(!app.xtb_can_calculate_reaction(arrow));
    let _ = app.update(Message::Xtb(XtbAction::Entry(
        super::super::super::Entry::Rerun,
    )));
    assert!(!app.xtb_running());
    assert!(!app.ts_review_open());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn unchanged_chain(carbons: u32, mapped: bool) -> (Document, u64) {
    use reshiki::reactions::Role;
    let (mut doc, arrow) = ions(false);
    doc.atoms.clear();
    for side in [Role::Reactant, Role::Product] {
        let mut atoms = Vec::new();
        for i in 0..carbons {
            let id = doc.add_atom("C", Point::new(i as f32 * 24., 0.));
            if mapped {
                doc.atom_mut(id).unwrap().map_num = i + 1;
            }
            if let Some(&previous) = atoms.last() {
                doc.add_bond(previous, id, 1, "plain");
            }
            atoms.push(id);
        }
        let participants = match side {
            Role::Reactant => &mut doc.reactions[0].reactants,
            Role::Product => &mut doc.reactions[0].products,
            Role::Agent => unreachable!(),
        };
        *participants = vec![Participant {
            atoms,
            coefficient: 1,
        }];
    }
    (doc, arrow)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn refused_barrier_keeps_the_gfn_ff_endpoint_button_enabled() {
    use crate::app::xtb::{level::Level, ts::card::tests::ViewHarness};
    use reshiki::qcdata::XtbMethod;

    let (doc, arrow) = unchanged_chain(227, true);
    let mut app = app(doc, arrow);
    app.xtb_set_level(Level::gas(XtbMethod::GfnFf));
    assert!(app.tab.xtb.ts_card.barrier);
    let ui = ViewHarness::new().await;
    let footer = ui.inspect(app.xtb_reaction_parts(arrow).1.unwrap());
    assert!(footer.texts.iter().any(|text| text == "Run · ΔE"));
    assert!(
        footer
            .semantics
            .nodes
            .iter()
            .any(|node| node.id == "xtb-ts-calculate" && node.enabled)
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn refused_barrier_runs_the_energy_batch_from_calculate_and_rerun() {
    for (carbons, mapped, reason) in [
        (2, true, "no bonds forming or breaking"),
        (227, true, "up to 682 atoms"),
        (227, false, "up to 682 atoms"),
    ] {
        let (doc, arrow) = unchanged_chain(carbons, mapped);
        assert!(
            barrier_refusal(&ts_plan::plan_for_review(&doc, arrow))
                .unwrap()
                .reason()
                .contains(reason)
        );
        for action in [
            XtbAction::Ts(TsAction::Calculate(arrow)),
            XtbAction::Entry(super::super::super::Entry::Rerun),
        ] {
            let mut app = app(doc.clone(), arrow);
            let _ = app.update(Message::Xtb(action));
            if carbons == 2 {
                // No bond changes: a pin may still set the reaction, or
                // Run gives ΔE alone.
                assert!(app.ts_review_visible());
                assert_eq!(sheet(&app).run_label(), "Run energy only");
                assert!(!app.xtb_running());
                continue;
            }
            assert!(!app.ts_review_open());
            assert!(app.tab.xtb.run.as_ref().is_some_and(|run| run.ts.is_none()));
            assert!(app.tab.xtb.energy_state.in_progress());
            assert!(
                app.xtb_energy_result(arrow, None)
                    .1
                    .unwrap()
                    .contains(reason)
            );
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn failed_automatic_mapping_falls_back_only_when_reaction_energy_is_selected() {
    let (mut doc, arrow) = claisen();
    for atom in &mut doc.atoms {
        atom.map_num = 0;
    }
    let reason = "Could not find atom correspondence";
    for (energy, free) in [(true, false), (false, true), (false, false)] {
        let mut app = app(doc.clone(), arrow);
        app.tab.xtb.ts_card.reaction_energy = energy;
        app.tab.xtb.ts_card.free_energy = free;
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
        assert!(app.xtb_automatic_mapping_pending(arrow));
        let id = app.tab.xtb.ts_review.as_ref().unwrap().id;
        let _ = app.update(Action::Ready(id, Err(reason.into())).into());
        assert_eq!(app.tab.doc, doc);
        if energy || free {
            assert!(!app.ts_review_open());
            let run = app.tab.xtb.run.as_ref().unwrap();
            assert!(run.ts.is_none());
            assert_eq!(
                run.config.task,
                if free {
                    CalcTask::OptFreq
                } else {
                    CalcTask::Optimize
                }
            );
            assert_eq!(app.xtb_energy_result(arrow, None).1, Some(reason));
        } else {
            let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
            assert_eq!(dialog.mode, Mode::TransitionState);
            assert_eq!(dialog.validate().unwrap_err(), reason);
            assert!(!app.xtb_running());
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn an_automatic_map_with_no_bond_changes_waits_for_a_pin_or_energy_only() {
    let (mut doc, arrow) = ions(false);
    doc.atoms.retain(|atom| atom.map_num == 1);
    for atom in &mut doc.atoms {
        atom.map_num = 0;
        atom.charge = 0;
        atom.element = "O".into();
    }
    doc.reactions[0].reactants.truncate(1);
    doc.reactions[0].products.truncate(1);
    let before = doc.clone();
    let mut app = app(doc, arrow);
    assert!(app.tab.xtb.ts_card.barrier && app.tab.xtb.ts_card.reaction_energy);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    finish_mapping(&mut app);
    assert!(app.ts_review_visible());
    let dialog = sheet(&app);
    assert_eq!(dialog.mode, Mode::TransitionState);
    assert!(dialog.energy_only() && dialog.validate().is_ok());
    assert!(!app.xtb_running());
    let _ = app.update(Action::Cancel.into());
    assert!(!app.xtb_running() && !app.tab.xtb.energy_state.in_progress());
    assert_eq!(app.tab.doc, before);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn free_energy_choice_is_kept_while_a_review_waits() {
    let (doc, arrow) = claisen();
    let mut app = app(doc, arrow);
    app.tab.xtb.ts_card.free_energy = true;
    let _ = app.xtb_review_show(Mode::Energy, Some(arrow));
    assert!(!app.xtb_can_calculate_reaction(arrow));
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert_eq!(dialog.task, CalcTask::OptFreq);
    app.tab.xtb.ts_card.free_energy = false;
    let _ = app.update(Action::Accept.into());
    assert_eq!(
        app.tab.xtb.run.as_ref().unwrap().config.task,
        CalcTask::OptFreq
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn finish_mapping(app: &mut App) {
    finish_mapping_with(app, |_| {});
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn finish_mapping_with(app: &mut App, change: impl FnOnce(&mut Proposal)) {
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert!(matches!(dialog.mapping, Mapping::Finding));
    let document = dialog
        .scheme
        .as_ref()
        .map_or(&app.tab.doc, |(_, document)| document.as_ref());
    let source = with_roles(document, dialog.arrow).unwrap();
    let mut proposal =
        reshiki::reaction_mapping::propose(&source, dialog.arrow, Default::default()).unwrap();
    change(&mut proposal);
    let _ = app.update(Action::Ready(dialog.id, Ok(Arc::new(proposal))).into());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn pasting_unlabelled_claisen_starts_a_three_three_shift() {
    use iced::futures::StreamExt;
    use reshiki::{editing, engine::LocalEngine};

    let mut app = app(Document::default(), 0);
    app.engine = LocalEngine::in_process();
    for (smiles, x) in [("C=CCOC=C", -200.), ("C=CCCC=O", 200.)] {
        app.tab.selected.clear();
        let task = app.pasted(Some(smiles.into()));
        let mut events = iced_runtime::task::into_stream(task).unwrap();
        let Some(iced_runtime::Action::Output(message @ Message::EngineFinished { .. })) =
            events.next().await
        else {
            panic!("Missing pasted molecule")
        };
        let _ = app.update(message);
        assert_eq!(app.tab.selected.len(), 6, "{}", app.status);
        let at = editing::center(&app.tab.doc, &app.tab.selected);
        let ids = app.tab.selected.clone();
        app.tab.doc.translate(&ids, x - at.x, -at.y);
    }
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        arrow,
        Point::new(-50., 0.),
        Point::new(50., 0.),
        Default::default(),
        Default::default(),
    ));
    assert!(app.tab.doc.atoms.iter().all(|a| a.map_num == 0));
    assert!(app.tab.doc.reactions.is_empty());
    let task = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    let mut events = iced_runtime::task::into_stream(task).expect("TS review schedules the mapper");
    while let Some(event) = events.next().await {
        let iced_runtime::Action::Output(message) = event else {
            continue;
        };
        let inner = match &message {
            Message::Tab(_, inner) => inner.as_ref(),
            message => message,
        };
        if matches!(
            inner,
            Message::Xtb(XtbAction::Ts(TsAction::ReviewSheet(Action::Ready(..))))
        ) {
            let _ = app.update(message);
            break;
        }
    }
    let _ = app.update(Action::Accept.into());
    let ts = app
        .xtb_live_ts()
        .expect("The accepted map starts the TS search");
    assert_eq!(
        Changes::from_plan(&app.tab.doc, &ts.request.plan).bonds,
        "forms C1–C6 · breaks C3–O4"
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn sure_auto_map_is_found_silently_then_reviewed_once_and_committed_together() {
    let (doc, arrow) = drawn_claisen();
    let before = doc.clone();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(!app.xtb_running());
    assert!(
        !app.ts_review_visible(),
        "A sure map is found without a modal"
    );
    assert!(app.xtb_automatic_mapping_pending(arrow));
    assert!(!app.xtb_automatic_mapping_pending(arrow + 1));
    assert_eq!(app.inspector_tab, InspectorTab::Predict);
    assert_eq!(app.xtb.page, Page::Xtb);
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert!(dialog.inferred);
    assert_eq!(dialog.inputs.len(), 2);
    assert_eq!(
        dialog.ignored.as_deref(),
        Some("Treated as conditions, not calculated: H₂O")
    );
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    finish_mapping_with(&mut app, |proposal| {
        assert!(proposal.complete && !proposal.multiple_best);
    });
    assert!(
        app.ts_review_visible(),
        "a first run shows its automatic map"
    );
    assert!(!app.xtb_running());
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Action::Accept.into());
    assert_eq!(
        Changes::from_plan(&app.tab.doc, &scheme_plan(&app.tab.doc, arrow).unwrap()).bonds,
        "forms C1–C6 · breaks O3–C4"
    );
    assert!(!app.ts_review_open());
    assert!(!app.xtb_automatic_mapping_pending(arrow));
    assert!(app.xtb_running());
    assert_eq!(app.tab.doc.reactions.len(), 1);
    assert_eq!(app.tab.doc.reactions[0].agents.len(), 1);
    assert_eq!(app.xtb_reaction_bond_marks().len(), 2);
    assert!(
        app.tab.doc.reactions[0].reactants[0]
            .atoms
            .iter()
            .all(|id| app.tab.doc.atom(*id).unwrap().map_num != 0)
    );
    assert!(app.tab.history.can_undo());
    assert_eq!(app.tab.history.undo_frames().len(), 1);
    assert_eq!(
        app.tab
            .xtb
            .run
            .as_ref()
            .unwrap()
            .ts
            .as_ref()
            .unwrap()
            .request
            .images,
        15
    );
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.reactions, before.reactions);
    assert!(
        app.tab
            .doc
            .atoms
            .iter()
            .zip(before.atoms)
            .all(|(after, before)| after.map_num == before.map_num)
    );
    assert!(!app.tab.history.can_undo());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn inferred_claisen_completes_a_partial_map_and_keeps_existing_labels() {
    let (mut doc, arrow) = drawn_claisen();
    let (reference, _) = claisen();
    for atom in &mut doc.atoms {
        if let Some(src) = reference.atom(atom.id).filter(|a| a.map_num != 6) {
            atom.map_num = src.map_num;
        }
    }
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    finish_mapping_with(&mut app, |p| assert!(p.complete && !p.multiple_best));
    let _ = app.update(Action::Accept.into());
    for atom in &reference.atoms {
        assert_eq!(app.tab.doc.atom(atom.id).unwrap().map_num, atom.map_num);
    }
    assert!(app.xtb_running());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn edit_map_hands_off_the_inferred_proposal_without_editing_the_drawing() {
    let (doc, arrow) = drawn_claisen();
    let before = doc.clone();
    let mut app = app(doc, arrow);
    let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
    assert!(app.ts_review_visible());
    finish_mapping(&mut app);
    let _ = app.update(Action::EditMap.into());
    assert!(!app.ts_review_open());
    assert_eq!(app.inspector_tab, InspectorTab::Reactions);
    assert_eq!(app.tab.doc, before);
    assert!(app.tab.mapping.proposal().is_some());
    let _ = app.update(Message::Mapping(
        crate::app::reaction_mapping::Action::ApplyProposal,
    ));
    assert_eq!(app.tab.doc.reactions.len(), 1);
    assert!(app.tab.history.can_undo());
    assert!(!app.xtb_running());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn an_ambiguous_added_species_map_can_skip_its_barrier_and_keep_the_scheme_open() {
    let (doc, plan) = scheme::plan::example();
    let before = doc.clone();
    let mut app = self::app(doc, plan.arrows[0]);
    app.tab.selected = plan.arrows;
    let scheme = |action| Message::Xtb(XtbAction::Ts(TsAction::Scheme(action)));
    let _ = app.update(scheme(scheme::Action::Open));
    for quantity in [scheme::Quantity::FreeEnergy, scheme::Quantity::FreeBarrier] {
        let _ = app.update(scheme(scheme::Action::Toggle(0, quantity)));
    }
    let _ = app.update(scheme(scheme::Action::Run));
    finish_mapping_with(&mut app, |proposal| proposal.multiple_best = true);
    assert!(app.ts_review_visible());
    assert!(app.tab.xtb.ts_review.as_ref().unwrap().detached_map);
    let _ = app.update(Action::EditMap.into());
    assert!(
        app.ts_review_visible(),
        "The detached map cannot open in the drawing"
    );
    let _ = app.update(Action::SkipBarrier.into());
    assert!(!app.ts_review_open());
    assert!(app.xtb_scheme_running());
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
async fn next_scheme_review(task: Task<Message>) -> Message {
    use iced::futures::StreamExt;

    let mut stream = iced_runtime::task::into_stream(task).expect("continue the map queue");
    while let Some(event) = stream.next().await {
        let iced_runtime::Action::Output(message) = event else {
            continue;
        };
        let action = match &message {
            Message::Tab(_, inner) => inner.as_ref(),
            message => message,
        };
        if matches!(
            action,
            Message::Xtb(XtbAction::Ts(TsAction::Scheme(scheme::Action::Next(_))))
        ) {
            return message;
        }
    }
    panic!("a failed map must queue the following step");
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn a_balanced_hydrogenation_without_catalyst_keeps_the_scheme_energy() {
    for free_energy in [false, true] {
        let (doc, plan) = scheme::plan::example();
        let before = doc.clone();
        let second = plan.arrows[1];
        let mut app = self::app(doc, second);
        app.tab.selected = plan.arrows;
        let scheme = |action| Message::Xtb(XtbAction::Ts(TsAction::Scheme(action)));
        let _ = app.update(scheme(scheme::Action::Open));
        // Only step 2 needs a map, and its electronic endpoint energy was off.
        let _ = app.update(scheme(scheme::Action::Toggle(0, scheme::Quantity::Barrier)));
        let _ = app.update(scheme(scheme::Action::Toggle(1, scheme::Quantity::Energy)));
        if free_energy {
            let _ = app.update(scheme(scheme::Action::Toggle(
                1,
                scheme::Quantity::FreeEnergy,
            )));
            let _ = app.update(scheme(scheme::Action::Toggle(
                1,
                scheme::Quantity::FreeBarrier,
            )));
        }
        let _ = app.update(scheme(scheme::Action::Run));
        assert!(app.xtb_automatic_mapping_pending(second));
        assert!(!app.ts_review_visible());
        let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
        let id = dialog.id;
        let (_, document) = dialog.scheme.as_ref().unwrap();
        let source = with_roles(document, second).unwrap();
        let proposal =
            reshiki::reaction_mapping::propose(&source, second, Default::default()).unwrap();
        assert_eq!(proposal.unmatched_reactants, 2);
        let candidate = proposal.apply(&source, true).unwrap();
        let plan = ts_plan::plan_for_review(&candidate, second).unwrap();
        assert_eq!(plan.dihydrogen.unwrap().assignments.len(), 2);
        let task = app.update(Action::Ready(id, Ok(Arc::new(proposal))).into());
        assert!(!app.ts_review_open());
        assert!(app.xtb_scheme_running());
        let state = app.tab.xtb.scheme.as_ref().unwrap();
        let (options, notes) = state.reviewed_step(1).unwrap();
        assert_eq!(
            options,
            scheme::run::StepOptions {
                reaction_energy: true,
                barrier: false,
                free_energy,
                free_barrier: false,
            }
        );
        assert!(
            notes
                .iter()
                .any(|note| note == "Barrier skipped: needs the catalyst in the drawing")
        );
        let _ = next_scheme_review(task).await;
        // The next event starts native work. This test stops at its boundary.
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
        let _ = app.update(scheme(scheme::Action::Cancel));
        let (options, notes) = app
            .tab
            .xtb
            .scheme
            .as_ref()
            .unwrap()
            .reviewed_step(1)
            .unwrap();
        assert_eq!(options, scheme::run::StepOptions::default());
        assert!(
            notes
                .iter()
                .all(|note| !note.starts_with("Barrier skipped:"))
        );
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn a_failed_map_continues_to_the_next_barrier_review() {
    let (doc, plan) = scheme::plan::example();
    let first = plan.arrows[0];
    let second = plan.arrows[1];
    let mut app = self::app(doc.clone(), first);
    app.tab.selected = plan.arrows;
    for action in [scheme::Action::Open, scheme::Action::Run] {
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Scheme(action))));
    }
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert_eq!(dialog.arrow, first);
    let task =
        app.update(Action::Ready(dialog.id, Err("The atom map could not be built".into())).into());
    let next = next_scheme_review(task).await;
    let _ = app.update(next);
    assert_eq!(app.tab.xtb.ts_review.as_ref().unwrap().arrow, second);
    assert!(app.ts_review_open());
    let (options, _) = app
        .tab
        .xtb
        .scheme
        .as_ref()
        .unwrap()
        .reviewed_step(0)
        .unwrap();
    assert!(options.reaction_energy);
    assert!(!options.barrier && !options.free_barrier);
    assert_eq!(app.tab.doc, doc);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_drawn_only_scheme_map_still_opens_in_the_drawing() {
    let (mut doc, first) = hydrogen_transfer();
    let mut arrow = doc.arrows[0].clone();
    arrow.id = doc.next_id();
    let second = arrow.id;
    doc.arrows.push(arrow);
    let mut reverse = doc.reactions[0].clone();
    reverse.arrow = second;
    std::mem::swap(&mut reverse.reactants, &mut reverse.products);
    doc.reactions.push(reverse);
    let before = doc.clone();
    let mut app = self::app(doc, first);
    app.tab.selected = vec![first, second];
    for action in [scheme::Action::Open, scheme::Action::Run] {
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Scheme(action))));
    }
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert!(!dialog.detached_map);
    let _ = app.update(Action::SkipBarrier.into());
    assert!(app.ts_review_open());
    let _ = app.update(Action::EditMap.into());
    assert!(!app.ts_review_open());
    assert!(!app.xtb_scheme_running());
    assert_eq!(app.inspector_tab, InspectorTab::Reactions);
    assert_eq!(app.tab.doc, before);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_scheme_proposal_handoff_can_auto_map_and_apply_the_full_drawing() {
    use crate::app::reaction_mapping::Action as MapAction;

    let (mut doc, first) = hydrogen_transfer();
    for atom in &mut doc.atoms {
        atom.map_num = 0;
    }
    let mut arrow = doc.arrows[0].clone();
    arrow.id = doc.next_id();
    let second = arrow.id;
    doc.arrows.push(arrow);
    let mut reverse = doc.reactions[0].clone();
    reverse.arrow = second;
    std::mem::swap(&mut reverse.reactants, &mut reverse.products);
    doc.reactions.push(reverse);
    let before = doc.clone();
    let mut app = self::app(doc, first);
    app.tab.selected = vec![first, second];
    for action in [scheme::Action::Open, scheme::Action::Run] {
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Scheme(action))));
    }
    finish_mapping_with(&mut app, |proposal| proposal.multiple_best = true);
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert!(dialog.mapping.proposal().is_some());
    assert!(!dialog.detached_map);
    let arrow = dialog.arrow;
    let _ = app.update(Action::EditMap.into());
    assert!(!app.ts_review_open());
    assert!(!app.xtb_scheme_running());
    assert_eq!(app.inspector_tab, InspectorTab::Reactions);
    assert_eq!(app.tab.doc, before);
    assert!(app.tab.mapping.proposal().is_none());

    let _ = app.update(Message::Mapping(MapAction::Auto));
    let (epoch, serial) = app.tab.mapping.pending.expect("Auto-map must be available");
    let proposal = Arc::new(
        reshiki::reaction_mapping::propose(&app.tab.doc, arrow, Default::default()).unwrap(),
    );
    let _ = app.update(Message::Mapping(MapAction::Ready(
        epoch,
        serial,
        Ok(proposal),
    )));
    assert!(app.tab.mapping.proposal().unwrap().current(&app.tab.doc));
    let _ = app.update(Message::Mapping(MapAction::ApplyProposal));
    assert!(!app.error, "{}", app.status);
    assert!(app.tab.doc.atoms.iter().any(|atom| atom.map_num != 0));
    assert_eq!(app.tab.doc.arrows, before.arrows);
    assert!(app.tab.history.can_undo());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn complete_map_with_moving_hydrogen_requires_the_sheet() {
    let (doc, arrow) = hydrogen_transfer();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(!app.xtb_running());
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert!(matches!(dialog.mapping, Mapping::Drawing));
    assert_eq!(
        dialog.changes.as_ref().unwrap().hydrogens,
        "H moves: C2 → O3"
    );
    assert!(dialog.validate().is_ok());
    let _ = app.update(Action::Cancel.into());
    assert!(!app.ts_review_open());
    assert!(!app.tab.history.can_undo());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn proton_transfer_with_barrier_off_reviews_and_runs_reaction_energy() {
    let (doc, arrow) = hydrogen_transfer();
    let mut app = app(doc, arrow);
    app.tab.xtb.ts_card.barrier = false;
    app.tab.xtb.ts_card.reaction_energy = true;
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    assert!(app.ts_review_visible());
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert_eq!(dialog.changes.as_ref().unwrap().action, "transfer hydrogen");
    assert_eq!(
        dialog.changes.as_ref().unwrap().hydrogens,
        "H moves: C2 → O3"
    );
    assert_eq!(dialog.heading(), "Calculate reaction energy");
    assert_eq!(dialog.run_label(), "Calculate reaction energy");

    let _ = app.update(Action::Accept.into());
    assert!(!app.ts_review_open());
    let run = app.tab.xtb.run.as_ref().expect("reaction energy starts");
    assert!(run.ts.is_none());
    assert_eq!(run.config.task, CalcTask::Optimize);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_sure_proposal_with_moving_hydrogen_still_waits_for_review() {
    let (mut doc, arrow) = hydrogen_transfer();
    for atom in &mut doc.atoms {
        if atom.map_num == 1 {
            atom.map_num = 0;
        }
    }
    let before = doc.clone();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(app.xtb_automatic_mapping_pending(arrow));
    finish_mapping_with(&mut app, |proposal| {
        assert!(proposal.complete && !proposal.multiple_best);
    });
    assert!(app.ts_review_visible());
    assert!(!app.xtb_automatic_mapping_pending(arrow));
    assert!(!app.xtb_running());
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert_eq!(
        dialog.changes.as_ref().unwrap().hydrogens,
        "H moves: C2 → O3"
    );
    assert!(dialog.validate().is_ok());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn missing_isotope_maps_open_auto_map_with_an_explanation() {
    let (mut doc, arrow) = claisen();
    let attachments = [
        (doc.reactions[0].reactants[0].atoms[0], false),
        (doc.reactions[0].products[0].atoms[3], true),
    ];
    for (parent, product) in attachments {
        let position = doc.atom(parent).unwrap().position;
        let h = doc.add_atom("H", Point::new(position.x, position.y + 25.));
        doc.atom_mut(h).unwrap().isotope = 2;
        doc.add_bond(parent, h, 1, "plain");
        let reaction = &mut doc.reactions[0];
        let side = if product {
            &mut reaction.products
        } else {
            &mut reaction.reactants
        };
        side[0].atoms.push(h);
    }
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(!app.xtb_running());
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert!(dialog.unmapped_isotope_hydrogen);
    assert!(dialog.isotope_note());
    assert!(app.ts_review_visible());
    assert!(matches!(dialog.mapping, Mapping::Finding));
    finish_mapping(&mut app);
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    // The sheet stays for review, but the mapped isotope needs no note.
    assert!(dialog.unmapped_isotope_hydrogen);
    assert!(!dialog.isotope_note(), "one consistent message with Run");
    assert!(dialog.validate().is_ok());
    assert!(!app.xtb_running());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn mapper_ties_and_unfinished_searches_require_review_before_applying() {
    for tied in [true, false] {
        let (doc, arrow) = drawn_claisen();
        let before = doc.clone();
        let mut app = app(doc, arrow);
        open(&mut app, Mode::TransitionState);
        finish_mapping_with(&mut app, |proposal| {
            proposal.multiple_best = tied;
            proposal.complete = tied;
        });
        assert!(app.ts_review_visible());
        assert!(!app.xtb_running());
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
        let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
        assert!(dialog.needs_review());
        assert!(dialog.validate().is_ok());
        assert_eq!(
            dialog
                .subtitle()
                .is_some_and(|text| text.starts_with("Several atom maps fit")),
            tied
        );
        assert!(dialog.pictures.is_some());
        let changes = dialog.changes.as_ref().unwrap();
        assert!(!changes.marks.is_empty());
        assert_eq!(
            changes.marks.len(),
            dialog.plan.as_ref().unwrap().form.len() + dialog.plan.as_ref().unwrap().break_.len()
        );
        let _ = app.update(Action::Accept.into());
        assert!(!app.ts_review_open());
        assert!(app.xtb_running());
        assert_eq!(app.tab.history.undo_frames().len(), 1);
    }
}

#[test]
fn review_picture_and_run_action_describe_the_same_bonds() {
    let (doc, arrow) = claisen();
    let plan = ts_plan::plan_for_review(&doc, arrow).unwrap();
    let changes = Changes::from_plan(&doc, &plan);
    assert_eq!(changes.bonds, "forms C1–C6 · breaks O3–C4");
    assert_eq!(changes.action, "form C1–C6, break O3–C4");
    assert_eq!(changes.marks.len(), 2);
    assert!(matches!(changes.marks[0].kind, BondChangeKind::Form));
    assert!(matches!(changes.marks[1].kind, BondChangeKind::Break));
    for mark in &changes.marks {
        assert!(mark.atoms.iter().all(|id| plan.start_atoms.contains(id)));
        assert!(!mark.highlighted);
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn diels_alder_review_crosses_product_bonds_and_draws_reactant_arcs() {
    let (doc, arrow) = diels_alder();
    let mut app = app(doc, arrow);
    let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert_eq!(dialog.plan.as_ref().unwrap().start, Side::Product);
    let changes = dialog.changes.as_ref().unwrap();
    assert_eq!(changes.bonds, "forms C1–C6, C4–C5");
    assert_eq!(changes.action, "form C1–C6, C4–C5");
    let [other, start] = dialog.pictures.as_ref().unwrap();
    assert_eq!(other.label, "Reactants");
    assert_eq!(start.label, "Products (search start)");
    let doc = &app.tab.doc;
    let pairs = |picture: &Picture, kind| {
        picture
            .marks
            .iter()
            .map(|mark| {
                assert_eq!(mark.kind, kind);
                let [a, b] = mark.atoms;
                assert_eq!(
                    doc.bond_between(a, b).is_some(),
                    kind == BondChangeKind::Break
                );
                mark.atoms.map(|id| doc.atom(id).unwrap().map_num)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(pairs(start, BondChangeKind::Break), [[1, 6], [4, 5]]);
    assert_eq!(pairs(other, BondChangeKind::Form), [[1, 6], [4, 5]]);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn review_settings_start_folded_and_the_summary_tracks_edits() {
    let (doc, arrow) = claisen();
    let mut app = app(doc, arrow);
    let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert_eq!(
        dialog.state_summary(),
        "All species neutral, no unpaired electrons"
    );
    assert_eq!(dialog.run_label(), "Run: form C1–C6, break O3–C4");
    assert!(!dialog.edit_species);
    assert!(!dialog.advanced);
    let _ = app.update(Action::EditSpecies.into());
    let _ = app.update(Action::Advanced.into());
    let _ = app.update(Action::Charge(0, "−2".into()).into());
    let _ = app.update(Action::Unpaired(0, "2".into()).into());
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert!(dialog.edit_species);
    assert!(dialog.advanced);
    assert_eq!(
        dialog.state_summary(),
        "1 charged species, 1 species with unpaired electrons"
    );
    let _ = app.update(Action::EditSpecies.into());
    let _ = app.update(Action::Advanced.into());
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    assert!(!dialog.edit_species);
    assert!(!dialog.advanced);
    assert!(
        dialog.validate().is_err(),
        "folding does not bypass charge balance"
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn accepting_or_canceling_the_review_returns_focus_to_the_drawing() {
    use iced::advanced::widget::operation::Focusable;
    use iced::futures::StreamExt;

    struct Focus(bool);
    impl Focusable for Focus {
        fn is_focused(&self) -> bool {
            self.0
        }
        fn focus(&mut self) {
            self.0 = true;
        }
        fn unfocus(&mut self) {
            self.0 = false;
        }
    }

    for action in [Action::Accept, Action::Cancel] {
        let accept = matches!(action, Action::Accept);
        let (doc, arrow) = claisen();
        let mut app = app(doc, arrow);
        let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
        let task = app.xtb_review_action(action);
        assert!(!app.ts_review_open());
        assert_eq!(app.xtb_running(), accept);
        let mut stream = iced_runtime::task::into_stream(task).expect("focus task");
        let Some(iced_runtime::Action::Widget(mut operation)) = stream.next().await else {
            panic!("closing the review must first restore drawing focus");
        };
        let mut field = Focus(true);
        operation.focusable(None, iced::Rectangle::default(), &mut field);
        assert!(!field.is_focused(), "the next key must reach the drawing");
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn review_shows_the_proposal_and_reveals_settings_only_when_opened() {
    use crate::app::xtb::ts::card::tests::ViewHarness;
    use iced::widget::text;

    let ui = ViewHarness::new().await;
    let (doc, arrow) = claisen();
    let mut app = app(doc, arrow);
    let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
    let snapshot = ui.inspect(app.with_ts_review(text("").into()));
    for expected in [
        "Which bonds change?",
        "Reactants (search start)",
        "Products",
        "forms C1–C6 · breaks O3–C4",
        "All species neutral, no unpaired electrons",
        "Run: form C1–C6, break O3–C4 · GFN2-xTB",
    ] {
        assert!(
            snapshot.texts.iter().any(|text| text == expected),
            "{expected}"
        );
    }
    assert!(snapshot.semantics.duplicate_ids.is_empty());
    assert!(
        snapshot
            .semantics
            .nodes
            .iter()
            .all(|node| { node.id != "ts.review.path-points" && node.id != "ts.review.0.Charge" })
    );
    for id in ["ts.review.state", "ts.review.advanced"] {
        let action = ui
            .activate(app.with_ts_review(text("").into()), id)
            .unwrap();
        let _ = app.update(action);
    }
    let opened = ui.inspect(app.with_ts_review(text("").into()));
    for id in [
        "ts.review.path-points",
        "ts.review.0.Charge",
        "ts.review.0.Unpaired electrons",
    ] {
        assert!(
            opened.semantics.nodes.iter().any(|node| node.id == id),
            "{id}"
        );
    }
    assert!(opened.texts.iter().any(|text| text == "Unpaired electrons"));
    assert!(matches!(
        ui.activate(app.with_ts_review(text("").into()), "ts.review.accept"),
        Some(Message::Xtb(XtbAction::Ts(TsAction::ReviewSheet(
            Action::Accept
        ))))
    ));

    let (doc, arrow) = drawn_claisen();
    let mut tied = self::app(doc, arrow);
    let _ = tied.xtb_review_show(Mode::TransitionState, Some(arrow));
    finish_mapping_with(&mut tied, |proposal| proposal.multiple_best = true);
    let proposal = ui.inspect(tied.with_ts_review(text("").into()));
    assert_eq!(
        proposal
            .texts
            .iter()
            .filter(|text| *text == "Proposed changes")
            .count(),
        1
    );
    assert!(
        proposal
            .texts
            .iter()
            .any(|text| text.starts_with("Several atom maps fit"))
    );
    assert!(
        ui.activate(tied.with_ts_review(text("").into()), "ts.review.edit")
            .is_some()
    );
    assert!(
        proposal
            .texts
            .iter()
            .all(|text| !text.contains("Two mechanisms"))
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn explicit_review_waits_even_with_a_complete_sure_map() {
    let (doc, arrow) = claisen();
    let before = doc.clone();
    let mut app = app(doc, arrow);
    app.tab.selected.clear();
    let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
    assert!(app.ts_review_visible());
    assert!(!app.xtb_running());
    assert!(app.tab.selected.is_empty(), "Run selects the reaction");
    assert_eq!(app.inspector_tab, InspectorTab::Predict);
    assert!(app.tab.xtb.ts_review.as_ref().unwrap().validate().is_ok());
    let _ = app.update(Action::PathPoints("25".into()).into());
    assert!(app.tab.xtb.ts_review.as_ref().unwrap().validate().is_err());
    let _ = app.update(Action::PathPoints("24".into()).into());
    assert_eq!(
        app.tab.xtb.ts_review.as_ref().unwrap().images().unwrap(),
        24
    );
    let _ = app.update(Action::Cancel.into());
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_stale_silent_map_never_edits_or_starts_the_changed_drawing() {
    let (doc, arrow) = drawn_claisen();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    let id = dialog.id;
    let source = with_roles(&app.tab.doc, arrow).unwrap();
    let proposal = reshiki::reaction_mapping::propose(&source, arrow, Default::default()).unwrap();
    app.tab.revision += 1;
    assert!(
        !app.ts_review_open(),
        "a stale hidden request must not lock the card"
    );
    let _ = app.update(Action::Ready(id, Ok(Arc::new(proposal))).into());
    assert!(!app.ts_review_open());
    assert!(!app.xtb_running());
    assert!(!app.tab.history.can_undo());
    assert!(app.tab.doc.reactions.is_empty());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn cancelling_silent_mapping_discards_a_late_proposal() {
    let (doc, arrow) = drawn_claisen();
    let before = doc.clone();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    let id = dialog.id;
    let source = with_roles(&app.tab.doc, arrow).unwrap();
    let proposal = reshiki::reaction_mapping::propose(&source, arrow, Default::default()).unwrap();
    let _ = app.update(Action::Cancel.into());
    assert!(!app.xtb_automatic_mapping_pending(arrow));
    assert_eq!(app.status, "Atom matching canceled");
    let _ = app.update(Action::Ready(id, Ok(Arc::new(proposal))).into());
    assert!(!app.ts_review_open());
    assert!(!app.xtb_running());
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn reviewed_charges_set_the_run_state_and_incompatible_unpaired_counts_block_it() {
    let (doc, arrow) = crate::app::xtb::ts::card::tests::hydrogen_transfer();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let _ = app.update(Action::Charge(0, "−2".into()).into());
    assert!(
        app.tab
            .xtb
            .ts_review
            .as_ref()
            .unwrap()
            .validate()
            .unwrap_err()
            .contains("charge +2")
    );
    let _ = app.update(Action::Charge(1, "-2".into()).into());
    let _ = app.update(Action::Unpaired(1, "2".into()).into());
    assert!(
        app.tab
            .xtb
            .ts_review
            .as_ref()
            .unwrap()
            .validate()
            .unwrap_err()
            .contains("cannot share one spin state")
    );
    let _ = app.update(Action::Unpaired(1, "0".into()).into());
    let _ = app.update(Action::Accept.into());
    assert_eq!(app.tab.xtb.run.as_ref().unwrap().config.charge, -2);
    assert!(app.tab.doc.atoms.iter().all(|atom| atom.charge == 0));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn imbalance_blocks_accept_and_three_to_three_allows_reaction_energy() {
    let (doc, arrow) = ions(true);
    let mut blocked = app(doc, arrow);
    open(&mut blocked, Mode::Energy);
    assert!(blocked.ts_review_visible());
    let dialog = blocked.tab.xtb.ts_review.as_ref().unwrap();
    assert!(
        dialog
            .validate()
            .unwrap_err()
            .contains("one more Cl and charge −1")
    );
    let _ = blocked.update(Action::Accept.into());
    assert!(!blocked.xtb_running());

    let (mut doc, arrow) = ions(false);
    for atom in &mut doc.atoms {
        atom.element = if atom.map_num == 1 { "O" } else { "C" }.into();
        atom.charge = 0;
    }
    for (x, product) in [(44., false), (229., true)] {
        let n = doc.add_atom("N", Point::new(x, 0.));
        doc.atom_mut(n).unwrap().map_num = 3;
        let side = &mut doc.reactions[0];
        let side = if product {
            &mut side.products
        } else {
            &mut side.reactants
        };
        side.push(Participant {
            atoms: vec![n],
            coefficient: 1,
        });
    }
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(!app.ts_review_open());
    assert_eq!(app.status, SHAPE_NOTE);
    assert!(!app.xtb_running());
    open(&mut app, Mode::Energy);
    assert!(!app.ts_review_open());
    assert!(app.xtb_running(), "{}", app.status);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
const CLAISEN_SHIFT: &str = "forms C1–C6 · breaks O3–C4";

/// The [1,3] map an older mapper could give the Claisen: the allyl C4,
/// not the vinyl C2, keeps its bond to oxygen.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn wrong_claisen(origin: reshiki::document::MapOrigin) -> (Document, u64, [u64; 6], [u64; 6]) {
    let (mut doc, arrow) = claisen();
    let reaction = &doc.reactions[0];
    let [left, right]: [[u64; 6]; 2] = [&reaction.reactants, &reaction.products]
        .map(|side| side[0].atoms.clone().try_into().unwrap());
    for (index, (&reactant, &product)) in left.iter().zip(&right).enumerate() {
        assert_eq!(doc.atom(reactant).unwrap().map_num, index as u32 + 1);
        assert_eq!(doc.atom(product).unwrap().map_num, index as u32 + 1);
    }
    for (&id, number) in right.iter().zip([5, 4, 3, 1, 2, 6]) {
        doc.atom_mut(id).unwrap().map_num = number;
    }
    for id in left.iter().chain(&right) {
        doc.atom_mut(*id).unwrap().map_origin = origin;
    }
    (doc, arrow, left, right)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn sheet(app: &App) -> &Dialog {
    app.tab.xtb.ts_review.as_ref().expect("review sheet")
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn bonds(app: &App) -> String {
    sheet(app).changes.as_ref().unwrap().bonds.clone()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn chips(app: &App) -> Vec<MapChip> {
    let pictures = sheet(app).pictures.as_ref().unwrap();
    pictures.iter().flat_map(|p| p.chips.clone()).collect()
}

/// Deliver a click and every message its tasks produce, as the runtime would.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
async fn click(app: &mut App, action: Action) {
    use iced::futures::StreamExt;
    let mut queue = vec![action.into()];
    while let Some(message) = queue.pop() {
        let task = app.update(message);
        let Some(mut stream) = iced_runtime::task::into_stream(task) else {
            continue;
        };
        while let Some(event) = stream.next().await {
            if let iced_runtime::Action::Output(message) = event {
                queue.push(message);
            }
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
async fn first_focuses_the_drawing(task: Task<Message>) -> bool {
    use iced::advanced::widget::operation::Focusable;
    use iced::futures::StreamExt;

    struct Focus(bool);
    impl Focusable for Focus {
        fn is_focused(&self) -> bool {
            self.0
        }
        fn focus(&mut self) {
            self.0 = true;
        }
        fn unfocus(&mut self) {
            self.0 = false;
        }
    }
    let Some(mut stream) = iced_runtime::task::into_stream(task) else {
        return false;
    };
    let Some(iced_runtime::Action::Widget(mut operation)) = stream.next().await else {
        return false;
    };
    let mut field = Focus(true);
    operation.focusable(None, iced::Rectangle::default(), &mut field);
    !field.is_focused()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn one_pin_recovers_the_claisen_from_a_wrong_automatic_map_and_applies_as_one_undo() {
    use reshiki::document::MapOrigin;
    let (doc, arrow, left, right) = wrong_claisen(MapOrigin::Automatic);
    let before = doc.clone();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(app.ts_review_visible(), "the first run shows its map");
    assert!(!app.xtb_running());
    assert_ne!(bonds(&app), CLAISEN_SHIFT);
    assert!(!sheet(&app).legacy);
    let drawings = |app: &App| {
        sheet(app)
            .pictures
            .as_ref()
            .unwrap()
            .each_ref()
            .map(|p| p.preview.document().cloned())
    };
    let drawn = drawings(&app);

    // Click reactant C1, then the product carbon it really becomes.
    click(&mut app, Action::Pin(left[0])).await;
    assert_eq!(sheet(&app).pins.rings, [(left[0], false)]);
    click(&mut app, Action::Pin(right[0])).await;
    assert_eq!(bonds(&app), CLAISEN_SHIFT);
    assert_eq!(sheet(&app).pins.pairs, [(left[0], right[0])]);
    assert!(sheet(&app).pins.rings.is_empty());
    let pinned: Vec<_> = chips(&app)
        .into_iter()
        .filter(|chip| chip.pinned)
        .map(|chip| (chip.atom, chip.number))
        .collect();
    assert_eq!(pinned, [(left[0], 1), (right[0], 1)]);
    assert_eq!(
        drawings(&app),
        drawn,
        "pins redraw chips over the cached drawing"
    );
    assert_eq!(app.tab.doc, before, "nothing is written before Run");
    assert!(!app.tab.history.can_undo());

    let task = app.update(Action::Accept.into());
    assert!(first_focuses_the_drawing(task).await);
    assert!(!app.ts_review_open());
    assert!(app.xtb_running());
    assert_eq!(app.tab.history.undo_frames().len(), 1);
    for (index, (&reactant, &product)) in left.iter().zip(&right).enumerate() {
        let number = index as u32 + 1;
        assert_eq!(app.tab.doc.atom(reactant).unwrap().map_num, number);
        assert_eq!(app.tab.doc.atom(product).unwrap().map_num, number);
    }
    assert_eq!(
        app.tab.doc.atom(right[0]).unwrap().map_origin,
        MapOrigin::User
    );
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    open(&mut app, Mode::TransitionState);
    assert!(!app.ts_review_open(), "the reviewed map reruns at once");
    assert!(app.xtb_running());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.atoms, before.atoms);
    assert!(!app.tab.history.can_undo());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn clicking_a_pinned_chip_removes_the_pin_and_restores_the_opening_map() {
    use reshiki::document::MapOrigin;
    let (doc, arrow, left, right) = wrong_claisen(MapOrigin::Automatic);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let wrong = bonds(&app);
    click(&mut app, Action::Pin(left[0])).await;
    click(&mut app, Action::Pin(right[0])).await;
    assert_eq!(bonds(&app), CLAISEN_SHIFT);
    click(&mut app, Action::Pin(right[0])).await;
    assert!(sheet(&app).pins.pairs.is_empty());
    assert!(matches!(sheet(&app).mapping, Mapping::Drawing));
    assert_eq!(bonds(&app), wrong);
    assert!(chips(&app).iter().all(|chip| !chip.pinned));

    // A pin saved in the drawing comes off the same way.
    let (mut doc, arrow, left, right) = wrong_claisen(MapOrigin::Automatic);
    for id in [left[0], right[3]] {
        doc.atom_mut(id).unwrap().map_origin = MapOrigin::User;
    }
    let mut app = self::app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(
        chips(&app)
            .iter()
            .any(|chip| chip.atom == left[0] && chip.pinned)
    );
    click(&mut app, Action::Pin(left[0])).await;
    assert_eq!(sheet(&app).pins.released, [1]);
    assert_eq!(bonds(&app), CLAISEN_SHIFT);
    assert!(chips(&app).iter().all(|chip| !chip.pinned));
    let _ = app.update(Action::Accept.into());
    assert_eq!(
        app.tab.doc.atom(left[0]).unwrap().map_origin,
        MapOrigin::Automatic
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn incompatible_pins_are_explained_at_the_pair() {
    use reshiki::document::MapOrigin;
    let (doc, arrow, left, right) = wrong_claisen(MapOrigin::Automatic);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    click(&mut app, Action::Pin(left[0])).await;
    click(&mut app, Action::Pin(right[2])).await;
    let pins = &sheet(&app).pins;
    assert_eq!(
        pins.refused.as_ref().unwrap().1,
        "C → O: different elements"
    );
    assert_eq!(pins.rings, [(left[0], true), (right[2], true)]);
    assert!(pins.pairs.is_empty() && !pins.busy);

    click(&mut app, Action::Pin(left[0])).await;
    click(&mut app, Action::Pin(right[0])).await;
    click(&mut app, Action::Pin(left[1])).await;
    click(&mut app, Action::Pin(right[0])).await;
    let pins = &sheet(&app).pins;
    assert_eq!(
        pins.refused.as_ref().unwrap().1,
        "Already pinned. Click its chip to unpin."
    );
    assert_eq!(pins.pairs, [(left[0], right[0])]);

    let (mut doc, arrow, left, right) = wrong_claisen(MapOrigin::Automatic);
    doc.atom_mut(left[5]).unwrap().isotope = 13;
    let mut app = self::app(doc, arrow);
    let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
    click(&mut app, Action::Pin(left[5])).await;
    click(&mut app, Action::Pin(right[5])).await;
    assert_eq!(
        sheet(&app).pins.refused.as_ref().unwrap().1,
        "13C → C: different isotopes"
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn a_pin_over_imported_maps_asks_once_and_cancel_keeps_them() {
    use reshiki::document::MapOrigin;
    let (doc, arrow, left, right) = wrong_claisen(MapOrigin::Imported);
    let before = doc.clone();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let wrong = bonds(&app);
    for replace in [false, true] {
        click(&mut app, Action::Pin(left[0])).await;
        click(&mut app, Action::Pin(right[0])).await;
        let dialog = sheet(&app);
        assert_eq!(dialog.pins.confirm.as_deref(), Some(&[1, 5][..]));
        assert!(dialog.validate().is_err(), "Run waits for the answer");
        assert!(!dialog.pinnable());
        click(
            &mut app,
            if replace {
                Action::ReplaceImported
            } else {
                Action::KeepImported
            },
        )
        .await;
        let dialog = sheet(&app);
        assert!(dialog.pins.confirm.is_none());
        if replace {
            assert_eq!(dialog.pins.pairs, [(left[0], right[0])]);
            assert!(matches!(dialog.mapping, Mapping::Proposed(_)));
            assert_ne!(bonds(&app), wrong);
        } else {
            assert!(dialog.pins.pairs.is_empty());
            assert!(matches!(dialog.mapping, Mapping::Drawing));
            assert_eq!(bonds(&app), wrong);
        }
    }
    assert_eq!(app.tab.doc, before);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn the_first_run_reviews_the_map_and_a_rerun_of_the_accepted_map_starts_directly() {
    let (doc, arrow) = claisen();
    let before = doc.clone();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(app.ts_review_visible());
    assert!(!app.xtb_running());
    assert!(sheet(&app).legacy);
    let _ = app.update(Action::Accept.into());
    assert!(app.xtb_running());
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    open(&mut app, Mode::TransitionState);
    assert!(!app.ts_review_open(), "an accepted map skips the review");
    assert!(app.xtb_running());
}

/// Every message a task produces, without delivering any.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
async fn outputs(task: Task<Message>) -> Vec<Message> {
    use iced::futures::StreamExt;
    let Some(stream) = iced_runtime::task::into_stream(task) else {
        return Vec::new();
    };
    stream
        .filter_map(|event| async move {
            match event {
                iced_runtime::Action::Output(message) => Some(message),
                _ => None,
            }
        })
        .collect()
        .await
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn a_pin_reply_reaches_its_sheet_after_another_drawing_comes_to_the_front() {
    use reshiki::document::MapOrigin;
    let (doc, arrow, left, right) = wrong_claisen(MapOrigin::Automatic);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let origin = app.tab.id;
    click(&mut app, Action::Pin(left[0])).await;
    let replies = outputs(app.update(Action::Pin(right[0]).into())).await;
    assert!(!replies.is_empty());
    let _ = app.update(Message::New);
    assert_ne!(app.tab.id, origin);
    for reply in replies {
        let _ = app.update(reply);
    }
    app.in_tab(origin, |app| {
        assert!(!sheet(app).pins.busy, "Run must not stay disabled");
        assert_eq!(bonds(app), CLAISEN_SHIFT);
    })
    .unwrap();
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn pin_clicks_wait_for_the_pending_re_solve() {
    use reshiki::document::MapOrigin;
    let (doc, arrow, left, right) = wrong_claisen(MapOrigin::Imported);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    click(&mut app, Action::Pin(left[0])).await;
    let pending = app.update(Action::Pin(right[0]).into());
    assert!(sheet(&app).pins.busy);
    // A refused pair made before the reply cannot hide its question.
    for atom in [left[1], right[2], left[3], right[3]] {
        click(&mut app, Action::Pin(atom)).await;
    }
    let pins = &sheet(&app).pins;
    assert!(pins.pick.is_none() && pins.refused.is_none());
    assert_eq!(pins.pairs, [(left[0], right[0])]);
    for reply in outputs(pending).await {
        let _ = app.update(reply);
    }
    assert_eq!(sheet(&app).pins.confirm.as_deref(), Some(&[1, 5][..]));
    // The question stays in view even beside a refusal.
    let dialog = app.tab.xtb.ts_review.as_mut().unwrap();
    dialog.pins.refused = Some((vec![left[1], right[2]], "C → O: different elements".into()));
    assert_eq!(
        dialog.pin_notice(),
        Some(Notice::Confirm("Replace imported maps 1, 5?".into()))
    );
    click(&mut app, Action::KeepImported).await;
    let dialog = sheet(&app);
    assert!(dialog.pins.pairs.is_empty() && dialog.pins.confirm.is_none());
    assert!(dialog.validate().is_ok());
}

/// 1,5-Hexadiene → 1,5-hexadiene drawn with the identity map: the degenerate
/// Cope looks like no reaction until one pair is pinned.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn degenerate_cope() -> (Document, u64, [u64; 6], [u64; 6]) {
    use crate::app::xtb::ts::card::tests::{assign, molecule};
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("C", 3), ("C", 4), ("C", 5), ("C", 6)];
    let bonds = [(1, 2, 2), (2, 3, 1), (3, 4, 1), (4, 5, 1), (5, 6, 2)];
    let left = molecule(&mut doc, &atoms, &bonds);
    let right = molecule(&mut doc, &atoms, &bonds);
    let arrow = assign(&mut doc, &[&left], &[&right]);
    for atom in &mut doc.atoms {
        atom.map_origin = reshiki::document::MapOrigin::Automatic;
    }
    let ids = |side: &std::collections::BTreeMap<u32, u64>| {
        let ids: Vec<_> = side.values().copied().collect();
        <[u64; 6]>::try_from(ids).unwrap()
    };
    (doc, arrow, ids(&left), ids(&right))
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn a_map_with_no_bond_changes_opens_the_sheet_for_pinning() {
    for energy in [true, false] {
        let (doc, arrow, left, right) = degenerate_cope();
        let mut app = app(doc, arrow);
        app.tab.xtb.ts_card.reaction_energy = energy;
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
        assert!(app.ts_review_visible(), "{}", app.status);
        assert!(!app.xtb_running());
        let dialog = sheet(&app);
        assert_eq!(dialog.mode, Mode::TransitionState);
        assert!(dialog.pinnable());
        assert!(dialog.energy_only());
        assert_eq!(dialog.run_label(), "Run energy only");
        // C1 becomes the product's C3: the [3,3] shift.
        click(&mut app, Action::Pin(left[0])).await;
        click(&mut app, Action::Pin(right[2])).await;
        assert_eq!(bonds(&app), "forms C1–C6 · breaks C3–C4");
        let dialog = sheet(&app);
        assert!(dialog.validate().is_ok() && !dialog.energy_only());
        assert!(dialog.run_label().starts_with("Run: "));
        let _ = app.update(Action::Accept.into());
        assert!(app.xtb_live_ts().is_some(), "the barrier search starts");
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn a_no_change_review_shows_the_atom_matching_note() {
    use crate::app::xtb::ts::card::tests::ViewHarness;
    use iced::widget::text;

    let (doc, arrow, _, _) = degenerate_cope();
    let mut app = app(doc, arrow);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    assert!(app.ts_review_visible());
    let ui = ViewHarness::new().await;
    let snapshot = ui.inspect(app.with_ts_review(text("").into()));
    assert!(snapshot.texts.iter().any(|text| text == NO_CHANGE_NOTE));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn every_map_run_from_the_sheet_reruns_without_it() {
    use reshiki::document::MapOrigin;
    let rerun_starts = |app: &mut App| {
        let _ = app.update(Message::Xtb(XtbAction::Cancel));
        open(app, Mode::TransitionState);
        let direct = !app.ts_review_open() && app.xtb_running();
        if app.ts_review_open() {
            let _ = app.update(Action::Accept.into());
        }
        direct
    };
    // A (the wrong map), then B (pinned), then back to A and to B.
    let (doc, arrow, left, right) = wrong_claisen(MapOrigin::Automatic);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    click(&mut app, Action::Pin(left[0])).await;
    click(&mut app, Action::Pin(right[0])).await;
    let _ = app.update(Action::Accept.into());
    assert!(rerun_starts(&mut app));
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    let _ = app.update(Message::Undo);
    assert!(!rerun_starts(&mut app), "A was never run");
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    let _ = app.update(Message::Redo);
    assert!(rerun_starts(&mut app), "B was run before");
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    let _ = app.update(Message::Undo);
    assert!(rerun_starts(&mut app), "A was run before");

    // Moving hydrogens are reviewed once, not on every rerun.
    let (doc, arrow) = hydrogen_transfer();
    let mut app = self::app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(app.ts_review_visible());
    let _ = app.update(Action::Accept.into());
    assert!(app.xtb_running());
    assert!(rerun_starts(&mut app));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn the_old_numbers_note_reads_only_the_reviewed_step() {
    use reshiki::document::MapOrigin;
    let (mut doc, arrow, _, _) = wrong_claisen(MapOrigin::Automatic);
    let stray = doc.add_atom("N", Point::new(0., 300.));
    doc.atom_mut(stray).unwrap().map_num = 9;
    let mut app = app(doc, arrow);
    let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
    assert!(!sheet(&app).legacy);
    let (doc, arrow) = claisen();
    let mut app = self::app(doc, arrow);
    let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
    assert!(sheet(&app).legacy);
}

/// Ethylene mapped onto itself stands in for an E/Z isomerization or a
/// conformer comparison: no bond changes, but ΔE is still wanted.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_map_with_no_bond_changes_runs_energy_only_in_one_click() {
    use crate::app::xtb::ts::card::tests::{assign, molecule};
    for energy in [true, false] {
        let mut doc = Document::default();
        let atoms = [("C", 1), ("C", 2)];
        let left = molecule(&mut doc, &atoms, &[(1, 2, 2)]);
        let right = molecule(&mut doc, &atoms, &[(1, 2, 2)]);
        let arrow = assign(&mut doc, &[&left], &[&right]);
        let mut app = app(doc, arrow);
        app.tab.xtb.ts_card.reaction_energy = energy;
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
        assert!(app.ts_review_visible(), "{}", app.status);
        let dialog = sheet(&app);
        assert!(dialog.energy_only());
        assert_eq!(dialog.run_label(), "Run energy only");
        assert!(dialog.validate().is_ok(), "Run energy only is enabled");
        let _ = app.update(Action::Accept.into());
        assert!(!app.ts_review_open());
        assert!(app.tab.xtb.energy_state.in_progress());
        assert!(app.xtb_live_ts().is_none(), "no barrier is queued");
        assert!(
            app.tab.xtb.run.as_ref().is_some_and(|run| run.ts.is_none()),
            "only the energy batch runs"
        );
        assert!(
            app.xtb_energy_result(arrow, None)
                .1
                .unwrap()
                .contains("no bonds forming or breaking")
        );
    }
}

/// Two enols tautomerize at once: each O–H hydrogen moves to a terminal
/// carbon, and the drawing decides which carbon by least motion.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn double_enol() -> (Document, u64, std::collections::BTreeMap<u32, u64>) {
    use crate::app::xtb::ts::card::tests::{assign, molecule};
    let mut doc = Document::default();
    let atoms = [
        ("C", 1),
        ("C", 2),
        ("O", 3),
        ("C", 4),
        ("C", 5),
        ("O", 6),
        ("C", 7),
    ];
    let left = molecule(
        &mut doc,
        &atoms,
        &[
            (1, 2, 2),
            (2, 3, 1),
            (2, 4, 1),
            (4, 5, 1),
            (5, 6, 1),
            (5, 7, 2),
        ],
    );
    let right = molecule(
        &mut doc,
        &atoms,
        &[
            (1, 2, 1),
            (2, 3, 2),
            (2, 4, 1),
            (4, 5, 1),
            (5, 6, 2),
            (5, 7, 1),
        ],
    );
    let arrow = assign(&mut doc, &[&left], &[&right]);
    (doc, arrow, left)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn rerouted_hydrogen_transfers_need_a_new_review() {
    let (doc, arrow, left) = double_enol();
    let mut app = app(doc, arrow);
    let moves = |app: &App| {
        ts_plan::plan_for_review(&app.tab.doc, arrow)
            .unwrap()
            .hydrogen_moves
    };
    let planned = moves(&app);
    open(&mut app, Mode::TransitionState);
    assert!(app.ts_review_visible());
    let _ = app.update(Action::Accept.into());
    assert!(app.xtb_running());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    // O3 drawn beside C7: its hydrogen now goes to C7, and O6's to C1.
    app.tab.doc.atom_mut(left[&3]).unwrap().position = Point::new(168., 10.);
    app.tab.revision += 1;
    assert_ne!(moves(&app), planned);
    open(&mut app, Mode::TransitionState);
    assert!(
        app.ts_review_visible(),
        "the search would move other hydrogens"
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn reviewed_barrier_map_depends_on_hydrogen_supplied_by_the_arrow() {
    let (mut doc, arrow) = hydrogenation(true, Some("H2"), false);
    for atom in &mut doc.atoms {
        if atom.map_num == 2 {
            atom.element = "N".into();
        }
    }
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(app.ts_review_visible());
    let _ = app.update(Action::Accept.into());
    assert!(app.tab.xtb.run.as_ref().is_some_and(|run| run.ts.is_some()));
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    assert!(app.xtb_map_reviewed(&app.tab.doc, arrow, false, &[]));

    // The same hydrogen supply keeps the map reviewed even if virtual atom
    // IDs would differ because the drawing gained another object.
    app.tab.doc.annotations[0].text = "H₂ (balloon)".into();
    app.tab.doc.add_atom("He", Point::new(500., 100.));
    assert!(app.xtb_map_reviewed(&app.tab.doc, arrow, false, &[]));
    app.tab.doc.annotations[0].text = "Pd/C".into();
    assert!(!app.xtb_map_reviewed(&app.tab.doc, arrow, false, &[]));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn only_a_barrier_run_counts_as_reviewing_its_map() {
    let (doc, arrow) = hydrogen_transfer();
    let mut app = app(doc, arrow);
    app.tab.xtb.ts_card.barrier = false;
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    assert!(app.ts_review_visible());
    let _ = app.update(Action::Accept.into());
    assert!(app.tab.xtb.energy_state.in_progress());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    app.tab.xtb.ts_card.barrier = true;
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    assert!(
        app.ts_review_visible(),
        "the first barrier run shows its map"
    );
    assert!(!app.xtb_running());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_silent_rerun_of_an_accepted_automatic_map_selects_its_reaction() {
    let (doc, arrow) = drawn_claisen();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    finish_mapping(&mut app);
    let _ = app.update(Action::Accept.into());
    assert!(app.xtb_running());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.reactions.is_empty());
    app.tab.selected.clear();
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    assert!(!app.ts_review_visible());
    finish_mapping(&mut app);
    assert!(
        app.xtb_running(),
        "the accepted map starts without the sheet"
    );
    assert!(!app.tab.doc.reactions.is_empty());
    assert_eq!(app.tab.selected, [arrow]);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn renumbering_a_map_consistently_keeps_it_reviewed() {
    let (doc, arrow) = claisen();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let _ = app.update(Action::Accept.into());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    for atom in &mut app.tab.doc.atoms {
        atom.map_num = match atom.map_num {
            1 => 2,
            2 => 1,
            other => other,
        };
    }
    app.tab.revision += 1;
    open(&mut app, Mode::TransitionState);
    assert!(!app.ts_review_open(), "the same atoms pair up");
    assert!(app.xtb_running());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn reviewed_maps_keep_the_most_recent_64_per_file() {
    let mut card = crate::app::xtb::ts::card::State::default();
    let key = |i: u64| MapKey {
        pairs: vec![(i, i + 1)],
        ..Default::default()
    };
    for i in 0..65 {
        card.accept_reviewed_map((0, 1), key(i), false);
    }
    assert!(!card.reviewed_map((0, 1), &key(0), false));
    assert!((1..65).all(|i| card.reviewed_map((0, 1), &key(i), false)));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_no_change_note_outlives_energy_results_until_the_chemistry_changes() {
    use crate::app::xtb::tests::{MOVED, START, event, optimized};
    use reshiki::geometry::Point3;

    let (mut doc, arrow) = ions(false);
    doc.atoms.retain(|atom| atom.map_num == 1);
    for atom in &mut doc.atoms {
        atom.map_num = 0;
        atom.charge = 0;
        atom.element = "O".into();
    }
    doc.reactions[0].reactants.truncate(1);
    doc.reactions[0].products.truncate(1);
    let mut app = app(doc, arrow);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    finish_mapping(&mut app);
    assert_eq!(sheet(&app).run_label(), "Run energy only");
    let _ = app.update(Action::Accept.into());
    let note = "The atom map shows no bonds forming or breaking and no hydrogen moves";
    assert_eq!(app.xtb_energy_result(arrow, None).1, Some(note));
    assert!(
        app.tab.doc.atoms.iter().all(|atom| atom.map_num == 0),
        "energy alone writes no map"
    );
    for _ in 0..2 {
        let positions = START.iter().map(|&[x, y, z]| Point3 { x, y, z }).collect();
        let _ = app.finish_model(positions, vec![0, 0]);
        event(&mut app, optimized(&START, &MOVED));
        assert_eq!(app.xtb_energy_result(arrow, None).1, Some(note));
    }
    assert_eq!(app.tab.doc.science.results.len(), 2);
    assert!(app.xtb_energy_result(arrow, None).0.is_some());
    app.tab.doc.atoms[0].isotope = 18;
    assert_eq!(app.xtb_energy_result(arrow, None).1, None);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn an_energy_only_map_reruns_its_energy_without_the_sheet() {
    use crate::app::xtb::ts::card::tests::{assign, molecule};
    let calculate = |app: &mut App, arrow| {
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    };
    // Ethylene onto itself stands in for an E/Z isomerization.
    let mut doc = Document::default();
    let left = molecule(&mut doc, &[("C", 1), ("C", 2)], &[(1, 2, 2)]);
    let right = molecule(&mut doc, &[("C", 1), ("C", 2)], &[(1, 2, 2)]);
    let arrow = assign(&mut doc, &[&left], &[&right]);
    let mut app = app(doc, arrow);
    calculate(&mut app, arrow);
    assert_eq!(sheet(&app).run_label(), "Run energy only");
    let _ = app.update(Action::Accept.into());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    calculate(&mut app, arrow);
    assert!(!app.ts_review_open(), "the energy-only map reruns directly");
    assert!(app.tab.xtb.energy_state.in_progress());
    assert!(app.xtb_live_ts().is_none());

    // Once the map has bond changes, its first barrier run is reviewed.
    let (doc, arrow, _, right) = degenerate_cope();
    let mut app = self::app(doc, arrow);
    calculate(&mut app, arrow);
    let _ = app.update(Action::Accept.into());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    calculate(&mut app, arrow);
    assert!(!app.ts_review_open());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    for (&id, number) in right.iter().zip([3, 2, 1, 6, 5, 4]) {
        app.tab.doc.atom_mut(id).unwrap().map_num = number;
    }
    app.tab.revision += 1;
    calculate(&mut app, arrow);
    assert!(app.ts_review_visible(), "a barrier was never reviewed");
    assert!(sheet(&app).run_label().starts_with("Run: "));
}

/// The key of the map as it stands in the drawing.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn drawn_key(app: &App, arrow: u64) -> MapKey {
    map_key(&with_roles(&app.tab.doc, arrow).unwrap(), arrow, &[]).unwrap()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn an_energy_only_run_is_never_a_barrier_review_of_the_same_pairs() {
    let (doc, arrow, _, _) = degenerate_cope();
    let mut app = app(doc, arrow);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    let _ = app.update(Action::Accept.into());
    let key = drawn_key(&app, arrow);
    let scope = (app.tab.file_epoch, arrow);
    let card = &app.tab.xtb.ts_card;
    assert!(card.reviewed_map(scope, &key, true));
    assert!(!card.reviewed_map(scope, &key, false));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_fully_pinned_identity_map_asks_before_its_first_energy_only_run() {
    use reshiki::document::MapOrigin;
    let (mut doc, arrow, _, _) = degenerate_cope();
    for atom in &mut doc.atoms {
        atom.map_origin = MapOrigin::User;
    }
    let mut app = app(doc, arrow);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    assert!(app.ts_review_visible(), "a barrier was asked for");
    assert!(!app.tab.xtb.energy_state.in_progress());
    assert_eq!(sheet(&app).run_label(), "Run energy only");
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn run_energy_only_leaves_the_drawing_untouched() {
    use reshiki::document::MapOrigin;
    let (mut doc, arrow, left, right) = degenerate_cope();
    for id in [left[0], right[0]] {
        doc.atom_mut(id).unwrap().map_origin = MapOrigin::User;
    }
    let before = doc.clone();
    let mut app = app(doc, arrow);
    let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
    click(&mut app, Action::Pin(left[0])).await;
    assert_eq!(sheet(&app).pins.released, [1]);
    assert_eq!(sheet(&app).run_label(), "Run energy only");
    let _ = app.update(Action::Accept.into());
    assert!(app.tab.xtb.energy_state.in_progress());
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn an_energy_only_map_reruns_without_the_sheet_with_the_barrier_off() {
    use crate::app::xtb::ts::card::tests::{assign, molecule};
    let mut doc = Document::default();
    let left = molecule(&mut doc, &[("C", 1), ("C", 2)], &[(1, 2, 2)]);
    let right = molecule(&mut doc, &[("C", 1), ("C", 2)], &[(1, 2, 2)]);
    let arrow = assign(&mut doc, &[&left], &[&right]);
    for atom in &mut doc.atoms {
        atom.map_num = 0;
    }
    let mut app = app(doc, arrow);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    finish_mapping(&mut app);
    assert_eq!(sheet(&app).run_label(), "Run energy only");
    let _ = app.update(Action::Accept.into());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    app.tab.xtb.ts_card.barrier = false;
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    finish_mapping(&mut app);
    assert!(!app.ts_review_open(), "the map was run as energy before");
    assert!(app.tab.xtb.energy_state.in_progress());
    assert!(app.tab.doc.atoms.iter().all(|atom| atom.map_num == 0));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_silent_rerun_keeps_its_map_among_the_most_recent() {
    let (doc, arrow) = claisen();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let _ = app.update(Action::Accept.into());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    let scope = (app.tab.file_epoch, arrow);
    let other = |i: u64| MapKey {
        pairs: vec![(i, i)],
        ..Default::default()
    };
    for i in 0..63 {
        app.tab
            .xtb
            .ts_card
            .accept_reviewed_map(scope, other(i), false);
    }
    open(&mut app, Mode::TransitionState);
    assert!(!app.ts_review_open());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    app.tab
        .xtb
        .ts_card
        .accept_reviewed_map(scope, other(63), false);
    open(&mut app, Mode::TransitionState);
    assert!(!app.ts_review_open(), "the rerun counts as recent use");
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn an_active_no_change_note_clears_after_a_chemistry_edit() {
    let (mut doc, arrow) = ions(false);
    doc.atoms.retain(|atom| atom.map_num == 1);
    for atom in &mut doc.atoms {
        atom.map_num = 0;
        atom.charge = 0;
        atom.element = "O".into();
    }
    doc.reactions[0].reactants.truncate(1);
    doc.reactions[0].products.truncate(1);
    let mut app = app(doc, arrow);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    finish_mapping(&mut app);
    let _ = app.update(Action::Accept.into());
    assert!(app.tab.xtb.energy_state.in_progress());
    assert!(app.xtb_energy_result(arrow, None).1.is_some());
    app.tab.doc.atoms[0].isotope = 18;
    assert_eq!(app.xtb_energy_result(arrow, None).1, None);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn the_no_change_sheet_promises_reaction_free_energy_only() {
    let (doc, arrow, _, _) = degenerate_cope();
    let mut app = app(doc, arrow);
    app.tab.xtb.ts_card.free_energy = true;
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    let dialog = sheet(&app);
    assert!(dialog.energy_only());
    assert_eq!(dialog.free_energy_line(), Some("Report ΔG at 298.15 K"));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_direct_run_of_a_fully_pinned_map_is_not_remembered_as_reviewed() {
    use reshiki::document::MapOrigin;
    let (mut doc, arrow) = claisen();
    for atom in &mut doc.atoms {
        if atom.map_num != 0 {
            atom.map_origin = MapOrigin::User;
        }
    }
    let mut app = app(doc, arrow);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    assert!(
        !app.ts_review_visible(),
        "a map pinned in full starts directly"
    );
    let doc = app.tab.doc.clone();
    assert!(
        !app.xtb_map_reviewed(&doc, arrow, false, &[]),
        "the sheet was never shown, so the map was never reviewed"
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_silent_rerun_found_by_the_mapper_keeps_its_map_among_the_most_recent() {
    let (doc, arrow) = drawn_claisen();
    let mut app = app(doc, arrow);
    let rerun_starts = |app: &mut App| {
        let _ = app.update(Message::Undo);
        assert!(app.tab.doc.reactions.is_empty());
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
        finish_mapping(app);
        let direct = !app.ts_review_open() && app.xtb_running();
        let _ = app.update(Message::Xtb(XtbAction::Cancel));
        direct
    };
    open(&mut app, Mode::TransitionState);
    finish_mapping(&mut app);
    let _ = app.update(Action::Accept.into());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    let scope = (app.tab.file_epoch, arrow);
    let other = |i: u64| MapKey {
        pairs: vec![(i, i)],
        ..Default::default()
    };
    for i in 0..63 {
        app.tab
            .xtb
            .ts_card
            .accept_reviewed_map(scope, other(i), false);
    }
    assert!(rerun_starts(&mut app));
    app.tab
        .xtb
        .ts_card
        .accept_reviewed_map(scope, other(63), false);
    assert!(
        rerun_starts(&mut app),
        "the silent rerun counts as recent use"
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn an_energy_only_run_remembers_the_map_a_rerun_rebuilds() {
    use crate::app::xtb::ts::card::tests::{assign, molecule};
    let mut doc = Document::default();
    let left = molecule(&mut doc, &[("C", 1), ("C", 2)], &[(1, 2, 2)]);
    let right = molecule(&mut doc, &[("C", 1), ("C", 2)], &[(1, 2, 2)]);
    let arrow = assign(&mut doc, &[&left], &[&right]);
    let mut app = app(doc, arrow);
    let calculate = |app: &mut App| {
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    };
    calculate(&mut app);
    // C1 onto the other product carbon: still no bond change.
    click(&mut app, Action::Pin(left[&1])).await;
    click(&mut app, Action::Pin(right[&2])).await;
    assert_eq!(sheet(&app).pins.pairs, [(left[&1], right[&2])]);
    assert_eq!(sheet(&app).run_label(), "Run energy only");
    let _ = app.update(Action::Accept.into());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    calculate(&mut app);
    assert!(!app.ts_review_open(), "the drawn map was run as energy");
    assert!(app.tab.xtb.energy_state.in_progress());
}

/// Energy results attach to the saved reaction, so an energy-only run of an
/// arrow-only drawing saves its inferred roles, as every energy run does.
/// It writes nothing else: no map numbers, no pins, no other edits.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn energy_only_on_an_arrow_only_drawing_saves_just_the_inferred_roles() {
    use crate::app::xtb::ts::card::tests::molecule;
    let mut doc = Document::default();
    for _ in 0..2 {
        molecule(&mut doc, &[("C", 0), ("C", 0)], &[(0, 0, 0)]);
    }
    doc.bonds.clear();
    let ids: Vec<_> = doc.atoms.iter().map(|a| a.id).collect();
    doc.add_bond(ids[0], ids[1], 2, "plain");
    doc.add_bond(ids[2], ids[3], 2, "plain");
    for (index, &id) in ids.iter().enumerate() {
        let x = if index < 2 { 0. } else { 300. } + 28. * (index % 2) as f32;
        doc.atom_mut(id).unwrap().position = Point::new(x, 0.);
    }
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(100., 0.),
        Point::new(200., 0.),
        Default::default(),
        Default::default(),
    ));
    let before = doc.clone();
    let mut app = app(doc, arrow);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow))));
    finish_mapping(&mut app);
    assert_eq!(sheet(&app).run_label(), "Run energy only");
    let _ = app.update(Action::Accept.into());
    assert!(app.tab.xtb.energy_state.in_progress());
    assert_eq!(
        app.tab.doc.reactions.len(),
        1,
        "the roles results attach to"
    );
    assert_eq!(app.tab.doc.atoms, before.atoms, "no map numbers or pins");
    assert_eq!(app.tab.history.undo_frames().len(), 1);
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn hydrogen_chips_of(app: &App) -> [Vec<HydrogenChip>; 2] {
    sheet(app)
        .pictures
        .as_ref()
        .unwrap()
        .each_ref()
        .map(|picture| picture.hydrogens.clone())
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn pin_pairs(app: &App) -> Vec<(u64, u64)> {
    sheet(app)
        .pins
        .hydrogens
        .iter()
        .map(|pin| (pin.donor, pin.acceptor))
        .collect()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn hydrogen_summary(app: &App) -> String {
    sheet(app).changes.as_ref().unwrap().hydrogens.clone()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn chip(from: &[u64], to: &[u64], tone: HydrogenTone) -> HydrogenChip {
    HydrogenChip {
        from: from.to_vec(),
        to: to.iter().map(|&id| (id, tone)).collect(),
        label: "H".into(),
        tone,
        pick: from.first().copied(),
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn run_moves(app: &App) -> Vec<(u64, u64)> {
    let run = app.tab.xtb.run.as_ref().expect("a run");
    run.ts
        .as_ref()
        .expect("a barrier run")
        .request
        .plan
        .hydrogen_moves
        .clone()
}

/// (Z)-Penta-1,3-diene's [1,5]-H shift: the methyl, drawn with all three H,
/// gives one of them to C1, which becomes the new methyl.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn pentadiene_shift() -> (Document, u64, [std::collections::BTreeMap<u32, u64>; 2]) {
    use crate::app::xtb::ts::card::tests::{assign, molecule};
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("C", 3), ("C", 4), ("C", 5)];
    let left = molecule(
        &mut doc,
        &atoms,
        &[(1, 2, 2), (2, 3, 1), (3, 4, 2), (4, 5, 1)],
    );
    let right = molecule(
        &mut doc,
        &atoms,
        &[(1, 2, 1), (2, 3, 2), (3, 4, 1), (4, 5, 2)],
    );
    let arrow = assign(&mut doc, &[&left], &[&right]);
    for (side, methyl) in [(0, left[&5]), (1, right[&1])] {
        let at = doc.atom(methyl).unwrap().position;
        for i in 0..3 {
            let h = doc.add_atom("H", Point::new(at.x - 14. + 14. * i as f32, at.y + 20.));
            doc.add_bond(methyl, h, 1, "plain");
            let reaction = &mut doc.reactions[0];
            let participants = if side == 0 {
                &mut reaction.reactants
            } else {
                &mut reaction.products
            };
            participants[0].atoms.push(h);
        }
    }
    doc.validate().unwrap();
    (doc, arrow, [left, right])
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn keto_enol_and_a_methyl_1_5_shift_show_one_h_chip_on_each_side() {
    let (doc, arrow) = hydrogen_transfer();
    let reaction = &doc.reactions[0];
    let [left, right] = [&reaction.reactants, &reaction.products].map(|side| side[0].atoms.clone());
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(app.ts_review_visible());
    assert_eq!(hydrogen_summary(&app), "H moves: C2 → O3");
    // Atoms in map order: C1, C2, O3, C4, H5.
    assert_eq!(
        hydrogen_chips_of(&app),
        [
            vec![chip(&[left[1]], &[left[2]], HydrogenTone::Automatic)],
            vec![chip(&[right[1]], &[right[2]], HydrogenTone::Automatic)],
        ]
    );
    assert!(sheet(&app).hydrogen_choice.is_none());

    // Three equivalent methyl H: one chip, nothing to choose.
    let (doc, arrow, [left, right]) = pentadiene_shift();
    let mut app = self::app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(app.ts_review_visible());
    assert_eq!(hydrogen_summary(&app), "H moves: C5 → C1");
    assert_eq!(
        hydrogen_chips_of(&app),
        [
            vec![chip(&[left[&5]], &[left[&1]], HydrogenTone::Automatic)],
            vec![chip(&[right[&5]], &[right[&1]], HydrogenTone::Automatic)],
        ]
    );
    let dialog = sheet(&app);
    assert!(dialog.hydrogen_choice.is_none());
    assert!(dialog.validate().is_ok());
    assert_eq!(dialog.run_label(), "Run: transfer hydrogen");
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn h2_addition_shows_one_h2_chip_with_an_arrow_to_each_new_c_h_or_n_h() {
    for drawn in [false, true] {
        let (mut doc, arrow) = hydrogenation(true, (!drawn).then_some("H₂"), drawn);
        for atom in &mut doc.atoms {
            if atom.map_num == 2 {
                atom.element = "N".into();
            }
        }
        let reaction = &doc.reactions[0];
        let [left, right] =
            [&reaction.reactants, &reaction.products].map(|side| side[0].atoms.clone());
        let dihydrogen = if drawn {
            reaction.reactants[1].atoms.clone()
        } else {
            Vec::new()
        };
        let mut app = app(doc, arrow);
        open(&mut app, Mode::TransitionState);
        assert!(app.ts_review_visible());
        assert_eq!(hydrogen_summary(&app), "H moves: H₂ → C1 + N2");
        let h2 = |from: &[u64], to: &[u64]| HydrogenChip {
            label: "H₂".into(),
            pick: None,
            ..chip(from, to, HydrogenTone::Automatic)
        };
        assert_eq!(
            hydrogen_chips_of(&app),
            [
                vec![h2(&dihydrogen, &left[..2])],
                vec![h2(&[], &right[..2])],
            ],
            "drawn H₂: {drawn}"
        );
        assert!(sheet(&app).hydrogen_choice.is_none());
        click(&mut app, Action::PinHydrogen(None)).await;
        let pins = &sheet(&app).pins;
        assert_eq!(
            pins.refused.as_ref().unwrap().1,
            "Nothing to choose for this H."
        );
        assert!(pins.hydrogens.is_empty());
    }
}

/// C1 and C2 each give one H to O3 or O4 of a 1,2-dione. With `clear`,
/// least motion is plain; otherwise both pairings move the H equally far.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn two_donors(clear: bool) -> (Document, u64, [std::collections::BTreeMap<u32, u64>; 2]) {
    use crate::app::xtb::ts::card::tests::{assign, molecule};
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("O", 3), ("O", 4), ("C", 5), ("C", 6)];
    let left = molecule(
        &mut doc,
        &atoms,
        &[(1, 5, 1), (5, 3, 2), (5, 6, 1), (6, 4, 2), (6, 2, 1)],
    );
    let right = molecule(
        &mut doc,
        &atoms,
        &[(1, 5, 2), (5, 3, 1), (5, 6, 1), (6, 4, 1), (6, 2, 2)],
    );
    let arrow = assign(&mut doc, &[&left], &[&right]);
    let o3 = if clear { (60., 30.) } else { (0., 30.) };
    for (map, (x, y)) in [(1, (0., 0.)), (2, (60., 0.)), (3, o3), (4, (0., -30.))] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, y);
    }
    (doc, arrow, [left, right])
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn an_ambiguous_h_transfer_is_amber_and_one_pin_resolves_the_rest() {
    let (doc, arrow, [left, right]) = two_donors(false);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(app.ts_review_visible());
    assert!(sheet(&app).hydrogen_choice.is_some());
    assert!(
        hydrogen_chips_of(&app)
            .iter()
            .flatten()
            .all(|chip| chip.tone == HydrogenTone::Ambiguous)
    );
    assert_eq!(sheet(&app).validate().unwrap_err(), HYDROGEN_CHOICE_NOTE);
    let drawings = |app: &App| {
        sheet(app)
            .pictures
            .as_ref()
            .unwrap()
            .each_ref()
            .map(|p| p.preview.document().cloned())
    };
    let drawn = drawings(&app);

    assert!(sheet(&app).shows_run_error(HYDROGEN_CHOICE_NOTE));

    // C1's H chip, then O4 on the product side: C2 can only give to O3.
    click(&mut app, Action::PinHydrogen(Some(left[&1]))).await;
    assert_eq!(sheet(&app).pins.rings, [(left[&1], false)]);
    // The hint now asks for the acceptor; the red line does not repeat
    // the first step.
    assert_eq!(
        sheet(&app).pin_notice(),
        Some(Notice::Hint("Now click the atom that gets this H."))
    );
    assert!(!sheet(&app).shows_run_error(HYDROGEN_CHOICE_NOTE));
    click(&mut app, Action::Pin(right[&4])).await;
    let dialog = sheet(&app);
    assert_eq!(pin_pairs(&app), [(left[&1], left[&4])]);
    assert!(dialog.hydrogen_choice.is_none() && dialog.pins.rings.is_empty());
    assert_eq!(
        dialog.plan.as_ref().unwrap().hydrogen_moves,
        [(left[&1], left[&4]), (left[&2], left[&3])]
    );
    assert_eq!(hydrogen_summary(&app), "H moves: C1 → O4, C2 → O3");
    assert_eq!(
        hydrogen_chips_of(&app)[0],
        [
            chip(&[left[&1]], &[left[&4]], HydrogenTone::Pinned),
            chip(&[left[&2]], &[left[&3]], HydrogenTone::Automatic),
        ]
    );
    assert_eq!(drawings(&app), drawn, "H pins redraw only the overlay");
    assert!(dialog.validate().is_ok());

    // A pinned chip comes off with one click, and the choice returns.
    click(&mut app, Action::PinHydrogen(Some(right[&1]))).await;
    assert!(sheet(&app).pins.hydrogens.is_empty());
    assert!(sheet(&app).hydrogen_choice.is_some());

    // An atom that gains no H is refused at the pair.
    click(&mut app, Action::PinHydrogen(Some(left[&2]))).await;
    click(&mut app, Action::Pin(right[&5])).await;
    let pins = &sheet(&app).pins;
    assert_eq!(pins.refused.as_ref().unwrap().1, "C2 → C5: C5 gains no H");
    assert_eq!(pins.rings, [(left[&2], true), (right[&5], true)]);
    assert!(pins.hydrogens.is_empty());

    click(&mut app, Action::PinHydrogen(Some(left[&2]))).await;
    click(&mut app, Action::Pin(right[&3])).await;
    assert_eq!(pin_pairs(&app), [(left[&2], left[&3])]);
    let _ = app.update(Action::Accept.into());
    assert_eq!(
        run_moves(&app),
        [(left[&2], left[&3]), (left[&1], left[&4])]
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_pinned_h_reruns_as_pinned_and_another_h_route_needs_a_new_review() {
    let (doc, arrow, [left, right]) = two_donors(true);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(
        sheet(&app).hydrogen_choice.is_none(),
        "least motion is clear"
    );
    assert_eq!(
        sheet(&app).plan.as_ref().unwrap().hydrogen_moves,
        [(left[&1], left[&4]), (left[&2], left[&3])]
    );
    // Against least motion: C1 gives its H to O3.
    let _ = app.update(Action::PinHydrogen(Some(right[&1])).into());
    let _ = app.update(Action::Pin(left[&3]).into());
    let pinned = [(left[&1], left[&3]), (left[&2], left[&4])];
    assert_eq!(sheet(&app).plan.as_ref().unwrap().hydrogen_moves, pinned);
    let _ = app.update(Action::Accept.into());
    assert_eq!(run_moves(&app), pinned);
    let _ = app.update(Message::Xtb(XtbAction::Cancel));

    let pins = [HydrogenPin::new(&app.tab.doc, arrow, left[&1], left[&3]).unwrap()];
    assert!(app.xtb_map_reviewed(&app.tab.doc, arrow, false, &pins));
    assert!(!app.xtb_map_reviewed(&app.tab.doc, arrow, false, &[]));
    open(&mut app, Mode::TransitionState);
    assert!(!app.ts_review_open(), "the reviewed map reruns at once");
    assert_eq!(run_moves(&app), pinned, "with its pinned H");
    let _ = app.update(Message::Xtb(XtbAction::Cancel));

    // Without the pin, least motion sends the H elsewhere: review again.
    let scope = (app.tab.file_epoch, arrow);
    app.tab.xtb.ts_card.keep_hydrogen_pins(scope, Vec::new());
    open(&mut app, Mode::TransitionState);
    assert!(
        app.ts_review_visible(),
        "the search would move other hydrogens"
    );
}

/// A saved run whose route has C1's H pinned to O3, against least motion.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_run_with_a_pinned_h_stays_fresh_on_the_same_drawing() {
    use reshiki::qcdata::{TransitionStateContext, TransitionStateRun};
    use reshiki::reactions::Role;
    let (doc, arrow, [left, _]) = two_donors(true);
    let mut plan = current_plan(&doc, arrow).unwrap();
    assert_eq!(
        plan.hydrogen_moves,
        [(left[&1], left[&4]), (left[&2], left[&3])]
    );
    plan.hydrogen_moves = vec![(left[&1], left[&3]), (left[&2], left[&4])];
    let reaction = reshiki::reaction_mapping::reaction(&doc, arrow).unwrap();
    let chemistry = |role| super::super::endpoint_chemistry(&doc, reaction, role);
    let search = TransitionStateRun {
        independent_endpoints: None,
        separated_reactants_hartree: None,
        method: Default::default(),
        refined_from: None,
        irc: None,
        arrow: Some(arrow),
        context: Some(TransitionStateContext {
            reactant_chemistry: chemistry(Role::Reactant),
            product_chemistry: chemistry(Role::Product),
            title: String::new(),
            reactant: String::new(),
            endpoint_complex: Some(false),
        }),
        free_energy: false,
        endpoint_energies_hartree: None,
        endpoint_thermo: None,
        reached_positions_angstrom: vec![],
        saddle_converged: true,
        imaginary: 1,
        imaginary_cm1: Some(-400.),
        climbing_image: 1,
        forming_bonds: vec![],
        breaking_bonds: vec![],
        mapping: crate::app::xtb::ts::card::BondChanges::from_plan(&doc, &plan).0,
        diagnostics: vec![],
    };
    assert!(
        !super::super::saved_search_stale(&doc, &search),
        "the run's own route still fits the drawing"
    );
    let mut impossible = search.clone();
    let first = impossible.mapping.hydrogen_moves[0].clone();
    impossible.mapping.hydrogen_moves = vec![first.clone(), first];
    assert!(super::super::saved_search_stale(&doc, &impossible));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn an_h_choice_in_a_scheme_step_opens_that_steps_sheet() {
    // Mapped in the drawing.
    let (doc, arrow, _) = two_donors(false);
    let mut app = app(doc.clone(), arrow);
    let _ = app.xtb_review_scheme_step(0, doc, arrow, false, false);
    assert!(app.ts_review_visible(), "a pre-mapped step");
    assert_eq!(sheet(&app).validate().unwrap_err(), HYDROGEN_CHOICE_NOTE);

    // Mapped automatically.
    let (mut doc, arrow, _) = two_donors(false);
    for atom in &mut doc.atoms {
        if atom.map_num == 5 {
            atom.map_num = 0;
        }
    }
    let mut app = self::app(doc.clone(), arrow);
    let _ = app.xtb_review_scheme_step(0, doc, arrow, false, false);
    finish_mapping(&mut app);
    assert!(app.ts_review_visible(), "an automatically mapped step");
    assert_eq!(sheet(&app).validate().unwrap_err(), HYDROGEN_CHOICE_NOTE);
}

/// C1 and C7 each give two H, to C3 or C5: hepta-2,5-diyne to
/// hepta-1,6-diyne.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn diyne_shift() -> (Document, u64, [std::collections::BTreeMap<u32, u64>; 2]) {
    use crate::app::xtb::ts::card::tests::{assign, molecule};
    let mut doc = Document::default();
    let atoms: Vec<_> = (1..=7).map(|map| ("C", map)).collect();
    let left = molecule(
        &mut doc,
        &atoms,
        &[
            (1, 2, 1),
            (2, 3, 3),
            (3, 4, 1),
            (4, 5, 1),
            (5, 6, 3),
            (6, 7, 1),
        ],
    );
    let right = molecule(
        &mut doc,
        &atoms,
        &[
            (1, 2, 3),
            (2, 3, 1),
            (3, 4, 1),
            (4, 5, 1),
            (5, 6, 1),
            (6, 7, 3),
        ],
    );
    let arrow = assign(&mut doc, &[&left], &[&right]);
    (doc, arrow, [left, right])
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn a_donor_giving_two_h_takes_a_pin_for_each() {
    let (doc, arrow, [left, right]) = diyne_shift();
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert_eq!(hydrogen_summary(&app), "H moves: C1 → C3 ×2, C7 → C5 ×2");
    for _ in 0..2 {
        click(&mut app, Action::PinHydrogen(Some(left[&1]))).await;
        click(&mut app, Action::Pin(right[&5])).await;
    }
    let dialog = sheet(&app);
    assert_eq!(dialog.pins.hydrogens.len(), 2, "two pins from one CH₃");
    assert_eq!(
        dialog.plan.as_ref().unwrap().hydrogen_moves,
        [
            (left[&1], left[&5]),
            (left[&1], left[&5]),
            (left[&7], left[&3]),
            (left[&7], left[&3])
        ]
    );
    assert_eq!(dialog.pin_labels, ["C1 → C5", "C1 → C5"]);
    // Its own button removes one pin; the other stays.
    click(&mut app, Action::UnpinHydrogen(0)).await;
    assert_eq!(pin_pairs(&app), [(left[&1], left[&5])]);
    assert_eq!(sheet(&app).pin_labels, ["C1 → C5"]);
    // The chip still has an unpinned H, so a click starts the next pin.
    click(&mut app, Action::PinHydrogen(Some(left[&1]))).await;
    assert_eq!(sheet(&app).pins.pick, Some(Pick::Hydrogen(left[&1])));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn a_heavy_atom_pin_that_moves_an_h_pins_partner_drops_that_pin() {
    use reshiki::document::MapOrigin;
    let (mut doc, arrow, [left, right]) = two_donors(true);
    for atom in &mut doc.atoms {
        atom.map_origin = MapOrigin::Automatic;
    }
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    click(&mut app, Action::PinHydrogen(Some(left[&1]))).await;
    click(&mut app, Action::Pin(right[&4])).await;
    assert_eq!(sheet(&app).pins.hydrogens.len(), 1);
    // Reactant O4 now becomes product O3: the H pin's acceptor moved.
    click(&mut app, Action::Pin(left[&4])).await;
    click(&mut app, Action::Pin(right[&3])).await;
    let pins = &sheet(&app).pins;
    assert_eq!(pins.pairs, [(left[&4], right[&3])]);
    assert!(pins.hydrogens.is_empty(), "no silently retargeted H pin");
    assert_eq!(
        pins.refused.as_ref().unwrap().1,
        "The atom map changed, so an H pin was removed."
    );
}

/// A mapped deuterium moves from C2 to O3 in a keto–enol shift.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn a_mapped_deuterium_transfer_has_its_own_chip_and_line() {
    use crate::app::xtb::ts::card::tests::{assign, molecule};
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("O", 3), ("C", 4), ("H", 5)];
    let left = molecule(
        &mut doc,
        &atoms,
        &[(1, 4, 1), (2, 4, 1), (3, 4, 2), (2, 5, 1)],
    );
    let right = molecule(
        &mut doc,
        &atoms,
        &[(1, 4, 1), (2, 4, 2), (3, 4, 1), (3, 5, 1)],
    );
    for side in [&left, &right] {
        doc.atom_mut(side[&5]).unwrap().isotope = 2;
    }
    let arrow = assign(&mut doc, &[&left], &[&right]);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    assert!(app.ts_review_visible());
    assert_eq!(hydrogen_summary(&app), "D moves: C2 → O3");
    // The bond line and Run name the deuterium as D, like the move line.
    let changes = sheet(&app).changes.as_ref().unwrap();
    assert_eq!(changes.bonds, "forms O3–D5 · breaks C2–D5");
    assert_eq!(sheet(&app).run_label(), "Run: form O3–D5, break C2–D5");
    let fixed = |from: u64, to: u64| HydrogenChip {
        label: "D".into(),
        pick: None,
        ..chip(&[from], &[to], HydrogenTone::Automatic)
    };
    assert_eq!(
        hydrogen_chips_of(&app),
        [
            vec![fixed(left[&2], left[&3])],
            vec![fixed(right[&2], right[&3])]
        ]
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn an_h_acceptor_is_clicked_on_the_other_side_only() {
    let (doc, arrow, [left, _]) = two_donors(false);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    click(&mut app, Action::PinHydrogen(Some(left[&1]))).await;
    click(&mut app, Action::Pin(left[&4])).await;
    assert!(
        sheet(&app).pins.hydrogens.is_empty(),
        "same side is no acceptor"
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn pinning_the_automatic_h_route_still_changes_the_rerun_key() {
    let (doc, arrow, [left, right]) = two_donors(true);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let automatic = map_key(&app.tab.doc, arrow, &[]).unwrap();
    click(&mut app, Action::PinHydrogen(Some(left[&1]))).await;
    click(&mut app, Action::Pin(right[&4])).await;
    let pins = sheet(&app).pins.hydrogens.clone();
    assert_eq!(pins.len(), 1);
    assert_ne!(map_key(&app.tab.doc, arrow, &pins).unwrap(), automatic);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn renumbering_a_map_with_h_transfers_keeps_it_reviewed() {
    let (doc, arrow, [left, right]) = two_donors(true);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let _ = app.update(Action::Accept.into());
    let _ = app.update(Message::Xtb(XtbAction::Cancel));
    assert!(app.xtb_map_reviewed(&app.tab.doc, arrow, false, &[]));
    // C1 and C2 swap numbers on both sides: the same pairs, listed in
    // another order.
    for side in [&left, &right] {
        app.tab.doc.atom_mut(side[&1]).unwrap().map_num = 2;
        app.tab.doc.atom_mut(side[&2]).unwrap().map_num = 1;
    }
    assert!(app.xtb_map_reviewed(&app.tab.doc, arrow, false, &[]));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn h_pins_go_when_a_corrected_map_has_no_changes() {
    let (doc, arrow, [left, right]) = two_donors(true);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    click(&mut app, Action::PinHydrogen(Some(left[&1]))).await;
    click(&mut app, Action::Pin(right[&4])).await;
    assert_eq!(sheet(&app).pins.hydrogens.len(), 1);
    // A corrected map under which nothing changes.
    let source = app.tab.doc.clone();
    let mut unchanged = source.clone();
    for (a, b, order) in [(1, 5, 1), (5, 3, 2), (5, 6, 1), (6, 4, 2), (6, 2, 1)] {
        let (index, _) = unchanged.bond_between(right[&a], right[&b]).unwrap();
        unchanged.bonds[index].order = order;
    }
    let dialog = app.tab.xtb.ts_review.as_mut().unwrap();
    dialog.refresh(&source, &unchanged);
    assert_eq!(dialog.plan, Err(TsPlanError::NoChange));
    assert!(dialog.pins.hydrogens.is_empty());
    assert_eq!(
        dialog.pins.refused.as_ref().unwrap().1,
        "An H pin no longer fits, so it was removed."
    );
}

/// At the default window size, the Run row of a long review is in view
/// without scrolling.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn run_stays_in_view_below_a_long_review() {
    use crate::app::xtb::ts::card::tests::ViewHarness;

    let (doc, arrow) = hydrogenation(false, Some("H₂"), false);
    let mut app = app(doc, arrow);
    let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
    assert!(app.ts_review_visible());
    // The default window, and the smallest one allowed.
    for size in [iced::Size::new(1280., 820.), iced::Size::new(1040., 680.)] {
        let ui = ViewHarness::new().await.at_size(size);
        // The workspace under the sheet fills the window, as in the app.
        let workspace = iced::widget::Space::new()
            .width(iced::Length::Fill)
            .height(iced::Length::Fill);
        let snapshot = ui.inspect(app.with_ts_review(workspace.into()));
        for id in ["ts.review.accept", "ts.review.cancel"] {
            let node = snapshot
                .semantics
                .nodes
                .iter()
                .find(|node| node.id == id)
                .expect(id);
            let shown = node.visible_bounds.expect(id);
            assert!(
                node.bounds.height > 25. && shown.height + 0.01 >= node.bounds.height,
                "{id} at {size:?}: {shown:?} of {:?}",
                node.bounds
            );
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
async fn an_h_choice_lists_its_routes_and_one_pins_it() {
    let (doc, arrow, [left, _]) = two_donors(false);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let routes: Vec<_> = sheet(&app).routes.iter().map(|r| r.2.clone()).collect();
    assert_eq!(routes, ["C1 → O3", "C1 → O4", "C2 → O3", "C2 → O4"]);
    click(&mut app, Action::PinTransfer(left[&1], left[&4])).await;
    assert_eq!(pin_pairs(&app), [(left[&1], left[&4])]);
    assert!(sheet(&app).hydrogen_choice.is_none());
    assert!(sheet(&app).routes.is_empty(), "nothing left to choose");
}

/// The route buttons take keyboard focus, and Enter pins the route.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn a_route_button_pins_its_h_from_the_keyboard() {
    use iced::advanced::{renderer::Headless, widget::operation};
    use iced::keyboard::{self, key};
    use iced_runtime::{UserInterface, user_interface::Cache};

    let (doc, arrow, [left, _]) = two_donors(false);
    let mut app = app(doc, arrow);
    open(&mut app, Mode::TransitionState);
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let size = iced::Size::new(1280., 820.);
    let workspace = iced::widget::Space::new()
        .width(iced::Length::Fill)
        .height(iced::Length::Fill);
    let mut ui = UserInterface::build(
        app.with_ts_review(workspace.into()),
        size,
        Cache::new(),
        &mut renderer,
    );
    let mut focus: Box<dyn operation::Operation> = Box::new(
        reshiki::accessibility::FocusControl::new("ts.review.route.1"),
    );
    loop {
        ui.operate(&renderer, &mut operation::black_box(&mut *focus));
        match focus.finish() {
            operation::Outcome::Chain(next) => focus = next,
            _ => break,
        }
    }
    let mut messages = Vec::new();
    let enter = key::Named::Enter;
    let _ = ui.update(
        &[iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(enter),
            modified_key: keyboard::Key::Named(enter),
            physical_key: key::Physical::Code(key::Code::Enter),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        })],
        iced::mouse::Cursor::Unavailable,
        &mut renderer,
        &mut iced::advanced::clipboard::Null,
        &mut messages,
    );
    assert!(
        matches!(
            messages.as_slice(),
            [Message::Xtb(XtbAction::Ts(TsAction::ReviewSheet(Action::PinTransfer(d, a))))]
                if *d == left[&1] && *a == left[&4]
        ),
        "{messages:?}"
    );
}

/// The review names Setup's level above Run at the smallest window, Run
/// names it too, and a level that cannot run brings back its menus and why.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn the_review_names_the_level_and_offers_menus_only_when_refused() {
    use crate::app::xtb::Action as XtbAction;
    use crate::app::xtb::level::Level;
    use crate::app::xtb::ts::card::tests::ViewHarness;
    use reshiki::qcdata::XtbMethod;

    let (doc, arrow) = diels_alder();
    let mut app = app(doc, arrow);
    let water = Level {
        method: XtbMethod::Gfn2Xtb,
        solvent: Some("water"),
    };
    let _ = app.update(Message::Xtb(XtbAction::Level(water)));
    let _ = app.xtb_review_show(Mode::TransitionState, Some(arrow));
    assert!(app.ts_review_visible());
    let ui = ViewHarness::new()
        .await
        .at_size(iced::Size::new(1040., 680.));
    let snapshot = |app: &App| {
        let workspace = iced::widget::Space::new()
            .width(iced::Length::Fill)
            .height(iced::Length::Fill);
        ui.inspect(app.with_ts_review(workspace.into()))
    };
    let node = |snapshot: &crate::app::xtb::ts::card::tests::ViewSnapshot, id: &str| {
        snapshot
            .semantics
            .nodes
            .iter()
            .find(|node| node.id == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id}"))
    };
    let shown = snapshot(&app);
    assert!(shown.semantics.duplicate_ids.is_empty());
    let run = node(&shown, "ts.review.accept");
    assert!(run.name.ends_with(" · GFN2-xTB · water"), "{}", run.name);
    assert_eq!(
        node(&shown, "ts.review.scan").name,
        "Follow the orbitals from reactants to product (orbital symmetry)"
    );
    assert!(
        shown
            .texts
            .iter()
            .any(|text| text == "Orbitals along the path · GFN2-xTB · water")
    );
    // The level chosen in Setup is named, not offered again.
    assert!(
        shown
            .texts
            .iter()
            .any(|text| text == "Level: GFN2-xTB · water · about 5–10 s for small molecules")
    );
    assert!(
        !shown
            .semantics
            .nodes
            .iter()
            .any(|node| node.id.starts_with("xtb-level-"))
    );
    for id in ["ts.review.scan", "ts.review.accept"] {
        let control = node(&shown, id);
        let visible = control.visible_bounds.expect(id);
        assert!(
            visible.height + 0.01 >= control.bounds.height
                && visible.width + 0.01 >= control.bounds.width,
            "{id}: {visible:?} of {:?}",
            control.bounds
        );
    }
    // The barrier search refines with g-xTB, so it is offered here; the scan is not.
    app.xtb_set_level(Level {
        method: XtbMethod::GXtb,
        solvent: Some("water"),
    });
    let shown = snapshot(&app);
    assert!(node(&shown, "ts.review.accept").enabled);
    assert!(!node(&shown, "ts.review.scan").enabled);
    assert!(
        shown
            .texts
            .iter()
            .any(|text| text == "g-xTB: this scan runs GFN2-xTB only")
    );
    // A drawing left at GFN-FF by a molecule run: no barrier and no scan,
    // each with why, and the Level menus to change it here.
    app.xtb_set_level(Level::gas(XtbMethod::GfnFf));
    let shown = snapshot(&app);
    assert!(!node(&shown, "ts.review.accept").enabled);
    assert!(!node(&shown, "ts.review.scan").enabled);
    assert!(node(&shown, "xtb-level-method").enabled);
    assert!(shown.texts.iter().any(|text| text == "GFN-FF: no orbitals"));
    assert!(
        shown
            .texts
            .iter()
            .any(|text| text == "GFN-FF: no transition-state search")
    );
}

/// The reaction energy sheet names its run and offers every method.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn the_energy_sheet_runs_at_any_method_and_names_it() {
    use crate::app::xtb::level::Level;
    use crate::app::xtb::ts::card::tests::ViewHarness;
    use reshiki::qcdata::XtbMethod;

    let (doc, arrow) = claisen();
    let mut app = app(doc, arrow);
    app.xtb_set_level(Level {
        method: XtbMethod::GXtb,
        solvent: Some("water"),
    });
    let _ = app.xtb_review_show(Mode::Energy, Some(arrow));
    let ui = ViewHarness::new().await;
    let shown = ui.inspect(app.with_ts_review(iced::widget::text("").into()));
    assert!(
        shown
            .texts
            .iter()
            .any(|text| text == "Calculate reaction energy · g-xTB · water")
    );
    assert!(
        shown
            .semantics
            .nodes
            .iter()
            .filter(|node| node.id.starts_with("xtb-level-"))
            .all(|node| node.enabled)
    );
}

/// Real-renderer evidence of the Level block in the barrier and energy
/// sheets and the single-molecule Level line, at the default window size.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[tokio::test]
#[ignore = "Capture under isolated RESHIKI_DATA_DIR with RESHIKI_LEVEL_QA_DIR set"]
async fn manual_level_renderer_evidence() {
    use crate::app::xtb::level::Level;
    use iced::advanced::{renderer::Headless, widget::Tree};
    use reshiki::qcdata::XtbMethod;

    let output = std::path::PathBuf::from(std::env::var_os("RESHIKI_LEVEL_QA_DIR").unwrap());
    std::env::var_os("RESHIKI_DATA_DIR").expect("Isolated application data folder");
    std::fs::create_dir_all(&output).unwrap();
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Renderer");
    let mut shoot = |app: &mut App, name: &str| {
        let size = iced::Size::new(1280., 820.);
        let mut tree = Tree::empty();
        for _ in 0..3 {
            let messages = crate::app::workspace::layout_snapshots::pass(
                app,
                &mut renderer,
                &mut tree,
                size,
                None,
            );
            if messages.is_empty() {
                break;
            }
            for message in messages {
                let _ = app.update(message);
            }
        }
        let _ = crate::app::workspace::layout_snapshots::pass(
            app,
            &mut renderer,
            &mut tree,
            size,
            Some(&output.join(name)),
        );
    };
    let water = Level {
        method: XtbMethod::GXtb,
        solvent: Some("water"),
    };
    let (doc, arrow) = diels_alder();
    let mut barrier = app(doc, arrow);
    barrier.xtb_set_level(Level {
        method: XtbMethod::Gfn2Xtb,
        ..water
    });
    let _ = barrier.xtb_review_show(Mode::TransitionState, Some(arrow));
    shoot(&mut barrier, "review-barrier.png");
    let (doc, arrow) = claisen();
    let mut energy = app(doc, arrow);
    energy.xtb_set_level(water);
    let _ = energy.xtb_review_show(Mode::Energy, Some(arrow));
    shoot(&mut energy, "review-energy.png");
    let (mut molecule, _) = App::new();
    molecule.tab.busy = false;
    let carbon = molecule.tab.doc.add_atom("C", Point::new(-21., 0.));
    let oxygen = molecule.tab.doc.add_atom("O", Point::new(21., 0.));
    molecule.tab.doc.add_bond(carbon, oxygen, 1, "plain");
    molecule.tab.selected = vec![carbon, oxygen];
    let _ = molecule.update(Message::Inspector(InspectorTab::Predict));
    molecule.xtb.page = crate::app::xtb::Page::Xtb;
    molecule.xtb_set_level(water);
    shoot(&mut molecule, "single-molecule.png");
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
fn drawn_ts_mechanism(bytes: &[u8], assigned: bool) -> (Document, [u64; 2]) {
    let mut doc = Document::from_json(bytes).unwrap();
    let arrows = [doc.arrows[0].id, doc.arrows[1].id];
    doc.reactions.clear();
    for atom in &mut doc.atoms {
        atom.map_num = 0;
        atom.map_origin = Default::default();
    }
    if assigned {
        let previews = reactions::Previews::new(&doc);
        doc.reactions = arrows.map(|id| previews.raw(id).unwrap()).to_vec();
    }
    doc.validate().unwrap();
    (doc, arrows)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn either_arrow_of_a_drawn_transition_state_reviews_outer_endpoints_and_launches() {
    let cases = [
        (
            "SN2",
            include_bytes!(
                "../../../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
            ).as_slice(),
            -1,
            (2, 2),
        ),
        (
            "Diels–Alder",
            include_bytes!(
                "../../../../../tests/fixtures/transition-state-endpoints/diels-alder-butadiene-ethylene.rsk"
            ).as_slice(),
            0,
            (2, 1),
        ),
    ];
    for (name, bytes, expected_charge, expected_shape) in cases {
        for assigned in [true, false] {
            let (doc, [incoming, outgoing]) = drawn_ts_mechanism(bytes, assigned);
            let ts = reactions::Previews::new(&doc)
                .resolve(outgoing)
                .unwrap()
                .transition_state
                .unwrap();
            assert_eq!((ts.incoming, ts.outgoing), (incoming, outgoing), "{name}");
            let before_reactions = doc.reactions.clone();

            for clicked in [incoming, outgoing] {
                let mut app = app(doc.clone(), clicked);
                app.tab.selected.clear();
                assert_eq!(app.xtb_review_target(), Some(incoming), "{name} {assigned}");
                app.tab.selected = vec![clicked];
                assert_eq!(
                    app.xtb_selected_reaction(),
                    Some(incoming),
                    "{name} {assigned} {clicked}"
                );
                assert_eq!(
                    app.xtb_review_target(),
                    Some(incoming),
                    "{name} {assigned} {clicked}"
                );

                let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(clicked))));
                assert!(app.tab.xtb.ts_endpoint_warning.is_none(), "{name}");
                assert!(app.ts_review_open(), "{name}: {}", app.status);
                assert!(app.xtb_automatic_mapping_pending(incoming), "{name}");
                assert!(app.xtb_automatic_mapping_pending(outgoing), "{name}");
                {
                    let dialog = sheet(&app);
                    assert_eq!(dialog.arrow, incoming, "{name}");
                    assert_eq!(dialog.inferred, !assigned, "{name}");
                    assert!(!dialog.endpoint_warning, "{name}");
                    let validated = species::validate(&dialog.inputs).unwrap();
                    let reactant_charge: i32 = validated
                        .iter()
                        .filter(|s| !s.product)
                        .map(|s| s.charge)
                        .sum();
                    let product_charge: i32 = validated
                        .iter()
                        .filter(|s| s.product)
                        .map(|s| s.charge)
                        .sum();
                    assert_eq!(
                        (reactant_charge, product_charge),
                        (expected_charge, expected_charge),
                        "{name}"
                    );
                    assert!(
                        validated
                            .iter()
                            .flat_map(|s| &s.atoms)
                            .all(|id| !ts.atoms.contains(id)),
                        "{name}: outer endpoints must exclude the drawn TS"
                    );
                }

                finish_mapping(&mut app);
                assert!(app.ts_review_visible(), "{name}: {}", app.status);
                assert!(!app.xtb_running(), "{name}");
                {
                    let dialog = sheet(&app);
                    assert_eq!(dialog.arrow, incoming, "{name}");
                    assert!(dialog.validate().is_ok(), "{name}: {:?}", dialog.validate());
                    let plan = dialog.plan.as_ref().unwrap();
                    assert_eq!(plan.shape, expected_shape, "{name}");
                    let pictures = dialog.pictures.as_ref().unwrap();
                    for picture in pictures {
                        let preview = picture.preview.document().unwrap();
                        assert!(
                            preview.atoms.iter().all(|a| !ts.atoms.contains(&a.id)),
                            "{name}: review picture must show outer endpoints"
                        );
                    }
                }

                let _ = app.update(Action::Accept.into());
                assert!(!app.ts_review_open(), "{name}: {}", app.status);
                assert_eq!(app.tab.selected, vec![incoming], "{name}");
                assert_eq!(
                    app.tab.doc.reactions, before_reactions,
                    "{name}: raw authored roles must be preserved"
                );
                assert!(
                    ts.atoms
                        .iter()
                        .all(|id| app.tab.doc.atom(*id).unwrap().map_num == 0),
                    "{name}: TS atoms must stay unmapped"
                );
                assert_eq!(
                    scheme_plan(&app.tab.doc, incoming).unwrap(),
                    scheme_plan(&app.tab.doc, outgoing).unwrap(),
                    "{name}"
                );
                let identity = app.xtb_path_identity(incoming);
                assert!(identity.is_some(), "{name}");
                assert_eq!(app.xtb_path_identity(outgoing), identity, "{name}");
                if expected_shape == (2, 1) {
                    assert!(app.xtb_running(), "{name}: {}", app.status);
                    let live = app.xtb_live_ts().unwrap();
                    assert_eq!(live.request.arrow, incoming, "{name}");
                    assert_eq!(
                        app.tab.xtb.run.as_ref().unwrap().config.charge,
                        expected_charge,
                        "{name}"
                    );
                } else {
                    assert!(app.tab.xtb.energy_state.in_progress(), "{name}");
                    assert!(app.xtb_running(), "{name}: {}", app.status);
                    assert_eq!(
                        app.tab.xtb.run.as_ref().unwrap().reaction,
                        Some(incoming),
                        "{name}"
                    );
                }
            }
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
#[ignore = "Set RESHIKI_MECHANISMS to a directory of teaching .rsk files with two recorded arrows"]
fn teaching_mechanisms_show_the_recorded_endpoints_in_both_arrow_reviews() {
    let root = std::env::var_os("RESHIKI_MECHANISMS").unwrap();
    let mut files = 0;
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if !path.extension().is_some_and(|ext| ext == "rsk") {
            continue;
        }
        let doc = Document::from_native_file(&std::fs::read(&path).unwrap()).unwrap();
        let [first, second] = doc.reactions.as_slice() else {
            panic!("Expected two arrow records in {path:?}");
        };
        let resolved = reactions::Previews::new(&doc).resolve(first.arrow).unwrap();
        let ts = resolved.transition_state.unwrap();
        for step in [first, second] {
            let mut app = app(doc.clone(), step.arrow);
            assert_eq!(app.xtb_review_target(), Some(ts.incoming), "{path:?}");
            let _ = app.xtb_review_show(Mode::Energy, Some(step.arrow));
            assert!(app.ts_review_visible(), "{path:?}: {}", app.status);
            let dialog = sheet(&app);
            assert_eq!(dialog.arrow, ts.incoming, "{path:?}");
            assert!(!dialog.endpoint_warning && !dialog.inferred, "{path:?}");
            let inputs = species::validate(&dialog.inputs).unwrap();
            let mut expected = Vec::new();
            for (product, side) in [(false, &step.reactants), (true, &step.products)] {
                for part in side {
                    // A recorded role may include separate water molecules.
                    for atoms in reactions::molecules(&doc, &part.atoms) {
                        let charge: i32 =
                            atoms.iter().map(|&id| doc.atom(id).unwrap().charge).sum();
                        expected.push((product, atoms, u32::from(part.coefficient), charge));
                    }
                }
            }
            let mut actual: Vec<_> = inputs
                .into_iter()
                .map(|input| (input.product, input.atoms, input.coefficient, input.charge))
                .collect();
            expected.sort_unstable();
            actual.sort_unstable();
            assert_eq!(actual, expected, "{path:?}");
            assert_eq!(app.tab.doc.reactions, doc.reactions);
        }
        println!("Both arrow reviews match {path:?}");
        files += 1;
    }
    assert!(files > 0);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn drawn_transition_state_bracket_charge_and_reopen_preserve_raw_roles() {
    let sn2 = include_bytes!(
        "../../../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    );
    let da = include_bytes!(
        "../../../../../tests/fixtures/transition-state-endpoints/diels-alder-butadiene-ethylene.rsk"
    );

    // Bracket-carried ionic charge with neutral TS carbon resolves on both aliases.
    let (mut doc, [incoming, outgoing]) = drawn_ts_mechanism(sn2, true);
    doc.graphics[0].superscript = Some("‡−".into());
    doc.atom_mut(8).unwrap().charge = 0;
    for clicked in [incoming, outgoing] {
        let mut app = app(doc.clone(), clicked);
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::ReviewMap(clicked))));
        assert!(app.ts_review_visible(), "{}", app.status);
        let dialog = sheet(&app);
        assert_eq!(dialog.arrow, incoming);
        assert!(!dialog.endpoint_warning);
        let validated = species::validate(&dialog.inputs).unwrap();
        let charge: i32 = validated
            .iter()
            .filter(|s| !s.product)
            .map(|s| s.charge)
            .sum();
        assert_eq!(charge, -1);
    }

    // Conflicting bracket charge refuses both aliases without a false endpoint warning.
    doc.graphics[0].superscript = Some("‡+".into());
    for clicked in [incoming, outgoing] {
        let mut app = app(doc.clone(), clicked);
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(clicked))));
        assert!(!app.ts_review_open());
        assert!(app.tab.xtb.ts_endpoint_warning.is_none());
        assert!(app.error);
        assert!(app.status.contains("charge"), "{}", app.status);
    }

    // Reopen after accepting maps: raw roles survive save/reload and either alias reopens mapped.
    for (bytes, assigned, expected_shape) in [
        (sn2.as_slice(), true, (2, 2)),
        (da.as_slice(), false, (2, 1)),
    ] {
        let (doc, [incoming, outgoing]) = drawn_ts_mechanism(bytes, assigned);
        let before_reactions = doc.reactions.clone();
        let mut app = app(doc, outgoing);
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(outgoing))));
        finish_mapping(&mut app);
        let _ = app.update(Action::Accept.into());
        assert_eq!(app.tab.doc.reactions, before_reactions);

        let saved = app.tab.doc.file_json().unwrap();
        let reopened = Document::from_native_file(&saved).unwrap();
        assert_eq!(reopened.reactions, before_reactions);
        assert_eq!(
            scheme_plan(&reopened, incoming).unwrap().shape,
            expected_shape
        );
        assert_eq!(
            scheme_plan(&reopened, outgoing).unwrap().shape,
            expected_shape
        );

        let mut reopened_app = self::app(reopened, outgoing);
        let _ = reopened_app.update(Message::Xtb(XtbAction::Ts(TsAction::ReviewMap(outgoing))));
        assert!(reopened_app.ts_review_visible(), "{}", reopened_app.status);
        let dialog = sheet(&reopened_app);
        assert_eq!(dialog.arrow, incoming);
        assert!(!dialog.endpoint_warning);
        assert!(matches!(dialog.mapping, Mapping::Drawing));
        assert!(dialog.validate().is_ok(), "{:?}", dialog.validate());
        let _ = reopened_app.update(Action::Accept.into());
        assert_eq!(reopened_app.tab.doc.reactions, before_reactions);
        assert!(reopened_app.xtb_running(), "{}", reopened_app.status);
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn drawn_transition_state_preserves_cancellation_stale_protection_and_unmatched_warning() {
    let sn2 = include_bytes!(
        "../../../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    );
    let da = include_bytes!(
        "../../../../../tests/fixtures/transition-state-endpoints/diels-alder-butadiene-ethylene.rsk"
    );

    // Cancellation while pending auto-map on outgoing alias.
    let (doc, [incoming, outgoing]) = drawn_ts_mechanism(sn2, true);
    let before = doc.clone();
    let mut app = app(doc, outgoing);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(outgoing))));
    assert!(app.xtb_automatic_mapping_pending(outgoing));
    assert!(app.xtb_automatic_mapping_pending(incoming));
    let canceled_id = sheet(&app).id;
    let source = with_roles(&app.tab.doc, incoming).unwrap();
    let proposal = Arc::new(
        reshiki::reaction_mapping::propose(&source, incoming, Default::default()).unwrap(),
    );
    let _ = app.update(Action::Cancel.into());
    assert!(!app.ts_review_open());
    assert_eq!(app.status, "Atom matching canceled");
    let _ = app.update(Action::Ready(canceled_id, Ok(Arc::clone(&proposal))).into());
    assert!(!app.ts_review_open());
    assert!(!app.xtb_running());
    assert_eq!(app.tab.doc, before);

    // Stale protection while pending auto-map and while review sheet is visible.
    let (doc, [incoming, outgoing]) = drawn_ts_mechanism(da, false);
    let before = doc.clone();
    let mut app = self::app(doc, outgoing);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(outgoing))));
    let pending_id = sheet(&app).id;
    let source = with_roles(&app.tab.doc, incoming).unwrap();
    let proposal = Arc::new(
        reshiki::reaction_mapping::propose(&source, incoming, Default::default()).unwrap(),
    );
    app.tab.revision += 1;
    let _ = app.update(Action::Ready(pending_id, Ok(Arc::clone(&proposal))).into());
    assert!(!app.ts_review_open());
    assert_eq!(app.status, "Reaction changed; atom matching canceled");
    assert!(!app.xtb_running());
    assert_eq!(app.tab.doc, before);

    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::ReviewMap(outgoing))));
    finish_mapping(&mut app);
    assert!(app.ts_review_visible());
    app.tab.revision += 1;
    let _ = app.update(Action::Accept.into());
    assert!(app.ts_review_visible());
    assert!(!app.xtb_running());
    assert_eq!(app.tab.doc, before);

    // Unmatched (open) bracket still warns on the outgoing arrow.
    let (mut open_bracket, [_, outgoing]) = drawn_ts_mechanism(sn2, true);
    open_bracket.graphics[0].sides = reshiki::graphics::BracketSides::Left;
    let mut app = self::app(open_bracket, outgoing);
    app.tab.xtb.ts_card.barrier = false;
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(outgoing))));
    assert!(app.ts_review_visible(), "{}", app.status);
    assert!(
        app.tab.xtb.ts_endpoint_warning.is_some() || sheet(&app).endpoint_warning,
        "unmatched bracket must keep its endpoint warning"
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn drawn_transition_state_edit_map_hands_off_proposal_and_preserves_roles() {
    let cases: [(&str, &[u8]); 2] = [
        (
            "SN2",
            include_bytes!(
                "../../../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
            ),
        ),
        (
            "Diels–Alder",
            include_bytes!(
                "../../../../../tests/fixtures/transition-state-endpoints/diels-alder-butadiene-ethylene.rsk"
            ),
        ),
    ];
    for (name, bytes) in cases {
        for assigned in [true, false] {
            let (doc, [incoming, outgoing]) = drawn_ts_mechanism(bytes, assigned);
            let ts = reactions::Previews::new(&doc)
                .resolve(outgoing)
                .unwrap()
                .transition_state
                .unwrap();
            let before_reactions = doc.reactions.clone();
            for clicked in [incoming, outgoing] {
                let before = doc.clone();
                let mut app = app(doc.clone(), clicked);
                let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::ReviewMap(clicked))));
                finish_mapping(&mut app);
                assert!(app.ts_review_visible(), "{name}: {}", app.status);

                let _ = app.update(Action::EditMap.into());
                assert!(!app.ts_review_open(), "{name}");
                assert_eq!(app.inspector_tab, InspectorTab::Reactions, "{name}");
                assert_eq!(app.tab.selected, vec![incoming], "{name}");
                assert_eq!(app.tab.doc, before, "{name}");
                assert!(
                    app.tab.mapping.proposal().is_some(),
                    "{name}: Edit map must hand off the mapped step"
                );

                app.sync_mapping_preview();
                let _ = app.update(Message::Mapping(
                    crate::app::reaction_mapping::Action::ApplyProposal,
                ));
                assert!(!app.error, "{name}: {}", app.status);
                assert_eq!(
                    app.tab.doc.reactions, before_reactions,
                    "{name}: applying the handed-off proposal must keep original roles"
                );
                assert!(
                    ts.atoms
                        .iter()
                        .all(|id| app.tab.doc.atom(*id).unwrap().map_num == 0),
                    "{name}: drawn TS atoms must stay unmapped"
                );
                assert!(scheme_plan(&app.tab.doc, incoming).is_ok(), "{name}");
                assert!(scheme_plan(&app.tab.doc, outgoing).is_ok(), "{name}");
            }
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[test]
fn outgoing_alias_finds_canonical_live_and_saved_energy_results() {
    let sn2 = include_bytes!(
        "../../../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    );
    for assigned in [true, false] {
        let (doc, [incoming, outgoing]) = drawn_ts_mechanism(sn2, assigned);
        let mut app = app(doc, outgoing);
        app.tab.xtb.ts_card.barrier = false;
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Calculate(outgoing))));
        if sheet_finding(&app) {
            finish_mapping(&mut app);
        }
        if app.ts_review_visible() {
            let _ = app.update(Action::Accept.into());
        }
        assert!(
            app.tab.xtb.energy_state.in_progress(),
            "assigned {assigned}: {}",
            app.status
        );
        app.tab.selected = vec![outgoing];
        assert_eq!(app.xtb_selected_reaction(), Some(incoming));
        assert!(app.xtb_energy_feedback(outgoing, false, vec![]).is_some());

        for _ in 0..4 {
            assert!(
                app.tab.xtb.energy_state.in_progress(),
                "assigned {assigned}: {}",
                app.status
            );
            finish_fake_energy_term(&mut app);
            // The synthetic collinear model cannot reproduce the fixture's
            // wedge/hash bonds on CH₃Br and CH₃Cl, so stereo review pauses them.
            if matches!(
                app.tab.xtb.outcome,
                Some(crate::app::xtb::Outcome::Review(_))
            ) {
                let _ = app.update(Message::Xtb(XtbAction::ApplyAnyway));
            }
        }
        assert!(
            !app.tab.xtb.energy_state.in_progress(),
            "assigned {assigned}: {}",
            app.status
        );
        assert!(!app.xtb_running(), "assigned {assigned}: {}", app.status);

        let (incoming_totals, _) = app.xtb_energy_result(incoming, None);
        let (outgoing_totals, _) = app.xtb_energy_result(outgoing, None);
        assert!(incoming_totals.is_some(), "assigned {assigned}");
        assert_eq!(outgoing_totals, incoming_totals, "assigned {assigned}");
        assert_eq!(
            app.xtb_energy_status(outgoing),
            app.xtb_energy_status(incoming),
            "assigned {assigned}"
        );
        assert!(app.xtb_energy_status(outgoing).is_some());
        let level = app
            .xtb_available_reaction_energy_level(incoming, None, None)
            .unwrap();
        assert_eq!(
            app.xtb_available_reaction_energy_level(outgoing, None, None),
            Some(level)
        );
        assert!(app.xtb_reaction_energy_for_dock(outgoing, level).is_some());
        assert_eq!(
            app.xtb_resolve_reaction(&app.tab.doc, outgoing, None)
                .batch
                .map(|batch| batch.totals),
            incoming_totals
        );

        app.xtb_place_energy_profile(Some(outgoing));
        let placed = app.tab.doc.graphics.len();
        assert_eq!(
            app.tab
                .doc
                .graphics
                .last()
                .unwrap()
                .energy_profile
                .as_deref()
                .unwrap()
                .source,
            Some(incoming)
        );
        app.tab.selected = vec![outgoing];
        app.xtb_place_energy_profile(None);
        assert_eq!(
            app.tab.doc.graphics.len(),
            placed,
            "outgoing alias must reuse the placed energy profile"
        );
    }
}
