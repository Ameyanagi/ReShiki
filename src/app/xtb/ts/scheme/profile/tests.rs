use super::super::plan::{RestingState, sum_energy};
use super::*;
use crate::app::xtb::ts::profile;
use crate::app::xtb::ts::scheme::{
    self as scheme, State,
    run::{SpeciesValue, StepOptions, StepValue},
};
use reshiki::graphics::{BracketSides, EnergyProfileModels, GraphicKind};
use reshiki::graphics::{EnergyProfileStateKind as Kind, EnergyProfileStep};
use reshiki::qcdata::{Frame, KCAL_PER_HARTREE};
use reshiki::qcdata::{Task, Thermo, Vibrations};
use reshiki::reaction_profile::{path::build, profile_geometry_from_frames};
use std::cell::Cell;

fn report(plan: &Plan) -> Report {
    let species = plan
        .species
        .iter()
        .enumerate()
        .map(|(index, species)| {
            let atoms = &species.calculation.atoms;
            let frame = Arc::new(Frame {
                numbers: atoms
                    .iter()
                    .map(|atom| match atom.element.as_str() {
                        "H" => 1,
                        "C" => 6,
                        "O" => 8,
                        element => panic!("unexpected fixture element {element}"),
                    })
                    .collect(),
                positions_angstrom: atoms
                    .iter()
                    .enumerate()
                    .map(|(i, _)| [i as f64 * 1.35, 0., 0.])
                    .collect(),
                isotopes: vec![],
                masses_amu: vec![],
                charge: species.charge,
                multiplicity: species.multiplicity,
                drawing_atoms: vec![],
            });
            let (energy, correction) = match species.formula.as_str() {
                "C2H6O" => (-1000., 0.),
                "C2H4" => (-905., 1.),
                "C2H6" => (-958., 2.),
                "H2O" => (-100., 0.),
                "H2" => (-50., 0.),
                formula => panic!("unexpected fixture formula {formula}"),
            };
            let mut result = crate::app::xtb::example_computed(energy / KCAL_PER_HARTREE, 1.)
                .to_calc_result(
                    &frame,
                    Task::Optimize,
                    &crate::app::xtb::example_engine(),
                    None,
                )
                .unwrap();
            result.vibrations = Some(Vibrations {
                frequencies_cm1: vec![100.],
                ir_intensities_km_mol: vec![],
                modes: vec![],
                reduced_masses_amu: vec![],
                masses_amu: frame.numbers.iter().map(|_| 12.).collect(),
            });
            result.thermo = Some(Thermo {
                temperature_k: 298.15,
                pressure_pa: 101_325.,
                zero_point_energy_hartree: 0.,
                enthalpy_correction_hartree: correction / KCAL_PER_HARTREE,
                entropy_hartree_per_k: 0.,
                gibbs_correction_hartree: correction / KCAL_PER_HARTREE,
                heat_capacity_hartree_per_k: None,
                frequency_scale: 1.,
                rotor_cutoff_cm1: 50.,
                imaginary_cutoff_cm1: 20.,
                symmetry_number: 1,
                point_group: Some("C1".into()),
            });
            SpeciesValue {
                species: index,
                level: crate::app::xtb::level::Level::gas(reshiki::qcdata::XtbMethod::Gfn2Xtb),
                frame,
                result: Arc::new(result),
                launch: None,
            }
        })
        .collect();
    let steps = plan
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            Some(StepValue {
                arrow: step.arrow,
                level: crate::app::xtb::level::Level::gas(reshiki::qcdata::XtbMethod::Gfn2Xtb),
                transition_state_requested: true,
                ts: None,
                discovered: None,
                frames: vec![],
                launch: None,
                energy: Some(if index == 0 { -5. } else { -3. }),
                gibbs: Some(if index == 0 { -4. } else { -2. }),
                barrier: Some(if index == 0 { 10. } else { 20. }),
                free_barrier: Some(if index == 0 { 11. } else { 21. }),
                error: None,
            })
        })
        .collect();
    Report { species, steps }
}

fn energies(figure: &EnergyProfile) -> Vec<f64> {
    figure
        .states
        .iter()
        .map(|state| (state.energy_kcal * 1e9).round() / 1e9)
        .collect()
}

fn app() -> App {
    let (doc, plan) = scheme::plan::example();
    let result = report(&plan);
    let (mut app, _) = App::new();
    app.tab.doc = doc.clone();
    app.tab.saved = doc;
    let mut work = super::super::run::State::default();
    work.report = result;
    app.tab.selected = plan.arrows.clone();
    app.tab.xtb.scheme = Some(State {
        options: vec![StepOptions::default(); plan.steps.len()],
        plan,
        endpoint_warning: false,
        level: crate::app::xtb::level::Level::gas(reshiki::qcdata::XtbMethod::Gfn2Xtb),
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        mlip: None,
        sheet: false,
        original: None,
        reviews: None,
        work,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        checked: Cell::new(None),
        name_requests: Vec::new(),
        refresh_names: false,
        #[cfg(feature = "xtb")]
        pending_save: None,
    });
    app
}

/// Format 43 used the shared end-side inference for both #1481 single-arrow
/// figures and later schemes. Compute those saved keys directly, without
/// building a current scheme figure and removing its arrow identities.
fn legacy_profile(doc: &Document, arrows: &[u64]) -> EnergyProfile {
    let mut states = vec![profile::state(Kind::Reactant, "R".into(), 0.)];
    let mut steps = Vec::new();
    for (index, &arrow) in arrows.iter().enumerate() {
        let reaction = reshiki::reactions::preview(doc, arrow).unwrap();
        let from = states.len() - 1;
        states.push(profile::state(
            Kind::TransitionState,
            if arrows.len() == 1 {
                "TS‡".into()
            } else {
                format!("TS{}‡", index + 1)
            },
            10.,
        ));
        states.push(profile::state(
            if index + 1 == arrows.len() {
                Kind::Product
            } else {
                Kind::Intermediate
            },
            "P".into(),
            -5.,
        ));
        steps.push(EnergyProfileStep {
            unresolved: false,
            from,
            to: states.len() - 1,
            transition: Some(from + 1),
            source: None,
            source_key: (index > 0).then(|| profile::source_key(doc, &reaction)),
            irc: Vec::new(),
        });
    }
    let first = *arrows.first().unwrap();
    EnergyProfile::new(
        first,
        profile::source_key(doc, &reshiki::reactions::preview(doc, first).unwrap()),
        "GFN2-xTB".into(),
        states,
        steps,
    )
}

