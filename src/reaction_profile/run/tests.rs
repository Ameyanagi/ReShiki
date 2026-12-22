use super::*;
use crate::{
    document::{Arrow, Point},
    reactions::{Participant, Reaction},
    ts_search::{DiscoveredGap, DiscoveredMinimum, DiscoveredPath},
};

fn water_scheme() -> (Document, Options) {
    let input = include_str!("../../reaction_energy/tests/desktop-energy-capture.txt")
        .lines()
        .find_map(|line| line.strip_prefix("water.reuse-input\t"))
        .unwrap();
    let input: serde_json::Value = serde_json::from_str(input).unwrap();
    let mut doc: Document = serde_json::from_value(input["document"].clone()).unwrap();
    let level = Level::from_doc(&serde_json::from_value(input["level"].clone()).unwrap());
    // Reuse just the optimized molecule. The capture also has a second
    // drawing of water and a separate 2 H₂O → H₂O reaction.
    doc.atoms.truncate(1);
    doc.reactions.clear();
    doc.arrows.clear();
    let mut previous = doc.atoms[0].id;
    for x in [240., 480.] {
        let next = doc.add_atom("O", Point::new(x, 0.));
        let arrow = doc.next_id();
        doc.arrows.push(Arrow::new(
            arrow,
            Point::new(x - 160., 0.),
            Point::new(x - 80., 0.),
            Default::default(),
            Default::default(),
        ));
        let mut reaction = Reaction::new(arrow);
        let one = |atom| Participant {
            atoms: vec![atom],
            coefficient: 1,
        };
        reaction.reactants.push(one(previous));
        reaction.products.push(one(next));
        doc.reactions.push(reaction);
        previous = next;
    }
    let options = Options {
        level,
        barriers: false,
        ..Default::default()
    };
    (doc, options)
}

#[test]
fn shared_minimum_runs_without_workers_and_relinks_one_profile_after_reopening() {
    let (doc, mut options) = water_scheme();
    let original = doc.clone();
    options.arrows = doc.arrows.iter().rev().map(|a| a.id).collect();
    let cancel = Cancel::default();
    let mut progress = Vec::new();
    let output =
        calculate_scheme(&doc, &options, &cancel, |message| progress.push(message)).unwrap();
    assert!(output.complete);
    assert_eq!(doc, original);
    assert_eq!(progress.len(), 3);
    assert_eq!(output.summary["species"].as_array().unwrap().len(), 1);
    assert_eq!(
        output.summary["steps"][0]["arrow"],
        doc.arrows[0].id.to_string()
    );
    assert_eq!(output.summary["energy"], 0.);
    assert!(output.summary["steps"][1]["barrier"].is_null());
    assert_eq!(
        output.document.science.results.len(),
        doc.science.results.len()
    );
    let mut reopened = Document::from_native_file(&output.document.file_json().unwrap()).unwrap();
    assert!(
        reopened.graphics[0]
            .energy_profile
            .as_deref_mut()
            .unwrap()
            .set_zero(1)
    );
    let rerun = calculate_scheme(&reopened, &options, &cancel, |_| {}).unwrap();
    assert_eq!(rerun.summary["profile_id"], output.summary["profile_id"]);
    assert_eq!(rerun.document.graphics.len(), 1);
    let profile = rerun.document.graphics[0].energy_profile.as_ref().unwrap();
    assert_eq!(profile.reference.as_ref().unwrap().state, Some(1));
}

#[test]
fn canceled_and_unknown_selection_do_not_run_a_worker() {
    let (doc, mut options) = water_scheme();
    let cancel = Cancel::default();
    cancel.cancel();
    assert!(
        calculate_scheme(&doc, &options, &cancel, |_| panic!())
            .err()
            .unwrap()
            .contains("canceled")
    );
    options.arrows = vec![doc.arrows[0].id, 9999];
    assert!(calculate_scheme(&doc, &options, &Cancel::default(), |_| panic!()).is_err());
}