#[test]
fn two_steps_use_one_inventory_for_energies_labels_and_models() {
    let (doc, mut plan) = scheme::plan::example();
    let report = report(&plan);
    let figure = build(&doc, &plan, &report, false, EnergyUnit::KcalPerMol).unwrap();
    assert_eq!(energies(&figure), [0., 10., -5., 15., -8.]);
    assert_eq!(
        figure
            .states
            .iter()
            .map(|state| state.kind)
            .collect::<Vec<_>>(),
        [
            Kind::Reactant,
            Kind::TransitionState,
            Kind::Intermediate,
            Kind::TransitionState,
            Kind::Product
        ]
    );
    assert_eq!(figure.states[1].label, "TS1‡");
    assert_eq!(figure.states[3].label, "TS2‡");
    assert_eq!(figure.states[0].label, "C2H6O + hydrogen");
    assert_eq!(figure.states[2].label, "C2H4 + water + hydrogen");
    assert_eq!(figure.states[4].label, "C2H6 + water");
    for (state, inventory) in figure
        .states
        .iter()
        .filter(|state| state.kind != Kind::TransitionState)
        .zip(plan.levels().unwrap())
    {
        let numbers = inventory
            .terms()
            .flat_map(|term| {
                std::iter::repeat_n(
                    report.species(term.species).unwrap().frame.numbers.clone(),
                    term.coefficient as usize,
                )
                .flatten()
            })
            .collect::<Vec<_>>();
        assert_eq!(state.geometry.as_ref().unwrap().frame.numbers, numbers);
    }
    assert!((overall(&plan, &report, false).unwrap() + 8.).abs() < 1e-9);
    assert_eq!(
        (
            figure.steps[1].from,
            figure.steps[1].transition,
            figure.steps[1].to
        ),
        (2, Some(3), 4)
    );
    assert!(profile::source_current(&doc, &figure));
    let named = [
        (&doc.reactions[0].reactants[0].atoms, "ethanol"),
        (&doc.reactions[0].products[0].atoms, "ethene"),
        (&doc.reactions[1].products[0].atoms, "ethane"),
    ];
    plan.resolve_names(&doc, |atoms| {
        named
            .iter()
            .find(|(selection, _)| selection.as_slice() == atoms)
            .map(|(_, name)| (*name).to_owned())
    });
    let gibbs = build(&doc, &plan, &report, true, EnergyUnit::KjPerMol).unwrap();
    assert_eq!(gibbs.energy_kind, EnergyProfileKind::Gibbs);
    assert_eq!(energies(&gibbs), [0., 11., -4., 17., -6.]);
    assert_eq!(gibbs.states[0].label, "ethanol + hydrogen");
    assert_eq!(gibbs.states[2].label, "ethene + water + hydrogen");
    assert_eq!(gibbs.states[4].label, "ethane + water");
}

#[test]
fn free_barriers_choose_available_electronic_levels_and_saddles() {
    let mut app = app();
    let state = app.tab.xtb.scheme.as_mut().unwrap();
    state.options.fill(StepOptions {
        reaction_energy: false,
        barrier: false,
        free_energy: false,
        free_barrier: true,
    });
    for (index, step) in state.plan.steps.iter().enumerate() {
        let reactant = sum_energy(step.reactants.iter().copied(), |species| {
            super::super::run::species_energy(state.work.report.species(species)?, false)
        })
        .unwrap();
        let mut saddle = (*state
            .work
            .report
            .species(step.reactants[0].species)
            .unwrap()
            .result)
            .clone();
        saddle.energy_hartree =
            Some(reactant + if index == 0 { 10. } else { 20. } / KCAL_PER_HARTREE);
        saddle.status = reshiki::qcdata::Status::Converged;
        let value = state.work.report.steps[index].as_mut().unwrap();
        value.ts = Some(Arc::new(saddle));
        value.energy = None;
        value.gibbs = None;
        value.barrier = None;
    }
    let product = state.plan.steps.last().unwrap().products[0].species;
    let value = state
        .work
        .report
        .species
        .iter_mut()
        .find(|value| value.species == product)
        .unwrap();
    Arc::make_mut(&mut value.result).thermo = None;
    assert!(overall(&state.plan, &state.work.report, false).is_none());
    assert!(overall(&state.plan, &state.work.report, true).is_none());
    let figure = app.xtb_path_profile(PathSource::Scheme).unwrap();
    assert_eq!(figure.energy_kind, EnergyProfileKind::Electronic);
    assert_eq!(energies(&figure), [0., 10., -5., 15., -8.]);
    assert!(app.xtb_scheme_profile_available());
    app.xtb_place_path_profile(PathSource::Scheme);
    assert!(
        app.tab
            .doc
            .graphics
            .last()
            .unwrap()
            .energy_profile
            .is_some()
    );
    assert!(
        app.tab
            .xtb
            .scheme
            .as_ref()
            .unwrap()
            .work
            .report
            .steps
            .iter()
            .flatten()
            .all(|value| value.energy.is_none()
                && value.barrier.is_none()
                && value.gibbs.is_none())
    );
}

#[test]
fn missing_species_energy_prevents_building_the_profile() {
    let (doc, plan) = scheme::plan::example();
    let mut report = report(&plan);
    let product = plan.steps.last().unwrap().products[0].species;
    let value = report
        .species
        .iter_mut()
        .find(|value| value.species == product)
        .unwrap();
    Arc::make_mut(&mut value.result).energy_hartree = None;
    assert!(build(&doc, &plan, &report, false, EnergyUnit::KcalPerMol).is_none());
    assert_eq!(overall(&plan, &report, false), Some(-8.));
}

#[test]
fn overall_uses_available_step_deltas_after_a_barrier_failure() {
    let (_, plan) = scheme::plan::example();
    let mut report = report(&plan);
    report.species.clear();
    let first = report.steps[0].as_mut().unwrap();
    first.energy = Some(4.2);
    first.gibbs = Some(-1.3);
    let second = report.steps[1].as_mut().unwrap();
    second.energy = Some(-1.4);
    second.gibbs = None;
    second.barrier = None;
    second.free_barrier = None;
    second.error = Some("No saddle found".into());

    assert!((overall(&plan, &report, false).unwrap() - 2.8).abs() < 1e-9);
    assert_eq!(overall(&plan, &report, true), None);

    let second = report.steps[1].as_mut().unwrap();
    second.gibbs = Some(0.5);
    second.energy = None;
    assert!((overall(&plan, &report, true).unwrap() + 0.8).abs() < 1e-9);
    assert_eq!(overall(&plan, &report, false), None);
}

#[test]
fn failed_saddle_energy_does_not_create_a_fallback_barrier() {
    let (doc, plan) = scheme::plan::example();
    let mut report = report(&plan);
    let mut result = (*report.species[0].result).clone();
    result.energy_hartree = Some(-0.5);
    for value in report.steps.iter_mut().flatten() {
        value.barrier = None;
    }
    for status in [
        reshiki::qcdata::Status::Failed {
            reason: "Search failed".into(),
        },
        reshiki::qcdata::Status::NotConverged {
            reason: "Saddle not converged".into(),
        },
    ] {
        result.status = status;
        report.steps[0].as_mut().unwrap().ts = Some(Arc::new(result.clone()));
        let figure = build(&doc, &plan, &report, false, EnergyUnit::KcalPerMol).unwrap();
        assert_eq!(energies(&figure), [0., -5., -8.]);
        assert!(
            figure
                .states
                .iter()
                .all(|state| state.kind != Kind::TransitionState)
        );
        assert!(figure.steps[0].unresolved);
    }
}

#[test]
fn saddle_models_include_inventory_spectators_and_keep_changing_bonds() {
    let (doc, plan) = scheme::plan::example();
    let mut report = report(&plan);
    let species = plan.steps[0].reactants[0].species;
    let mut reactant = (*report.species(species).unwrap().frame).clone();
    reactant.positions_angstrom = vec![[0., 0., 0.], [1.4, 0., 0.], [4., 0., 0.]];
    let mut saddle = reactant.clone();
    saddle.positions_angstrom = vec![[0., 0., 0.], [2., 0., 0.], [2., 1., 0.]];
    let mut product = reactant.clone();
    product.positions_angstrom = vec![[0., 0., 0.], [4., 0., 0.], [1.3, 0., 0.]];
    let mut result = (*report.species(species).unwrap().result).clone();
    result.frame = saddle.hash();
    result.endpoints = Some(reshiki::qcdata::Endpoints {
        reactant: reactant.hash(),
        product: product.hash(),
    });
    let ([_, original, _], _) =
        profile_geometry_from_frames(&result, &reactant, &saddle, &product).unwrap();
    let value = report.steps[0].as_mut().unwrap();
    value.ts = Some(Arc::new(result));
    value.frames = vec![Arc::new(reactant), Arc::new(saddle), Arc::new(product)];
    let single = Plan::single(&doc, plan.arrows[0]).unwrap();
    let single = build(&doc, &single, &report, false, EnergyUnit::KcalPerMol).unwrap();
    assert_eq!(single.states[1].geometry.as_ref(), Some(&original));
    let figure = build(&doc, &plan, &report, false, EnergyUnit::KcalPerMol).unwrap();
    let geometry = figure.states[1].geometry.as_ref().unwrap();
    assert_eq!(geometry.frame.numbers, [6, 6, 8, 1, 1]);
    assert_eq!(geometry.forming, original.forming);
    assert_eq!(geometry.breaking, original.breaking);
    assert_eq!(geometry.forming, [[0, 2]]);
    assert_eq!(geometry.breaking, [[0, 1]]);
    geometry.validate().unwrap();
}

#[test]
fn placed_figure_numbers_a_lone_transition_state_by_its_step() {
    let (doc, plan) = scheme::plan::example();
    let mut report = report(&plan);
    report.steps[0].as_mut().unwrap().barrier = None;
    let figure = build(&doc, &plan, &report, false, EnergyUnit::KcalPerMol).unwrap();
    assert!(
        figure
            .states_with_labels()
            .any(|(state, role, name)| state.kind == Kind::TransitionState
                && role == "TS2‡"
                && name.is_none())
    );
}

#[test]
fn unavailable_saddles_do_not_hide_completed_minima_or_create_zero_barriers() {
    let (doc, plan) = scheme::plan::example();
    let mut report = report(&plan);
    report.steps[1].as_mut().unwrap().barrier = None;
    report.steps[1].as_mut().unwrap().error = Some("Saddle not verified".into());
    let figure = build(&doc, &plan, &report, false, EnergyUnit::KcalPerMol).unwrap();
    assert_eq!(figure.states.len(), 4);
    assert_eq!(figure.steps[1].transition, None);
    assert!((figure.states.last().unwrap().energy_kcal + 8.).abs() < 1e-9);
    report.steps[1] = None;
    assert!(build(&doc, &plan, &report, false, EnergyUnit::KcalPerMol).is_none());
}