#[test]
fn sn2_aliases_select_one_search_and_both_drawn_reactants() {
    let mut doc = Document::from_native_file(include_bytes!(
        "../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    ))
    .unwrap();
    // The fixture assigns both outer endpoints to arrow 19. Selecting it
    // alone reproduces the original drawing. Remove those roles to infer
    // the pair of arrows through the bracket.
    assert_eq!(selected_plan(&doc, &[19], false).unwrap().arrows, [19]);
    doc.reactions.clear();
    let plan = selected_plan(&doc, &[20, 19], false).unwrap();
    assert_eq!(plan.arrows, [19]);
    let detached = review_document(&plan, 0, &doc).unwrap();
    assert_eq!(detached.reactions[0].reactants.len(), 2);
    assert_eq!(detached.reactions[0].products.len(), 2);
    let options = Options {
        accept_proposed: true,
        ..Default::default()
    };
    let (source, reviewed) = review_step(&doc, &plan, 0, &plan.steps[0], &options).unwrap();
    let search = reviewed.search.unwrap();
    assert_eq!(search.plan.shape, (2, 2));
    assert_eq!(search.charge, -1);
    assert_eq!(search.plan.start_atoms.len(), 6);
    assert_eq!(source.reactions, doc.reactions);

    let frame = |numbers, positions_angstrom, charge| {
        Arc::new(qcdata::Frame {
            numbers,
            positions_angstrom,
            isotopes: vec![],
            masses_amu: vec![],
            charge,
            multiplicity: 1,
            drawing_atoms: vec![],
        })
    };
    let chloride = (frame(vec![17], vec![[0.; 3]], -1), vec![Some(1)]);
    let methyl_bromide = (
        frame(
            vec![6, 35, 1, 1, 1],
            vec![
                [0., 0., 0.],
                [1.95, 0., 0.],
                [-0.36, 1.03, 0.],
                [-0.36, -0.52, 0.89],
                [-0.36, -0.52, -0.89],
            ],
            0,
        ),
        (2..=6).map(Some).collect(),
    );
    let state = (search.charge, search.unpaired);
    let (start, _) = encounter_start(&source, &search.plan, options.level, false, state, || {
        Ok(vec![chloride, methyl_bromide])
    })
    .unwrap();
    assert!(same_drawn_atoms(
        &start.launch.atoms,
        &search.plan.start_atoms
    ));
    let mut saved = source;
    assert!(start.staged.unwrap().apply(&mut saved));
    let (reuse, _) = encounter_start(&saved, &search.plan, options.level, false, state, || {
        panic!("reused complex")
    })
    .unwrap();
    assert!(reuse.staged.is_none());
    assert_eq!(start.launch.frame, reuse.launch.frame);

    // A run can have separated energies from equivalent drawings but no
    // individual optimization linked to either of these reactant instances.
    let mut frozen = launch::prepare(
        &saved,
        19,
        search.plan,
        launch::Options {
            level: options.level,
            images: search.images,
            free_energy: false,
            endpoint_fallback: None,
            automatic: reviewed.automatic,
            charge: search.charge,
            unpaired: search.unpaired,
        },
        |_| None,
    )
    .unwrap();
    let used = search_start(
        &saved,
        &mut frozen,
        &reviewed.species,
        &Report::default(),
        1,
        &Cancel::default(),
    )
    .unwrap();
    assert_eq!(used.frame, reuse.launch.frame);
    assert_eq!(used.atoms, reuse.launch.atoms);
}

#[test]
fn an_unmatched_transition_state_needs_consent_before_any_minimum() {
    let doc = Document::from_native_file(include_bytes!(
        "../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    ))
    .unwrap();
    for barriers in [false, true] {
        let options = Options {
            arrows: vec![20],
            barriers,
            ..Default::default()
        };
        let error = calculate_scheme(&doc, &options, &Cancel::default(), |_| panic!())
            .err()
            .unwrap();
        assert!(
            error.contains("endpoint marked as a transition state"),
            "{error}"
        );
    }
}

#[test]
fn inferred_one_step_relinks_with_above_arrow_reagent() {
    let (mut doc, mut options) = water_scheme();
    let arrow = doc.arrows[0].id;
    options.arrows = vec![arrow];
    doc.reactions.clear();
    let above = doc.add_atom("O", Point::new(104., -20.));
    let scheme = arrow::scheme_preview(&doc, arrow).unwrap();
    assert!(scheme.agents.iter().any(|p| p.atoms == [above]));
    assert_ne!(scheme, reactions::preview(&doc, arrow).unwrap());
    let run = |drawing| calculate_scheme(drawing, &options, &Cancel::default(), |_| {}).unwrap();
    let first = run(&doc);
    let profile = first.document.graphics[0]
        .energy_profile
        .as_deref()
        .unwrap();
    assert_eq!(
        crate::reaction_profile::source_reactions(&first.document, profile),
        Some(vec![scheme])
    );
    let second = run(&first.document);
    assert_eq!(second.summary["profile_id"], first.summary["profile_id"]);
    assert_eq!(second.document.graphics.len(), 1);
}

#[test]
fn first_accepted_map_updates_the_energy_only_profile_in_place() {
    let (doc, mut options) = water_scheme();
    let arrow = doc.arrows[0].id;
    options.arrows = vec![arrow];
    let cancel = Cancel::default();
    let first = calculate_scheme(&doc, &options, &cancel, |_| {}).unwrap();
    let original = &first.document;
    let plan = selected_plan(original, &[arrow], true).unwrap();
    let mut staged = original.clone();
    for id in [
        plan.steps[0].drawn_side(false)[0].atoms[0],
        plan.steps[0].drawn_side(true)[0].atoms[0],
    ] {
        staged.atom_mut(id).unwrap().map_num = 1;
    }
    let profile = staged.graphics[0].energy_profile.as_deref().unwrap();
    assert!(crate::reaction_profile::source_reactions(&staged, profile).is_none());
    let mut step = path::StepValue::empty(arrow, options.level);
    step.energy = Some(0.);
    let report = Report {
        species: vec![minimum(original, &plan.species[0], 0, &options, &cancel, |_| {}).unwrap()],
        steps: vec![Some(step)],
    };
    let second =
        super::super::output::finish(original, staged, &plan, &report, options.unit, false)
            .unwrap();
    assert_eq!(second.summary["profile_id"], first.summary["profile_id"]);
    assert_eq!(second.document.graphics.len(), 1);
    let updated = second.document.graphics[0]
        .energy_profile
        .as_deref()
        .unwrap();
    assert!(crate::reaction_profile::source_reactions(&second.document, updated).is_some());
}

#[test]
fn detached_search_only_attaches_with_current_drawing_maps_and_roles() {
    let input = include_str!("../tests/desktop-profile-capture.txt")
        .lines()
        .find_map(|line| line.strip_prefix("irc-sampled\t"))
        .unwrap();
    let mut doc = Document::from_native_file(input.as_bytes()).unwrap();
    let stored = doc.science.results.pop().unwrap();
    let link = doc.science.attachment(stored.attachment).unwrap();
    let mut step = path::StepValue::empty(13, Options::default().level);
    step.launch = Some(Launch {
        frame: Arc::clone(doc.science.frame(&link.frame).unwrap()),
        atoms: link.atoms.clone(),
        baseline: link.baseline.clone(),
    });
    step.ts = Some(stored.result);
    let report = Report {
        species: vec![],
        steps: vec![Some(step)],
    };
    let plan = selected_plan(&doc, &[13], true).unwrap();
    let mut current = doc.clone();
    assert_eq!(store(&mut current, &plan, &report), (vec![], vec![]));
    assert_eq!(current.science.results.len(), 1);
    assert!(!crate::reaction_profile::saved_stale(
        &current,
        &current.science.results[0].result
    ));
    for atom in &mut doc.atoms {
        atom.map_num = 0;
        atom.map_origin = Default::default();
    }
    for inferred in [false, true] {
        if inferred {
            doc.reactions.clear();
        }
        let before = doc.clone();
        assert_eq!(store(&mut doc, &plan, &report), (vec![], vec![0]));
        assert_eq!(doc, before);
    }
}

#[test]
fn a_calculation_only_product_cannot_own_a_two_to_two_search() {
    // CH₃OH + HCl → CH₃Cl, with water supplied by the planner.
    let mut doc = Document::default();
    let left = doc.add_atom("C", Point::new(0., 0.));
    let oxygen = doc.add_atom("O", Point::new(36., 0.));
    doc.add_bond(left, oxygen, 1, "plain");
    doc.add_atom("Cl", Point::new(120., 0.));
    let right = doc.add_atom("C", Point::new(400., 0.));
    let chlorine = doc.add_atom("Cl", Point::new(436., 0.));
    doc.add_bond(right, chlorine, 1, "plain");
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(240., 0.),
        Point::new(320., 0.),
        Default::default(),
        Default::default(),
    ));
    let plan = selected_plan(&doc, &[arrow], true).unwrap();
    let step = &plan.steps[0];
    assert_eq!(step.drawn_side(true).len(), 1);
    assert_eq!(step.products.len(), 2);
    assert!(!all_drawn(step));
    assert!(!original_review(&doc, step).unwrap());
    let detached = review_document(&plan, 0, &doc).unwrap();
    assert_eq!(detached.reactions[0].products.len(), 2);
}

#[test]
fn discovered_single_scheme_uses_separated_minima_and_standalone_uses_complexes() {
    let (doc, options) = water_scheme();
    let plan = selected_plan(&doc, &[doc.arrows[0].id], false).unwrap();
    let species = minimum(
        &doc,
        &plan.species[0],
        0,
        &options,
        &Cancel::default(),
        |_| {},
    )
    .unwrap();
    let end = |energy| DiscoveredMinimum {
        drawn: None,
        frame: species.frame.clone(),
        energy_hartree: energy,
        gibbs_correction_hartree: None,
    };
    let mut step = path::StepValue::empty(plan.arrows[0], options.level);
    step.energy = Some(0.);
    step.discovered = Some(DiscoveredPath {
        minima: vec![end(-5.), end(-4.99)],
        order: vec![0, 1],
        segments: vec![],
        gaps: vec![DiscoveredGap {
            reactant: 0,
            product: 1,
            reason: "no saddle".into(),
        }],
        diagnostics: Vec::new(),
    });
    let mut report = Report {
        species: Vec::new(),
        steps: vec![Some(step)],
    };
    let standalone = path::build(&doc, &plan, &report, false, options.unit).unwrap();
    assert!((standalone.states[1].energy_kcal - 0.01 * KCAL_PER_HARTREE).abs() < 1e-9);
    report.species.push(species);
    let scheme = path::build(&doc, &plan, &report, false, options.unit).unwrap();
    assert_eq!(scheme.states[1].energy_kcal, 0.);
    assert!(scheme.steps[0].unresolved);
}

#[test]
fn unchanged_bonds_keep_endpoint_energies_without_inventing_a_saddle() {
    let (doc, mut options) = water_scheme();
    options.barriers = true;
    let output = calculate_scheme(&doc, &options, &Cancel::default(), |_| {}).unwrap();
    assert!(!output.complete);
    assert_eq!(output.summary["energy"], 0.);
    for step in output.summary["steps"].as_array().unwrap() {
        assert!(step["error"].is_string());
        assert!(step["barrier"].is_null());
    }
    let profile = output.document.graphics[0].energy_profile.as_ref().unwrap();
    assert!(
        profile
            .steps
            .iter()
            .all(|step| step.unresolved && step.transition.is_none())
    );
}