#[test]
fn scheme_placement_skips_obstacles_selects_only_the_matching_chain_and_undoes_once() {
    let mut app = app();
    let figure = app.xtb_path_profile(PathSource::Scheme).unwrap();
    let mut single = figure.clone();
    single.states.truncate(3);
    single.states[2].kind = Kind::Product;
    single.steps.truncate(1);
    let mut other_chain = figure.clone();
    other_chain.steps[1].source_key = Some("b".repeat(64));
    for profile in [single, other_chain] {
        let id = app.tab.doc.next_id();
        app.tab.doc.graphics.push(Graphic::energy_profile(
            id,
            Point::new(-900., 0.),
            Point::new(100., 100.),
            profile,
            Default::default(),
        ));
    }
    let obstacle = app.tab.doc.next_id();
    app.tab.doc.graphics.push(Graphic::dragged(
        obstacle,
        GraphicKind::Rectangle,
        Point::new(-1000., 80.),
        Point::new(2000., 160.),
        Default::default(),
        BracketSides::Both,
        false,
    ));
    let before = app.tab.doc.clone();
    app.xtb_place_energy_profile(None);
    let [id] = app.tab.selected.as_slice() else {
        panic!("{}", app.status);
    };
    let id = *id;
    assert_eq!(app.tab.doc.graphics.len(), before.graphics.len() + 1);
    let (lo, _) = reshiki::scene::selection_bounds(&app.tab.doc, &[id]).unwrap();
    let (_, hi) = reshiki::scene::selection_bounds(&app.tab.doc, &[obstacle]).unwrap();
    assert!(lo.y > hi.y);
    app.tab.selected = app.tab.xtb.scheme.as_ref().unwrap().plan.arrows.clone();
    app.xtb_place_energy_profile(None);
    assert_eq!(app.tab.selected, [id]);
    assert_eq!(app.tab.doc.graphics.len(), before.graphics.len() + 1);
    let _ = app.update(crate::app::Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn refreshed_scheme_keeps_its_authored_frame_style_models_and_one_undo() {
    let mut app = app();
    app.xtb_place_path_profile(PathSource::Scheme);
    let graphic = app.tab.doc.graphics.last_mut().unwrap();
    graphic.origin = graphic.origin.offset(25., 40.);
    graphic.axis_x.x *= 1.2;
    graphic.axis_y.y *= 0.9;
    graphic.style.width_pt = 1.4;
    graphic.energy_profile.as_deref_mut().unwrap().models = EnergyProfileModels::RowAbove;
    let before = app.tab.doc.clone();
    let state = app.tab.xtb.scheme.as_mut().unwrap();
    let product = state.plan.steps[1].products[0].species;
    let value = state
        .work
        .report
        .species
        .iter_mut()
        .find(|value| value.species == product)
        .unwrap();
    *Arc::make_mut(&mut value.result)
        .energy_hartree
        .as_mut()
        .unwrap() -= 4. / KCAL_PER_HARTREE;
    app.xtb_refresh_scheme_profile(before.clone());
    let graphic = app.tab.doc.graphics.last().unwrap();
    let old = before.graphics.last().unwrap();
    assert_eq!(
        (
            graphic.origin,
            graphic.axis_x,
            graphic.axis_y,
            &graphic.style
        ),
        (old.origin, old.axis_x, old.axis_y, &old.style)
    );
    assert_eq!(
        graphic.energy_profile.as_deref().unwrap().models,
        EnergyProfileModels::RowAbove
    );
    assert!(
        (graphic
            .energy_profile
            .as_deref()
            .unwrap()
            .states
            .last()
            .unwrap()
            .energy_kcal
            + 12.)
            .abs()
            < 1e-9
    );
    let _ = app.update(crate::app::Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn linked_scheme_survives_native_reopen_and_becomes_stale_when_only_the_later_step_changes() {
    let mut app = app();
    app.xtb_place_path_profile(PathSource::Scheme);
    let reopened = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let figure = reopened
        .graphics
        .last()
        .unwrap()
        .energy_profile
        .as_deref()
        .unwrap();
    assert!(profile::source_current(&reopened, figure));
    let mut stale = reopened.clone();
    let atom = stale.reactions.last().unwrap().products[0].atoms[0];
    stale.atom_mut(atom).unwrap().charge = 1;
    assert!(!profile::source_current(&stale, figure));
    assert_eq!(profile::source_reaction_prefix(&stale, figure).len(), 1);
}

#[test]
fn free_only_scheme_places_gibbs_and_detached_figures_do_not_refresh() {
    let mut app = app();
    app.tab
        .xtb
        .scheme
        .as_mut()
        .unwrap()
        .options
        .fill(StepOptions {
            reaction_energy: false,
            barrier: false,
            free_energy: true,
            free_barrier: true,
        });
    assert_eq!(
        app.xtb_path_profile(PathSource::Scheme)
            .unwrap()
            .energy_kind,
        EnergyProfileKind::Gibbs
    );
    app.xtb_place_path_profile(PathSource::Scheme);
    app.tab
        .doc
        .graphics
        .last_mut()
        .unwrap()
        .energy_profile
        .as_deref_mut()
        .unwrap()
        .unlink();
    let before = app.tab.doc.clone();
    app.tab.xtb.scheme.as_mut().unwrap().work.report.steps[0]
        .as_mut()
        .unwrap()
        .free_barrier = Some(30.);
    app.xtb_refresh_scheme_profile(before.clone());
    assert_eq!(app.tab.doc, before);
}

#[test]
fn transient_irc_candidates_match_the_whole_chain_instead_of_only_its_first_arrow() {
    let mut app = app();
    let expected = app.xtb_path_profile(PathSource::Scheme).unwrap();
    let candidate = Arc::clone(&app.tab.xtb.scheme.as_ref().unwrap().work.report.species[0].result);
    app.tab.xtb.scheme.as_mut().unwrap().work.report.steps[0]
        .as_mut()
        .unwrap()
        .ts = Some(candidate);
    assert_eq!(app.xtb_scheme_profile_results(&expected).len(), 1);
    let arrow = app.tab.doc.next_id();
    let mut drawing = app.tab.doc.arrows[1].clone();
    drawing.id = arrow;
    app.tab.doc.arrows.push(drawing);
    let mut reaction = app.tab.doc.reactions[1].clone();
    reaction.arrow = arrow;
    reaction.products = app.tab.doc.reactions[0].reactants.clone();
    let key = profile::source_key(&app.tab.doc, &reaction);
    app.tab.doc.reactions.push(reaction);
    let mut other = expected;
    other.steps[1].source = Some(arrow);
    other.steps[1].source_key = Some(key);
    assert!(profile::source_current(&app.tab.doc, &other));
    assert!(app.xtb_scheme_profile_results(&other).is_empty());
}

#[test]
fn identical_branch_chemistry_keeps_placement_refresh_and_playback_on_the_selected_arrows() {
    let mut app = app();
    let doc = &mut app.tab.doc;
    let first = doc.reactions[0].arrow;
    let second = doc.reactions[1].arrow;
    let original_product = doc.reactions[1].products[0].atoms.clone();
    let a = doc.add_atom("C", Point::new(480., 100.));
    let b = doc.add_atom("C", Point::new(516., 100.));
    doc.add_bond(a, b, 1, "plain");
    let branch = doc.next_id();
    doc.arrows.push(reshiki::document::Arrow {
        id: branch,
        ..doc.arrows[1].clone()
    });
    let mut reaction = doc.reactions[1].clone();
    reaction.arrow = branch;
    reaction.products[0].atoms = vec![a, b];
    doc.reactions.push(reaction);
    reshiki::compound_numbers::number(doc, &original_product, Default::default()).unwrap();
    reshiki::compound_numbers::number(doc, &[a, b], Default::default()).unwrap();

    let run = |app: &mut App, second| {
        let plan = Plan::read(&app.tab.doc, &[first, second]).unwrap();
        app.tab.selected = plan.arrows.clone();
        let scheme = app.tab.xtb.scheme.as_mut().unwrap();
        scheme.work.report = report(&plan);
        scheme.plan = plan;
    };
    run(&mut app, second);
    app.xtb_place_path_profile(PathSource::Scheme);
    let original = app.tab.doc.graphics.last().unwrap().clone();
    let old = original.energy_profile.as_deref().unwrap();
    run(&mut app, branch);
    let fresh = app.xtb_path_profile(PathSource::Scheme).unwrap();
    assert_eq!(old.steps[1].source_key, fresh.steps[1].source_key);
    assert_ne!(
        old.states.last().unwrap().label,
        fresh.states.last().unwrap().label
    );
    for (figure, expected) in [(old, second), (&fresh, branch)] {
        let resolved = profile::source_reaction_prefix(&app.tab.doc, figure);
        assert_eq!(
            resolved.iter().map(|r| r.arrow).collect::<Vec<_>>(),
            [first, expected]
        );
    }
    let mut legacy = old.clone();
    legacy.steps[1].source = None;
    assert!(!profile::source_current(&app.tab.doc, &legacy));
    app.xtb_refresh_scheme_profile(app.tab.doc.clone());
    assert_eq!(app.tab.doc.graphics.last().unwrap(), &original);
    app.xtb_place_path_profile(PathSource::Scheme);
    let placed = app.tab.doc.graphics.last().unwrap();
    assert_ne!(placed.id, original.id);
    assert_eq!(placed.energy_profile.as_deref(), Some(&fresh));
    assert_eq!(app.tab.selected, [placed.id]);
}

#[test]
fn placing_gibbs_after_electronic_selects_the_matching_quantity() {
    let mut app = app();
    app.xtb_place_path_profile(PathSource::Scheme);
    let electronic = app.tab.selected.clone();
    app.tab
        .xtb
        .scheme
        .as_mut()
        .unwrap()
        .options
        .fill(StepOptions {
            reaction_energy: false,
            barrier: false,
            free_energy: true,
            free_barrier: true,
        });
    app.xtb_place_path_profile(PathSource::Scheme);
    let gibbs = app.tab.selected.clone();
    assert_ne!(gibbs, electronic);
    assert_eq!(
        app.selected_energy_profile()
            .unwrap()
            .energy_profile
            .as_ref()
            .unwrap()
            .energy_kind,
        EnergyProfileKind::Gibbs
    );
    app.xtb_place_path_profile(PathSource::Scheme);
    assert_eq!(app.tab.selected, gibbs);
}

#[test]
fn single_arrow_1481_figure_keeps_its_original_inferred_roles_after_reopen() {
    use reshiki::arrows::{ArrowStyle, Preset};
    use reshiki::document::Arrow;

    let mut doc = Document::default();
    doc.add_atom("C", Point::new(-80., 0.));
    doc.add_atom("C", Point::new(180., 0.));
    let above = doc.add_atom("O", Point::new(30., -20.));
    let below = doc.add_atom("O", Point::new(70., 20.));
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(0., 0.),
        Point::new(100., 0.),
        Preset::Forward,
        ArrowStyle::preset(Preset::Forward),
    ));
    let original = reshiki::reactions::preview(&doc, arrow).unwrap();
    assert!(original.reactants.iter().any(|part| part.atoms == [above]));
    assert!(original.products.iter().any(|part| part.atoms == [below]));
    let current_scheme = preview(&doc, arrow).unwrap();
    assert_eq!(current_scheme.agents.len(), 2);
    let legacy = legacy_profile(&doc, &[arrow]);
    assert_ne!(
        legacy.source_key,
        profile::source_key(&doc, &current_scheme)
    );
    let id = doc.next_id();
    doc.graphics.push(Graphic::energy_profile(
        id,
        Point::new(0., 100.),
        Point::new(200., 160.),
        legacy,
        Default::default(),
    ));
    assert_eq!(doc.file_version(), reshiki::document::ENERGY_PROFILES);
    let reopened = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    let figure = reopened
        .graphics
        .last()
        .unwrap()
        .energy_profile
        .as_deref()
        .unwrap();
    assert_eq!(
        profile::source_reactions(&reopened, figure),
        Some(vec![original])
    );
    let mut stale = reopened.clone();
    stale.atom_mut(above).unwrap().charge = 1;
    assert!(!profile::source_current(&stale, figure));
}

#[test]
fn rerun_upgrades_old_inference_keys_in_place_without_placing_a_second_figure() {
    let mut app = app();
    let arrows = app.tab.xtb.scheme.as_ref().unwrap().plan.arrows.clone();
    let above = app.tab.doc.add_atom("O", Point::new(170., -20.));
    let below = app.tab.doc.add_atom("O", Point::new(450., 20.));
    app.tab.doc.reactions.clear();
    let plan = Plan::read(&app.tab.doc, &arrows).unwrap();
    let scheme = app.tab.xtb.scheme.as_mut().unwrap();
    scheme.work.report = report(&plan);
    scheme.plan = plan;
    let legacy = legacy_profile(&app.tab.doc, &arrows);
    let fresh = app.xtb_path_profile(PathSource::Scheme).unwrap();
    assert_ne!(legacy.source_key, fresh.source_key);
    assert_ne!(legacy.steps[1].source_key, fresh.steps[1].source_key);
    let mut identified = legacy.clone();
    identified.steps[1].source = Some(arrows[1]);
    assert!(!profile::source_current(&app.tab.doc, &identified));
    let id = app.tab.doc.next_id();
    app.tab.doc.graphics.push(Graphic::energy_profile(
        id,
        Point::new(40., 100.),
        Point::new(300., 180.),
        legacy,
        Default::default(),
    ));
    app.tab.doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let before = app.tab.doc.clone();
    assert_eq!(before.file_version(), reshiki::document::ENERGY_PROFILES);
    let old = before
        .graphics
        .last()
        .unwrap()
        .energy_profile
        .as_deref()
        .unwrap();
    let matched = profile::source_reactions(&before, old).unwrap();
    assert_eq!(
        matched.iter().map(|step| step.arrow).collect::<Vec<_>>(),
        arrows
    );
    assert!(
        matched[0]
            .reactants
            .iter()
            .any(|part| part.atoms == [above])
    );
    assert!(matched[1].products.iter().any(|part| part.atoms == [below]));
    app.xtb_refresh_scheme_profile(before);
    let upgraded = app.tab.doc.graphics.last().unwrap();
    assert_eq!(upgraded.id, id);
    assert_eq!(upgraded.energy_profile.as_deref(), Some(&fresh));
    assert_eq!(
        app.tab.doc.file_version(),
        reshiki::document::SCHEME_PROFILE_LINKS
    );
    app.tab.selected = arrows;
    app.xtb_place_path_profile(PathSource::Scheme);
    assert_eq!(app.tab.selected, [id]);
    assert_eq!(app.tab.doc.graphics.len(), 1);
}

#[cfg(feature = "xtb")]
#[test]
fn reopening_a_reordered_drawing_keeps_species_indices_for_retained_energies() {
    let mut app = app();
    let figure = app.xtb_path_profile(PathSource::Scheme).unwrap();
    app.tab.doc.arrows.reverse();
    app.tab.revision += 1;
    let _ = app.update(super::super::open_message());
    assert!(app.scheme_sheet_visible());
    assert_eq!(app.xtb_path_profile(PathSource::Scheme).unwrap(), figure);
}

fn insert_discovered_fixture(app: &mut App) {
    use super::super::run::{DiscoveredGap, DiscoveredMinimum, DiscoveredPath, DiscoveredSegment};
    let scheme = app.tab.xtb.scheme.as_mut().unwrap();
    let report = &mut scheme.work.report;
    let first = &scheme.plan.steps[0];
    let origin = sum_energy(first.reactants.iter().copied(), |i| {
        super::super::run::species_energy(report.species(i)?, false)
    })
    .unwrap();
    let minimum = &report.species[0];
    let mut saddle = (*minimum.result).clone();
    saddle.task = Task::TransitionState;
    saddle.status = reshiki::qcdata::Status::Converged;
    saddle.energy_hartree = Some(origin + 7.0 / KCAL_PER_HARTREE);
    let node = |relative| DiscoveredMinimum {
        drawn: None,
        frame: Arc::clone(&minimum.frame),
        energy_hartree: origin + relative / KCAL_PER_HARTREE,
        gibbs_correction_hartree: None,
    };
    let path = DiscoveredPath {
        minima: vec![node(0.), node(-5.), node(2.)],
        order: vec![0, 2, 1],
        segments: vec![DiscoveredSegment {
            reactant: 0,
            product: 2,
            ts: Arc::new(saddle),
            frames: vec![],
        }],
        gaps: vec![DiscoveredGap {
            reactant: 2,
            product: 1,
            reason: "No verified saddle".into(),
        }],
        diagnostics: vec![],
    };
    let value = report.steps[0].as_mut().unwrap();
    value.discovered = Some(path);
    // A previous enclosing barrier must not be substituted for the missing local connection.
    value.barrier = Some(999.);
}

#[test]
fn discovered_minimum_splits_an_arrow_and_the_unverified_gap_survives_reopen() {
    let mut app = app();
    insert_discovered_fixture(&mut app);
    assert!(app.xtb_path_profile_for(PathSource::Scheme, true).is_none());
    let p = app.xtb_path_profile_for(PathSource::Scheme, false).unwrap();
    assert_eq!(p.states[1].label, "TS1.1‡");
    assert_eq!(p.states[2].label, "I1.1");
    assert!((p.states[1].energy_kcal - 7.).abs() < 1e-8);
    assert!((p.states[2].energy_kcal - 2.).abs() < 1e-8);
    assert!(p.states[2].geometry.is_some());
    assert!(!p.steps[0].unresolved);
    assert!(p.steps[1].unresolved && p.steps[1].transition.is_none() && p.steps[1].irc.is_empty());
    assert_eq!(p.steps[1].source, p.source);
    assert_ne!(p.steps[2].source, p.source);
    assert!(
        app.tab
            .xtb
            .scheme
            .as_ref()
            .unwrap()
            .plan
            .follows(&app.tab.doc, &p)
    );
    app.xtb_place_path_profile(PathSource::Scheme);
    assert_eq!(
        app.tab.doc.file_version(),
        reshiki::document::ELEMENTARY_PROFILE_STEPS
    );
    let restored: Document =
        serde_json::from_slice(&serde_json::to_vec(&app.tab.doc).unwrap()).unwrap();
    let reopened = restored
        .graphics
        .iter()
        .find_map(|g| g.energy_profile.as_deref())
        .unwrap();
    assert!(reopened.steps[1].unresolved);
    assert!(profile::source_current(&restored, reopened));

    let scheme = app.tab.xtb.scheme.as_mut().unwrap();
    let report = &mut scheme.work.report;
    let step = &scheme.plan.steps[0];
    let gibbs_origin = sum_energy(step.reactants.iter().copied(), |id| {
        super::super::run::species_energy(report.species(id)?, true)
    })
    .unwrap();
    let path = report.steps[0]
        .as_mut()
        .unwrap()
        .discovered
        .as_mut()
        .unwrap();
    path.minima[2].gibbs_correction_hartree = Some(3. / KCAL_PER_HARTREE);
    let expected =
        (path.minima[2].energy_hartree + 3. / KCAL_PER_HARTREE - gibbs_origin) * KCAL_PER_HARTREE;
    let corrected = app.xtb_path_profile_for(PathSource::Scheme, true).unwrap();
    assert!((corrected.states[2].energy_kcal - expected).abs() < 1e-8);
    assert!(corrected.steps.iter().all(|step| step.irc.is_empty()));
}

#[test]
fn failed_or_missing_ts_results_are_gaps_in_both_energy_profiles() {
    for status in [
        Some(reshiki::qcdata::Status::NotConverged {
            reason: "IRC connection unverified".into(),
        }),
        Some(reshiki::qcdata::Status::Failed {
            reason: "Worker failed".into(),
        }),
        None,
    ] {
        let (doc, plan) = scheme::plan::example();
        let mut report = report(&plan);
        let result = report.species[0].result.clone();
        for value in report.steps.iter_mut().flatten() {
            value.transition_state_requested = true;
            value.ts = status.as_ref().map(|status| {
                let mut result = (*result).clone();
                result.task = Task::TransitionState;
                result.status = status.clone();
                Arc::new(result)
            });
            value.error = Some("Transition state could not be verified".into());
            // A failed result overrides even an old cached scalar barrier.
            if status.is_none() {
                value.barrier = None;
                value.free_barrier = None;
            }
        }
        for gibbs in [false, true] {
            let figure = build(&doc, &plan, &report, gibbs, EnergyUnit::KcalPerMol).unwrap();
            assert_eq!(figure.states.len(), 3);
            assert!(
                figure.steps.iter().all(|step| step.unresolved
                    && step.transition.is_none()
                    && step.irc.is_empty())
            );
        }
    }
}

#[test]
fn energy_only_warnings_and_missing_ts_thermochemistry_do_not_invent_connection_failures() {
    let (doc, plan) = scheme::plan::example();
    let mut report = report(&plan);
    for value in report.steps.iter_mut().flatten() {
        value.transition_state_requested = false;
        value.barrier = None;
        value.free_barrier = None;
        value.error = Some("Minimum free energy is unavailable".into());
    }
    let energy_only = build(&doc, &plan, &report, false, EnergyUnit::KcalPerMol).unwrap();
    assert!(
        energy_only
            .steps
            .iter()
            .all(|step| !step.unresolved && step.transition.is_none())
    );

    let mut saddle = (*report.species[0].result).clone();
    saddle.task = Task::TransitionState;
    saddle.status = reshiki::qcdata::Status::Converged;
    saddle.thermo = None;
    let value = report.steps[0].as_mut().unwrap();
    value.transition_state_requested = true;
    value.ts = Some(Arc::new(saddle));
    value.barrier = Some(10.);
    value.error = Some("Transition-state free energy is unavailable".into());
    let electronic = build(&doc, &plan, &report, false, EnergyUnit::KcalPerMol).unwrap();
    assert!(!electronic.steps[0].unresolved);
    assert!(electronic.steps[0].transition.is_some());
    let gibbs = build(&doc, &plan, &report, true, EnergyUnit::KcalPerMol).unwrap();
    assert!(!gibbs.steps[0].unresolved);
    assert!(gibbs.steps[0].transition.is_none());
}

#[test]
fn unverified_fallback_connections_stay_visibly_separate_after_native_reopen() {
    use reshiki::graphics::{LinePattern, PathCommand};
    let mut app = app();
    for value in app
        .tab
        .xtb
        .scheme
        .as_mut()
        .unwrap()
        .work
        .report
        .steps
        .iter_mut()
        .flatten()
    {
        value.transition_state_requested = true;
        value.ts = None;
        value.barrier = None;
        value.free_barrier = None;
        value.error = Some("Map needs review or the TS worker failed".into());
    }
    app.xtb_place_path_profile(PathSource::Scheme);
    assert_eq!(
        app.tab.doc.file_version(),
        reshiki::document::ELEMENTARY_PROFILE_STEPS
    );
    let restored = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let graphic = restored
        .graphics
        .iter()
        .find(|graphic| graphic.energy_profile.is_some())
        .unwrap();
    let figure = graphic.energy_profile.as_deref().unwrap();
    assert!(
        figure
            .steps
            .iter()
            .all(|step| step.unresolved && step.transition.is_none() && step.irc.is_empty())
    );
    assert!(profile::source_current(&restored, figure));
    let (unresolved, _) = graphic.energy_profile_parts(&restored.drawing_style);

    let mut energy_only = graphic.clone();
    let steps = &mut energy_only.energy_profile.as_deref_mut().unwrap().steps;
    let step_count = steps.len();
    for step in steps {
        step.unresolved = false;
    }
    let (parts, _) = energy_only.energy_profile_parts(&restored.drawing_style);
    assert_eq!(parts.len(), unresolved.len() + step_count);
    let connectors: Vec<_> = parts
        .iter()
        .filter(|part| part.style.pattern == LinePattern::Dashed)
        .collect();
    assert_eq!(connectors.len(), step_count);
    assert!(connectors.iter().all(|part| matches!(
        part.commands.as_slice(),
        [PathCommand::Move(_), PathCommand::Line(_)]
    )));
}

#[test]
fn a_resting_state_caption_sets_the_zero_with_the_carried_inventory() {
    let (mut doc, plan) = scheme::plan::example();
    let atoms = doc.reactions[0].products[0].atoms.clone();
    let fragment = reshiki::editing::analysis_document(&doc, &atoms);
    let prepared = reshiki::chemistry::document::prepare(&fragment).unwrap();
    let identity = reshiki::molecule_names::canonical_identity(&prepared.state).unwrap();
    reshiki::molecule_names::show(
        &mut doc,
        &atoms,
        "resting state".into(),
        identity,
        Default::default(),
        false,
    )
    .unwrap();
    let plan = Plan::read(&doc, &plan.arrows).unwrap();
    let answer = report(&plan);
    let figure = build(&doc, &plan, &answer, false, EnergyUnit::KcalPerMol).unwrap();
    assert_eq!(energies(&figure), [5., 15., 0., 20., -3.]);
}

#[test]
fn an_incompatible_detached_resting_state_explains_the_inventory_mismatch() {
    let (mut doc, plan) = scheme::plan::example();
    let oxygen = doc.add_atom("O", Point::new(25., 80.));
    let (mut app, _) = App::new();
    app.tab.doc = doc;
    app.tab.busy = false;
    app.tab.selected = vec![oxygen];
    if super::super::xtb::available() {
        let mark = app
            .main_context_menu_action("Mark as resting state")
            .unwrap();
        let _ = app.update(mark);
    } else {
        reshiki::reactions::set_resting_state(&mut app.tab.doc, &[oxygen], true);
    }
    let doc = &app.tab.doc;
    let plan = Plan::read(doc, &plan.arrows).unwrap();
    assert_eq!(plan.reference, None);
    assert_eq!(plan.species.len(), 5);
    assert!(
        plan.notes
            .iter()
            .any(|note| note.contains("atom inventory or charge differs")
                && note.contains("including spectators"))
    );
    let figure = build(doc, &plan, &report(&plan), false, EnergyUnit::KcalPerMol).unwrap();
    assert_eq!(energies(&figure), [0., 10., -5., 15., -8.]);
}

#[test]
fn detached_resting_state_uses_its_own_energy_without_entering_the_steps() {
    let (mut doc, start) = scheme::plan::example();
    // A separately drawn conformer has its own calculation and energy.
    let arrow = start.arrows[0];
    let ethanol = doc.reactions[0].reactants[0].atoms.clone();
    let drawn = reshiki::editing::selection(&doc, &ethanol);
    let product = reshiki::editing::append(&mut doc, &drawn, Point::new(320., 0.));
    doc.reactions[0].products[0].atoms = product;
    let resting = reshiki::editing::append(&mut doc, &drawn, Point::new(10., 120.));
    reshiki::reactions::set_resting_state(&mut doc, &resting, true);
    let plan = Plan::single(&doc, arrow).unwrap();
    let reference = scheme::plan::detached_reference(&plan).unwrap();
    let step = &plan.steps[0];
    assert_eq!(plan.species.len(), 2);
    assert_ne!(plan.species[0].key, plan.species[reference].key);
    assert_eq!(step.reactants, step.products);
    assert!(step.reactants.iter().all(|term| term.species != reference));
    let mut answer = report(&plan);
    Arc::make_mut(&mut answer.species[reference].result).energy_hartree =
        Some(-1004. / KCAL_PER_HARTREE);
    let figure = build(&doc, &plan, &answer, false, EnergyUnit::KcalPerMol).unwrap();
    assert_eq!(energies(&figure), [4., 14., 4.]);
    assert_eq!(figure.reference.unwrap().label, "Resting state");

    // The detached molecule still defines the zero for a free-energy profile.
    assert_eq!(path::default_gibbs(&plan, &answer, true), Some(true));
    Arc::make_mut(&mut answer.species[reference].result).thermo = None;
    assert_eq!(path::default_gibbs(&plan, &answer, true), Some(false));
    Arc::make_mut(&mut answer.species[reference].result).energy_hartree = None;
    assert_eq!(path::default_gibbs(&plan, &answer, true), Some(true));

    // A standalone path has endpoint complexes and no separate species results.
    use super::super::run::{DiscoveredMinimum, DiscoveredPath};
    let endpoint = DiscoveredMinimum {
        drawn: None,
        frame: answer.species[0].frame.clone(),
        energy_hartree: -1.,
        gibbs_correction_hartree: Some(0.1),
    };
    answer.species.clear();
    answer.steps[0].as_mut().unwrap().discovered = Some(DiscoveredPath {
        minima: vec![endpoint.clone(), endpoint],
        order: vec![0, 1],
        segments: vec![],
        gaps: vec![],
        diagnostics: vec![],
    });
    assert_eq!(path::default_gibbs(&plan, &answer, true), Some(true));
}

#[test]
fn set_as_zero_updates_the_live_path_and_the_placed_figure() {
    let mut app = app();
    app.tab.busy = false;
    let _ = app.update(super::super::Action::SetZero(PathSource::Scheme, 2).into());
    let figure = app.xtb_path_profile(PathSource::Scheme).unwrap();
    assert_eq!(energies(&figure), [5., 15., 0., 20., -3.]);
    app.xtb_place_path_profile(PathSource::Scheme);
    let id = app.tab.selected[0];
    let _ = app.update(profile::edit_message(id, profile::Edit::SetZero(4)));
    app.xtb_refresh_scheme_profile(app.tab.doc.clone());
    let placed = app
        .selected_energy_profile()
        .unwrap()
        .energy_profile
        .as_ref()
        .unwrap();
    assert_eq!(energies(placed), [8., 18., 3., 23., 0.]);
    assert_eq!(placed.reference.as_ref().unwrap().state, Some(4));
    let reopened = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(
        reopened.graphics.last().unwrap().energy_profile.as_deref(),
        Some(placed.as_ref())
    );
}

#[test]
fn reference_summary_uses_only_saddles_reachable_from_the_zero() {
    let mut app = app();
    app.tab.busy = false;
    app.tab.xtb.scheme.as_mut().unwrap().plan.reference = Some(RestingState::Level(1));
    let summary = |app: &App| {
        let state = app.tab.xtb.scheme.as_ref().unwrap();
        app.xtb_reference_barriers(PathSource::Scheme, state)
            .join("\n")
    };
    let linear = summary(&app);
    assert!(linear.contains("ΔG‡ from the resting state"), "{linear}");
    assert!(linear.contains("TS2‡"), "{linear}");
    assert!(!linear.contains("TS1‡"), "{linear}");
    app.tab.xtb.scheme.as_mut().unwrap().plan.cyclic = true;
    let cyclic = summary(&app);
    assert!(
        cyclic.contains("Transition-state ΔG from the resting state"),
        "{cyclic}"
    );
    assert!(
        cyclic.contains("TS1‡ 7.0 kcal/mol (next turnover)"),
        "{cyclic}"
    );
    assert!(
        cyclic.contains("TS1‡ 9.0 kcal/mol (next turnover)"),
        "{cyclic}"
    );
    let _ = app.update(super::super::Action::SetZero(PathSource::Scheme, 1).into());
    assert!(summary(&app).is_empty());
}

#[test]
fn a_mark_in_another_reaction_leaves_this_path_current() {
    let (mut doc, path) = scheme::plan::example();
    let unrelated = doc.add_atom("C", Point::new(900., 900.));
    let product = doc.add_atom("C", Point::new(1100., 900.));
    let arrow = doc.next_id();
    doc.arrows.push(reshiki::document::Arrow::new(
        arrow,
        Point::new(970., 900.),
        Point::new(1030., 900.),
        Default::default(),
        Default::default(),
    ));
    let mut reaction = reshiki::reactions::Reaction::new(arrow);
    reaction.reactants.push(reshiki::reactions::Participant {
        atoms: vec![unrelated],
        coefficient: 1,
    });
    reaction.products.push(reshiki::reactions::Participant {
        atoms: vec![product],
        coefficient: 1,
    });
    doc.reactions.push(reaction);
    let profile = build(&doc, &path, &report(&path), false, EnergyUnit::KcalPerMol).unwrap();
    reshiki::reactions::set_resting_state(&mut doc, &[unrelated], true);
    assert!(path.current(&doc));
    assert!(profile::source_current(&doc, &profile));
    assert!(!reshiki::xtb_data::arrow::arrow_has_resting_state(
        &doc,
        path.arrows[0]
    ));
    assert!(
        Plan::single(&doc, path.arrows[0])
            .unwrap()
            .notes
            .iter()
            .all(|note| !note.contains("resting state"))
    );
}

#[test]
fn adding_or_removing_a_resting_reference_makes_placed_profiles_stale() {
    let mut app = app();
    app.tab.busy = false;
    app.xtb_place_path_profile(PathSource::Scheme);
    let id = app.tab.selected[0];
    let placed = app
        .selected_energy_profile()
        .unwrap()
        .energy_profile
        .as_deref()
        .unwrap()
        .clone();
    assert!(placed.resting_source_key.is_none());
    assert!(app.xtb_placed_profile_reactions(id, &placed).is_some());

    let middle = app.tab.doc.reactions[0].products[0].atoms.clone();
    let before = app.tab.doc.clone();
    reshiki::reactions::set_resting_state(&mut app.tab.doc, &middle, true);
    app.changed(before);
    assert!(app.xtb_placed_profile_reactions(id, &placed).is_none());

    let arrows = &app.tab.xtb.scheme.as_ref().unwrap().plan.arrows;
    let plan = Plan::read(&app.tab.doc, arrows).unwrap();
    let referenced = build(
        &app.tab.doc,
        &plan,
        &report(&plan),
        false,
        EnergyUnit::KcalPerMol,
    )
    .unwrap();
    assert!(referenced.resting_source_key.is_some());
    assert!(profile::source_current(&app.tab.doc, &referenced));
    reshiki::reactions::set_resting_state(&mut app.tab.doc, &middle, false);
    assert!(!profile::source_current(&app.tab.doc, &referenced));
    assert!(profile::source_current(&app.tab.doc, &placed));
}

#[test]
fn one_marked_arrow_keeps_its_reaction_card() {
    let (mut doc, path) = scheme::plan::example();
    let atoms = doc.reactions[0].reactants[0].atoms.clone();
    reshiki::reactions::set_resting_state(&mut doc, &atoms, true);
    let mut app = app();
    app.tab.doc = doc;
    app.tab.selected = vec![path.arrows[0]];
    let state = app.tab.xtb.scheme.as_mut().unwrap();
    state.plan = Plan::single(&app.tab.doc, path.arrows[0]).unwrap();
    assert!(!app.xtb_scheme_selected());
    assert!(app.xtb_scheme_result_selected());
}

#[test]
fn live_zero_tracks_the_same_label_after_a_step_expands() {
    let mut app = app();
    app.tab.busy = false;
    let _ = app.update(super::super::Action::SetZero(PathSource::Scheme, 2).into());
    let before = app.xtb_path_profile(PathSource::Scheme).unwrap();
    let name = before.states[2].label.clone();
    insert_discovered_fixture(&mut app);
    let profile = app.xtb_path_profile(PathSource::Scheme).unwrap();
    let reference = profile.reference.unwrap();
    assert_eq!(reference.state, Some(3));
    assert_eq!(reference.label, name);
    assert_eq!(profile.states[3].energy_kcal, 0.);
}

#[test]
fn the_detached_zero_includes_the_energy_of_the_complement() {
    let (mut doc, path) = scheme::plan::example();
    let arrow = path.arrows[0];
    let mut terms = doc.reactions[0].products.clone();
    terms.push(reshiki::reactions::Participant {
        atoms: reshiki::reactions::review::draw_hydrogen(&mut doc),
        coefficient: 1,
    });
    let water = doc.add_atom("O", Point::new(40., -130.));
    terms.push(reshiki::reactions::Participant {
        atoms: vec![water],
        coefficient: 1,
    });
    let ethane = doc.reactions[1].products[0].atoms.clone();
    doc.reactions.truncate(1);
    doc.arrows.truncate(1);
    doc.translate(&ethane, -350., 120.);
    reshiki::reactions::set_resting_state(&mut doc, &ethane, true);
    doc.reactions[0].reactants = terms.clone();
    doc.reactions[0].products = terms;
    let plan = Plan::single(&doc, arrow).unwrap();
    assert!(
        scheme::plan::detached_reference(&plan).is_some(),
        "{:?}",
        plan.notes
    );
    let profile = build(&doc, &plan, &report(&plan), false, EnergyUnit::KcalPerMol).unwrap();
    assert_eq!(energies(&profile), [3., 13., 3.]);
    assert!(profile::source_current(&doc, &profile));
    reshiki::reactions::set_resting_state(&mut doc, &ethane, false);
    assert!(!profile::source_current(&doc, &profile));
}

#[test]
#[ignore = "manual timing of the first drag plan after a drawing edit"]
fn manual_referenced_profile_drag_start() {
    use reshiki::document::Arrow;
    use reshiki::reactions::{Participant, Reaction};
    let mut doc = Document::default();
    let mut molecule = |x: f32, y| {
        let a = doc.add_atom("C", Point::new(x, y));
        let b = doc.add_atom("C", Point::new(x + 38., y + 15.));
        let c = doc.add_atom("O", Point::new(x + 76., y));
        doc.add_bond(a, b, 1, "plain");
        doc.add_bond(b, c, 1, "plain");
        vec![a, b, c]
    };
    let row: Vec<_> = (0..=24).map(|i| molecule(260. * i as f32, 0.)).collect();
    for i in 0..16 {
        molecule(260. * i as f32, -420.);
    }
    let mut arrows = Vec::new();
    for (i, [left, right]) in row.array_windows::<2>().enumerate() {
        let arrow = doc.next_id();
        let x = 260. * i as f32;
        doc.arrows.push(Arrow::new(
            arrow,
            Point::new(x + 110., 0.),
            Point::new(x + 200., 0.),
            Default::default(),
            Default::default(),
        ));
        let mut reaction = Reaction::new(arrow);
        reaction.reactants.push(Participant {
            atoms: left.clone(),
            coefficient: 1,
        });
        reaction.products.push(Participant {
            atoms: right.clone(),
            coefficient: 1,
        });
        doc.reactions.push(reaction);
        arrows.push(arrow);
    }
    reshiki::reactions::set_resting_state(&mut doc, &row[10], true);
    let plan = Plan::read(&doc, &arrows).unwrap();
    let figure = build(&doc, &plan, &report(&plan), false, EnergyUnit::KcalPerMol).unwrap();
    assert!(figure.resting_source_key.is_some());
    let id = doc.next_id();
    let (w, h) = figure.natural_size(&doc.drawing_style);
    doc.graphics.push(Graphic::energy_profile(
        id,
        Point::new(30., 150.),
        Point::new(w, h),
        figure,
        Default::default(),
    ));
    let mut app = App::new().0;
    app.tab.doc = doc;
    let edited = app.tab.doc.atoms.last().unwrap().id;
    let mut ms = Vec::new();
    for i in 0..24 {
        let revision = app.tab.revision;
        let before = app.tab.doc.clone();
        app.tab.doc.atom_mut(edited).unwrap().position.x += 0.125;
        app.changed(before);
        assert_ne!(app.tab.revision, revision);
        let began = std::time::Instant::now();
        assert!(crate::canvas::measure_referenced_profile_drag(
            &app.tab.doc,
            id
        ));
        if i >= 3 {
            ms.push(began.elapsed().as_secs_f64() * 1000.);
        }
    }
    ms.sort_by(f64::total_cmp);
    println!(
        "24 steps, {} atoms. First drag after an edit median {:.3} ms p95 {:.3} ms",
        app.tab.doc.atoms.len(),
        ms[10],
        ms[19]
    );
}

#[test]
fn marking_an_already_marked_molecule_does_not_record_an_undo() {
    let (mut app, _) = App::new();
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.doc.atom_mut(b).unwrap().resting_state = true;
    app.tab.selected = vec![a, b];
    app.tab.busy = false;
    let before = app.tab.doc.clone();
    let frames = app.tab.history.frames();
    let revision = app.tab.revision;
    let command = |marked| {
        crate::app::Message::Xtb(crate::app::xtb::Action::Ts(
            crate::app::xtb::ts::Action::MarkRestingState(marked),
        ))
    };
    let _ = app.update(command(true));
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.history.frames(), frames);
    assert_eq!(app.tab.revision, revision);
    let _ = app.update(command(false));
    assert!(!reshiki::reactions::resting_state_role(
        &app.tab.doc,
        &[a, b]
    ));
    assert_eq!(app.tab.history.frames(), frames + 1);
}

#[test]
fn refreshing_an_expanded_profile_explains_the_default_zero_fallback() {
    let mut app = app();
    app.tab.busy = false;
    app.xtb_place_path_profile(PathSource::Scheme);
    let id = app.tab.selected[0];
    let _ = app.update(profile::edit_message(id, profile::Edit::SetZero(2)));
    insert_discovered_fixture(&mut app);
    app.xtb_refresh_scheme_profile(app.tab.doc.clone());
    let figure = app
        .selected_energy_profile()
        .unwrap()
        .energy_profile
        .as_deref()
        .unwrap();
    assert!(figure.reference.is_none());
    assert_eq!(figure.states[0].energy_kcal, 0.);
    assert!(
        app.status.contains("uses its default zero"),
        "{}",
        app.status
    );
}

#[test]
fn refreshing_an_expanded_profile_keeps_the_resolved_live_zero() {
    let mut app = app();
    app.tab.busy = false;
    let _ = app.update(super::super::Action::SetZero(PathSource::Scheme, 2).into());
    app.xtb_place_path_profile(PathSource::Scheme);
    insert_discovered_fixture(&mut app);
    app.xtb_refresh_scheme_profile(app.tab.doc.clone());
    let figure = app
        .selected_energy_profile()
        .unwrap()
        .energy_profile
        .as_deref()
        .unwrap();
    assert_eq!(figure.reference.as_ref().unwrap().state, Some(3));
    assert_eq!(figure.states[3].energy_kcal, 0.);
}
